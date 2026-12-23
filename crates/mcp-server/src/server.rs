//! JSON-RPC 2.0, the MCP methods a tool server needs: initialize, ping, tools/list and
//! tools/call. Each call goes through the Kepler API with the session in `Client`.

use std::time::Duration;

use reqwest::Method;
use serde_json::{json, Map, Value};

use crate::catalog::{self, Action, Operation, Tool};
use crate::client::{clip, Call, Client, Reply, MAX_RESPONSE_BYTES};

const PROTOCOL_VERSIONS: &[&str] = &["2025-06-18", "2025-03-26", "2024-11-05"];

const INSTRUCTIONS: &str = "Kepler through its own API. Each tool is one route of contracts/openapi.json \
(kepler_<operationId>) and runs with the permissions of the account the server signed in as. \
Start with kepler_list_projects, kepler_create_project, kepler_list_runs or kepler_list_agent_sessions; \
stream tools return what arrives within max_seconds.";

pub struct Server {
    tools: Vec<Tool>,
    client: Client,
}

impl Server {
    pub fn new(client: Client) -> anyhow::Result<Self> {
        let mut tools = catalog::build(catalog::CONTRACT)?;
        if let Some(tags) = &client.config().tags {
            tools.retain(|tool| match &tool.tag {
                Some(tag) => tags.iter().any(|t| t == tag),
                // The free request reaches every route, so it would undo the filter.
                None => false,
            });
        }
        Ok(Self { tools, client })
    }

    pub fn tools(&self) -> &[Tool] {
        &self.tools
    }

    /// Answers one JSON-RPC message; notifications get no answer.
    pub async fn handle(&self, message: Value) -> Option<Value> {
        let id = message.get("id").cloned();
        let method = message.get("method").and_then(Value::as_str);
        let Some(method) = method else {
            return id.map(|id| error(id, -32600, "invalid request"));
        };
        let id = id?;
        let params = message.get("params").cloned().unwrap_or(Value::Null);
        Some(match method {
            "initialize" => {
                let asked = params.get("protocolVersion").and_then(Value::as_str);
                let version = asked
                    .filter(|v| PROTOCOL_VERSIONS.contains(v))
                    .unwrap_or(PROTOCOL_VERSIONS[0]);
                ok(
                    id,
                    json!({
                        "protocolVersion": version,
                        "capabilities": {"tools": {"listChanged": false}},
                        "serverInfo": {"name": "kepler", "version": env!("CARGO_PKG_VERSION")},
                        "instructions": INSTRUCTIONS,
                    }),
                )
            }
            "ping" => ok(id, json!({})),
            "tools/list" => ok(
                id,
                json!({"tools": self.tools.iter().map(Tool::to_json).collect::<Vec<_>>()}),
            ),
            "tools/call" => {
                let name = params.get("name").and_then(Value::as_str).unwrap_or("");
                let Some(tool) = self.tools.iter().find(|t| t.name == name) else {
                    return Some(error(id, -32602, &format!("unknown tool: {name}")));
                };
                let args = params
                    .get("arguments")
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default();
                ok(id, self.call(tool, &args).await)
            }
            other => error(id, -32601, &format!("method not found: {other}")),
        })
    }

    /// A tool result: the API answer as text, `isError` when the call failed.
    pub async fn call(&self, tool: &Tool, args: &Map<String, Value>) -> Value {
        let outcome = match &tool.action {
            Action::Operation(op) => self.operation(op, args).await,
            Action::ProjectGet => self.project_get(args).await,
            Action::ProjectArchive => self.project_archive(args).await,
            Action::Request => self.request(args).await,
        };
        match outcome {
            Ok(reply) => render(reply),
            Err(err) => tool_error(&format!("{err:#}")),
        }
    }

