//! Stop ends the answer on the server: the CLI and the command it runs die, the thread keeps what was
//! written, and the pages of the organization hear about it.
//!
//! Runs only with `KEPLER_TEST_DATABASE_URL`, like the other PostgreSQL tests. It is its own test
//! binary because it points the process at a stand-in for Claude Code.
#![cfg(unix)]

use std::time::Duration;

use futures::StreamExt;
use kepler_control_plane::{api, state::AppState};
use serde_json::{json, Value};
use uuid::Uuid;

struct Server {
    http: reqwest::Client,
    url: String,
    token: String,
}

impl Server {
    async fn get(&self, path: &str) -> Value {
        let request = self.http.get(format!("{}{path}", self.url));
        let response = request.bearer_auth(&self.token).send().await.expect("get");
        response.json().await.expect("json")
    }

    async fn post(&self, path: &str, body: Value) -> Value {
        let request = self.http.post(format!("{}{path}", self.url));
        let request = request.bearer_auth(&self.token).json(&body);
        let response = request.send().await.expect("post");
        assert!(response.status().is_success(), "{}", response.status());
        response.json().await.expect("json")
    }

    /// The conversation in the list, and its last answer.
    async fn standing(&self, session: &str) -> (Value, Value) {
        let list = self.get("/api/v1/brain/stream/sessions").await;
        let mut listed = list["sessions"].as_array().expect("sessions").iter();
        let listed = listed.find(|item| item["sessionId"] == session).cloned();
        let thread = self
            .get(&format!("/api/v1/brain/stream/sessions/{session}/turns"))
            .await;
        let answer = thread["turns"].as_array().expect("turns").last().cloned();
        (listed.unwrap_or_default(), answer.unwrap_or_default())
    }
}

