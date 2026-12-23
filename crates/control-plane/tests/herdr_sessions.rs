//! Herdr session lifecycle guards (A2/A3), exercised over HTTP against a
//! real PostgreSQL with a fake Herdr socket server speaking the runner
//! client's line protocol, plus real git on temp repositories.
//!
//! Runs only with `KEPLER_TEST_DATABASE_URL`. The socket path and the host
//! gate are process-global env, so every case serializes on one lock; this
//! file is its own test binary so the env never races the A1 guards.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use kepler_control_plane::{api, state::AppState};
use reqwest::{Method, StatusCode};
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixListener;
use uuid::Uuid;

static ENV_LOCK: std::sync::LazyLock<tokio::sync::Mutex<()>> =
    std::sync::LazyLock::new(|| tokio::sync::Mutex::new(()));

struct Server {
    url: String,
    state: AppState,
    http: reqwest::Client,
}

struct Account {
    user_id: Uuid,
    token: String,
}

impl Server {
    async fn call(
        &self,
        method: Method,
        path: &str,
        token: Option<&str>,
        body: Value,
    ) -> (StatusCode, Value) {
        let mut request = self.http.request(method, format!("{}{path}", self.url));
        if let Some(token) = token {
            request = request.bearer_auth(token);
        }
        if !body.is_null() {
            request = request.json(&body);
        }
        let response = request.send().await.expect("request");
        let status = response.status();
        (status, response.json().await.unwrap_or(Value::Null))
    }

    async fn post(&self, path: &str, who: &Account, body: Value) -> (StatusCode, Value) {
        self.call(Method::POST, path, Some(&who.token), body).await
    }

    async fn created(&self, path: &str, who: &Account, body: Value) -> Value {
        let (status, value) = self.post(path, who, body).await;
        assert!(status.is_success(), "{path}: {status} {value}");
        value
    }

