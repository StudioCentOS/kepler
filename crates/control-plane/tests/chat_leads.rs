//! One orchestrator and a lead for each project: a request about two projects reaches both leads, a
//! lead writes to no other lead, and the next answer of the Orchestrator reads what they said.
//!
//! Runs only with `KEPLER_TEST_DATABASE_URL`. It is its own test binary because it points the process
//! at a stand-in for Claude Code.
#![cfg(unix)]

use std::time::Duration;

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

    async fn post(&self, path: &str, body: Value) -> reqwest::Response {
        let request = self.http.post(format!("{}{path}", self.url));
        let request = request.bearer_auth(&self.token).json(&body);
        let response = request.send().await.expect("post");
        let status = response.status();
        assert!(status.is_success(), "{path}: {status}");
        response
    }

    async fn project(&self, name: &str) -> String {
        let made: Value = self
            .post("/api/v1/projects", json!({ "name": name }))
            .await
            .json()
            .await
            .expect("project");
        let id = made["project"]["id"].as_str().or(made["id"].as_str());
        id.unwrap_or_else(|| panic!("{made}")).to_string()
    }

    async fn ask(&self, session: &str, project: &str, prompt: &str) {
        let body = json!({
            "prompt": prompt, "sessionId": session, "projectId": project, "modelId": "claude:haiku"
        });
        let answer = self.post("/api/v1/brain/stream", body).await;
        let _ = answer.text().await;
    }

    async fn turns(&self, session: &str) -> Vec<Value> {
        let path = format!("/api/v1/brain/stream/sessions/{session}/turns");
        self.get(&path).await["turns"]
            .as_array()
            .expect("turns")
            .clone()
    }

    /// The conversation, once its last answer is over.
    async fn finished(&self, session: &str) -> Vec<Value> {
        for _ in 0..100 {
            let turns = self.turns(session).await;
            if turns.len() >= 2 && turns.last().expect("answer")["state"] == "done" {
                return turns;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("no answer: {:?}", self.turns(session).await);
    }
}

fn says(text: &str) -> String {
    json!({"type": "stream_event", "event": {"delta": {"type": "text_delta", "text": text}}})
        .to_string()
}

#[tokio::test]
async fn a_request_about_two_projects_reaches_both_leads() {
    use std::os::unix::fs::PermissionsExt;
    let Ok(database_url) = std::env::var("KEPLER_TEST_DATABASE_URL") else {
        return;
    };
    let folder = std::env::temp_dir().join(format!("kepler-leads-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&folder).expect("folder");
    let tell = |project: &str, text: &str| {
        format!(
            "ACTION: {}",
            json!({"do": "tell_lead", "project": project, "text": text})
        )
    };
    let both = says(&format!(
        "I write to both.\n{}\n{}\n",
        tell("Alpha", "Fix the login"),
        tell("Beta", "Update the prices")
    ));
    let lead = says(&format!(
        "Login fixed, tests pass.\n{}\n",
        tell("Beta", "Do my work")
    ));
    std::fs::write(folder.join("both"), both + "\n").expect("both");
    std::fs::write(folder.join("lead"), lead + "\n").expect("lead");
    std::fs::write(folder.join("plain"), says("All well.") + "\n").expect("plain");
    // The instructions are kept, one file for each kind of question.
    let cli = folder.join("claude");
    std::fs::write(
        &cli,
        format!(
            "#!/bin/sh\ncd '{}'\nasked=$(cat)\ncase \"$asked\" in\n*'From the Orchestrator'*) kind=lead;;\n*'How is it going'*) kind=plain;;\n*) kind=both;;\nesac\nfor given in \"$@\"; do [ \"$before\" = --system-prompt-file ] && cp \"$given\" \"told-$kind\"; before=$given; done\ncat \"$kind\"\n",
            folder.display()
        ),
    )
    .expect("cli");
    std::fs::set_permissions(&cli, std::fs::Permissions::from_mode(0o755)).expect("mode");
    std::env::set_var("KEPLER_CLAUDE_BIN", &cli);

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
        "email": format!("leads-{}@example.invalid", Uuid::new_v4()),
        "password": "kepler-test-pass"
    });
    let registered: Value = server
        .post("/api/v1/auth/register", account)
        .await
        .json()
        .await
        .expect("account");
    server.token = registered["token"].as_str().expect("token").to_string();
    let (alpha, beta) = (server.project("Alpha").await, server.project("Beta").await);

    let session = format!("both-{}", Uuid::new_v4().simple());
    server
        .ask(&session, &alpha, "Fix the login and update the prices")
        .await;

    let first = server.finished(&alpha).await;
    let second = server.finished(&beta).await;
    let said = |turns: &[Value]| turns[0]["content"].as_str().expect("content").to_string();
    assert_eq!(said(&first), "From the Orchestrator: Fix the login");
    assert_eq!(said(&second), "From the Orchestrator: Update the prices");
    let cards = server.finished(&session).await[1]["artifacts"].clone();
    let states: Vec<&Value> = cards
        .as_array()
        .expect("cards")
        .iter()
        .map(|card| &card["actionState"])
        .collect();
    assert_eq!(states, ["done", "done"], "{cards}");

    // The lead of Alpha tried to give its work to Beta: refused, and Beta got one message only.
    let card = first[1]["artifacts"][0].clone();
    assert_eq!(card["actionState"], "failed", "{card}");
    assert_eq!(second.len(), 2, "{second:?}");

    // Each lead is in the list of its project.
    let listed = server.get("/api/v1/brain/sessions").await.to_string();
    assert!(
        listed.contains(&alpha) && listed.contains("\"Lead\""),
        "{listed}"
    );

    server.ask(&session, &alpha, "How is it going").await;
    let told = std::fs::read_to_string(folder.join("told-plain")).expect("instructions");
    assert!(told.contains("- Beta: 0 task(s) at work"), "{told}");
    assert!(told.contains("Login fixed, tests pass."), "{told}");
    let told = std::fs::read_to_string(folder.join("told-lead")).expect("instructions");
    assert!(told.contains("You are the lead of this project"));
    assert!(!told.contains("Where each project stands now"));
    let _ = std::fs::remove_dir_all(&folder);
}
