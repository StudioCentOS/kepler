//! The faults a product found in itself, taken from its list and repaired like any other work
//! ([decision 0046](../../../../docs/decisions/0046-a-defect-of-a-product-becomes-an-order.md)).

pub mod keep;
pub mod product;
mod repair;
mod work;

use std::path::PathBuf;

use axum::{
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    routing::{get, post, put},
    Json, Router,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use utoipa::ToSchema;
use uuid::Uuid;

pub use work::round;

use crate::{
    api::guards::ensure_project_access,
    audit::{append_audit, NewAudit},
    auth::AuthContext,
    error::ApiError,
    state::AppState,
};

const NOT_THE_OWNER: &str =
    "Only the person who set this server up can do this, from the page or the app.";

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/projects/{project_id}/defects", get(list_defects))
        .route(
            "/api/v1/projects/{project_id}/defect-source",
            put(set_defect_source),
        )
        .route(
            "/api/v1/projects/{project_id}/defects/{defect_id}/start",
            post(start_defect),
        )
}

#[derive(Debug, Serialize, sqlx::FromRow, ToSchema)]
pub struct DefectSource {
    pub address: String,
    /// The name of the variable that holds the key. The key itself is never sent.
    #[serde(rename = "keyVariable")]
    pub key_variable: String,
    /// Whether that variable is set on this server.
    #[sqlx(skip)]
    #[serde(rename = "keySet")]
    pub key_set: bool,
    pub enabled: bool,
    #[serde(rename = "launchesPerDay")]
    pub launches_per_day: i32,
    #[serde(rename = "askedAt")]
    pub asked_at: Option<DateTime<Utc>>,
    /// Why the last round did not work.
    pub problem: Option<String>,
}

#[derive(Debug, Serialize, sqlx::FromRow, ToSchema)]
pub struct DefectRecord {
    pub id: Uuid,
    pub kind: String,
    pub subject: String,
    #[serde(rename = "errorCode")]
    pub error_code: String,
    pub version: String,
    pub times: i64,
    pub since: Option<DateTime<Utc>>,
    /// `new`, `person`, `planning`, `working`, `saved`, `repaired`, `released`, `lost` or `gone`.
    pub state: String,
    /// `needs_person`, `not_in_code`, `plan_refused`, `run_failed` or `stopped`.
    pub reason: Option<String>,
    #[serde(rename = "runId")]
    pub run_id: Option<Uuid>,
    pub commit: Option<String>,
    #[serde(rename = "updatedAt")]
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct DefectList {
    pub source: Option<DefectSource>,
    pub defects: Vec<DefectRecord>,
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct DefectSourceBody {
    pub address: String,
    #[serde(rename = "keyVariable")]
    pub key_variable: String,
    pub enabled: bool,
    #[serde(rename = "launchesPerDay")]
    pub launches_per_day: Option<i32>,
}

async fn source_of(db: &PgPool, project: Uuid) -> Result<Option<DefectSource>, ApiError> {
    let source: Option<DefectSource> = sqlx::query_as(
        "SELECT address, key_variable, enabled, launches_per_day, asked_at, problem \
         FROM product_defect_sources WHERE project_id = $1",
    )
    .bind(project)
    .fetch_optional(db)
    .await
    .map_err(ApiError::internal)?;
    Ok(source.map(|source| DefectSource {
        key_set: std::env::var(&source.key_variable).is_ok_and(|key| !key.trim().is_empty()),
        ..source
    }))
}

#[utoipa::path(
    get,
    path = "/api/v1/projects/{project_id}/defects",
    tag = "defects",
    params(("project_id" = Uuid, Path, description = "Project identifier")),
    responses(
        (status = 200, description = "Where the defects come from and the newest hundred", body = DefectList),
        (status = 401, description = "Unauthorized", body = crate::error::ApiError),
        (status = 404, description = "Project not found", body = crate::error::ApiError)
    )
)]
pub async fn list_defects(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(project): Path<Uuid>,
) -> Result<Json<DefectList>, ApiError> {
    ensure_project_access(&state, &headers, project).await?;
    let defects = sqlx::query_as(
        "SELECT id, kind, subject, error_code, version, times, since, state, reason, run_id, \
           commit_id AS commit, updated_at \
         FROM product_defects WHERE project_id = $1 ORDER BY updated_at DESC, id LIMIT 100",
    )
    .bind(project)
    .fetch_all(&state.db)
    .await
    .map_err(ApiError::internal)?;
    let source = source_of(&state.db, project).await?;
    Ok(Json(DefectList { source, defects }))
}

/// The person who set the server up, from the page: what this opens starts agents without anybody.
async fn owner(
    state: &AppState,
    headers: &HeaderMap,
    project: Uuid,
) -> Result<AuthContext, ApiError> {
    let context = ensure_project_access(state, headers, project).await?;
    if crate::library::hosts(state, headers).await {
        Ok(context)
    } else {
        Err(ApiError::forbidden(NOT_THE_OWNER))
    }
}

async fn write_audit(
    state: &AppState,
    context: &AuthContext,
    action: &str,
    id: Uuid,
    details: String,
) -> Result<(), ApiError> {
    let entry = NewAudit {
        actor_user_id: Some(context.user.id),
        actor_email: context.user.email.clone(),
        actor_role: context.role.as_str().to_string(),
        action: action.to_string(),
        resource_type: "defect".to_string(),
        resource_id: Some(id.to_string()),
        outcome: "success",
        details,
    };
    append_audit(&state.db, context.organization.id, entry)
        .await
        .map_err(ApiError::internal)
}

