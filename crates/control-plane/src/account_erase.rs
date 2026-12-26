//! A person deletes their account (decision 0036). A workspace nobody else is in goes with it. In one that
//! goes on without them the shared work stays, and their address, id and name leave every row of it. The
//! audit log is a chain of hashes over those same fields, so it is written again and says that it was.
//!
//! Everything happens in one transaction: either nothing of the person is left, or nothing has changed.

use axum::{extract::State, http::HeaderMap, routing::delete, Json, Router};
use serde::{Deserialize, Serialize};
use sqlx::{Postgres, Transaction};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{audit, error::ApiError, state::AppState};

/// What stands where the name was. The same words are in migration 0084.
const GONE: &str = "Someone who left";

/// The account is asked for again when the person signed in longer ago than this: a computer left open is
/// not a person who wants to go. It is the same rule for a password and for Google.
const FRESH_MINUTES: i32 = 10;

/// Columns that must name somebody. They go to an account that nobody can enter and that says nothing.
const KEPT_AUTHORS: [(&str, &str); 7] = [
    ("scoped_brain_entries", "created_by"),
    ("scoped_brain_entries", "updated_by"),
    ("scoped_brain_entry_versions", "created_by"),
    ("routines", "created_by"),
    ("project_task_cards", "created_by"),
    ("project_goals", "created_by"),
    ("card_requests", "owner_id"),
];

pub fn router() -> Router<AppState> {
    Router::new().route("/api/v1/account", delete(delete_account))
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct DeleteAccountPayload {
    /// The address of the account, written by the person.
    pub email: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct DeleteAccountResponse {
    /// Workspaces deleted with the account, because nobody else was in them.
    #[serde(rename = "workspacesDeleted")]
    pub workspaces_deleted: usize,
    /// Workspaces that go on, with the shared work and without the name.
    #[serde(rename = "workspacesKept")]
    pub workspaces_kept: usize,
}

#[derive(sqlx::FromRow)]
struct Workspace {
    id: Uuid,
    name: String,
    role: String,
    others: i64,
    other_owners: i64,
    at_work: i64,
}

#[utoipa::path(
    delete,
    path = "/api/v1/account",
    tag = "account",
    request_body = DeleteAccountPayload,
    responses(
        (status = 200, description = "The account is gone", body = DeleteAccountResponse),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "An agent asked, or the person signed in too long ago", body = ApiError),
        (status = 409, description = "The only owner of a workspace with other people, or work still running", body = ApiError),
        (status = 422, description = "The address is not the one of the account", body = ApiError)
    )
)]
pub async fn delete_account(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<DeleteAccountPayload>,
) -> Result<Json<DeleteAccountResponse>, ApiError> {
    if crate::api::auth::is_agent(&headers) {
        return Err(ApiError::forbidden("Only a person deletes their account."));
    }
    let context = crate::api::auth::require_auth(&state, &headers).await?;
    let person = context.user.id;
    if payload.email.trim().to_lowercase() != context.user.email.to_lowercase() {
        return Err(ApiError::validation(
            "Write the address of this account to delete it.",
        ));
    }
    if !state
        .auth
        .signed_in_within(&headers, FRESH_MINUTES)
        .await
        .map_err(ApiError::internal)?
    {
        return Err(ApiError::forbidden(format!(
            "Sign out and in again, then delete the account within {FRESH_MINUTES} minutes."
        )));
    }

    let mut tx = state.db.begin().await.map_err(ApiError::internal)?;
    // Two owners who leave at the same moment wait for each other here, so one of them is told.
    sqlx::query(
        "SELECT o.id FROM organizations o JOIN memberships m ON m.organization_id = o.id \
         WHERE m.user_id = $1 ORDER BY o.id FOR UPDATE OF o",
    )
    .bind(person)
    .execute(&mut *tx)
    .await
    .map_err(ApiError::internal)?;
    let workspaces: Vec<Workspace> = sqlx::query_as(
        "SELECT o.id, o.name, m.role, \
           (SELECT count(*) FROM memberships x WHERE x.organization_id = o.id AND x.user_id <> $1) AS others, \
           (SELECT count(*) FROM memberships x WHERE x.organization_id = o.id AND x.user_id <> $1 \
             AND x.role = 'owner') AS other_owners, \
           (SELECT count(*) FROM runs r JOIN projects p ON p.id = r.project_id \
             WHERE p.organization_id = o.id AND r.status = 'running') AS at_work \
         FROM memberships m JOIN organizations o ON o.id = m.organization_id \
         WHERE m.user_id = $1 ORDER BY o.id",
    )
    .bind(person)
    .fetch_all(&mut *tx)
    .await
    .map_err(ApiError::internal)?;
    if let Some(reason) = workspaces.iter().find_map(refusal) {
        return Err(ApiError::conflict(reason));
    }
    let (kept, alone): (Vec<Workspace>, Vec<Workspace>) = workspaces
        .into_iter()
        .partition(|workspace| workspace.others > 0);

    if !kept.is_empty() {
        leave(&mut tx, person, &context.user.email, &kept)
            .await
            .map_err(ApiError::internal)?;
    }
    for workspace in &alone {
        // Projects first: they are the one table that does not go with its organization by itself.
        for statement in [
            "DELETE FROM projects WHERE organization_id = $1",
            "DELETE FROM organizations WHERE id = $1",
        ] {
            sqlx::query(statement)
                .bind(workspace.id)
                .execute(&mut *tx)
                .await
                .map_err(ApiError::internal)?;
        }
    }
    sqlx::query("DELETE FROM users WHERE id = $1")
        .bind(person)
        .execute(&mut *tx)
        .await
        .map_err(ApiError::internal)?;
    tx.commit().await.map_err(ApiError::internal)?;
    tracing::info!(
        deleted = alone.len(),
        kept = kept.len(),
        "an account was deleted"
    );
    Ok(Json(DeleteAccountResponse {
        workspaces_deleted: alone.len(),
        workspaces_kept: kept.len(),
    }))
}

