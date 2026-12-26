//! Wrapper around the Herdr local socket API (protocol 22).
//!
//! Every request is a newline-delimited JSON object
//! `{"id","method","params"}` sent over a Unix stream socket
//! (`HERDR_SOCKET_PATH` or `~/.config/herdr/herdr.sock`). Responses are
//! `{"id","result":...}` or `{"id","error":{...}}` lines. Each call carries
//! its own timeout.
//!
//! The CLI (`herdr --machine <label>`) is only a fallback for remote
//! targets; local runs use the socket.

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;

/// How many half seconds a new pane gets to show its shell before an agent is started in it.
const PANE_READY_WAIT: u32 = 20;

/// How many seconds a first prompt waits for a freshly started CLI to become an active agent.
const PROMPT_START_WAIT: u32 = 40;

use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;

use crate::error::{Error, Result};

/// Information about a worktree returned by `worktree.list` / `worktree.create`.
#[derive(Debug, Clone, serde::Deserialize)]
pub struct WorktreeInfo {
    pub path: String,
    pub label: String,
    #[serde(default)]
    pub branch: Option<String>,
    #[serde(default)]
    pub is_bare: bool,
    #[serde(default)]
    pub is_detached: bool,
    #[serde(default)]
    pub is_prunable: bool,
    #[serde(default)]
    pub is_linked_worktree: bool,
    #[serde(default)]
    pub open_workspace_id: Option<String>,
}

/// Information about a pane returned by `agent.get` / `pane.get`.
#[derive(Debug, Clone, serde::Deserialize)]
pub struct PaneInfo {
    pub pane_id: String,
    pub workspace_id: String,
    pub tab_id: String,
    #[serde(default)]
    pub agent: Option<String>,
    #[serde(default)]
    pub agent_status: Option<String>,
    #[serde(default)]
    pub focused: bool,
    #[serde(default)]
    pub cwd: Option<String>,
    #[serde(default)]
    pub revision: u64,
}

/// Result of `agent.start`.
///
/// Herdr 0.9 answers with the agent as an object (`result.agent.pane_id`, `.name`, `.agent_status`);
/// older builds put `pane_id` and the agent name at the top. Both are read.
#[derive(Debug, Clone)]
pub struct AgentStartResult {
    pub pane_id: String,
    pub agent: Option<String>,
    pub agent_status: Option<String>,
}

impl<'de> serde::Deserialize<'de> for AgentStartResult {
    fn deserialize<D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Self, D::Error> {
        let value = serde_json::Value::deserialize(deserializer)?;
        let text = |v: Option<&serde_json::Value>| {
            v.and_then(serde_json::Value::as_str).map(str::to_string)
        };
        let object = value.get("agent").filter(|agent| agent.is_object());
        let pane_id = text(value.get("pane_id"))
            .or_else(|| text(object.and_then(|agent| agent.get("pane_id"))))
            .ok_or_else(|| serde::de::Error::custom("agent.start answered without a pane id"))?;
        let agent =
            text(object.and_then(|agent| agent.get("name"))).or_else(|| text(value.get("agent")));
        let agent_status = text(value.get("agent_status"))
            .or_else(|| text(object.and_then(|agent| agent.get("agent_status"))));
        Ok(Self {
            pane_id,
            agent,
            agent_status,
        })
    }
}

/// Result of `agent.read`.
#[derive(Debug, Clone, serde::Deserialize)]
pub struct PaneReadResult {
    pub pane_id: String,
    pub workspace_id: String,
    pub tab_id: String,
    pub text: String,
    #[serde(default)]
    pub truncated: bool,
    #[serde(default)]
    pub revision: u64,
}

/// Result of `worktree.create`.
#[derive(Debug, Clone, serde::Deserialize)]
pub struct WorktreeCreateResult {
    pub worktree: WorktreeInfo,
    pub workspace_id: String,
    pub tab_id: String,
    #[serde(default)]
    pub root_pane: Option<RootPaneInfo>,
}

/// A root pane opened for a worktree.
#[derive(Debug, Clone, serde::Deserialize)]
pub struct RootPaneInfo {
    pub pane_id: String,
    pub workspace_id: String,
    pub tab_id: String,
    #[serde(default)]
    pub agent: Option<String>,
    #[serde(default)]
    pub agent_status: Option<String>,
}

/// A client connected to the Herdr socket API.
#[derive(Debug, Clone)]
pub struct Herdr {
    socket_path: PathBuf,
    timeout: Duration,
}

