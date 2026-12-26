//! A lead writes its orders outside a fenced block: Kepler asks it once for the right shape, in the
//! same CLI session, and reads the plan from the second answer.
//!
//! Runs only with `KEPLER_TEST_DATABASE_URL`. It is its own test binary because it points the process
//! at a stand-in for Claude Code.
#![cfg(unix)]

use std::{path::Path, process::Command, time::Duration};

use kepler_control_plane::{api, state::AppState};
use serde_json::{json, Value};
use uuid::Uuid;

const ORDER: &str = "---\nmodel: auto\nkind: file\nfiles:\n- src/greet.rs\nverify: cargo check\n---\nGOAL: `greet` returns the name it is given.\n1. Create the function in `src/greet.rs`.\nCHECK:\n- The file is there.";

fn says(text: &str) -> String {
    json!({"type": "stream_event", "event": {"delta": {"type": "text_delta", "text": text}}})
        .to_string()
        + "\n"
}

fn git(folder: &Path, args: &[&str]) {
    let done = Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
        .args(args)
        .current_dir(folder)
        .status()
        .expect("git");
    assert!(done.success(), "{args:?}");
}

#[tokio::test]
async fn a_lead_corrects_an_order_written_outside_a_block() {
    use std::os::unix::fs::PermissionsExt;
    let Ok(database_url) = std::env::var("KEPLER_TEST_DATABASE_URL") else {
        return;
    };
    let folder = std::env::temp_dir().join(format!("kepler-corrections-{}", Uuid::new_v4()));
    let (origin, work) = (folder.join("origin.git"), folder.join("work"));
    std::fs::create_dir_all(&work).expect("folder");
    git(
        &folder,
        &["init", "-q", "--bare", "-b", "dev", "origin.git"],
    );
    git(&work, &["init", "-q", "-b", "dev"]);
    std::fs::write(work.join("seen.py"), "").expect("file");
    git(&work, &["add", "seen.py"]);
    git(&work, &["commit", "-q", "-m", "start"]);
    git(
        &work,
        &["remote", "add", "origin", &origin.to_string_lossy()],
    );
    git(&work, &["push", "-q", "origin", "dev"]);

    std::fs::write(
        folder.join("first"),
        says(&format!("I send it.\n\n{ORDER}\n")),
    )
    .expect("first");
    std::fs::write(
        folder.join("second"),
        says(&format!("```\n{ORDER}\n```\nNow it is in a block.\n")),
    )
    .expect("second");
    let cli = folder.join("claude");
    std::fs::write(
        &cli,
        format!(
            "#!/bin/sh\ncd '{}'\nasked=$(cat)\ncase \"$asked\" in\n*'Kepler checked your plan'*) kind=second;;\n*) kind=first;;\nesac\necho \"$@\" > \"args-$kind\"\ncat \"$kind\"\n",
            folder.display()
        ),
    )
    .expect("cli");
    std::fs::set_permissions(&cli, std::fs::Permissions::from_mode(0o755)).expect("mode");
    std::env::set_var("KEPLER_CLAUDE_BIN", &cli);
    std::env::set_var("KEPLER_ALLOW_HOST_WORKSPACE", "true");
    std::env::set_var("KEPLER_AGENT_COPY_ROOT", folder.join("copies"));
    std::env::set_var("KEPLER_WORKTREE_ROOT", folder.join("worktrees"));

    let state = AppState::new(&database_url).await.expect("database");
    let router = api::router(state.clone()).with_state(state.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let url = format!("http://{}", listener.local_addr().expect("address"));
    tokio::spawn(async move { axum::serve(listener, router).await.expect("serve") });
    let http = reqwest::Client::new();
    let post = |path: &str, token: String, body: Value| {
        let request = http
            .post(format!("{url}{path}"))
            .bearer_auth(token)
            .json(&body);
        async move {
            let answer = request.send().await.expect("post");
            assert!(answer.status().is_success(), "{}", answer.status());
            answer.text().await.expect("body")
        }
    };
    let account = json!({
        "email": format!("corrections-{}@example.invalid", Uuid::new_v4()),
        "password": "kepler-test-pass"
    });
    let made = post("/api/v1/auth/register", String::new(), account).await;
    let account: Value = serde_json::from_str(&made).expect("account");
    let token = account["token"].as_str().expect("token").to_string();
    let organization: Uuid = account["organization"]["id"]
        .as_str()
        .expect("organization")
        .parse()
        .expect("id");
    let made = post(
        "/api/v1/projects",
        token.clone(),
        json!({ "name": "Alpha" }),
    )
    .await;
    let made: Value = serde_json::from_str(&made).expect("project");
    let project = made["project"]["id"]
        .as_str()
        .or(made["id"].as_str())
        .expect("project id")
        .to_string();
    sqlx::query(
        "INSERT INTO repositories (organization_id, project_id, provider, owner, name, full_name, \
         default_branch, url, local_path, sync_status) \
         VALUES ($1, $2::uuid, 'local', 'local', $3, $4, 'dev', $5, $6, 'synced')",
    )
    .bind(organization)
    .bind(&project)
    .bind("corrections")
    .bind(format!("local/{}", folder.display()))
    .bind(format!("file://{}", work.display()))
    .bind(work.to_string_lossy().to_string())
    .execute(&state.db)
    .await
    .expect("repository");

    // Nobody indexed this folder: its files reach the model all the same.
    let id: Uuid = project.parse().expect("id");
    let known = kepler_control_plane::orchestrator::chat::context::load(&state.db, id, "greet");
    let known = known.await.expect("the attached folder was not read");
    assert!(known.contains("seen.py"), "{known}");

    // The conversation with the lead has the id of the project.
    let body = json!({
        "prompt": "Write greet", "sessionId": project, "projectId": project,
        "modelId": "claude:haiku", "direct": true
    });
    post("/api/v1/brain/stream", token, body).await;

    let mut plan: Option<Value> = None;
    for _ in 0..100 {
        plan = sqlx::query_scalar(
            "SELECT e.payload FROM orchestrator_events e JOIN orchestrator_turns t ON t.id = e.turn_id \
             WHERE e.kind = 'plan' AND t.project_id = $1::uuid",
        )
        .bind(&project)
        .fetch_optional(&state.db)
        .await
        .expect("events");
        if plan.is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let plan = plan.expect("the order written outside a block was lost in silence");
    assert_eq!(plan["valid"], true, "{plan}");
    assert_eq!(plan["orders"].as_array().map(Vec::len), Some(1), "{plan}");

    // The correction goes on in the session that the first answer opened.
    let after = |kind: &str, flag: &str| {
        let args = std::fs::read_to_string(folder.join(kind)).expect("arguments");
        let mut words = args.split_whitespace().skip_while(|word| *word != flag);
        words.nth(1).map(str::to_string)
    };
    let opened = after("args-first", "--session-id");
    assert!(opened.is_some(), "the first answer opened no session");
    assert_eq!(after("args-second", "--resume"), opened);
    let _ = std::fs::remove_dir_all(&folder);
}
