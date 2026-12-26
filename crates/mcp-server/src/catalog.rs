//! Builds the MCP tool list from `contracts/openapi.json`, so every route the API declares is a
//! tool and the list cannot drift from the handlers (`make contract-check` keeps the contract true).

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{json, Map, Value};

/// The contract the server is compiled against.
pub const CONTRACT: &str = include_str!("../../../contracts/openapi.json");

/// Operations that are not exposed, with the reason. Most exchange or return a credential: through a
/// tool it would land in the agent transcript, or end the session the server uses.
pub const EXCLUDED: &[(&str, &str)] = &[
    (
        "login",
        "exchanges a password for a session; the server signs in from its environment instead",
    ),
    (
        "register",
        "creates an account and returns its session token",
    ),
    ("logout", "would end the session every other tool uses"),
    (
        "desktop_session",
        "exchanges the desktop credential for a session token",
    ),
    (
        "create_service_token",
        "returns a raw credential once, which would be written into the transcript",
    ),
    ("create_machine", COSTS),
    ("change_machine", COSTS),
    ("delete_machine", COSTS),
    ("speak", "returns sound, which a transcript cannot hold"),
    ("decide_approval", DECIDES),
    (
        "delete_account",
        "ends the account this server works with: a person does it, in Kepler",
    ),
    ("list_terminals", SCREENS),
    ("read_terminal", SCREENS),
    ("write_terminal", SCREENS),
    ("set_browser", DECIDES),
    ("set_browser_cookies", DECIDES),
    ("forget_browser_cookies", DECIDES),
];

const DECIDES: &str = "gives the permission an agent asks for: only a person can";
const SCREENS: &str = "the terminals of the owner are for the owner, on the page";
const COSTS: &str = "spends the owner's money or deletes a machine: a person does it on the page";

pub const PROJECT_GET: &str = "kepler_project_get";
pub const PROJECT_ARCHIVE: &str = "kepler_project_archive";
pub const REQUEST: &str = "kepler_request";

/// Longest a stream tool reads before it returns what it has.
pub const STREAM_MAX_SECONDS: u64 = 60;
pub const STREAM_DEFAULT_SECONDS: u64 = 5;

#[derive(Debug, Clone)]
pub struct Operation {
    pub operation_id: String,
    pub method: String,
    pub path: String,
    pub path_params: Vec<String>,
    pub query_params: Vec<String>,
    pub has_body: bool,
    pub body_required: bool,
    pub streaming: bool,
}

#[derive(Debug, Clone)]
pub enum Action {
    Operation(Operation),
    ProjectGet,
    ProjectArchive,
    Request,
}

#[derive(Debug, Clone)]
pub struct Tool {
    pub name: String,
    pub description: String,
    pub input_schema: Value,
    pub read_only: bool,
    pub destructive: bool,
    pub tag: Option<String>,
    pub action: Action,
}

impl Tool {
    /// The entry `tools/list` returns.
    pub fn to_json(&self) -> Value {
        json!({
            "name": self.name,
            "description": self.description,
            "inputSchema": self.input_schema,
            "annotations": {
                "readOnlyHint": self.read_only,
                "destructiveHint": self.destructive,
                "openWorldHint": false,
            },
        })
    }
}

const METHODS: &[&str] = &["get", "post", "put", "patch", "delete"];

/// Every tool: one per contract operation that is not excluded, then the helpers.
pub fn build(contract: &str) -> anyhow::Result<Vec<Tool>> {
    let doc: Value = serde_json::from_str(contract)?;
    let schemas = doc
        .pointer("/components/schemas")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let paths = doc
        .get("paths")
        .and_then(Value::as_object)
        .ok_or_else(|| anyhow::anyhow!("the contract has no paths"))?;

    let mut raw = Vec::new();
    for (path, item) in paths {
        for method in METHODS {
            let Some(op) = item.get(*method) else {
                continue;
            };
            let Some(id) = op.get("operationId").and_then(Value::as_str) else {
                continue;
            };
            if EXCLUDED.iter().any(|(name, _)| *name == id) {
                continue;
            }
            raw.push((path.clone(), method.to_string(), id.to_string(), op.clone()));
        }
    }

    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for (_, _, id, _) in &raw {
        *counts.entry(id.as_str()).or_default() += 1;
    }

    let mut taken = BTreeSet::new();
    let mut tools = Vec::new();
    for (path, method, id, op) in &raw {
        let base = if counts[id.as_str()] > 1 {
            format!("kepler_{id}_{}", first_segment(path))
        } else {
            format!("kepler_{id}")
        };
        let mut name = sanitize(&base);
        let mut n = 2;
        while taken.contains(&name) {
            name = sanitize(&format!("{base}_{n}"));
            n += 1;
        }
        taken.insert(name.clone());
        tools.push(operation_tool(name, path, method, id, op, &schemas));
    }

    tools.extend(helpers());
    Ok(tools)
}

