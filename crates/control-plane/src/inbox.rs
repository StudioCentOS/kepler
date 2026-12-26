//! Team inbox and incident log (R4a): notifications produced server-side and the incident
//! register the Command Center renders. Shapes mirror the Node store's `TeamNotification`
//! and `Incident` types exactly. What belongs to a project is for the people who may open it; the
//! rest is for the whole organization.

use axum::{
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, patch, post},
    Json, Router,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{
    api::{auth::node_error, guards},
    error::ApiError,
    state::AppState,
};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/notifications", get(list_notifications))
        .route(
            "/api/v1/notifications/mark-all-read",
            post(mark_all_notifications_read),
        )
        .route(
            "/api/v1/notifications/{notification_id}",
            patch(patch_notification),
        )
        .route(
            "/api/v1/incidents",
            get(list_incidents).post(create_incident),
        )
        .route("/api/v1/incidents/{incident_id}", patch(patch_incident))
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct NotificationRecord {
    pub id: Uuid,
    pub source: String,
    pub severity: String,
    /// Typed attention state: `needs_you`, `finished`, `failed` or `info`.
    pub kind: String,
    pub title: String,
    pub body: String,
    #[serde(rename = "projectId")]
    pub project_id: Option<Uuid>,
    #[serde(rename = "taskId")]
    pub task_id: Option<Uuid>,
    #[serde(rename = "sessionId")]
    pub session_id: Option<String>,
    #[serde(rename = "approvalId")]
    pub approval_id: Option<Uuid>,
    #[serde(rename = "workspaceId")]
    pub workspace_id: Option<String>,
    #[serde(rename = "entityType", skip_serializing_if = "Option::is_none")]
    pub entity_type: Option<String>,
    #[serde(rename = "entityId", skip_serializing_if = "Option::is_none")]
    pub entity_id: Option<String>,
    #[serde(rename = "assignedUserId", skip_serializing_if = "Option::is_none")]
    pub assigned_user_id: Option<Uuid>,
    #[serde(rename = "mentionedUserIds")]
    pub mentioned_user_ids: Vec<Uuid>,
    pub read: bool,
    pub archived: bool,
    pub muted: bool,
    #[serde(rename = "acknowledgedAt")]
    pub acknowledged_at: Option<DateTime<Utc>>,
    #[serde(rename = "createdAt")]
    pub created_at: DateTime<Utc>,
}

#[derive(sqlx::FromRow)]
struct NotificationRow {
    id: Uuid,
    source: String,
    severity: String,
    kind: String,
    title: String,
    body: String,
    project_id: Option<Uuid>,
    task_id: Option<Uuid>,
    session_id: Option<String>,
    approval_id: Option<Uuid>,
    workspace_id: Option<String>,
    entity_type: Option<String>,
    entity_id: Option<String>,
    assigned_user_id: Option<Uuid>,
    mentioned_user_ids: Vec<Uuid>,
    read: bool,
    archived: bool,
    muted: bool,
    acknowledged_at: Option<DateTime<Utc>>,
    created_at: DateTime<Utc>,
}

const NOTIFICATION_COLUMNS: &str = "id, source, severity, kind, title, body, project_id, \
    task_id, session_id, approval_id, workspace_id, entity_type, entity_id, assigned_user_id, \
    mentioned_user_ids, read, archived, muted, acknowledged_at, created_at";

pub const NOTIFICATION_KINDS: [&str; 4] = ["needs_you", "finished", "failed", "info"];

/// True when a notification carries one of the typed attention states.
pub fn notification_kind_is_valid(kind: &str) -> bool {
    NOTIFICATION_KINDS.contains(&kind)
}

impl From<NotificationRow> for NotificationRecord {
    fn from(row: NotificationRow) -> Self {
        NotificationRecord {
            id: row.id,
            source: row.source,
            severity: row.severity,
            kind: row.kind,
            title: row.title,
            body: row.body,
            project_id: row.project_id,
            task_id: row.task_id,
            session_id: row.session_id,
            approval_id: row.approval_id,
            workspace_id: row.workspace_id,
            entity_type: row.entity_type,
            entity_id: row.entity_id,
            assigned_user_id: row.assigned_user_id,
            mentioned_user_ids: row.mentioned_user_ids,
            read: row.read,
            archived: row.archived,
            muted: row.muted,
            acknowledged_at: row.acknowledged_at,
            created_at: row.created_at,
        }
    }
}

