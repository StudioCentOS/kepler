//! One rule for every route: a project is for its owner, its members and the owners and admins of the
//! organization. Each route is called by somebody of the organization who is not in the project, by
//! somebody of another organization, and by a member of the project, over HTTP against PostgreSQL.
//!
//! Runs only with `KEPLER_TEST_DATABASE_URL`, like the store tests.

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

/// What the project holds. Every row carries `marker`, so a list that shows one is recognized.
struct Things {
    marker: String,
    symbol: String,
    conversation: String,
    project: Uuid,
    /// The same id for one row of every table.
    id: Uuid,
}

impl Server {
    async fn call(&self, method: &Method, path: &str, token: &str, body: &Value) -> (u16, String) {
        let mut request = self
            .http
            .request(method.clone(), format!("{}{path}", self.url))
            .bearer_auth(token);
        if !body.is_null() {
            request = request.json(body);
        }
        let response = request.send().await.expect("request");
        let status = response.status().as_u16();
        (status, response.text().await.unwrap_or_default())
    }

    async fn sign(&self, path: &str, login: &Value) -> Value {
        let response = self
            .http
            .post(format!("{}/api/v1/auth/{path}", self.url))
            .json(login)
            .send()
            .await
            .expect("request");
        assert!(response.status().is_success(), "{}", response.status());
        response.json().await.expect("session")
    }

    async fn account(&self, moved_to: Option<(Uuid, &str)>) -> Account {
        let login = json!({
            "email": format!("project-access-{}@example.com", Uuid::new_v4()),
            "password": "kepler-test-pass",
        });
        let made = self.sign("register", &login).await;
        let user_id = id_of(&made["user"]["id"]);
        let Some((organization_id, role)) = moved_to else {
            return Account {
                user_id,
                organization_id: id_of(&made["organization"]["id"]),
                token: made["token"].as_str().expect("token").to_string(),
            };
        };
        sqlx::query("UPDATE memberships SET organization_id = $1, role = $2 WHERE user_id = $3")
            .bind(organization_id)
            .bind(role)
            .bind(user_id)
            .execute(&self.state.db)
            .await
            .expect("same organization");
        let session = self.sign("login", &login).await;
        Account {
            user_id,
            organization_id,
            token: session["token"].as_str().expect("token").to_string(),
        }
    }

    async fn project(&self, owner: &Account, name: &str) -> Uuid {
        let (status, body) = self
            .call(
                &Method::POST,
                "/api/v1/projects",
                &owner.token,
                &json!({ "name": name }),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED.as_u16(), "{body}");
        let made: Value = serde_json::from_str(&body).expect("project");
        id_of(&made["project"]["id"])
    }

    /// One row of every kind in a project of the owner, written straight to the tables.
    async fn things(&self, owner: &Account) -> Things {
        let id = Uuid::new_v4();
        let short = id.simple().to_string();
        let marker = format!("members-only-{short}");
        let project = self.project(owner, &marker).await;
        let conversation = format!("conversation-{short}");
        let symbol = format!("Symbol{short}");
        // $1 id, $2 organization, $3 project, $4 marker, $5 owner, $6 conversation, $7 symbol.
        for insert in INSERTS {
            let given = format!(
                "WITH given AS (SELECT $1::uuid AS id, $2::uuid AS org, $3::uuid AS project, \
                 $4::text AS marker, $5::uuid AS owner, $6::text AS conversation, $7::text AS symbol) \
                 {insert} FROM given"
            );
            sqlx::query(&given)
                .bind(id)
                .bind(owner.organization_id)
                .bind(project)
                .bind(&marker)
                .bind(owner.user_id)
                .bind(&conversation)
                .bind(&symbol)
                .execute(&self.state.db)
                .await
                .unwrap_or_else(|error| panic!("{insert}: {error}"));
        }
        Things {
            marker,
            symbol,
            conversation,
            project,
            id,
        }
    }

    /// Every row of the project as text: a refused call leaves it as it was.
    async fn rows(&self, things: &Things) -> Vec<String> {
        let mut rows = Vec::new();
        for table in TABLES {
            let found: Option<String> = sqlx::query_scalar(&format!(
                "SELECT string_agg(t::text, E'\\n' ORDER BY t::text) FROM {table} t WHERE project_id = $1"
            ))
            .bind(things.project)
            .fetch_one(&self.state.db)
            .await
            .expect(table);
            rows.push(format!("{table}: {}", found.unwrap_or_default()));
        }
        rows
    }
}