#[utoipa::path(
    put,
    path = "/api/v1/projects/{project_id}/defect-source",
    tag = "defects",
    params(("project_id" = Uuid, Path, description = "Project identifier")),
    request_body = DefectSourceBody,
    responses(
        (status = 200, description = "The source as it is now", body = DefectSource),
        (status = 401, description = "Unauthorized", body = crate::error::ApiError),
        (status = 403, description = "Not the person who set the server up", body = crate::error::ApiError),
        (status = 404, description = "Project not found", body = crate::error::ApiError),
        (status = 422, description = "The address or the variable cannot be used", body = crate::error::ApiError)
    )
)]
pub async fn set_defect_source(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(project): Path<Uuid>,
    Json(body): Json<DefectSourceBody>,
) -> Result<Json<DefectSource>, ApiError> {
    let context = owner(&state, &headers, project).await?;
    let address = product::address(&body.address).map_err(ApiError::validation)?;
    let key_variable = product::key_variable(&body.key_variable).map_err(ApiError::validation)?;
    let launches = body.launches_per_day.unwrap_or(3);
    if !(1..=20).contains(&launches) {
        return Err(ApiError::validation("Between 1 and 20 repairs a day."));
    }
    // First the log: a source that is on and not in the log must not exist.
    let details = format!(
        "enabled={} address={address} key={key_variable}",
        body.enabled
    );
    write_audit(&state, &context, "defects:source", project, details).await?;
    sqlx::query(
        "INSERT INTO product_defect_sources \
           (project_id, organization_id, address, key_variable, enabled, launches_per_day) \
         VALUES ($1, $2, $3, $4, $5, $6) ON CONFLICT (project_id) DO UPDATE SET \
           address = EXCLUDED.address, key_variable = EXCLUDED.key_variable, \
           enabled = EXCLUDED.enabled, launches_per_day = EXCLUDED.launches_per_day, problem = NULL",
    )
    .bind(project)
    .bind(context.organization.id)
    .bind(&address)
    .bind(key_variable)
    .bind(body.enabled)
    .bind(launches)
    .execute(&state.db)
    .await
    .map_err(ApiError::internal)?;
    source_of(&state.db, project)
        .await?
        .map(Json)
        .ok_or_else(|| ApiError::not_found("Project not found"))
}

#[utoipa::path(
    post,
    path = "/api/v1/projects/{project_id}/defects/{defect_id}/start",
    tag = "defects",
    params(
        ("project_id" = Uuid, Path, description = "Project identifier"),
        ("defect_id" = Uuid, Path, description = "Defect identifier in Kepler")
    ),
    responses(
        (status = 204, description = "It starts at the next round"),
        (status = 401, description = "Unauthorized", body = crate::error::ApiError),
        (status = 403, description = "Not the person who set the server up", body = crate::error::ApiError),
        (status = 404, description = "Project not found", body = crate::error::ApiError),
        (status = 409, description = "It is at work, repaired or over", body = crate::error::ApiError)
    )
)]
pub async fn start_defect(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((project, defect)): Path<(Uuid, Uuid)>,
) -> Result<StatusCode, ApiError> {
    let context = owner(&state, &headers, project).await?;
    let moved = sqlx::query(
        "UPDATE product_defects SET state = 'new', allowed = true, reason = NULL, run_id = NULL, \
           commit_id = NULL, started_at = NULL, taken_until = NULL, owes = NULL, next_try_at = NULL, \
           updated_at = now() \
         WHERE id = $1 AND project_id = $2 AND state IN ('person', 'released', 'lost')",
    )
    .bind(defect)
    .bind(project)
    .execute(&state.db)
    .await
    .map_err(ApiError::internal)?;
    if moved.rows_affected() == 0 {
        return Err(ApiError::conflict(
            "This defect is at work, repaired or over: there is nothing to start.",
        ));
    }
    write_audit(&state, &context, "defects:start", defect, String::new()).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// The folder of the project on this machine.
async fn folder(db: &PgPool, project: Uuid) -> Result<Option<PathBuf>, sqlx::Error> {
    sqlx::query_scalar::<_, String>(
        "SELECT local_path FROM repositories WHERE project_id = $1 AND local_path IS NOT NULL \
         ORDER BY created_at DESC LIMIT 1",
    )
    .bind(project)
    .fetch_optional(db)
    .await
    .map(|path| path.map(PathBuf::from))
}

async fn tell_owner(
    state: &AppState,
    defect: &work::Defect,
    kind: &'static str,
    what: &str,
    body: &str,
) {
    let notice = crate::inbox::NewNotification {
        source: "agent",
        severity: if kind == "info" { "info" } else { "warning" },
        kind,
        title: format!("{} {}: {what}", defect.kind, defect.subject),
        body: body.to_string(),
        project_id: Some(defect.project_id),
        task_id: None,
        session_id: None,
        approval_id: None,
        workspace_id: None,
        entity_type: Some("defect".to_string()),
        entity_id: Some(defect.id.to_string()),
        assigned_user_id: None,
        mentioned_user_ids: Vec::new(),
    };
    if let Err(error) = crate::inbox::add_notification(state, defect.organization_id, notice).await
    {
        tracing::warn!(%error, defect = %defect.id, "a defect could not be told to its owner");
    }
}
