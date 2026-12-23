//! Hub phase A: a thin session hook records every Herdr pane as a live Kepler agent.
//! `herdr_sessions` stays the one live record; this module adds the start, heartbeat, end and
//! list routes used by the hook and exposes the effective state (working, idle, blocked, done,
//! offline) without creating a second registry.

use axum::{
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::FromRow;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{
    api::auth::{node_error, require_auth},
    error::ApiError,
    governance::can_access_project_id,
    herdr::sessions::effective_agent_state,
    state::AppState,
};

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/v1/herdr/sessions",
            get(list_sessions).post(start_session),
        )
        .route("/api/v1/herdr/sessions/{pane_id}", get(get_session))
        .route(
            "/api/v1/herdr/sessions/{pane_id}/heartbeat",
            post(heartbeat_session),
        )
        .route("/api/v1/herdr/sessions/{pane_id}/end", post(end_session))
        .route(
            "/api/v1/agents/sessions/herdr",
            get(list_sessions_agents_alias),
        )
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct HerdrAgentSession {
    pub id: String,
    #[serde(rename = "paneId")]
    pub pane_id: String,
    pub name: String,
    #[serde(rename = "projectId", skip_serializing_if = "Option::is_none")]
    pub project_id: Option<Uuid>,
    #[serde(rename = "cliId")]
    pub cli_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    pub state: String,
    #[serde(rename = "lastHeartbeatAt", skip_serializing_if = "Option::is_none")]
    pub last_heartbeat_at: Option<DateTime<Utc>>,
    #[serde(rename = "lastActivityAt", skip_serializing_if = "Option::is_none")]
    pub last_activity_at: Option<DateTime<Utc>>,
    #[serde(
        rename = "agentRegistrationId",
        skip_serializing_if = "Option::is_none"
    )]
    pub agent_registration_id: Option<Uuid>,
    #[serde(rename = "workingDirectory")]
    pub working_directory: String,
    #[serde(rename = "createdAt")]
    pub created_at: DateTime<Utc>,
    #[serde(rename = "updatedAt")]
    pub updated_at: DateTime<Utc>,
    #[serde(rename = "endedAt", skip_serializing_if = "Option::is_none")]
    pub ended_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct HerdrAgentSessionResponse {
    pub session: HerdrAgentSession,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct HerdrAgentSessionListResponse {
    pub sessions: Vec<HerdrAgentSession>,
}

#[derive(Debug, Default, Deserialize, ToSchema)]
pub struct HerdrAgentStartPayload {
    #[serde(rename = "paneId", alias = "pane_id")]
    pub pane_id: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub alias: Option<String>,
    #[serde(rename = "projectId", alias = "project_id")]
    pub project_id: Option<String>,
    #[serde(rename = "cliId", alias = "cli_id")]
    pub cli_id: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub state: Option<String>,
    #[serde(rename = "agentRegistrationId", alias = "agent_registration_id")]
    pub agent_registration_id: Option<String>,
    #[serde(rename = "workingDirectory", alias = "working_directory")]
    pub working_directory: Option<String>,
    #[serde(rename = "verticalId", alias = "vertical_id")]
    pub vertical_id: Option<String>,
}

#[derive(Debug, Default, Deserialize, ToSchema)]
pub struct HerdrAgentHeartbeatPayload {
    #[serde(default)]
    pub state: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub alias: Option<String>,
}

#[derive(Debug, Default, Deserialize, ToSchema)]
pub struct HerdrAgentEndPayload {
    #[serde(default)]
    pub state: Option<String>,
}

#[derive(Debug, FromRow)]
struct AgentRow {
    id: String,
    pane_id: String,
    title: String,
    project_id: Option<Uuid>,
    cli_id: String,
    model: Option<String>,
    state: String,
    last_heartbeat_at: Option<DateTime<Utc>>,
    last_activity_at: Option<DateTime<Utc>>,
    agent_registration_id: Option<Uuid>,
    working_directory: String,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
    stopped_at: Option<DateTime<Utc>>,
}

const AGENT_COLUMNS: &str = "id, pane_id, title, project_id, cli_id, model, state, \
    last_heartbeat_at, last_activity_at, agent_registration_id, working_directory, created_at, \
    updated_at, stopped_at";

impl AgentRow {
    fn into_dto(self) -> HerdrAgentSession {
        let state = if self.stopped_at.is_some() {
            "offline".to_string()
        } else {
            effective_agent_state(&self.state, self.last_heartbeat_at).to_string()
        };
        HerdrAgentSession {
            id: self.id,
            pane_id: self.pane_id,
            name: self.title,
            project_id: self.project_id,
            cli_id: self.cli_id,
            model: self.model,
            state,
            last_heartbeat_at: self.last_heartbeat_at,
            last_activity_at: self.last_activity_at,
            agent_registration_id: self.agent_registration_id,
            working_directory: self.working_directory,
            created_at: self.created_at,
            updated_at: self.updated_at,
            ended_at: self.stopped_at,
        }
    }
}

fn text(value: Option<&str>, max: usize) -> Option<String> {
    value
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(|item| item.chars().take(max).collect())
}

fn mapped_state(input: Option<&str>) -> &'static str {
    match input
        .unwrap_or("working")
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "idle" => "idle",
        "blocked" | "awaiting_input" => "awaiting_input",
        "done" | "completed" => "completed",
        "offline" | "disconnected" => "disconnected",
        _ => "running",
    }
}

