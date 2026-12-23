//! Tamper-evident audit log (R7): hash-chained entries per organization.
//! The canonical hash input matches Node's `computeAuditHash` byte for byte
//! (same field order, `undefined` fields omitted), so a chain written here
//! verifies with the same rules Node used. `append_audit` is the producer every
//! family shares; failures to append never fail the caller's operation — they
//! are logged, because an audit outage must not take the product down with it.

use axum::{
    extract::State,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::get,
    Json, Router,
};
use chrono::{DateTime, Utc};
use serde::Serialize;
use sha2::{Digest, Sha256};
use sqlx::{Postgres, Transaction};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{
    api::auth::node_error, brain::plan_engine::redact_secrets, error::ApiError, state::AppState,
};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/audit-logs", get(list_audit_logs))
        .route("/api/v1/audit-logs/verify", get(verify_audit_chain))
}

#[derive(Debug, Clone)]
pub struct NewAudit {
    pub actor_user_id: Option<Uuid>,
    pub actor_email: String,
    pub actor_role: String,
    pub action: String,
    pub resource_type: String,
    pub resource_id: Option<String>,
    pub outcome: &'static str,
    pub details: String,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct AuditEventRecord {
    pub id: String,
    pub timestamp: DateTime<Utc>,
    #[serde(rename = "actorUserId", skip_serializing_if = "Option::is_none")]
    pub actor_user_id: Option<Uuid>,
    #[serde(rename = "actorEmail")]
    pub actor_email: String,
    #[serde(rename = "actorRole")]
    pub actor_role: String,
    pub action: String,
    #[serde(rename = "resourceType")]
    pub resource_type: String,
    #[serde(rename = "resourceId", skip_serializing_if = "Option::is_none")]
    pub resource_id: Option<String>,
    pub outcome: String,
    pub details: String,
    #[serde(rename = "prevHash")]
    pub prev_hash: String,
    #[serde(rename = "entryHash")]
    pub entry_hash: String,
}

#[derive(sqlx::FromRow)]
struct AuditRow {
    id: String,
    actor_user_id: Option<Uuid>,
    actor_email: String,
    actor_role: String,
    action: String,
    resource_type: String,
    resource_id: Option<String>,
    outcome: String,
    details: String,
    prev_hash: String,
    entry_hash: String,
    created_at: DateTime<Utc>,
}

const AUDIT_COLUMNS: &str = "id, actor_user_id, actor_email, actor_role, action, \
    resource_type, resource_id, outcome, details, prev_hash, entry_hash, created_at";

impl From<AuditRow> for AuditEventRecord {
    fn from(row: AuditRow) -> Self {
        AuditEventRecord {
            id: row.id,
            timestamp: row.created_at,
            actor_user_id: row.actor_user_id,
            actor_email: row.actor_email,
            actor_role: row.actor_role,
            action: row.action,
            resource_type: row.resource_type,
            resource_id: row.resource_id,
            outcome: row.outcome,
            details: row.details,
            prev_hash: row.prev_hash,
            entry_hash: row.entry_hash,
        }
    }
}

fn json_string(value: &str) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| "\"\"".to_string())
}

/// The canonical hash input: field order and omission rules mirror Node's
/// `JSON.stringify` over the entry object (undefined fields dropped).
#[allow(clippy::too_many_arguments)]
fn compute_audit_hash(
    id: &str,
    timestamp: &str,
    actor_user_id: &str,
    actor_email: &str,
    actor_role: &str,
    action: &str,
    resource_type: &str,
    resource_id: Option<&str>,
    outcome: &str,
    details: &str,
    prev_hash: &str,
) -> String {
    let mut canonical = String::new();
    let mut push = |key: &str, value: &str, first: bool| {
        if !first {
            canonical.push(',');
        }
        canonical.push_str(&format!("\"{}\":{}", key, json_string(value)));
    };
    push("id", id, true);
    push("timestamp", timestamp, false);
    push("actorUserId", actor_user_id, false);
    push("actorEmail", actor_email, false);
    push("actorRole", actor_role, false);
    push("action", action, false);
    push("resourceType", resource_type, false);
    if let Some(resource_id) = resource_id {
        push("resourceId", resource_id, false);
    }
    push("outcome", outcome, false);
    push("details", details, false);
    push("prevHash", prev_hash, false);
    let wrapped = format!("{{{canonical}}}");
    let mut hasher = Sha256::new();
    hasher.update(wrapped.as_bytes());
    format!("{:x}", hasher.finalize())
}