    async fn operation(&self, op: &Operation, args: &Map<String, Value>) -> anyhow::Result<Reply> {
        let mut segments = Vec::new();
        for part in op.path.trim_start_matches('/').split('/') {
            match part.strip_prefix('{').and_then(|p| p.strip_suffix('}')) {
                Some(param) => segments.push(
                    scalar(args.get(param))
                        .ok_or_else(|| anyhow::anyhow!("missing path parameter {param}"))?,
                ),
                None => segments.push(part.to_string()),
            }
        }
        let mut query = Vec::new();
        for name in &op.query_params {
            push_query(&mut query, name, args.get(name));
        }
        let body = if op.has_body {
            match args.get("body") {
                Some(Value::Null) | None if op.body_required => {
                    anyhow::bail!("missing body")
                }
                Some(Value::Null) | None => None,
                Some(value) => Some(value),
            }
        } else {
            None
        };
        let stream_for = op.streaming.then(|| {
            let secs = args
                .get("max_seconds")
                .and_then(Value::as_u64)
                .unwrap_or(catalog::STREAM_DEFAULT_SECONDS)
                .clamp(1, catalog::STREAM_MAX_SECONDS);
            Duration::from_secs(secs)
        });
        let method = Method::from_bytes(op.method.as_bytes())?;
        self.client
            .call(&Call {
                method,
                segments,
                query,
                body,
                stream_for,
                last_event_id: op
                    .streaming
                    .then(|| scalar(args.get("last_event_id")))
                    .flatten(),
            })
            .await
    }

    async fn project_get(&self, args: &Map<String, Value>) -> anyhow::Result<Reply> {
        let wanted =
            scalar(args.get("project_id")).ok_or_else(|| anyhow::anyhow!("missing project_id"))?;
        let reply = self
            .client
            .call(&simple(Method::GET, &["api", "v1", "projects"], None))
            .await?;
        if !reply.ok {
            return Ok(reply);
        }
        let list: Value = serde_json::from_str(&reply.body)?;
        let items = list
            .as_array()
            .or_else(|| list.get("items").and_then(Value::as_array))
            .cloned()
            .unwrap_or_default();
        Ok(
            match items
                .into_iter()
                .find(|p| scalar(p.get("id")).as_deref() == Some(wanted.as_str()))
            {
                Some(project) => Reply {
                    status: 200,
                    ok: true,
                    body: project.to_string(),
                    truncated: false,
                },
                None => Reply {
                    status: 404,
                    ok: false,
                    body: json!({"code": "not_found", "message": "No project with this id in your organization"})
                        .to_string(),
                    truncated: false,
                },
            },
        )
    }

    async fn project_archive(&self, args: &Map<String, Value>) -> anyhow::Result<Reply> {
        let project =
            scalar(args.get("project_id")).ok_or_else(|| anyhow::anyhow!("missing project_id"))?;
        let body = json!({"status": "archived"});
        self.client
            .call(&simple(
                Method::PATCH,
                &["api", "v1", "projects", &project],
                Some(&body),
            ))
            .await
    }

    async fn request(&self, args: &Map<String, Value>) -> anyhow::Result<Reply> {
        let method = args
            .get("method")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_ascii_uppercase();
        if !["GET", "POST", "PUT", "PATCH", "DELETE"].contains(&method.as_str()) {
            anyhow::bail!("method must be GET, POST, PUT, PATCH or DELETE");
        }
        let path = args.get("path").and_then(Value::as_str).unwrap_or("");
        let segments = request_segments(&method, path)?;
        let mut query = Vec::new();
        if let Some(map) = args.get("query").and_then(Value::as_object) {
            for (k, v) in map {
                push_query(&mut query, k, Some(v));
            }
        }
        let body = args.get("body").filter(|b| !b.is_null());
        self.client
            .call(&Call {
                method: Method::from_bytes(method.as_bytes())?,
                segments,
                query,
                body,
                stream_for: None,
                last_event_id: None,
            })
            .await
    }
}