impl Herdr {
    /// Connect to the Herdr socket at the default location, honoring
    /// `HERDR_SOCKET_PATH` when set.
    pub fn new() -> Result<Self> {
        let socket_path = std::env::var("HERDR_SOCKET_PATH")
            .map(PathBuf::from)
            .unwrap_or_else(|_| {
                std::env::var("HOME")
                    .map(|h| PathBuf::from(h).join(".config/herdr/herdr.sock"))
                    .unwrap_or_else(|_| PathBuf::from("/tmp/herdr.sock"))
            });
        Ok(Self {
            socket_path,
            timeout: Duration::from_secs(30),
        })
    }

    /// Connect to an explicit socket path (the caller resolved it, for
    /// example from `HERDR_SOCKET_PATH` with Node's sanitizing rules).
    pub fn with_socket_path(socket_path: impl Into<PathBuf>) -> Self {
        Self {
            socket_path: socket_path.into(),
            timeout: Duration::from_secs(30),
        }
    }

    /// The socket path this client connects to.
    pub fn socket_path(&self) -> &PathBuf {
        &self.socket_path
    }

    /// Set the per-request timeout.
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Send a request and parse the typed response.
    async fn request<
        P: Serialize + Send + Sync + 'static,
        T: DeserializeOwned + Send + Sync + 'static,
    >(
        &self,
        method: &str,
        params: &P,
    ) -> Result<T> {
        let socket_path = self.socket_path.clone();
        let timeout = self.timeout;
        let method_owned = method.to_string();
        let method_owned_for_unwrap = method.to_string();
        let mut params = serde_json::to_value(params).map_err(Error::HerdrJson)?;
        if params.is_null() {
            // Herdr 0.9 reads an object even when a method takes nothing, and refuses `null`.
            params = serde_json::json!({});
        }
        let request_json = serde_json::to_string(&serde_json::json!({
            "id": uuid::Uuid::new_v4().to_string(),
            "method": method,
            "params": params,
        }))
        .map_err(Error::HerdrJson)?;

        tokio::time::timeout(timeout, async move {
            let mut stream =
                UnixStream::connect(&socket_path)
                    .await
                    .map_err(|source| Error::Herdr {
                        subcommand: method_owned.clone(),
                        message: format!("failed to connect: {source}"),
                    })?;

            stream
                .write_all(request_json.as_bytes())
                .await
                .map_err(|source| Error::Herdr {
                    subcommand: method_owned.clone(),
                    message: format!("failed to write request: {source}"),
                })?;
            stream
                .write_all(b"\n")
                .await
                .map_err(|source| Error::Herdr {
                    subcommand: method_owned.clone(),
                    message: format!("failed to write newline: {source}"),
                })?;
            stream.flush().await.map_err(|source| Error::Herdr {
                subcommand: method_owned.clone(),
                message: format!("failed to flush: {source}"),
            })?;
            stream.shutdown().await.map_err(|source| Error::Herdr {
                subcommand: method_owned.clone(),
                message: format!("failed to shutdown: {source}"),
            })?;

            // Read the response line.
            let mut reader = BufReader::new(stream);
            let mut line_buf = String::new();
            AsyncBufReadExt::read_line(&mut reader, &mut line_buf)
                .await
                .map_err(|source| Error::Herdr {
                    subcommand: method_owned.clone(),
                    message: format!("failed to read response: {source}"),
                })?;
            if line_buf.is_empty() {
                return Err(Error::Herdr {
                    subcommand: method_owned,
                    message: "herdr closed the connection without a response".to_string(),
                });
            }

            let value: serde_json::Value =
                serde_json::from_str(&line_buf).map_err(Error::HerdrJson)?;
            if let Some(err) = value
                .get("error")
                .and_then(|e| serde_json::from_value::<HerdrError>(e.clone()).ok())
            {
                return Err(Error::Herdr {
                    subcommand: method_owned.clone(),
                    message: format!("{}: {}", err.code, err.message),
                });
            }
            let result = value.get("result").ok_or_else(|| Error::Herdr {
                subcommand: method_owned,
                message: "response contained neither result nor error".to_string(),
            })?;
            serde_json::from_value(unwrap_result(&method_owned_for_unwrap, result))
                .map_err(Error::HerdrJson)
        })
        .await
        .map_err(|_| Error::Herdr {
            subcommand: method.to_string(),
            message: "request timed out".to_string(),
        })?
    }

