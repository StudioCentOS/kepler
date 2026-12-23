//! Deleting an account over HTTP against PostgreSQL: nothing of the person is left in any column of the
//! database, the shared work stays, and the audit log still verifies. Runs only with
//! KEPLER_TEST_DATABASE_URL.

use kepler_control_plane::{api, state::AppState};
use reqwest::{Method, StatusCode};
use serde_json::{json, Value};
use sqlx::PgPool;
use uuid::Uuid;

struct Server {
    url: String,
    http: reqwest::Client,
    db: PgPool,
}

struct Person {
    id: Uuid,
    organization: Uuid,
    email: String,
    token: String,
}

impl Server {
    async fn start() -> Option<Server> {
        let database_url = std::env::var("KEPLER_TEST_DATABASE_URL").ok()?;
        let state = AppState::new(&database_url).await.expect("database");
        let db = state.db.clone();
        let router = api::router(state.clone()).with_state(state);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let url = format!("http://{}", listener.local_addr().expect("address"));
        tokio::spawn(async move { axum::serve(listener, router).await.expect("serve") });
        Some(Server {
            url,
            http: reqwest::Client::new(),
            db,
        })
    }

    async fn call(
        &self,
        method: Method,
        path: &str,
        token: &str,
        body: Value,
    ) -> (StatusCode, Value) {
        let mut request = self.http.request(method, format!("{}{path}", self.url));
        if !token.is_empty() {
            request = request.bearer_auth(token);
        }
        if !body.is_null() {
            request = request.json(&body);
        }
        let response = request.send().await.expect("request");
        let status = response.status();
        (status, response.json().await.unwrap_or(Value::Null))
    }

    async fn register(&self) -> Person {
        // Letters only before the @: the name comes from there, and it has to be one of a kind.
        let email = format!("person{}@example.com", Uuid::new_v4().simple());
        let body = json!({ "email": email, "password": "kepler-test-pass" });
        let (status, value) = self
            .call(Method::POST, "/api/v1/auth/register", "", body)
            .await;
        assert_eq!(status, StatusCode::CREATED, "{value}");
        let id = |value: &Value| value.as_str().expect("id").parse().expect("uuid");
        Person {
            id: id(&value["user"]["id"]),
            organization: id(&value["organization"]["id"]),
            token: value["token"].as_str().expect("token").to_string(),
            email,
        }
    }

    async fn delete(&self, who: &Person, email: &str) -> (StatusCode, Value) {
        let body = json!({ "email": email });
        self.call(Method::DELETE, "/api/v1/account", &who.token, body)
            .await
    }

    async fn run(&self, sql: &str, ids: &[Uuid]) {
        let mut query = sqlx::query(sql);
        for id in ids {
            query = query.bind(*id);
        }
        query.execute(&self.db).await.expect(sql);
    }

    async fn count(&self, sql: &str, id: Uuid) -> i64 {
        sqlx::query_scalar(sql)
            .bind(id)
            .fetch_one(&self.db)
            .await
            .expect(sql)
    }

    /// Every column of every table that still says one of these words, with how many rows do.
    async fn traces(&self, words: &[&str]) -> Vec<String> {
        let columns: Vec<(String, String)> = sqlx::query_as(
            "SELECT c.table_name::text, c.column_name::text FROM information_schema.columns c \
             JOIN information_schema.tables t USING (table_schema, table_name) \
             WHERE c.table_schema = 'public' AND t.table_type = 'BASE TABLE' AND c.data_type <> 'bytea'",
        )
        .fetch_all(&self.db)
        .await
        .expect("columns");
        assert!(columns.len() > 500, "only {} columns read", columns.len());
        let mut found = Vec::new();
        for (table, column) in columns {
            for word in words {
                let rows: i64 = sqlx::query_scalar(&format!(
                    "SELECT count(*) FROM \"{table}\" WHERE position($1 in lower(\"{column}\"::text)) > 0"
                ))
                .bind(word.to_lowercase())
                .fetch_one(&self.db)
                .await
                .expect("count");
                if rows > 0 {
                    found.push(format!("{table}.{column}: {word} in {rows}"));
                }
            }
        }
        found
    }
}