fn first_segment(path: &str) -> String {
    path.trim_start_matches("/api/v1/")
        .split('/')
        .next()
        .unwrap_or("api")
        .to_string()
}

fn sanitize(name: &str) -> String {
    let mut out: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    out.truncate(64);
    out
}

fn operation_tool(
    name: String,
    path: &str,
    method: &str,
    id: &str,
    op: &Value,
    schemas: &Map<String, Value>,
) -> Tool {
    let mut used = BTreeSet::new();
    let mut properties = Map::new();
    let mut required = Vec::new();
    let mut path_params = Vec::new();
    let mut query_params = Vec::new();

    for param in op
        .get("parameters")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let Some(pname) = param.get("name").and_then(Value::as_str) else {
            continue;
        };
        let location = param.get("in").and_then(Value::as_str).unwrap_or("");
        if location != "path" && location != "query" {
            continue;
        }
        let mut schema = param.get("schema").cloned().unwrap_or_else(|| json!({}));
        rewrite_refs(&mut schema, &mut used);
        if let (Some(obj), Some(desc)) = (
            schema.as_object_mut(),
            param.get("description").and_then(Value::as_str),
        ) {
            obj.entry("description").or_insert(json!(desc));
        }
        properties.insert(pname.to_string(), schema);
        let is_required = location == "path"
            || param
                .get("required")
                .and_then(Value::as_bool)
                .unwrap_or(false);
        if is_required {
            required.push(json!(pname));
        }
        if location == "path" {
            path_params.push(pname.to_string());
        } else {
            query_params.push(pname.to_string());
        }
    }

    let body_schema = op
        .pointer("/requestBody/content/application~1json/schema")
        .cloned();
    let has_body = body_schema.is_some();
    let body_required = op
        .pointer("/requestBody/required")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if let Some(mut schema) = body_schema {
        rewrite_refs(&mut schema, &mut used);
        if let Some(obj) = schema.as_object_mut() {
            obj.entry("description").or_insert_with(|| {
                let written = op.pointer("/requestBody/description").cloned();
                written.unwrap_or_else(|| json!("JSON request body"))
            });
        }
        properties.insert("body".into(), schema);
        if body_required {
            required.push(json!("body"));
        }
    }

    let streaming = is_streaming(id, op);
    if streaming {
        properties.insert(
            "max_seconds".into(),
            json!({
                "type": "integer", "minimum": 1, "maximum": STREAM_MAX_SECONDS,
                "description": format!("How long to read the stream before returning what arrived (default {STREAM_DEFAULT_SECONDS})"),
            }),
        );
        properties.insert(
            "last_event_id".into(),
            json!({"type": "string", "description": "Resume an SSE stream after this event id"}),
        );
    }

    let mut input_schema = json!({
        "type": "object",
        "properties": properties,
        "required": required,
    });
    let defs = collect_defs(used, schemas);
    if !defs.is_empty() {
        input_schema["$defs"] = Value::Object(defs);
    }

    let summary = op
        .get("summary")
        .and_then(Value::as_str)
        .or_else(|| op.get("description").and_then(Value::as_str))
        .unwrap_or("");
    let ok_description = op
        .pointer("/responses/200/description")
        .or_else(|| op.pointer("/responses/201/description"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let upper = method.to_ascii_uppercase();
    let mut description = String::new();
    for part in [summary, ok_description] {
        if !part.is_empty() && !description.contains(part) {
            if !description.is_empty() {
                description.push_str(". ");
            }
            description.push_str(part.trim());
        }
    }
    if !description.is_empty() {
        description.push_str("\n\n");
    }
    description.push_str(&format!("{upper} {path}"));
    if streaming {
        description.push_str(" (stream: returns what arrives within max_seconds)");
    }
    let mut cut: String = description.chars().take(1000).collect();
    if cut.len() < description.len() {
        cut.push('…');
    }

    Tool {
        name,
        description: cut,
        input_schema,
        read_only: method == "get",
        destructive: method == "delete",
        tag: op
            .pointer("/tags/0")
            .and_then(Value::as_str)
            .map(str::to_string),
        action: Action::Operation(Operation {
            operation_id: id.to_string(),
            method: upper,
            path: path.to_string(),
            path_params,
            query_params,
            has_body,
            body_required,
            streaming,
        }),
    }
}

fn is_streaming(id: &str, op: &Value) -> bool {
    if id.starts_with("stream_") {
        return true;
    }
    let content = op
        .pointer("/responses/200/content")
        .and_then(Value::as_object);
    content.is_some_and(|c| {
        c.contains_key("text/event-stream")
            || (c.contains_key("text/plain") && !c.contains_key("application/json"))
    })
}

const REF_PREFIX: &str = "#/components/schemas/";

fn rewrite_refs(value: &mut Value, used: &mut BTreeSet<String>) {
    match value {
        Value::Object(map) => {
            if let Some(Value::String(reference)) = map.get_mut("$ref") {
                if let Some(name) = reference.strip_prefix(REF_PREFIX) {
                    used.insert(name.to_string());
                    *reference = format!("#/$defs/{name}");
                }
            }
            for (_, child) in map.iter_mut() {
                rewrite_refs(child, used);
            }
        }
        Value::Array(items) => items.iter_mut().for_each(|item| rewrite_refs(item, used)),
        _ => {}
    }
}

/// The component schemas the input refers to, followed through nested references.
fn collect_defs(mut pending: BTreeSet<String>, schemas: &Map<String, Value>) -> Map<String, Value> {
    let mut defs = Map::new();
    while let Some(name) = pending.pop_first() {
        if defs.contains_key(&name) {
            continue;
        }
        let mut schema = schemas.get(&name).cloned().unwrap_or_else(|| json!({}));
        let mut nested = BTreeSet::new();
        rewrite_refs(&mut schema, &mut nested);
        defs.insert(name, schema);
        pending.extend(nested.into_iter().filter(|n| !defs.contains_key(n)));
    }
    defs
}

fn helpers() -> Vec<Tool> {
    vec![
        Tool {
            name: PROJECT_GET.into(),
            description:
                "Read one project by id: the entry of GET /api/v1/projects whose id matches \
                          (the API has no single-project GET)."
                    .into(),
            input_schema: json!({
                "type": "object",
                "properties": {"project_id": {"type": "string", "description": "Project id"}},
                "required": ["project_id"],
            }),
            read_only: true,
            destructive: false,
            tag: Some("projects".into()),
            action: Action::ProjectGet,
        },
        Tool {
            name: PROJECT_ARCHIVE.into(),
            description: "Archive a project: PATCH /api/v1/projects/{project_id} with status \
                          \"archived\". It stays readable; delete_project removes it."
                .into(),
            input_schema: json!({
                "type": "object",
                "properties": {"project_id": {"type": "string", "description": "Project id"}},
                "required": ["project_id"],
            }),
            read_only: false,
            destructive: false,
            tag: Some("projects".into()),
            action: Action::ProjectArchive,
        },
        Tool {
            name: REQUEST.into(),
            description:
                "Call any /api/v1 route with the same session, for routes the contract does \
                          not list yet. Authentication and desktop routes are refused except GET."
                    .into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "method": {"type": "string", "enum": ["GET", "POST", "PUT", "PATCH", "DELETE"]},
                    "path": {"type": "string", "description": "Starts with /api/v1/, no query string"},
                    "query": {"type": "object", "description": "Query parameters", "additionalProperties": true},
                    "body": {"description": "JSON request body"},
                },
                "required": ["method", "path"],
            }),
            read_only: false,
            destructive: true,
            tag: None,
            action: Action::Request,
        },
    ]
}