    /// List known worktrees.
    pub async fn worktree_list(&self) -> Result<Vec<WorktreeInfo>> {
        let result: WorktreeListResult = self.request("worktree.list", &EmptyParams).await?;
        Ok(result.worktrees)
    }

    /// Create a git worktree and open a Herdr workspace for it.
    pub async fn worktree_create(
        &self,
        path: &str,
        branch: &str,
        label: &str,
        cwd: Option<&str>,
    ) -> Result<WorktreeCreateResult> {
        let mut params: HashMap<String, serde_json::Value> = HashMap::new();
        params.insert("path".to_string(), serde_json::json!(path));
        params.insert("branch".to_string(), serde_json::json!(branch));
        params.insert("label".to_string(), serde_json::json!(label));
        params.insert("focus".to_string(), serde_json::json!(false));
        if let Some(cwd) = cwd {
            params.insert("cwd".to_string(), serde_json::json!(cwd));
        }
        self.request("worktree.create", &params).await
    }

    /// Start an agent in an existing pane.
    pub async fn agent_start(
        &self,
        name: &str,
        kind: &str,
        pane_id: &str,
        engine_args: &[String],
    ) -> Result<AgentStartResult> {
        let params = serde_json::json!({
            "name": name,
            "kind": kind,
            "pane_id": pane_id,
            "args": engine_args,
        });
        // A pane that was just opened is not a shell yet while its prompt is still being drawn:
        // Herdr refuses to start an agent in it. Give it a few seconds before giving up.
        let mut waited = 0;
        loop {
            match self.request("agent.start", &params).await {
                Err(error)
                    if waited < PANE_READY_WAIT
                        && error.to_string().contains("agent_pane_busy") =>
                {
                    tokio::time::sleep(Duration::from_millis(500)).await;
                    waited += 1;
                }
                other => return other,
            }
        }
    }

    /// Read the terminal output of a pane.
    pub async fn pane_read(&self, pane_id: &str, lines: Option<u32>) -> Result<PaneReadResult> {
        let mut params: HashMap<String, serde_json::Value> = HashMap::new();
        params.insert("target".to_string(), serde_json::json!(pane_id));
        params.insert("source".to_string(), serde_json::json!("recent"));
        if let Some(lines) = lines {
            params.insert("lines".to_string(), serde_json::json!(lines));
        }
        match self.request("agent.read", &params).await {
            // A CLI that is still starting, or drawing on the alternate screen, has no history to
            // read yet. What is on the screen is the honest answer then.
            Err(error) if error.to_string().contains("agent_not_idle") => {
                self.pane_read_visible(pane_id).await
            }
            other => other,
        }
    }

    /// Get pane information, including `agent_status`.
    pub async fn pane_get(&self, pane_id: &str) -> Result<PaneInfo> {
        let params = serde_json::json!({ "target": pane_id });
        self.request("agent.get", &params).await
    }

    /// List panes on the server (`pane.list`). Entries are loose: a list row
    /// does not carry the workspace/tab ids a `PaneInfo` requires.
    pub async fn pane_list(&self) -> Result<Vec<PaneListEntry>> {
        let result: PaneListResult = self.request("pane.list", &EmptyParams).await?;
        Ok(result.panes)
    }

    /// Close a pane.
    pub async fn pane_close(&self, pane_id: &str) -> Result<()> {
        let params = serde_json::json!({ "pane_id": pane_id });
        let _result: serde_json::Value = self.request("pane.close", &params).await?;
        Ok(())
    }

    /// Create a workspace for a branch.
    pub async fn workspace_create(
        &self,
        branch: &str,
        path: &str,
    ) -> Result<WorkspaceCreateResult> {
        let params = serde_json::json!({ "branch": branch, "path": path });
        self.request("workspace.create", &params).await
    }

    /// Wait for an agent pane to reach a terminal state.
    pub async fn agent_wait(&self, pane_id: &str) -> Result<AgentWaitResult> {
        let params = serde_json::json!({ "target": pane_id });
        self.request("agent.wait", &params).await
    }

    /// Subscribe to Herdr event stream.
    pub async fn events_subscribe(&self) -> Result<EventsSubscribeResult> {
        let params = EmptyParams;
        self.request("events.subscribe", &params).await
    }

    /// Snapshot a session.
    pub async fn session_snapshot(&self, session_id: &str) -> Result<SessionSnapshotResult> {
        let params = serde_json::json!({ "session_id": session_id });
        self.request("session.snapshot", &params).await
    }