fn id_of(value: &Value) -> Uuid {
    value
        .as_str()
        .and_then(|id| id.parse().ok())
        .unwrap_or_else(|| panic!("not an id: {value}"))
}

const INSERTS: &[&str] = &[
    "INSERT INTO agent_registrations (id, organization_id, project_id, name, runtime, command) \
     SELECT id, org, NULL, 'Agent of ' || id, 'generic_cli', 'true'",
    "INSERT INTO runs (id, project_id, goal, status, created_at, updated_at) \
     SELECT id, project, marker, 'completed', now(), now()",
    "INSERT INTO tasks (id, run_id, agent, title, status, depends_on, acceptance_criteria, created_at, \
     updated_at, priority) \
     SELECT id, id, 'agent', marker, 'completed', '[]', 'none', now(), now(), 0",
    "INSERT INTO project_task_cards (id, organization_id, project_id, key, title, created_by) \
     SELECT id, org, project, 'ONLY-1', marker, owner",
    "INSERT INTO project_goals (id, organization_id, project_id, title, created_by) \
     SELECT id, org, project, marker, owner",
    "INSERT INTO routines (id, organization_id, project_id, name, prompt, trigger_kind, paused, created_by) \
     SELECT id, org, project, marker, 'nothing', 'manual', true, owner",
    "INSERT INTO repositories (id, organization_id, project_id, provider, owner, name, full_name, url) \
     SELECT id, org, project, 'local', 'local', marker, 'local/' || marker, 'file:///srv/none'",
    "INSERT INTO knowledge_documents (id, organization_id, project_id, title) \
     SELECT id, org, project, marker",
    "INSERT INTO incidents (id, organization_id, project_id, title, severity) \
     SELECT id, org, project, marker, 'sev4'",
    "INSERT INTO notifications (id, organization_id, project_id, source, severity, title) \
     SELECT id, org, project, 'system', 'info', marker",
    "INSERT INTO task_input_requests (id, organization_id, project_id, run_id, task_id, question) \
     SELECT id, org, project, id, id, marker",
    "INSERT INTO automations (id, organization_id, project_id, name, kind, cron_expression, prompt, \
     enabled, created_at) \
     SELECT id, org, project, marker, 'custom', '0 0 1 1 *', 'nothing', false, now()",
    "INSERT INTO creative_briefs (id, organization_id, project_id, title, art_direction, target_routes, \
     created_at) \
     SELECT id, org, project, marker, 'plain', '[]', now()",
    "INSERT INTO research_experiments (id, organization_id, project_id, title, hypothesis, metric_name, \
     direction, decision, created_at) \
     SELECT id, org, project, marker, 'none', 'ms', 'minimize', 'discard', now()",
    "INSERT INTO deep_research_reports (id, organization_id, project_id, topic, questions, sources, \
     claims, created_at) \
     SELECT id, org, project, marker, '[]', '[]', '[]', now()",
    "INSERT INTO research_evaluation_contracts (id, organization_id, project_id, title, hypothesis, \
     metric_name, direction, working_directory, measurement_command, arbiter_paths, arbiter_sha256, \
     max_duration_secs, declared_at) \
     SELECT id, org, project, marker, 'none', 'ms', 'minimize', '/srv/none', '[\"true\"]', '[]', '{}', \
     1, now()",
    "INSERT INTO knowledge_repositories (id, organization_id, project_id, name, root_path) \
     SELECT id, org, project, marker, '/srv/' || marker",
    "INSERT INTO knowledge_nodes (id, repository_id, organization_id, node_key, kind, name, file_path, \
     start_line, end_line, language) \
     SELECT id, id, org, symbol, 'function', symbol, marker || '.rs', 1, 2, 'rust'",
    "INSERT INTO github_requests (id, organization_id, project_id, repository_id, repository_full_name, \
     kind, number, idempotency_key, title, requested_by_login) \
     SELECT id, org, project, id, 'local/none', 'issue', 1, marker, marker, 'someone'",
    "INSERT INTO repo_study_reports (organization_id, id, project_id, document) \
     SELECT org, id::text, project, jsonb_build_object('id', id::text, 'repoLabel', marker, \
     'rootDir', '/srv/none', 'scannedFiles', 0, 'languages', '{}'::jsonb, 'stackSignals', '[]'::jsonb, \
     'insights', '[]'::jsonb, 'createdAt', now(), 'createdBy', 'someone')",
    "INSERT INTO orchestrator_turns (id, organization_id, project_id, agent_id, role, content, \
     created_at, conversation_id) \
     SELECT id, org, project, id, 'user', marker, now(), conversation",
    "INSERT INTO brain_checkpoints (id, organization_id, session_id, project_id, label) \
     SELECT id::text, org, conversation, project, marker",
    "INSERT INTO agent_sessions (id, organization_id, project_id, runtime, program, status, created_at) \
     SELECT id, org, project, 'generic_cli', marker, 'completed', now()",
];

