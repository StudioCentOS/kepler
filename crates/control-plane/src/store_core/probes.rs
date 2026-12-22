//! MCP probes (R7a): the HTTP `tools/list` probe from
//! `desktop/src/server/integrations/mcp.ts` and the spawn-per-probe stdio
//! probe from `mcpStdio.ts`, over a bounded safe-fetch client ported from
//! `httpClient.ts` (DNS-aware validation, no redirects, 5 MiB cap).
//!
//! Deviations from Node, deliberate: stdio servers are spawned per probe
//! instead of pooled (the pool's stats therefore read zero), and name
//! truncation is by chars where Node slices UTF-16 units.

use std::collections::HashSet;
use std::io;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use reqwest::header::{HeaderMap, HeaderValue, ACCEPT, AUTHORIZATION, CONTENT_TYPE};
use reqwest::{Client, Method};
use serde_json::{json, Map, Value};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::Child;
use tokio::sync::mpsc;

use crate::brain::plan_engine::redact_secrets;
use crate::store_core::urls::{allow_private_from_env, validate_and_resolve_external_url};

const MAX_RESPONSE_BYTES: usize = 5 * 1024 * 1024;
const MODERN_PROTOCOL_VERSION: &str = "2026-07-28";

/// Node's `SAFE_ENV_VAR_NAME`: `^[A-Z][A-Z0-9_]{1,63}$`.
pub fn is_valid_env_var_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    if bytes.len() < 2 || bytes.len() > 64 {
        return false;
    }
    if !bytes[0].is_ascii_uppercase() {
        return false;
    }
    bytes[1..]
        .iter()
        .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit() || *byte == b'_')
}

// ---------------------------------------------------------------------------
// HTTP probe
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct HttpProbeOutcome {
    pub ok: bool,
    pub latency_ms: i64,
    pub tools: Vec<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone)]
struct SafeResponse {
    ok: bool,
    status: u16,
    headers: HeaderMap,
    text: String,
    error: Option<String>,
}

async fn safe_request(
    client: &Client,
    allow_private: bool,
    method: Method,
    raw_url: &str,
    headers: HeaderMap,
    body: Option<String>,
    timeout: Duration,
) -> SafeResponse {
    let (url, _resolved) = match validate_and_resolve_external_url(raw_url, allow_private).await {
        Ok(resolved) => resolved,
        Err(error) => {
            return SafeResponse {
                ok: false,
                status: 0,
                headers: HeaderMap::new(),
                text: String::new(),
                error: Some(error),
            };
        }
    };
    let mut request = client
        .request(method, url.as_str())
        .headers(headers)
        .timeout(timeout);
    if let Some(body) = body {
        request = request.body(body);
    }
    let mut response = match request.send().await {
        Ok(response) => response,
        Err(error) => {
            return SafeResponse {
                ok: false,
                status: 0,
                headers: HeaderMap::new(),
                text: String::new(),
                error: Some(error.to_string()),
            };
        }
    };
    let status = response.status().as_u16();
    let response_headers = response.headers().clone();
    let mut bytes: Vec<u8> = Vec::new();
    loop {
        match response.chunk().await {
            Ok(Some(chunk)) => {
                if bytes.len() + chunk.len() > MAX_RESPONSE_BYTES {
                    return SafeResponse {
                        ok: false,
                        status: 0,
                        headers: HeaderMap::new(),
                        text: String::new(),
                        error: Some(format!(
                            "Response exceeded {MAX_RESPONSE_BYTES} byte safety cap"
                        )),
                    };
                }
                bytes.extend_from_slice(&chunk);
            }
            Ok(None) => break,
            Err(error) => {
                return SafeResponse {
                    ok: false,
                    status: 0,
                    headers: HeaderMap::new(),
                    text: String::new(),
                    error: Some(error.to_string()),
                };
            }
        }
    }
    let ok = (200..300).contains(&status);
    SafeResponse {
        ok,
        status,
        headers: response_headers,
        text: String::from_utf8_lossy(&bytes).into_owned(),
        error: if ok {
            None
        } else {
            Some(format!("HTTP {status}"))
        },
    }
}