    /// Open a workspace for `label` at `cwd` and report its root pane
    /// (`workspace.create` with the label/cwd/focus parameters Node's CLI
    /// spawn uses). The result shape is read loosely: the root pane id is
    /// accepted at `root_pane.pane_id`, `pane.pane_id` or top-level
    /// `pane_id`, and the workspace id at `workspace_id` or
    /// `workspace.workspace_id`.
    pub async fn workspace_open(&self, label: &str, cwd: &str) -> Result<WorkspaceOpenResult> {
        let params = serde_json::json!({ "label": label, "cwd": cwd, "focus": false });
        let result: serde_json::Value = self.request("workspace.create", &params).await?;
        parse_workspace_open(&result)
    }

    /// Dispatch a prompt line to an agent pane (`agent.prompt`).
    pub async fn agent_prompt(&self, pane_id: &str, text: &str) -> Result<()> {
        let params = serde_json::json!({ "target": pane_id, "text": text });
        // A CLI that was just started is not an active agent for a few seconds. Writing to it
        // before that is refused, so wait for it as long as a slow start can take.
        let mut waited = 0;
        loop {
            match self
                .request::<_, serde_json::Value>("agent.prompt", &params)
                .await
            {
                Ok(_) => return Ok(()),
                Err(error)
                    if waited < PROMPT_START_WAIT
                        && error.to_string().contains("agent_not_ready") =>
                {
                    tokio::time::sleep(Duration::from_secs(1)).await;
                    waited += 1;
                }
                Err(error) => return Err(error),
            }
        }
    }

    /// Send one control key to a pane (`pane.send_keys`).
    pub async fn pane_send_keys(&self, pane_id: &str, key: &str) -> Result<()> {
        let params = serde_json::json!({ "pane_id": pane_id, "keys": [key] });
        let _result: serde_json::Value = self.request("pane.send_keys", &params).await?;
        Ok(())
    }

    /// Split a pane (`pane.split`), reporting the new pane when the server
    /// names it.
    pub async fn pane_split(&self, pane_id: &str, direction: &str) -> Result<PaneSplitResult> {
        let params = serde_json::json!({ "target_pane_id": pane_id, "direction": direction });
        let result: serde_json::Value = self.request("pane.split", &params).await?;
        Ok(PaneSplitResult {
            new_pane_id: extract_pane_id(&result),
        })
    }

    /// Read the visible screen of a pane (`agent.read` with the visible
    /// source), used to answer a mission MCP approval prompt.
    pub async fn pane_read_visible(&self, pane_id: &str) -> Result<PaneReadResult> {
        let params = serde_json::json!({ "target": pane_id, "source": "visible" });
        self.request("agent.read", &params).await
    }
}

/// Result of `workspace_open`: the root pane of the new workspace.
#[derive(Debug, Clone)]
pub struct WorkspaceOpenResult {
    pub workspace_id: Option<String>,
    pub pane_id: String,
}

/// Result of `pane_split`.
#[derive(Debug, Clone)]
pub struct PaneSplitResult {
    pub new_pane_id: Option<String>,
}

/// Herdr 0.9 nests the answer of a read call one level down (`result.agent`, `result.read`,
/// `result.pane`), next to a `type` tag. The typed results here are flat, so open that level; any
/// other call, and any older answer that is already flat, is returned as it is.
fn unwrap_result(method: &str, result: &serde_json::Value) -> serde_json::Value {
    let key = match method {
        "agent.get" | "pane.get" => ["agent", "pane"].as_slice(),
        "agent.read" | "pane.read" => ["read"].as_slice(),
        _ => return result.clone(),
    };
    key.iter()
        .find_map(|name| result.get(*name).filter(|inner| inner.is_object()))
        .cloned()
        .unwrap_or_else(|| result.clone())
}

/// The pane id named anywhere a loose Herdr result carries one.
fn extract_pane_id(result: &serde_json::Value) -> Option<String> {
    result
        .get("root_pane")
        .and_then(|pane| pane.get("pane_id"))
        .and_then(serde_json::Value::as_str)
        .or_else(|| result.get("pane_id").and_then(serde_json::Value::as_str))
        .or_else(|| {
            result
                .get("pane")
                .and_then(|pane| pane.get("pane_id"))
                .and_then(serde_json::Value::as_str)
        })
        .map(ToString::to_string)
}

