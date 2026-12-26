//! The plans of the chat as a list, and the trash of the Brain, over HTTP against PostgreSQL.
//!
//! Runs only with `KEPLER_TEST_DATABASE_URL`, like the store tests.

use kepler_control_plane::{api, state::AppState};
use reqwest::Method;
use serde_json::{json, Value};
use uuid::Uuid;

const ORDER: &str = "---\nmodel: auto\nkind: file\nvertical: v11-documentation\nfiles:\n- docs/a.md\nread:\n- docs/a.md\nverify: grep -q hello docs/a.md\n---\nGOAL: the greeting reads hello.\n1. In `docs/a.md` replace the greeting with `hello`.\nCHECK:\n- `grep -q hello docs/a.md` passes.\n";

struct Server {
    url: String,
    state: AppState,
    http: reqwest::Client,
}

struct Account {
    user: Uuid,
    organization: Uuid,
    token: String,
}

impl Server {
    async fn start() -> Option<Self> {
        let database_url = std::env::var("KEPLER_TEST_DATABASE_URL").ok()?;
        let state = AppState::new(&database_url).await.expect("database");
        let router = api::router(state.clone()).with_state(state.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let url = format!("http://{}", listener.local_addr().expect("address"));
        tokio::spawn(async move { axum::serve(listener, router).await.expect("serve") });
        Some(Self {
            url,
            state,
            http: reqwest::Client::new(),
        })
    }

    async fn call(&self, method: Method, path: &str, who: &Account, body: Value) -> (u16, Value) {
        let mut request = self
            .http
            .request(method, format!("{}/api/v1{path}", self.url))
            .bearer_auth(&who.token);
        if !body.is_null() {
            request = request.json(&body);
        }
        let response = request.send().await.expect("request");
        let status = response.status().as_u16();
        (status, response.json().await.unwrap_or(Value::Null))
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

    /// A new owner, or a member of an organization that exists.
    async fn account(&self, member_of: Option<Uuid>) -> Account {
        let login = json!({
            "email": format!("plans-{}@example.com", Uuid::new_v4()),
            "password": "kepler-test-pass",
        });
        let mut session = self.sign("register", &login).await;
        let user = id_of(&session["user"]["id"]);
        if let Some(organization) = member_of {
            sqlx::query(
                "UPDATE memberships SET organization_id = $1, role = 'member' WHERE user_id = $2",
            )
            .bind(organization)
            .bind(user)
            .execute(&self.state.db)
            .await
            .expect("same organization");
            session = self.sign("login", &login).await;
        }
        Account {
            user,
            organization: member_of.unwrap_or_else(|| id_of(&session["organization"]["id"])),
            token: session["token"].as_str().expect("token").to_string(),
        }
    }

    async fn project(&self, owner: &Account) -> Uuid {
        let (status, made) = self
            .call(
                Method::POST,
                "/projects",
                owner,
                json!({ "name": format!("plans {}", Uuid::new_v4()) }),
            )
            .await;
        assert_eq!(status, 201, "{made}");
        id_of(&made["project"]["id"])
    }

    /// A question and its answer with a plan, as the chat stores them.
    async fn plan(&self, owner: &Account, project: Uuid) -> Uuid {
        let agent = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO agent_registrations (id, organization_id, name, runtime, command) \
             VALUES ($1, $2, $3, 'generic_cli', 'true')",
        )
        .bind(agent)
        .bind(owner.organization)
        .bind(format!("agent {agent}"))
        .execute(&self.state.db)
        .await
        .expect("agent");
        let conversation = Uuid::new_v4().to_string();
        let answer = Uuid::new_v4();
        for (id, role, text, at) in [
            (Uuid::new_v4(), "user", "Greet people properly", "2 seconds"),
            (answer, "assistant", "Here is the plan.", "1 second"),
        ] {
            sqlx::query(
                "INSERT INTO orchestrator_turns \
                 (id, organization_id, project_id, agent_id, role, content, created_at, conversation_id) \
                 VALUES ($1, $2, $3, $4, $5, $6, now() - $7::interval, $8)",
            )
            .bind(id)
            .bind(owner.organization)
            .bind(project)
            .bind(agent)
            .bind(role)
            .bind(text)
            .bind(at)
            .bind(&conversation)
            .execute(&self.state.db)
            .await
            .expect("turn");
        }
        sqlx::query("INSERT INTO orchestrator_events (turn_id, kind, payload) VALUES ($1, 'plan', $2)")
            .bind(answer)
            .bind(json!({
                "turn_id": answer, "valid": true,
                "orders": [{ "index": 1, "text": ORDER, "valid": true, "goal": "the greeting reads hello.",
                             "files": ["docs/a.md"], "violations": [] }],
            }))
            .execute(&self.state.db)
            .await
            .expect("plan");
        answer
    }

    async fn listed(&self, who: &Account, query: &str) -> Vec<Value> {
        let (status, body) = self
            .call(
                Method::GET,
                &format!("/orchestrator/plans{query}"),
                who,
                Value::Null,
            )
            .await;
        assert_eq!(status, 200, "{body}");
        body["plans"].as_array().expect("plans").clone()
    }

    async fn note(&self, who: &Account, project: Uuid, title: &str) -> Uuid {
        let (status, made) = self
            .call(
                Method::POST,
                &format!("/projects/{project}/brain-notes"),
                who,
                json!({ "scope": "project", "kind": "context", "title": title, "content": "text" }),
            )
            .await;
        assert_eq!(status, 201, "{made}");
        id_of(&made["note"]["id"])
    }

    /// The id and the status of every note, or of every deleted one.
    async fn notes(&self, who: &Account, project: Uuid, query: &str) -> Vec<(Uuid, String)> {
        let (status, body) = self
            .call(
                Method::GET,
                &format!("/projects/{project}/brain-notes{query}"),
                who,
                Value::Null,
            )
            .await;
        assert_eq!(status, 200, "{body}");
        let notes = body["notes"].as_array().expect("notes");
        notes
            .iter()
            .map(|note| {
                (
                    id_of(&note["id"]),
                    note["status"].as_str().expect("status").to_string(),
                )
            })
            .collect()
    }
}

fn id_of(value: &Value) -> Uuid {
    value
        .as_str()
        .and_then(|id| id.parse().ok())
        .unwrap_or_else(|| panic!("not an id: {value}"))
}

#[tokio::test]
async fn a_plan_is_listed_changed_deleted_and_put_back() {
    let Some(server) = Server::start().await else {
        return;
    };
    let owner = server.account(None).await;
    let project = server.project(&owner).await;
    let turn = server.plan(&owner, project).await;
    let path = format!("/orchestrator/plans/{turn}");

    let plans = server.listed(&owner, "").await;
    assert_eq!(plans.len(), 1);
    assert_eq!(plans[0]["request"], "Greet people properly");
    assert_eq!(plans[0]["orders"], json!([ORDER]));
    assert_eq!(plans[0]["runId"], Value::Null);

    let better = ORDER.replace("hello", "good morning");
    let (status, changed) = server
        .call(Method::PATCH, &path, &owner, json!({ "orders": [better] }))
        .await;
    assert_eq!(
        (status, &changed["valid"]),
        (200, &json!(true)),
        "{changed}"
    );
    assert_eq!(
        server.listed(&owner, "").await[0]["orders"],
        json!([better])
    );

    // An order that cannot run is kept as written, with its reason, and is not ready.
    let (status, broken) = server
        .call(Method::PATCH, &path, &owner, json!({ "orders": ["do it"] }))
        .await;
    assert_eq!((status, &broken["valid"]), (200, &json!(false)), "{broken}");
    assert!(!broken["problems"].as_array().expect("problems").is_empty());
    let (status, _) = server
        .call(Method::PATCH, &path, &owner, json!({ "orders": [] }))
        .await;
    assert_eq!(status, 422);

    let (status, _) = server
        .call(Method::PATCH, &path, &owner, json!({ "deleted": true }))
        .await;
    assert_eq!(status, 200);
    assert!(server.listed(&owner, "").await.is_empty());
    assert_eq!(server.listed(&owner, "?deleted=true").await.len(), 1);
    server
        .call(Method::PATCH, &path, &owner, json!({ "deleted": false }))
        .await;
    assert_eq!(server.listed(&owner, "").await.len(), 1);

    // Somebody of the organization who is not in the project, and somebody of another one.
    let outsider = server.account(Some(owner.organization)).await;
    let stranger = server.account(None).await;
    for other in [&outsider, &stranger] {
        assert!(server.listed(other, "").await.is_empty());
        let (status, _) = server
            .call(Method::PATCH, &path, other, json!({ "deleted": true }))
            .await;
        assert_eq!(status, 404);
    }
    assert_eq!(server.listed(&owner, "").await.len(), 1);
}

#[tokio::test]
async fn a_launched_plan_reads_as_started_and_its_orders_stay() {
    let Some(server) = Server::start().await else {
        return;
    };
    let owner = server.account(None).await;
    let project = server.project(&owner).await;
    let turn = server.plan(&owner, project).await;
    let run = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO runs (id, project_id, goal, status, created_at, updated_at) \
         VALUES ($1, $2, 'greet', 'running', now(), now())",
    )
    .bind(run)
    .bind(project)
    .execute(&server.state.db)
    .await
    .expect("run");
    let record = |project| {
        let tasks = [(Uuid::new_v4(), "greet".to_string(), "auto".to_string())];
        let pool = server.state.db.clone();
        async move {
            kepler_control_plane::orchestrator::chat::plans::record_launch(
                &pool,
                owner.organization,
                project,
                turn,
                run,
                &tasks,
            )
            .await
            .expect("recorded");
        }
    };