async fn project_for_request(
    state: &AppState,
    context: &crate::auth::AuthContext,
    raw: Option<&str>,
) -> Result<Option<Uuid>, Response> {
    let Some(raw) = raw.map(str::trim).filter(|value| !value.is_empty()) else {
        return Ok(None);
    };
    let project_id = raw
        .parse::<Uuid>()
        .map_err(|_| node_error(StatusCode::BAD_REQUEST, "projectId must be a UUID"))?;
    let row: Option<(Uuid,)> =
        sqlx::query_as("SELECT id FROM projects WHERE id = $1 AND organization_id = $2")
            .bind(project_id)
            .bind(context.organization.id)
            .fetch_optional(&state.db)
            .await
            .map_err(|error| ApiError::internal(error).into_response())?;
    if row.is_none() {
        return Err(node_error(StatusCode::NOT_FOUND, "Project not found"));
    }
    if !can_access_project_id(state, context, Some(project_id)).await {
        return Err(node_error(
            StatusCode::FORBIDDEN,
            "Access denied: you are not assigned to this project",
        ));
    }
    Ok(Some(project_id))
}

async fn registration_for_request(
    state: &AppState,
    context: &crate::auth::AuthContext,
    raw: Option<&str>,
) -> Result<Option<Uuid>, Response> {
    let Some(raw) = raw.map(str::trim).filter(|value| !value.is_empty()) else {
        return Ok(None);
    };
    let id = raw.parse::<Uuid>().map_err(|_| {
        node_error(
            StatusCode::BAD_REQUEST,
            "agentRegistrationId must be a UUID",
        )
    })?;
    let exists: Option<i32> = sqlx::query_scalar(
        "SELECT 1 FROM agent_registrations WHERE id = $1 AND organization_id = $2",
    )
    .bind(id)
    .bind(context.organization.id)
    .fetch_optional(&state.db)
    .await
    .map_err(|error| ApiError::internal(error).into_response())?;
    if exists.is_none() {
        return Err(node_error(
            StatusCode::BAD_REQUEST,
            "agentRegistrationId is not an agent of this organization",
        ));
    }
    Ok(Some(id))
}

async fn load_agent_row(
    state: &AppState,
    organization_id: Uuid,
    session_id: &str,
) -> anyhow::Result<Option<AgentRow>> {
    sqlx::query_as::<_, AgentRow>(&format!(
        "SELECT {AGENT_COLUMNS} FROM herdr_sessions WHERE organization_id = $1 AND id = $2"
    ))
    .bind(organization_id)
    .bind(session_id)
    .fetch_optional(&state.db)
    .await
    .map_err(anyhow::Error::from)
}

async fn load_for_pane(
    state: &AppState,
    organization_id: Uuid,
    pane_id: &str,
) -> anyhow::Result<Option<AgentRow>> {
    sqlx::query_as::<_, AgentRow>(&format!(
        "SELECT {AGENT_COLUMNS} FROM herdr_sessions \
         WHERE organization_id = $1 AND pane_id = $2 \
         ORDER BY (stopped_at IS NULL) DESC, created_at DESC, id DESC LIMIT 1"
    ))
    .bind(organization_id)
    .bind(pane_id)
    .fetch_optional(&state.db)
    .await
    .map_err(anyhow::Error::from)
}