/// Node `responseFor`: find the JSON-RPC reply for `id`, across a plain JSON
/// body or an SSE stream of `data:` events.
fn response_for(response: &SafeResponse, id: i64) -> Option<Value> {
    if response.text.is_empty() {
        return None;
    }
    let is_event_stream = response
        .headers
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.contains("text/event-stream"));
    let messages: Vec<String> = if is_event_stream {
        let normalized = response.text.replace("\r\n", "\n");
        normalized
            .split("\n\n")
            .map(|event| {
                event
                    .lines()
                    .filter(|line| line.starts_with("data:"))
                    .map(|line| line[5..].trim_start().to_string())
                    .collect::<Vec<String>>()
                    .join("\n")
            })
            .collect()
    } else {
        vec![response.text.clone()]
    };
    for message in messages {
        if let Ok(reply) = serde_json::from_str::<Value>(&message) {
            if json_id_equals(&reply, id) {
                return Some(reply);
            }
        }
    }
    None
}

fn json_id_equals(value: &Value, id: i64) -> bool {
    match value.get("id") {
        Some(Value::Number(number)) => {
            number.as_i64() == Some(id)
                || number.as_u64() == u64::try_from(id).ok()
                || number.as_f64().is_some_and(|parsed| parsed == id as f64)
        }
        _ => false,
    }
}

/// Node `toolNames`: string tool names truncated to 160 chars, deduped in
/// order, capped at 100. `None` when the reply carries no tools array.
fn tool_names(reply: Option<&Value>) -> Option<Vec<String>> {
    let tools = reply?.get("result")?.get("tools")?.as_array()?;
    let mut seen: HashSet<String> = HashSet::new();
    let mut names: Vec<String> = Vec::new();
    for item in tools {
        let Some(name) = item.get("name").and_then(Value::as_str) else {
            continue;
        };
        let truncated: String = name.chars().take(160).collect();
        if seen.insert(truncated.clone()) {
            names.push(truncated);
            if names.len() >= 100 {
                break;
            }
        }
    }
    Some(names)
}

fn http_failed(
    started: Instant,
    method: &str,
    response: &SafeResponse,
    reply: Option<&Value>,
) -> HttpProbeOutcome {
    let error = reply
        .and_then(|value| value.get("error"))
        .and_then(|error| error.get("message"))
        .and_then(Value::as_str)
        .map(str::to_string)
        .or_else(|| response.error.clone())
        .unwrap_or_else(|| {
            if response.ok {
                format!("MCP {method} returned an invalid response.")
            } else {
                format!("MCP {method} returned HTTP {}.", response.status)
            }
        });
    HttpProbeOutcome {
        ok: false,
        latency_ms: started.elapsed().as_millis() as i64,
        tools: Vec::new(),
        error: Some(redact_secrets(&error)),
    }
}

fn legacy_body(method: &str, params: Value, id: Option<i64>) -> String {
    let mut map = Map::new();
    map.insert("jsonrpc".to_string(), json!("2.0"));
    map.insert("method".to_string(), json!(method));
    if let Some(id) = id {
        map.insert("id".to_string(), json!(id));
    }
    map.insert("params".to_string(), params);
    Value::Object(map).to_string()
}

