//! The account export over HTTP against PostgreSQL: a person gets their own data, never anyone
//! else's, and never a secret. Runs only with KEPLER_TEST_DATABASE_URL.

use kepler_control_plane::{api, state::AppState};
use reqwest::{Method, StatusCode};
use serde_json::{json, Value};
use uuid::Uuid;

struct Server {
    url: String,
    http: reqwest::Client,
}

impl Server {
    async fn start(database_url: &str) -> Server {
        let state = AppState::new(database_url).await.expect("database");
        let router = api::router(state.clone()).with_state(state);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let url = format!("http://{}", listener.local_addr().expect("address"));
        tokio::spawn(async move { axum::serve(listener, router).await.expect("serve") });
        Server {
            url,
            http: reqwest::Client::new(),
        }
    }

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

    async fn register(&self, label: &str) -> (String, String) {
        let email = format!("{label}-{}@example.com", Uuid::new_v4());
        let (status, value) = self
            .call(
                Method::POST,
                "/api/v1/auth/register",
                None,
                json!({ "email": email, "password": "kepler-test-pass" }),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{value}");
        (email, value["token"].as_str().expect("token").to_string())
    }
}

#[tokio::test]
async fn a_person_exports_their_own_data_and_no_secret() {
    let Some(database_url) = std::env::var("KEPLER_TEST_DATABASE_URL").ok() else {
        return;
    };
    let server = Server::start(&database_url).await;
    let (email, token) = server.register("export").await;
    let (_, other) = server.register("someone-else").await;

    let (status, value) = server
        .call(
            Method::POST,
            "/api/v1/projects",
            Some(&token),
            json!({ "name": "Exported project" }),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{value}");
    let project = value["project"]["id"]
        .as_str()
        .expect("project")
        .to_string();
    let (status, _) = server
        .call(
            Method::POST,
            "/api/v1/tasks",
            Some(&token),
            json!({ "projectId": project, "title": "Card in the export" }),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED);
    // Another person's project must not appear.
    server
        .call(
            Method::POST,
            "/api/v1/projects",
            Some(&other),
            json!({ "name": "Not yours" }),
        )
        .await;

    let (status, _) = server
        .call(Method::GET, "/api/v1/account/export", None, Value::Null)
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    let (status, export) = server
        .call(
            Method::GET,
            "/api/v1/account/export",
            Some(&token),
            Value::Null,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{export}");
    assert_eq!(export["account"]["email"], email.as_str());
    assert_eq!(
        export["projectsOwned"].as_array().expect("projects").len(),
        1
    );
    assert_eq!(export["projectsOwned"][0]["name"], "Exported project");
    assert_eq!(export["taskCards"][0]["title"], "Card in the export");
    assert!(!export["memberships"]
        .as_array()
        .expect("memberships")
        .is_empty());
    assert!(!export["sessions"].as_array().expect("sessions").is_empty());

    // No secret: not the password hash, not a token hash, and no other person's rows.
    let text = export.to_string();
    assert!(
        !text.contains("password_hash"),
        "the export leaks a password hash field"
    );
    assert!(
        !text.contains("token_hash"),
        "the export leaks a token hash field"
    );
    assert!(
        !text.contains("Not yours"),
        "the export leaks another person's project"
    );
}
