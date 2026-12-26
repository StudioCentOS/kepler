//! The card of the work an agent does in a terminal. "In progress" means that somebody is at work: when the
//! terminal is gone, or has been still for a while, the card stops and says why.
//!
//! A machine that does not answer proves nothing about its terminals, so their cards stay as they are.

use std::collections::HashSet;
use std::time::Duration;

use chrono::{DateTime, Utc};
use uuid::Uuid;

use crate::{
    project_cards::{next_card_key, on_cards_stopped},
    state::AppState,
    terminals::{ask_list, joined_machines, Terminal},
};

const LOOK: Duration = Duration::from_secs(60);
/// A terminal that just started may not be listed yet.
const GONE_AFTER: chrono::Duration = chrono::Duration::minutes(2);
/// An agent that ended its turn may be read and answered: past this nobody is at work.
const STILL_AFTER: chrono::Duration = chrono::Duration::minutes(15);

const GONE: &str =
    "Stopped: its terminal is gone. Its files are in the folder where the project lives; \
     Kepler did not look whether they are saved.";
const STILL: &str =
    "Stopped: the agent in its terminal ended its turn and nobody went on. Its files are in \
     the folder where the project lives; Kepler did not look whether they are saved.";

#[derive(Debug, PartialEq, Eq)]
enum Finding {
    AtWork,
    /// It asks something, or it is not known: the card stays as it is.
    Leave,
    Stopped(&'static str),
}

/// The machine of an address: `server/t7` is on `server`, `t7` on this computer.
fn machine_of(terminal: &str) -> Option<&str> {
    terminal.rsplit_once('/').map(|(machine, _)| machine)
}

fn finding(
    terminal: &str,
    listed: &[Terminal],
    joined: &HashSet<String>,
    quiet: chrono::Duration,
) -> Finding {
    let Some(found) = listed.iter().find(|t| t.id == terminal) else {
        let answers = machine_of(terminal).is_none_or(|machine| joined.contains(machine));
        return if answers && quiet >= GONE_AFTER {
            Finding::Stopped(GONE)
        } else {
            Finding::Leave
        };
    };
    match found.status.as_deref() {
        Some("working") => Finding::AtWork,
        Some("idle" | "done") if quiet >= STILL_AFTER => Finding::Stopped(STILL),
        _ => Finding::Leave,
    }
}

/// Puts the work of a new terminal on the board. The card carries the name of the terminal and never the words
/// it was given: more people read the board than the terminals.
pub(crate) async fn open(
    state: &AppState,
    organization: Uuid,
    project: Uuid,
    person: Uuid,
    name: &str,
    terminal: &str,
) -> Result<(), sqlx::Error> {
    let project_key: String = sqlx::query_scalar("SELECT key FROM projects WHERE id = $1")
        .bind(project)
        .fetch_one(&state.db)
        .await?;
    let mut tx = state.db.begin().await?;
    let key = next_card_key(&mut tx, project, &project_key).await?;
    let card: Uuid = sqlx::query_scalar(
        "INSERT INTO project_task_cards (organization_id, project_id, key, title, status, worker_name, created_by) \
         VALUES ($1, $2, $3, $4, 'in_progress', $5, $6) RETURNING id",
    )
    .bind(organization)
    .bind(project)
    .bind(&key)
    .bind(format!("Work in the terminal {name}"))
    .bind(name)
    .bind(person)
    .fetch_one(&mut *tx)
    .await?;
    sqlx::query("INSERT INTO card_terminals (card_id, terminal) VALUES ($1, $2)")
        .bind(card)
        .bind(terminal)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    state
        .realtime
        .changed(organization, Some(project), "task_created");
    Ok(())
}

/// Looks at the start and for as long as the server lives. Without `KEPLER_TERMINALS` there is nothing to look at.
pub async fn keep_looking(state: AppState) {
    let mut turn = tokio::time::interval(LOOK);
    turn.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        turn.tick().await;
        let program = std::env::var("KEPLER_TERMINALS").unwrap_or_default();
        if program.trim().is_empty() {
            continue;
        }
        match look(&state, &program, Utc::now()).await {
            Ok(0) => {}
            Ok(count) => tracing::info!(count, "stopped the cards of terminals nobody works in"),
            Err(error) => tracing::warn!(%error, "failed to look at the cards of the terminals"),
        }
    }
}