/// Node `probeMcpServer`: modern `tools/list` (id 3) first; on any miss, the
/// legacy initialize handshake (2025-11-25 requested, negotiated version
/// honoured), `notifications/initialized`, then `tools/list` (id 2), with
/// the session DELETE sent in a finally.
pub async fn probe_mcp_server(endpoint_url: &str, token: Option<&str>) -> HttpProbeOutcome {
    let started = Instant::now();
    let client = match Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
    {
        Ok(client) => client,
        Err(error) => {
            return HttpProbeOutcome {
                ok: false,
                latency_ms: started.elapsed().as_millis() as i64,
                tools: Vec::new(),
                error: Some(redact_secrets(&error.to_string())),
            };
        }
    };
    let allow_private = allow_private_from_env();
    let timeout = Duration::from_secs(7);
    let mut headers = HeaderMap::new();
    headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    headers.insert(
        ACCEPT,
        HeaderValue::from_static("application/json, text/event-stream"),
    );
    if let Some(token) = token.filter(|value| !value.is_empty()) {
        if let Ok(value) = HeaderValue::from_str(&format!("Bearer {token}")) {
            headers.insert(AUTHORIZATION, value);
        }
    }
    let endpoint = endpoint_url.trim();

    // Modern negotiation: a bare tools/list carrying the protocol version in
    // headers and `_meta`, no session needed.
    let mut modern_headers = headers.clone();
    modern_headers.insert(
        "MCP-Protocol-Version",
        HeaderValue::from_static(MODERN_PROTOCOL_VERSION),
    );
    modern_headers.insert("Mcp-Method", HeaderValue::from_static("tools/list"));
    let modern_body = json!({
        "jsonrpc": "2.0",
        "method": "tools/list",
        "id": 3,
        "params": {
            "_meta": {
                "io.modelcontextprotocol/protocolVersion": MODERN_PROTOCOL_VERSION,
                "io.modelcontextprotocol/clientCapabilities": {},
            }
        }
    })
    .to_string();
    let modern = safe_request(
        &client,
        allow_private,
        Method::POST,
        endpoint,
        modern_headers,
        Some(modern_body),
        timeout,
    )
    .await;
    let modern_tools = if modern.ok {
        tool_names(response_for(&modern, 3).as_ref())
    } else {
        None
    };
    if let Some(tools) = modern_tools {
        return HttpProbeOutcome {
            ok: true,
            latency_ms: started.elapsed().as_millis() as i64,
            tools,
            error: None,
        };
    }

    let init = safe_request(
        &client,
        allow_private,
        Method::POST,
        endpoint,
        headers.clone(),
        Some(legacy_body(
            "initialize",
            json!({
                "protocolVersion": "2025-11-25",
                "capabilities": {},
                "clientInfo": { "name": "Kepler", "version": "0.1" },
            }),
            Some(1),
        )),
        timeout,
    )
    .await;
    let init_reply = response_for(&init, 1);
    let negotiated = init_reply
        .as_ref()
        .and_then(|value| value.get("result"))
        .and_then(|result| result.get("protocolVersion"))
        .and_then(Value::as_str)
        .map(str::to_string);
    let negotiated_ok = negotiated
        .as_deref()
        .is_some_and(|version| ["2025-11-25", "2025-06-18", "2025-03-26"].contains(&version));
    if !init.ok || !negotiated_ok {
        return http_failed(started, "initialize", &init, init_reply.as_ref());
    }
    let negotiated = negotiated.expect("checked above");
    if let Ok(value) = HeaderValue::from_str(&negotiated) {
        headers.insert("MCP-Protocol-Version", value);
    }
    let session_id = init
        .headers
        .get("mcp-session-id")
        .and_then(|value| value.to_str().ok())
        .map(str::to_string);
    if let Some(session) = &session_id {
        if let Ok(value) = HeaderValue::from_str(session) {
            headers.insert("MCP-Session-Id", value);
        }
    }

    let outcome = async {
        let initialized = safe_request(
            &client,
            allow_private,
            Method::POST,
            endpoint,
            headers.clone(),
            Some(legacy_body("notifications/initialized", json!({}), None)),
            timeout,
        )
        .await;
        if !initialized.ok {
            return http_failed(started, "notifications/initialized", &initialized, None);
        }
        let list = safe_request(
            &client,
            allow_private,
            Method::POST,
            endpoint,
            headers.clone(),
            Some(legacy_body("tools/list", json!({}), Some(2))),
            timeout,
        )
        .await;
        let list_reply = response_for(&list, 2);
        match tool_names(list_reply.as_ref()) {
            Some(tools) if list.ok => HttpProbeOutcome {
                ok: true,
                latency_ms: started.elapsed().as_millis() as i64,
                tools,
                error: None,
            },
            _ => http_failed(started, "tools/list", &list, list_reply.as_ref()),
        }
    }
    .await;

    // The finally in Node: close the session whatever happened above.
    if session_id.is_some() {
        let _ = safe_request(
            &client,
            allow_private,
            Method::DELETE,
            endpoint,
            headers,
            None,
            Duration::from_secs(2),
        )
        .await;
    }
    outcome
}

// ---------------------------------------------------------------------------
// Stdio probe
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct StdioProbeOutcome {
    pub ok: bool,
    pub latency_ms: i64,
    pub tools: Vec<String>,
    pub error: Option<String>,
}

/// How long a server has for its first word. `npx` and `uvx` download it the first time, and stopping them
/// half way makes every later try start from the beginning.
const FIRST_START_MS: u64 = 90_000;
/// How long a whole check of a server on this machine can last.
pub const STDIO_PROBE_LIMIT: Duration = Duration::from_secs(100);

