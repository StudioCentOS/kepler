//! The owner's rules reach an answer only when the person who set the server up writes from the page, in an
//! organization nobody else reads, and what was written with them stays on Claude.
//!
//! Runs only with `KEPLER_TEST_DATABASE_URL`. It is its own test binary because it points the process at a
//! stand-in for Claude Code and at files of rules.
#![cfg(unix)]

use kepler_control_plane::{api, state::AppState};
use serde_json::{json, Value};
use uuid::Uuid;

const RULE: &str = "Paint every door green.";
const SAID: &str = "The doors of the shop are green now.";

struct Server {
    http: reqwest::Client,
    url: String,
    told: std::path::PathBuf,
}

impl Server {
    async fn account(&self) -> (String, Uuid, Uuid) {
        let account = json!({
            "email": format!("rules-{}@example.invalid", Uuid::new_v4()),
            "password": "kepler-test-pass"
        });
        let call = self.http.post(format!("{}/api/v1/auth/register", self.url));
        let made = call.json(&account).send().await.expect("register");
        let made: Value = made.json().await.expect("account");
        let id = |kind: &str| -> Uuid {
            let found = made[kind]["id"].as_str().expect("id");
            found.parse().expect("uuid")
        };
        let token = made["token"].as_str().expect("token").to_string();
        (token, id("user"), id("organization"))
    }

    /// Whether the answer was written with the rule in front of it, or `None` when it was refused because only
    /// Claude may go on. The refusal comes inside the stream, which has already begun with a 200.
    async fn ask(&self, token: &str, page: bool, session: &str, model: &str) -> Option<bool> {
        let _ = std::fs::remove_file(&self.told);
        let call = self.http.post(format!("{}/api/v1/brain/stream", self.url));
        let mut call = call.bearer_auth(token);
        if page {
            call = call.header("x-kepler-client", "1");
        }
        let body = json!({ "prompt": "How is it going", "sessionId": session, "modelId": model });
        let answer = call.json(&body).send().await.expect("ask");
        assert_eq!(answer.status().as_u16(), 200);
        let said = answer.text().await.expect("answer");
        let told = std::fs::read_to_string(&self.told).ok();
        if said.contains("so only Claude goes on with it") {
            assert!(told.is_none(), "asked and refused: {said}");
            assert!(!said.contains("All well."), "answered and refused: {said}");
            return None;
        }
        Some(
            told.unwrap_or_else(|| panic!("nothing was asked: {said}"))
                .contains(RULE),
        )
    }

    /// Whether the last answer was written with what the lead of a project said by the rules.
    fn knows_what_the_lead_said(&self) -> bool {
        std::fs::read_to_string(&self.told).is_ok_and(|told| told.contains(SAID))
    }

    async fn fork(&self, token: &str, session: &str) -> String {
        let url = format!("{}/api/v1/brain/stream/sessions/{session}/fork", self.url);
        let call = self.http.post(url).bearer_auth(token).json(&json!({}));
        let made: Value = call.send().await.expect("fork").json().await.expect("copy");
        made["sessionId"].as_str().expect("the copy").to_string()
    }
}

fn session() -> String {
    format!("rules-{}", Uuid::new_v4().simple())
}