    async fn register(&self) -> Account {
        let email = format!("herdr-sessions-{}@example.com", Uuid::new_v4());
        let (status, value) = self
            .call(
                Method::POST,
                "/api/v1/auth/register",
                None,
                json!({ "email": email, "password": "kepler-test-pass" }),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{value}");
        Account {
            user_id: text(&value["user"]["id"]).parse().expect("user id"),
            token: text(&value["token"]),
        }
    }

    async fn org_of(&self, who: &Account) -> Uuid {
        sqlx::query_scalar("SELECT organization_id FROM memberships WHERE user_id = $1")
            .bind(who.user_id)
            .fetch_one(&self.state.db)
            .await
            .expect("org")
    }

    /// A second account in the same organization with the given role.
    async fn same_org_user(&self, org: Uuid, role: &str) -> Account {
        let account = self.register().await;
        sqlx::query("DELETE FROM memberships WHERE user_id = $1")
            .bind(account.user_id)
            .execute(&self.state.db)
            .await
            .expect("drop setup membership");
        sqlx::query("INSERT INTO memberships (user_id, organization_id, role) VALUES ($1, $2, $3)")
            .bind(account.user_id)
            .bind(org)
            .bind(role)
            .execute(&self.state.db)
            .await
            .expect("join org");
        account
    }
}

fn text(value: &Value) -> String {
    value
        .as_str()
        .unwrap_or_else(|| panic!("not a string: {value}"))
        .to_string()
}

async fn server() -> Option<Server> {
    let database_url = std::env::var("KEPLER_TEST_DATABASE_URL").ok()?;
    let state = AppState::new(&database_url).await.expect("database");
    let router = api::router(state.clone()).with_state(state.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let url = format!("http://{}", listener.local_addr().expect("address"));
    tokio::spawn(async move { axum::serve(listener, router).await.expect("serve") });
    Some(Server {
        url,
        state,
        http: reqwest::Client::new(),
    })
}

fn open_host_gate() {
    std::env::set_var("KEPLER_ALLOW_HOST_WORKSPACE", "true");
    std::env::remove_var("KEPLER_HOST");
}

fn point_socket(path: &Path) {
    std::env::set_var("HERDR_SOCKET_PATH", path.display().to_string());
}

fn missing_socket() -> PathBuf {
    std::env::temp_dir().join(format!(
        "kepler-herdr-missing-{}.sock",
        Uuid::new_v4().simple()
    ))
}

// ---------------------------------------------------------------------------
// Fake Herdr socket server (the runner client's line protocol)
// ---------------------------------------------------------------------------

#[derive(Default)]
struct FakeState {
    requests: tokio::sync::Mutex<Vec<Value>>,
    recent_text: tokio::sync::Mutex<String>,
    visible_text: tokio::sync::Mutex<String>,
    agent_status: tokio::sync::Mutex<String>,
}

struct FakeHerdr {
    state: Arc<FakeState>,
}

impl FakeHerdr {
    async fn start(socket_path: &Path) -> FakeHerdr {
        let listener = UnixListener::bind(socket_path).expect("bind fake socket");
        let state = Arc::new(FakeState {
            requests: tokio::sync::Mutex::new(Vec::new()),
            recent_text: tokio::sync::Mutex::new(
                "hello from pane\ninput tokens: 100\noutput tokens: 50\n".to_string(),
            ),
            visible_text: tokio::sync::Mutex::new(String::new()),
            agent_status: tokio::sync::Mutex::new("idle".to_string()),
        });
        let shared = state.clone();
        tokio::spawn(async move {
            loop {
                let Ok((stream, _)) = listener.accept().await else {
                    return;
                };
                let shared = shared.clone();
                tokio::spawn(async move {
                    let mut reader = BufReader::new(stream);
                    let mut line = String::new();
                    if reader.read_line(&mut line).await.unwrap_or(0) == 0 {
                        return;
                    }
                    let Ok(request) = serde_json::from_str::<Value>(&line) else {
                        return;
                    };
                    shared.requests.lock().await.push(request.clone());
                    let response = fake_response(&shared, &request).await;
                    let writer = reader.get_mut();
                    let _ = writer.write_all(response.as_bytes()).await;
                    let _ = writer.write_all(b"\n").await;
                    let _ = writer.flush().await;
                });
            }
        });
        FakeHerdr { state }
    }

    async fn requests(&self) -> Vec<Value> {
        self.state.requests.lock().await.clone()
    }

    async fn count(&self, method: &str) -> usize {
        self.requests()
            .await
            .iter()
            .filter(|request| request.get("method").and_then(Value::as_str) == Some(method))
            .count()
    }

    async fn last_params(&self, method: &str) -> Value {
        self.requests()
            .await
            .into_iter()
            .rev()
            .find(|request| request.get("method").and_then(Value::as_str) == Some(method))
            .and_then(|request| request.get("params").cloned())
            .unwrap_or(Value::Null)
    }
}

async fn fake_response(state: &Arc<FakeState>, request: &Value) -> String {
    let id = request.get("id").cloned().unwrap_or(Value::Null);
    let method = request
        .get("method")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let params = request.get("params").cloned().unwrap_or(Value::Null);
    let pane_id = params
        .get("pane_id")
        .or_else(|| params.get("target"))
        .or_else(|| params.get("target_pane_id"))
        .and_then(Value::as_str)
        .unwrap_or("w0001:p1")
        .to_string();
    // Herdr 0.9 refuses the field names of the older API. The fake does the same, so a client that
    // sends the old ones fails here and not on somebody's machine.
    let required: &[&str] = match method {
        "agent.prompt" | "agent.get" | "agent.wait" | "agent.read" => &["target"],
        "pane.send_keys" => &["pane_id", "keys"],
        "pane.split" => &["direction"],
        _ => &[],
    };
    if let Some(missing) = required.iter().find(|field| params.get(**field).is_none()) {
        return json!({
            "id": id,
            "error": { "code": "invalid_request", "message": format!("invalid request: missing field `{missing}`") }
        })
        .to_string();
    }
    let result: Value = match method {
        "pane.list" => {
            json!({ "panes": [{ "pane_id": "w0001:p1", "cwd": "/tmp", "title": "fake" }] })
        }
        "workspace.create" => json!({
            "workspace_id": "w0001",
            "root_pane": { "pane_id": "w0001:p1", "workspace_id": "w0001", "tab_id": "w0001:t1" }
        }),
        "agent.start" => json!({
            "type": "agent_started",
            "agent": {
                "name": params.get("name"),
                "pane_id": pane_id,
                "agent_status": "idle"
            },
            "argv": [params.get("kind")]
        }),
        "agent.read" => {
            let text = if params.get("source").and_then(Value::as_str) == Some("visible") {
                state.visible_text.lock().await.clone()
            } else {
                state.recent_text.lock().await.clone()
            };
            json!({
              "type": "pane_read",
              "read": {
                "pane_id": pane_id,
                "workspace_id": "w0001",
                "tab_id": "w0001:t1",
                "text": text,
                "truncated": false,
                "revision": 1
              }
            })
        }
        "agent.get" => json!({
            "type": "agent_info",
            "agent": {
                "pane_id": pane_id,
                "workspace_id": "w0001",
                "tab_id": "w0001:t1",
                "agent": "fake",
                "agent_status": state.agent_status.lock().await.clone(),
                "focused": false,
                "revision": 1
            }
        }),
        "pane.split" => json!({ "pane": { "pane_id": "w0001:p2" } }),
        "agent.prompt" | "pane.send_keys" | "pane.close" => json!({ "ok": true }),
        other => {
            return json!({
                "id": id,
                "error": { "code": "unknown_method", "message": format!("unknown method {other}") }
            })
            .to_string();
        }
    };
    json!({ "id": id, "result": result }).to_string()
}

// ---------------------------------------------------------------------------
// Temp git repositories
// ---------------------------------------------------------------------------

fn run_git(dir: &Path, args: &[&str]) -> String {
    let output = std::process::Command::new("git")
        .args(["-C"])
        .arg(dir)
        .args([
            "-c",
            "user.name=Herdr Test",
            "-c",
            "user.email=herdr-test@example.com",
            "-c",
            "core.hooksPath=/dev/null",
        ])
        .args(args)
        .output()
        .expect("git");
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

fn make_repo() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("kepler-herdr-repo-{}", Uuid::new_v4().simple()));
    std::fs::create_dir_all(&dir).expect("repo dir");
    run_git(&dir, &["init", "-b", "main"]);
    std::fs::write(dir.join("file.txt"), "one\n").expect("seed file");
    run_git(&dir, &["add", "-A"]);
    run_git(&dir, &["commit", "-m", "initial"]);
    dir
}

async fn attach_repo(server: &Server, org: Uuid, project_id: Uuid, repo_dir: &Path) -> Uuid {
    let repo_id = Uuid::new_v4();
    let slug = format!("herdr-test-{}", Uuid::new_v4().simple());
    sqlx::query(
        "INSERT INTO repositories (id, organization_id, project_id, provider, owner, name, \
         full_name, url, local_path) \
         VALUES ($1, $2, $3, 'local', 'local', $4, $5, '', $6)",
    )
    .bind(repo_id)
    .bind(org)
    .bind(project_id)
    .bind(&slug)
    .bind(format!("local/{slug}"))
    .bind(repo_dir.display().to_string())
    .execute(&server.state.db)
    .await
    .expect("attach repo");
    repo_id
}

struct SeedSession {
    org: Uuid,
    project_id: Option<Uuid>,
    working_directory: PathBuf,
    base_commit_sha: Option<String>,
    base_branch: Option<String>,
    branch_name: Option<String>,
    state: &'static str,
}

async fn seed_session(server: &Server, seed: SeedSession) -> String {
    let id = format!("hs-{}", &Uuid::new_v4().simple().to_string()[..8]);
    sqlx::query(
        "INSERT INTO herdr_sessions (organization_id, id, pane_id, cli_id, cli_name, title, \
         project_id, working_directory, base_commit_sha, base_branch, branch_name, state, \
         execution_mode, created_by) \
         VALUES ($1, $2, 'w0001:p1', 'claude-code', 'Claude Code', 'Seeded session', $3, $4, \
         $5, $6, $7, $8, 'live_herdr_cli', 'seed@example.com')",
    )
    .bind(seed.org)
    .bind(&id)
    .bind(seed.project_id)
    .bind(seed.working_directory.display().to_string())
    .bind(seed.base_commit_sha.as_deref())
    .bind(seed.base_branch.as_deref())
    .bind(seed.branch_name.as_deref())
    .bind(seed.state)
    .execute(&server.state.db)
    .await
    .expect("seed session");
    id
}

// ---------------------------------------------------------------------------
// Cases
// ---------------------------------------------------------------------------

#[tokio::test]
async fn spawn_send_keys_split_mcp_capture_and_cleanup_with_fake_socket() {
    let _guard = ENV_LOCK.lock().await;
    let Some(server) = server().await else {
        return;
    };
    open_host_gate();
    let socket_path = std::env::temp_dir().join(format!(
        "kepler-herdr-fake-{}.sock",
        Uuid::new_v4().simple()
    ));
    point_socket(&socket_path);
    let fake = FakeHerdr::start(&socket_path).await;

    let owner = server.register().await;
    let org = server.org_of(&owner).await;
    let project = server
        .created(
            "/api/v1/projects",
            &owner,
            json!({ "name": "Herdr sessions" }),
        )
        .await;
    let project_id: Uuid = text(&project["id"]).parse().expect("project id");
    let repo_dir = make_repo();
    run_git(&repo_dir, &["branch", "-m", "dev"]);
    let head_sha = run_git(&repo_dir, &["rev-parse", "HEAD"]);
    attach_repo(&server, org, project_id, &repo_dir).await;
    let copy_root = repo_dir.with_extension("copies");
    std::fs::create_dir_all(&copy_root).expect("copy root");
    std::env::set_var("KEPLER_AGENT_COPY_ROOT", &copy_root);
    let sessions_path = "/api/v1/autonomous/herdr/sessions";

    // Spawn: agent copy made, agent started on the fake pane, row persisted.
    let (status, spawned) = server
        .post(
            sessions_path,
            &owner,
            json!({
                "cliId": "claude-code",
                "model": "opus",
                "projectId": project_id.to_string(),
                "verticalId": "v02-backend",
                "title": "Mission one",
                "initialPrompt": "Do the thing"
            }),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{spawned}");
    let session = &spawned["session"];
    let session_id = text(&session["id"]);
    assert!(session_id.starts_with("hs-"), "{spawned}");
    assert_eq!(session_id.len(), 11, "{spawned}");
    assert_eq!(session["paneId"], "w0001:p1", "{spawned}");
    assert_eq!(session["cliId"], "claude-code", "{spawned}");
    assert_eq!(session["state"], "running", "{spawned}");
    assert_eq!(session["executionMode"], "live_herdr_cli", "{spawned}");
    assert_eq!(
        text(&session["projectId"]),
        project_id.to_string(),
        "{spawned}"
    );
    assert_eq!(text(&session["baseCommitSha"]), head_sha, "{spawned}");
    assert_eq!(session["baseBranch"], "dev", "{spawned}");
    // The agent works in its own copy on the working branch: no branch and no worktree in the project.
    assert!(session.get("branchName").is_none(), "{spawned}");
    let workdir = PathBuf::from(text(&session["workingDirectory"]));
    assert!(workdir.join("file.txt").exists(), "{spawned}");
    assert!(
        workdir.join(".git").is_dir(),
        "a clone, not a worktree: {spawned}"
    );
    assert!(
        workdir.starts_with(std::fs::canonicalize(&copy_root).expect("copy root")),
        "{spawned}"
    );
    assert_eq!(
        run_git(&repo_dir, &["branch", "--format=%(refname:short)"]),
        "dev"
    );
    assert_eq!(
        run_git(&repo_dir, &["worktree", "list", "--porcelain"])
            .lines()
            .filter(|line| line.starts_with("worktree "))
            .count(),
        1
    );
    let start_params = fake.last_params("agent.start").await;
    assert_eq!(start_params["pane_id"], "w0001:p1", "{start_params}");
    assert_eq!(start_params["kind"], "claude", "{start_params}");
    assert_eq!(
        start_params["args"],
        json!(["--model", "opus"]),
        "{start_params}"
    );
    let prompt_params = fake.last_params("agent.prompt").await;
    assert!(
        text(&prompt_params["text"]).contains("Task: Do the thing"),
        "{prompt_params}"
    );
    let rows: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM herdr_sessions WHERE organization_id = $1 AND id = $2",
    )
    .bind(org)
    .bind(&session_id)
    .fetch_one(&server.state.db)
    .await
    .expect("row count");
    assert_eq!(rows, 1);

    // Status surfaces the persisted session.
    let (status, body) = server
        .call(
            Method::GET,
            "/api/v1/autonomous/herdr/status",
            Some(&owner.token),
            Value::Null,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let listed = body["sessions"].as_array().expect("sessions");
    assert_eq!(listed.len(), 1, "{body}");
    assert_eq!(listed[0]["id"], session_id, "{body}");

    // Send: happy path, empty prompt, unknown session.
    let (status, sent) = server
        .post(
            &format!("{sessions_path}/{session_id}/send"),
            &owner,
            json!({ "prompt": "Follow up" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{sent}");
    assert_eq!(sent["dispatch"]["ok"], true, "{sent}");
    assert_eq!(
        sent["dispatch"]["detail"], "Dispatched prompt to Herdr pane w0001:p1",
        "{sent}"
    );
    assert_eq!(fake.count("agent.prompt").await, 2);
    let (status, value) = server
        .post(
            &format!("{sessions_path}/{session_id}/send"),
            &owner,
            json!({ "prompt": "   " }),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{value}");
    assert_eq!(text(&value["error"]), "Prompt text is required", "{value}");
    let (status, value) = server
        .post(
            &format!("{sessions_path}/hs-missing/send"),
            &owner,
            json!({ "prompt": "hi" }),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{value}");
    assert_eq!(text(&value["error"]), "Herdr session not found", "{value}");

    // Keys: validation string, then a real dispatch.
    let (status, value) = server
        .post(
            &format!("{sessions_path}/{session_id}/keys"),
            &owner,
            json!({ "key": "x" }),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{value}");
    assert_eq!(
        text(&value["error"]),
        "Unsupported key \"x\". Allowed keys: enter, esc, ctrl+c, y, n, tab, up, down, space",
        "{value}"
    );
    let (status, keys) = server
        .post(
            &format!("{sessions_path}/{session_id}/keys"),
            &owner,
            json!({ "key": "enter" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{keys}");
    assert_eq!(keys["ok"], true, "{keys}");
    assert_eq!(
        keys["detail"], "Sent key \"enter\" to Herdr pane w0001:p1",
        "{keys}"
    );
    assert_eq!(
        fake.last_params("pane.send_keys").await["keys"],
        json!(["enter"])
    );

    // Split records the new pane id.
    let (status, split) = server
        .post(
            &format!("{sessions_path}/{session_id}/split"),
            &owner,
            json!({ "direction": "down" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{split}");
    assert_eq!(split["newPaneId"], "w0001:p2", "{split}");
    assert_eq!(
        split["session"]["splitPaneIds"],
        json!(["w0001:p2"]),
        "{split}"
    );

    // MCP approval: grant the tool, show the prompt, answer; then the prompt
    // is gone and the route refuses with Node's string.
    sqlx::query("UPDATE herdr_sessions SET mission_mcp_tools = ARRAY['deploy'] WHERE id = $1")
        .bind(&session_id)
        .execute(&server.state.db)
        .await
        .expect("grant tool");
    *fake.state.visible_text.lock().await =
        "Allow the vdo_mission MCP server to run tool \"deploy\"?\n› 1. Allow     Run the tool and continue\n  2. Deny".to_string();
    let (status, approved) = server
        .post(
            &format!("{sessions_path}/{session_id}/mcp-approval"),
            &owner,
            json!({ "tool": "deploy", "decision": "allow" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{approved}");
    assert_eq!(approved["ok"], true, "{approved}");
    assert_eq!(
        fake.last_params("pane.send_keys").await["keys"],
        json!(["enter"])
    );
    *fake.state.visible_text.lock().await = "a plain terminal".to_string();
    let (status, value) = server
        .post(
            &format!("{sessions_path}/{session_id}/mcp-approval"),
            &owner,
            json!({ "tool": "deploy", "decision": "deny" }),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{value}");
    assert_eq!(
        text(&value["error"]),
        "The approval prompt changed. Capture the terminal again.",
        "{value}"
    );
    let (status, value) = server
        .post(
            &format!("{sessions_path}/{session_id}/mcp-approval"),
            &owner,
            json!({ "tool": "other", "decision": "allow" }),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{value}");
    assert_eq!(
        text(&value["error"]),
        "Invalid mission tool approval.",
        "{value}"
    );

    // Capture (GET and POST) returns the fake pane text and telemetry.
    let (status, captured) = server
        .call(
            Method::GET,
            &format!("{sessions_path}/{session_id}/capture"),
            Some(&owner.token),
            Value::Null,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{captured}");
    assert_eq!(captured["captureOk"], true, "{captured}");
    assert_eq!(captured["notInstalled"], false, "{captured}");
    assert_eq!(
        captured["session"]["usage"]["totalTokens"], 150,
        "{captured}"
    );
    let buffer_text = captured["session"]["terminalBuffer"]
        .as_array()
        .expect("buffer")
        .iter()
        .map(|line| text(&line["text"]))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(buffer_text.contains("hello from pane"), "{captured}");
    let (status, _) = server
        .call(
            Method::POST,
            &format!("{sessions_path}/{session_id}/capture"),
            Some(&owner.token),
            Value::Null,
        )
        .await;
    assert_eq!(status, StatusCode::OK);

    // Collect-evidence reads the buffer plus live git state.
    let (status, collected) = server
        .post(
            &format!("{sessions_path}/{session_id}/collect-evidence"),
            &owner,
            json!({}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{collected}");
    assert!(
        text(&collected["evidence"]["summary"]).contains("Git base"),
        "{collected}"
    );
    assert_eq!(
        text(&collected["evidence"]["git"]["currentCommitSha"]),
        head_sha,
        "{collected}"
    );

    // Close refuses while running; stop then close ends the session's hold on its copy.
    let (status, value) = server
        .post(
            &format!("{sessions_path}/{session_id}/close-worktree"),
            &owner,
            json!({}),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{value}");
    assert_eq!(
        text(&value["error"]),
        "Stop the session before closing its active worktree.",
        "{value}"
    );
    let (status, stopped) = server
        .post(
            &format!("{sessions_path}/{session_id}/stop"),
            &owner,
            json!({}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{stopped}");
    assert_eq!(stopped["session"]["state"], "stopped", "{stopped}");
    assert!(fake.count("pane.close").await >= 1);
    let (status, closed) = server
        .post(
            &format!("{sessions_path}/{session_id}/close-worktree"),
            &owner,
            json!({}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{closed}");
    assert!(
        closed["session"]["worktreeClosedAt"].is_string(),
        "{closed}"
    );
    assert!(
        workdir.exists(),
        "the copy stays for the agent's next session"
    );
    let (status, value) = server
        .post(
            &format!("{sessions_path}/{session_id}/close-worktree"),
            &owner,
            json!({}),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{value}");

    // Send on a stopped session refuses with Node's closed string.
    let (status, value) = server
        .post(
            &format!("{sessions_path}/{session_id}/send"),
            &owner,
            json!({ "prompt": "too late" }),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{value}");
    assert_eq!(
        text(&value["error"]),
        "This mission session has closed.",
        "{value}"
    );

    let actions: Vec<String> = sqlx::query_scalar(
        "SELECT action FROM audit_events WHERE organization_id = $1 AND action LIKE 'herdr:%'",
    )
    .bind(org)
    .fetch_all(&server.state.db)
    .await
    .expect("audits");
    for expected in [
        "herdr:session_spawn",
        "herdr:send_keys",
        "herdr:pane_split",
        "herdr:mcp_approval",
        "herdr:collect_evidence",
        "herdr:session_stop",
    ] {
        assert!(
            actions.iter().any(|action| action == expected),
            "{actions:?}"
        );
    }

    std::env::remove_var("HERDR_SOCKET_PATH");
    let _ = std::fs::remove_dir_all(&repo_dir);
}

#[tokio::test]
async fn git_delivery_diff_commit_apply_and_close_refusals_on_temp_repo() {
    let _guard = ENV_LOCK.lock().await;
    let Some(server) = server().await else {
        return;
    };
    open_host_gate();
    let socket_path = std::env::temp_dir().join(format!(
        "kepler-herdr-fake-{}.sock",
        Uuid::new_v4().simple()
    ));
    point_socket(&socket_path);
    let _fake = FakeHerdr::start(&socket_path).await;

    let owner = server.register().await;
    let org = server.org_of(&owner).await;
    let project = server
        .created(
            "/api/v1/projects",
            &owner,
            json!({ "name": "Git delivery" }),
        )
        .await;
    let project_id: Uuid = text(&project["id"]).parse().expect("project id");
    let repo_dir = make_repo();
    let base_sha = run_git(&repo_dir, &["rev-parse", "HEAD"]);
    let sessions_path = "/api/v1/autonomous/herdr/sessions";

    // A feature branch with committed work the session can deliver.
    run_git(&repo_dir, &["checkout", "-b", "feature-x"]);
    std::fs::write(repo_dir.join("file.txt"), "one\nMISSIONCHANGE\n").expect("edit");
    std::fs::write(repo_dir.join("new.txt"), "fresh\n").expect("new file");
    run_git(&repo_dir, &["add", "-A"]);
    run_git(&repo_dir, &["commit", "-m", "feature work"]);
    let feature_sha = run_git(&repo_dir, &["rev-parse", "HEAD"]);

    let session_id = seed_session(
        &server,
        SeedSession {
            org,
            project_id: Some(project_id),
            working_directory: repo_dir.clone(),
            base_commit_sha: Some(base_sha.clone()),
            base_branch: Some("main".to_string()),
            branch_name: Some("feature-x".to_string()),
            state: "idle",
        },
    )
    .await;

    // Diff against the base commit.
    let (status, diffed) = server
        .call(
            Method::GET,
            &format!("{sessions_path}/{session_id}/diff"),
            Some(&owner.token),
            Value::Null,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{diffed}");
    let diff = &diffed["diff"];
    assert_eq!(diff["clean"], false, "{diffed}");
    assert_eq!(text(&diff["currentCommitSha"]), feature_sha, "{diffed}");
    assert!(
        text(&diff["diffText"]).contains("MISSIONCHANGE"),
        "{diffed}"
    );
    let files = diff["files"].as_array().expect("files");
    assert!(
        files.iter().any(|file| text(&file["path"]) == "file.txt"),
        "{diffed}"
    );

    // Commit with nothing staged refuses with Node's exact detail; a short
    // message refuses before that.
    let (status, value) = server
        .post(
            &format!("{sessions_path}/{session_id}/commit"),
            &owner,
            json!({ "message": "ab" }),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{value}");
    assert_eq!(
        text(&value["detail"]),
        "Commit message must be at least 3 characters.",
        "{value}"
    );
    let (status, value) = server
        .post(
            &format!("{sessions_path}/{session_id}/commit"),
            &owner,
            json!({ "message": "another change" }),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{value}");
    assert_eq!(
        text(&value["detail"]),
        "No modified or untracked files to commit in mission worktree.",
        "{value}"
    );

    // A real change commits.
    std::fs::write(
        repo_dir.join("file.txt"),
        "one\nMISSIONCHANGE\nsecond line\n",
    )
    .expect("edit again");
    let (status, committed) = server
        .post(
            &format!("{sessions_path}/{session_id}/commit"),
            &owner,
            json!({ "message": "feat: second line" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{committed}");
    assert_eq!(committed["ok"], true, "{committed}");
    assert_eq!(text(&committed["commitSha"]).len(), 40, "{committed}");
    assert_eq!(
        run_git(&repo_dir, &["log", "-1", "--format=%s"]),
        "feat: second line"
    );

    // Apply preview, confirmation gate, then the merge into main.
    let (status, previewed) = server
        .post(
            &format!("{sessions_path}/{session_id}/apply-preview"),
            &owner,
            json!({}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{previewed}");
    assert_eq!(previewed["ok"], true, "{previewed}");
    let preview = &previewed["preview"];
    assert_eq!(
        preview["hash"].as_str().expect("hash").len(),
        16,
        "{previewed}"
    );
    assert!(
        preview["changes"]
            .as_array()
            .expect("changes")
            .iter()
            .any(|change| text(&change["path"]) == "file.txt"),
        "{previewed}"
    );
    let hash = text(&preview["hash"]);
    let (status, value) = server
        .post(
            &format!("{sessions_path}/{session_id}/apply"),
            &owner,
            json!({}),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{value}");
    assert_eq!(value["needsConfirmation"], true, "{value}");
    assert!(
        text(&value["error"]).starts_with("compare first:"),
        "{value}"
    );
    let (status, value) = server
        .post(
            &format!("{sessions_path}/{session_id}/apply"),
            &owner,
            json!({ "confirmChanges": "stale-hash" }),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{value}");
    assert_eq!(
        text(&value["error"]),
        "the branch changed since you looked at the comparison: look again before applying",
        "{value}"
    );
    let (status, applied) = server
        .post(
            &format!("{sessions_path}/{session_id}/apply"),
            &owner,
            json!({ "confirmChanges": hash }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{applied}");
    assert_eq!(applied["ok"], true, "{applied}");
    assert!(
        text(&applied["detail"]).starts_with("Merged \"feature-x\" into \"main\""),
        "{applied}"
    );
    assert_eq!(
        std::fs::read_to_string(repo_dir.join("file.txt")).expect("file"),
        "one\nMISSIONCHANGE\nsecond line\n"
    );

    // Guard branches: untracked branch session, missing directory, close
    // outside the managed container.
    let plain_id = seed_session(
        &server,
        SeedSession {
            org,
            project_id: Some(project_id),
            working_directory: repo_dir.clone(),
            base_commit_sha: Some(base_sha.clone()),
            base_branch: None,
            branch_name: None,
            state: "idle",
        },
    )
    .await;
    let (status, value) = server
        .post(
            &format!("{sessions_path}/{plain_id}/apply-preview"),
            &owner,
            json!({}),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{value}");
    assert_eq!(
        text(&value["error"]),
        "Session does not have a tracked mission branch to compare.",
        "{value}"
    );
    let gone_id = seed_session(
        &server,
        SeedSession {
            org,
            project_id: Some(project_id),
            working_directory: PathBuf::from("/nonexistent-kepler-herdr-dir"),
            base_commit_sha: Some(base_sha.clone()),
            base_branch: Some("main".to_string()),
            branch_name: Some("feature-x".to_string()),
            state: "idle",
        },
    )
    .await;
    let (status, value) = server
        .call(
            Method::GET,
            &format!("{sessions_path}/{gone_id}/diff"),
            Some(&owner.token),
            Value::Null,
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{value}");
    assert_eq!(
        text(&value["error"]),
        "Mission worktree directory is no longer available on disk.",
        "{value}"
    );
    let stopped_id = seed_session(
        &server,
        SeedSession {
            org,
            project_id: Some(project_id),
            working_directory: repo_dir.clone(),
            base_commit_sha: Some(base_sha.clone()),
            base_branch: Some("main".to_string()),
            branch_name: Some("feature-x".to_string()),
            state: "stopped",
        },
    )
    .await;
    let (status, value) = server
        .post(
            &format!("{sessions_path}/{stopped_id}/close-worktree"),
            &owner,
            json!({}),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{value}");
    assert_eq!(
        text(&value["error"]),
        "This directory is outside Kepler mission worktrees.",
        "{value}"
    );
    let (status, value) = server
        .call(
            Method::GET,
            &format!("{sessions_path}/hs-missing/diff"),
            Some(&owner.token),
            Value::Null,
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{value}");
    assert_eq!(text(&value["error"]), "Herdr session not found.", "{value}");
    let (status, value) = server
        .call(
            Method::GET,
            &format!("{sessions_path}/hs-missing/capture"),
            Some(&owner.token),
            Value::Null,
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{value}");
    assert_eq!(text(&value["error"]), "Herdr session not found", "{value}");

    std::env::remove_var("HERDR_SOCKET_PATH");
    let _ = std::fs::remove_dir_all(&repo_dir);
}

#[tokio::test]
async fn validation_roles_cross_org_and_unreachable_spawn() {
    let _guard = ENV_LOCK.lock().await;
    let Some(server) = server().await else {
        return;
    };
    open_host_gate();
    let missing = missing_socket();
    point_socket(&missing);

    let owner = server.register().await;
    let org = server.org_of(&owner).await;
    let other_org = server.register().await;
    let sessions_path = "/api/v1/autonomous/herdr/sessions";

    // A viewer never reaches the handler: the read-only middleware refuses
    // the write (the runs:manage string itself is unit-tested on
    // require_runs, as in A1).
    let viewer = server.same_org_user(org, "viewer").await;
    let (status, value) = server
        .post(sessions_path, &viewer, json!({ "cliId": "claude-code" }))
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{value}");

    // Spawn validation order and exact strings.
    let (status, value) = server
        .post(sessions_path, &owner, json!({ "cliId": "nope" }))
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{value}");
    assert_eq!(
        text(&value["error"]),
        "Unsupported Herdr CLI \"nope\"",
        "{value}"
    );
    let (status, value) = server
        .post(
            sessions_path,
            &owner,
            json!({ "cliId": "claude-code", "agentId": "nope" }),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{value}");
    assert_eq!(
        text(&value["error"]),
        "Selected agent profile not found.",
        "{value}"
    );
    let (status, value) = server
        .post(
            sessions_path,
            &owner,
            json!({ "cliId": "claude-code", "machineId": "nope" }),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{value}");
    assert_eq!(
        text(&value["error"]),
        "Selected remote Herdr machine not found.",
        "{value}"
    );
    let (status, value) = server
        .post(
            sessions_path,
            &owner,
            json!({ "cliId": "claude-code", "repositoryId": Uuid::new_v4().to_string() }),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{value}");
    assert_eq!(text(&value["error"]), "Repository not found", "{value}");

    // Unreachable socket: 409 in the A1 shape, nothing persisted, worktree
    // cleaned up.
    let project = server
        .created("/api/v1/projects", &owner, json!({ "name": "Unreachable" }))
        .await;
    let project_id: Uuid = text(&project["id"]).parse().expect("project id");
    let repo_dir = make_repo();
    run_git(&repo_dir, &["branch", "-m", "dev"]);
    attach_repo(&server, org, project_id, &repo_dir).await;
    let (status, value) = server
        .post(
            sessions_path,
            &owner,
            json!({
                "cliId": "claude-code",
                "projectId": project_id.to_string(),
                "verticalId": "v02-backend",
                "title": "Never runs"
            }),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{value}");
    assert!(
        text(&value["error"]).starts_with(&format!(
            "Herdr socket is unreachable at {}:",
            missing.display()
        )),
        "{value}"
    );
    let rows: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM herdr_sessions WHERE organization_id = $1")
            .bind(org)
            .fetch_one(&server.state.db)
            .await
            .expect("row count");
    assert_eq!(rows, 0);
    let container = repo_dir.join(".kepler-worktrees");
    let leftovers = container
        .read_dir()
        .map(|entries| entries.count())
        .unwrap_or(0);
    assert_eq!(leftovers, 0, "spawn worktree cleaned up on socket failure");

    // Cross-org: another organization's session is a plain 404 on every
    // route shape; a same-org member outside the project gets the 403.
    let head_sha = run_git(&repo_dir, &["rev-parse", "HEAD"]);
    let session_id = seed_session(
        &server,
        SeedSession {
            org,
            project_id: Some(project_id),
            working_directory: repo_dir.clone(),
            base_commit_sha: Some(head_sha.clone()),
            base_branch: Some("main".to_string()),
            branch_name: Some("kepler/mission-seeded".to_string()),
            state: "running",
        },
    )
    .await;
    let (status, value) = server
        .post(
            &format!("{sessions_path}/{session_id}/send"),
            &other_org,
            json!({ "prompt": "hi" }),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{value}");
    assert_eq!(text(&value["error"]), "Herdr session not found", "{value}");
    let (status, value) = server
        .post(
            &format!("{sessions_path}/{session_id}/keys"),
            &other_org,
            json!({ "key": "enter" }),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{value}");
    assert_eq!(text(&value["error"]), "Herdr session not found.", "{value}");
    let member = server.same_org_user(org, "member").await;
    let (status, value) = server
        .post(
            &format!("{sessions_path}/{session_id}/send"),
            &member,
            json!({ "prompt": "hi" }),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{value}");
    assert_eq!(
        text(&value["error"]),
        "Access denied: you are not assigned to this project",
        "{value}"
    );
    // The other org's status list never shows the session.
    let (status, body) = server
        .call(
            Method::GET,
            "/api/v1/autonomous/herdr/status",
            Some(&other_org.token),
            Value::Null,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["sessions"], json!([]), "{body}");

    std::env::remove_var("HERDR_SOCKET_PATH");
    let _ = std::fs::remove_dir_all(&repo_dir);
}

#[tokio::test]
async fn open_pr_pushes_then_reports_missing_gh() {
    let _guard = ENV_LOCK.lock().await;
    let Some(server) = server().await else {
        return;
    };
    open_host_gate();
    point_socket(&missing_socket());

    let owner = server.register().await;
    let org = server.org_of(&owner).await;
    let project = server
        .created("/api/v1/projects", &owner, json!({ "name": "PR session" }))
        .await;
    let project_id: Uuid = text(&project["id"]).parse().expect("project id");
    let sessions_path = "/api/v1/autonomous/herdr/sessions";

    // Temp repo with a local bare origin the push can reach.
    let repo_dir = make_repo();
    let origin_dir = std::env::temp_dir().join(format!(
        "kepler-herdr-origin-{}.git",
        Uuid::new_v4().simple()
    ));
    std::fs::create_dir_all(&origin_dir).expect("origin dir");
    run_git(&origin_dir, &["init", "--bare"]);
    run_git(
        &repo_dir,
        &["remote", "add", "origin", &origin_dir.display().to_string()],
    );
    let base_sha = run_git(&repo_dir, &["rev-parse", "HEAD"]);
    run_git(&repo_dir, &["checkout", "-b", "feature-x"]);
    std::fs::write(repo_dir.join("file.txt"), "one\nPRCHANGE\n").expect("edit");
    run_git(&repo_dir, &["add", "-A"]);
    run_git(&repo_dir, &["commit", "-m", "feature work"]);

    let session_id = seed_session(
        &server,
        SeedSession {
            org,
            project_id: Some(project_id),
            working_directory: repo_dir.clone(),
            base_commit_sha: Some(base_sha.clone()),
            base_branch: Some("main".to_string()),
            branch_name: Some("feature-x".to_string()),
            state: "idle",
        },
    )
    .await;
    sqlx::query("UPDATE herdr_sessions SET repository_full_name = 'local/repo' WHERE id = $1")
        .bind(&session_id)
        .execute(&server.state.db)
        .await
        .expect("set full name");

    // Missing branch/full-name guard.
    let plain_id = seed_session(
        &server,
        SeedSession {
            org,
            project_id: Some(project_id),
            working_directory: repo_dir.clone(),
            base_commit_sha: Some(base_sha.clone()),
            base_branch: Some("main".to_string()),
            branch_name: None,
            state: "idle",
        },
    )
    .await;
    let (status, value) = server
        .post(
            &format!("{sessions_path}/{plain_id}/open-pr"),
            &owner,
            json!({}),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{value}");
    assert_eq!(
        text(&value["error"]),
        "A linked GitHub repository and mission branch are required to open a PR.",
        "{value}"
    );

    // PATH with only git: the push lands on the bare origin, then the
    // missing gh answers Node's generic PR failure shape.
    let fakebin =
        std::env::temp_dir().join(format!("kepler-herdr-fakebin-{}", Uuid::new_v4().simple()));
    std::fs::create_dir_all(&fakebin).expect("fakebin");
    let git_real = ["/usr/bin/git", "/bin/git"]
        .iter()
        .find(|candidate| Path::new(candidate).exists())
        .expect("git binary");
    std::os::unix::fs::symlink(git_real, fakebin.join("git")).expect("git symlink");
    let previous_path = std::env::var("PATH").unwrap_or_default();
    std::env::set_var("PATH", fakebin.display().to_string());
    let (status, value) = server
        .post(
            &format!("{sessions_path}/{session_id}/open-pr"),
            &owner,
            json!({}),
        )
        .await;
    std::env::set_var("PATH", &previous_path);
    assert_eq!(status, StatusCode::CONFLICT, "{value}");
    assert_eq!(
        text(&value["error"]),
        "Failed to open GitHub PR.",
        "{value}"
    );
    let remote_heads = run_git(&origin_dir, &["branch", "-a"]);
    assert!(
        remote_heads.contains("feature-x"),
        "branch pushed before gh check: {remote_heads}"
    );

    std::env::remove_var("HERDR_SOCKET_PATH");
    let _ = std::fs::remove_dir_all(&repo_dir);
    let _ = std::fs::remove_dir_all(&origin_dir);
    let _ = std::fs::remove_dir_all(&fakebin);
}
