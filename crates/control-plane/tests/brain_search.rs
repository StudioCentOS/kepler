//! Project brain search over HTTP against a real PostgreSQL.
//!
//! Runs only with `KEPLER_TEST_DATABASE_URL`, like the other PostgreSQL tests.

use kepler_control_plane::{api, state::AppState};
use reqwest::{Method, StatusCode};
use serde_json::{json, Value};
use uuid::Uuid;

struct Server {
    url: String,
    http: reqwest::Client,
}

struct Account {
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
        let text = response.text().await.unwrap_or_default();
        (
            status,
            serde_json::from_str(&text).unwrap_or(Value::String(text)),
        )
    }

    async fn register(&self) -> Account {
        let email = format!("defense-{}@example.invalid", Uuid::new_v4());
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
            token: text(&value["token"]),
        }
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
        http: reqwest::Client::new(),
    })
}

#[tokio::test]
async fn project_brain_search_finds_active_scoped_entries_by_title_and_body() {
    let Some(server) = server().await else {
        return;
    };
    let owner = server.register().await;
    let marker = Uuid::new_v4().simple().to_string();

    let (status, project) = server
        .call(
            Method::POST,
            "/api/v1/projects",
            Some(&owner.token),
            json!({ "name": format!("search-{marker}") }),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{project}");
    let project_id = text(&project["id"]);

    let (status, entry) = server
        .call(
            Method::POST,
            "/api/v1/brain/entries",
            Some(&owner.token),
            json!({
                "scope": "project",
                "scope_id": project_id,
                "kind": "context",
                "title": format!("title-{marker}"),
                "content": format!("body about worktree {marker}"),
            }),
        )
        .await;
    assert!(status.is_success(), "{entry}");
    let entry_id = text(&entry["id"]);

    // A draft is not injected anywhere, so it is not found either.
    let path = format!("/api/v1/projects/{project_id}/brain/search?q={marker}");
    let (status, value) = server
        .call(Method::GET, &path, Some(&owner.token), Value::Null)
        .await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(
        value["entries"].as_array().map(Vec::len),
        Some(0),
        "{value}"
    );

    let (status, value) = server
        .call(
            Method::PATCH,
            &format!("/api/v1/brain/entries/{entry_id}"),
            Some(&owner.token),
            json!({ "status": "active" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{value}");

    let (status, value) = server
        .call(Method::GET, &path, Some(&owner.token), Value::Null)
        .await;
    assert_eq!(status, StatusCode::OK, "{value}");
    let entries = value["entries"].as_array().expect("entries array");
    assert_eq!(entries.len(), 1, "{value}");
    assert_eq!(text(&entries[0]["id"]), entry_id);
}

#[tokio::test]
async fn brain_entries_are_ranked_by_relevance_not_only_by_recency() {
    let Some(server) = server().await else {
        return;
    };
    let owner = server.register().await;
    let marker = Uuid::new_v4().simple().to_string();

    let (status, project) = server
        .call(
            Method::POST,
            "/api/v1/projects",
            Some(&owner.token),
            json!({ "name": format!("rank-{marker}") }),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{project}");
    let project_id = text(&project["id"]);

    // The title match is written first, so plain recency would put the body match above it.
    let mut ids = Vec::new();
    for (title, content) in [
        (format!("{marker} deploy runbook"), "steps".to_string()),
        (
            "unrelated title".to_string(),
            format!("a passing mention of {marker}"),
        ),
    ] {
        let (status, entry) = server
            .call(
                Method::POST,
                "/api/v1/brain/entries",
                Some(&owner.token),
                json!({
                    "scope": "project",
                    "scope_id": project_id,
                    "kind": "context",
                    "title": title,
                    "content": content,
                }),
            )
            .await;
        assert!(status.is_success(), "{entry}");
        let id = text(&entry["id"]);
        let (status, value) = server
            .call(
                Method::PATCH,
                &format!("/api/v1/brain/entries/{id}"),
                Some(&owner.token),
                json!({ "status": "active" }),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{value}");
        ids.push(id);
    }

    let (status, value) = server
        .call(
            Method::GET,
            &format!("/api/v1/brain/entries?scope=project&scope_id={project_id}&q={marker}&status=active"),
            Some(&owner.token),
            Value::Null,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{value}");
    let found: Vec<String> = value
        .as_array()
        .expect("array")
        .iter()
        .map(|entry| text(&entry["id"]))
        .collect();
    assert_eq!(
        found,
        vec![ids[0].clone(), ids[1].clone()],
        "title match first: {value}"
    );
}

#[tokio::test]
async fn brain_context_lists_the_titles_it_injects_not_only_a_count() {
    let Some(server) = server().await else {
        return;
    };
    let owner = server.register().await;
    let marker = Uuid::new_v4().simple().to_string();

    let (status, project) = server
        .call(
            Method::POST,
            "/api/v1/projects",
            Some(&owner.token),
            json!({ "name": format!("ctx-{marker}") }),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{project}");
    let project_id = text(&project["id"]);

    let (status, entry) = server
        .call(
            Method::POST,
            "/api/v1/brain/entries",
            Some(&owner.token),
            json!({
                "scope": "project",
                "scope_id": project_id,
                "kind": "context",
                "title": format!("title-{marker}"),
                "content": "body",
            }),
        )
        .await;
    assert!(status.is_success(), "{entry}");
    let (status, value) = server
        .call(
            Method::PATCH,
            &format!("/api/v1/brain/entries/{}", text(&entry["id"])),
            Some(&owner.token),
            json!({ "status": "active" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{value}");

    let (status, draft) = server
        .call(
            Method::POST,
            "/api/v1/brain/entries",
            Some(&owner.token),
            json!({
                "scope": "project",
                "scope_id": project_id,
                "kind": "context",
                "title": format!("draft-{marker}"),
                "content": "not injected",
            }),
        )
        .await;
    assert!(status.is_success(), "{draft}");

    let (status, value) = server
        .call(
            Method::GET,
            &format!("/api/v1/brain/context?projectId={project_id}"),
            Some(&owner.token),
            Value::Null,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{value}");
    let listed: Vec<String> = value["context"]["scopedMemory"]
        .as_array()
        .expect("scopedMemory array")
        .iter()
        .map(|item| text(&item["title"]))
        .collect();
    assert!(listed.contains(&format!("title-{marker}")), "{listed:?}");
    assert_eq!(value["context"]["scopedMemoryCount"], listed.len());
    assert!(
        listed
            .iter()
            .all(|title| title != &format!("draft-{marker}")),
        "draft notes are not injected: {listed:?}"
    );
}

#[tokio::test]
async fn organization_brain_search_finds_active_scoped_entries_by_title_and_body() {
    let Some(server) = server().await else {
        return;
    };
    let owner = server.register().await;
    let marker = Uuid::new_v4().simple().to_string();
    let mut active_ids = Vec::new();
    let mut organization_id = String::new();

    for (title, content) in [
        (format!("title-{marker}"), "body".to_string()),
        ("other title".to_string(), format!("body with {marker}")),
        (format!("draft-{marker}"), "draft body".to_string()),
    ] {
        let (status, entry) = server
            .call(
                Method::POST,
                "/api/v1/brain/entries",
                Some(&owner.token),
                json!({
                    "scope": "organization",
                    "kind": "context",
                    "title": title,
                    "content": content,
                }),
            )
            .await;
        assert!(status.is_success(), "{entry}");
        let id = text(&entry["id"]);
        if organization_id.is_empty() {
            organization_id = text(&entry["organization_id"]);
        }
        if !title.starts_with("draft-") {
            let (status, value) = server
                .call(
                    Method::PATCH,
                    &format!("/api/v1/brain/entries/{id}"),
                    Some(&owner.token),
                    json!({ "status": "active" }),
                )
                .await;
            assert_eq!(status, StatusCode::OK, "{value}");
            active_ids.push(id);
        }
    }

    // Private owner notes stay out of the organization-wide search.
    let (status, owner_entry) = server
        .call(
            Method::POST,
            "/api/v1/brain/entries",
            Some(&owner.token),
            json!({
                "scope": "owner",
                "kind": "context",
                "title": format!("owner-{marker}"),
                "content": "private note",
            }),
        )
        .await;
    assert!(status.is_success(), "{owner_entry}");
    let (status, value) = server
        .call(
            Method::PATCH,
            &format!("/api/v1/brain/entries/{}", text(&owner_entry["id"])),
            Some(&owner.token),
            json!({ "status": "active" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{value}");

    let (status, value) = server
        .call(
            Method::GET,
            &format!("/api/v1/organizations/{organization_id}/brain/search?q={marker}"),
            Some(&owner.token),
            Value::Null,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{value}");
    let mut found: Vec<String> = value["scoped_entries"]
        .as_array()
        .expect("scoped_entries array")
        .iter()
        .map(|entry| text(&entry["id"]))
        .collect();
    // The order is the full-text rank, and how a random hex marker tokenizes decides which of the two
    // matches ranks first. The test is about which entries come back, not their order.
    found.sort();
    active_ids.sort();
    assert_eq!(
        found, active_ids,
        "active title and body matches are returned, drafts are not: {value}"
    );
}