#[tokio::test]
async fn the_rules_are_for_one_reader_and_stay_on_claude() {
    use std::os::unix::fs::PermissionsExt;
    let Ok(database_url) = std::env::var("KEPLER_TEST_DATABASE_URL") else {
        return;
    };
    let folder = std::env::temp_dir().join(format!("kepler-rules-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&folder).expect("folder");
    std::fs::write(folder.join("rules.md"), RULE).expect("rules");
    let says = json!({"type": "stream_event", "event": {"delta": {"type": "text_delta", "text": "All well."}}});
    std::fs::write(folder.join("answer"), format!("{says}\n")).expect("answer");
    let cli = folder.join("claude");
    std::fs::write(
        &cli,
        format!(
            "#!/bin/sh\ncd '{}'\ncat > asked\nfor given in \"$@\"; do [ \"$before\" = --system-prompt-file ] && cp \"$given\" told; before=$given; done\ncat asked >> told\ncat answer\n",
            folder.display()
        ),
    )
    .expect("cli");
    std::fs::set_permissions(&cli, std::fs::Permissions::from_mode(0o755)).expect("mode");
    std::env::set_var("KEPLER_CLAUDE_BIN", &cli);
    std::env::set_var("KEPLER_OWNER_RULES", folder.join("rules.md"));

    let state = AppState::new(&database_url).await.expect("database");
    let router = api::router(state.clone()).with_state(state.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let url = format!("http://{}", listener.local_addr().expect("address"));
    tokio::spawn(async move { axum::serve(listener, router).await.expect("serve") });
    let server = Server {
        http: reqwest::Client::new(),
        url,
        told: folder.join("told"),
    };
    let (owner, person, organization) = server.account().await;
    let (stranger, _, _) = server.account().await;
    sqlx::query(
        "INSERT INTO server_owner (organization_id, user_id) VALUES ($1, $2) \
         ON CONFLICT (id) DO UPDATE SET organization_id = $1, user_id = $2",
    )
    .bind(organization)
    .bind(person)
    .execute(&state.db)
    .await
    .expect("the owner of this server");

    let claude = "claude:haiku";
    let thread = session();
    assert_eq!(server.ask(&owner, true, &thread, claude).await, Some(true));
    // From here a lead has answered by the rules.
    sqlx::query(
        "WITH p AS (INSERT INTO projects (id, organization_id, name) VALUES (gen_random_uuid(), $1, 'Shop') RETURNING id) \
         INSERT INTO orchestrator_turns (id, organization_id, project_id, agent_id, role, content, conversation_id, \
           created_at, owner_rules) \
         SELECT gen_random_uuid(), $1, p.id, (SELECT agent_id FROM orchestrator_turns WHERE conversation_id = $2 LIMIT 1), \
           'assistant', $3, p.id::text, now(), true FROM p",
    )
    .bind(organization)
    .bind(&thread)
    .bind(SAID)
    .execute(&state.db)
    .await
    .expect("a lead");
    assert_eq!(
        server.ask(&owner, true, &session(), claude).await,
        Some(true)
    );
    assert!(server.knows_what_the_lead_said());
    // The token of their session in the hands of a program, and the owner of another organization.
    assert_eq!(
        server.ask(&owner, false, &session(), claude).await,
        Some(false)
    );
    assert!(!server.knows_what_the_lead_said(), "told to a program");
    assert_eq!(
        server.ask(&stranger, true, &session(), claude).await,
        Some(false)
    );

    // What was written with the rules goes to no other model, also after an answer without them.
    assert_eq!(
        server.ask(&owner, false, &thread, claude).await,
        Some(false)
    );
    let marked: Vec<bool> =
        sqlx::query_scalar("SELECT owner_rules FROM orchestrator_turns WHERE conversation_id = $1")
            .bind(&thread)
            .fetch_all(&state.db)
            .await
            .expect("turns");
    assert_eq!(marked, [true; 4]);
    let other = server
        .ask(&owner, true, &thread, "opencode:some/model")
        .await;
    assert_eq!(other, None);
    let copy = server.fork(&owner, &thread).await;
    let other = server.ask(&owner, true, &copy, "opencode:some/model").await;
    assert_eq!(other, None, "a copy forgot the rules");

    // An open invitation is a reader who is about to come, and then there is a second member.
    sqlx::query(
        "INSERT INTO team_invites (organization_id, email, role, invited_by_user_id, invited_by_email, status, \
         token_hash, expires_at) VALUES ($1, 'x@example.invalid', 'member', $2, 'y@example.invalid', 'pending', \
         $3, now() + interval '1 day')",
    )
    .bind(organization)
    .bind(person)
    .bind(Uuid::new_v4().to_string())
    .execute(&state.db)
    .await
    .expect("invitation");
    assert_eq!(
        server.ask(&owner, true, &session(), claude).await,
        Some(false)
    );
    assert!(
        !server.knows_what_the_lead_said(),
        "told with an invitation open"
    );
    sqlx::query("UPDATE team_invites SET status = 'revoked' WHERE organization_id = $1")
        .bind(organization)
        .execute(&state.db)
        .await
        .expect("revoked");
    assert_eq!(
        server.ask(&owner, true, &session(), claude).await,
        Some(true)
    );
    let (_, second, _) = server.account().await;
    sqlx::query(
        "INSERT INTO memberships (organization_id, user_id, role) VALUES ($1, $2, 'member')",
    )
    .bind(organization)
    .bind(second)
    .execute(&state.db)
    .await
    .expect("second member");
    assert_eq!(
        server.ask(&owner, true, &session(), claude).await,
        Some(false)
    );
    assert!(!server.knows_what_the_lead_said(), "told to two members");
    std::fs::remove_dir_all(&folder).expect("clean");
}

/// A turn that is written or copied without saying whether the rules were in front of it opens them to every
/// model. Needs no database: it reads the code.
#[test]
fn every_place_that_writes_a_turn_says_whether_the_rules_were_there() {
    fn read(folder: &std::path::Path, writes: &mut Vec<String>) {
        for entry in std::fs::read_dir(folder).expect("folder").flatten() {
            let path = entry.path();
            if path.is_dir() {
                read(&path, writes);
            } else if path.extension().is_some_and(|kind| kind == "rs") {
                let code = std::fs::read_to_string(&path).expect("code");
                for write in code.split("INSERT INTO orchestrator_turns").skip(1) {
                    let columns = write.split("VALUES").next().unwrap_or_default();
                    let name = path.file_name().unwrap_or_default().to_string_lossy();
                    assert!(columns.contains("owner_rules"), "{name}: {columns}");
                    writes.push(name.into_owned());
                }
            }
        }
    }
    let mut writes = Vec::new();
    read(
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
        &mut writes,
    );
    writes.sort();
    assert_eq!(writes, ["store.rs", "stream.rs"]);
}