fn format_timestamp(at: DateTime<Utc>) -> String {
    at.format("%Y-%m-%dT%H:%M:%S.%3fZ").to_string()
}

/// Appends one chained entry. Serialized per organization with an advisory
/// lock so concurrent writers cannot fork the chain.
pub(crate) async fn append_audit(
    pool: &sqlx::PgPool,
    organization_id: Uuid,
    entry: NewAudit,
) -> anyhow::Result<()> {
    // The table refuses any other word, and a best-effort write would lose the entry without a sound.
    debug_assert!(
        ["success", "denied", "error"].contains(&entry.outcome),
        "{} is not an outcome",
        entry.outcome
    );
    let mut tx = pool.begin().await?;
    append_in(&mut tx, organization_id, entry).await?;
    tx.commit().await?;
    Ok(())
}

/// Nobody else writes in the log of this organization until the transaction ends.
async fn lock_chain(
    tx: &mut Transaction<'_, Postgres>,
    organization_id: Uuid,
) -> Result<(), sqlx::Error> {
    sqlx::query("SELECT pg_advisory_xact_lock(hashtext($1))")
        .bind(format!("audit:{organization_id}"))
        .execute(&mut **tx)
        .await?;
    Ok(())
}

async fn append_in(
    tx: &mut Transaction<'_, Postgres>,
    organization_id: Uuid,
    entry: NewAudit,
) -> anyhow::Result<()> {
    lock_chain(tx, organization_id).await?;
    let prev_hash: Option<String> = sqlx::query_scalar(
        "SELECT entry_hash FROM audit_events WHERE organization_id = $1 ORDER BY seq DESC LIMIT 1",
    )
    .bind(organization_id)
    .fetch_optional(&mut **tx)
    .await?;
    let prev_hash = prev_hash.unwrap_or_else(|| "GENESIS".to_string());
    let now = Utc::now();
    let id = format!(
        "aud-{}",
        Uuid::new_v4()
            .simple()
            .to_string()
            .chars()
            .take(10)
            .collect::<String>()
    );
    let details = redact_secrets(&entry.details);
    let actor_user_id_text = entry
        .actor_user_id
        .map(|id| id.to_string())
        .unwrap_or_default();
    let entry_hash = compute_audit_hash(
        &id,
        &format_timestamp(now),
        &actor_user_id_text,
        &entry.actor_email,
        &entry.actor_role,
        &entry.action,
        &entry.resource_type,
        entry.resource_id.as_deref(),
        entry.outcome,
        &details,
        &prev_hash,
    );
    sqlx::query(
        "INSERT INTO audit_events \
            (id, organization_id, actor_user_id, actor_email, actor_role, action, \
             resource_type, resource_id, outcome, details, prev_hash, entry_hash, created_at) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13)",
    )
    .bind(&id)
    .bind(organization_id)
    .bind(entry.actor_user_id)
    .bind(&entry.actor_email)
    .bind(&entry.actor_role)
    .bind(&entry.action)
    .bind(&entry.resource_type)
    .bind(entry.resource_id.as_deref())
    .bind(entry.outcome)
    .bind(&details)
    .bind(&prev_hash)
    .bind(&entry_hash)
    .bind(now)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// The whole log of one organization, oldest first.
async fn chain_of(
    tx: &mut Transaction<'_, Postgres>,
    organization_id: Uuid,
) -> Result<Vec<AuditRow>, sqlx::Error> {
    sqlx::query_as(&format!(
        "SELECT {AUDIT_COLUMNS} FROM audit_events WHERE organization_id = $1 ORDER BY seq ASC"
    ))
    .bind(organization_id)
    .fetch_all(&mut **tx)
    .await
}

fn hash_of(row: &AuditRow, prev_hash: &str) -> String {
    compute_audit_hash(
        &row.id,
        &format_timestamp(row.created_at),
        &row.actor_user_id
            .map(|id| id.to_string())
            .unwrap_or_default(),
        &row.actor_email,
        &row.actor_role,
        &row.action,
        &row.resource_type,
        row.resource_id.as_deref(),
        &row.outcome,
        &row.details,
        prev_hash,
    )
}

/// The first entry that does not follow from the one before it.
fn first_broken(rows: &[AuditRow]) -> Option<String> {
    let mut previous = "GENESIS";
    for row in rows {
        if row.prev_hash != previous || hash_of(row, previous) != row.entry_hash {
            return Some(row.id.clone());
        }
        previous = &row.entry_hash;
    }
    None
}

/// Closes the log to other writers and says where it was already broken, if it was. A chain written again
/// is whole by construction, and that must not hide what somebody did to it before.
pub(crate) async fn hold_chain(
    tx: &mut Transaction<'_, Postgres>,
    organization_id: Uuid,
) -> anyhow::Result<Option<String>> {
    lock_chain(tx, organization_id).await?;
    Ok(first_broken(&chain_of(tx, organization_id).await?))
}

/// Takes a person who left off the log, computes the chain again and adds an entry that says so.
pub(crate) async fn write_chain_again(
    tx: &mut Transaction<'_, Postgres>,
    organization_id: Uuid,
    person: Uuid,
    broken_before: Option<String>,
    called: &str,
) -> anyhow::Result<()> {
    sqlx::query(
        "UPDATE audit_events SET actor_user_id = NULL WHERE organization_id = $1 AND actor_user_id = $2",
    )
    .bind(organization_id)
    .bind(person)
    .execute(&mut **tx)
    .await?;
    let (mut ids, mut before, mut hashes) = (Vec::new(), Vec::new(), Vec::new());
    let mut previous = "GENESIS".to_string();
    for row in chain_of(tx, organization_id).await? {
        let hash = hash_of(&row, &previous);
        ids.push(row.id);
        before.push(std::mem::replace(&mut previous, hash.clone()));
        hashes.push(hash);
    }
    sqlx::query(
        "UPDATE audit_events a SET prev_hash = n.prev_hash, entry_hash = n.entry_hash \
         FROM unnest($2::text[], $3::text[], $4::text[]) AS n(id, prev_hash, entry_hash) \
         WHERE a.organization_id = $1 AND a.id = n.id",
    )
    .bind(organization_id)
    .bind(&ids)
    .bind(&before)
    .bind(&hashes)
    .execute(&mut **tx)
    .await?;
    let state = match broken_before {
        Some(id) => format!("It was already broken at {id}."),
        None => "It was whole.".to_string(),
    };
    append_in(
        tx,
        organization_id,
        NewAudit {
            actor_user_id: None,
            actor_email: called.to_string(),
            actor_role: String::new(),
            action: "account:delete".into(),
            resource_type: "account".into(),
            resource_id: None,
            outcome: "success",
            details: format!(
                "A person left and their name was taken off this log, so its chain was computed again. {state}"
            ),
        },
    )
    .await
}

/// Fire-and-forget append for call sites that must not fail on audit errors.
pub(crate) async fn audit_best_effort(pool: &sqlx::PgPool, organization_id: Uuid, entry: NewAudit) {
    if let Err(error) = append_audit(pool, organization_id, entry).await {
        tracing::warn!(%error, "failed to append audit entry");
    }
}

async fn require_audit_reader(
    state: &AppState,
    headers: &HeaderMap,
) -> Result<crate::auth::AuthContext, Response> {
    let context = crate::api::auth::require_auth(state, headers)
        .await
        .map_err(|_| node_error(StatusCode::UNAUTHORIZED, "Authentication required"))?;
    if !context.role.can_manage_members() {
        return Err(node_error(
            StatusCode::FORBIDDEN,
            "Insufficient role permissions (audit:read required)",
        ));
    }
    Ok(context)
}

#[derive(Debug, Serialize, ToSchema)]
pub struct AuditListResponse {
    #[serde(rename = "auditLogs")]
    pub audit_logs: Vec<AuditEventRecord>,
}

#[utoipa::path(
    get,
    path = "/api/v1/audit-logs",
    tag = "brain",
    responses(
        (status = 200, description = "Audit entries, newest first", body = AuditListResponse),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn list_audit_logs(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let context = match require_audit_reader(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    let rows = sqlx::query_as::<_, AuditRow>(&format!(
        "SELECT {AUDIT_COLUMNS} FROM audit_events WHERE organization_id = $1 \
         ORDER BY seq DESC LIMIT 2000"
    ))
    .bind(context.organization.id)
    .fetch_all(&state.db)
    .await;
    match rows {
        Ok(rows) => Json(AuditListResponse {
            audit_logs: rows.into_iter().map(AuditEventRecord::from).collect(),
        })
        .into_response(),
        Err(error) => ApiError::internal(error).into_response(),
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct AuditVerifyResponse {
    pub valid: bool,
    #[serde(rename = "totalEvents")]
    pub total_events: i64,
    #[serde(rename = "brokenAtId", skip_serializing_if = "Option::is_none")]
    pub broken_at_id: Option<String>,
}

#[utoipa::path(
    get,
    path = "/api/v1/audit-logs/verify",
    tag = "brain",
    responses(
        (status = 200, description = "Chain verification result", body = AuditVerifyResponse),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn verify_audit_chain(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let context = match require_audit_reader(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    let org = context.organization.id;
    let total: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM audit_events WHERE organization_id = $1")
            .bind(org)
            .fetch_one(&state.db)
            .await
            .unwrap_or(0);
    let rows = sqlx::query_as::<_, AuditRow>(&format!(
        "SELECT {AUDIT_COLUMNS} FROM audit_events WHERE organization_id = $1 \
         ORDER BY seq ASC LIMIT 2000"
    ))
    .bind(org)
    .fetch_all(&state.db)
    .await;
    let rows = match rows {
        Ok(rows) => rows,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    // Node verifies its in-memory newest-2000 window; we verify the oldest
    // 2000 rows, which is the same window when the log fits, and a prefix of
    // the chain otherwise (GENESIS rule only applies below the cap).
    let mut previous_hash: Option<String> = None;
    for (index, row) in rows.iter().enumerate() {
        let broken = if index == 0 {
            total < 2000 && row.prev_hash != "GENESIS"
        } else {
            previous_hash.as_deref() != Some(row.prev_hash.as_str())
        };
        if broken {
            return Json(AuditVerifyResponse {
                valid: false,
                total_events: total,
                broken_at_id: Some(row.id.clone()),
            })
            .into_response();
        }
        let expected = hash_of(row, &row.prev_hash);
        if expected != row.entry_hash {
            return Json(AuditVerifyResponse {
                valid: false,
                total_events: total,
                broken_at_id: Some(row.id.clone()),
            })
            .into_response();
        }
        previous_hash = Some(row.entry_hash.clone());
    }
    Json(AuditVerifyResponse {
        valid: true,
        total_events: total,
        broken_at_id: None,
    })
    .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash_input_matches_canonical_shape() {
        let hash = compute_audit_hash(
            "aud-abc",
            "2026-12-15T00:00:00.000Z",
            "user-1",
            "a@example.com",
            "owner",
            "vertical:create",
            "vertical",
            Some("v13-x"),
            "success",
            "details",
            "GENESIS",
        );
        assert_eq!(hash.len(), 64);
        // resource_id omission changes the hash (field dropped, Node parity).
        let without = compute_audit_hash(
            "aud-abc",
            "2026-12-15T00:00:00.000Z",
            "user-1",
            "a@example.com",
            "owner",
            "vertical:create",
            "vertical",
            None,
            "success",
            "details",
            "GENESIS",
        );
        assert_ne!(hash, without);
        // Stable for identical inputs.
        let again = compute_audit_hash(
            "aud-abc",
            "2026-12-15T00:00:00.000Z",
            "user-1",
            "a@example.com",
            "owner",
            "vertical:create",
            "vertical",
            Some("v13-x"),
            "success",
            "details",
            "GENESIS",
        );
        assert_eq!(hash, again);
    }
}