const ALLOWED_STDIO_EXECUTABLES: [&str; 5] = ["npx", "node", "uvx", "python3", "docker"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedStdioCommand {
    pub executable: String,
    pub args: Vec<String>,
}

/// Node `parseSafeStdioCommand`: shell-free tokenising with quote support,
/// metacharacter rejection, and an executable allowlist.
pub fn parse_safe_stdio_command(command: &str) -> Result<ParsedStdioCommand, String> {
    let trimmed = command.trim();
    if trimmed.is_empty() {
        return Err("Stdio MCP command is empty.".to_string());
    }
    if trimmed.chars().any(|ch| {
        matches!(
            ch,
            ';' | '&' | '|' | '`' | '$' | '<' | '>' | '\\' | '\r' | '\n' | '\0'
        )
    }) {
        return Err("Stdio MCP command contains disallowed shell metacharacters.".to_string());
    }
    let mut tokens: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    for ch in trimmed.chars() {
        if let Some(open) = quote {
            if ch == open {
                quote = None;
            } else {
                current.push(ch);
            }
            continue;
        }
        if ch == '"' || ch == '\'' {
            quote = Some(ch);
            continue;
        }
        if ch.is_whitespace() {
            if !current.is_empty() {
                tokens.push(std::mem::take(&mut current));
            }
            continue;
        }
        current.push(ch);
    }
    if quote.is_some() {
        return Err("Unclosed quote in stdio MCP command.".to_string());
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    if tokens.is_empty() {
        return Err("Stdio MCP command has no executable.".to_string());
    }
    let executable = tokens.remove(0);
    if !ALLOWED_STDIO_EXECUTABLES.contains(&executable.as_str()) {
        return Err(format!(
            "Executable \"{executable}\" is not in the safe MCP stdio allowlist ({}).",
            ALLOWED_STDIO_EXECUTABLES.join(", ")
        ));
    }
    Ok(ParsedStdioCommand {
        executable,
        args: tokens,
    })
}

/// Node `buildSanitizedEnv`: a minimal environment (PATH/HOME/NODE_ENV/
/// NO_COLOR plus the two cache passthroughs) with the secret placed under
/// its validated env var name, or `MCP_API_KEY`.
pub fn build_sanitized_env(
    secret: Option<&str>,
    secret_env_var: Option<&str>,
) -> Vec<(String, String)> {
    let env_or = |name: &str, default: &str| -> String {
        std::env::var(name)
            .ok()
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| default.to_string())
    };
    let mut env: Vec<(String, String)> = vec![
        (
            "PATH".to_string(),
            env_or("PATH", "/usr/local/bin:/usr/bin:/bin"),
        ),
        ("HOME".to_string(), env_or("HOME", "/tmp")),
        ("NODE_ENV".to_string(), env_or("NODE_ENV", "production")),
        ("NO_COLOR".to_string(), "1".to_string()),
    ];
    for name in ["XDG_CACHE_HOME", "npm_config_cache"] {
        if let Some(value) = std::env::var(name).ok().filter(|value| !value.is_empty()) {
            env.push((name.to_string(), value));
        }
    }
    if let Some(secret) = secret.filter(|value| !value.is_empty()) {
        let var_name = secret_env_var
            .filter(|name| is_valid_env_var_name(name))
            .unwrap_or("MCP_API_KEY");
        env.push((var_name.to_string(), secret.to_string()));
    }
    env
}

fn stderr_snapshot(buffer: &Arc<Mutex<String>>) -> String {
    buffer.lock().map(|guard| guard.clone()).unwrap_or_default()
}

fn stderr_tail(buffer: &Arc<Mutex<String>>) -> String {
    let snapshot = stderr_snapshot(buffer);
    let head: String = snapshot.chars().take(240).collect();
    redact_secrets(&head)
}

fn push_stderr(buffer: &Arc<Mutex<String>>, text: &str) {
    if let Ok(mut guard) = buffer.lock() {
        guard.push_str(text);
        let count = guard.chars().count();
        if count > 4000 {
            let drain: String = guard.chars().skip(count - 4000).collect();
            *guard = drain;
        }
    }
}

fn exited_message(code: Option<i32>, buffer: &Arc<Mutex<String>>) -> String {
    let code_text = code
        .map(|value| value.to_string())
        .unwrap_or_else(|| "unknown".to_string());
    let mut message = format!("MCP stdio process exited (code={code_text})");
    if !stderr_snapshot(buffer).is_empty() {
        message.push_str(&format!(": {}", stderr_tail(buffer)));
    }
    message
}

/// One JSON-RPC request against the spawned server, with Node's per-request
/// timeout clamp (1500-25000 ms) and stderr-tail diagnostics. Matching is by
/// numeric id; other messages are skipped, as in Node.
#[allow(clippy::too_many_arguments)]
async fn stdio_send_request(
    child: &mut Child,
    stdin: &mut tokio::process::ChildStdin,
    receiver: &mut mpsc::Receiver<Value>,
    stderr_buffer: &Arc<Mutex<String>>,
    next_id: &mut i64,
    method: &str,
    params: Value,
    timeout_ms: u64,
) -> Result<Value, String> {
    match child.try_wait() {
        Ok(Some(_)) => return Err("MCP stdio process is not running.".to_string()),
        Ok(None) => {}
        Err(error) => return Err(error.to_string()),
    }
    let id = *next_id;
    *next_id += 1;
    let bounded_timeout = timeout_ms.max(1500);
    let line = format!(
        "{}\n",
        json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params })
    );
    stdin
        .write_all(line.as_bytes())
        .await
        .map_err(|error| error.to_string())?;
    let _ = stdin.flush().await;
    let started = Instant::now();
    loop {
        if started.elapsed() >= Duration::from_millis(bounded_timeout) {
            let mut message =
                format!("MCP stdio request \"{method}\" timed out after {bounded_timeout}ms");
            if !stderr_snapshot(stderr_buffer).is_empty() {
                message.push_str(&format!(": {}", stderr_tail(stderr_buffer)));
            }
            return Err(message);
        }
        match child.try_wait() {
            Ok(Some(status)) => {
                return Err(exited_message(status.code(), stderr_buffer));
            }
            Ok(None) => {}
            Err(error) => return Err(error.to_string()),
        }
        match tokio::time::timeout(Duration::from_millis(10), receiver.recv()).await {
            Ok(Some(message)) => {
                if json_id_equals(&message, id) {
                    return Ok(message);
                }
            }
            Ok(None) => {
                let code = child.wait().await.ok().and_then(|status| status.code());
                return Err(exited_message(code, stderr_buffer));
            }
            Err(_) => {}
        }
    }
}