pub struct NewNotification {
    pub source: &'static str,
    pub severity: &'static str,
    pub kind: &'static str,
    pub title: String,
    pub body: String,
    pub project_id: Option<Uuid>,
    pub task_id: Option<Uuid>,
    pub session_id: Option<String>,
    pub approval_id: Option<Uuid>,
    pub workspace_id: Option<String>,
    pub entity_type: Option<String>,
    pub entity_id: Option<String>,
    pub assigned_user_id: Option<Uuid>,
    pub mentioned_user_ids: Vec<Uuid>,
}

/// The internal producer every family shares (Node's `store.addNotification`): insert one
/// inbox row and trim the organization back to the newest 500, as Node capped its list.
pub(crate) async fn add_notification(
    state: &AppState,
    organization_id: Uuid,
    input: NewNotification,
) -> anyhow::Result<NotificationRecord> {
    if !notification_kind_is_valid(input.kind) {
        anyhow::bail!("invalid notification kind: {}", input.kind);
    }
    let row = sqlx::query_as::<_, NotificationRow>(&format!(
        r#"
        INSERT INTO notifications
            (organization_id, source, severity, kind, title, body, project_id, task_id,
             session_id, approval_id, workspace_id, entity_type, entity_id, assigned_user_id,
             mentioned_user_ids)
        VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15)
        RETURNING {NOTIFICATION_COLUMNS}
        "#
    ))
    .bind(organization_id)
    .bind(input.source)
    .bind(input.severity)
    .bind(input.kind)
    .bind(&input.title)
    .bind(&input.body)
    .bind(input.project_id)
    .bind(input.task_id)
    .bind(input.session_id)
    .bind(input.approval_id)
    .bind(input.workspace_id)
    .bind(input.entity_type)
    .bind(input.entity_id)
    .bind(input.assigned_user_id)
    .bind(&input.mentioned_user_ids)
    .fetch_one(&state.db)
    .await?;
    sqlx::query(
        r#"
        DELETE FROM notifications
        WHERE organization_id = $1
          AND id NOT IN (
              SELECT id FROM notifications
              WHERE organization_id = $1
              ORDER BY created_at DESC
              LIMIT 500
          )
        "#,
    )
    .bind(organization_id)
    .execute(&state.db)
    .await?;
    let record = NotificationRecord::from(row);
    // The generic reload signal Node's store publishes on any state change: the
    // client debounces it into a refresh, which is how a new inbox row reaches
    // an open panel. Scoped to this organization by the bus.
    state.realtime.publish_to(
        organization_id,
        "workspace:updated",
        Some(record.source.clone()),
        Some(json!({
            "notificationId": record.id,
            "source": record.source,
            "severity": record.severity,
            "kind": record.kind,
            "projectId": record.project_id,
            "taskId": record.task_id,
            "sessionId": record.session_id,
            "approvalId": record.approval_id,
            "workspaceId": record.workspace_id,
            "entityType": record.entity_type,
            "entityId": record.entity_id,
        })),
    );
    crate::push::enqueue_for_notification(
        state,
        organization_id,
        &record.kind,
        record.entity_type.as_deref(),
        record.id,
    );
    Ok(record)
}