const TABLES: &[&str] = &[
    "runs",
    "project_task_cards",
    "project_goals",
    "routines",
    "repositories",
    "knowledge_documents",
    "incidents",
    "notifications",
    "task_input_requests",
    "automations",
    "creative_briefs",
    "research_evaluation_contracts",
    "knowledge_repositories",
    "github_requests",
    "repo_study_reports",
    "orchestrator_turns",
    "brain_checkpoints",
    "agent_sessions",
];

/// Routes that show what the project holds: the marker is in the answer for a member and for nobody else.
fn reads(things: &Things) -> Vec<(Method, String, Value)> {
    let Things {
        id,
        project,
        symbol,
        conversation,
        ..
    } = things;
    let get = |path: String| (Method::GET, format!("/api/v1/{path}"), Value::Null);
    vec![
        get("projects".into()),
        get("tasks".into()),
        get("goals".into()),
        get(format!("goals?projectId={project}")),
        get("routines".into()),
        get("repositories".into()),
        get("documents".into()),
        get("incidents".into()),
        get("notifications".into()),
        get("questions".into()),
        get(format!("questions?project_id={project}")),
        get(format!("tasks/{id}/questions")),
        get("automations".into()),
        get("creative/briefs".into()),
        get("research/experiments".into()),
        get("research/reports".into()),
        get("research/contracts".into()),
        get("knowledge/repositories".into()),
        get(format!("knowledge/query?q={symbol}")),
        get(format!("knowledge/explain?symbol={symbol}")),
        get("github/requests".into()),
        get(format!("github/requests/{id}")),
        get("brain/repo-study".into()),
        get("brain/stream/sessions".into()),
        get(format!("brain/stream/sessions/{conversation}/turns")),
        get(format!("brain/stream/sessions/{conversation}/checkpoints")),
        get(format!(
            "agents/{id}/messages?project_id={}",
            things.project
        )),
        get("agents/sessions".into()),
        get(format!("agents/sessions/{id}")),
    ]
}