/// One look at every card a terminal holds. A program that does not answer changes nothing. Returns how many
/// cards it stopped.
pub async fn look(state: &AppState, program: &str, now: DateTime<Utc>) -> anyhow::Result<usize> {
    let held: Vec<(Uuid, String, String, DateTime<Utc>)> = sqlx::query_as(
        "SELECT c.id, c.status, h.terminal, h.worked_at FROM card_terminals h \
         JOIN project_task_cards c ON c.id = h.card_id \
         WHERE c.status = 'in_progress' OR (c.status = 'blocked' AND c.blocked_by = 'worker')",
    )
    .fetch_all(&state.db)
    .await?;
    if held.is_empty() {
        return Ok(0);
    }
    let failed = |error: crate::error::ApiError| anyhow::anyhow!(error.message);
    let listed = ask_list(program).await.map_err(failed)?;
    let joined = joined_machines(program).await.map_err(failed)?;
    let mut stopped = 0;
    for (card, status, terminal, worked_at) in held {
        let at_rest = status == "blocked";
        match finding(&terminal, &listed, &joined, now - worked_at) {
            Finding::AtWork => {
                sqlx::query("UPDATE card_terminals SET worked_at = $2 WHERE card_id = $1")
                    .bind(card)
                    .bind(now)
                    .execute(&state.db)
                    .await?;
                if at_rest {
                    change(
                        state,
                        card,
                        "in_progress",
                        None,
                        "Its terminal is at work again",
                    )
                    .await?;
                }
            }
            Finding::Stopped(why) if !at_rest => {
                if change(state, card, "blocked", Some(why), why).await? {
                    stopped += 1;
                }
            }
            Finding::Stopped(_) | Finding::Leave => {}
        }
    }
    Ok(stopped)
}

/// Moves a card and writes why, unless somebody moved it in the meantime.
async fn change(
    state: &AppState,
    card: Uuid,
    status: &str,
    reason: Option<&str>,
    summary: &str,
) -> anyhow::Result<bool> {
    let from = if status == "blocked" {
        "in_progress"
    } else {
        "blocked"
    };
    let mut tx = state.db.begin().await?;
    let moved: Option<(Uuid, Uuid)> = sqlx::query_as(
        "UPDATE project_task_cards SET status = $2, blocked_reason = $3, \
           blocked_by = CASE WHEN $3::text IS NULL THEN NULL ELSE 'worker' END, updated_at = now() \
         WHERE id = $1 AND status = $4 RETURNING organization_id, project_id",
    )
    .bind(card)
    .bind(status)
    .bind(reason)
    .bind(from)
    .fetch_optional(&mut *tx)
    .await?;
    let Some((organization, project)) = moved else {
        return Ok(false);
    };
    sqlx::query(
        "INSERT INTO project_card_events (card_id, actor, summary) VALUES ($1, 'Kepler', $2)",
    )
    .bind(card)
    .bind(summary)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    state
        .realtime
        .changed(organization, Some(project), "task_updated");
    if status == "blocked" {
        on_cards_stopped(state, organization, card).await;
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn listed(id: &str, status: &str) -> Terminal {
        serde_json::from_value(serde_json::json!({ "id": id, "agent": "a", "status": status }))
            .expect("terminal")
    }

    fn joined(names: &[&str]) -> HashSet<String> {
        names.iter().map(|name| name.to_string()).collect()
    }

    const HOUR: chrono::Duration = chrono::Duration::hours(1);

    #[test]
    fn a_terminal_that_is_gone_or_still_stops_its_work() {
        let all = [listed("t1", "done"), listed("far/t2", "idle")];
        let near = joined(&["far"]);
        assert_eq!(finding("t9", &all, &near, HOUR), Finding::Stopped(GONE));
        assert_eq!(finding("far/t9", &all, &near, HOUR), Finding::Stopped(GONE));
        assert_eq!(finding("t1", &all, &near, HOUR), Finding::Stopped(STILL));
        assert_eq!(
            finding("far/t2", &all, &near, HOUR),
            Finding::Stopped(STILL)
        );
    }

    #[test]
    fn work_goes_on_while_its_agent_works_asks_or_just_ended_a_turn() {
        let all = [
            listed("t1", "working"),
            listed("t2", "blocked"),
            listed("t3", "done"),
            listed("t4", "error"),
        ];
        let none = joined(&[]);
        let moment = chrono::Duration::minutes(1);
        assert_eq!(finding("t1", &all, &none, HOUR), Finding::AtWork);
        assert_eq!(finding("t2", &all, &none, HOUR), Finding::Leave);
        assert_eq!(finding("t3", &all, &none, moment), Finding::Leave);
        assert_eq!(finding("t4", &all, &none, HOUR), Finding::Leave);
        assert_eq!(finding("just-started", &all, &none, moment), Finding::Leave);
    }

    #[test]
    fn a_machine_that_does_not_answer_proves_nothing() {
        assert_eq!(finding("far/t1", &[], &joined(&[]), HOUR), Finding::Leave);
    }
}