#[derive(Debug, Serialize, ToSchema)]
pub struct NotificationListResponse {
    pub notifications: Vec<NotificationRecord>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct NotificationResponse {
    pub notification: NotificationRecord,
}

#[utoipa::path(
    get,
    path = "/api/v1/notifications",
    tag = "notifications",
    responses(
        (status = 200, description = "Organization notifications, newest first", body = NotificationListResponse),
        (status = 401, description = "Unauthorized", body = ApiError)
    )
)]
pub async fn list_notifications(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<NotificationListResponse>, ApiError> {
    let context = crate::api::auth::require_auth(&state, &headers).await?;
    let visible = crate::api::guards::visible_projects(&state, &context).await?;
    let rows = sqlx::query_as::<_, NotificationRow>(&format!(
        r#"
        SELECT {NOTIFICATION_COLUMNS}
        FROM notifications
        WHERE organization_id = $1 AND ($2::uuid[] IS NULL OR project_id IS NULL OR project_id = ANY($2))
        ORDER BY created_at DESC
        LIMIT 500
        "#
    ))
    .bind(context.organization.id)
    .bind(visible.ids())
    .fetch_all(&state.db)
    .await
    .map_err(ApiError::internal)?;
    Ok(Json(NotificationListResponse {
        notifications: rows.into_iter().map(NotificationRecord::from).collect(),
    }))
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct PatchNotificationPayload {
    #[serde(default)]
    pub read: Option<bool>,
    #[serde(default)]
    pub archived: Option<bool>,
    #[serde(default)]
    pub muted: Option<bool>,
    /// `true` stamps `acknowledged_at` once; `false` clears it.
    #[serde(default)]
    pub acknowledged: Option<bool>,
    #[serde(default, rename = "acknowledgedAt", alias = "acknowledged_at")]
    pub acknowledged_at: Option<DateTime<Utc>>,
}

#[utoipa::path(
    patch,
    path = "/api/v1/notifications/{notification_id}",
    tag = "notifications",
    params(("notification_id" = Uuid, Path, description = "Notification identifier")),
    request_body = PatchNotificationPayload,
    responses(
        (status = 200, description = "Notification updated", body = NotificationResponse),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 404, description = "Notification not found", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn patch_notification(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(notification_id): Path<Uuid>,
    Json(payload): Json<PatchNotificationPayload>,
) -> Response {
    let context = match crate::api::auth::require_auth(&state, &headers).await {
        Ok(context) => context,
        Err(error) => return error.into_response(),
    };
    let visible = match crate::api::guards::visible_projects(&state, &context).await {
        Ok(visible) => visible,
        Err(error) => return error.into_response(),
    };
    let updated = sqlx::query_as::<_, NotificationRow>(&format!(
        r#"
        UPDATE notifications
        SET read = COALESCE($3, read),
            archived = COALESCE($4, archived),
            muted = COALESCE($5, muted),
            acknowledged_at = CASE
                WHEN $6::bool IS TRUE THEN COALESCE(acknowledged_at, now())
                WHEN $6::bool IS FALSE THEN NULL
                WHEN $7::timestamptz IS NOT NULL THEN $7
                ELSE acknowledged_at
            END
        WHERE id = $1 AND organization_id = $2 AND ($8::uuid[] IS NULL OR project_id IS NULL OR project_id = ANY($8))
        RETURNING {NOTIFICATION_COLUMNS}
        "#
    ))
    .bind(notification_id)
    .bind(context.organization.id)
    .bind(payload.read)
    .bind(payload.archived)
    .bind(payload.muted)
    .bind(payload.acknowledged)
    .bind(payload.acknowledged_at)
    .bind(visible.ids())
    .fetch_optional(&state.db)
    .await;
    match updated {
        Ok(Some(row)) => Json(NotificationResponse {
            notification: NotificationRecord::from(row),
        })
        .into_response(),
        Ok(None) => node_error(StatusCode::NOT_FOUND, "Notification not found"),
        Err(error) => ApiError::internal(error).into_response(),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/notifications/mark-all-read",
    tag = "notifications",
    responses(
        (status = 200, description = "All notifications marked read", body = crate::api::auth::OkResponse),
        (status = 401, description = "Unauthorized", body = ApiError)
    )
)]
pub async fn mark_all_notifications_read(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Response {
    let context = match crate::api::auth::require_auth(&state, &headers).await {
        Ok(context) => context,
        Err(error) => return error.into_response(),
    };
    let visible = match crate::api::guards::visible_projects(&state, &context).await {
        Ok(visible) => visible,
        Err(error) => return error.into_response(),
    };
    match sqlx::query(
        "UPDATE notifications SET read = true WHERE organization_id = $1 AND NOT read \
         AND ($2::uuid[] IS NULL OR project_id IS NULL OR project_id = ANY($2))",
    )
    .bind(context.organization.id)
    .bind(visible.ids())
    .execute(&state.db)
    .await
    {
        Ok(_) => Json(crate::api::auth::OkResponse { ok: true }).into_response(),
        Err(error) => ApiError::internal(error).into_response(),
    }
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct IncidentRecord {
    pub id: Uuid,
    pub title: String,
    pub severity: String,
    pub status: String,
    #[serde(rename = "projectId", skip_serializing_if = "Option::is_none")]
    pub project_id: Option<Uuid>,
    #[serde(rename = "repositoryId", skip_serializing_if = "Option::is_none")]
    pub repository_id: Option<Uuid>,
    #[serde(rename = "commanderUserId", skip_serializing_if = "Option::is_none")]
    pub commander_user_id: Option<Uuid>,
    pub summary: String,
    pub impact: String,
    pub timeline: Value,
    #[serde(rename = "createdAt")]
    pub created_at: DateTime<Utc>,
    #[serde(rename = "updatedAt")]
    pub updated_at: DateTime<Utc>,
    #[serde(rename = "resolvedAt", skip_serializing_if = "Option::is_none")]
    pub resolved_at: Option<DateTime<Utc>>,
}

#[derive(sqlx::FromRow)]
struct IncidentRow {
    id: Uuid,
    title: String,
    severity: String,
    status: String,
    project_id: Option<Uuid>,
    repository_id: Option<Uuid>,
    commander_user_id: Option<Uuid>,
    summary: String,
    impact: String,
    timeline: Value,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
    resolved_at: Option<DateTime<Utc>>,
}

impl From<IncidentRow> for IncidentRecord {
    fn from(row: IncidentRow) -> Self {
        IncidentRecord {
            id: row.id,
            title: row.title,
            severity: row.severity,
            status: row.status,
            project_id: row.project_id,
            repository_id: row.repository_id,
            commander_user_id: row.commander_user_id,
            summary: row.summary,
            impact: row.impact,
            timeline: row.timeline,
            created_at: row.created_at,
            updated_at: row.updated_at,
            resolved_at: row.resolved_at,
        }
    }
}

const INCIDENT_COLUMNS: &str = "id, title, severity, status, project_id, repository_id, \
    commander_user_id, summary, impact, timeline, created_at, updated_at, resolved_at";

#[derive(Debug, Serialize, ToSchema)]
pub struct IncidentListResponse {
    pub incidents: Vec<IncidentRecord>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct IncidentResponse {
    pub incident: IncidentRecord,
}

async fn actor_name(state: &AppState, user_id: Uuid, email_fallback: &str) -> String {
    let name: Option<String> = sqlx::query_scalar("SELECT name FROM users WHERE id = $1")
        .bind(user_id)
        .fetch_optional(&state.db)
        .await
        .ok()
        .flatten();
    match name {
        Some(name) if !name.trim().is_empty() => name,
        _ => email_fallback
            .split('@')
            .next()
            .unwrap_or("Workspace member")
            .to_string(),
    }
}

fn require_writer_node(role: crate::auth::Role, permission: &str) -> Result<(), Response> {
    if role.can_create_project() {
        Ok(())
    } else {
        Err(node_error(
            StatusCode::FORBIDDEN,
            format!("Insufficient role permissions ({permission} required)"),
        ))
    }
}

#[utoipa::path(
    get,
    path = "/api/v1/incidents",
    tag = "incidents",
    responses(
        (status = 200, description = "Organization incidents, newest first", body = IncidentListResponse),
        (status = 401, description = "Unauthorized", body = ApiError)
    )
)]
pub async fn list_incidents(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<IncidentListResponse>, ApiError> {
    let context = crate::api::auth::require_auth(&state, &headers).await?;
    let visible = crate::api::guards::visible_projects(&state, &context).await?;
    let rows = sqlx::query_as::<_, IncidentRow>(&format!(
        "SELECT {INCIDENT_COLUMNS} FROM incidents WHERE organization_id = $1 \
         AND ($2::uuid[] IS NULL OR project_id IS NULL OR project_id = ANY($2)) ORDER BY created_at DESC"
    ))
    .bind(context.organization.id)
    .bind(visible.ids())
    .fetch_all(&state.db)
    .await
    .map_err(ApiError::internal)?;
    Ok(Json(IncidentListResponse {
        incidents: rows.into_iter().map(IncidentRecord::from).collect(),
    }))
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct CreateIncidentPayload {
    pub title: String,
    #[serde(default)]
    pub severity: Option<String>,
    #[serde(default, rename = "projectId")]
    pub project_id: Option<String>,
    #[serde(default, rename = "repositoryId")]
    pub repository_id: Option<String>,
    #[serde(default)]
    pub summary: Option<String>,
    #[serde(default)]
    pub impact: Option<String>,
}

#[utoipa::path(
    post,
    path = "/api/v1/incidents",
    tag = "incidents",
    request_body = CreateIncidentPayload,
    responses(
        (status = 201, description = "Incident declared", body = IncidentResponse),
        (status = 400, description = "Validation error", body = crate::api::auth::NodeErrorBody),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Insufficient permissions", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn create_incident(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<CreateIncidentPayload>,
) -> Response {
    let context = match crate::api::auth::require_auth(&state, &headers).await {
        Ok(context) => context,
        Err(error) => return error.into_response(),
    };
    if let Err(response) = require_writer_node(context.role, "incidents:write") {
        return response;
    }
    let title = payload.title.trim().chars().take(200).collect::<String>();
    if title.len() < 3 {
        return node_error(
            StatusCode::BAD_REQUEST,
            "Incident title must be at least 3 characters",
        );
    }
    let project_uuid = payload
        .project_id
        .as_deref()
        .and_then(|raw| raw.trim().parse::<Uuid>().ok());
    if payload.project_id.is_some() && project_uuid.is_none() {
        return node_error(
            StatusCode::FORBIDDEN,
            "Access denied: you are not assigned to this project",
        );
    }
    if let Some(project_id) = project_uuid {
        if let Err(error) = guards::ensure_project_access(&state, &headers, project_id).await {
            return error.into_response();
        }
    }
    let repository_uuid = payload
        .repository_id
        .as_deref()
        .and_then(|raw| raw.trim().parse::<Uuid>().ok());
    if payload.repository_id.is_some() && repository_uuid.is_none() {
        return node_error(StatusCode::BAD_REQUEST, "Repository not found");
    }
    if let Some(repository_id) = repository_uuid {
        let known: Option<Uuid> = match sqlx::query_scalar(
            "SELECT id FROM repositories WHERE id = $1 AND organization_id = $2",
        )
        .bind(repository_id)
        .bind(context.organization.id)
        .fetch_optional(&state.db)
        .await
        {
            Ok(known) => known,
            Err(error) => return ApiError::internal(error).into_response(),
        };
        if known.is_none() {
            return node_error(StatusCode::BAD_REQUEST, "Repository not found");
        }
    }
    let severity = match payload.severity.as_deref() {
        Some(value @ ("sev1" | "sev2" | "sev3" | "sev4")) => value.to_string(),
        _ => "sev2".to_string(),
    };
    let summary = payload.summary.clone().unwrap_or_default();
    let impact = payload.impact.clone().unwrap_or_default();
    let actor = actor_name(&state, context.user.id, &context.user.email).await;
    let timeline = json!([{
        "id": Uuid::new_v4().to_string(),
        "timestamp": Utc::now().to_rfc3339(),
        "actor": actor,
        "note": format!("Declared {} incident", severity.to_uppercase()),
    }]);
    let inserted = sqlx::query_as::<_, IncidentRow>(&format!(
        "INSERT INTO incidents \
            (organization_id, title, severity, status, project_id, repository_id, commander_user_id, summary, impact, timeline) \
         VALUES ($1, $2, $3, 'open', $4, $5, $6, $7, $8, $9) \
         RETURNING {INCIDENT_COLUMNS}"
    ))
    .bind(context.organization.id)
    .bind(&title)
    .bind(&severity)
    .bind(project_uuid)
    .bind(repository_uuid)
    .bind(context.user.id)
    .bind(&summary)
    .bind(&impact)
    .bind(&timeline)
    .fetch_one(&state.db)
    .await;
    let row = match inserted {
        Ok(row) => row,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let record = IncidentRecord::from(row);
    let _ = add_notification(
        &state,
        context.organization.id,
        NewNotification {
            source: "incident",
            severity: if severity == "sev1" || severity == "sev2" {
                "critical"
            } else {
                "warning"
            },
            kind: if severity == "sev1" || severity == "sev2" {
                "failed"
            } else {
                "info"
            },
            title: format!("[{}] {}", severity.to_uppercase(), title),
            body: if !impact.is_empty() {
                impact.clone()
            } else if !summary.is_empty() {
                summary.clone()
            } else {
                "Incident opened".to_string()
            },
            project_id: project_uuid,
            task_id: None,
            session_id: None,
            approval_id: None,
            workspace_id: None,
            entity_type: Some("incident".to_string()),
            entity_id: Some(record.id.to_string()),
            assigned_user_id: None,
            mentioned_user_ids: Vec::new(),
        },
    )
    .await;
    (
        StatusCode::CREATED,
        Json(IncidentResponse { incident: record }),
    )
        .into_response()
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct PatchIncidentPayload {
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default, rename = "timelineNote")]
    pub timeline_note: Option<String>,
}

#[utoipa::path(
    patch,
    path = "/api/v1/incidents/{incident_id}",
    tag = "incidents",
    params(("incident_id" = Uuid, Path, description = "Incident identifier")),
    request_body = PatchIncidentPayload,
    responses(
        (status = 200, description = "Incident updated", body = IncidentResponse),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Insufficient permissions", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "Incident not found", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn patch_incident(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(incident_id): Path<Uuid>,
    Json(payload): Json<PatchIncidentPayload>,
) -> Response {
    let context = match crate::api::auth::require_auth(&state, &headers).await {
        Ok(context) => context,
        Err(error) => return error.into_response(),
    };
    if let Err(response) = require_writer_node(context.role, "incidents:write") {
        return response;
    }
    let existing = match sqlx::query_as::<_, IncidentRow>(&format!(
        "SELECT {INCIDENT_COLUMNS} FROM incidents WHERE id = $1 AND organization_id = $2"
    ))
    .bind(incident_id)
    .bind(context.organization.id)
    .fetch_optional(&state.db)
    .await
    {
        Ok(existing) => existing,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let Some(existing) = existing else {
        return node_error(StatusCode::NOT_FOUND, "Incident not found");
    };
    if !crate::governance::can_access_project_id(&state, &context, existing.project_id).await {
        return node_error(StatusCode::NOT_FOUND, "Incident not found");
    }
    let now = Utc::now();
    let mut timeline: Vec<Value> = existing.timeline.as_array().cloned().unwrap_or_default();
    let actor = actor_name(&state, context.user.id, &context.user.email).await;
    let entry = |note: String| {
        json!({
            "id": Uuid::new_v4().to_string(),
            "timestamp": now.to_rfc3339(),
            "actor": actor.clone(),
            "note": note,
        })
    };
    let mut status = existing.status.clone();
    if let Some(next) = payload
        .status
        .as_deref()
        .filter(|value| matches!(*value, "open" | "investigating" | "mitigated" | "resolved"))
    {
        if next != status {
            timeline.insert(0, entry(format!("Status changed {status} -> {next}")));
            status = next.to_string();
        }
    }
    if let Some(note) = payload
        .timeline_note
        .as_deref()
        .map(str::trim)
        .filter(|note| !note.is_empty())
    {
        timeline.insert(0, entry(note.chars().take(1000).collect::<String>()));
    }
    let resolved_at = if status == "resolved" {
        Some(now)
    } else {
        existing.resolved_at
    };
    let updated = sqlx::query_as::<_, IncidentRow>(&format!(
        "UPDATE incidents SET status = $3, timeline = $4, resolved_at = $5, updated_at = $6 \
         WHERE id = $1 AND organization_id = $2 \
         RETURNING {INCIDENT_COLUMNS}"
    ))
    .bind(incident_id)
    .bind(context.organization.id)
    .bind(&status)
    .bind(Value::Array(timeline))
    .bind(resolved_at)
    .bind(now)
    .fetch_one(&state.db)
    .await;
    match updated {
        Ok(row) => Json(IncidentResponse {
            incident: IncidentRecord::from(row),
        })
        .into_response(),
        Err(error) => ApiError::internal(error).into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notification_kinds_are_closed_and_default_safe() {
        for kind in ["needs_you", "finished", "failed", "info"] {
            assert!(notification_kind_is_valid(kind), "{kind}");
        }
        for kind in ["", "NEEDS_YOU", "done", "waiting", "needs-you"] {
            assert!(!notification_kind_is_valid(kind), "{kind}");
        }
    }

    #[test]
    fn timeline_entries_prepend_like_node() {
        let mut timeline: Vec<Value> = vec![json!({ "note": "Declared SEV2 incident" })];
        timeline.insert(0, json!({ "note": "Status changed open -> investigating" }));
        assert_eq!(
            timeline[0].get("note").and_then(|v| v.as_str()),
            Some("Status changed open -> investigating")
        );
        assert_eq!(timeline.len(), 2);
    }
}
