//! Runs that a restart cut off. Their workers died with the server, so nobody would ever end them: the run
//! would read "executing" for ever and nothing would say where its work is.

use std::future::Future;
use std::sync::LazyLock;

use sqlx::{Connection, PgConnection};
use tokio::sync::watch;
use uuid::Uuid;

use super::dispatch::{alert_not_safe, finish_run, worktree_root};
use crate::state::AppState;

/// What is left on an order that a restart cut off.
pub(crate) const REASON: &str = "Kepler restarted while this order was at work, so it did not end.";

static STOPPING: LazyLock<watch::Sender<bool>> = LazyLock::new(|| watch::channel(false).0);

/// This server was told to stop. Its workers die with it, and that is not a failure of theirs: the runs stay
/// open, and the next server ends them with [`close`].
pub fn stop() {
    STOPPING.send_replace(true);
}

/// The result of `work`, or nothing when the server is told to stop first.
pub async fn unless_stopping<T>(work: impl Future<Output = T>) -> Option<T> {
    let mut stopping = STOPPING.subscribe();
    tokio::select! {
        biased;
        _ = stopping.wait_for(|stopping| *stopping) => None,
        result = work => Some(result),
    }
}

/// Says that this server carries the run, for as long as the connection lives. Another server on the same
/// database then leaves the run alone, and a server that dies lets go of it.
pub(super) async fn hold(state: &AppState, run_id: Uuid) -> Option<PgConnection> {
    let held = async {
        let mut connection = PgConnection::connect_with(&state.db.connect_options()).await?;
        sqlx::query("SELECT pg_advisory_lock(hashtextextended($1, 0))")
            .bind(run_id.to_string())
            .execute(&mut connection)
            .await?;
        Ok::<_, sqlx::Error>(connection)
    };
    held.await
        .inspect_err(|error| tracing::warn!(%error, %run_id, "the run is not marked as carried"))
        .ok()
}

/// Ends every run that no server carries any more and says where its work is. For the start of a server.
/// Returns how many it ended.
pub async fn close(state: &AppState) -> Result<usize, sqlx::Error> {
    // Only runs that were dispatched have attempts: a run that a person moves by hand is not cut off.
    let open: Vec<(Uuid, Uuid, Uuid)> = sqlx::query_as(
        "SELECT r.id, r.project_id, p.organization_id FROM runs r JOIN projects p ON p.id = r.project_id \
         WHERE r.status = 'executing' AND EXISTS (SELECT 1 FROM tasks t \
           JOIN task_attempts a ON a.task_id = t.id WHERE t.run_id = r.id)",
    )
    .fetch_all(&state.db)
    .await?;
    let mut ended = 0;
    for (run_id, project_id, organization) in open {
        let mut connection = PgConnection::connect_with(&state.db.connect_options()).await?;
        let free: bool = sqlx::query_scalar("SELECT pg_try_advisory_lock(hashtextextended($1, 0))")
            .bind(run_id.to_string())
            .fetch_one(&mut connection)
            .await?;
        if free {
            end(state, run_id, project_id, organization).await?;
            ended += 1;
        }
    }
    Ok(ended)
}

async fn end(
    state: &AppState,
    run_id: Uuid,
    project_id: Uuid,
    organization: Uuid,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE task_attempts SET status = 'expired', lease_expires_at = NULL, updated_at = now() \
         WHERE status = 'running' AND task_id IN (SELECT id FROM tasks WHERE run_id = $1)",
    )
    .bind(run_id)
    .execute(&state.db)
    .await?;
    let orders: Vec<String> = sqlx::query_scalar(
        "UPDATE tasks SET status = 'failed', result_summary = $2, updated_at = now() \
         WHERE run_id = $1 AND status IN ('pending', 'running') RETURNING title",
    )
    .bind(run_id)
    .bind(REASON)
    .fetch_all(&state.db)
    .await?;
    let pushed: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM events WHERE run_id = $1 AND kind = 'work_saved' \
           AND payload->>'safe' = 'true')",
    )
    .bind(run_id)
    .fetch_one(&state.db)
    .await?;
    // It had saved its work and only its last line was missing, unless an order was still open.
    if orders.is_empty() && pushed {
        let failed = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM tasks WHERE run_id = $1 AND status = 'failed')",
        )
        .bind(run_id)
        .fetch_one(&state.db)
        .await?;
        finish_run(state, run_id, failed, 0, None).await;
        return Ok(());
    }

    let mut folders: Vec<String> = worktree_root(run_id)
        .ok()
        .and_then(|root| std::fs::read_dir(root).ok())
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| {
            // The copy of a reviewer holds the same work again.
            let name = entry.file_name().to_string_lossy().into_owned();
            entry.path().is_dir() && !name.starts_with("task-review-")
        })
        .map(|entry| entry.path().display().to_string())
        .collect();
    folders.sort();
    let _ = state
        .swarm
        .append_event(
            run_id,
            "orchestrator".to_string(),
            "work_kept".to_string(),
            serde_json::json!({ "accepted": false, "cut_off": true, "folders": folders }),
        )
        .await;
    let what = if orders.is_empty() {
        "Its orders had ended, but their work was not saved yet.".to_string()
    } else {
        let titles: Vec<&str> = orders
            .iter()
            .map(|title| title.trim_end_matches('.'))
            .collect();
        format!("These orders did not end: {}.", titles.join("; "))
    };
    let place = if folders.is_empty() {
        "They had written nothing.".to_string()
    } else {
        format!(
            "What they wrote is kept in {}. Kepler does not delete it by itself.",
            folders.join(" and ")
        )
    };
    let body = format!(
        "Kepler restarted while a run was at work. {what} {place} \
         To start them again, write to the lead of the project: send them again."
    );
    alert_not_safe(
        state,
        run_id,
        organization,
        project_id,
        "work cut off by a restart",
        body,
    )
    .await;
    finish_run(state, run_id, true, 0, None).await;
    Ok(())
}
