//! Hub phase D: read-only production view over HTTP against PostgreSQL.
//! Runs only with KEPLER_TEST_DATABASE_URL.

use kepler_control_plane::{api, state::AppState};
use reqwest::{Method, StatusCode};
use serde_json::{json, Value};
use uuid::Uuid;

struct Server {
    url: String,
    state: AppState,
    http: reqwest::Client,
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
    async fn register(&self) -> String {
        let email = format!("hub-d-{}@example.com", Uuid::new_v4());
        let (status, value) = self
            .call(
                Method::POST,
                "/api/v1/auth/register",
                None,
                json!({ "email": email, "password": "kepler-test-pass" }),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{value}");
        value["token"].as_str().expect("token").to_string()
    }
    async fn project(&self, token: &str, name: &str) -> Uuid {
        let (status, value) = self
            .call(
                Method::POST,
                "/api/v1/projects",
                Some(token),
                json!({ "name": name }),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{value}");
        value["project"]["id"]
            .as_str()
            .expect("project")
            .parse()
            .expect("uuid")
    }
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

#[tokio::test]
async fn production_view_joins_incident_failed_run_agent_and_unknown_when_no_checks() {
    let Some(server) = server().await else {
        return;
    };
    let token = server.register().await;
    let project = server.project(&token, "Hub D project").await;
    let bare = server.project(&token, "Hub D bare").await;
    let (status, value) = server
        .call(
            Method::GET,
            &format!("/api/v1/projects/{bare}/production"),
            Some(&token),
            Value::Null,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(value["overallStatus"], "unknown");
    assert!(value["services"].as_array().expect("services").is_empty());

    let (status, incident) = server
        .call(
            Method::POST,
            "/api/v1/incidents",
            Some(&token),
            json!({
                "title": "Checkout latency", "severity": "sev1", "projectId": project
            }),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{incident}");
    let run_id = Uuid::new_v4();
    sqlx::query("INSERT INTO runs (id, project_id, goal, status) VALUES ($1,$2,$3,'failed')")
        .bind(run_id)
        .bind(project)
        .bind("Ship the failed release")
        .execute(&server.state.db)
        .await
        .expect("run");
    let pane = format!("w{}:p1", &Uuid::new_v4().simple().to_string()[..6]);
    let (status, session) = server
        .call(
            Method::POST,
            "/api/v1/herdr/sessions",
            Some(&token),
            json!({
                "paneId": pane, "name": "release monitor", "projectId": project, "state": "working"
            }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{session}");

    let (status, view) = server
        .call(
            Method::GET,
            &format!("/api/v1/projects/{project}/production"),
            Some(&token),
            Value::Null,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{view}");
    assert_eq!(view["overallStatus"], "unknown");
    assert!(view["openIncidents"]
        .as_array()
        .expect("incidents")
        .iter()
        .any(|item| item["title"] == "Checkout latency"));
    assert!(view["failedRuns"]
        .as_array()
        .expect("runs")
        .iter()
        .any(|item| item["id"] == run_id.to_string()));
    assert!(view["activeAgents"]
        .as_array()
        .expect("agents")
        .iter()
        .any(|item| item["name"] == "release monitor"));
    assert_eq!(view["services"].as_array().expect("services").len(), 0);

    // Viewer in the same organization can read; another organization gets 404.
    let viewer_email = format!("hub-d-viewer-{}@example.com", Uuid::new_v4());
    let (_, viewer) = server
        .call(
            Method::POST,
            "/api/v1/auth/register",
            None,
            json!({ "email": viewer_email, "password": "kepler-test-pass" }),
        )
        .await;
    let viewer_id: Uuid = viewer["user"]["id"]
        .as_str()
        .expect("user")
        .parse()
        .expect("uuid");
    let org: Uuid =
        sqlx::query_scalar("SELECT organization_id FROM memberships WHERE user_id = $1")
            .bind(viewer_id)
            .fetch_one(&server.state.db)
            .await
            .expect("org");
    // From the project itself: the oldest user of the database may belong to an earlier run.
    let owner_org: Uuid = sqlx::query_scalar("SELECT organization_id FROM projects WHERE id = $1")
        .bind(project)
        .fetch_one(&server.state.db)
        .await
        .expect("owner org");
    sqlx::query("UPDATE memberships SET organization_id = $2, role = 'viewer' WHERE user_id = $1")
        .bind(viewer_id)
        .bind(owner_org)
        .execute(&server.state.db)
        .await
        .expect("viewer");
    let viewer_token = viewer["token"].as_str().expect("token");
    let (status, _) = server
        .call(
            Method::GET,
            &format!("/api/v1/projects/{project}/production"),
            Some(viewer_token),
            Value::Null,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "viewer reads production view");
    let _ = org;
    let other = server.register().await;
    let (status, _) = server
        .call(
            Method::GET,
            &format!("/api/v1/projects/{project}/production"),
            Some(&other),
            Value::Null,
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}