async fn until<T, F: std::future::Future<Output = Option<T>>>(
    what: &str,
    look: impl Fn() -> F,
) -> T {
    for _ in 0..100 {
        if let Some(found) = look().await {
            return found;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("{what} did not happen in ten seconds");
}

fn alive(pid: &str) -> bool {
    let output = std::process::Command::new("/bin/sh")
        .args(["-c", "kill -0 \"$1\" 2>/dev/null", "sh", pid])
        .status();
    output.expect("sh").success()
}

#[tokio::test]
async fn stop_ends_the_command_on_the_server_and_the_thread_says_so() {
    use std::os::unix::fs::PermissionsExt;
    let Ok(database_url) = std::env::var("KEPLER_TEST_DATABASE_URL") else {
        return;
    };
    let folder = std::env::temp_dir().join(format!("kepler-stop-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&folder).expect("folder");
    let (cli, pid_file) = (folder.join("claude"), folder.join("pid"));
    let delta = r#"{"type":"stream_event","event":{"delta":{"type":"text_delta","text":"Half"}}}"#;
    std::fs::write(
        &cli,
        format!(
            "#!/bin/sh\nread -r asked\necho '{delta}'\ncase \"$asked\" in *Fall*) echo 'no credit left' >&2; exit 3;; esac\nsleep 300 &\necho $! > '{}'\nwait\n",
            pid_file.display()
        ),
    )
    .expect("cli");
    std::fs::set_permissions(&cli, std::fs::Permissions::from_mode(0o755)).expect("mode");
    std::env::set_var("KEPLER_CLAUDE_BIN", &cli);
    std::env::set_var("KEPLER_ALLOW_HOST_WORKSPACE", "1");

    let state = AppState::new(&database_url).await.expect("database");
    let router = api::router(state.clone()).with_state(state);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let url = format!("http://{}", listener.local_addr().expect("address"));
    tokio::spawn(async move { axum::serve(listener, router).await.expect("serve") });
    let mut server = Server {
        http: reqwest::Client::new(),
        url,
        token: String::new(),
    };
    let account = json!({
        "email": format!("stop-{}@example.invalid", Uuid::new_v4()),
        "password": "kepler-test-pass"
    });
    let registered = server.post("/api/v1/auth/register", account).await;
    server.token = registered["token"].as_str().expect("token").to_string();

    // A terminal the page remembers and the server no longer has, as after a restart.
    let gone = format!(
        "{}/api/v1/workspace/pty/sessions/{}/resize",
        server.url,
        Uuid::new_v4()
    );
    let gone = server.http.post(gone).bearer_auth(&server.token);
    let gone = gone.json(&json!({ "cols": 80, "rows": 24 })).send().await;
    assert_eq!(gone.expect("resize").status(), 404);

    let events = server
        .http
        .get(format!("{}/api/v1/events/stream", server.url))
        .bearer_auth(&server.token)
        .send()
        .await
        .expect("events");

    // The page asks and goes away at once: the answer goes on without it.
    let session = format!("stop-{}", Uuid::new_v4().simple());
    let asked = server
        .http
        .post(format!("{}/api/v1/brain/stream", server.url))
        .bearer_auth(&server.token)
        .json(&json!({ "prompt": "Work", "sessionId": session, "modelId": "claude:haiku" }))
        .send()
        .await
        .expect("stream");
    drop(asked);
    let pid = until("the command", || async {
        let text = std::fs::read_to_string(&pid_file).ok()?;
        (!text.trim().is_empty()).then(|| text.trim().to_string())
    })
    .await;
    assert!(alive(&pid));
    let (listed, answer) = server.standing(&session).await;
    assert_eq!(listed["running"], true, "{listed}");
    assert_eq!(answer["state"], "running", "{answer}");
    // Time for the first words to be read.
    tokio::time::sleep(Duration::from_millis(500)).await;

    let stop = format!("/api/v1/brain/stream/sessions/{session}/stop");
    assert_eq!(server.post(&stop, json!({})).await["stopped"], 1);
    until("the end of the command", || async {
        (!alive(&pid)).then_some(())
    })
    .await;
    let answer = until("the end of the answer", || async {
        let (listed, answer) = server.standing(&session).await;
        (listed["running"] == false && answer["state"] != "running").then_some(answer)
    })
    .await;
    assert_eq!(answer["state"], "stopped", "{answer}");
    assert_eq!(answer["content"], "Half", "{answer}");
    assert_eq!(server.post(&stop, json!({})).await["stopped"], 0);

    // One that fails after its first words is a failed answer, not a short one.
    let session = format!("fall-{}", Uuid::new_v4().simple());
    let ask = json!({ "prompt": "Fall", "sessionId": session, "modelId": "claude:haiku" });
    let asked = server
        .http
        .post(format!("{}/api/v1/brain/stream", server.url));
    let asked = asked.bearer_auth(&server.token).json(&ask).send().await;
    let _ = asked.expect("stream").text().await;
    let (_, answer) = server.standing(&session).await;
    assert_eq!(answer["state"], "failed", "{answer}");
    assert!(
        answer["error"].to_string().contains("no credit left"),
        "{answer}"
    );

    // One refused before any model starts keeps its reason in the thread, so a reload still shows it.
    let refused = format!("refused-{}", Uuid::new_v4().simple());
    let ask = json!({ "prompt": "Work", "sessionId": refused, "modelId": "codex", "direct": true });
    let asked = server
        .http
        .post(format!("{}/api/v1/brain/stream", server.url));
    let asked = asked.bearer_auth(&server.token).json(&ask).send().await;
    let said = asked.expect("stream").text().await.expect("text");
    assert!(said.contains("available for Claude Code"), "{said}");
    let (listed, refusal) = server.standing(&refused).await;
    assert_eq!(listed["running"], false, "{listed}");
    assert_eq!(refusal["role"], "assistant", "{refusal}");
    assert_eq!(refusal["state"], "failed", "{refusal}");
    let reason = refusal["error"].to_string();
    assert!(reason.contains("available for Claude Code"), "{refusal}");

    // The changes an answer asked for are made by one window, and every device sees that they were.
    assert!(answer["appChanges"].is_null(), "{answer}");
    let turn = answer["id"].as_str().expect("turn");
    let report = format!("/api/v1/orchestrator/turns/{turn}/app-changes");
    let taken = json!({ "state": "taken" });
    assert_eq!(server.post(&report, taken.clone()).await["first"], true);
    assert_eq!(server.post(&report, taken).await["first"], false);
    let (_, answer) = server.standing(&session).await;
    assert_eq!(answer["appChanges"], "taken", "{answer}");
    let done = server.post(&report, json!({ "state": "done" })).await;
    assert_eq!(done["first"], true);
    let (_, answer) = server.standing(&session).await;
    assert_eq!(answer["appChanges"], "done", "{answer}");

    // The other pages heard the start and the end.
    let mut heard = String::new();
    let mut frames = events.bytes_stream();
    while !heard.contains("chat_answered") {
        let frame = tokio::time::timeout(Duration::from_secs(10), frames.next()).await;
        let frame = frame.expect("an event").expect("open").expect("bytes");
        heard.push_str(&String::from_utf8_lossy(&frame));
    }
    assert!(heard.contains("chat_started"), "{heard}");
    let _ = std::fs::remove_dir_all(&folder);
}
