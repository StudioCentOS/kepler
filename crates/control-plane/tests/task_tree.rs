//! The task tree over HTTP against PostgreSQL: parents at any depth, order among siblings, moves that
//! cannot make a loop, and what deleting a parent takes with it. Runs only with KEPLER_TEST_DATABASE_URL.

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
        token: &str,
        body: Value,
    ) -> (StatusCode, Value) {
        let mut request = self
            .http
            .request(method, format!("{}{path}", self.url))
            .bearer_auth(token);
        if !body.is_null() {
            request = request.json(&body);
        }
        let response = request.send().await.expect("request");
        let status = response.status();
        (status, response.json().await.unwrap_or(Value::Null))
    }

    async fn register(&self) -> String {
        let email = format!("tree-{}@example.com", Uuid::new_v4());
        let response = self
            .http
            .post(format!("{}/api/v1/auth/register", self.url))
            .json(&json!({ "email": email, "password": "kepler-test-pass" }))
            .send()
            .await
            .expect("register");
        assert_eq!(response.status(), StatusCode::CREATED);
        let value: Value = response.json().await.expect("json");
        value["token"].as_str().expect("token").to_string()
    }

    async fn project(&self, token: &str, name: &str) -> String {
        let (status, value) = self
            .call(
                Method::POST,
                "/api/v1/projects",
                token,
                json!({ "name": name }),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{value}");
        value["project"]["id"].as_str().expect("project").into()
    }
}

impl Server {
    async fn card(&self, token: &str, project: &str, title: &str, parent: Option<&str>) -> String {
        let mut body = json!({ "projectId": project, "title": title });
        if let Some(parent) = parent {
            body["parentId"] = json!(parent);
        }
        let (status, value) = self.call(Method::POST, "/api/v1/tasks", token, body).await;
        assert_eq!(status, StatusCode::CREATED, "{value}");
        value["task"]["id"].as_str().expect("card").to_string()
    }

    async fn tree(&self, token: &str, project: &str) -> Vec<(String, Option<String>, i64)> {
        let (_, value) = self
            .call(Method::GET, "/api/v1/tasks", token, Value::Null)
            .await;
        let mut rows: Vec<(String, Option<String>, i64)> = value["tasks"]
            .as_array()
            .expect("tasks")
            .iter()
            .filter(|card| card["projectId"] == project)
            .map(|card| {
                (
                    card["title"].as_str().expect("title").to_string(),
                    card["parentId"].as_str().map(str::to_string),
                    card["position"].as_i64().expect("position"),
                )
            })
            .collect();
        rows.sort_by_key(|row| row.2);
        rows
    }
}

#[tokio::test]
async fn cards_form_a_tree_that_cannot_loop_and_goes_away_with_its_parent() {
    let Some(database_url) = std::env::var("KEPLER_TEST_DATABASE_URL").ok() else {
        return;
    };
    let server = Server::start(&database_url).await;
    let token = server.register().await;
    let alpha = server.project(&token, "Tree alpha").await;
    let beta = server.project(&token, "Tree beta").await;

    // Four levels deep, and the siblings keep the order they were made in.
    let backend = server.card(&token, &alpha, "Backend", None).await;
    let frontend = server.card(&token, &alpha, "Frontend", None).await;
    let api = server.card(&token, &alpha, "API", Some(&backend)).await;
    let database = server
        .card(&token, &alpha, "Database", Some(&backend))
        .await;
    let auth = server
        .card(&token, &alpha, "Authentication", Some(&api))
        .await;
    let jwt = server.card(&token, &alpha, "JWT", Some(&auth)).await;
    let rows = server.tree(&token, &alpha).await;
    let order = |parent: Option<&str>| -> Vec<String> {
        rows.iter()
            .filter(|row| row.1.as_deref() == parent)
            .map(|row| row.0.clone())
            .collect()
    };
    assert_eq!(order(None), ["Backend", "Frontend"]);
    assert_eq!(order(Some(&backend)), ["API", "Database"]);
    assert_eq!(order(Some(&auth)), ["JWT"]);

    // A parent from another project is refused.
    let elsewhere = server.card(&token, &beta, "Elsewhere", None).await;
    let (status, _) = server
        .call(
            Method::POST,
            "/api/v1/tasks",
            &token,
            json!({ "projectId": alpha, "title": "Orphan", "parentId": elsewhere }),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = server
        .call(
            Method::POST,
            &format!("/api/v1/tasks/{api}/move"),
            &token,
            json!({ "parentId": elsewhere }),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // No card goes under itself or under its own descendant.
    for target in [&backend, &jwt, &auth] {
        let (status, value) = server
            .call(
                Method::POST,
                &format!("/api/v1/tasks/{backend}/move"),
                &token,
                json!({ "parentId": target }),
            )
            .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{value}");
    }

    // Database moves before API, then JWT moves to the top level, and the order follows.
    let (status, value) = server
        .call(
            Method::POST,
            &format!("/api/v1/tasks/{database}/move"),
            &token,
            json!({ "parentId": backend, "beforeId": api }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(value["task"]["parentId"], backend.as_str());
    let rows = server.tree(&token, &alpha).await;
    let kids: Vec<&str> = rows
        .iter()
        .filter(|row| row.1.as_deref() == Some(backend.as_str()))
        .map(|row| row.0.as_str())
        .collect();
    assert_eq!(kids, ["Database", "API"]);

    let (status, value) = server
        .call(
            Method::POST,
            &format!("/api/v1/tasks/{jwt}/move"),
            &token,
            json!({ "parentId": "", "beforeId": frontend }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert!(value["task"].get("parentId").is_none());
    let rows = server.tree(&token, &alpha).await;
    let roots: Vec<&str> = rows
        .iter()
        .filter(|row| row.1.is_none())
        .map(|row| row.0.as_str())
        .collect();
    assert_eq!(roots, ["Backend", "JWT", "Frontend"]);

    // A sibling that is not under the target parent cannot be named as the place.
    let (status, _) = server
        .call(
            Method::POST,
            &format!("/api/v1/tasks/{jwt}/move"),
            &token,
            json!({ "parentId": backend, "beforeId": frontend }),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // Deleting a parent deletes everything below it, and only that.
    let (status, _) = server
        .call(
            Method::DELETE,
            &format!("/api/v1/tasks/{backend}"),
            &token,
            Value::Null,
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let left: Vec<String> = server
        .tree(&token, &alpha)
        .await
        .into_iter()
        .map(|row| row.0)
        .collect();
    assert_eq!(left, ["JWT", "Frontend"]);
    assert_eq!(server.tree(&token, &beta).await.len(), 1);
}
