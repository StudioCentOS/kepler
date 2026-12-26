//! Where a repair goes. Never on the working branch: its commit is pushed beside it, under a name of its
//! own, and enters the branch by the road the product already has.

use std::path::Path;

use sqlx::PgPool;
use uuid::Uuid;

use super::{
    tell_owner,
    work::{release, Defect, COLUMNS},
};
use crate::{orchestrator::safekeeping, state::AppState, work_branch};

/// The defect this run repairs, also when another run took its place.
pub async fn of_run(db: &PgPool, run: Uuid) -> Result<Option<Uuid>, sqlx::Error> {
    sqlx::query_scalar("SELECT defect_id FROM product_defect_runs WHERE run_id = $1")
        .bind(run)
        .fetch_optional(db)
        .await
}

/// Written before the first worker starts, so work that ends is never taken for ordinary work. `false`
/// when the defect is no longer waiting for this plan.
pub async fn link(db: &PgPool, defect: Uuid, run: Uuid) -> Result<bool, sqlx::Error> {
    let mut tx = db.begin().await?;
    sqlx::query("INSERT INTO product_defect_runs (run_id, defect_id) VALUES ($1, $2)")
        .bind(run)
        .bind(defect)
        .execute(&mut *tx)
        .await?;
    let moved = sqlx::query(
        "UPDATE product_defects SET state = 'working', run_id = $2, updated_at = now() \
         WHERE id = $1 AND state = 'planning'",
    )
    .bind(defect)
    .bind(run)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(moved.rows_affected() == 1)
}

/// Puts accepted work aside. `whole` is false when an order was refused or a check did not compile it:
/// then nothing is pushed, because half a repair is not one.
pub async fn keep(
    state: &AppState,
    id: Uuid,
    run: Uuid,
    project: &Path,
    copy: &Path,
    whole: bool,
) -> Result<String, String> {
    if !whole {
        release(state, id, Some(run), "run_failed", "").await;
        return Err("Only a part of the repair was accepted.".to_string());
    }
    let put = put_aside(state, id, run, project, copy).await;
    let (commit, reference, files) = match put {
        Ok(put) => put,
        Err(why) => {
            // The work is good and is still in its copy: a person can push it from there.
            let words = format!("{why} The work is in {}.", copy.display());
            release(state, id, Some(run), "stopped", &words).await;
            return Err(why);
        }
    };
    let guarded = files.iter().find(|file| is_guarded(file));
    let (next, reason, owes) = match guarded {
        Some(_) => ("person", Some("needs_person"), Some("released_back")),
        None => ("saved", None, None),
    };
    // Work of an older run, or of a defect somebody else has by now, is kept and changes nothing here.
    let moved: Result<Option<Defect>, _> = sqlx::query_as(&format!(
        "UPDATE product_defects SET commit_id = $3, state = $4, reason = $5, owes = $6, \
           next_try_at = NULL, updated_at = now() \
         WHERE id = $1 AND run_id = $2 AND state = 'working' RETURNING {COLUMNS}"
    ))
    .bind(id)
    .bind(run)
    .bind(&commit)
    .bind(next)
    .bind(reason)
    .bind(owes)
    .fetch_optional(&state.db)
    .await;
    match moved {
        Ok(Some(defect)) => {
            let (kind, what, body) = match guarded {
                Some(file) => (
                    "needs_you",
                    "repair to read",
                    format!("It changes {file}, which Kepler does not deliver without a person. It is on {reference}."),
                ),
                None => (
                    "info",
                    "repair written",
                    format!("It passed its check and its review. It is on {reference} and waits to enter the working branch."),
                ),
            };
            tell_owner(state, &defect, kind, what, &body).await;
            Ok(reference)
        }
        Ok(None) => Ok(reference),
        Err(error) => {
            tracing::error!(%error, %id, "a repair could not be written down");
            Err(format!(
                "The repair is on {reference}, and Kepler could not write it down."
            ))
        }
    }
}

async fn put_aside(
    state: &AppState,
    id: Uuid,
    run: Uuid,
    root: &Path,
    copy: &Path,
) -> Result<(String, String, Vec<String>), String> {
    let (project, name): (Uuid, Uuid) =
        sqlx::query_as("SELECT project_id, defect_id FROM product_defects WHERE id = $1")
            .bind(id)
            .fetch_one(&state.db)
            .await
            .map_err(|_| "The defect of this repair could not be read.".to_string())?;
    let chosen = work_branch::chosen(&state.db, project).await?;
    let working = chosen.as_deref().unwrap_or(work_branch::DEFAULT);
    let again = format!("-{}", &run.simple().to_string()[..8]);
    safekeeping::put_aside(
        root,
        copy,
        working,
        &format!("refs/salvataggio/kepler-{name}"),
        &again,
    )
    .await
}

/// Words that make a path wait for a person: the gate, the queue, permissions, approvals, money,
/// migrations and keys. Too many paths rather than too few.
const GUARDED: [&str; 37] = [
    "migrat",
    "schema",
    "gate",
    "cancello",
    "queue",
    "coda",
    "permission",
    "permess",
    "capabilit",
    "role",
    "polic",
    "auth",
    "login",
    "session",
    "oauth",
    "approv",
    "money",
    "payment",
    "pagament",
    "invoice",
    "fattur",
    "billing",
    "stripe",
    "price",
    "prezz",
    "secret",
    "segret",
    "key",
    "token",
    "credential",
    "crypt",
    "circleci",
    "github",
    "workflow",
    "release",
    "rilasc",
    "deploy",
];

pub(super) fn is_guarded(path: &str) -> bool {
    let path = path.to_ascii_lowercase();
    path.ends_with(".sql")
        || path.ends_with(".sh")
        || path.contains(".env")
        || path
            .split(|ch: char| !ch.is_ascii_alphanumeric())
            .any(|word| {
                matches!(word, "ci" | "rls") || GUARDED.iter().any(|guarded| word.contains(guarded))
            })
}

#[cfg(test)]
mod tests {
    use super::is_guarded;

    #[test]
    fn what_can_open_or_spend_waits_for_a_person() {
        for path in [
            "migrations/0900_x.sql",
            "scripts/coda.sh",
            "crates/web/src/api/approvals.rs",
            "crates/store/src/apikeys.rs",
            "crates/auth/src/lib.rs",
            "src/billing/total.ts",
            ".circleci/config.yml",
            ".github/CODEOWNERS",
            "crates/money/src/lib.rs",
            "deploy/unit.service",
            ".env.example",
        ] {
            assert!(is_guarded(path), "{path}");
        }
    }

    #[test]
    fn ordinary_code_does_not_wait() {
        for path in [
            "crates/mail/src/reader.rs",
            "src/pages/calendar.tsx",
            "crates/social/src/circle.rs",
            "docs/README.md",
        ] {
            assert!(!is_guarded(path), "{path}");
        }
    }
}
