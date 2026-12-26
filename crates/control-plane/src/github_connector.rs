//! GitHub inbound connector: turns a verified GitHub issue, pull request or comment that
//! mentions the configured handle (or is assigned to the configured account) into one
//! durable request and one project task card.
//!
//! Security posture:
//! - The webhook handler still verifies the HMAC-SHA256 signature before anything here runs.
//! - Settings are per organization. The default is disabled with an empty allowlist, so an
//!   enabled flag alone still accepts nobody.
//! - Bots (sender type `Bot`, logins ending in `[bot]`) and the configured account itself are
//!   ignored.
//! - Only repositories already attached to a project in an organization are matched; the
//!   request and its card are written inside that organization and project.
//! - One request per issue/PR or comment (unique idempotency key per organization), so a
//!   redelivery or an edit never creates a second card or a second GitHub reply.
//! - Outbound replies use the organization's GitHub integration endpoint and token (vault,
//!   then `GITHUB_TOKEN`, then `KEPLER_GITHUB_TOKEN`), with a timeout, no redirects and token
//!   redaction. A missing token or a failed reply is recorded on the request and never fails
//!   the webhook.

use std::collections::BTreeSet;

use axum::{
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::{
    api::auth::node_error,
    audit::{audit_best_effort, NewAudit},
    auth::{AuthContext, Role},
    brain::plan_engine::redact_secrets,
    error::ApiError,
    inbox::{add_notification, NewNotification},
    integrations, project_cards, repositories,
    state::AppState,
};

const DEFAULT_TRIGGER_MENTION: &str = "kepler";
const DEFAULT_GITHUB_API: &str = "https://api.github.com";
const MAX_REQUEST_TITLE: usize = 300;
const MAX_REQUEST_BODY: usize = 8000;

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/v1/github/connector",
            get(get_connector).put(update_connector),
        )
        .route("/api/v1/github/requests", get(list_requests))
        .route("/api/v1/github/requests/{request_id}", get(get_request))
        .route(
            "/api/v1/github/requests/{request_id}/link",
            post(link_request),
        )
        .route(
            "/api/v1/github/requests/{request_id}/close",
            post(close_request),
        )
        .route(
            "/api/v1/github/requests/{request_id}/retry-reply",
            post(retry_reply),
        )
}

// ---------------------------------------------------------------------------
// Settings
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, sqlx::FromRow)]
struct SettingsRow {
    enabled: bool,
    allowed_users: Vec<String>,
    trigger_mention: String,
    trigger_assignee: Option<String>,
    workspace_url: Option<String>,
    updated_at: DateTime<Utc>,
}

impl Default for SettingsRow {
    fn default() -> Self {
        Self {
            enabled: false,
            allowed_users: Vec::new(),
            trigger_mention: DEFAULT_TRIGGER_MENTION.to_string(),
            trigger_assignee: None,
            workspace_url: None,
            updated_at: Utc::now(),
        }
    }
}

const SETTINGS_COLUMNS: &str =
    "enabled, allowed_users, trigger_mention, trigger_assignee, workspace_url, updated_at";