    // A launch in another project does not claim this plan.
    record(Uuid::new_v4()).await;
    assert_eq!(server.listed(&owner, "").await[0]["runId"], Value::Null);
    record(project).await;
    let plan = server.listed(&owner, "").await.remove(0);
    assert_eq!(plan["runId"], json!(run));
    assert_eq!(plan["runStatus"], "running");
    assert_eq!(plan["tasks"][0]["title"], "greet");

    let (status, _) = server
        .call(
            Method::PATCH,
            &format!("/orchestrator/plans/{turn}"),
            &owner,
            json!({ "orders": [ORDER] }),
        )
        .await;
    assert_eq!(status, 409);
}

#[tokio::test]
async fn deleted_notes_come_back_as_they_were() {
    let Some(server) = Server::start().await else {
        return;
    };
    let owner = server.account(None).await;
    let project = server.project(&owner).await;
    let trash = format!("/projects/{project}/brain-notes/trash");
    let read_by_agents = server.note(&owner, project, "Rules/One").await;
    let draft = server.note(&owner, project, "Rules/Two").await;
    for (note, status) in [(read_by_agents, "active"), (draft, "draft")] {
        server
            .call(
                Method::PATCH,
                &format!("/projects/{project}/brain-notes/{note}"),
                &owner,
                json!({ "status": status }),
            )
            .await;
    }
    let both = json!({ "ids": [read_by_agents, draft] });
    let (status, moved) = server
        .call(Method::POST, &trash, &owner, both.clone())
        .await;
    assert_eq!(status, 200, "{moved}");
    assert_eq!(moved["notes"].as_array().expect("notes").len(), 2);
    assert!(server.notes(&owner, project, "").await.is_empty());
    assert_eq!(server.notes(&owner, project, "?trash=true").await.len(), 2);

    server
        .call(
            Method::POST,
            &trash,
            &owner,
            json!({ "ids": [read_by_agents, draft], "restore": true }),
        )
        .await;
    let mut back = server.notes(&owner, project, "").await;
    back.sort();
    let mut before = vec![
        (read_by_agents, "active".to_string()),
        (draft, "draft".to_string()),
    ];
    before.sort();
    assert_eq!(back, before);

    // After thirty days, or when a newer entry took its place, a note is not in the trash.
    server.call(Method::POST, &trash, &owner, both).await;
    sqlx::query(
        "UPDATE scoped_brain_entries SET updated_at = now() - interval '31 days' WHERE id = $1",
    )
    .bind(draft)
    .execute(&server.state.db)
    .await
    .expect("older");
    sqlx::query("UPDATE scoped_brain_entries SET superseded_by_id = $2 WHERE id = $1")
        .bind(read_by_agents)
        .bind(draft)
        .execute(&server.state.db)
        .await
        .expect("replaced");
    assert!(server
        .notes(&owner, project, "?trash=true")
        .await
        .is_empty());
    let (_, none) = server
        .call(
            Method::POST,
            &trash,
            &owner,
            json!({ "ids": [read_by_agents, draft], "restore": true }),
        )
        .await;
    assert_eq!(none["notes"], json!([]));
}