/// Routes that write in the project, the ones that delete last.
fn writes(things: &Things) -> Vec<(Method, String, Value)> {
    let Things {
        id,
        project,
        conversation,
        ..
    } = things;
    let call =
        |method: Method, path: String, body: Value| (method, format!("/api/v1/{path}"), body);
    let post = |path: String, body: Value| call(Method::POST, path, body);
    let patch = |path: String, body: Value| call(Method::PATCH, path, body);
    let delete = |path: String| call(Method::DELETE, path, Value::Null);
    vec![
        post(
            "tasks".into(),
            json!({ "projectId": project, "title": "New" }),
        ),
        post(
            "goals".into(),
            json!({ "projectId": project, "title": "New" }),
        ),
        post(
            "routines".into(),
            json!({ "projectId": project, "name": "New", "prompt": "nothing", "trigger": { "kind": "manual" } }),
        ),
        post(
            "documents".into(),
            json!({ "projectId": project, "title": "New" }),
        ),
        post(
            "incidents".into(),
            json!({ "projectId": project, "title": "New", "severity": "sev4" }),
        ),
        post(
            "creative/briefs".into(),
            json!({ "project_id": project, "title": "New", "art_direction": "plain", "target_routes": ["/"] }),
        ),
        patch(format!("tasks/{id}"), json!({ "title": "Changed" })),
        post(format!("tasks/{id}/move"), json!({ "status": "todo" })),
        patch(format!("goals/{id}"), json!({ "title": "Changed" })),
        patch(
            format!("routines/{id}"),
            json!({ "paused": true, "name": "Changed" }),
        ),
        patch(format!("documents/{id}"), json!({ "title": "Changed" })),
        patch(
            format!("incidents/{id}"),
            json!({ "status": "investigating" }),
        ),
        patch(format!("notifications/{id}"), json!({ "read": true })),
        patch(
            format!("automations/{id}"),
            json!({ "enabled": false, "prompt": "changed" }),
        ),
        post(
            format!("creative/briefs/{id}/qa"),
            json!({ "console_errors": 0, "desktop_overflow": false, "http_errors": 0, "mobile_overflow": false }),
        ),
        post(format!("questions/{id}/answer"), json!({ "answer": "yes" })),
        post(
            format!("github/requests/{id}/close"),
            json!({ "state": "cancelled" }),
        ),
        post(
            "knowledge/rank".into(),
            json!({ "repository_id": id, "seed_files": [] }),
        ),
        post(
            "knowledge/impact".into(),
            json!({ "repository_id": id, "changed_files": [] }),
        ),
        patch(
            format!("brain/stream/sessions/{conversation}"),
            json!({ "title": "Changed" }),
        ),
        post(
            format!("brain/stream/sessions/{conversation}/stop"),
            json!({}),
        ),
        post(
            format!("brain/stream/sessions/{conversation}/fork"),
            json!({}),
        ),
        delete(format!("brain/stream/sessions/{conversation}")),
        delete(format!("brain/repo-study/{id}")),
        delete(format!("goals/{id}")),
        delete(format!("routines/{id}")),
        delete(format!("documents/{id}")),
        delete(format!("tasks/{id}")),
        delete(format!("repositories/{id}")),
    ]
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
async fn every_route_asks_who_is_in_the_project() {
    let Some(server) = server().await else {
        return;
    };
    let owner = server.account(None).await;
    let organization = owner.organization_id;
    let things = server.things(&owner).await;
    let outsider = server.account(Some((organization, "member"))).await;
    let stranger = server.account(None).await;
    let member = server.account(Some((organization, "member"))).await;
    let admin = server.account(Some((organization, "admin"))).await;
    sqlx::query("INSERT INTO project_members (project_id, user_id) VALUES ($1, $2)")
        .bind(things.project)
        .bind(member.user_id)
        .execute(&server.state.db)
        .await
        .expect("member of the project");

    // Every wrong answer is collected, so one run says all the routes that miss the rule.
    let mut wrong = Vec::new();
    for (method, path, body) in reads(&things) {
        for (who, account, allowed) in [
            ("not in the project", &outsider, false),
            ("another organization", &stranger, false),
            ("member", &member, true),
            ("admin", &admin, true),
            ("owner", &owner, true),
        ] {
            let (status, answer) = server.call(&method, &path, &account.token, &body).await;
            if answer.contains(&things.marker) != allowed || status >= 500 {
                wrong.push(format!("{who}: {method} {path}: {status}"));
            }
        }
    }

    let before = server.rows(&things).await;
    for (who, account) in [
        ("not in the project", &outsider),
        ("another organization", &stranger),
    ] {
        for (method, path, body) in writes(&things) {
            let (status, answer) = server.call(&method, &path, &account.token, &body).await;
            if !(400..500).contains(&status) || answer.contains(&things.marker) {
                wrong.push(format!("{who}: {method} {path}: {status}"));
            }
        }
        // This one answers everybody and touches only what the person sees.
        server
            .call(
                &Method::POST,
                "/api/v1/notifications/mark-all-read",
                &account.token,
                &json!({}),
            )
            .await;
        if server.rows(&things).await != before {
            wrong.push(format!("{who}: a refused call changed the project"));
        }
    }
    for (method, path, body) in writes(&things) {
        let (status, answer) = server.call(&method, &path, &member.token, &body).await;
        if !(200..300).contains(&status) {
            wrong.push(format!("member: {method} {path}: {status} {answer}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// What belongs to no project stays with the whole organization.
#[tokio::test]
async fn what_has_no_project_is_for_the_organization() {
    let Some(server) = server().await else {
        return;
    };
    let owner = server.account(None).await;
    let member = server
        .account(Some((owner.organization_id, "member")))
        .await;
    let stranger = server.account(None).await;
    let marker = format!("everybody-{}", Uuid::new_v4().simple());
    let (status, body) = server
        .call(
            &Method::POST,
            "/api/v1/documents",
            &owner.token,
            &json!({ "title": marker }),
        )
        .await;
    assert!((200..300).contains(&status), "{status} {body}");
    for (account, allowed) in [(&owner, true), (&member, true), (&stranger, false)] {
        let (status, body) = server
            .call(
                &Method::GET,
                "/api/v1/documents",
                &account.token,
                &Value::Null,
            )
            .await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body.contains(&marker), allowed, "{body}");
    }
}

/// The sessions of a project, what its plans say and what happens in it, for who is not in it.
#[tokio::test]
async fn a_session_and_its_events_stay_inside_the_project() {
    let Some(server) = server().await else {
        return;
    };
    let owner = server.account(None).await;
    let organization = owner.organization_id;
    let things = server.things(&owner).await;
    let outsider = server.account(Some((organization, "member"))).await;
    let member = server.account(Some((organization, "member"))).await;
    let viewer = server.account(Some((organization, "viewer"))).await;
    for account in [&member, &viewer] {
        sqlx::query("INSERT INTO project_members (project_id, user_id) VALUES ($1, $2)")
            .bind(things.project)
            .bind(account.user_id)
            .execute(&server.state.db)
            .await
            .expect("member of the project");
    }
    let id = things.id.to_string();
    let session = format!("/api/v1/agents/sessions/{id}");
    let drive = [
        (
            Method::POST,
            format!("{session}/input"),
            json!({ "input": "x" }),
        ),
        (Method::POST, format!("{session}/interrupt"), json!({})),
        (Method::DELETE, session.clone(), Value::Null),
    ];
    for (method, path, body) in &drive {
        // No program runs in it, so the runtime refuses the member: but only after it is found.
        for (account, found) in [(&outsider, false), (&member, true), (&owner, true)] {
            let (status, answer) = server.call(method, path, &account.token, body).await;
            let hidden = answer.contains("Agent session not found");
            assert_eq!((status, hidden), (422, !found), "{method} {path}: {answer}");
        }
        let (status, _) = server.call(method, path, &viewer.token, body).await;
        assert_eq!(status, 403, "viewer: {method} {path}");
    }
    let none = Value::Null;
    let stream = format!("{session}/stream");
    let (status, _) = server
        .call(&Method::GET, &stream, &outsider.token, &none)
        .await;
    assert_eq!(status, 422);

    sqlx::query(
        "INSERT INTO project_teams (id, organization_id, project_id) VALUES ($1, $2, $3) \
         ON CONFLICT DO NOTHING",
    )
    .bind(things.id)
    .bind(organization)
    .bind(things.project)
    .execute(&server.state.db)
    .await
    .expect("team");
    let tasks = format!("/api/v1/plan/tasks?ids={id}");
    let team = "/api/v1/team/members";
    for (account, shown) in [(&outsider, false), (&member, true), (&owner, true)] {
        let (_, answer) = server
            .call(&Method::GET, &tasks, &account.token, &none)
            .await;
        assert_eq!(answer.contains(&id), shown, "{answer}");
        let (_, answer) = server.call(&Method::GET, team, &account.token, &none).await;
        assert_eq!(answer.contains(&things.marker), shown, "{answer}");
    }

    sqlx::query("UPDATE agent_sessions SET status = 'running' WHERE id = $1")
        .bind(things.id)
        .execute(&server.state.db)
        .await
        .expect("running");
    let stop = "/api/v1/agents/sessions/kill-switch";
    for (account, stopped) in [(&outsider, false), (&member, true)] {
        let (status, answer) = server
            .call(&Method::POST, stop, &account.token, &json!({}))
            .await;
        assert_eq!((status, answer.contains(&id)), (200, stopped), "{answer}");
    }

    let mut listeners = Vec::new();
    for account in [&outsider, &member] {
        let response = server
            .http
            .get(format!("{}/api/v1/events/stream", server.url))
            .bearer_auth(&account.token)
            .send()
            .await
            .expect("stream");
        listeners.push(response);
    }
    let bus = &server.state.realtime;
    bus.changed(organization, Some(things.project), "in the project");
    // One that names no project says only that something changed.
    let detail = json!({ "taskId": id });
    bus.publish_to(organization, "task:updated", Some(id.clone()), Some(detail));
    bus.changed(organization, None, "the last one");
    for (response, inside) in listeners.iter_mut().zip([false, true]) {
        let mut heard = String::new();
        while heard.matches("workspace:updated").count() < if inside { 4 } else { 2 } {
            let chunk = tokio::time::timeout(std::time::Duration::from_secs(10), response.chunk());
            let chunk = chunk
                .await
                .expect("an event")
                .expect("chunk")
                .expect("open");
            heard.push_str(&String::from_utf8_lossy(&chunk));
        }
        assert_eq!(heard.contains("in the project"), inside, "{heard}");
        assert!(
            heard.contains("task:updated") && !heard.contains(&id),
            "{heard}"
        );
    }
}
