//! Runs that lost who carried them, mostly at a restart. Their workers died with the server, so nobody would
//! ever end them: the run would read "executing" for ever, its cards "in progress", and nothing would say
//! where the work is.

use std::collections::HashMap;
use std::future::Future;
use std::sync::{LazyLock, Mutex, MutexGuard};
use std::time::Duration;

use sqlx::{Connection, PgConnection};
use tokio::sync::watch;
use uuid::Uuid;

use super::dispatch::{alert_not_safe, finish_run, worktree_root};
use crate::state::AppState;

/// What is left on an order that a restart cut off.
pub(crate) const REASON: &str =
    "The server that carried this order was gone before the order ended.";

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

/// The runs this server has in its hands, and how many times. The lock in the database says it to the other
/// servers, but it comes a moment after the run starts and goes when the connection falls.
static CARRIED: LazyLock<Mutex<HashMap<Uuid, usize>>> = LazyLock::new(Mutex::default);

fn carried() -> MutexGuard<'static, HashMap<Uuid, usize>> {
    CARRIED.lock().unwrap_or_else(|error| error.into_inner())
}

/// Dropping it lets go of the run, also when the work panics.
pub(super) struct Carried(Uuid);

/// Marks the run as at work here. Taken before the run reads "executing", or [`keep_looking`] could end it.
pub(super) fn carry(run_id: Uuid) -> Carried {
    *carried().entry(run_id).or_default() += 1;
    Carried(run_id)
}

impl Drop for Carried {
    fn drop(&mut self) {
        let mut runs = carried();
        if let Some(times) = runs.get_mut(&self.0) {
            *times -= 1;
            if *times == 0 {
                runs.remove(&self.0);
            }
        }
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

/// How often [`keep_looking`] looks, and how long a run or an order has to be still before it does.
const LOOK: Duration = Duration::from_secs(60);

/// Looks again while the server lives: a run can lose who carries it without a restart of this server.
pub async fn keep_looking(state: AppState) {
    loop {
        tokio::time::sleep(LOOK).await;
        // Its own workers are dying now, and the next server says so.
        if *STOPPING.borrow() {
            return;
        }
        match close(&state, LOOK).await {
            Ok(0) => {}
            Ok(count) => tracing::warn!(count, "ended the runs that nobody carried"),
            Err(error) => tracing::warn!(%error, "failed to look for runs that nobody carries"),
        }
    }
}

/// Ends every run that no server carries any more and says where its work is, on the board too. Only what
/// did not change for `still`: nothing at the start of a server. Returns how many runs it ended.
pub async fn close(state: &AppState, still: Duration) -> Result<usize, sqlx::Error> {
    // Only runs that were dispatched have attempts: a run that a person moves by hand is not cut off.
    let open: Vec<(Uuid, Uuid, Uuid)> = sqlx::query_as(
        "SELECT r.id, r.project_id, p.organization_id FROM runs r JOIN projects p ON p.id = r.project_id \
         WHERE r.status = 'executing' AND r.updated_at <= now() - make_interval(secs => $1) \
           AND EXISTS (SELECT 1 FROM tasks t \
             JOIN task_attempts a ON a.task_id = t.id WHERE t.run_id = r.id)",
    )
    .bind(still.as_secs_f64())
    .fetch_all(&state.db)
    .await?;
    let mut ended = 0;
    for (run_id, project_id, organization) in open {
        if carried().contains_key(&run_id) {
            continue;
        }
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
    // The card follows its order in a job of its own, which dies with the server too. One that somebody moved
    // after the order ended stays where they put it.
    let behind: Vec<Uuid> = sqlx::query_scalar(
        "SELECT t.id FROM tasks t JOIN project_task_cards c ON c.control_plane_task_id = t.id \
         WHERE c.status = 'in_progress' AND t.status IN ('done', 'failed') \
           AND c.updated_at <= t.updated_at AND t.updated_at <= now() - make_interval(secs => $1)",
    )
    .bind(still.as_secs_f64())
    .fetch_all(&state.db)
    .await?;
    for task in behind {
        follow(state, task, None).await;
    }
    Ok(ended)
}

/// Moves the card of an order that ended. `place` is where its work was left.
async fn follow(state: &AppState, task: Uuid, place: Option<&str>) {
    if let Err(error) = crate::project_cards::sync_card(state, task, place).await {
        tracing::warn!(%error, %task, "failed to sync the card of an order that ended");
    }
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
    let cut: Vec<(Uuid, String)> = sqlx::query_as(
        "UPDATE tasks SET status = 'failed', result_summary = $2, updated_at = now() \
         WHERE run_id = $1 AND status IN ('pending', 'running') RETURNING id, title",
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
    if cut.is_empty() && pushed {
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
    let what = if cut.is_empty() {
        "Its orders had ended, but their work was not saved yet.".to_string()
    } else {
        let titles: Vec<&str> = cut
            .iter()
            .map(|(_, title)| title.trim_end_matches('.'))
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
    for (task, _) in &cut {
        follow(state, *task, Some(&place)).await;
    }
    let body = format!(
        "The server that carried a run was gone while it was at work. {what} {place} \
         To start them again, write to the lead of the project: send them again."
    );
    alert_not_safe(
        state,
        run_id,
        organization,
        project_id,
        "work cut off",
        body,
    )
    .await;
    finish_run(state, run_id, true, 0, None).await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_run_is_at_work_here_until_the_last_one_lets_go() {
        let run = Uuid::new_v4();
        let first = carry(run);
        // A second review of an order, while the rest of the run goes on.
        let second = carry(run);
        drop(first);
        assert!(carried().contains_key(&run));
        drop(second);
        assert!(!carried().contains_key(&run));
    }

    #[test]
    fn work_that_panics_lets_go_of_its_run() {
        let run = Uuid::new_v4();
        let work = std::thread::spawn(move || {
            let _carried = carry(run);
            panic!("the work broke");
        });
        assert!(work.join().is_err());
        assert!(!carried().contains_key(&run));
    }
}