#[tokio::test]
async fn a_member_deletes_only_their_own_drafts() {
    let Some(server) = Server::start().await else {
        return;
    };
    let owner = server.account(None).await;
    let project = server.project(&owner).await;
    let member = server.account(Some(owner.organization)).await;
    let trash = format!("/projects/{project}/brain-notes/trash");
    let theirs = server.note(&owner, project, "Of the owner").await;

    // Not in the project yet: nothing can be reached.
    let (status, _) = server
        .call(Method::POST, &trash, &member, json!({ "ids": [theirs] }))
        .await;
    assert_eq!(status, 403);
    sqlx::query("INSERT INTO project_members (project_id, user_id) VALUES ($1, $2)")
        .bind(project)
        .bind(member.user)
        .execute(&server.state.db)
        .await
        .expect("member");
    let (status, _) = server
        .call(Method::POST, &trash, &member, json!({ "ids": [theirs] }))
        .await;
    assert_eq!(status, 403);

    let mine = server.note(&member, project, "Of the member").await;
    let (status, moved) = server
        .call(
            Method::POST,
            &trash,
            &member,
            json!({ "ids": [mine, theirs] }),
        )
        .await;
    assert_eq!((status, &moved["refused"]), (200, &json!(1)), "{moved}");
    let (status, back) = server
        .call(
            Method::POST,
            &trash,
            &member,
            json!({ "ids": [mine], "restore": true }),
        )
        .await;
    assert_eq!(
        (status, back["notes"].as_array().expect("notes").len()),
        (200, 1)
    );

    // A note of another project is not reached through this one.
    let elsewhere = server.project(&owner).await;
    let far = server.note(&owner, elsewhere, "Elsewhere").await;
    let (status, _) = server
        .call(
            Method::POST,
            &trash,
            &owner,
            json!({ "ids": [theirs, far] }),
        )
        .await;
    assert_eq!(status, 404);
    assert!(server
        .notes(&owner, project, "")
        .await
        .iter()
        .any(|(id, _)| *id == theirs));
}
