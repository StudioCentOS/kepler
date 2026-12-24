//! A run whose server died is ended by the next one, which says where its work is.
//!
//! Runs only with `KEPLER_TEST_DATABASE_URL`. It is its own test binary because it sets where the copies are.

use kepler_control_plane::orchestrator::{chat::lead, cut_off};
use kepler_control_plane::state::AppState;
use kepler_control_plane::swarm::attempts;
use sqlx::Connection;
use uuid::Uuid;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_run_cut_off_by_a_restart_is_ended_and_says_where_its_work_is() {
    let Ok(database_url) = std::env::var("KEPLER_TEST_DATABASE_URL") else {
        return;
    };
    let copies = std::env::temp_dir().join(format!("kepler-cut-off-{}", Uuid::new_v4()));
    std::env::set_var("KEPLER_WORKTREE_ROOT", &copies);
    let state = AppState::new(&database_url).await.expect("database");
    let organization: Uuid =
        sqlx::query_scalar("INSERT INTO organizations (name) VALUES ('Cut off') RETURNING id")
            .fetch_one(&state.db)
            .await
            .expect("organization");
    let project: Uuid = sqlx::query_scalar(
        "INSERT INTO projects (id, organization_id, name) VALUES (gen_random_uuid(), $1, 'Alpha') RETURNING id",
    )
    .bind(organization)
    .fetch_one(&state.db)
    .await
    .expect("project");

    let mut runs = Vec::new();
    for title in ["Fix the login", "Fix the menu", "By hand"] {
        let run = state.swarm.create_run(project, "goal".into(), None).await;
        let run = run.expect("run").id;
        let task = state
            .swarm
            .create_task(run, "w".into(), title.into(), Vec::new(), String::new())
            .await
            .expect("task")
            .id;
        if title != "By hand" {
            let attempt = attempts::start_attempt(&state.db, task, None, 3600).await;
            attempt.expect("attempt").expect("free");
        }
        for (table, id, status) in [("runs", run, "executing"), ("tasks", task, "running")] {
            sqlx::query(&format!("UPDATE {table} SET status = $2 WHERE id = $1"))
                .bind(id)
                .bind(status)
                .execute(&state.db)
                .await
                .expect("status");
        }
        runs.push(run);
    }
    let (dead, alive, by_hand) = (runs[0], runs[1], runs[2]);
    let kept = copies.join(dead.to_string());
    std::fs::create_dir_all(kept.join("task-login")).expect("copy");
    std::fs::create_dir_all(kept.join("task-review-login")).expect("copy");
    // Another server carries this one.
    let mut other = sqlx::PgConnection::connect(&database_url)
        .await
        .expect("connection");
    sqlx::query("SELECT pg_advisory_lock(hashtextextended($1, 0))")
        .bind(alive.to_string())
        .execute(&mut other)
        .await
        .expect("lock");

    assert!(cut_off::close(&state).await.expect("close") >= 1);

    let status = |run: Uuid| {
        sqlx::query_as::<_, (String, String)>(
            "SELECT r.status, t.status FROM runs r JOIN tasks t ON t.run_id = r.id WHERE r.id = $1",
        )
        .bind(run)
        .fetch_one(&state.db)
    };
    let pair = |run: &str, task: &str| (run.to_string(), task.to_string());
    assert_eq!(status(dead).await.expect("dead"), pair("failed", "failed"));
    for left_alone in [alive, by_hand] {
        let found = status(left_alone).await.expect("status");
        assert_eq!(found, pair("executing", "running"));
    }
    let said: Vec<String> =
        sqlx::query_scalar("SELECT body FROM notifications WHERE organization_id = $1")
            .bind(organization)
            .fetch_all(&state.db)
            .await
            .expect("alerts");
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(said[0].contains("Fix the login"), "{said:?}");
    let folder = kept.join("task-login").display().to_string();
    assert!(said[0].contains(&folder), "{said:?}");
    assert!(!said[0].contains("task-review-login"), "{said:?}");

    // The lead reads it the next time it answers, and only that time.
    let note = lead::cut_off_note(&state.db, project).await.expect("note");
    assert!(note.contains("- Fix the login"), "{note}");
    assert!(!note.contains("Fix the menu"), "{note}");
    assert!(note.contains(&folder), "{note}");
    // The orchestrator is made only for an organization somebody is in.
    sqlx::query(
        "WITH person AS (INSERT INTO users (email, password_hash, name) VALUES ($1, 'none', 'Cut off') RETURNING id) \
         INSERT INTO memberships (organization_id, user_id, role) SELECT $2, id, 'owner' FROM person",
    )
    .bind(format!("cut-off-{organization}@example.com"))
    .bind(organization)
    .execute(&state.db)
    .await
    .expect("person");
    let agent = state.agents.ensure_orchestrator(organization).await;
    let agent = agent.expect("orchestrator");
    sqlx::query(
        "INSERT INTO orchestrator_turns \
           (id, organization_id, agent_id, project_id, conversation_id, role, content) \
         VALUES (gen_random_uuid(), $1, $2, $3, $4, 'assistant', 'They were cut off.')",
    )
    .bind(organization)
    .bind(agent.id)
    .bind(project)
    .bind(project.to_string())
    .execute(&state.db)
    .await
    .expect("answer");
    assert_eq!(lead::cut_off_note(&state.db, project).await, None);

    // The project goes first: an organization that still has one cannot be deleted.
    for clean in [
        "DELETE FROM projects WHERE organization_id = $1",
        "DELETE FROM organizations WHERE id = $1",
    ] {
        sqlx::query(clean)
            .bind(organization)
            .execute(&state.db)
            .await
            .expect("clean up");
    }
    let _ = std::fs::remove_dir_all(&copies);
}

#[tokio::test]
async fn a_worker_that_dies_because_the_server_stops_is_not_a_failure() {
    assert_eq!(
        cut_off::unless_stopping(async { "ended" }).await,
        Some("ended")
    );
    let at_work = tokio::spawn(cut_off::unless_stopping(std::future::pending::<&str>()));
    tokio::task::yield_now().await;
    cut_off::stop();
    assert_eq!(at_work.await.expect("join"), None);
    // The worker is already dead when the run looks: its end still does not count.
    assert_eq!(cut_off::unless_stopping(async { "failed" }).await, None);
}