/// The checked segments of a `kepler_request` path.
pub fn request_segments(method: &str, path: &str) -> anyhow::Result<Vec<String>> {
    let Some(rest) = path.strip_prefix("/api/v1/") else {
        anyhow::bail!("path must start with /api/v1/");
    };
    if path.contains(['?', '#', '\\', '%']) || path.chars().any(char::is_control) {
        anyhow::bail!("path must be a plain path: put parameters in query");
    }
    let segments: Vec<String> = rest.split('/').map(str::to_string).collect();
    if segments
        .iter()
        .any(|s| s.is_empty() || s == "." || s == "..")
    {
        anyhow::bail!("path has an empty, . or .. segment");
    }
    let guarded = matches!(segments[0].as_str(), "auth" | "desktop");
    if guarded && method != "GET" {
        anyhow::bail!("authentication and desktop routes are read-only through this tool");
    }
    if segments[0] == "account" && method != "GET" {
        anyhow::bail!("only a person deletes their account, in Kepler");
    }
    if segments[0] == "cloud" && segments.get(2).is_some_and(|s| s == "machines") {
        anyhow::bail!("a machine costs money: a person makes, starts or deletes it on the page");
    }
    if segments[0] == "cloud" && segments.get(1).is_some_and(|s| s == "servers") && method != "GET"
    {
        anyhow::bail!("an agent asks: a person restarts a service of a server, on the page");
    }
    let last = segments.last().map(String::as_str).unwrap_or_default();
    let permission = (segments[0] == "approvals" && last == "decide")
        || (path.starts_with("/api/v1/plugins/browser") && last != "step");
    if permission && method != "GET" {
        anyhow::bail!("an agent asks for a permission: a person gives it, in Kepler");
    }
    Ok(["api", "v1"]
        .into_iter()
        .map(str::to_string)
        .chain(segments)
        .collect())
}

fn simple<'a>(method: Method, segments: &[&str], body: Option<&'a Value>) -> Call<'a> {
    Call {
        method,
        segments: segments.iter().map(|s| s.to_string()).collect(),
        query: Vec::new(),
        body,
        stream_for: None,
        last_event_id: None,
    }
}

fn scalar(value: Option<&Value>) -> Option<String> {
    match value? {
        Value::String(s) if !s.is_empty() => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

fn push_query(query: &mut Vec<(String, String)>, name: &str, value: Option<&Value>) {
    match value {
        None | Some(Value::Null) => {}
        Some(Value::Array(items)) => {
            for item in items {
                push_query(query, name, Some(item));
            }
        }
        Some(Value::Object(_)) => query.push((name.into(), value.unwrap().to_string())),
        Some(other) => {
            if let Some(s) = scalar(Some(other)) {
                query.push((name.into(), s));
            }
        }
    }
}

const SECRET_KEYS: &[&str] = &[
    "token",
    "password",
    "secret",
    "apikey",
    "api_key",
    "access_token",
    "refresh_token",
    "client_secret",
    "credential",
    "authorization",
];

/// Replaces string values under credential-shaped keys, so a response never puts a secret in the
/// transcript. Counts and flags under the same keys stay.
pub fn redact(value: &mut Value) {
    match value {
        Value::Object(map) => {
            for (key, child) in map.iter_mut() {
                let lower = key.to_ascii_lowercase();
                if child.is_string() && SECRET_KEYS.contains(&lower.as_str()) {
                    *child = json!("[redacted]");
                } else {
                    redact(child);
                }
            }
        }
        Value::Array(items) => items.iter_mut().for_each(redact),
        _ => {}
    }
}

fn render(reply: Reply) -> Value {
    let text = match serde_json::from_str::<Value>(&reply.body) {
        Ok(mut value) => {
            redact(&mut value);
            value.to_string()
        }
        Err(_) if reply.body.is_empty() => format!("HTTP {} (empty body)", reply.status),
        Err(_) => reply.body,
    };
    let mut text = if reply.ok {
        text
    } else {
        format!("HTTP {}: {}", reply.status, clip(&text, 4000))
    };
    if reply.truncated {
        text.push_str(&format!(
            "\n[truncated at {} KiB]",
            MAX_RESPONSE_BYTES / 1024
        ));
    }
    json!({"content": [{"type": "text", "text": text}], "isError": !reply.ok})
}

fn tool_error(message: &str) -> Value {
    json!({"content": [{"type": "text", "text": message}], "isError": true})
}

fn ok(id: Value, result: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "result": result})
}

fn error(id: Value, code: i64, message: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
}