fn parse_workspace_open(result: &serde_json::Value) -> Result<WorkspaceOpenResult> {
    let pane_id = extract_pane_id(result).ok_or_else(|| Error::Herdr {
        subcommand: "workspace.create".to_string(),
        message: "response contained no root pane".to_string(),
    })?;
    let workspace_id = result
        .get("workspace_id")
        .and_then(serde_json::Value::as_str)
        .or_else(|| {
            result
                .get("workspace")
                .and_then(|workspace| workspace.get("workspace_id"))
                .and_then(serde_json::Value::as_str)
        })
        .map(ToString::to_string);
    Ok(WorkspaceOpenResult {
        workspace_id,
        pane_id,
    })
}

/// One pane in a `pane.list` response.
#[derive(Debug, Clone, serde::Deserialize)]
pub struct PaneListEntry {
    pub pane_id: String,
    #[serde(default)]
    pub cwd: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub label: Option<String>,
}

#[derive(Debug, serde::Deserialize)]
struct PaneListResult {
    panes: Vec<PaneListEntry>,
}

#[derive(Debug, serde::Deserialize)]
struct HerdrError {
    code: String,
    message: String,
}

#[derive(Debug, serde::Deserialize)]
struct WorktreeListResult {
    worktrees: Vec<WorktreeInfo>,
}

/// Empty parameters for methods that take no body.
#[derive(Debug, Serialize)]
struct EmptyParams;

/// Result of `workspace.create`.
#[derive(Debug, Deserialize)]
pub struct WorkspaceCreateResult {
    pub workspace_id: String,
    pub branch: String,
    pub path: String,
}

/// Result of `agent.wait`.
#[derive(Debug, Deserialize)]
pub struct AgentWaitResult {
    pub pane_id: String,
    pub agent_status: String,
}

/// Result of `events.subscribe`.
#[derive(Debug, Deserialize)]
pub struct EventsSubscribeResult {
    pub subscription_id: String,
}

/// Result of `session.snapshot`.
#[derive(Debug, Deserialize)]
pub struct SessionSnapshotResult {
    pub session_id: String,
    pub snapshot: serde_json::Value,
}

impl WorktreeCreateResult {
    /// The pane id of the root pane opened for this worktree.
    pub fn pane_id(&self) -> Option<&str> {
        self.root_pane.as_ref().map(|p| p.pane_id.as_str())
    }
}