/// Node `probeMcpStdioServer` without the pool: spawn, initialize
/// (2025-03-26, clientInfo kepler-command-center/1.0.0),
/// `notifications/initialized`, `tools/list`, then kill the child.
pub async fn probe_mcp_stdio_server(
    command: &str,
    secret: Option<&str>,
    secret_env_var: Option<&str>,
    timeout_ms: u64,
) -> StdioProbeOutcome {
    let started = Instant::now();
    let parsed = match parse_safe_stdio_command(command) {
        Ok(parsed) => parsed,
        Err(error) => {
            return StdioProbeOutcome {
                ok: false,
                latency_ms: 0,
                tools: Vec::new(),
                error: Some(error),
            };
        }
    };
    let mut cmd = tokio::process::Command::new(&parsed.executable);
    cmd.args(&parsed.args)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true)
        .env_clear()
        .envs(build_sanitized_env(secret, secret_env_var));
    let mut child = match cmd.spawn() {
        Ok(child) => child,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return StdioProbeOutcome {
                ok: false,
                latency_ms: started.elapsed().as_millis() as i64,
                tools: Vec::new(),
                error: Some(format!(
                    "Binary \"{}\" is not installed on this host.",
                    parsed.executable
                )),
            };
        }
        Err(error) => {
            return StdioProbeOutcome {
                ok: false,
                latency_ms: started.elapsed().as_millis() as i64,
                tools: Vec::new(),
                error: Some(redact_secrets(&error.to_string())),
            };
        }
    };
    let mut stdin = match child.stdin.take() {
        Some(stdin) => stdin,
        None => {
            return StdioProbeOutcome {
                ok: false,
                latency_ms: started.elapsed().as_millis() as i64,
                tools: Vec::new(),
                error: Some("MCP stdio process is not running.".to_string()),
            };
        }
    };
    let stdout = child.stdout.take().expect("stdout piped");
    let stderr = child.stderr.take().expect("stderr piped");

    let stderr_buffer = Arc::new(Mutex::new(String::new()));
    let stderr_task_buffer = Arc::clone(&stderr_buffer);
    let stderr_task = tokio::spawn(async move {
        let mut reader = BufReader::new(stderr);
        let mut chunk = [0u8; 1024];
        loop {
            match reader.read(&mut chunk).await {
                Ok(0) | Err(_) => break,
                Ok(read) => {
                    push_stderr(
                        &stderr_task_buffer,
                        &String::from_utf8_lossy(&chunk[..read]),
                    );
                }
            }
        }
    });
    let (sender, mut receiver) = mpsc::channel::<Value>(64);
    let stdout_task = tokio::spawn(async move {
        let mut reader = BufReader::new(stdout);
        loop {
            let mut line = String::new();
            match reader.read_line(&mut line).await {
                Ok(0) | Err(_) => break,
                Ok(_) => {
                    let trimmed = line.trim();
                    if !trimmed.starts_with('{') {
                        continue;
                    }
                    if let Ok(message) = serde_json::from_str::<Value>(trimmed) {
                        if message.get("id").and_then(Value::as_i64).is_some()
                            || message.get("id").and_then(Value::as_u64).is_some()
                        {
                            let _ = sender.send(message).await;
                        }
                    }
                }
            }
        }
    });

    let outcome = probe_stdio_with_child(
        &mut child,
        &mut stdin,
        &mut receiver,
        &stderr_buffer,
        timeout_ms.max(FIRST_START_MS),
    )
    .await;
    let _ = child.kill().await;
    stderr_task.abort();
    stdout_task.abort();
    let latency_ms = started.elapsed().as_millis() as i64;
    match outcome {
        Ok(tools) => StdioProbeOutcome {
            ok: true,
            latency_ms,
            tools,
            error: None,
        },
        Err(error) => StdioProbeOutcome {
            ok: false,
            latency_ms,
            tools: Vec::new(),
            error: Some(redact_secrets(&error)),
        },
    }
}