#[utoipa::path(
    post,
    path = "/api/v1/herdr/sessions",
    tag = "herdr",
    request_body = HerdrAgentStartPayload,
    responses(
        (status = 200, description = "Session agent recorded", body = HerdrAgentSessionResponse),
        (status = 400, description = "Validation error", body = crate::api::auth::NodeErrorBody),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "Project not found", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn start_session(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<HerdrAgentStartPayload>,
) -> Response {
    let context = match require_auth(&state, &headers).await {
        Ok(context) => context,
        Err(_) => return node_error(StatusCode::UNAUTHORIZED, "Authentication required"),
    };
    if !context.role.can_create_project() {
        return node_error(
            StatusCode::FORBIDDEN,
            "Insufficient role permissions (runs:manage required)",
        );
    }
    let Some(pane_id) = text(payload.pane_id.as_deref(), 120) else {
        return node_error(StatusCode::BAD_REQUEST, "paneId is required");
    };
    let project_id =
        match project_for_request(&state, &context, payload.project_id.as_deref()).await {
            Ok(project_id) => project_id,
            Err(response) => return response,
        };
    let agent_registration_id =
        match registration_for_request(&state, &context, payload.agent_registration_id.as_deref())
            .await
        {
            Ok(id) => id,
            Err(response) => return response,
        };
    let cli_id = text(payload.cli_id.as_deref(), 80).unwrap_or_else(|| "unknown".to_string());
    let cli_name = crate::herdr::catalog::find_cli(&cli_id)
        .map(|profile| profile.name.to_string())
        .unwrap_or_else(|| cli_id.clone());
    let name = text(payload.name.as_deref(), 160)
        .or_else(|| text(payload.alias.as_deref(), 160))
        .unwrap_or_else(|| format!("Herdr {pane_id}"));
    let model = text(payload.model.as_deref(), 160);
    let working_directory = text(payload.working_directory.as_deref(), 1024).unwrap_or_default();
    let vertical_id = text(payload.vertical_id.as_deref(), 80);
    let db_state = mapped_state(payload.state.as_deref());
    let now = Utc::now();

    let existing: Result<Option<String>, _> = sqlx::query_scalar(
        "SELECT id FROM herdr_sessions WHERE organization_id = $1 AND pane_id = $2 AND stopped_at IS NULL ORDER BY created_at DESC, id DESC LIMIT 1",
    )
    .bind(context.organization.id)
    .bind(&pane_id)
    .fetch_optional(&state.db)
    .await;
    let existing = match existing {
        Ok(existing) => existing,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let had_existing = existing.is_some();
    let session_id = existing.unwrap_or_else(|| {
        let id = Uuid::new_v4().simple().to_string();
        format!("hs-{}", &id[..8])
    });
    let write = if had_existing {
        sqlx::query(
            "UPDATE herdr_sessions SET cli_id = $3, cli_name = $4, title = $5, project_id = $6, \
             vertical_id = COALESCE($7, vertical_id), agent_registration_id = $8, model = $9, \
             working_directory = $10, state = $11, last_activity_at = $12, \
             last_heartbeat_at = $12, stopped_at = NULL, updated_at = $12 \
             WHERE organization_id = $1 AND id = $2",
        )
        .bind(context.organization.id)
        .bind(&session_id)
        .bind(&cli_id)
        .bind(&cli_name)
        .bind(&name)
        .bind(project_id)
        .bind(vertical_id.as_deref())
        .bind(agent_registration_id)
        .bind(model.as_deref())
        .bind(&working_directory)
        .bind(db_state)
        .bind(now)
        .execute(&state.db)
        .await
    } else {
        sqlx::query(
            "INSERT INTO herdr_sessions \
             (organization_id, id, pane_id, cli_id, cli_name, title, project_id, vertical_id, \
              agent_registration_id, model, working_directory, state, execution_mode, \
              last_activity_at, last_heartbeat_at, created_by, created_at, updated_at) \
             VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,'live_herdr_cli',$13,$13,$14,$13,$13)",
        )
        .bind(context.organization.id)
        .bind(&session_id)
        .bind(&pane_id)
        .bind(&cli_id)
        .bind(&cli_name)
        .bind(&name)
        .bind(project_id)
        .bind(vertical_id.as_deref())
        .bind(agent_registration_id)
        .bind(model.as_deref())
        .bind(&working_directory)
        .bind(db_state)
        .bind(now)
        .bind(&context.user.email)
        .execute(&state.db)
        .await
    };
    if let Err(error) = write {
        return ApiError::internal(error).into_response();
    }
    let row = match load_agent_row(&state, context.organization.id, &session_id).await {
        Ok(Some(row)) => row,
        Ok(None) => return node_error(StatusCode::NOT_FOUND, "Session not found after write"),
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let session = row.into_dto();
    let _ = state.realtime.publish_to(
        context.organization.id,
        "herdr:session",
        session
            .project_id
            .map(|id| format!("project:{id}"))
            .or_else(|| Some("herdr".to_string())),
        Some(json!({ "action": "started", "session": session })),
    );
    Json(HerdrAgentSessionResponse { session }).into_response()
}

#[utoipa::path(
    post,
    path = "/api/v1/herdr/sessions/{pane_id}/heartbeat",
    tag = "herdr",
    params(("pane_id" = String, Path, description = "Herdr pane id")),
    request_body = HerdrAgentHeartbeatPayload,
    responses(
        (status = 200, description = "Heartbeat recorded", body = HerdrAgentSessionResponse),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "Session not found", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn heartbeat_session(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(pane_id): Path<String>,
    Json(payload): Json<HerdrAgentHeartbeatPayload>,
) -> Response {
    let context = match require_auth(&state, &headers).await {
        Ok(context) => context,
        Err(_) => return node_error(StatusCode::UNAUTHORIZED, "Authentication required"),
    };
    if !context.role.can_create_project() {
        return node_error(
            StatusCode::FORBIDDEN,
            "Insufficient role permissions (runs:manage required)",
        );
    }
    let row = match load_for_pane(&state, context.organization.id, &pane_id).await {
        Ok(Some(row)) => row,
        Ok(None) => return node_error(StatusCode::NOT_FOUND, "Herdr session not found"),
        Err(error) => return ApiError::internal(error).into_response(),
    };
    if let Some(project_id) = row.project_id {
        if !can_access_project_id(&state, &context, Some(project_id)).await {
            return node_error(
                StatusCode::FORBIDDEN,
                "Access denied: you are not assigned to this project",
            );
        }
    }
    let db_state = mapped_state(payload.state.as_deref());
    let name = text(payload.name.as_deref(), 160).or_else(|| text(payload.alias.as_deref(), 160));
    let model = text(payload.model.as_deref(), 160);
    let now = Utc::now();
    if let Err(error) = sqlx::query(
        "UPDATE herdr_sessions SET state = $3, last_heartbeat_at = $4, last_activity_at = $4, \
         updated_at = $4, title = COALESCE($5, title), model = COALESCE($6, model) \
         WHERE organization_id = $1 AND id = $2",
    )
    .bind(context.organization.id)
    .bind(&row.id)
    .bind(db_state)
    .bind(now)
    .bind(name.as_deref())
    .bind(model.as_deref())
    .execute(&state.db)
    .await
    {
        return ApiError::internal(error).into_response();
    }
    let updated = match load_agent_row(&state, context.organization.id, &row.id).await {
        Ok(Some(row)) => row.into_dto(),
        Ok(None) => return node_error(StatusCode::NOT_FOUND, "Herdr session not found"),
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let _ = state.realtime.publish_to(
        context.organization.id,
        "herdr:session",
        updated
            .project_id
            .map(|id| format!("project:{id}"))
            .or_else(|| Some("herdr".to_string())),
        Some(json!({ "action": "heartbeat", "session": updated })),
    );
    Json(HerdrAgentSessionResponse { session: updated }).into_response()
}

#[utoipa::path(
    post,
    path = "/api/v1/herdr/sessions/{pane_id}/end",
    tag = "herdr",
    params(("pane_id" = String, Path, description = "Herdr pane id")),
    request_body = HerdrAgentEndPayload,
    responses(
        (status = 200, description = "Session ended", body = HerdrAgentSessionResponse),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "Session not found", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn end_session(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(pane_id): Path<String>,
    Json(payload): Json<HerdrAgentEndPayload>,
) -> Response {
    let context = match require_auth(&state, &headers).await {
        Ok(context) => context,
        Err(_) => return node_error(StatusCode::UNAUTHORIZED, "Authentication required"),
    };
    if !context.role.can_create_project() {
        return node_error(
            StatusCode::FORBIDDEN,
            "Insufficient role permissions (runs:manage required)",
        );
    }
    let row = match load_for_pane(&state, context.organization.id, &pane_id).await {
        Ok(Some(row)) => row,
        Ok(None) => return node_error(StatusCode::NOT_FOUND, "Herdr session not found"),
        Err(error) => return ApiError::internal(error).into_response(),
    };
    if let Some(project_id) = row.project_id {
        if !can_access_project_id(&state, &context, Some(project_id)).await {
            return node_error(
                StatusCode::FORBIDDEN,
                "Access denied: you are not assigned to this project",
            );
        }
    }
    let final_state = match payload
        .state
        .as_deref()
        .map(|value| value.trim().to_ascii_lowercase())
    {
        Some(value) if value == "done" || value == "completed" => "completed",
        _ => "stopped",
    };
    let now = Utc::now();
    if let Err(error) = sqlx::query(
        "UPDATE herdr_sessions SET state = $3, stopped_at = COALESCE(stopped_at, $4), \
         updated_at = $4 WHERE organization_id = $1 AND id = $2",
    )
    .bind(context.organization.id)
    .bind(&row.id)
    .bind(final_state)
    .bind(now)
    .execute(&state.db)
    .await
    {
        return ApiError::internal(error).into_response();
    }
    let updated = match load_agent_row(&state, context.organization.id, &row.id).await {
        Ok(Some(row)) => row.into_dto(),
        Ok(None) => return node_error(StatusCode::NOT_FOUND, "Herdr session not found"),
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let _ = state.realtime.publish_to(
        context.organization.id,
        "herdr:session",
        updated
            .project_id
            .map(|id| format!("project:{id}"))
            .or_else(|| Some("herdr".to_string())),
        Some(json!({ "action": "ended", "session": updated })),
    );
    Json(HerdrAgentSessionResponse { session: updated }).into_response()
}

#[utoipa::path(
    get,
    path = "/api/v1/herdr/sessions",
    tag = "herdr",
    responses(
        (status = 200, description = "Live and recent Herdr session agents", body = HerdrAgentSessionListResponse),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn list_sessions(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let context = match require_auth(&state, &headers).await {
        Ok(context) => context,
        Err(_) => return node_error(StatusCode::UNAUTHORIZED, "Authentication required"),
    };
    let rows = match sqlx::query_as::<_, AgentRow>(&format!(
        "SELECT {AGENT_COLUMNS} FROM herdr_sessions WHERE organization_id = $1 \
         ORDER BY COALESCE(last_heartbeat_at, created_at) DESC, id DESC LIMIT 200"
    ))
    .bind(context.organization.id)
    .fetch_all(&state.db)
    .await
    {
        Ok(rows) => rows,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let mut sessions = Vec::new();
    for row in rows {
        if let Some(project_id) = row.project_id {
            if !can_access_project_id(&state, &context, Some(project_id)).await {
                continue;
            }
        }
        sessions.push(row.into_dto());
    }
    Json(HerdrAgentSessionListResponse { sessions }).into_response()
}

#[utoipa::path(
    get,
    path = "/api/v1/agents/sessions/herdr",
    tag = "herdr",
    responses(
        (status = 200, description = "Live and recent Herdr session agents", body = HerdrAgentSessionListResponse),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn list_sessions_agents_alias(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Response {
    list_sessions(State(state), headers).await
}

#[utoipa::path(
    get,
    path = "/api/v1/herdr/sessions/{pane_id}",
    tag = "herdr",
    params(("pane_id" = String, Path, description = "Herdr pane id")),
    responses(
        (status = 200, description = "Session agent", body = HerdrAgentSessionResponse),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "Session not found", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn get_session(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(pane_id): Path<String>,
) -> Response {
    let context = match require_auth(&state, &headers).await {
        Ok(context) => context,
        Err(_) => return node_error(StatusCode::UNAUTHORIZED, "Authentication required"),
    };
    let row = match load_for_pane(&state, context.organization.id, &pane_id).await {
        Ok(Some(row)) => row,
        Ok(None) => return node_error(StatusCode::NOT_FOUND, "Herdr session not found"),
        Err(error) => return ApiError::internal(error).into_response(),
    };
    if let Some(project_id) = row.project_id {
        if !can_access_project_id(&state, &context, Some(project_id)).await {
            return node_error(
                StatusCode::FORBIDDEN,
                "Access denied: you are not assigned to this project",
            );
        }
    }
    Json(HerdrAgentSessionResponse {
        session: row.into_dto(),
    })
    .into_response()
}