#[derive(Debug, Serialize, ToSchema)]
pub struct GithubConnectorRecord {
    pub enabled: bool,
    #[serde(rename = "allowedUsers")]
    pub allowed_users: Vec<String>,
    #[serde(rename = "triggerMention")]
    pub trigger_mention: String,
    #[serde(rename = "triggerAssignee", skip_serializing_if = "Option::is_none")]
    pub trigger_assignee: Option<String>,
    #[serde(rename = "workspaceUrl", skip_serializing_if = "Option::is_none")]
    pub workspace_url: Option<String>,
    #[serde(rename = "replyConfigured")]
    pub reply_configured: bool,
    #[serde(rename = "updatedAt")]
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct GithubConnectorResponse {
    pub connector: GithubConnectorRecord,
}

fn normalize_login(raw: &str) -> String {
    raw.trim().trim_start_matches('@').to_lowercase()
}

fn valid_login(raw: &str) -> bool {
    !raw.is_empty()
        && raw.len() <= 64
        && raw
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_'))
}

async fn load_settings(
    state: &AppState,
    organization_id: Uuid,
) -> anyhow::Result<Option<SettingsRow>> {
    sqlx::query_as::<_, SettingsRow>(&format!(
        "SELECT {SETTINGS_COLUMNS} FROM github_connector_settings WHERE organization_id = $1"
    ))
    .bind(organization_id)
    .fetch_optional(&state.db)
    .await
    .map_err(anyhow::Error::from)
}

async fn reply_configured(state: &AppState, organization_id: Uuid) -> bool {
    resolve_github_credentials(state, organization_id)
        .await
        .0
        .is_some()
}

async fn connector_record(
    state: &AppState,
    organization_id: Uuid,
    row: Option<&SettingsRow>,
) -> GithubConnectorRecord {
    let default = SettingsRow::default();
    let settings = row.unwrap_or(&default);
    GithubConnectorRecord {
        enabled: settings.enabled,
        allowed_users: settings.allowed_users.clone(),
        trigger_mention: settings.trigger_mention.clone(),
        trigger_assignee: settings.trigger_assignee.clone(),
        workspace_url: settings.workspace_url.clone(),
        reply_configured: reply_configured(state, organization_id).await,
        updated_at: settings.updated_at,
    }
}

async fn auth_context(state: &AppState, headers: &HeaderMap) -> Result<AuthContext, Response> {
    crate::api::auth::require_auth(state, headers)
        .await
        .map_err(|_| node_error(StatusCode::UNAUTHORIZED, "Authentication required"))
}

fn require_admin(role: Role, permission: &str) -> Result<(), Response> {
    if role.can_manage_members() {
        Ok(())
    } else {
        Err(node_error(
            StatusCode::FORBIDDEN,
            format!("Insufficient role permissions ({permission} required)"),
        ))
    }
}

fn require_writer(role: Role, permission: &str) -> Result<(), Response> {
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
    path = "/api/v1/github/connector",
    tag = "github",
    responses(
        (status = 200, description = "GitHub connector settings for the caller's organization", body = GithubConnectorResponse),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn get_connector(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let context = match auth_context(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    let row = match load_settings(&state, context.organization.id).await {
        Ok(row) => row,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let connector = connector_record(&state, context.organization.id, row.as_ref()).await;
    Json(GithubConnectorResponse { connector }).into_response()
}

#[derive(Debug, Default, Deserialize, ToSchema)]
pub struct UpdateGithubConnectorPayload {
    #[serde(default)]
    pub enabled: Option<bool>,
    #[serde(default, rename = "allowedUsers")]
    pub allowed_users: Option<Vec<String>>,
    #[serde(default, rename = "triggerMention")]
    pub trigger_mention: Option<String>,
    #[serde(default, rename = "triggerAssignee")]
    pub trigger_assignee: Option<String>,
    #[serde(default, rename = "workspaceUrl")]
    pub workspace_url: Option<String>,
}

fn sanitize_workspace_url(raw: &str) -> Result<Option<String>, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    let parsed = reqwest::Url::parse(trimmed)
        .map_err(|_| "workspaceUrl must be a valid http(s) URL".to_string())?;
    if parsed.scheme() != "http" && parsed.scheme() != "https" {
        return Err("workspaceUrl must be a valid http(s) URL".to_string());
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err("workspaceUrl must not contain credentials".to_string());
    }
    Ok(Some(parsed.to_string().trim_end_matches('/').to_string()))
}

#[utoipa::path(
    put,
    path = "/api/v1/github/connector",
    tag = "github",
    request_body = UpdateGithubConnectorPayload,
    responses(
        (status = 200, description = "GitHub connector settings updated", body = GithubConnectorResponse),
        (status = 400, description = "Validation error", body = crate::api::auth::NodeErrorBody),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn update_connector(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<UpdateGithubConnectorPayload>,
) -> Response {
    let context = match auth_context(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = require_admin(context.role, "integrations:write") {
        return response;
    }
    let current = match load_settings(&state, context.organization.id).await {
        Ok(row) => row.unwrap_or_default(),
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let enabled = payload.enabled.unwrap_or(current.enabled);
    let allowed_users = match payload.allowed_users {
        Some(raw) => {
            let mut cleaned: Vec<String> = Vec::new();
            for entry in raw {
                let login = normalize_login(&entry);
                if login.is_empty() {
                    continue;
                }
                if !valid_login(&login) {
                    return node_error(
                        StatusCode::BAD_REQUEST,
                        "Each allowedUsers entry must be a valid GitHub login",
                    );
                }
                if !cleaned.contains(&login) {
                    cleaned.push(login);
                }
                if cleaned.len() > 500 {
                    return node_error(
                        StatusCode::BAD_REQUEST,
                        "allowedUsers accepts at most 500 logins",
                    );
                }
            }
            cleaned
        }
        None => current.allowed_users.clone(),
    };
    let trigger_mention = match payload.trigger_mention {
        Some(raw) => {
            let login = normalize_login(&raw);
            if !login.is_empty() && !valid_login(&login) {
                return node_error(
                    StatusCode::BAD_REQUEST,
                    "triggerMention must be a valid GitHub login or empty",
                );
            }
            login
        }
        None => current.trigger_mention.clone(),
    };
    let trigger_assignee = match payload.trigger_assignee {
        Some(raw) => {
            let login = normalize_login(&raw);
            if login.is_empty() {
                None
            } else if !valid_login(&login) {
                return node_error(
                    StatusCode::BAD_REQUEST,
                    "triggerAssignee must be a valid GitHub login or empty",
                );
            } else {
                Some(login)
            }
        }
        None => current.trigger_assignee.clone(),
    };
    let workspace_url = match payload.workspace_url {
        Some(raw) => match sanitize_workspace_url(&raw) {
            Ok(value) => value,
            Err(message) => return node_error(StatusCode::BAD_REQUEST, message),
        },
        None => current.workspace_url.clone(),
    };
    let updated = sqlx::query_as::<_, SettingsRow>(&format!(
        "INSERT INTO github_connector_settings \
            (organization_id, enabled, allowed_users, trigger_mention, trigger_assignee, workspace_url) \
         VALUES ($1, $2, $3, $4, $5, $6) \
         ON CONFLICT (organization_id) DO UPDATE SET \
            enabled = EXCLUDED.enabled, allowed_users = EXCLUDED.allowed_users, \
            trigger_mention = EXCLUDED.trigger_mention, \
            trigger_assignee = EXCLUDED.trigger_assignee, \
            workspace_url = EXCLUDED.workspace_url, updated_at = now() \
         RETURNING {SETTINGS_COLUMNS}"
    ))
    .bind(context.organization.id)
    .bind(enabled)
    .bind(&allowed_users)
    .bind(&trigger_mention)
    .bind(trigger_assignee.as_deref())
    .bind(workspace_url.as_deref())
    .fetch_one(&state.db)
    .await;
    let row = match updated {
        Ok(row) => row,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    audit_action(
        &state,
        &context,
        "github:connector:update",
        "github_connector",
        context.organization.id.to_string(),
        "success",
        format!(
            "Updated GitHub connector (enabled={}, allowedUsers={}, mention={}, assignee={})",
            row.enabled,
            row.allowed_users.len(),
            if row.trigger_mention.is_empty() {
                "none"
            } else {
                row.trigger_mention.as_str()
            },
            row.trigger_assignee.as_deref().unwrap_or("none")
        ),
    )
    .await;
    let connector = connector_record(&state, context.organization.id, Some(&row)).await;
    Json(GithubConnectorResponse { connector }).into_response()
}

// ---------------------------------------------------------------------------
// Durable requests and management API
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, sqlx::FromRow)]
struct RequestRow {
    id: Uuid,
    organization_id: Uuid,
    project_id: Uuid,
    repository_id: Uuid,
    repository_full_name: String,
    kind: String,
    number: i32,
    comment_id: Option<i64>,
    idempotency_key: String,
    title: String,
    body: String,
    url: String,
    requested_by_login: String,
    requested_by_id: Option<i64>,
    state: String,
    linked_task_card_id: Option<Uuid>,
    linked_conversation_id: Option<String>,
    linked_run_id: Option<Uuid>,
    reply_comment_id: Option<i64>,
    reply_comment_url: Option<String>,
    reply_error: Option<String>,
    reply_attempted_at: Option<DateTime<Utc>>,
    replied_at: Option<DateTime<Utc>>,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

const REQUEST_COLUMNS: &str = "id, organization_id, project_id, repository_id, \
    repository_full_name, kind, number, comment_id, idempotency_key, title, body, url, \
    requested_by_login, requested_by_id, state, linked_task_card_id, linked_conversation_id, \
    linked_run_id, reply_comment_id, reply_comment_url, reply_error, reply_attempted_at, \
    replied_at, created_at, updated_at";

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct GithubRequestRecord {
    pub id: Uuid,
    #[serde(rename = "projectId")]
    pub project_id: Uuid,
    #[serde(rename = "repositoryId")]
    pub repository_id: Uuid,
    #[serde(rename = "repositoryFullName")]
    pub repository_full_name: String,
    pub kind: String,
    pub number: i32,
    #[serde(rename = "commentId", skip_serializing_if = "Option::is_none")]
    pub comment_id: Option<i64>,
    #[serde(rename = "idempotencyKey")]
    pub idempotency_key: String,
    pub title: String,
    pub body: String,
    pub url: String,
    #[serde(rename = "requestedByLogin")]
    pub requested_by_login: String,
    #[serde(rename = "requestedById", skip_serializing_if = "Option::is_none")]
    pub requested_by_id: Option<i64>,
    pub state: String,
    #[serde(rename = "linkedTaskCardId", skip_serializing_if = "Option::is_none")]
    pub linked_task_card_id: Option<Uuid>,
    #[serde(
        rename = "linkedConversationId",
        skip_serializing_if = "Option::is_none"
    )]
    pub linked_conversation_id: Option<String>,
    #[serde(rename = "linkedRunId", skip_serializing_if = "Option::is_none")]
    pub linked_run_id: Option<Uuid>,
    #[serde(rename = "replyCommentId", skip_serializing_if = "Option::is_none")]
    pub reply_comment_id: Option<i64>,
    #[serde(rename = "replyCommentUrl", skip_serializing_if = "Option::is_none")]
    pub reply_comment_url: Option<String>,
    #[serde(rename = "replyError", skip_serializing_if = "Option::is_none")]
    pub reply_error: Option<String>,
    #[serde(rename = "replyAttemptedAt", skip_serializing_if = "Option::is_none")]
    pub reply_attempted_at: Option<DateTime<Utc>>,
    #[serde(rename = "repliedAt", skip_serializing_if = "Option::is_none")]
    pub replied_at: Option<DateTime<Utc>>,
    #[serde(rename = "createdAt")]
    pub created_at: DateTime<Utc>,
    #[serde(rename = "updatedAt")]
    pub updated_at: DateTime<Utc>,
}

impl From<RequestRow> for GithubRequestRecord {
    fn from(row: RequestRow) -> Self {
        Self {
            id: row.id,
            project_id: row.project_id,
            repository_id: row.repository_id,
            repository_full_name: row.repository_full_name,
            kind: row.kind,
            number: row.number,
            comment_id: row.comment_id,
            idempotency_key: row.idempotency_key,
            title: row.title,
            body: row.body,
            url: row.url,
            requested_by_login: row.requested_by_login,
            requested_by_id: row.requested_by_id,
            state: row.state,
            linked_task_card_id: row.linked_task_card_id,
            linked_conversation_id: row.linked_conversation_id,
            linked_run_id: row.linked_run_id,
            reply_comment_id: row.reply_comment_id,
            reply_comment_url: row.reply_comment_url,
            reply_error: row.reply_error,
            reply_attempted_at: row.reply_attempted_at,
            replied_at: row.replied_at,
            created_at: row.created_at,
            updated_at: row.updated_at,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct GithubRequestListResponse {
    pub requests: Vec<GithubRequestRecord>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct GithubRequestResponse {
    pub request: GithubRequestRecord,
}

#[derive(Debug, Deserialize, IntoParams)]
pub struct GithubRequestListQuery {
    pub state: Option<String>,
    pub project_id: Option<String>,
    pub repository_id: Option<String>,
    pub limit: Option<i64>,
    pub offset: Option<i64>,
}

#[utoipa::path(
    get,
    path = "/api/v1/github/requests",
    tag = "github",
    params(GithubRequestListQuery),
    responses(
        (status = 200, description = "GitHub requests of the caller's organization, newest first", body = GithubRequestListResponse),
        (status = 400, description = "Validation error", body = crate::api::auth::NodeErrorBody),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn list_requests(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<GithubRequestListQuery>,
) -> Response {
    let context = match auth_context(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    let state_filter = match query.state.as_deref().map(str::trim) {
        None | Some("") => None,
        Some(value) if matches!(value, "new" | "linked" | "needs_you" | "done" | "cancelled") => {
            Some(value.to_string())
        }
        Some(_) => return node_error(StatusCode::BAD_REQUEST, "Invalid state filter"),
    };
    let project_id = match query.project_id.as_deref().map(str::trim) {
        None | Some("") => None,
        Some(raw) => match raw.parse::<Uuid>() {
            Ok(id) => Some(id),
            Err(_) => return node_error(StatusCode::BAD_REQUEST, "Invalid project_id filter"),
        },
    };
    let repository_id = match query.repository_id.as_deref().map(str::trim) {
        None | Some("") => None,
        Some(raw) => match raw.parse::<Uuid>() {
            Ok(id) => Some(id),
            Err(_) => return node_error(StatusCode::BAD_REQUEST, "Invalid repository_id filter"),
        },
    };
    let limit = query.limit.unwrap_or(50).clamp(1, 200);
    let offset = query.offset.unwrap_or(0).max(0);
    let visible = match crate::api::guards::visible_projects(&state, &context).await {
        Ok(visible) => visible,
        Err(error) => return error.into_response(),
    };
    let rows = sqlx::query_as::<_, RequestRow>(&format!(
        "SELECT {REQUEST_COLUMNS} FROM github_requests \
         WHERE organization_id = $1 \
           AND ($2::text IS NULL OR state = $2) \
           AND ($3::uuid IS NULL OR project_id = $3) \
           AND ($4::uuid IS NULL OR repository_id = $4) \
           AND ($7::uuid[] IS NULL OR project_id IS NULL OR project_id = ANY($7)) \
         ORDER BY seq DESC LIMIT $5 OFFSET $6"
    ))
    .bind(context.organization.id)
    .bind(state_filter.as_deref())
    .bind(project_id)
    .bind(repository_id)
    .bind(limit)
    .bind(offset)
    .bind(visible.ids())
    .fetch_all(&state.db)
    .await;
    match rows {
        Ok(rows) => Json(GithubRequestListResponse {
            requests: rows.into_iter().map(GithubRequestRecord::from).collect(),
        })
        .into_response(),
        Err(error) => ApiError::internal(error).into_response(),
    }
}

async fn load_request(
    state: &AppState,
    context: &AuthContext,
    request_id: Uuid,
) -> anyhow::Result<Option<RequestRow>> {
    let row = sqlx::query_as::<_, RequestRow>(&format!(
        "SELECT {REQUEST_COLUMNS} FROM github_requests \
         WHERE id = $1 AND organization_id = $2"
    ))
    .bind(request_id)
    .bind(context.organization.id)
    .fetch_optional(&state.db)
    .await?;
    Ok(match row {
        Some(row)
            if crate::governance::can_access_project_id(state, context, Some(row.project_id))
                .await =>
        {
            Some(row)
        }
        _ => None,
    })
}

#[utoipa::path(
    get,
    path = "/api/v1/github/requests/{request_id}",
    tag = "github",
    params(("request_id" = Uuid, Path, description = "GitHub request identifier")),
    responses(
        (status = 200, description = "GitHub request", body = GithubRequestResponse),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "GitHub request not found", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn get_request(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(request_id): Path<Uuid>,
) -> Response {
    let context = match auth_context(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    match load_request(&state, &context, request_id).await {
        Ok(Some(row)) => Json(GithubRequestResponse {
            request: GithubRequestRecord::from(row),
        })
        .into_response(),
        Ok(None) => node_error(StatusCode::NOT_FOUND, "GitHub request not found"),
        Err(error) => ApiError::internal(error).into_response(),
    }
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct LinkGithubRequestPayload {
    #[serde(rename = "taskCardId")]
    pub task_card_id: String,
    #[serde(default, rename = "runId")]
    pub run_id: Option<String>,
    #[serde(default, rename = "conversationId")]
    pub conversation_id: Option<String>,
}

#[utoipa::path(
    post,
    path = "/api/v1/github/requests/{request_id}/link",
    tag = "github",
    params(("request_id" = Uuid, Path, description = "GitHub request identifier")),
    request_body = LinkGithubRequestPayload,
    responses(
        (status = 200, description = "GitHub request linked to a task card", body = GithubRequestResponse),
        (status = 400, description = "Validation error", body = crate::api::auth::NodeErrorBody),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "GitHub request not found", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn link_request(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(request_id): Path<Uuid>,
    Json(payload): Json<LinkGithubRequestPayload>,
) -> Response {
    let context = match auth_context(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = require_writer(context.role, "tasks:write") {
        return response;
    }
    let request = match load_request(&state, &context, request_id).await {
        Ok(Some(row)) => row,
        Ok(None) => return node_error(StatusCode::NOT_FOUND, "GitHub request not found"),
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let Ok(card_id) = payload.task_card_id.trim().parse::<Uuid>() else {
        return node_error(StatusCode::BAD_REQUEST, "Valid taskCardId is required");
    };
    let card_key: Option<String> = match sqlx::query_scalar(
        "SELECT key FROM project_task_cards \
         WHERE id = $1 AND organization_id = $2 AND project_id = $3",
    )
    .bind(card_id)
    .bind(context.organization.id)
    .bind(request.project_id)
    .fetch_optional(&state.db)
    .await
    {
        Ok(key) => key,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let Some(card_key) = card_key else {
        return node_error(
            StatusCode::BAD_REQUEST,
            "Task card must exist in the request project",
        );
    };
    let run_id = match payload.run_id.as_deref().map(str::trim) {
        None | Some("") => None,
        Some(raw) => match raw.parse::<Uuid>() {
            Ok(id) => Some(id),
            Err(_) => return node_error(StatusCode::BAD_REQUEST, "Invalid runId"),
        },
    };
    if let Some(run_id) = run_id {
        let known: Option<Uuid> = match sqlx::query_scalar(
            "SELECT r.id FROM runs r JOIN projects p ON p.id = r.project_id \
             WHERE r.id = $1 AND p.organization_id = $2 AND r.project_id = $3",
        )
        .bind(run_id)
        .bind(context.organization.id)
        .bind(request.project_id)
        .fetch_optional(&state.db)
        .await
        {
            Ok(known) => known,
            Err(error) => return ApiError::internal(error).into_response(),
        };
        if known.is_none() {
            return node_error(
                StatusCode::BAD_REQUEST,
                "Run must belong to the request project",
            );
        }
    }
    let conversation_id = match payload.conversation_id.as_deref().map(str::trim) {
        None | Some("") => None,
        Some(raw) => {
            if raw.chars().count() > 200
                || raw.chars().any(|ch| ch.is_control() || ch.is_whitespace())
            {
                return node_error(StatusCode::BAD_REQUEST, "Invalid conversationId");
            }
            Some(raw.to_string())
        }
    };
    let mut tx = match state.db.begin().await {
        Ok(tx) => tx,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let updated = sqlx::query_as::<_, RequestRow>(&format!(
        "UPDATE github_requests SET linked_task_card_id = $3, linked_run_id = $4, \
            linked_conversation_id = $5, state = 'linked', updated_at = now() \
         WHERE id = $1 AND organization_id = $2 RETURNING {REQUEST_COLUMNS}"
    ))
    .bind(request.id)
    .bind(context.organization.id)
    .bind(card_id)
    .bind(run_id)
    .bind(conversation_id.as_deref())
    .fetch_one(&mut *tx)
    .await;
    let row = match updated {
        Ok(row) => row,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let actor =
        crate::project_cards::actor_name(&state, context.user.id, &context.user.email).await;
    if let Err(error) = sqlx::query(
        "UPDATE project_task_cards SET \
            source_provider = COALESCE(source_provider, 'github'), \
            source_url = COALESCE(source_url, NULLIF($3, '')), \
            source_ref = COALESCE(source_ref, $4), updated_at = now() \
         WHERE id = $1 AND organization_id = $2",
    )
    .bind(card_id)
    .bind(context.organization.id)
    .bind(&request.url)
    .bind(match request.comment_id {
        Some(comment_id) => format!("comment:{comment_id}"),
        None => format!("{}:{}", request.kind, request.number),
    })
    .execute(&mut *tx)
    .await
    {
        return ApiError::internal(error).into_response();
    }
    if let Err(error) =
        sqlx::query("INSERT INTO project_card_events (card_id, actor, summary) VALUES ($1, $2, $3)")
            .bind(card_id)
            .bind(&actor)
            .bind(format!(
                "Linked GitHub request {} ({})",
                request.title.chars().take(120).collect::<String>(),
                card_key
            ))
            .execute(&mut *tx)
            .await
    {
        return ApiError::internal(error).into_response();
    }
    if let Err(error) = tx.commit().await {
        return ApiError::internal(error).into_response();
    }
    audit_action(
        &state,
        &context,
        "github:request:link",
        "github_request",
        request.id.to_string(),
        "success",
        format!("Linked GitHub request to task card {card_key}"),
    )
    .await;
    Json(GithubRequestResponse {
        request: GithubRequestRecord::from(row),
    })
    .into_response()
}

#[derive(Debug, Default, Deserialize, ToSchema)]
pub struct CloseGithubRequestPayload {
    #[serde(default)]
    pub state: Option<String>,
}

#[utoipa::path(
    post,
    path = "/api/v1/github/requests/{request_id}/close",
    tag = "github",
    params(("request_id" = Uuid, Path, description = "GitHub request identifier")),
    request_body = CloseGithubRequestPayload,
    responses(
        (status = 200, description = "GitHub request closed", body = GithubRequestResponse),
        (status = 400, description = "Validation error", body = crate::api::auth::NodeErrorBody),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "GitHub request not found", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn close_request(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(request_id): Path<Uuid>,
    Json(payload): Json<CloseGithubRequestPayload>,
) -> Response {
    let context = match auth_context(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = require_writer(context.role, "tasks:write") {
        return response;
    }
    let next_state = match payload.state.as_deref().map(str::trim) {
        None | Some("") => "cancelled",
        Some(value) if matches!(value, "done" | "cancelled" | "needs_you") => value,
        Some(_) => {
            return node_error(
                StatusCode::BAD_REQUEST,
                "state must be done, cancelled or needs_you",
            )
        }
    };
    let request = match load_request(&state, &context, request_id).await {
        Ok(Some(row)) => row,
        Ok(None) => return node_error(StatusCode::NOT_FOUND, "GitHub request not found"),
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let updated = sqlx::query_as::<_, RequestRow>(&format!(
        "UPDATE github_requests SET state = $3, updated_at = now() \
         WHERE id = $1 AND organization_id = $2 RETURNING {REQUEST_COLUMNS}"
    ))
    .bind(request.id)
    .bind(context.organization.id)
    .bind(next_state)
    .fetch_one(&state.db)
    .await;
    let row = match updated {
        Ok(row) => row,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    if let Some(card_id) = request.linked_task_card_id {
        let actor =
            crate::project_cards::actor_name(&state, context.user.id, &context.user.email).await;
        let _ = sqlx::query(
            "INSERT INTO project_card_events (card_id, actor, summary) VALUES ($1, $2, $3)",
        )
        .bind(card_id)
        .bind(&actor)
        .bind(format!("GitHub request marked {next_state}"))
        .execute(&state.db)
        .await;
    }
    audit_action(
        &state,
        &context,
        "github:request:close",
        "github_request",
        request.id.to_string(),
        "success",
        format!("Marked GitHub request as {next_state}"),
    )
    .await;
    Json(GithubRequestResponse {
        request: GithubRequestRecord::from(row),
    })
    .into_response()
}

#[utoipa::path(
    post,
    path = "/api/v1/github/requests/{request_id}/retry-reply",
    tag = "github",
    params(("request_id" = Uuid, Path, description = "GitHub request identifier")),
    responses(
        (status = 200, description = "Reply attempt recorded", body = GithubRequestResponse),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "GitHub request not found", body = crate::api::auth::NodeErrorBody),
        (status = 409, description = "Request has no linked task card", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn retry_reply(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(request_id): Path<Uuid>,
) -> Response {
    let context = match auth_context(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = require_writer(context.role, "tasks:write") {
        return response;
    }
    let request = match load_request(&state, &context, request_id).await {
        Ok(Some(row)) => row,
        Ok(None) => return node_error(StatusCode::NOT_FOUND, "GitHub request not found"),
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let Some(card_id) = request.linked_task_card_id else {
        return node_error(
            StatusCode::CONFLICT,
            "GitHub request has no linked task card",
        );
    };
    let card_key: Option<String> = match sqlx::query_scalar(
        "SELECT key FROM project_task_cards WHERE id = $1 AND organization_id = $2",
    )
    .bind(card_id)
    .bind(context.organization.id)
    .fetch_optional(&state.db)
    .await
    {
        Ok(key) => key,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let Some(card_key) = card_key else {
        return node_error(StatusCode::CONFLICT, "Linked task card no longer exists");
    };
    let settings = match load_settings(&state, context.organization.id).await {
        Ok(row) => row.unwrap_or_default(),
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let workspace_url = effective_workspace_url(settings.workspace_url.as_deref());
    let outcome = send_reply(
        &state,
        &request,
        card_id,
        &card_key,
        workspace_url.as_deref(),
    )
    .await;
    let updated = match record_reply_outcome(&state, &request, &outcome).await {
        Ok(row) => row,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    audit_action(
        &state,
        &context,
        "github:request:retry-reply",
        "github_request",
        request.id.to_string(),
        if outcome.ok { "success" } else { "error" },
        if outcome.ok {
            format!("Posted reply comment for task {card_key}")
        } else {
            format!(
                "Reply comment failed for task {card_key}: {}",
                outcome.error.as_deref().unwrap_or("GitHub reply failed")
            )
        },
    )
    .await;
    Json(GithubRequestResponse {
        request: GithubRequestRecord::from(updated),
    })
    .into_response()
}

// ---------------------------------------------------------------------------
// Inbound webhook processing
// ---------------------------------------------------------------------------

#[derive(Debug, sqlx::FromRow)]
struct RepoMatch {
    id: Uuid,
    organization_id: Uuid,
    project_id: Uuid,
    full_name: String,
}

#[derive(Debug, Clone)]
struct IncomingCandidate {
    kind: &'static str,
    number: i32,
    comment_id: Option<i64>,
    title: String,
    body: String,
    url: String,
    idempotency_key: String,
    trigger_text: String,
    assignees: Vec<String>,
}

fn truncate_chars(raw: &str, max: usize) -> String {
    raw.trim().chars().take(max).collect()
}

fn sanitize_http_url(raw: &str) -> Option<String> {
    let parsed = reqwest::Url::parse(raw.trim()).ok()?;
    if parsed.scheme() != "http" && parsed.scheme() != "https" {
        return None;
    }
    Some(parsed.to_string())
}

fn json_string(value: Option<&Value>) -> String {
    value
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

fn json_i64(value: Option<&Value>) -> Option<i64> {
    value.and_then(|item| item.as_i64().or_else(|| item.as_f64().map(|n| n as i64)))
}

fn json_i32(value: Option<&Value>) -> Option<i32> {
    json_i64(value).and_then(|n| i32::try_from(n).ok())
}

fn assignee_logins(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item.get("login").and_then(Value::as_str))
                .map(normalize_login)
                .filter(|login| !login.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

fn fallback_url(repo_lower: &str, segment: &str, number: i32) -> String {
    if repo_lower.contains('/') {
        format!("https://github.com/{repo_lower}/{segment}/{number}")
    } else {
        String::new()
    }
}

fn extract_candidate(event: &str, payload: &Value, repo_lower: &str) -> Option<IncomingCandidate> {
    let action = json_string(payload.get("action"));
    match event {
        "issues" => {
            if !matches!(action.as_str(), "opened" | "assigned" | "edited") {
                return None;
            }
            let issue = payload.get("issue").filter(|value| !value.is_null())?;
            let number = json_i32(issue.get("number"))?;
            let issue_title = json_string(issue.get("title"));
            let issue_body = json_string(issue.get("body"));
            let url = sanitize_http_url(&json_string(issue.get("html_url")))
                .unwrap_or_else(|| fallback_url(repo_lower, "issues", number));
            let mut assignees = assignee_logins(issue.get("assignees"));
            if let Some(login) = issue
                .get("assignee")
                .and_then(|item| item.get("login"))
                .and_then(Value::as_str)
            {
                let login = normalize_login(login);
                if !login.is_empty() && !assignees.contains(&login) {
                    assignees.push(login);
                }
            }
            let trigger_text = format!("{issue_title}\n{issue_body}");
            Some(IncomingCandidate {
                kind: "issue",
                number,
                comment_id: None,
                title: truncate_chars(
                    &if issue_title.trim().is_empty() {
                        format!("GitHub issue #{number}")
                    } else {
                        format!("GitHub issue #{number}: {issue_title}")
                    },
                    MAX_REQUEST_TITLE,
                ),
                body: truncate_chars(&issue_body, MAX_REQUEST_BODY),
                url,
                idempotency_key: format!("issue:{repo_lower}:{number}"),
                trigger_text,
                assignees,
            })
        }
        "pull_request" => {
            if !matches!(action.as_str(), "opened" | "assigned" | "edited") {
                return None;
            }
            let pr = payload
                .get("pull_request")
                .filter(|value| !value.is_null())?;
            let number = json_i32(pr.get("number")).or_else(|| json_i32(payload.get("number")))?;
            let pr_title = json_string(pr.get("title"));
            let pr_body = json_string(pr.get("body"));
            let url = sanitize_http_url(&json_string(pr.get("html_url")))
                .unwrap_or_else(|| fallback_url(repo_lower, "pull", number));
            let assignees = assignee_logins(pr.get("assignees"));
            let trigger_text = format!("{pr_title}\n{pr_body}");
            Some(IncomingCandidate {
                kind: "pull_request",
                number,
                comment_id: None,
                title: truncate_chars(
                    &if pr_title.trim().is_empty() {
                        format!("GitHub pull request #{number}")
                    } else {
                        format!("GitHub pull request #{number}: {pr_title}")
                    },
                    MAX_REQUEST_TITLE,
                ),
                body: truncate_chars(&pr_body, MAX_REQUEST_BODY),
                url,
                idempotency_key: format!("pull_request:{repo_lower}:{number}"),
                trigger_text,
                assignees,
            })
        }
        "issue_comment" => {
            if !matches!(action.as_str(), "created" | "edited") {
                return None;
            }
            let comment = payload.get("comment").filter(|value| !value.is_null())?;
            let issue = payload.get("issue").filter(|value| !value.is_null())?;
            let comment_id = json_i64(comment.get("id"))?;
            let number = json_i32(issue.get("number"))?;
            let comment_body = json_string(comment.get("body"));
            let issue_title = json_string(issue.get("title"));
            let url = sanitize_http_url(&json_string(comment.get("html_url")))
                .or_else(|| sanitize_http_url(&json_string(issue.get("html_url"))))
                .unwrap_or_else(|| fallback_url(repo_lower, "issues", number));
            Some(IncomingCandidate {
                kind: "comment",
                number,
                comment_id: Some(comment_id),
                title: truncate_chars(
                    &if issue_title.trim().is_empty() {
                        format!("GitHub comment on #{number}")
                    } else {
                        format!("GitHub comment on #{number}: {issue_title}")
                    },
                    MAX_REQUEST_TITLE,
                ),
                body: truncate_chars(&comment_body, MAX_REQUEST_BODY),
                url,
                idempotency_key: format!("issue_comment:{repo_lower}:{comment_id}"),
                trigger_text: comment_body,
                assignees: Vec::new(),
            })
        }
        "pull_request_review_comment" => {
            if !matches!(action.as_str(), "created" | "edited") {
                return None;
            }
            let comment = payload.get("comment").filter(|value| !value.is_null())?;
            let pr = payload
                .get("pull_request")
                .filter(|value| !value.is_null())?;
            let comment_id = json_i64(comment.get("id"))?;
            let number = json_i32(pr.get("number")).or_else(|| json_i32(payload.get("number")))?;
            let comment_body = json_string(comment.get("body"));
            let pr_title = json_string(pr.get("title"));
            let url = sanitize_http_url(&json_string(comment.get("html_url")))
                .or_else(|| sanitize_http_url(&json_string(pr.get("html_url"))))
                .unwrap_or_else(|| fallback_url(repo_lower, "pull", number));
            Some(IncomingCandidate {
                kind: "comment",
                number,
                comment_id: Some(comment_id),
                title: truncate_chars(
                    &if pr_title.trim().is_empty() {
                        format!("GitHub review comment on PR #{number}")
                    } else {
                        format!("GitHub review comment on PR #{number}: {pr_title}")
                    },
                    MAX_REQUEST_TITLE,
                ),
                body: truncate_chars(&comment_body, MAX_REQUEST_BODY),
                url,
                idempotency_key: format!("pull_request_review_comment:{repo_lower}:{comment_id}"),
                trigger_text: comment_body,
                assignees: Vec::new(),
            })
        }
        _ => None,
    }
}

fn is_login_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '_' || ch == '-'
}

fn contains_mention(text: &str, handle_lower: &str) -> bool {
    if handle_lower.is_empty() {
        return false;
    }
    let lower = text.to_lowercase();
    let needle = format!("@{handle_lower}");
    for (idx, _) in lower.match_indices(&needle) {
        let before_ok = lower[..idx]
            .chars()
            .next_back()
            .is_none_or(|ch| !is_login_char(ch));
        let end = idx + needle.len();
        let after_ok = lower[end..]
            .chars()
            .next()
            .is_none_or(|ch| !is_login_char(ch));
        if before_ok && after_ok {
            return true;
        }
    }
    false
}

fn sender_is_ignored(sender_type: &str, sender_login: &str, settings: &SettingsRow) -> bool {
    if sender_type.eq_ignore_ascii_case("bot") || sender_login.ends_with("[bot]") {
        return true;
    }
    let mention = normalize_login(&settings.trigger_mention);
    if !mention.is_empty() && sender_login == mention {
        return true;
    }
    let assignee = settings
        .trigger_assignee
        .as_deref()
        .map(normalize_login)
        .unwrap_or_default();
    !assignee.is_empty() && sender_login == assignee
}

fn sender_allowed(sender_login: &str, allowed_users: &[String]) -> bool {
    let login = normalize_login(sender_login);
    if login.is_empty() {
        return false;
    }
    allowed_users
        .iter()
        .any(|entry| normalize_login(entry) == login)
}

fn candidate_triggers(candidate: &IncomingCandidate, settings: &SettingsRow) -> bool {
    let mention = normalize_login(&settings.trigger_mention);
    let mention_hit = contains_mention(&candidate.trigger_text, &mention);
    if candidate.kind == "comment" {
        return mention_hit;
    }
    let assignee = settings
        .trigger_assignee
        .as_deref()
        .map(normalize_login)
        .unwrap_or_default();
    let assignee_hit = !assignee.is_empty() && candidate.assignees.iter().any(|a| a == &assignee);
    mention_hit || assignee_hit
}

fn request_body_for_card(
    candidate: &IncomingCandidate,
    repo_full_name: &str,
    sender_login: &str,
) -> String {
    let mut description = format!("Requested by @{sender_login} on GitHub ({repo_full_name}).");
    if !candidate.url.is_empty() {
        description.push_str(&format!("\nSource: {}", candidate.url));
    }
    if candidate.kind == "comment" {
        description.push_str(&format!("\nOn #{}.", candidate.number));
    }
    if !candidate.body.is_empty() {
        description.push_str(&format!("\n\n{}", candidate.body));
    }
    description.chars().take(4000).collect()
}

async fn resolve_project_actor(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    organization_id: Uuid,
    project_id: Uuid,
) -> anyhow::Result<Option<Uuid>> {
    let owner: Option<Uuid> =
        sqlx::query_scalar("SELECT owner_id FROM projects WHERE id = $1 AND organization_id = $2")
            .bind(project_id)
            .bind(organization_id)
            .fetch_optional(&mut **tx)
            .await?
            .flatten();
    if owner.is_some() {
        return Ok(owner);
    }
    let member: Option<Uuid> = sqlx::query_scalar(
        "SELECT user_id FROM memberships WHERE organization_id = $1 \
         ORDER BY CASE role WHEN 'owner' THEN 0 WHEN 'admin' THEN 1 WHEN 'member' THEN 2 ELSE 3 END, \
                  user_id ASC LIMIT 1",
    )
    .bind(organization_id)
    .fetch_optional(&mut **tx)
    .await?;
    Ok(member)
}

async fn audit_webhook_action(
    state: &AppState,
    organization_id: Uuid,
    action: &str,
    resource_type: &str,
    resource_id: String,
    outcome: &'static str,
    details: String,
) {
    audit_best_effort(
        &state.db,
        organization_id,
        NewAudit {
            actor_user_id: None,
            actor_email: "webhook@github.internal".to_string(),
            actor_role: "devops".to_string(),
            action: action.to_string(),
            resource_type: resource_type.to_string(),
            resource_id: Some(resource_id),
            outcome,
            details: redact_secrets(&details),
        },
    )
    .await;
}

async fn record_incoming_request(
    state: &AppState,
    repo: &RepoMatch,
    candidate: &IncomingCandidate,
    sender_login: &str,
    sender_id: Option<i64>,
    delivery_id: &str,
) -> anyhow::Result<Option<RequestRow>> {
    let mut tx = state.db.begin().await?;
    let project_key: Option<String> =
        sqlx::query_scalar("SELECT key FROM projects WHERE id = $1 AND organization_id = $2")
            .bind(repo.project_id)
            .bind(repo.organization_id)
            .fetch_optional(&mut *tx)
            .await?;
    let Some(project_key) = project_key else {
        return Ok(None);
    };
    let inserted = sqlx::query_as::<_, RequestRow>(&format!(
        "INSERT INTO github_requests \
            (organization_id, project_id, repository_id, repository_full_name, kind, number, \
             comment_id, idempotency_key, title, body, url, requested_by_login, requested_by_id) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13) \
         ON CONFLICT (organization_id, idempotency_key) DO NOTHING \
         RETURNING {REQUEST_COLUMNS}"
    ))
    .bind(repo.organization_id)
    .bind(repo.project_id)
    .bind(repo.id)
    .bind(&repo.full_name)
    .bind(candidate.kind)
    .bind(candidate.number)
    .bind(candidate.comment_id)
    .bind(&candidate.idempotency_key)
    .bind(&candidate.title)
    .bind(&candidate.body)
    .bind(&candidate.url)
    .bind(sender_login)
    .bind(sender_id)
    .fetch_optional(&mut *tx)
    .await?;
    let Some(mut row) = inserted else {
        tx.commit().await?;
        return Ok(None);
    };
    let card = match resolve_project_actor(&mut tx, repo.organization_id, repo.project_id).await? {
        Some(actor_id) => {
            let description = request_body_for_card(candidate, &repo.full_name, sender_login);
            let source_ref = candidate
                .comment_id
                .map(|id| format!("comment:{id}"))
                .unwrap_or_else(|| format!("{}:{}", candidate.kind, candidate.number));
            let event_summary = format!(
                "Created from GitHub {} by @{sender_login}",
                candidate.kind.replace('_', " ")
            );
            let (card_id, _key) = project_cards::create_sourced_card(
                &mut tx,
                repo.organization_id,
                repo.project_id,
                &project_key,
                Some(repo.id),
                &candidate.title,
                &description,
                "github",
                if candidate.url.is_empty() {
                    None
                } else {
                    Some(candidate.url.as_str())
                },
                Some(&source_ref),
                actor_id,
                sender_login,
                &event_summary,
            )
            .await?;
            Some(card_id)
        }
        None => {
            row.reply_error = Some("No workspace user is available to own a task card".to_string());
            None
        }
    };
    if let Some(card_id) = card {
        let updated = sqlx::query_as::<_, RequestRow>(&format!(
            "UPDATE github_requests SET state = 'linked', linked_task_card_id = $3, \
                updated_at = now() WHERE id = $1 AND organization_id = $2 \
             RETURNING {REQUEST_COLUMNS}"
        ))
        .bind(row.id)
        .bind(repo.organization_id)
        .bind(card_id)
        .fetch_one(&mut *tx)
        .await?;
        row = updated;
    } else {
        let updated = sqlx::query_as::<_, RequestRow>(&format!(
            "UPDATE github_requests SET state = 'needs_you', \
                reply_error = COALESCE(reply_error, $3), updated_at = now() \
             WHERE id = $1 AND organization_id = $2 RETURNING {REQUEST_COLUMNS}"
        ))
        .bind(row.id)
        .bind(repo.organization_id)
        .bind("No workspace user is available to own a task card")
        .fetch_one(&mut *tx)
        .await?;
        row = updated;
    }
    tx.commit().await?;

    if let Some(card_id) = row.linked_task_card_id {
        let key: Option<String> = sqlx::query_scalar(
            "SELECT key FROM project_task_cards WHERE id = $1 AND organization_id = $2",
        )
        .bind(card_id)
        .bind(repo.organization_id)
        .fetch_optional(&state.db)
        .await
        .ok()
        .flatten();
        let title = match &key {
            Some(key) => format!("New GitHub request: {key}"),
            None => format!("New GitHub request: {}", candidate.title),
        };
        let body = format!(
            "@{sender_login} asked from {} ({}). Delivery {delivery_id}.",
            repo.full_name,
            match candidate.comment_id {
                Some(comment_id) => format!("comment {comment_id}"),
                None => format!("{} #{}", candidate.kind.replace('_', " "), candidate.number),
            }
        );
        let _ = add_notification(
            state,
            repo.organization_id,
            NewNotification {
                source: "github",
                severity: "info",
                kind: "needs_you",
                title: title.chars().take(200).collect(),
                body: body.chars().take(1000).collect(),
                project_id: Some(repo.project_id),
                task_id: None,
                session_id: None,
                approval_id: None,
                workspace_id: None,
                entity_type: Some("task".to_string()),
                entity_id: Some(card_id.to_string()),
                assigned_user_id: None,
                mentioned_user_ids: Vec::new(),
            },
        )
        .await;
        state.realtime.publish_to(
            repo.organization_id,
            "task:updated",
            Some(card_id.to_string()),
            Some(json!({
                "event": "github_request_created",
                "requestId": row.id,
                "taskCardId": card_id,
            })),
        );
    }
    audit_webhook_action(
        state,
        repo.organization_id,
        "github:request:create",
        "github_request",
        row.id.to_string(),
        "success",
        format!(
            "Created GitHub request from {} #{} by @{sender_login} (delivery={delivery_id}, card={})",
            repo.full_name,
            candidate.number,
            row.linked_task_card_id
                .map(|id| id.to_string())
                .unwrap_or_else(|| "none".to_string())
        ),
    )
    .await;
    Ok(Some(row))
}

pub async fn handle_github_webhook(
    state: &AppState,
    event: &str,
    delivery_id: &str,
    payload: &Value,
    affected: &mut BTreeSet<Uuid>,
) {
    if !matches!(
        event,
        "issues" | "pull_request" | "issue_comment" | "pull_request_review_comment"
    ) {
        return;
    }
    let repo_full_name = json_string(
        payload
            .get("repository")
            .and_then(|repo| repo.get("full_name")),
    );
    let repo_lower = repo_full_name.trim().to_lowercase();
    if repo_lower.is_empty() {
        return;
    }
    let repos: Vec<RepoMatch> = sqlx::query_as::<_, RepoMatch>(
        "SELECT id, organization_id, project_id, full_name FROM repositories \
         WHERE lower(full_name) = lower($1) ORDER BY created_at ASC, id ASC",
    )
    .bind(&repo_lower)
    .fetch_all(&state.db)
    .await
    .unwrap_or_default();
    if repos.is_empty() {
        return;
    }
    for repo in &repos {
        affected.insert(repo.organization_id);
    }
    let Some(candidate) = extract_candidate(event, payload, &repo_lower) else {
        return;
    };
    let sender = payload.get("sender").filter(|value| !value.is_null());
    let sender_login = match sender
        .and_then(|value| value.get("login"))
        .and_then(Value::as_str)
    {
        Some(login) => normalize_login(login),
        None => return,
    };
    let sender_type = sender
        .map(|value| json_string(value.get("type")))
        .unwrap_or_default();
    let sender_id = sender.and_then(|value| json_i64(value.get("id")));

    for repo in &repos {
        let settings = match load_settings(state, repo.organization_id).await {
            Ok(row) => row.unwrap_or_default(),
            Err(error) => {
                tracing::warn!(%error, "failed to load GitHub connector settings");
                continue;
            }
        };
        if !settings.enabled {
            continue;
        }
        if !sender_allowed(&sender_login, &settings.allowed_users) {
            continue;
        }
        if sender_is_ignored(&sender_type, &sender_login, &settings) {
            continue;
        }
        if !candidate_triggers(&candidate, &settings) {
            continue;
        }
        let row = match record_incoming_request(
            state,
            repo,
            &candidate,
            &sender_login,
            sender_id,
            delivery_id,
        )
        .await
        {
            Ok(Some(row)) => row,
            Ok(None) => continue,
            Err(error) => {
                tracing::warn!(%error, repo = %repo.full_name, "failed to record GitHub request");
                continue;
            }
        };
        if let Some(card_id) = row.linked_task_card_id {
            let card_key: Option<String> = sqlx::query_scalar(
                "SELECT key FROM project_task_cards WHERE id = $1 AND organization_id = $2",
            )
            .bind(card_id)
            .bind(repo.organization_id)
            .fetch_optional(&state.db)
            .await
            .ok()
            .flatten();
            if let Some(card_key) = card_key {
                let workspace_url = effective_workspace_url(settings.workspace_url.as_deref());
                let outcome =
                    send_reply(state, &row, card_id, &card_key, workspace_url.as_deref()).await;
                if let Err(error) = record_reply_outcome(state, &row, &outcome).await {
                    tracing::warn!(%error, request_id = %row.id, "failed to record GitHub reply outcome");
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Outbound reply
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub(crate) struct ReplyOutcome {
    pub(crate) ok: bool,
    pub(crate) comment_id: Option<i64>,
    pub(crate) comment_url: Option<String>,
    pub(crate) error: Option<String>,
}

async fn resolve_github_credentials(
    state: &AppState,
    organization_id: Uuid,
) -> (Option<String>, String) {
    let row = match integrations::load_integration(state, organization_id, "github").await {
        Ok(row) => row,
        Err(error) => {
            tracing::warn!(%error, "failed to load GitHub integration");
            None
        }
    };
    let token = row
        .as_ref()
        .and_then(integrations::effective_secret)
        .or_else(|| integrations::env_secret_for("github"))
        .or_else(repositories::github_token);
    let base = row
        .as_ref()
        .and_then(|row| row.endpoint_url.as_deref())
        .and_then(sanitize_http_url)
        .unwrap_or_else(|| DEFAULT_GITHUB_API.to_string());
    (token, base.trim_end_matches('/').to_string())
}

pub(crate) fn effective_workspace_url(configured: Option<&str>) -> Option<String> {
    if let Some(url) = configured.and_then(sanitize_http_url) {
        return Some(url.trim_end_matches('/').to_string());
    }
    let from_env = std::env::var("KEPLER_PUBLIC_URL")
        .ok()
        .and_then(|value| sanitize_http_url(&value));
    from_env.map(|url| url.trim_end_matches('/').to_string())
}

fn task_link(workspace_url: Option<&str>, card_id: Uuid) -> Option<String> {
    let base = workspace_url?;
    let mut parsed = reqwest::Url::parse(base).ok()?;
    if parsed.scheme() != "http" && parsed.scheme() != "https" {
        return None;
    }
    let base_path = parsed.path().trim_end_matches('/').to_string();
    parsed.set_path(&format!("{base_path}/tasks/{card_id}"));
    Some(parsed.to_string())
}

/// The reply body contains only the generated board key and a validated Kepler link, so
/// untrusted issue or comment text never reaches GitHub as markup.
pub(crate) fn build_reply_message(
    card_key: &str,
    card_id: Uuid,
    workspace_url: Option<&str>,
) -> String {
    let safe_key: String = card_key
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric() || *ch == '-')
        .take(40)
        .collect();
    match task_link(workspace_url, card_id) {
        Some(url) => format!(
            "Kepler created task {safe_key} for this request.\n\n[Open task in Kepler]({url})"
        ),
        None => format!("Kepler created task {safe_key} for this request."),
    }
}

fn valid_repo_slug(full_name: &str) -> bool {
    let mut parts = full_name.split('/');
    let (Some(owner), Some(name), None) = (parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    let valid = |part: &str| {
        !part.is_empty()
            && part.len() <= 100
            && part != "."
            && part != ".."
            && part
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '.' | '-'))
    };
    valid(owner) && valid(name)
}

fn redact_reply_error(message: &str, token: &str) -> String {
    let without_token = repositories::redact_token(message, Some(token));
    redact_secrets(&without_token).chars().take(500).collect()
}

pub(crate) async fn post_issue_comment(
    client: &reqwest::Client,
    api_base: &str,
    token: &str,
    repo_full_name: &str,
    number: i32,
    body: &str,
) -> ReplyOutcome {
    if token.trim().is_empty() {
        return ReplyOutcome {
            ok: false,
            comment_id: None,
            comment_url: None,
            error: Some("GitHub token is not configured".to_string()),
        };
    }
    if !valid_repo_slug(repo_full_name) || number <= 0 {
        return ReplyOutcome {
            ok: false,
            comment_id: None,
            comment_url: None,
            error: Some("Invalid GitHub repository or issue number".to_string()),
        };
    }
    let url = format!(
        "{}/repos/{}/issues/{}/comments",
        api_base.trim_end_matches('/'),
        repo_full_name,
        number
    );
    let response = client
        .post(&url)
        .header("Accept", "application/vnd.github+json")
        .header("User-Agent", "AutCir-DevOps-Command-Center/1.0")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .bearer_auth(token)
        .json(&json!({ "body": body }))
        .send()
        .await;
    match response {
        Ok(response) => {
            let status = response.status();
            let text = response.text().await.unwrap_or_default();
            if !status.is_success() {
                let detail = serde_json::from_str::<Value>(&text)
                    .ok()
                    .and_then(|parsed| {
                        parsed
                            .get("message")
                            .and_then(Value::as_str)
                            .map(str::to_string)
                    })
                    .unwrap_or_default();
                let message = if detail.is_empty() {
                    format!("GitHub API error ({})", status.as_u16())
                } else {
                    format!("GitHub API error ({}): {detail}", status.as_u16())
                };
                return ReplyOutcome {
                    ok: false,
                    comment_id: None,
                    comment_url: None,
                    error: Some(redact_reply_error(&message, token)),
                };
            }
            let parsed = serde_json::from_str::<Value>(&text).unwrap_or(Value::Null);
            let comment_id = parsed.get("id").and_then(Value::as_i64);
            let comment_url = parsed
                .get("html_url")
                .and_then(Value::as_str)
                .and_then(sanitize_http_url);
            ReplyOutcome {
                ok: true,
                comment_id,
                comment_url,
                error: None,
            }
        }
        Err(error) => ReplyOutcome {
            ok: false,
            comment_id: None,
            comment_url: None,
            error: Some(redact_reply_error(
                &format!("GitHub reply request failed: {error}"),
                token,
            )),
        },
    }
}

async fn send_reply(
    state: &AppState,
    request: &RequestRow,
    card_id: Uuid,
    card_key: &str,
    workspace_url: Option<&str>,
) -> ReplyOutcome {
    let (token, api_base) = resolve_github_credentials(state, request.organization_id).await;
    let Some(token) = token else {
        return ReplyOutcome {
            ok: false,
            comment_id: None,
            comment_url: None,
            error: Some("GitHub token is not configured".to_string()),
        };
    };
    let client = match reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(10))
        .redirect(reqwest::redirect::Policy::none())
        .build()
    {
        Ok(client) => client,
        Err(_) => {
            return ReplyOutcome {
                ok: false,
                comment_id: None,
                comment_url: None,
                error: Some("Could not create the GitHub HTTP client".to_string()),
            }
        }
    };
    let message = build_reply_message(card_key, card_id, workspace_url);
    post_issue_comment(
        &client,
        &api_base,
        &token,
        &request.repository_full_name,
        request.number,
        &message,
    )
    .await
}

async fn record_reply_outcome(
    state: &AppState,
    request: &RequestRow,
    outcome: &ReplyOutcome,
) -> anyhow::Result<RequestRow> {
    let now = Utc::now();
    let row = sqlx::query_as::<_, RequestRow>(&format!(
        "UPDATE github_requests SET \
            reply_comment_id = CASE WHEN $3 THEN $4 ELSE reply_comment_id END, \
            reply_comment_url = CASE WHEN $3 THEN $5 ELSE reply_comment_url END, \
            reply_error = $6, reply_attempted_at = $7, \
            replied_at = CASE WHEN $3 THEN $8 ELSE replied_at END, updated_at = now() \
         WHERE id = $1 AND organization_id = $2 RETURNING {REQUEST_COLUMNS}"
    ))
    .bind(request.id)
    .bind(request.organization_id)
    .bind(outcome.ok)
    .bind(outcome.comment_id)
    .bind(outcome.comment_url.as_deref())
    .bind(outcome.error.as_deref())
    .bind(now)
    .bind(if outcome.ok { Some(now) } else { None })
    .fetch_one(&state.db)
    .await?;
    if outcome.ok {
        audit_webhook_action(
            state,
            request.organization_id,
            "github:request:reply",
            "github_request",
            request.id.to_string(),
            "success",
            format!(
                "Posted GitHub reply comment on {} #{}",
                request.repository_full_name, request.number
            ),
        )
        .await;
    } else {
        tracing::warn!(
            request_id = %request.id,
            "GitHub reply comment not posted: {}",
            outcome
                .error
                .as_deref()
                .unwrap_or("GitHub reply failed")
        );
    }
    Ok(row)
}

async fn audit_action(
    state: &AppState,
    context: &AuthContext,
    action: &str,
    resource_type: &str,
    resource_id: String,
    outcome: &'static str,
    details: String,
) {
    let entry = NewAudit {
        actor_user_id: Some(context.user.id),
        actor_email: context.user.email.clone(),
        actor_role: context.role.as_str().to_string(),
        action: action.to_string(),
        resource_type: resource_type.to_string(),
        resource_id: Some(resource_id),
        outcome,
        details,
    };
    audit_best_effort(&state.db, context.organization.id, entry).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(mention: &str, assignee: Option<&str>) -> SettingsRow {
        SettingsRow {
            enabled: true,
            allowed_users: vec!["alice".to_string()],
            trigger_mention: mention.to_string(),
            trigger_assignee: assignee.map(str::to_string),
            workspace_url: None,
            updated_at: Utc::now(),
        }
    }

    #[test]
    fn mention_detection_respects_login_boundaries_and_case() {
        assert!(contains_mention("Please @kepler look", "kepler"));
        assert!(contains_mention("@Kepler", "kepler"));
        assert!(contains_mention("hi @kepler!", "kepler"));
        assert!(!contains_mention("mail@kepler.dev", "kepler"));
        assert!(!contains_mention("@kepler_bot", "kepler"));
        assert!(!contains_mention("@kepler-2", "kepler"));
        assert!(!contains_mention("@kepler", ""));
        assert!(contains_mention("@kepler @kepler", "kepler"));
    }

    #[test]
    fn allowlist_and_bot_filters_fail_closed() {
        let config = settings("kepler", Some("kepler-bot"));
        assert!(sender_allowed("alice", &config.allowed_users));
        assert!(sender_allowed("ALICE", &config.allowed_users));
        assert!(!sender_allowed("bob", &config.allowed_users));
        assert!(!sender_allowed("alice", &[]));
        assert!(sender_is_ignored("Bot", "dependabot", &config));
        assert!(sender_is_ignored("User", "renovate[bot]", &config));
        assert!(sender_is_ignored("User", "kepler", &config));
        assert!(sender_is_ignored("User", "kepler-bot", &config));
        assert!(!sender_is_ignored("User", "alice", &config));
    }

    #[test]
    fn triggers_use_mention_or_configured_assignment() {
        let config = settings("kepler", Some("kepler-bot"));
        let payload = json!({
            "action": "opened",
            "issue": {
                "number": 7,
                "title": "Fix build",
                "body": "please @kepler check this",
                "html_url": "https://github.com/acme/app/issues/7",
                "assignees": []
            }
        });
        let candidate = extract_candidate("issues", &payload, "acme/app").expect("candidate");
        assert!(candidate_triggers(&candidate, &config));

        let payload = json!({
            "action": "assigned",
            "issue": {
                "number": 8,
                "title": "No mention",
                "body": "",
                "html_url": "https://github.com/acme/app/issues/8",
                "assignees": [{"login": "Kepler-Bot"}]
            }
        });
        let candidate = extract_candidate("issues", &payload, "acme/app").expect("candidate");
        assert!(candidate_triggers(&candidate, &config));

        let payload = json!({
            "action": "opened",
            "issue": {
                "number": 9,
                "title": "No mention",
                "body": "",
                "html_url": "https://github.com/acme/app/issues/9",
                "assignees": []
            }
        });
        let candidate = extract_candidate("issues", &payload, "acme/app").expect("candidate");
        assert!(!candidate_triggers(&candidate, &config));
    }

    #[test]
    fn comments_trigger_only_on_a_mention_in_the_comment() {
        let config = settings("kepler", None);
        let payload = json!({
            "action": "created",
            "comment": {
                "id": 55,
                "body": "hey @kepler please handle this",
                "html_url": "https://github.com/acme/app/issues/4#issuecomment-55"
            },
            "issue": {
                "number": 4,
                "title": "Issue title",
                "body": "@kepler in the issue body only",
                "html_url": "https://github.com/acme/app/issues/4"
            }
        });
        let candidate =
            extract_candidate("issue_comment", &payload, "acme/app").expect("candidate");
        assert_eq!(candidate.kind, "comment");
        assert_eq!(candidate.comment_id, Some(55));
        assert_eq!(candidate.idempotency_key, "issue_comment:acme/app:55");
        assert!(candidate_triggers(&candidate, &config));

        let mut without_mention = payload.clone();
        without_mention["comment"]["body"] = json!("no handle here");
        let candidate =
            extract_candidate("issue_comment", &without_mention, "acme/app").expect("candidate");
        assert!(!candidate_triggers(&candidate, &config));
    }

    #[test]
    fn unsupported_actions_are_ignored() {
        let payload = json!({
            "action": "closed",
            "issue": { "number": 1, "title": "x", "body": "@kepler", "html_url": "https://github.com/a/b/issues/1" }
        });
        assert!(extract_candidate("issues", &payload, "a/b").is_none());
    }

    #[test]
    fn outbound_reply_contains_only_generated_text_and_validated_link() {
        let id = Uuid::parse_str("00000000-0000-0000-0000-000000000001").unwrap();
        let message = build_reply_message("APP-12", id, Some("https://kepler.example/"));
        assert!(message.contains("Kepler created task APP-12 for this request."));
        assert!(message.contains("[Open task in Kepler](https://kepler.example/tasks/00000000-0000-0000-0000-000000000001)"));
        assert!(!message.contains("@"));
        let plain = build_reply_message("APP-12", id, None);
        assert!(!plain.contains("http"));
        let cleaned = build_reply_message("APP-12<script>", id, Some("javascript:alert(1)"));
        assert!(!cleaned.contains('<'));
        assert!(!cleaned.contains('>'));
        assert!(!cleaned.contains("javascript"));
    }

    #[test]
    fn workspace_url_validation_rejects_unsafe_schemes_and_credentials() {
        assert_eq!(
            sanitize_workspace_url("https://kepler.example/")
                .unwrap()
                .as_deref(),
            Some("https://kepler.example")
        );
        assert!(sanitize_workspace_url("javascript:alert(1)").is_err());
        assert!(sanitize_workspace_url("https://user:pass@kepler.example").is_err());
        assert_eq!(sanitize_workspace_url("  ").unwrap(), None);
    }

    #[test]
    fn request_body_includes_requester_and_source_link() {
        let payload = json!({
            "action": "opened",
            "issue": {
                "number": 12,
                "title": "Broken build",
                "body": "@kepler fix it",
                "html_url": "https://github.com/acme/app/issues/12",
                "assignees": []
            }
        });
        let candidate = extract_candidate("issues", &payload, "acme/app").expect("candidate");
        let description = request_body_for_card(&candidate, "acme/app", "alice");
        assert!(description.contains("Requested by @alice on GitHub (acme/app)."));
        assert!(description.contains("Source: https://github.com/acme/app/issues/12"));
        assert!(description.contains("@kepler fix it"));
    }
}
