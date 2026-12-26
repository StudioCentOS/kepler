//! One board for every project, over HTTP against PostgreSQL: a private project is not there for an agent,
//! "done" carries a proof, and work that lives in another product is shown here and changed there.
//! Runs only with KEPLER_TEST_DATABASE_URL.

use kepler_control_plane::{api, auth_delegated, state::AppState};
use reqwest::{Method, StatusCode};
use serde_json::{json, Value};
use uuid::Uuid;

struct Desk {
    url: String,
    http: reqwest::Client,
    /// The person, and an agent Kepler started for them.
    owner: String,
    agent: String,
}

impl Desk {
    async fn open() -> Option<Desk> {
        let database = std::env::var("KEPLER_TEST_DATABASE_URL").ok()?;
        let state = AppState::new(&database).await.expect("database");
        let router = api::router(state.clone()).with_state(state);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let url = format!("http://{}", listener.local_addr().expect("address"));
        tokio::spawn(async move { axum::serve(listener, router).await.expect("serve") });
        let http = reqwest::Client::new();
        let made: Value = http
            .post(format!("{url}/api/v1/auth/register"))
            .json(&json!({
                "email": format!("one-board-{}@example.com", Uuid::new_v4()),
                "password": "kepler-test-pass",
            }))
            .send()
            .await
            .expect("register")
            .json()
            .await
            .expect("session");
        let id = |value: &Value| -> Uuid { value.as_str().expect("id").parse().expect("uuid") };
        let agent = auth_delegated::mint(
            id(&made["user"]["id"]),
            id(&made["organization"]["id"]),
            chrono::Utc::now().timestamp(),
            600,
        );
        Some(Desk {
            url,
            http,
            owner: made["token"].as_str().expect("token").into(),
            agent,
        })
    }

    async fn call(
        &self,
        token: &str,
        method: Method,
        path: &str,
        body: Value,
    ) -> (StatusCode, Value) {
        let mut request = self
            .http
            .request(method, format!("{}/api/v1{path}", self.url))
            .bearer_auth(token);
        if !body.is_null() {
            request = request.json(&body);
        }
        let response = request.send().await.expect("request");
        let status = response.status();
        (status, response.json().await.unwrap_or(Value::Null))
    }

    async fn project(&self, name: &str) -> String {
        let (status, made) = self
            .call(
                &self.owner,
                Method::POST,
                "/projects",
                json!({ "name": name }),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{made}");
        made["project"]["id"].as_str().expect("project").into()
    }

    async fn card(&self, body: Value) -> Value {
        let (status, made) = self.call(&self.owner, Method::POST, "/tasks", body).await;
        assert!(status.is_success(), "{status} {made}");
        made["task"].clone()
    }
}

#[tokio::test]
async fn a_private_project_is_there_for_its_owner_and_for_no_agent() {
    let Some(desk) = Desk::open().await else {
        return;
    };
    let mine = desk.project("Mine alone").await;
    let work = desk.project("Work").await;
    let secret = desk
        .card(json!({ "projectId": mine, "title": "Call the doctor" }))
        .await;
    desk.card(json!({ "projectId": work, "title": "Ship it" }))
        .await;

    let path = format!("/projects/{mine}");
    let (status, _) = desk
        .call(
            &desk.agent,
            Method::PATCH,
            &path,
            json!({ "private": true }),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (_, before) = desk
        .call(&desk.agent, Method::GET, "/tasks", Value::Null)
        .await;
    assert!(before.to_string().contains("Call the doctor"));

    let (status, changed) = desk
        .call(
            &desk.owner,
            Method::PATCH,
            &path,
            json!({ "private": true }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{changed}");
    assert_eq!(changed["project"]["private"], json!(true));

    for list in ["/tasks", "/projects"] {
        let (_, seen) = desk.call(&desk.agent, Method::GET, list, Value::Null).await;
        assert!(!seen.to_string().contains(&mine), "{list}: {seen}");
        assert!(seen.to_string().contains(&work), "{list}: {seen}");
        let (_, seen) = desk.call(&desk.owner, Method::GET, list, Value::Null).await;
        assert!(seen.to_string().contains(&mine), "{list}: {seen}");
    }
    let card = format!("/tasks/{}", secret["id"].as_str().expect("id"));
    for (method, route, body) in [
        (Method::GET, card.as_str(), Value::Null),
        (Method::PATCH, card.as_str(), json!({ "status": "done" })),
        (
            Method::GET,
            &*format!("/projects/{mine}/brain-notes"),
            Value::Null,
        ),
        (
            Method::POST,
            "/tasks",
            json!({ "projectId": mine, "title": "From an agent" }),
        ),
        (Method::PATCH, &*path, json!({ "private": false })),
    ] {
        let (status, answer) = desk.call(&desk.agent, method, route, body).await;
        assert!(status.is_client_error(), "{route}: {status} {answer}");
        assert!(!answer.to_string().contains("doctor"), "{route}: {answer}");
    }
}

#[tokio::test]
async fn done_carries_a_proof() {
    let Some(desk) = Desk::open().await else {
        return;
    };
    let project = desk.project("Proofs").await;
    let card = desk
        .card(json!({ "projectId": project, "title": "Check the page" }))
        .await;
    let path = format!("/tasks/{}", card["id"].as_str().expect("id"));
    let done = json!({ "status": "done" });
    let (status, why) = desk
        .call(&desk.agent, Method::PATCH, &path, done.clone())
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{why}");
    assert!(why.to_string().contains("proof"), "{why}");
    let (status, _) = desk
        .call(
            &desk.agent,
            Method::POST,
            "/tasks",
            json!({ "projectId": project, "title": "Born done", "status": "done" }),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    let (status, told) = desk
        .call(
            &desk.agent,
            Method::PATCH,
            &path,
            json!({ "status": "done", "addEvidence": "12 of 12 checks passed" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{told}");
    assert_eq!(told["task"]["evidence"], json!(["12 of 12 checks passed"]));

    let other = desk
        .card(json!({ "projectId": project, "title": "By hand" }))
        .await;
    let (status, told) = desk
        .call(
            &desk.owner,
            Method::PATCH,
            &format!("/tasks/{}", other["id"].as_str().expect("id")),
            done,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{told}");
    let proof = told["task"]["evidence"][0].as_str().unwrap_or_default();
    assert!(proof.starts_with("Accepted by "), "{told}");
}

#[tokio::test]
async fn work_of_another_product_is_one_card_and_changes_there() {
    let Some(desk) = Desk::open().await else {
        return;
    };
    let project = desk.project("Elsewhere").await;
    let sent = |status: &str| {
        json!({
            "projectId": project, "title": "Answer a client", "status": status,
            "sourceProvider": "er0s", "sourceRef": "task-1",
            "sourceUrl": "https://example.com/app/tasks/1",
        })
    };
    let first = desk.card(sent("todo")).await;
    assert_eq!(first["sourceUrl"], json!("https://example.com/app/tasks/1"));
    let same = desk.card(sent("todo")).await;
    assert_eq!(same["id"], first["id"]);
    assert_eq!(
        same["updatedAt"], first["updatedAt"],
        "nothing new, no new date"
    );
    let moved = desk.card(sent("in_progress")).await;
    assert_eq!(moved["id"], first["id"]);
    assert_eq!(moved["status"], json!("in_progress"));

    let (status, why) = desk
        .call(
            &desk.owner,
            Method::PATCH,
            &format!("/tasks/{}", first["id"].as_str().expect("id")),
            json!({ "status": "todo" }),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{why}");
}
