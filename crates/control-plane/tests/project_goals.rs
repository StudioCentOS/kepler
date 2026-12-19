//! Project goals over HTTP against PostgreSQL: create, link cards, progress, isolation between
//! projects, and what deleting a goal leaves behind. Runs only with KEPLER_TEST_DATABASE_URL.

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
        let email = format!("goals-{}@example.com", Uuid::new_v4());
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

#[tokio::test]
async fn goals_group_cards_report_progress_and_stay_inside_their_project() {
    let Some(database_url) = std::env::var("KEPLER_TEST_DATABASE_URL").ok() else {
        return;
    };
    let server = Server::start(&database_url).await;
    let token = server.register().await;
    let alpha = server.project(&token, "Goals alpha").await;
    let beta = server.project(&token, "Goals beta").await;

    // A goal needs a title and a project of this organization.
    let (status, _) = server
        .call(
            Method::POST,
            "/api/v1/goals",
            &token,
            json!({ "projectId": alpha, "title": "x" }),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = server
        .call(
            Method::POST,
            "/api/v1/goals",
            &token,
            json!({ "projectId": Uuid::new_v4(), "title": "Nowhere" }),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (status, value) = server
        .call(
            Method::POST,
            "/api/v1/goals",
            &token,
            json!({ "projectId": alpha, "title": "Ship the beta", "dueDate": "2027-01-31" }),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{value}");
    let goal = value["goal"]["id"].as_str().expect("goal").to_string();
    assert_eq!(value["goal"]["status"], "open");
    assert_eq!(value["goal"]["cardCount"], 0);

    // A card is created into the goal; a goal of another project is refused.
    let (status, value) = server
        .call(
            Method::POST,
            "/api/v1/tasks",
            &token,
            json!({ "projectId": alpha, "title": "Write the login page", "goalId": goal }),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{value}");
    assert_eq!(value["task"]["goalId"], goal.as_str());
    let first_card = value["task"]["id"].as_str().expect("card").to_string();
    let (status, _) = server
        .call(
            Method::POST,
            "/api/v1/tasks",
            &token,
            json!({ "projectId": beta, "title": "Belongs elsewhere", "goalId": goal }),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // A second card is linked afterwards with a patch; a patch into a foreign goal is refused.
    let (status, value) = server
        .call(
            Method::POST,
            "/api/v1/tasks",
            &token,
            json!({ "projectId": alpha, "title": "Write the signup page" }),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{value}");
    assert!(value["task"].get("goalId").is_none());
    let second_card = value["task"]["id"].as_str().expect("card").to_string();
    let (status, value) = server
        .call(
            Method::PATCH,
            &format!("/api/v1/tasks/{second_card}"),
            &token,
            json!({ "goalId": goal }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(value["task"]["goalId"], goal.as_str());
    let beta_goal: String = {
        let (_, value) = server
            .call(
                Method::POST,
                "/api/v1/goals",
                &token,
                json!({ "projectId": beta, "title": "Beta only" }),
            )
            .await;
        value["goal"]["id"].as_str().expect("goal").into()
    };
    let (status, _) = server
        .call(
            Method::PATCH,
            &format!("/api/v1/tasks/{second_card}"),
            &token,
            json!({ "goalId": beta_goal }),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // Finishing one of the two cards moves the progress to one of two.
    let (status, _) = server
        .call(
            Method::PATCH,
            &format!("/api/v1/tasks/{first_card}"),
            &token,
            json!({ "status": "done" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let (_, value) = server
        .call(
            Method::GET,
            &format!("/api/v1/goals?projectId={alpha}"),
            &token,
            Value::Null,
        )
        .await;
    let goals = value["goals"].as_array().expect("goals");
    assert_eq!(goals.len(), 1, "the other project's goal is not listed");
    assert_eq!(
        (
            goals[0]["cardCount"].as_i64(),
            goals[0]["doneCount"].as_i64()
        ),
        (Some(2), Some(1))
    );

    // The goal can be closed, renamed, and refuses a made-up status.
    let (status, value) = server
        .call(
            Method::PATCH,
            &format!("/api/v1/goals/{goal}"),
            &token,
            json!({ "status": "done", "title": "Beta shipped" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(value["goal"]["status"], "done");
    assert_eq!(value["goal"]["title"], "Beta shipped");
    let (status, _) = server
        .call(
            Method::PATCH,
            &format!("/api/v1/goals/{goal}"),
            &token,
            json!({ "status": "finished" }),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // A card can leave its goal, and deleting the goal keeps the cards of the project.
    let (status, value) = server
        .call(
            Method::PATCH,
            &format!("/api/v1/tasks/{second_card}"),
            &token,
            json!({ "goalId": "" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert!(value["task"].get("goalId").is_none());
    let (status, _) = server
        .call(
            Method::DELETE,
            &format!("/api/v1/goals/{goal}"),
            &token,
            Value::Null,
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let (_, value) = server
        .call(Method::GET, "/api/v1/tasks", &token, Value::Null)
        .await;
    let kept = value["tasks"]
        .as_array()
        .expect("tasks")
        .iter()
        .filter(|card| card["projectId"] == alpha.as_str())
        .count();
    assert_eq!(kept, 2);
    let (status, _) = server
        .call(
            Method::DELETE,
            &format!("/api/v1/goals/{goal}"),
            &token,
            Value::Null,
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}
