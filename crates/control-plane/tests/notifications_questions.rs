//! Typed notifications and durable worker questions against real PostgreSQL.
//!
//! Runs only with `KEPLER_TEST_DATABASE_URL`; every case registers fresh accounts so a shared
//! database does not change the outcome.

use kepler_control_plane::{api, state::AppState};
use reqwest::{Method, StatusCode};
use serde_json::{json, Value};
use uuid::Uuid;

struct Server {
    url: String,
    state: AppState,
    http: reqwest::Client,
}

struct Account {
    user_id: Uuid,
    organization_id: Uuid,
    token: String,
}

struct Work {
    project: Uuid,
    run: Uuid,
    task: Uuid,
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

    async fn get(&self, path: &str, who: &Account) -> (StatusCode, Value) {
        self.call(Method::GET, path, Some(&who.token), Value::Null)
            .await
    }

    async fn post(&self, path: &str, who: &Account, body: Value) -> (StatusCode, Value) {
        self.call(Method::POST, path, Some(&who.token), body).await
    }

    async fn patch(&self, path: &str, who: &Account, body: Value) -> (StatusCode, Value) {
        self.call(Method::PATCH, path, Some(&who.token), body).await
    }

    async fn register(&self) -> Account {
        let email = format!("notify-gates-{}@example.com", Uuid::new_v4());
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
            organization_id: text(&value["organization"]["id"])
                .parse()
                .expect("organization id"),
            token: text(&value["token"]),
        }
    }

    async fn work(&self, who: &Account) -> Work {
        let (status, project) = self
            .post("/api/v1/projects", who, json!({ "name": "Notify gates" }))
            .await;
        assert!(status.is_success(), "{status} {project}");
        let project: Uuid = text(&project["id"]).parse().expect("project id");
        let (status, run) = self
            .post(
                "/api/v1/runs",
                who,
                json!({ "project_id": project, "goal": "wait for the owner" }),
            )
            .await;
        assert!(status.is_success(), "{status} {run}");
        let run: Uuid = text(&run["id"]).parse().expect("run id");
        let (status, task) = self
            .post(
                &format!("/api/v1/runs/{run}/tasks"),
                who,
                json!({ "agent": "worker-a", "title": "Worker task", "acceptance_criteria": "done" }),
            )
            .await;
        assert!(status.is_success(), "{status} {task}");
        let task: Uuid = text(&task["id"]).parse().expect("task id");
        Work { project, run, task }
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

async fn same_org_user(
    server: &Server,
    organization_id: Uuid,
    owner_id: Uuid,
    role: &str,
) -> (Uuid, String) {
    let email = format!("notify-member-{}@example.com", Uuid::new_v4());
    let user_id: Uuid = sqlx::query_scalar(
        "INSERT INTO users (email, password_hash, name, status) \
         SELECT $1, password_hash, 'Second Member', 'active' FROM users WHERE id = $2 \
         RETURNING id",
    )
    .bind(&email)
    .bind(owner_id)
    .fetch_one(&server.state.db)
    .await
    .expect("second user");
    sqlx::query("INSERT INTO memberships (organization_id, user_id, role) VALUES ($1, $2, $3)")
        .bind(organization_id)
        .bind(user_id)
        .bind(role)
        .execute(&server.state.db)
        .await
        .expect("membership");
    let (status, value) = server
        .call(
            Method::POST,
            "/api/v1/auth/login",
            None,
            json!({ "email": email, "password": "kepler-test-pass" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{value}");
    (user_id, text(&value["token"]))
}

async fn notification_for(server: &Server, who: &Account, entity_id: &str) -> Value {
    let (status, listed) = server.get("/api/v1/notifications", who).await;
    assert_eq!(status, StatusCode::OK, "{listed}");
    listed["notifications"]
        .as_array()
        .expect("notifications array")
        .iter()
        .find(|item| item["entityId"] == entity_id)
        .cloned()
        .unwrap_or_else(|| panic!("notification for {entity_id} not found in {listed}"))
}

#[tokio::test]
async fn typed_notifications_ack_mute_and_scope() {
    let Some(server) = server().await else {
        return;
    };
    let owner = server.register().await;
    let other = server.register().await;
    let work = server.work(&owner).await;

    // An approval is a needs_you row with the typed approval target.
    let (status, created) = server
        .post(
            "/api/v1/approvals",
            &owner,
            json!({
                "title": "Deploy billing",
                "resource": "billing-svc",
                "type": "deployment",
                "riskLevel": "high",
                "projectId": work.project,
                "taskId": work.task,
            }),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let approval_id = text(&created["approval"]["id"]);
    let approval_note = notification_for(&server, &owner, &approval_id).await;
    assert_eq!(text(&approval_note["kind"]), "needs_you");
    assert_eq!(text(&approval_note["approvalId"]), approval_id);
    assert_eq!(text(&approval_note["projectId"]), work.project.to_string());
    assert_eq!(text(&approval_note["taskId"]), work.task.to_string());
    assert!(approval_note["sessionId"].is_null());
    assert!(approval_note["workspaceId"].is_null());
    assert_eq!(approval_note["muted"], false);
    assert!(approval_note["acknowledgedAt"].is_null());

    // A critical incident maps to failed and stays organization-scoped.
    let (status, incident) = server
        .post(
            "/api/v1/incidents",
            &owner,
            json!({
                "title": "Database down",
                "severity": "sev1",
                "projectId": work.project,
                "summary": "primary unreachable",
            }),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{incident}");
    let incident_id = text(&incident["incident"]["id"]);
    let incident_note = notification_for(&server, &owner, &incident_id).await;
    assert_eq!(text(&incident_note["kind"]), "failed");

    // Session and workspace targets round-trip as nullable typed fields.
    sqlx::query("UPDATE notifications SET session_id = $2, workspace_id = $3 WHERE id = $1")
        .bind(text(&incident_note["id"]).parse::<Uuid>().expect("note id"))
        .bind("hs-test")
        .bind("ws-test")
        .execute(&server.state.db)
        .await
        .expect("typed targets");
    let updated = notification_for(&server, &owner, &incident_id).await;
    assert_eq!(text(&updated["sessionId"]), "hs-test");
    assert_eq!(text(&updated["workspaceId"]), "ws-test");

    // A failed task produces a failed notification carrying the task target.
    let (status, failed_task) = server
        .patch(
            &format!("/api/v1/tasks/{}", work.task),
            &owner,
            json!({ "status": "failed", "result_summary": "worker crashed" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{failed_task}");
    let (status, listed) = server.get("/api/v1/notifications", &owner).await;
    assert_eq!(status, StatusCode::OK, "{listed}");
    let task_note = listed["notifications"]
        .as_array()
        .expect("notifications array")
        .iter()
        .find(|item| item["kind"] == "failed" && item["taskId"] == work.task.to_string())
        .expect("task failure notification")
        .clone();
    assert_eq!(text(&task_note["entityId"]), work.task.to_string());

    // PATCH ack and mute keeps read/archived compatible and stamps acknowledgedAt once.
    let note_id = text(&approval_note["id"]);
    let (status, patched) = server
        .patch(
            &format!("/api/v1/notifications/{note_id}"),
            &owner,
            json!({ "read": true, "muted": true, "acknowledged": true }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{patched}");
    assert_eq!(patched["notification"]["read"], true);
    assert_eq!(patched["notification"]["muted"], true);
    assert!(patched["notification"]["acknowledgedAt"].is_string());
    let first_ack = patched["notification"]["acknowledgedAt"].clone();
    let (status, patched_again) = server
        .patch(
            &format!("/api/v1/notifications/{note_id}"),
            &owner,
            json!({ "acknowledged": true }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{patched_again}");
    assert_eq!(patched_again["notification"]["acknowledgedAt"], first_ack);
    let (status, cleared) = server
        .patch(
            &format!("/api/v1/notifications/{note_id}"),
            &owner,
            json!({ "muted": false, "acknowledged": false }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{cleared}");
    assert_eq!(cleared["notification"]["muted"], false);
    assert!(cleared["notification"]["acknowledgedAt"].is_null());

    // Another organization cannot see or patch the notification.
    let (status, listed) = server.get("/api/v1/notifications", &other).await;
    assert_eq!(status, StatusCode::OK, "{listed}");
    assert!(listed["notifications"]
        .as_array()
        .is_some_and(|items| items.iter().all(|item| item["id"] != note_id)));
    let (status, _) = server
        .patch(
            &format!("/api/v1/notifications/{note_id}"),
            &other,
            json!({ "muted": true }),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn question_lifecycle_scope_audit_events_and_notifications() {
    let Some(server) = server().await else {
        return;
    };
    let owner = server.register().await;
    let other = server.register().await;
    let work = server.work(&owner).await;
    let other_work = server.work(&other).await;

    let (status, created) = server
        .post(
            &format!("/api/v1/tasks/{}/questions", work.task),
            &owner,
            json!({
                "question": "Which branch should ship?",
                "options": ["main", "release"],
            }),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let question_id = text(&created["question"]["id"]);
    assert_eq!(text(&created["question"]["status"]), "open");
    assert_eq!(
        text(&created["question"]["projectId"]),
        work.project.to_string()
    );
    assert_eq!(text(&created["question"]["runId"]), work.run.to_string());
    assert_eq!(text(&created["question"]["taskId"]), work.task.to_string());
    assert_eq!(created["question"]["options"], json!(["main", "release"]));
    assert!(created["question"]["answer"].is_null());
    assert!(created["question"]["answeredBy"].is_null());
    assert!(created["question"]["answeredAt"].is_null());

    let (status, invalid) = server
        .post(
            &format!("/api/v1/tasks/{}/questions", work.task),
            &owner,
            json!({ "question": "   " }),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{invalid}");
    let (status, invalid) = server
        .post(
            &format!("/api/v1/tasks/{}/questions", work.task),
            &owner,
            json!({ "question": "pick one", "options": { "a": 1 } }),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{invalid}");

    // Task list, dedicated list and task detail expose the open question.
    let (status, by_task) = server
        .get(&format!("/api/v1/tasks/{}/questions", work.task), &owner)
        .await;
    assert_eq!(status, StatusCode::OK, "{by_task}");
    assert_eq!(by_task["questions"].as_array().expect("array").len(), 1);
    assert_eq!(text(&by_task["questions"][0]["id"]), question_id);

    let (status, open) = server
        .get(
            &format!("/api/v1/questions?status=open&project_id={}", work.project),
            &owner,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{open}");
    assert!(open["questions"]
        .as_array()
        .expect("questions")
        .iter()
        .any(|item| item["id"] == question_id));

    let (status, detail) = server
        .get(&format!("/api/v1/tasks/{}", work.task), &owner)
        .await;
    assert_eq!(status, StatusCode::OK, "{detail}");
    assert!(detail["pendingQuestions"]
        .as_array()
        .is_some_and(|items| items.iter().any(|item| item["id"] == question_id)));

    // Creation wrote both the needs_you notification and the run event.
    let note = notification_for(&server, &owner, &question_id).await;
    assert_eq!(text(&note["kind"]), "needs_you");
    assert_eq!(text(&note["source"]), "agent");
    assert_eq!(text(&note["projectId"]), work.project.to_string());
    assert_eq!(text(&note["taskId"]), work.task.to_string());
    assert_eq!(text(&note["entityType"]), "question");

    let events: Vec<(String, Value)> =
        sqlx::query_as("SELECT kind, payload FROM events WHERE run_id = $1 ORDER BY id ASC")
            .bind(work.run)
            .fetch_all(&server.state.db)
            .await
            .expect("events");
    assert!(
        events.iter().any(|(kind, payload)| {
            kind == "task_needs_input" && payload["question_id"] == question_id
        }),
        "{events:?}"
    );

    // Another organization cannot read, filter, create, answer or cancel the question.
    let (status, listed) = server.get("/api/v1/questions?status=open", &other).await;
    assert_eq!(status, StatusCode::OK, "{listed}");
    assert!(listed["questions"]
        .as_array()
        .is_some_and(|items| items.iter().all(|item| item["id"] != question_id)));
    let (status, _) = server
        .get(&format!("/api/v1/tasks/{}/questions", work.task), &other)
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let (status, _) = server
        .post(
            &format!("/api/v1/tasks/{}/questions", work.task),
            &other,
            json!({ "question": "cross org" }),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let (status, _) = server
        .get(
            &format!("/api/v1/questions?status=open&project_id={}", work.project),
            &other,
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let (status, _) = server
        .post(
            &format!("/api/v1/questions/{question_id}/answer"),
            &other,
            json!({ "answer": "main" }),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = server
        .post(
            &format!("/api/v1/questions/{question_id}/cancel"),
            &other,
            Value::Null,
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    // The other organization's own question stays isolated in its project filter.
    let (status, own) = server
        .get(
            &format!(
                "/api/v1/questions?status=open&project_id={}",
                other_work.project
            ),
            &other,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{own}");
    assert!(own["questions"].as_array().is_some_and(Vec::is_empty));

    // A viewer can read but cannot create, answer or cancel.
    let (viewer_id, viewer_token) =
        same_org_user(&server, owner.organization_id, owner.user_id, "viewer").await;
    let (_, unassigned_token) =
        same_org_user(&server, owner.organization_id, owner.user_id, "viewer").await;
    sqlx::query("INSERT INTO project_members (project_id, user_id) VALUES ($1, $2)")
        .bind(work.project)
        .bind(viewer_id)
        .execute(&server.state.db)
        .await
        .expect("viewer of the project");
    let viewer = Account {
        user_id: Uuid::nil(),
        organization_id: owner.organization_id,
        token: viewer_token,
    };
    let (status, _) = server
        .post(
            &format!("/api/v1/tasks/{}/questions", work.task),
            &viewer,
            json!({ "question": "from viewer" }),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = server
        .post(
            &format!("/api/v1/questions/{question_id}/answer"),
            &viewer,
            json!({ "answer": "main" }),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = server
        .post(
            &format!("/api/v1/questions/{question_id}/cancel"),
            &viewer,
            Value::Null,
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, viewer_list) = server
        .get(&format!("/api/v1/tasks/{}/questions", work.task), &viewer)
        .await;
    assert_eq!(status, StatusCode::OK, "{viewer_list}");
    // Who is not in the project does not read them.
    let unassigned = Account {
        user_id: Uuid::nil(),
        organization_id: owner.organization_id,
        token: unassigned_token,
    };
    let (status, _) = server
        .get(
            &format!("/api/v1/tasks/{}/questions", work.task),
            &unassigned,
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    // Answering resolves the request, records actor/time, an event and an audit entry.
    let (status, answered) = server
        .post(
            &format!("/api/v1/questions/{question_id}/answer"),
            &owner,
            json!({ "answer": " main " }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{answered}");
    assert_eq!(text(&answered["question"]["status"]), "answered");
    assert_eq!(text(&answered["question"]["answer"]), "main");
    assert_eq!(
        text(&answered["question"]["answeredBy"]),
        owner.user_id.to_string()
    );
    assert!(answered["question"]["answeredAt"].is_string());

    let (status, conflict) = server
        .post(
            &format!("/api/v1/questions/{question_id}/answer"),
            &owner,
            json!({ "answer": "again" }),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{conflict}");
    let (status, conflict) = server
        .post(
            &format!("/api/v1/questions/{question_id}/cancel"),
            &owner,
            Value::Null,
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{conflict}");

    let events: Vec<(String, Value)> =
        sqlx::query_as("SELECT kind, payload FROM events WHERE run_id = $1 ORDER BY id ASC")
            .bind(work.run)
            .fetch_all(&server.state.db)
            .await
            .expect("events");
    assert!(
        events.iter().any(|(kind, payload)| {
            kind == "task_input_answered"
                && payload["question_id"] == question_id
                && payload["answer"] == "main"
                && payload["answered_by"] == owner.user_id.to_string()
        }),
        "{events:?}"
    );
    let audits: Vec<(String, String, Option<String>)> = sqlx::query_as(
        "SELECT action, resource_type, resource_id FROM audit_events \
         WHERE organization_id = $1 ORDER BY seq DESC",
    )
    .bind(owner.organization_id)
    .fetch_all(&server.state.db)
    .await
    .expect("audit");
    assert!(
        audits.iter().any(|(action, kind, id)| {
            action == "question:answer"
                && kind == "task_input_request"
                && id.as_deref() == Some(question_id.as_str())
        }),
        "{audits:?}"
    );

    let (status, open) = server
        .get(
            &format!("/api/v1/questions?status=open&project_id={}", work.project),
            &owner,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{open}");
    assert!(open["questions"].as_array().is_some_and(Vec::is_empty));

    // A pending question can also be cancelled; its answer is refused afterwards.
    let (status, second) = server
        .post(
            &format!("/api/v1/tasks/{}/questions", work.task),
            &owner,
            json!({ "question": "Need a decision" }),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{second}");
    let second_id = text(&second["question"]["id"]);
    let (status, cancelled) = server
        .post(
            &format!("/api/v1/questions/{second_id}/cancel"),
            &owner,
            Value::Null,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{cancelled}");
    assert_eq!(text(&cancelled["question"]["status"]), "cancelled");
    assert!(cancelled["question"]["answeredAt"].is_null());
    let (status, conflict) = server
        .post(
            &format!("/api/v1/questions/{second_id}/answer"),
            &owner,
            json!({ "answer": "too late" }),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{conflict}");
    let events: Vec<(String, Value)> =
        sqlx::query_as("SELECT kind, payload FROM events WHERE run_id = $1 ORDER BY id ASC")
            .bind(work.run)
            .fetch_all(&server.state.db)
            .await
            .expect("events");
    assert!(
        events.iter().any(|(kind, payload)| {
            kind == "task_input_cancelled" && payload["question_id"] == second_id
        }),
        "{events:?}"
    );

    // Invalid status filter is refused.
    let (status, invalid) = server.get("/api/v1/questions?status=closed", &owner).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{invalid}");
}