#[tokio::test]
async fn a_deleted_account_leaves_the_work_and_no_trace_of_the_person() {
    let Some(server) = Server::start().await else {
        return;
    };
    let leaver = server.register().await;
    let stays = server.register().await;
    let stranger = server.register().await;
    let name = leaver.email.split('@').next().expect("name").to_string();

    // One workspace with both of them, and work by the one who leaves.
    server
        .run(
            "UPDATE memberships SET organization_id = $1, role = 'member' WHERE user_id = $2",
            &[leaver.organization, stays.id],
        )
        .await;
    let (status, value) = server
        .call(
            Method::POST,
            "/api/v1/projects",
            &leaver.token,
            json!({ "name": "Shared", "description": format!("Ask {} for the keys", leaver.email) }),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{value}");
    let project: Uuid = value["id"].as_str().expect("project").parse().expect("id");
    let (status, value) = server
        .call(
            Method::POST,
            "/api/v1/tasks",
            &leaver.token,
            json!({ "projectId": project, "title": "A shared card" }),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{value}");
    for _ in 0..3 {
        sqlx::query(
            "INSERT INTO notifications \
             (organization_id, source, severity, title, body, assigned_user_id, mentioned_user_ids) \
             VALUES ($1, 'system', 'info', 'Look', $2, $3, ARRAY[$3])",
        )
        .bind(leaver.organization)
        .bind(format!("{} wrote it, not ma{}", leaver.email, leaver.email))
        .bind(leaver.id)
        .execute(&server.db)
        .await
        .expect("notification");
    }
    // Somebody else's workspace may speak of the same address: it is not the leaver's to change.
    sqlx::query("UPDATE organizations SET name = $2 WHERE id = $1")
        .bind(stranger.organization)
        .bind(format!("Clients of {}", leaver.email))
        .execute(&server.db)
        .await
        .expect("stranger");
    assert!(!server
        .traces(&[&leaver.email, &leaver.id.to_string()])
        .await
        .is_empty());

    // What stops it, and changes nothing.
    let (status, value) = server.delete(&leaver, &stays.email).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{value}");
    let (status, value) = server.delete(&leaver, &leaver.email).await;
    assert_eq!(status, StatusCode::CONFLICT, "{value}");
    server
        .run(
            "UPDATE memberships SET role = 'owner' WHERE user_id = $1",
            &[stays.id],
        )
        .await;
    let old = "UPDATE sessions SET created_at = now() - interval '11 minutes' WHERE user_id = $1";
    server.run(old, &[leaver.id]).await;
    let (status, value) = server.delete(&leaver, &leaver.email).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{value}");
    let fresh = "UPDATE sessions SET created_at = now() WHERE user_id = $1";
    server.run(fresh, &[leaver.id]).await;

    let (status, value) = server.delete(&leaver, &leaver.email.to_uppercase()).await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(value["workspacesDeleted"], 0, "{value}");
    assert_eq!(value["workspacesKept"], 1, "{value}");

    // The address is left in the longer one it is part of, three times, and in the stranger's workspace.
    let mut left = server
        .traces(&[&leaver.email, &leaver.id.to_string(), &name])
        .await;
    left.sort();
    assert_eq!(
        left,
        [
            format!("notifications.body: {name} in 3"),
            format!("notifications.body: {} in 3", leaver.email),
            format!("organizations.name: {name} in 1"),
            format!("organizations.name: {} in 1", leaver.email),
        ]
    );
    let body: String = sqlx::query_scalar(
        "SELECT body FROM notifications WHERE organization_id = $1 AND title = 'Look' LIMIT 1",
    )
    .bind(leaver.organization)
    .fetch_one(&server.db)
    .await
    .expect("body");
    assert_eq!(
        body,
        format!("Someone who left wrote it, not ma{}", leaver.email)
    );

    // The work is there, the other person still sees it, and the log verifies and says what happened.
    let cards = "SELECT count(*) FROM project_task_cards WHERE project_id = $1";
    assert_eq!(server.count(cards, project).await, 1);
    let (status, value) = server
        .call(Method::GET, "/api/v1/projects", &stays.token, Value::Null)
        .await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert!(value.to_string().contains(&project.to_string()), "{value}");
    let (status, value) = server
        .call(
            Method::GET,
            "/api/v1/audit-logs/verify",
            &stays.token,
            Value::Null,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(value["valid"], true, "{value}");
    let said = "SELECT count(*) FROM audit_events WHERE organization_id = $1 \
                AND action = 'account:delete' AND details LIKE '%It was whole.%'";
    assert_eq!(server.count(said, leaver.organization).await, 1);
    let (status, _) = server
        .call(Method::GET, "/api/v1/projects", &leaver.token, Value::Null)
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn a_workspace_nobody_else_is_in_goes_with_the_account() {
    let Some(server) = Server::start().await else {
        return;
    };
    let alone = server.register().await;
    let (status, value) = server
        .call(
            Method::POST,
            "/api/v1/projects",
            &alone.token,
            json!({ "name": "Mine" }),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{value}");
    let (status, value) = server
        .call(
            Method::POST,
            "/api/v1/tasks",
            &alone.token,
            json!({ "projectId": value["id"], "title": "My card" }),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{value}");

    let (status, value) = server.delete(&alone, &alone.email).await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(value["workspacesDeleted"], 1, "{value}");
    let ids = [alone.id.to_string(), alone.organization.to_string()];
    let left = server.traces(&[&alone.email, &ids[0], &ids[1]]).await;
    assert!(left.is_empty(), "{left:?}");
    let body = json!({ "email": alone.email, "password": "kepler-test-pass" });
    let (status, _) = server
        .call(Method::POST, "/api/v1/auth/login", "", body)
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

/// An agent works with a token of its own, which starts with this word.
#[tokio::test]
async fn an_agent_cannot_delete_the_account_it_works_for() {
    let Some(server) = Server::start().await else {
        return;
    };
    let body = json!({ "email": "somebody@example.com" });
    let (status, _) = server
        .call(
            Method::DELETE,
            "/api/v1/account",
            "kcli.not.a.real.one",
            body,
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}