impl PaneInfo {
    /// The agent status reported by Herdr (`idle`, `working`, `done`, ...).
    pub fn agent_status(&self) -> Option<&str> {
        self.agent_status.as_deref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_method_without_parameters_sends_an_object() {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        let path = std::env::temp_dir().join(format!("kepler-{}.sock", uuid::Uuid::new_v4()));
        let listener = tokio::net::UnixListener::bind(&path).unwrap();
        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut stream = BufReader::new(stream);
            let mut line = String::new();
            stream.read_line(&mut line).await.unwrap();
            let asked: serde_json::Value = serde_json::from_str(&line).unwrap();
            let answer = serde_json::json!({"id": asked["id"], "result": {"type": "pane_list", "panes": []}});
            let answer = format!("{answer}\n");
            stream.get_mut().write_all(answer.as_bytes()).await.unwrap();
            asked
        });
        let panes = Herdr::with_socket_path(path.clone()).pane_list().await;
        let asked = server.await.unwrap();
        std::fs::remove_file(&path).unwrap();
        assert_eq!(asked["params"], serde_json::json!({}));
        assert!(panes.unwrap().is_empty());
    }

    #[test]
    fn agent_start_reads_the_object_form_of_herdr_0_9_and_the_flat_form() {
        let new = r#"{"type":"agent_started","agent":{"name":"fix","pane_id":"w4:p1","agent_status":"unknown"},"argv":["opencode"]}"#;
        let parsed: AgentStartResult = serde_json::from_str(new).unwrap();
        assert_eq!(parsed.pane_id, "w4:p1");
        assert_eq!(parsed.agent.as_deref(), Some("fix"));
        assert_eq!(parsed.agent_status.as_deref(), Some("unknown"));
        let old = r#"{"pane_id":"w1:p2","agent":"claude","agent_status":"idle"}"#;
        let parsed: AgentStartResult = serde_json::from_str(old).unwrap();
        assert_eq!(parsed.pane_id, "w1:p2");
        assert_eq!(parsed.agent.as_deref(), Some("claude"));
    }

    #[test]
    fn herdr_0_9_read_answers_are_opened_one_level() {
        let get = serde_json::json!({"type":"agent_info","agent":{"pane_id":"w6:p1","workspace_id":"w6","tab_id":"w6:t1","agent":"opencode","agent_status":"done"}});
        let info: PaneInfo = serde_json::from_value(unwrap_result("agent.get", &get)).unwrap();
        assert_eq!(info.agent_status.as_deref(), Some("done"));
        let read = serde_json::json!({"type":"pane_read","read":{"pane_id":"w6:p1","workspace_id":"w6","tab_id":"w6:t1","text":"hi\n"}});
        let page: PaneReadResult =
            serde_json::from_value(unwrap_result("agent.read", &read)).unwrap();
        assert_eq!(page.text, "hi\n");
        let flat = serde_json::json!({"pane_id":"w1:p1","workspace_id":"w1","tab_id":"w1:t1","agent_status":"idle"});
        assert_eq!(unwrap_result("agent.get", &flat), flat);
    }

    #[test]
    fn parses_error_response() {
        let json = r#"{"id":"cli:worktree:create","error":{"code":"linked_worktree_source","message":"New and open worktree actions start from the repo parent workspace."}}"#;
        let value: serde_json::Value = serde_json::from_str(json).unwrap();
        assert_eq!(value["id"], "cli:worktree:create");
        assert!(value["result"].is_null());
        assert!(value["error"].is_object());
        let err = &value["error"];
        assert_eq!(err["code"], "linked_worktree_source");
        let _built = serde_json::json!({"id":"x","result":null,"error":null});
        let _ = _built["id"];
    }

    #[test]
    fn pane_id_accessor() {
        let json = r#"{"pane_id":"w1:p1","workspace_id":"w1","tab_id":"w1:t1","agent":"oc-k-runner","agent_status":"working","focused":true,"cwd":null,"revision":1}"#;
        let pane: PaneInfo = serde_json::from_str(json).unwrap();
        assert_eq!(pane.pane_id, "w1:p1");
        assert_eq!(pane.agent_status.as_deref(), Some("working"));
    }

    #[test]
    fn pane_read_result_parses() {
        let json = r#"{"pane_id":"w1:p1","workspace_id":"w1","tab_id":"w1:t1","source":"recent","format":"text","text":"hello","revision":1,"truncated":false}"#;
        let result: PaneReadResult = serde_json::from_str(json).unwrap();
        assert_eq!(result.pane_id, "w1:p1");
        assert_eq!(result.text, "hello");
        assert!(!result.truncated);
    }

    #[test]
    fn workspace_open_parses_root_pane_shapes() {
        let nested: serde_json::Value = serde_json::from_str(
            r#"{"workspace":{"workspace_id":"w9"},"root_pane":{"pane_id":"w9:p1"}}"#,
        )
        .unwrap();
        let opened = parse_workspace_open(&nested).expect("nested shape parses");
        assert_eq!(opened.pane_id, "w9:p1");
        assert_eq!(opened.workspace_id.as_deref(), Some("w9"));

        let flat: serde_json::Value =
            serde_json::from_str(r#"{"workspace_id":"w2","pane_id":"w2:p3"}"#).unwrap();
        let opened = parse_workspace_open(&flat).expect("flat shape parses");
        assert_eq!(opened.pane_id, "w2:p3");
        assert_eq!(opened.workspace_id.as_deref(), Some("w2"));

        let bare: serde_json::Value =
            serde_json::from_str(r#"{"pane":{"pane_id":"w3:p2"}}"#).unwrap();
        assert_eq!(extract_pane_id(&bare).as_deref(), Some("w3:p2"));
        assert!(extract_pane_id(&serde_json::json!({})).is_none());
        let no_pane: serde_json::Value = serde_json::from_str(r#"{"workspace_id":"w1"}"#).unwrap();
        assert!(parse_workspace_open(&no_pane).is_err());
    }

    #[test]
    fn worktree_create_result_pane_id() {
        let json = r#"{"worktree":{"path":".cache/wt/foo","label":"foo","branch":"lavoro/foo","is_bare":false,"is_detached":false,"is_prunable":false,"is_linked_worktree":false,"open_workspace_id":null},"workspace_id":"w1","tab_id":"w1:t1","root_pane":{"pane_id":"w1:p1","workspace_id":"w1","tab_id":"w1:t1","agent":null,"agent_status":null}}"#;
        let result: WorktreeCreateResult = serde_json::from_str(json).unwrap();
        assert_eq!(result.pane_id(), Some("w1:p1"));
    }
}