async fn probe_stdio_with_child(
    child: &mut Child,
    stdin: &mut tokio::process::ChildStdin,
    receiver: &mut mpsc::Receiver<Value>,
    stderr_buffer: &Arc<Mutex<String>>,
    timeout_ms: u64,
) -> Result<Vec<String>, String> {
    let mut next_id: i64 = 1;
    let init = stdio_send_request(
        child,
        stdin,
        receiver,
        stderr_buffer,
        &mut next_id,
        "initialize",
        json!({
            "protocolVersion": "2025-03-26",
            "capabilities": {},
            "clientInfo": { "name": "kepler-command-center", "version": "1.0.0" },
        }),
        timeout_ms,
    )
    .await?;
    if let Some(error) = init.get("error") {
        let message = error
            .get("message")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .unwrap_or("MCP stdio initialize failed.");
        return Err(message.to_string());
    }
    let _ = stdin
        .write_all(
            b"{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\",\"params\":{}}\n",
        )
        .await;
    let _ = stdin.flush().await;
    let tools_resp = stdio_send_request(
        child,
        stdin,
        receiver,
        stderr_buffer,
        &mut next_id,
        "tools/list",
        json!({}),
        timeout_ms,
    )
    .await?;
    if let Some(error) = tools_resp.get("error") {
        let message = error
            .get("message")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .unwrap_or("MCP stdio tools/list returned an error.");
        return Err(message.to_string());
    }
    let tools = tools_resp
        .get("result")
        .and_then(|result| result.get("tools"))
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item.get("name").and_then(Value::as_str))
                .map(str::to_string)
                .collect::<Vec<String>>()
        })
        .unwrap_or_default();
    Ok(tools)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stdio_command_parse_table() {
        let parsed = parse_safe_stdio_command("npx -y chrome-devtools-mcp@latest").expect("parse");
        assert_eq!(parsed.executable, "npx");
        assert_eq!(parsed.args, vec!["-y", "chrome-devtools-mcp@latest"]);
        let parsed = parse_safe_stdio_command("python3 /tmp/fixture.py").expect("parse");
        assert_eq!(parsed.executable, "python3");
        assert_eq!(parsed.args, vec!["/tmp/fixture.py"]);
        // Quotes group one argument, mid-token or whole.
        let parsed = parse_safe_stdio_command("python3 \"my script.py\"").expect("parse");
        assert_eq!(parsed.args, vec!["my script.py"]);
        let parsed =
            parse_safe_stdio_command("node '/path/with space/server.js' --flag").expect("parse");
        assert_eq!(parsed.args, vec!["/path/with space/server.js", "--flag"]);
        // Errors mirror Node strings.
        assert_eq!(
            parse_safe_stdio_command("").unwrap_err(),
            "Stdio MCP command is empty."
        );
        assert_eq!(
            parse_safe_stdio_command("  ").unwrap_err(),
            "Stdio MCP command is empty."
        );
        for bad in [
            "npx foo; rm -rf /",
            "npx foo | cat",
            "npx $(whoami)",
            "npx a`b`",
            "npx a\\b",
        ] {
            assert_eq!(
                parse_safe_stdio_command(bad).unwrap_err(),
                "Stdio MCP command contains disallowed shell metacharacters.",
                "{bad}"
            );
        }
        assert_eq!(
            parse_safe_stdio_command("python3 \"unclosed").unwrap_err(),
            "Unclosed quote in stdio MCP command."
        );
        assert_eq!(
            parse_safe_stdio_command("bash -c id").unwrap_err(),
            "Executable \"bash\" is not in the safe MCP stdio allowlist (npx, node, uvx, python3, docker)."
        );
        assert_eq!(
            parse_safe_stdio_command("/usr/bin/python3 x.py").unwrap_err(),
            "Executable \"/usr/bin/python3\" is not in the safe MCP stdio allowlist (npx, node, uvx, python3, docker)."
        );
    }

    #[test]
    fn env_var_name_table() {
        for valid in [
            "GITHUB_TOKEN",
            "A1",
            "AB",
            "STRIPE_SECRET_KEY",
            &"A".repeat(2),
            &format!("A{}", "B".repeat(63)),
        ] {
            assert!(is_valid_env_var_name(valid), "{valid}");
        }
        for invalid in [
            "",
            "A",
            "aB",
            "1ABC",
            "_ABC",
            "A-B",
            "A B",
            "GITHUB-TOKEN",
            &format!("A{}", "B".repeat(64)),
        ] {
            assert!(!is_valid_env_var_name(invalid), "{invalid}");
        }
    }

    #[test]
    fn sanitized_env_places_secret() {
        let env = build_sanitized_env(Some("sekret"), Some("MY_TOKEN"));
        assert!(env.iter().any(|(k, v)| k == "MY_TOKEN" && v == "sekret"));
        assert!(env.iter().any(|(k, v)| k == "NO_COLOR" && v == "1"));
        assert!(env.iter().any(|(k, _)| k == "PATH"));
        // Invalid names fall back to MCP_API_KEY; no secret, no entry.
        let env = build_sanitized_env(Some("sekret"), Some("lowercase"));
        assert!(env.iter().any(|(k, v)| k == "MCP_API_KEY" && v == "sekret"));
        let env = build_sanitized_env(None, Some("MY_TOKEN"));
        assert!(!env
            .iter()
            .any(|(k, _)| k == "MY_TOKEN" || k == "MCP_API_KEY"));
    }

    #[test]
    fn response_for_reads_json_and_sse() {
        let mut headers = HeaderMap::new();
        headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
        let plain = SafeResponse {
            ok: true,
            status: 200,
            headers,
            text: "{\"jsonrpc\":\"2.0\",\"id\":3,\"result\":{\"tools\":[]}}".to_string(),
            error: None,
        };
        assert!(response_for(&plain, 3).is_some());
        assert!(response_for(&plain, 2).is_none());

        let mut headers = HeaderMap::new();
        headers.insert(CONTENT_TYPE, HeaderValue::from_static("text/event-stream"));
        let sse = SafeResponse {
            ok: true,
            status: 200,
            headers,
            text: "event: message\ndata: {\"jsonrpc\":\"2.0\",\"id\":99,\"result\":{}}\n\ndata: {\"jsonrpc\":\"2.0\",\"id\":3,\"result\":{\"tools\":[{\"name\":\"t\"}]}}\n\n".to_string(),
            error: None,
        };
        let reply = response_for(&sse, 3).expect("sse reply");
        assert_eq!(reply["result"]["tools"][0]["name"], "t");
    }

    #[test]
    fn tool_names_truncate_dedupe_and_cap() {
        let long = "x".repeat(200);
        let reply = json!({
            "result": { "tools": [
                { "name": long },
                { "name": "short" },
                { "name": "short" },
                { "name": 42 },
                "not-an-object",
                { "other": true },
            ]}
        });
        let names = tool_names(Some(&reply)).expect("names");
        assert_eq!(names.len(), 2);
        assert_eq!(names[0].chars().count(), 160);
        assert_eq!(names[1], "short");
        assert!(tool_names(Some(&json!({ "result": {} }))).is_none());
        assert!(tool_names(None).is_none());
    }
}
