//! One round: what ended is told to the product, what is at work is renewed, the list is read and at most
//! one defect starts. The table is the only memory, so a restart in the middle repeats nothing.

use chrono::{DateTime, Duration, Utc};
use sqlx::PgPool;
use uuid::Uuid;

use super::{
    product::{Fault, Product, Refused},
    tell_owner,
};
use crate::{state::AppState, workspace::git_output};

/// How long `taken` lasts, and how much of it may be left before it is renewed.
const LEASE_MINUTES: i64 = 60;
const RENEW_MINUTES: i64 = 30;
const TRY_AGAIN_MINUTES: i64 = 5;
/// A plan that takes longer belongs to a Kepler that was switched off.
const PLAN_MINUTES: i64 = 60;

#[derive(sqlx::FromRow)]
struct Source {
    project_id: Uuid,
    organization_id: Uuid,
    address: String,
    key_variable: String,
    enabled: bool,
    launches_per_day: i32,
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub(super) struct Defect {
    pub id: Uuid,
    pub organization_id: Uuid,
    pub project_id: Uuid,
    pub defect_id: Uuid,
    pub kind: String,
    pub subject: String,
    pub error_code: String,
    pub version: String,
    pub times: i64,
    pub since: Option<DateTime<Utc>>,
    pub reason: Option<String>,
    pub commit_id: Option<String>,
    pub owes: Option<String>,
}

pub(super) const COLUMNS: &str = "id, organization_id, project_id, defect_id, kind, subject, \
    error_code, version, times, since, reason, commit_id, owes";

/// Asks every product that is due. A source that was switched off is asked only while Kepler still has
/// something of it.
pub async fn round(state: &AppState, now: DateTime<Utc>) -> anyhow::Result<()> {
    // Written before the first call: a second Kepler on the same database does not ask in the same minute.
    let due: Vec<Source> = sqlx::query_as(
        "UPDATE product_defect_sources s SET asked_at = $1 \
         WHERE (s.asked_at IS NULL OR s.asked_at <= $1 - interval '55 seconds') \
           AND (s.enabled OR EXISTS (SELECT 1 FROM product_defects d WHERE d.project_id = s.project_id \
             AND (d.owes IS NOT NULL OR d.state IN ('planning', 'working', 'saved')))) \
         RETURNING project_id, organization_id, address, key_variable, enabled, launches_per_day",
    )
    .bind(now)
    .fetch_all(&state.db)
    .await?;
    for source in due {
        let problem = ask(state, &source, now).await.err();
        sqlx::query("UPDATE product_defect_sources SET problem = $2 WHERE project_id = $1")
            .bind(source.project_id)
            .bind(problem)
            .execute(&state.db)
            .await?;
    }
    Ok(())
}

async fn ask(state: &AppState, source: &Source, now: DateTime<Utc>) -> Result<(), String> {
    let db = &state.db;
    settle(state, source.project_id, now).await.map_err(kept)?;
    delivered(state, source.project_id, now)
        .await
        .map_err(kept)?;
    let product = Product::new(&source.address, &source.key_variable)?;
    let told = tell(state, &product, source.project_id, now).await?;
    renew(state, &product, source.project_id, now).await?;
    if source.enabled {
        let listed = product.defects().await?;
        write_down(state, source, &listed).await.map_err(kept)?;
        if let Some(defect) = next(db, source, now).await.map_err(kept)? {
            take(state, &product, defect, now).await?;
        }
    }
    told
}

fn kept(error: sqlx::Error) -> String {
    tracing::error!(%error, "the defects of a product could not be read or written");
    "The defects could not be read or written.".to_string()
}

/// Runs that ended without an accepted repair, and plans nobody is writing any more.
async fn settle(state: &AppState, project: Uuid, now: DateTime<Utc>) -> Result<(), sqlx::Error> {
    let ended: Vec<Defect> = sqlx::query_as(&format!(
        "UPDATE product_defects d SET state = 'released', owes = 'released_back', next_try_at = NULL, \
           updated_at = now(), reason = CASE \
             WHEN EXISTS (SELECT 1 FROM runs r WHERE r.id = d.run_id AND r.status IN ('done', 'failed')) \
             THEN 'run_failed' ELSE 'stopped' END \
         WHERE d.project_id = $1 AND ( \
           (d.state = 'working' AND NOT EXISTS (SELECT 1 FROM runs r WHERE r.id = d.run_id \
              AND r.status NOT IN ('done', 'failed', 'stopped'))) \
           OR (d.state = 'planning' AND d.started_at < $2)) \
         RETURNING {COLUMNS}"
    ))
    .bind(project)
    .bind(now - Duration::minutes(PLAN_MINUTES))
    .fetch_all(&state.db)
    .await?;
    for defect in &ended {
        say_released(state, defect, "").await;
    }
    Ok(())
}

/// The defect goes back to the product with `reason`, unless something else happened to it meanwhile, or
/// `run` is no longer the one that works on it.
pub(super) async fn release(
    state: &AppState,
    id: Uuid,
    run: Option<Uuid>,
    reason: &str,
    words: &str,
) {
    let released: Result<Option<Defect>, _> = sqlx::query_as(&format!(
        "UPDATE product_defects SET state = 'released', reason = $2, owes = 'released_back', \
           next_try_at = NULL, updated_at = now() \
         WHERE id = $1 AND state IN ('planning', 'working') AND ($3::uuid IS NULL OR run_id = $3) \
         RETURNING {COLUMNS}"
    ))
    .bind(id)
    .bind(reason)
    .bind(run)
    .fetch_optional(&state.db)
    .await;
    match released {
        Ok(Some(defect)) => say_released(state, &defect, words).await,
        Ok(None) => {}
        // It stays at work, and the next round finds that its run ended.
        Err(error) => tracing::error!(%error, %id, "a defect could not be released"),
    }
}

/// `words` are of the Orchestrator, or say what stopped the work: a person reads them here, the product never gets them.
async fn say_released(state: &AppState, defect: &Defect, words: &str) {
    let why = match defect.reason.as_deref() {
        Some("not_in_code") => "The Orchestrator found nothing to change in the code.",
        Some("needs_person") => "The Orchestrator did not say which files can hold the cause.",
        Some("plan_refused") => "The plan had orders that cannot run.",
        Some("run_failed") => "The repair did not pass its check or its review.",
        _ => "The work stopped before its end.",
    };
    let words = words.trim();
    let quote = if words.is_empty() {
        String::new()
    } else {
        format!(
            "\n\nWhat it said: {}",
            words.chars().take(600).collect::<String>()
        )
    };
    tell_owner(
        state,
        defect,
        "needs_you",
        "not repaired",
        &format!("{why} It waits for a person, and Kepler does not try again by itself.{quote}"),
    )
    .await;
}

/// A saved repair counts when its commit is on the working branch, by whatever road it got there.
async fn delivered(state: &AppState, project: Uuid, now: DateTime<Utc>) -> Result<(), sqlx::Error> {
    let saved: Vec<Defect> = sqlx::query_as(&format!(
        "UPDATE product_defects SET next_try_at = $2 WHERE project_id = $1 AND state = 'saved' \
           AND (next_try_at IS NULL OR next_try_at <= $3) RETURNING {COLUMNS}"
    ))
    .bind(project)
    .bind(now + Duration::minutes(TRY_AGAIN_MINUTES))
    .bind(now)
    .fetch_all(&state.db)
    .await?;
    if saved.is_empty() {
        return Ok(());
    }
    let Some(root) = super::folder(&state.db, project).await? else {
        return Ok(());
    };
    let Ok(chosen) = crate::work_branch::chosen(&state.db, project).await else {
        return Ok(());
    };
    let branch = chosen.as_deref().unwrap_or(crate::work_branch::DEFAULT);
    let copy = format!("+refs/heads/{branch}:refs/remotes/origin/{branch}");
    if let Err(error) = git_output(&root, &["fetch", "-q", "origin", &copy], 60).await {
        tracing::warn!(%error, %project, "the working branch could not be asked for a repair");
        return Ok(());
    }
    let tip = format!("refs/remotes/origin/{branch}");
    for defect in saved {
        let Some(commit) = defect.commit_id.as_deref() else {
            continue;
        };
        let asked = ["merge-base", "--is-ancestor", commit, &tip];
        if git_output(&root, &asked, 10).await.is_ok() {
            sqlx::query(
                "UPDATE product_defects SET state = 'repaired', owes = 'repaired', next_try_at = NULL, \
                 updated_at = now() WHERE id = $1 AND state = 'saved'",
            )
            .bind(defect.id)
            .execute(&state.db)
            .await?;
        }
    }
    Ok(())
}

/// Says what the product was not told yet. When it is down the message waits; the work is not repeated.
/// The outer error is of the database, the inner one of the product.
async fn tell(
    state: &AppState,
    product: &Product,
    project: Uuid,
    now: DateTime<Utc>,
) -> Result<Result<(), String>, String> {
    let owed: Vec<Defect> = sqlx::query_as(&format!(
        "SELECT {COLUMNS} FROM product_defects WHERE project_id = $1 AND owes IS NOT NULL \
           AND (next_try_at IS NULL OR next_try_at <= $2) ORDER BY updated_at LIMIT 20"
    ))
    .bind(project)
    .bind(now)
    .fetch_all(&state.db)
    .await
    .map_err(kept)?;
    let mut problem = Ok(());
    for defect in owed {
        let repaired = defect.owes.as_deref() == Some("repaired");
        let said = if repaired {
            let commit = defect.commit_id.as_deref().unwrap_or_default();
            let summary = format!("{} {}: repaired in the code.", defect.kind, defect.subject);
            product.repaired(defect.defect_id, commit, &summary).await
        } else {
            let reason = defect.reason.as_deref().unwrap_or("stopped");
            product.released_back(defect.defect_id, reason).await
        };
        let (state_after, owes, next) = match &said {
            Ok(()) => (None, None, None),
            // Nobody waits for a release of what they already have.
            Err(Refused::NotOurs) if !repaired => (None, None, None),
            Err(Refused::NotOurs) => (Some("lost"), None, None),
            Err(Refused::Later(why)) => {
                problem = Err(why.clone());
                let next = now + Duration::minutes(TRY_AGAIN_MINUTES);
                (None, defect.owes.clone(), Some(next))
            }
        };
        sqlx::query(
            "UPDATE product_defects SET state = COALESCE($2, state), owes = $3, next_try_at = $4, \
             updated_at = now() WHERE id = $1 AND owes = $5",
        )
        .bind(defect.id)
        .bind(state_after)
        .bind(owes)
        .bind(next)
        .bind(&defect.owes)
        .execute(&state.db)
        .await
        .map_err(kept)?;
        if state_after.is_some() {
            say_lost(state, &defect).await;
        }
    }
    Ok(problem)
}

async fn say_lost(state: &AppState, defect: &Defect) {
    tell_owner(
        state,
        defect,
        "needs_you",
        "no longer with Kepler",
        "The product gave it to somebody else, or did not accept the repair. What was written is kept.",
    )
    .await;
}

async fn renew(
    state: &AppState,
    product: &Product,
    project: Uuid,
    now: DateTime<Utc>,
) -> Result<(), String> {
    let held: Vec<Defect> = sqlx::query_as(&format!(
        "SELECT {COLUMNS} FROM product_defects WHERE project_id = $1 \
           AND state IN ('planning', 'working', 'saved') AND taken_until < $2"
    ))
    .bind(project)
    .bind(now + Duration::minutes(RENEW_MINUTES))
    .fetch_all(&state.db)
    .await
    .map_err(kept)?;
    for defect in held {
        let lost = match product.taken(defect.defect_id).await {
            Ok(()) => false,
            Err(Refused::NotOurs) => true,
            Err(Refused::Later(why)) => return Err(why),
        };
        let moved = sqlx::query(
            "UPDATE product_defects SET taken_until = $2, updated_at = now(), \
               state = CASE WHEN $3 THEN 'lost' ELSE state END \
             WHERE id = $1 AND state IN ('planning', 'working', 'saved')",
        )
        .bind(defect.id)
        .bind(now + Duration::minutes(LEASE_MINUTES))
        .bind(lost)
        .execute(&state.db)
        .await
        .map_err(kept)?;
        if lost && moved.rows_affected() == 1 {
            say_lost(state, &defect).await;
        }
    }
    Ok(())
}

/// Puts the list in the table. Only a defect nobody worked on yet can change its state here.
async fn write_down(
    state: &AppState,
    source: &Source,
    listed: &[Fault],
) -> Result<(), sqlx::Error> {
    for fault in listed {
        sqlx::query(
            "INSERT INTO product_defects (organization_id, project_id, defect_id, kind, subject, \
               error_code, version, times, since, state) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, CASE WHEN $10 THEN 'new' ELSE 'person' END) \
             ON CONFLICT (project_id, defect_id) DO UPDATE SET kind = EXCLUDED.kind, \
               subject = EXCLUDED.subject, error_code = EXCLUDED.error_code, \
               version = EXCLUDED.version, times = EXCLUDED.times, since = EXCLUDED.since, \
               state = CASE WHEN product_defects.state NOT IN ('new', 'gone') THEN product_defects.state \
                 WHEN $10 OR product_defects.allowed THEN 'new' ELSE 'person' END",
        )
        .bind(source.organization_id)
        .bind(source.project_id)
        .bind(fault.id)
        .bind(&fault.kind)
        .bind(&fault.subject)
        .bind(&fault.error_code)
        .bind(&fault.version)
        .bind(fault.times)
        .bind(fault.since)
        .bind(fault.ours)
        .execute(&state.db)
        .await?;
    }
    let ids: Vec<Uuid> = listed.iter().map(|fault| fault.id).collect();
    sqlx::query(
        "UPDATE product_defects SET state = 'gone', reason = NULL, updated_at = now() \
         WHERE project_id = $1 AND state IN ('new', 'person') AND commit_id IS NULL \
           AND NOT (defect_id = ANY($2))",
    )
    .bind(source.project_id)
    .bind(&ids)
    .execute(&state.db)
    .await?;
    let waiting: Vec<Defect> = sqlx::query_as(&format!(
        "UPDATE product_defects SET reason = 'needs_person' \
         WHERE project_id = $1 AND state = 'person' AND reason IS NULL RETURNING {COLUMNS}"
    ))
    .bind(source.project_id)
    .fetch_all(&state.db)
    .await?;
    // One message, however many there are.
    if let Some(first) = waiting.first() {
        let body = format!(
            "{} defect(s) are of a kind Kepler does not start on by itself. Start them from the project.",
            waiting.len()
        );
        tell_owner(state, first, "needs_you", "waits for a person", &body).await;
    }
    Ok(())
}

/// The oldest defect that can start now, already marked. One at a time for each project.
async fn next(
    db: &PgPool,
    source: &Source,
    now: DateTime<Utc>,
) -> Result<Option<Defect>, sqlx::Error> {
    sqlx::query_as(&format!(
        "UPDATE product_defects SET state = 'planning', started_at = $2, taken_until = $3, \
           next_try_at = NULL, updated_at = now() \
         WHERE id = (SELECT id FROM product_defects WHERE project_id = $1 AND state = 'new' \
             AND (next_try_at IS NULL OR next_try_at <= $2) \
             ORDER BY created_at, id LIMIT 1 FOR UPDATE SKIP LOCKED) \
           AND NOT EXISTS (SELECT 1 FROM product_defects WHERE project_id = $1 \
             AND state IN ('planning', 'working')) \
           AND (SELECT count(*) FROM product_defects WHERE project_id = $1 AND started_at > $4) < $5 \
         RETURNING {COLUMNS}"
    ))
    .bind(source.project_id)
    .bind(now)
    .bind(now + Duration::minutes(LEASE_MINUTES))
    .bind(now - Duration::hours(24))
    .bind(i64::from(source.launches_per_day))
    .fetch_optional(db)
    .await
}

/// Work starts only after the product said that nobody else has the defect.
async fn take(
    state: &AppState,
    product: &Product,
    defect: Defect,
    now: DateTime<Utc>,
) -> Result<(), String> {
    let (minutes, answer) = match product.taken(defect.defect_id).await {
        Ok(()) => {
            tokio::spawn(super::repair::start(state.clone(), defect));
            return Ok(());
        }
        Err(Refused::NotOurs) => (LEASE_MINUTES, Ok(())),
        Err(Refused::Later(why)) => (TRY_AGAIN_MINUTES, Err(why)),
    };
    sqlx::query(
        "UPDATE product_defects SET state = 'new', started_at = NULL, taken_until = NULL, \
         next_try_at = $2 WHERE id = $1 AND state = 'planning'",
    )
    .bind(defect.id)
    .bind(now + Duration::minutes(minutes))
    .execute(&state.db)
    .await
    .map_err(kept)?;
    answer
}