/// Why the account cannot go yet, for one of its workspaces.
fn refusal(workspace: &Workspace) -> Option<String> {
    if workspace.others == 0 {
        return (workspace.at_work > 0).then(|| {
            format!(
                "Work is still running in {}. Stop it, then delete the account.",
                workspace.name
            )
        });
    }
    (workspace.role == "owner" && workspace.other_owners == 0).then(|| {
        format!(
            "You are the only owner of {}. Make another person an owner first.",
            workspace.name
        )
    })
}

/// Takes the person out of the workspaces that go on.
async fn leave(
    tx: &mut Transaction<'_, Postgres>,
    person: Uuid,
    email: &str,
    kept: &[Workspace],
) -> anyhow::Result<()> {
    let name: String = sqlx::query_scalar("SELECT name FROM users WHERE id = $1")
        .bind(person)
        .fetch_one(&mut **tx)
        .await?;
    // A new id: the old one may be in a copy or in a log beside the name.
    let heir: Uuid = sqlx::query_scalar(
        "INSERT INTO users (email, password_hash, name, status) \
         VALUES ('left-' || gen_random_uuid() || '@deleted.invalid', '!', $1, 'suspended') RETURNING id",
    )
    .bind(GONE)
    .fetch_one(&mut **tx)
    .await?;
    for workspace in kept {
        let chain = audit::hold_chain(tx, workspace.id).await?;
        sqlx::query("SELECT kepler_erase_person($1, $2, $3, $4, $5)")
            .bind(workspace.id)
            .bind(person)
            .bind(heir)
            .bind(email)
            .bind(&name)
            .execute(&mut **tx)
            .await?;
        audit::write_chain_again(tx, workspace.id, person, chain, GONE).await?;
    }
    // A personal request is nobody else's: it goes with the person.
    sqlx::query(
        "DELETE FROM project_task_cards WHERE id IN \
         (SELECT card_id FROM card_requests WHERE owner_id = $1 AND personal)",
    )
    .bind(person)
    .execute(&mut **tx)
    .await?;
    sqlx::query("UPDATE card_requests SET closed_by = $2 WHERE owner_id = $1 AND closed_by = $3")
        .bind(person)
        .bind(GONE)
        .bind(&name)
        .execute(&mut **tx)
        .await?;
    for (table, column) in KEPT_AUTHORS {
        sqlx::query(&format!(
            "UPDATE {table} SET {column} = $2 WHERE {column} = $1"
        ))
        .bind(person)
        .bind(heir)
        .execute(&mut **tx)
        .await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn workspace(role: &str, others: i64, other_owners: i64, at_work: i64) -> Workspace {
        Workspace {
            id: Uuid::nil(),
            name: "Studio".into(),
            role: role.into(),
            others,
            other_owners,
            at_work,
        }
    }

    #[test]
    fn the_only_owner_of_a_shared_workspace_stays_until_there_is_another() {
        let told = refusal(&workspace("owner", 1, 0, 0)).expect("refused");
        assert!(told.contains("only owner of Studio"), "{told}");
        assert_eq!(refusal(&workspace("owner", 2, 1, 0)), None);
        assert_eq!(refusal(&workspace("member", 1, 1, 3)), None);
    }

    #[test]
    fn a_workspace_of_one_waits_for_its_work_to_stop() {
        assert_eq!(refusal(&workspace("owner", 0, 0, 0)), None);
        let told = refusal(&workspace("owner", 0, 0, 1)).expect("refused");
        assert!(told.contains("still running"), "{told}");
    }
}
