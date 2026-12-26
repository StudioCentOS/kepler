//! Brain stream thread reads (R5.3): sessions, turns, checkpoints and hunk state in
//! the Node shapes the renderer already speaks. Turns are synthesized from the chat
//! store (`orchestrator_turns`/`orchestrator_events`): tool traces and diff artifacts
//! from the old local loop are not in PostgreSQL and do not appear here.

use std::collections::HashMap;

use axum::{
    extract::{Path, State},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{
    api::auth::node_error,
    auth::AuthContext,
    brain::checkpoints::{self, CheckpointRecord},
    error::ApiError,
    state::AppState,
};

pub fn router() -> Router<AppState> {
    Router::new()
        // Pictures travel in the body as base64: five of them need more than the default 2 MB.
        .route(
            "/api/v1/brain/stream",
            post(stream_turn).layer(axum::extract::DefaultBodyLimit::max(STREAM_BODY_LIMIT)),
        )
        .route("/api/v1/brain/stream/sessions", get(list_stream_sessions))
        .route(
            "/api/v1/brain/stream/sessions/{session_id}/turns",
            get(list_stream_turns),
        )
        .route(
            "/api/v1/brain/stream/turns/{turn_id}/attachments/{attachment_id}",
            get(get_turn_attachment),
        )
        .route(
            "/api/v1/brain/stream/sessions/{session_id}",
            axum::routing::patch(patch_stream_session).delete(delete_stream_session),
        )
        .route(
            "/api/v1/brain/stream/sessions/{session_id}/fork",
            post(fork_stream_session),
        )
        .route(
            "/api/v1/brain/stream/sessions/{session_id}/stop",
            post(stop_stream_session),
        )
        .route(
            "/api/v1/brain/stream/sessions/{session_id}/checkpoints",
            get(list_session_checkpoints),
        )
        .route(
            "/api/v1/brain/stream/checkpoints/{checkpoint_id}/restore",
            post(restore_checkpoint_handler),
        )
        .route(
            "/api/v1/brain/stream/artifacts/hunk-status",
            post(update_hunk_status),
        )
}

async fn auth_or_node_error(
    state: &AppState,
    headers: &HeaderMap,
) -> Result<AuthContext, Response> {
    crate::api::auth::require_auth(state, headers)
        .await
        .map_err(|_| node_error(StatusCode::UNAUTHORIZED, "Authentication required"))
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

fn session_id_of(raw: &str) -> Option<String> {
    let trimmed: String = raw.trim().chars().take(80).collect();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed)
    }
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct SessionSummaryRecord {
    #[serde(rename = "sessionId")]
    pub session_id: String,
    #[serde(rename = "lastTurnAt")]
    pub last_turn_at: DateTime<Utc>,
    #[serde(rename = "turnCount")]
    pub turn_count: i64,
    pub preview: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    pub pinned: bool,
    #[serde(rename = "projectId", skip_serializing_if = "Option::is_none")]
    pub project_id: Option<Uuid>,
    /// Whether an answer is being written in it now.
    pub running: bool,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct SessionListResponse {
    pub sessions: Vec<SessionSummaryRecord>,
}

#[utoipa::path(
    get,
    path = "/api/v1/brain/stream/sessions",
    tag = "brain",
    responses(
        (status = 200, description = "Stream sessions", body = SessionListResponse),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody)
    )
)]
async fn load_stream_sessions(
    state: &AppState,
    organization_id: Uuid,
    visible: Option<Vec<Uuid>>,
) -> anyhow::Result<Vec<SessionSummaryRecord>> {
    #[derive(sqlx::FromRow)]
    struct Row {
        session_id: String,
        last_at: DateTime<Utc>,
        cnt: i64,
        project_id: Option<Uuid>,
        custom_title: Option<String>,
        pinned: Option<bool>,
        first_prompt: Option<String>,
    }
    let rows = sqlx::query_as::<_, Row>(
        r#"
        SELECT t.conversation_id AS session_id,
               MAX(t.created_at) AS last_at,
               COUNT(*) AS cnt,
               (array_agg(t.project_id ORDER BY t.created_at DESC))[1] AS project_id,
               m.title AS custom_title,
               m.pinned AS pinned,
               (SELECT t2.content FROM orchestrator_turns t2
                 WHERE t2.organization_id = $1 AND t2.conversation_id = t.conversation_id
                   AND t2.role = 'user'
                 ORDER BY t2.created_at ASC, t2.id ASC LIMIT 1) AS first_prompt
        FROM orchestrator_turns t
        LEFT JOIN brain_conversations m
          ON m.organization_id = t.organization_id AND m.session_id = t.conversation_id
        WHERE t.organization_id = $1
          AND t.conversation_id IS NOT NULL
          AND NOT COALESCE(m.archived, false)
          AND ($2::uuid[] IS NULL OR NOT EXISTS (
            SELECT 1 FROM orchestrator_turns h WHERE h.organization_id = $1 AND h.conversation_id = t.conversation_id
              AND h.project_id IS NOT NULL AND NOT (h.project_id = ANY($2))))
        GROUP BY t.conversation_id, m.title, m.pinned
        ORDER BY m.pinned DESC NULLS LAST, last_at DESC
        LIMIT 60
        "#,
    )
    .bind(organization_id)
    .bind(visible)
    .fetch_all(&state.db)
    .await?;
    let live = state.live_answers.conversations(organization_id);
    Ok(rows
        .into_iter()
        .map(|row| SessionSummaryRecord {
            running: live.contains(&row.session_id),
            session_id: row.session_id,
            last_turn_at: row.last_at,
            turn_count: row.cnt,
            preview: row
                .first_prompt
                .unwrap_or_default()
                .chars()
                .take(120)
                .collect(),
            title: row
                .custom_title
                .filter(|title| !title.trim().is_empty())
                .map(|title| title.trim().to_string()),
            pinned: row.pinned.unwrap_or(false),
            project_id: row.project_id,
        })
        .collect())
}

#[utoipa::path(
    get,
    path = "/api/v1/brain/stream/sessions",
    tag = "brain",
    responses(
        (status = 200, description = "Stream sessions", body = SessionListResponse),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn list_stream_sessions(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    let visible = match crate::api::guards::visible_projects(&state, &context).await {
        Ok(visible) => visible,
        Err(error) => return error.into_response(),
    };
    match load_stream_sessions(&state, context.organization.id, visible.ids()).await {
        Ok(sessions) => Json(SessionListResponse { sessions }).into_response(),
        Err(error) => ApiError::internal(error).into_response(),
    }
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct RichBrainTurnRecord {
    pub id: String,
    #[serde(rename = "sessionId")]
    pub session_id: String,
    #[serde(rename = "projectId", skip_serializing_if = "Option::is_none")]
    pub project_id: Option<Uuid>,
    pub role: String,
    pub content: String,
    #[serde(rename = "toolCalls")]
    pub tool_calls: Vec<Value>,
    pub artifacts: Vec<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub metrics: Option<Value>,
    /// What the model was given for this answer. Absent on answers written before it was kept.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context: Option<crate::orchestrator::chat::why::TurnContext>,
    /// The pictures the owner attached, each with the address that serves its bytes.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<Value>,
    /// Where an answer stands: `running`, `done`, `stopped` or `failed`. Absent on a message.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
    /// Why it failed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Whether a window took the changes to the app this answer asked for, or already made them.
    #[serde(rename = "appChanges", skip_serializing_if = "Option::is_none")]
    pub app_changes: Option<String>,
    #[serde(rename = "createdAt")]
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct SessionTelemetryRecord {
    #[serde(rename = "sessionId")]
    pub session_id: String,
    #[serde(rename = "turnCount")]
    pub turn_count: usize,
    #[serde(rename = "toolCallCount")]
    pub tool_call_count: usize,
    #[serde(rename = "totalInputTokens")]
    pub total_input_tokens: i64,
    #[serde(rename = "totalOutputTokens")]
    pub total_output_tokens: i64,
    #[serde(rename = "totalDurationMs")]
    pub total_duration_ms: i64,
    pub providers: Vec<String>,
    #[serde(rename = "estimatedCostUsd")]
    pub estimated_cost_usd: f64,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct StreamTurnsResponse {
    pub turns: Vec<RichBrainTurnRecord>,
    pub checkpoints: Vec<CheckpointRecord>,
    pub telemetry: SessionTelemetryRecord,
}

struct StoredEvent {
    kind: String,
    payload: Value,
    created_at: DateTime<Utc>,
}

/// Where an answer stands, and why it failed. `live` says the conversation has one at work. An empty
/// answer that nobody is writing was cut by a restart of the server: it is said at once.
fn answer_state(
    events: &[StoredEvent],
    content: &str,
    live: bool,
) -> (&'static str, Option<String>) {
    let last = |kind: &str| events.iter().rev().find(|event| event.kind == kind);
    if let Some(error) = last("error") {
        let message = error.payload.get("message").and_then(Value::as_str);
        return (
            "failed",
            Some(message.unwrap_or("The turn failed").to_string()),
        );
    }
    match last("done") {
        Some(done) if done.payload.get("stopped") == Some(&json!(true)) => ("stopped", None),
        Some(_) => ("done", None),
        None if live => ("running", None),
        None if content.trim().is_empty() => (
            "failed",
            Some("The answer was interrupted: Kepler restarted while it was being written.".into()),
        ),
        None => ("done", None),
    }
}

/// `done` once a window made the changes this answer asked for, `taken` while one is at it.
fn app_changes_state(events: &[StoredEvent]) -> Option<String> {
    let said: Vec<&str> = events
        .iter()
        .filter(|event| event.kind == "action_done")
        .filter_map(|event| event.payload.get("window")?.as_str())
        .collect();
    let state = if said.contains(&"done") {
        "done"
    } else {
        *said.first()?
    };
    Some(state.to_string())
}

/// The changes the Orchestrator made on the server, or proposed and is waiting on, one card each.
/// A pending one the owner can still confirm shows its buttons; one that ran, failed, was dropped or
/// is too old to confirm only reports.
fn action_artifacts(turn_id: Uuid, events: &[StoredEvent]) -> Vec<Value> {
    let index_of = |event: &StoredEvent| event.payload.get("index").and_then(Value::as_u64);
    let mut indexes: Vec<u64> = events
        .iter()
        .filter(|event| event.kind == "action_pending" || event.kind == "action_done")
        .filter_map(index_of)
        .collect();
    indexes.sort_unstable();
    indexes.dedup();
    indexes
        .into_iter()
        .map(|index| {
            let pending = events
                .iter()
                .find(|e| e.kind == "action_pending" && index_of(e) == Some(index));
            let done = events
                .iter()
                .rev()
                .find(|e| e.kind == "action_done" && index_of(e) == Some(index));
            let text = |event: Option<&StoredEvent>, key: &str| {
                event
                    .and_then(|event| event.payload.get(key))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string()
            };
            let (state, summary) = match (pending, done) {
                (_, Some(done)) if done.payload.get("cancelled") == Some(&json!(true)) => {
                    ("dropped", text(Some(done), "message"))
                }
                (_, Some(done)) if done.payload.get("ok") == Some(&json!(true)) => {
                    ("done", text(Some(done), "message"))
                }
                (_, Some(done)) => ("failed", text(Some(done), "message")),
                (Some(pending), None)
                    if (chrono::Utc::now() - pending.created_at).num_seconds()
                        > crate::orchestrator::chat::actions::confirm_window(&pending.payload) =>
                {
                    ("expired", String::new())
                }
                _ => ("pending", String::new()),
            };
            let title = match pending {
                Some(_) => text(pending, "description"),
                None => text(done, "action"),
            };
            json!({
                "id": format!("act-{turn_id}-{index}"),
                "kind": "action",
                "title": title,
                "summary": summary,
                "actionIndex": index,
                "actionState": state,
            })
        })
        .collect()
}

/// One plan artifact from a `plan` event payload, with the turn's `dispatch`
/// event folded in when present. The id is deterministic per turn so re-reads
/// of the thread do not churn artifact identities.
fn plan_artifact(turn_id: Uuid, plan_payload: &Value, dispatch_payload: Option<&Value>) -> Value {
    let orders = plan_payload
        .get("orders")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let valid = plan_payload
        .get("valid")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let refused: Vec<String> = orders
        .iter()
        .flat_map(|order| {
            order
                .get("violations")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default()
        })
        .filter_map(|violation| {
            violation
                .get("message")
                .and_then(Value::as_str)
                .or_else(|| violation.get("code").and_then(Value::as_str))
                .map(str::to_string)
        })
        .collect();
    let mut artifact = json!({
        "id": format!("art-{turn_id}"),
        "kind": "plan",
        "title": if orders.len() == 1 {
            "Plan · 1 order".to_string()
        } else {
            format!("Plan · {} orders", orders.len())
        },
        "summary": if valid {
            let dispatched = dispatch_payload.is_some();
            format!(
                "Every order respects the dispatcher rules.{}",
                if dispatched {
                    " Dispatch started."
                } else {
                    " Nothing runs until you launch it."
                }
            )
        } else if refused.is_empty() {
            "Rejected: an order is not valid".to_string()
        } else {
            format!("Rejected: {}", refused.iter().take(4).cloned().collect::<Vec<_>>().join("; "))
        },
        "steps": orders.iter().enumerate().map(|(index, order)| {
            let goal = order.get("goal").and_then(Value::as_str).unwrap_or("").trim();
            let text = order.get("text").and_then(Value::as_str).unwrap_or("").trim();
            let title = if !goal.is_empty() {
                goal.to_string()
            } else if let Some(goal) = goal_line(text) {
                goal
            } else if !text.is_empty() {
                text.chars().take(120).collect::<String>()
            } else {
                format!("Order {}", index + 1)
            };
            let files = order
                .get("files")
                .and_then(Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect::<Vec<_>>()
                        .join(", ")
                })
                .unwrap_or_default();
            json!({
                "id": format!("step-{}", index + 1),
                "title": title,
                "comment": if files.is_empty() { Value::Null } else { Value::String(files) },
                "status": if order.get("valid").and_then(Value::as_bool).unwrap_or(false) {
                    "approved"
                } else {
                    "rejected"
                },
            })
        }).collect::<Vec<_>>(),
    });
    if valid {
        artifact["orders"] = json!(orders
            .iter()
            .filter_map(|order| order.get("text").and_then(Value::as_str))
            .filter(|text| !text.is_empty())
            .collect::<Vec<_>>());
    }
    if let Some(dispatch) = dispatch_payload {
        if let Some(run_id) = dispatch.get("run_id").and_then(Value::as_str) {
            artifact["runId"] = json!(run_id);
        }
        if let Some(tasks) = dispatch.get("tasks").and_then(Value::as_array) {
            artifact["tasks"] = json!(tasks
                .iter()
                .map(|task| json!({
                    "taskId": task.get("task_id").and_then(Value::as_str).unwrap_or(""),
                    "title": task.get("title").and_then(Value::as_str).unwrap_or(""),
                }))
                .collect::<Vec<_>>());
        }
    }
    artifact
}

fn telemetry_for(session_id: &str, turns: &[RichBrainTurnRecord]) -> SessionTelemetryRecord {
    let mut total_duration_ms: i64 = 0;
    let mut providers: Vec<String> = Vec::new();
    for turn in turns {
        if let Some(metrics) = &turn.metrics {
            total_duration_ms += metrics
                .get("durationMs")
                .and_then(Value::as_i64)
                .unwrap_or(0);
            if let Some(provider) = metrics.get("provider").and_then(Value::as_str) {
                if !providers.iter().any(|p| p == provider) {
                    providers.push(provider.to_string());
                }
            }
        }
    }
    SessionTelemetryRecord {
        session_id: session_id.to_string(),
        turn_count: turns.len(),
        tool_call_count: 0,
        total_input_tokens: 0,
        total_output_tokens: 0,
        total_duration_ms,
        providers,
        estimated_cost_usd: 0.0,
    }
}

#[utoipa::path(
    get,
    path = "/api/v1/brain/stream/turns/{turn_id}/attachments/{attachment_id}",
    tag = "brain",
    params(
        ("turn_id" = Uuid, Path, description = "Turn the picture was attached to"),
        ("attachment_id" = Uuid, Path, description = "Picture identifier")
    ),
    responses(
        (status = 200, description = "The picture's bytes (PNG, JPEG, GIF or WebP)", content_type = "image/png"),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "No such picture in this organization", body = crate::api::auth::NodeErrorBody)
    )
)]
/// A picture the owner attached to a chat message. It is served as the image type it was stored as
/// and nothing else, so a page can show it but a browser never runs it.
pub async fn get_turn_attachment(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((turn_id, attachment_id)): Path<(Uuid, Uuid)>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    let project: Option<Option<Uuid>> = match sqlx::query_scalar(
        "SELECT project_id FROM orchestrator_turns WHERE id = $1 AND organization_id = $2",
    )
    .bind(turn_id)
    .bind(context.organization.id)
    .fetch_optional(&state.db)
    .await
    {
        Ok(project) => project,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    if !crate::governance::can_access_project_id(&state, &context, project.flatten()).await {
        return node_error(StatusCode::NOT_FOUND, "Picture not found");
    }
    match crate::orchestrator::chat::store::attachment_data(
        &state.db,
        context.organization.id,
        turn_id,
        attachment_id,
    )
    .await
    {
        Ok(Some((media_type, bytes))) => (
            [
                (header::CONTENT_TYPE, media_type),
                (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_string()),
                (header::CONTENT_DISPOSITION, "inline".to_string()),
                (
                    header::CONTENT_SECURITY_POLICY,
                    "default-src 'none'; sandbox".to_string(),
                ),
                (header::CACHE_CONTROL, "private, max-age=3600".to_string()),
            ],
            bytes,
        )
            .into_response(),
        Ok(None) => node_error(StatusCode::NOT_FOUND, "Picture not found"),
        Err(error) => ApiError::internal(error).into_response(),
    }
}

#[utoipa::path(
    get,
    path = "/api/v1/brain/stream/sessions/{session_id}/turns",
    tag = "brain",
    params(("session_id" = String, Path, description = "Stream session identifier")),
    responses(
        (status = 200, description = "Turns, checkpoints and telemetry", body = StreamTurnsResponse),
        (status = 400, description = "Invalid sessionId", body = crate::api::auth::NodeErrorBody),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn list_stream_turns(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(session_id): Path<String>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    let Some(session_id) = session_id_of(&session_id) else {
        return node_error(StatusCode::BAD_REQUEST, "Invalid sessionId");
    };
    match crate::api::guards::conversation_open(&state, &context, &session_id).await {
        Ok(true) => {}
        Ok(false) => return node_error(StatusCode::NOT_FOUND, "Conversation not found"),
        Err(error) => return error.into_response(),
    }
    #[derive(sqlx::FromRow)]
    struct TurnRow {
        id: Uuid,
        project_id: Option<Uuid>,
        role: String,
        content: String,
        created_at: DateTime<Utc>,
    }
    #[derive(sqlx::FromRow)]
    struct EventRow {
        turn_id: Uuid,
        kind: String,
        payload: Value,
        created_at: DateTime<Utc>,
    }
    // Read before the rows: an answer that ends in between shows as at work for one more reading, and
    // never as interrupted.
    let live = state
        .live_answers
        .conversations(context.organization.id)
        .contains(&session_id);
    let turn_rows = match sqlx::query_as::<_, TurnRow>(
        "SELECT id, project_id, role, content, created_at FROM orchestrator_turns \
         WHERE organization_id = $1 AND conversation_id = $2 \
         ORDER BY created_at ASC, id ASC LIMIT 200",
    )
    .bind(context.organization.id)
    .bind(&session_id)
    .fetch_all(&state.db)
    .await
    {
        Ok(rows) => rows,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let turn_ids: Vec<Uuid> = turn_rows.iter().map(|row| row.id).collect();
    let event_rows = if turn_ids.is_empty() {
        Vec::new()
    } else {
        match sqlx::query_as::<_, EventRow>(
            "SELECT turn_id, kind, payload, created_at FROM orchestrator_events \
             WHERE turn_id = ANY($1) ORDER BY turn_id, id",
        )
        .bind(&turn_ids)
        .fetch_all(&state.db)
        .await
        {
            Ok(rows) => rows,
            Err(error) => return ApiError::internal(error).into_response(),
        }
    };
    let mut events_by_turn: HashMap<Uuid, Vec<StoredEvent>> = HashMap::new();
    for row in event_rows {
        events_by_turn
            .entry(row.turn_id)
            .or_default()
            .push(StoredEvent {
                kind: row.kind,
                payload: row.payload,
                created_at: row.created_at,
            });
    }

    let mut attachments_by_turn: HashMap<Uuid, Vec<Value>> = HashMap::new();
    if !turn_ids.is_empty() {
        match crate::orchestrator::chat::store::list_attachments(
            &state.db,
            context.organization.id,
            &turn_ids,
        )
        .await
        {
            Ok(stored) => {
                for item in stored {
                    attachments_by_turn
                        .entry(item.turn_id)
                        .or_default()
                        .push(json!({
                            "id": item.id,
                            "name": item.name,
                            "mimeType": item.media_type,
                            "sizeBytes": item.size_bytes,
                            "url": format!(
                                "/api/v1/brain/stream/turns/{}/attachments/{}",
                                item.turn_id, item.id
                            ),
                        }));
                }
            }
            Err(error) => tracing::warn!(%error, "failed to read the thread's pictures"),
        }
    }

    let mut turns: Vec<RichBrainTurnRecord> = Vec::with_capacity(turn_rows.len());
    let last_id = turn_rows.last().map(|row| row.id);
    for row in &turn_rows {
        let events = events_by_turn.get(&row.id);
        let (standing, error) = if row.role == "assistant" {
            let (standing, error) = answer_state(
                events.map(Vec::as_slice).unwrap_or_default(),
                &row.content,
                live && last_id == Some(row.id),
            );
            (Some(standing.to_string()), error)
        } else {
            (None, None)
        };
        let mut model: Option<String> = None;
        let mut metrics: Option<Value> = None;
        let mut context = None;
        let mut artifacts: Vec<Value> = Vec::new();
        let mut app_changes = None;
        if let Some(events) = events {
            let dispatch = events.iter().find(|e| e.kind == "dispatch");
            for event in events {
                match event.kind.as_str() {
                    "plan" => artifacts.push(plan_artifact(
                        row.id,
                        &event.payload,
                        dispatch.map(|d| &d.payload),
                    )),
                    "done" => {
                        model = event
                            .payload
                            .get("model")
                            .and_then(Value::as_str)
                            .map(str::to_string);
                        context = event
                            .payload
                            .get("context")
                            .and_then(|kept| serde_json::from_value(kept.clone()).ok());
                    }
                    _ => {}
                }
            }
            artifacts.extend(action_artifacts(row.id, events));
            app_changes = app_changes_state(events);
            if row.role == "assistant" {
                // What the owner did with the answer later is not time the answer took.
                metrics = events.iter().find(|e| e.kind == "done").map(|done| {
                    let took = (done.created_at - row.created_at).num_milliseconds();
                    json!({ "provider": "control-plane", "durationMs": took.max(0) })
                });
            }
        }
        turns.push(RichBrainTurnRecord {
            id: row.id.to_string(),
            session_id: session_id.clone(),
            project_id: row.project_id,
            role: row.role.clone(),
            content: row.content.clone(),
            tool_calls: Vec::new(),
            artifacts,
            model,
            metrics,
            context,
            attachments: attachments_by_turn.remove(&row.id).unwrap_or_default(),
            state: standing,
            error,
            app_changes,
            created_at: row.created_at,
        });
    }

    let checkpoint_list = match checkpoints::list_checkpoints(
        &state.db,
        context.organization.id,
        &session_id,
    )
    .await
    {
        Ok(list) => list,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let telemetry = telemetry_for(&session_id, &turns);
    Json(StreamTurnsResponse {
        turns,
        checkpoints: checkpoint_list,
        telemetry,
    })
    .into_response()
}

#[derive(Debug, Serialize, ToSchema)]
pub struct StopStreamSessionResponse {
    /// How many answers were at work and were asked to stop.
    pub stopped: usize,
}

/// Stops the answer being written in a conversation: the model, its CLI and the commands it runs end
/// on the server, and what was written so far stays in the thread.
#[utoipa::path(
    post,
    path = "/api/v1/brain/stream/sessions/{session_id}/stop",
    tag = "brain",
    params(("session_id" = String, Path, description = "Stream session identifier")),
    responses(
        (status = 200, description = "Answers asked to stop", body = StopStreamSessionResponse),
        (status = 400, description = "Invalid sessionId", body = crate::api::auth::NodeErrorBody),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn stop_stream_session(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(session_id): Path<String>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = require_writer_node(context.role, "docs:write") {
        return response;
    }
    let Some(session_id) = session_id_of(&session_id) else {
        return node_error(StatusCode::BAD_REQUEST, "Invalid sessionId");
    };
    match crate::api::guards::conversation_here(&state, &context, &session_id).await {
        Ok(true) => {}
        Ok(false) => return node_error(StatusCode::NOT_FOUND, "Conversation not found"),
        Err(error) => return error.into_response(),
    }
    Json(StopStreamSessionResponse {
        stopped: state
            .live_answers
            .stop(context.organization.id, &session_id),
    })
    .into_response()
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct PatchStreamSessionPayload {
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub pinned: Option<bool>,
    #[serde(default)]
    pub archived: Option<bool>,
}

#[utoipa::path(
    patch,
    path = "/api/v1/brain/stream/sessions/{session_id}",
    tag = "brain",
    params(("session_id" = String, Path, description = "Stream session identifier")),
    request_body = PatchStreamSessionPayload,
    responses(
        (status = 200, description = "Session meta updated", body = serde_json::Value),
        (status = 400, description = "Invalid sessionId", body = crate::api::auth::NodeErrorBody),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn patch_stream_session(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(session_id): Path<String>,
    Json(body): Json<PatchStreamSessionPayload>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = require_writer_node(context.role, "docs:write") {
        return response;
    }
    let Some(session_id) = session_id_of(&session_id) else {
        return node_error(StatusCode::BAD_REQUEST, "Invalid sessionId");
    };
    match crate::api::guards::conversation_here(&state, &context, &session_id).await {
        Ok(true) => {}
        Ok(false) => return node_error(StatusCode::NOT_FOUND, "Conversation not found"),
        Err(error) => return error.into_response(),
    }
    let mut title: Option<String> = body
        .title
        .as_ref()
        .map(|t| t.trim().chars().take(120).collect());
    if let Some(title) = title.as_mut() {
        let mut fields: Vec<&mut String> = vec![title];
        if let Err(error) = crate::brain::defense::defend_fields(
            &state.db,
            Some(context.organization.id),
            Some(context.user.id),
            &mut fields,
        )
        .await
        {
            return ApiError::from_brain_error(error).into_response();
        }
    }
    let result = sqlx::query(
        r#"
        INSERT INTO brain_conversations (organization_id, session_id, title, pinned, archived)
        VALUES ($1, $2, $3, COALESCE($4, false), COALESCE($5, false))
        ON CONFLICT (organization_id, session_id) DO UPDATE SET
            title = COALESCE(EXCLUDED.title, brain_conversations.title),
            pinned = CASE WHEN $4 IS NULL THEN brain_conversations.pinned ELSE EXCLUDED.pinned END,
            archived = CASE WHEN $5 IS NULL THEN brain_conversations.archived ELSE EXCLUDED.archived END,
            updated_at = now()
        "#,
    )
    .bind(context.organization.id)
    .bind(&session_id)
    .bind(title.as_deref())
    .bind(body.pinned)
    .bind(body.archived)
    .execute(&state.db)
    .await;
    match result {
        Ok(_) => {
            let mut response = json!({ "ok": true, "sessionId": session_id });
            if let Some(title) = &title {
                response["title"] = json!(title);
            }
            if let Some(pinned) = body.pinned {
                response["pinned"] = json!(pinned);
            }
            if let Some(archived) = body.archived {
                response["archived"] = json!(archived);
            }
            Json(response).into_response()
        }
        Err(error) => ApiError::internal(error).into_response(),
    }
}

#[utoipa::path(
    delete,
    path = "/api/v1/brain/stream/sessions/{session_id}",
    tag = "brain",
    params(("session_id" = String, Path, description = "Stream session identifier")),
    responses(
        (status = 200, description = "Session deleted", body = serde_json::Value),
        (status = 400, description = "Invalid sessionId", body = crate::api::auth::NodeErrorBody),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn delete_stream_session(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(session_id): Path<String>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = require_writer_node(context.role, "docs:write") {
        return response;
    }
    let Some(session_id) = session_id_of(&session_id) else {
        return node_error(StatusCode::BAD_REQUEST, "Invalid sessionId");
    };
    match crate::api::guards::conversation_here(&state, &context, &session_id).await {
        Ok(true) => {}
        Ok(false) => return node_error(StatusCode::NOT_FOUND, "Conversation not found"),
        Err(error) => return error.into_response(),
    }
    // The sidebar also lists `brain_sessions`, so a delete that leaves that row behind leaves the chat
    // in the list with no turns. A session in a project the caller cannot reach stays where it is.
    let session_uuid = session_id.parse::<Uuid>().ok();
    if let Some(session_uuid) = session_uuid {
        let project: Option<Option<Uuid>> = match sqlx::query_scalar(
            "SELECT project_id FROM brain_sessions WHERE organization_id = $1 AND id = $2",
        )
        .bind(context.organization.id)
        .bind(session_uuid)
        .fetch_optional(&state.db)
        .await
        {
            Ok(project) => project,
            Err(error) => return ApiError::internal(error).into_response(),
        };
        if let Some(project_id) = project {
            if !crate::governance::can_access_project_id(&state, &context, project_id).await {
                return node_error(StatusCode::FORBIDDEN, super::plans::ACCESS_DENIED);
            }
        }
    }
    let mut tx = match state.db.begin().await {
        Ok(tx) => tx,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let org = context.organization.id;
    if let Some(session_uuid) = session_uuid {
        if let Err(error) =
            sqlx::query("DELETE FROM brain_sessions WHERE organization_id = $1 AND id = $2")
                .bind(org)
                .bind(session_uuid)
                .execute(&mut *tx)
                .await
        {
            return ApiError::internal(error).into_response();
        }
    }
    let deletes = [
        (
            "DELETE FROM orchestrator_turns WHERE organization_id = $1 AND conversation_id = $2",
            true,
        ),
        (
            "DELETE FROM brain_checkpoints WHERE organization_id = $1 AND session_id = $2",
            false,
        ),
        (
            "DELETE FROM brain_conversations WHERE organization_id = $1 AND session_id = $2",
            false,
        ),
        (
            "DELETE FROM brain_hunk_statuses WHERE organization_id = $1 AND session_id = $2",
            false,
        ),
    ];
    for (sql, _) in deletes {
        if let Err(error) = sqlx::query(sql)
            .bind(org)
            .bind(&session_id)
            .execute(&mut *tx)
            .await
        {
            return ApiError::internal(error).into_response();
        }
    }
    if let Err(error) = tx.commit().await {
        return ApiError::internal(error).into_response();
    }
    Json(json!({ "ok": true, "deletedSessionId": session_id })).into_response()
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct ForkStreamSessionPayload {
    #[serde(default)]
    pub title: Option<String>,
}

#[utoipa::path(
    post,
    path = "/api/v1/brain/stream/sessions/{session_id}/fork",
    tag = "brain",
    params(("session_id" = String, Path, description = "Stream session identifier")),
    request_body = ForkStreamSessionPayload,
    responses(
        (status = 201, description = "Session forked", body = serde_json::Value),
        (status = 400, description = "Invalid sessionId", body = crate::api::auth::NodeErrorBody),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn fork_stream_session(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(session_id): Path<String>,
    Json(body): Json<ForkStreamSessionPayload>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = require_writer_node(context.role, "docs:write") {
        return response;
    }
    let Some(source_id) = session_id_of(&session_id) else {
        return node_error(StatusCode::BAD_REQUEST, "Invalid sessionId");
    };
    match crate::api::guards::conversation_here(&state, &context, &source_id).await {
        Ok(true) => {}
        Ok(false) => return node_error(StatusCode::NOT_FOUND, "Conversation not found"),
        Err(error) => return error.into_response(),
    }
    let new_session_id = format!(
        "stream-{}",
        Uuid::new_v4()
            .simple()
            .to_string()
            .chars()
            .take(8)
            .collect::<String>()
    );
    let mut title: String = body
        .title
        .as_deref()
        .map(|t| t.trim().chars().take(120).collect::<String>())
        .filter(|t: &String| !t.is_empty())
        .unwrap_or_else(|| "Forked conversation".to_string());
    let org = context.organization.id;
    {
        let mut fields: Vec<&mut String> = vec![&mut title];
        if let Err(error) = crate::brain::defense::defend_fields(
            &state.db,
            Some(org),
            Some(context.user.id),
            &mut fields,
        )
        .await
        {
            return ApiError::from_brain_error(error).into_response();
        }
    }

    #[derive(sqlx::FromRow)]
    struct ForkTurnRow {
        id: Uuid,
        project_id: Option<Uuid>,
        agent_id: Uuid,
        role: String,
        content: String,
        created_at: DateTime<Utc>,
        owner_rules: bool,
    }
    #[derive(sqlx::FromRow)]
    struct ForkEventRow {
        turn_id: Uuid,
        kind: String,
        payload: Value,
    }
    let mut tx = match state.db.begin().await {
        Ok(tx) => tx,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let source_turns = match sqlx::query_as::<_, ForkTurnRow>(
        "SELECT id, project_id, agent_id, role, content, created_at, owner_rules FROM orchestrator_turns \
         WHERE organization_id = $1 AND conversation_id = $2 \
         ORDER BY created_at ASC, id ASC LIMIT 200 FOR UPDATE",
    )
    .bind(org)
    .bind(&source_id)
    .fetch_all(&mut *tx)
    .await
    {
        Ok(rows) => rows,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let source_ids: Vec<Uuid> = source_turns.iter().map(|t| t.id).collect();
    let source_events = if source_ids.is_empty() {
        Vec::new()
    } else {
        match sqlx::query_as::<_, ForkEventRow>(
            "SELECT turn_id, kind, payload FROM orchestrator_events \
             WHERE turn_id = ANY($1) ORDER BY turn_id, id",
        )
        .bind(&source_ids)
        .fetch_all(&mut *tx)
        .await
        {
            Ok(rows) => rows,
            Err(error) => return ApiError::internal(error).into_response(),
        }
    };
    let mut id_map: HashMap<Uuid, Uuid> = HashMap::new();
    for turn in &source_turns {
        let new_id = Uuid::new_v4();
        id_map.insert(turn.id, new_id);
        if let Err(error) = sqlx::query(
            "INSERT INTO orchestrator_turns \
                (id, organization_id, project_id, run_id, agent_id, role, content, conversation_id, created_at, \
                 owner_rules) \
             VALUES ($1, $2, $3, NULL, $4, $5, $6, $7, $8, $9)",
        )
        .bind(new_id)
        .bind(org)
        .bind(turn.project_id)
        .bind(turn.agent_id)
        .bind(&turn.role)
        .bind(&turn.content)
        .bind(&new_session_id)
        .bind(turn.created_at)
        .bind(turn.owner_rules)
        .execute(&mut *tx)
        .await
        {
            return ApiError::internal(error).into_response();
        }
    }
    for event in &source_events {
        let Some(new_turn_id) = id_map.get(&event.turn_id) else {
            continue;
        };
        let mut payload = event.payload.clone();
        if let Some(object) = payload.as_object_mut() {
            object.insert("turn_id".to_string(), json!(new_turn_id.to_string()));
        }
        if let Err(error) = sqlx::query(
            "INSERT INTO orchestrator_events (turn_id, kind, payload) VALUES ($1, $2, $3)",
        )
        .bind(*new_turn_id)
        .bind(&event.kind)
        .bind(payload)
        .execute(&mut *tx)
        .await
        {
            return ApiError::internal(error).into_response();
        }
    }
    let first_project = source_turns.first().and_then(|t| t.project_id);
    if let Err(error) = sqlx::query(
        "INSERT INTO brain_conversations (organization_id, session_id, title, project_id) \
         VALUES ($1, $2, $3, $4)",
    )
    .bind(org)
    .bind(&new_session_id)
    .bind(&title)
    .bind(first_project)
    .execute(&mut *tx)
    .await
    {
        return ApiError::internal(error).into_response();
    }
    if let Err(error) = tx.commit().await {
        return ApiError::internal(error).into_response();
    }
    let copied = source_turns.len();
    (
        StatusCode::CREATED,
        Json(json!({
            "ok": true,
            "sessionId": new_session_id,
            "title": title,
            "copiedTurns": copied,
        })),
    )
        .into_response()
}

#[derive(Debug, Serialize, ToSchema)]
pub struct CheckpointsResponse {
    pub checkpoints: Vec<CheckpointRecord>,
}

#[utoipa::path(
    get,
    path = "/api/v1/brain/stream/sessions/{session_id}/checkpoints",
    tag = "brain",
    params(("session_id" = String, Path, description = "Stream session identifier")),
    responses(
        (status = 200, description = "Session checkpoints", body = CheckpointsResponse),
        (status = 400, description = "Invalid sessionId", body = crate::api::auth::NodeErrorBody),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn list_session_checkpoints(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(session_id): Path<String>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    let Some(session_id) = session_id_of(&session_id) else {
        return node_error(StatusCode::BAD_REQUEST, "Invalid sessionId");
    };
    let visible = match crate::api::guards::visible_projects(&state, &context).await {
        Ok(visible) => visible,
        Err(error) => return error.into_response(),
    };
    match checkpoints::list_checkpoints(&state.db, context.organization.id, &session_id).await {
        Ok(mut list) => {
            list.retain(|checkpoint| visible.sees(checkpoint.project_id));
            Json(CheckpointsResponse { checkpoints: list }).into_response()
        }
        Err(error) => ApiError::internal(error).into_response(),
    }
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct HunkStatusPayload {
    #[serde(rename = "hunkId", default)]
    pub hunk_id: Option<String>,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(rename = "sessionId", default)]
    pub session_id: Option<String>,
    #[serde(rename = "turnId", default)]
    pub turn_id: Option<String>,
    #[serde(rename = "artifactId", default)]
    pub artifact_id: Option<String>,
    #[serde(rename = "checkpointId", default)]
    pub checkpoint_id: Option<String>,
}

#[utoipa::path(
    post,
    path = "/api/v1/brain/stream/artifacts/hunk-status",
    tag = "brain",
    request_body = HunkStatusPayload,
    responses(
        (status = 200, description = "Hunk status recorded", body = serde_json::Value),
        (status = 400, description = "Validation error", body = crate::api::auth::NodeErrorBody),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn update_hunk_status(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<HunkStatusPayload>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = require_writer_node(context.role, "runs:manage") {
        return response;
    }
    let hunk_id = body
        .hunk_id
        .as_deref()
        .map(|value| value.trim().chars().take(80).collect::<String>())
        .unwrap_or_default();
    let status = body.status.as_deref().unwrap_or("");
    if hunk_id.is_empty() || !matches!(status, "pending" | "accepted" | "rejected") {
        return node_error(
            StatusCode::BAD_REQUEST,
            "Valid hunkId and status (pending | accepted | rejected) are required.",
        );
    }
    let session_filter = body
        .session_id
        .as_deref()
        .map(|value| value.trim().chars().take(80).collect::<String>())
        .filter(|value| !value.is_empty());
    let turn_filter = body
        .turn_id
        .as_deref()
        .map(|value| value.trim().chars().take(80).collect::<String>())
        .filter(|value| !value.is_empty());
    let visible = match crate::api::guards::visible_projects(&state, &context).await {
        Ok(visible) => visible,
        Err(error) => return error.into_response(),
    };
    // Update-only, Node parity: a hunk the thread never recorded reports
    // updated=false instead of inventing a status row for it.
    let updated = sqlx::query(
        r#"
        UPDATE brain_hunk_statuses
        SET status = $5,
            checkpoint_id = COALESCE($6, checkpoint_id),
            artifact_id = COALESCE($7, artifact_id),
            updated_at = now()
        WHERE organization_id = $1 AND hunk_id = $2
          AND ($3 IS NULL OR session_id = $3)
          AND ($4 IS NULL OR turn_id = $4)
          AND ($8::uuid[] IS NULL OR NOT EXISTS (
            SELECT 1 FROM orchestrator_turns h WHERE h.organization_id = $1 AND h.conversation_id = brain_hunk_statuses.session_id
              AND h.project_id IS NOT NULL AND NOT (h.project_id = ANY($8))))
        "#,
    )
    .bind(context.organization.id)
    .bind(&hunk_id)
    .bind(session_filter.as_deref())
    .bind(turn_filter.as_deref())
    .bind(status)
    .bind(body.checkpoint_id.as_deref())
    .bind(body.artifact_id.as_deref())
    .bind(visible.ids())
    .execute(&state.db)
    .await;
    match updated {
        Ok(result) => Json(json!({
            "ok": true,
            "updated": result.rows_affected() > 0,
            "hunkId": hunk_id,
            "status": status,
        }))
        .into_response(),
        Err(error) => ApiError::internal(error).into_response(),
    }
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct RestoreCheckpointPayload {
    #[serde(rename = "projectId", default)]
    pub project_id: Option<String>,
    #[serde(rename = "truncateThread", default)]
    pub truncate_thread: Option<bool>,
    // An undo: refused with 412 when a file is no longer as the edit left it.
    #[serde(rename = "onlyIfUnchanged", default)]
    pub only_if_unchanged: Option<bool>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct RestoreCheckpointResponse {
    pub ok: bool,
    #[serde(rename = "restoredFiles")]
    pub restored_files: Vec<String>,
    #[serde(rename = "truncatedTurns")]
    pub truncated_turns: i64,
    pub checkpoint: CheckpointRecord,
}

#[utoipa::path(
    post,
    path = "/api/v1/brain/stream/checkpoints/{checkpoint_id}/restore",
    tag = "brain",
    params(("checkpoint_id" = String, Path, description = "Checkpoint identifier")),
    request_body = RestoreCheckpointPayload,
    responses(
        (status = 200, description = "Checkpoint restored", body = RestoreCheckpointResponse),
        (status = 400, description = "Invalid session", body = crate::api::auth::NodeErrorBody),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "Checkpoint not found", body = crate::api::auth::NodeErrorBody),
        (status = 409, description = "No local checkout attached", body = crate::api::auth::NodeErrorBody),
        (status = 412, description = "`onlyIfUnchanged` was asked and a file changed after the edit", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn restore_checkpoint_handler(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(checkpoint_id): Path<String>,
    Json(body): Json<RestoreCheckpointPayload>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = require_writer_node(context.role, "runs:manage") {
        return response;
    }
    if !crate::repositories::host_workspace_allowed() {
        return node_error(StatusCode::FORBIDDEN, "Host workspace rewind disabled.");
    }
    let checkpoint_id: String = checkpoint_id.trim().chars().take(80).collect();
    let org = context.organization.id;
    let loaded = match checkpoints::get_checkpoint(&state.db, org, &checkpoint_id).await {
        Ok(row) => row,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let Some(checkpoint) = loaded else {
        return node_error(StatusCode::NOT_FOUND, "Checkpoint not found.");
    };
    if !crate::governance::can_access_project_id(&state, &context, checkpoint.project_id).await {
        return node_error(StatusCode::NOT_FOUND, "Checkpoint not found.");
    }
    let requested_project = body
        .project_id
        .as_deref()
        .and_then(|value| value.trim().parse::<Uuid>().ok());
    let root = match crate::workspace::resolve_root(
        &state,
        &context,
        requested_project.or(checkpoint.project_id),
        None,
    )
    .await
    {
        Ok(root) => root,
        Err(error) => return error.into_response(),
    };
    let Some(root) = root else {
        return node_error(
            StatusCode::CONFLICT,
            "Attach a local checkout before restoring checkpoints.",
        );
    };
    match checkpoints::restore_checkpoint(
        &state.db,
        org,
        &root.path,
        &checkpoint_id,
        body.truncate_thread.unwrap_or(false),
        body.only_if_unchanged.unwrap_or(false),
    )
    .await
    {
        Ok(outcome) => Json(RestoreCheckpointResponse {
            ok: true,
            restored_files: outcome.restored_files,
            truncated_turns: outcome.truncated_turns,
            checkpoint: outcome.checkpoint,
        })
        .into_response(),
        Err((status, message)) => node_error(status, message),
    }
}

// ---------------------------------------------------------------------------
// POST /brain/stream: the orchestrator turn translator (R8 prep).
// Runs one chat turn in-process and translates its semantic frames into the
// Node stream contract (turn_start/delta/artifact/dispatch/done/error). The
// old local 23-tool loop is not ported: with a control plane configured, Node
// already served exactly this translator path.
// ---------------------------------------------------------------------------

const MAX_MESSAGE_CHARS: usize = 32_000;
/// A message may carry `MAX_IMAGES` pictures of `MAX_IMAGE_BASE64` characters, plus its text.
const STREAM_BODY_LIMIT: usize = 36_000_000;

/// The picture type of an attachment, from what the browser said and the file name.
/// The sentence after `GOAL:` in an order, which is what a person wants to read as its title.
fn goal_line(order: &str) -> Option<String> {
    order
        .lines()
        .find_map(|line| line.trim().strip_prefix("GOAL:"))
        .map(|goal| goal.trim().chars().take(160).collect::<String>())
        .filter(|goal| !goal.is_empty())
}

fn image_media_type(mime_type: &str, name: &str) -> Option<&'static str> {
    let by_mime = match mime_type.trim().to_ascii_lowercase().as_str() {
        "image/png" => Some("image/png"),
        "image/jpeg" | "image/jpg" => Some("image/jpeg"),
        "image/gif" => Some("image/gif"),
        "image/webp" => Some("image/webp"),
        _ => None,
    };
    by_mime.or_else(|| {
        let lower = name.to_ascii_lowercase();
        [
            (".png", "image/png"),
            (".jpg", "image/jpeg"),
            (".jpeg", "image/jpeg"),
            (".gif", "image/gif"),
            (".webp", "image/webp"),
        ]
        .iter()
        .find(|(extension, _)| lower.ends_with(extension))
        .map(|(_, media)| *media)
    })
}

fn is_text_attachment(mime_type: &str, name: &str) -> bool {
    let mime = mime_type.to_lowercase();
    if mime.starts_with("text/")
        || [
            "application/json",
            "application/javascript",
            "application/typescript",
            "application/xml",
            "application/x-yaml",
            "application/toml",
        ]
        .contains(&mime.as_str())
    {
        return true;
    }
    let lower_name = name.to_lowercase();
    [
        ".c", ".cpp", ".css", ".csv", ".go", ".h", ".html", ".java", ".js", ".json", ".jsx", ".md",
        ".py", ".rb", ".rs", ".sh", ".sql", ".svg", ".toml", ".ts", ".tsx", ".txt", ".xml",
        ".yaml", ".yml",
    ]
    .iter()
    .any(|ext| lower_name.ends_with(ext))
}

struct StreamAttachment {
    name: String,
    mime_type: String,
    data_base64: String,
}

fn with_attached_files(prompt: &str, attachments: &[StreamAttachment]) -> String {
    use base64::Engine;
    let mut message = prompt.to_string();
    for attachment in attachments {
        let block = if image_media_type(&attachment.mime_type, &attachment.name).is_some() {
            // The picture itself goes to the model as a picture; the thread keeps its name.
            format!("Attached picture {}.", attachment.name)
        } else if is_text_attachment(&attachment.mime_type, &attachment.name) {
            let decoded = base64::engine::general_purpose::STANDARD
                .decode(attachment.data_base64.as_bytes())
                .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
                .unwrap_or_default();
            format!("Attached file {}:\n~~~~\n{decoded}\n~~~~", attachment.name)
        } else {
            format!(
                "Attached file {}:\n~~~~\n{}, so you cannot read it. Say so if it matters.\n~~~~",
                attachment.name, "not text"
            )
        };
        let room = MAX_MESSAGE_CHARS.saturating_sub(message.chars().count());
        if room == 0 {
            break;
        }
        if block.chars().count() > room {
            let keep = room.saturating_sub(20);
            let cut: String = block.chars().take(keep).collect();
            message.push_str(&format!("\n\n{cut}\n[cut here]"));
            break;
        }
        message.push_str("\n\n");
        message.push_str(&block);
    }
    message
}

fn stream_sse_event(kind: &str, payload: &Value) -> axum::response::sse::Event {
    axum::response::sse::Event::default()
        .event(kind)
        .data(payload.to_string())
}

#[utoipa::path(
    post,
    path = "/api/v1/brain/stream",
    tag = "brain",
    request_body(content = serde_json::Value, description = "Fields: `prompt`, `sessionId`, `projectId`, `mode`, `attachments`, `agentId`, `effort`, `direct`, `modelId`, `cliId`."),
    responses(
        (status = 200, description = "Streamed orchestrator turn (SSE)"),
        (status = 400, description = "Prompt required", body = crate::api::auth::NodeErrorBody),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody)
    )
)]
/// The chat model id for one streamed turn. The desktop encodes CLI choices into
/// `modelId` itself (`codex:<model>`); a bare model sent with a `cliId` (the single
/// agent picker's shape) gains that CLI's prefix here. Ids that already carry a
/// known chat prefix, endpoint ids, and `auto` pass through untouched.
fn chat_model_id(body: &Value) -> Option<String> {
    let model = body
        .get("modelId")
        .and_then(Value::as_str)
        .map(|text| text.trim().chars().take(120).collect::<String>())
        .filter(|text| !text.is_empty())?;
    if model == "auto"
        || ["claude:", "codex:", "opencode:"]
            .iter()
            .any(|p| model.starts_with(p))
    {
        return Some(model);
    }
    let cli = body.get("cliId").and_then(Value::as_str).unwrap_or("");
    let prefix = match cli.trim() {
        "claude-code" => "claude",
        "codex-cli" => "codex",
        "opencode" => "opencode",
        _ => return Some(model),
    };
    Some(format!("{prefix}:{model}"))
}

/// Proof that the caller signed in, taken before the body is read: the body may be megabytes of
/// pictures, and nobody who is not signed in gets those buffered.
pub struct SignedIn;

impl axum::extract::FromRequestParts<AppState> for SignedIn {
    type Rejection = Response;

    async fn from_request_parts(
        parts: &mut axum::http::request::Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        auth_or_node_error(state, &parts.headers)
            .await
            .map(|_| Self)
    }
}

pub async fn stream_turn(
    State(state): State<AppState>,
    headers: HeaderMap,
    _signed_in: SignedIn,
    Json(body): Json<Value>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    let org = context.organization.id;
    let prompt_raw = body
        .get("prompt")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .chars()
        .take(8000)
        .collect::<String>();
    if prompt_raw.is_empty() {
        return node_error(StatusCode::BAD_REQUEST, "Prompt is required.");
    }
    let session_id = {
        let raw = body
            .get("sessionId")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .chars()
            .take(80)
            .collect::<String>();
        if raw.is_empty() {
            format!(
                "stream-{}",
                Uuid::new_v4()
                    .simple()
                    .to_string()
                    .chars()
                    .take(8)
                    .collect::<String>()
            )
        } else {
            raw
        }
    };
    let project_uuid = body
        .get("projectId")
        .and_then(Value::as_str)
        .and_then(|raw| raw.trim().parse::<Uuid>().ok());
    let project_uuid = match project_uuid {
        Some(pid) => {
            if crate::governance::can_access_project_id(&state, &context, Some(pid)).await {
                Some(pid)
            } else {
                None
            }
        }
        None => None,
    };
    let mode_execute = body.get("mode").and_then(Value::as_str) == Some("execute");
    let attachments: Vec<StreamAttachment> = body
        .get("attachments")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .take(crate::orchestrator::chat::MAX_IMAGES)
                .filter_map(|item| {
                    let name = item
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .trim()
                        .chars()
                        .filter(|c| !c.is_control())
                        .take(120)
                        .collect::<String>();
                    let mime_type = item
                        .get("mimeType")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .trim()
                        .chars()
                        .take(80)
                        .collect::<String>();
                    // A cut picture is a broken picture: a picture that is too large is dropped
                    // later and the model is told, while text is cut at 4 million characters.
                    let limit = if image_media_type(&mime_type, &name).is_some() {
                        crate::orchestrator::chat::MAX_IMAGE_BASE64 + 1
                    } else {
                        4_000_000
                    };
                    let data_base64 = item
                        .get("dataBase64")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .chars()
                        .take(limit)
                        .collect::<String>();
                    if data_base64.is_empty() {
                        None
                    } else {
                        Some(StreamAttachment {
                            name: if name.is_empty() {
                                "attachment".to_string()
                            } else {
                                name
                            },
                            mime_type: if mime_type.is_empty() {
                                "text/plain".to_string()
                            } else {
                                mime_type
                            },
                            data_base64,
                        })
                    }
                })
                .collect()
        })
        .unwrap_or_default();
    let content = with_attached_files(&prompt_raw, &attachments);
    // Moved, not copied: a picture is megabytes of text.
    let pictures: Vec<crate::orchestrator::chat::ChatAttachment> = attachments
        .into_iter()
        .filter_map(|attachment| {
            Some(crate::orchestrator::chat::ChatAttachment {
                media_type: image_media_type(&attachment.mime_type, &attachment.name)?.to_string(),
                name: attachment.name,
                data_base64: attachment.data_base64,
            })
        })
        .collect();

    // Setup phase: an execute turn with a local checkout gets a run to
    // dispatch into; failures surface as a streamed error after turn_start.
    let started_at = chrono::Utc::now();
    let mut run_id: Option<Uuid> = None;
    let mut setup_error: Option<String> = None;
    if mode_execute {
        if let Some(project_id) = project_uuid {
            let has_root: bool = sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM repositories \
                 WHERE organization_id = $1 AND project_id = $2 AND local_path IS NOT NULL)",
            )
            .bind(org)
            .bind(project_id)
            .fetch_one(&state.db)
            .await
            .unwrap_or(false);
            if has_root {
                match state.teams.current_version(project_id).await {
                    Ok(Some(version)) => {
                        match state
                            .swarm
                            .create_run(project_id, prompt_raw.clone(), Some(version.id))
                            .await
                        {
                            Ok(run) => run_id = Some(run.id),
                            Err(error) => {
                                setup_error =
                                    Some(format!("The project could not be prepared: {error}"));
                            }
                        }
                    }
                    Ok(None) => {
                        setup_error = Some(
                            "The project could not be prepared: this project has no team version to pin"
                                .to_string(),
                        );
                    }
                    Err(error) => {
                        setup_error = Some(format!("The project could not be prepared: {error}"));
                    }
                }
            }
        }
    }

    let (tx, rx) = tokio::sync::mpsc::channel::<
        Result<axum::response::sse::Event, std::convert::Infallible>,
    >(64);
    let session_id_clone = session_id.clone();
    let project_raw_for_turn = body
        .get("projectId")
        .and_then(Value::as_str)
        .map(str::to_string);
    tokio::spawn(async move {
        let send = |kind: &str, payload: &Value| {
            let tx = tx.clone();
            let event = stream_sse_event(kind, payload);
            async move {
                let _ = tx.send(Ok(event)).await;
            }
        };

        if let Some(error_text) = setup_error {
            send(
                "turn_start",
                &json!({
                    "userTurnId": format!("turn-{}", Uuid::new_v4().simple().to_string().chars().take(10).collect::<String>()),
                    "assistantTurnId": format!("turn-{}", Uuid::new_v4().simple().to_string().chars().take(10).collect::<String>()),
                    "sessionId": session_id_clone,
                }),
            )
            .await;
            send("error", &json!({ "error": error_text })).await;
            return;
        }

        let agent = match state.agents.ensure_orchestrator(org).await {
            Ok(agent) => agent,
            Err(error) => {
                send("error", &json!({ "error": error.to_string() })).await;
                return;
            }
        };
        let as_agent = body
            .get("agentId")
            .and_then(Value::as_str)
            .and_then(|raw| raw.trim().parse::<Uuid>().ok())
            .filter(|id| *id != agent.id);
        let payload = crate::orchestrator::chat::CreateMessagePayload {
            content,
            project_id: project_uuid,
            run_id,
            conversation_id: Some(session_id_clone.clone()),
            model: chat_model_id(&body),
            effort: body
                .get("effort")
                .and_then(Value::as_str)
                .map(|text| text.trim().chars().take(10).collect::<String>())
                .filter(|text| !text.is_empty()),
            as_agent,
            attachments: pictures,
            direct: body.get("direct").and_then(Value::as_bool).unwrap_or(false),
        };
        let begun =
            match crate::orchestrator::chat::api::begin_turn(&state, &headers, agent.id, payload)
                .await
            {
                Ok(begun) => begun,
                Err(error) => {
                    send("error", &json!({ "error": error.message })).await;
                    return;
                }
            };
        let user_turn_id = begun.user_turn_id;
        let mut rx = begun.rx;
        let mut assistant_id: Option<String> = None;
        let mut answer = String::new();
        let mut model: Option<String> = None;
        let mut turn_context = Value::Null;
        let mut artifacts: Vec<Value> = Vec::new();
        let mut started = false;
        let mut failed = false;
        let mut stopped = false;
        // Tool steps arrive in pieces (started, filled in, finished); the client takes whole traces.
        let mut steps: std::collections::HashMap<String, Value> = std::collections::HashMap::new();
        let mut step_started: std::collections::HashMap<String, std::time::Instant> =
            std::collections::HashMap::new();

        while let Some((kind, payload)) = rx.recv().await {
            let turn_id_text = payload
                .get("turn_id")
                .and_then(Value::as_str)
                .map(str::to_string);
            if !started {
                started = true;
                assistant_id = turn_id_text.clone();
                send(
                    "turn_start",
                    &json!({
                        "userTurnId": user_turn_id.to_string(),
                        "assistantTurnId": assistant_id.clone().unwrap_or_default(),
                        "sessionId": session_id_clone,
                    }),
                )
                .await;
            }
            match kind.as_str() {
                "token" => {
                    if let Some(text) = payload.get("text").and_then(Value::as_str) {
                        answer.push_str(text);
                        send("delta", &json!({ "text": text })).await;
                    }
                }
                "tool" => {
                    if let Some(step) = payload.get("step").and_then(Value::as_object) {
                        if let Some(id) = step.get("id").and_then(Value::as_str) {
                            let trace = steps.entry(id.to_string()).or_insert_with(|| {
                                json!({"id": id, "tool": "Tool", "label": "Tool", "status": "running", "summary": ""})
                            });
                            for (key, value) in step {
                                if key == "output" {
                                    trace["detail"] = value.clone();
                                } else if !(key == "label"
                                    && value.as_str() == trace["tool"].as_str())
                                {
                                    trace[key] = value.clone();
                                }
                            }
                            let started_at = *step_started
                                .entry(id.to_string())
                                .or_insert_with(std::time::Instant::now);
                            if trace["status"] != "running" {
                                trace["durationMs"] =
                                    json!(started_at.elapsed().as_millis() as u64);
                            }
                            send("tool_call", trace).await;
                        }
                    }
                }
                "plan" => {
                    if let Some(turn_uuid) = turn_id_text
                        .as_deref()
                        .and_then(|raw| raw.parse::<Uuid>().ok())
                    {
                        let artifact = plan_artifact(turn_uuid, &payload, None);
                        artifacts.push(artifact.clone());
                        send("artifact", &artifact).await;
                    }
                }
                "action_pending" | "action_done" => {
                    if let Some(turn_uuid) = turn_id_text
                        .as_deref()
                        .and_then(|raw| raw.parse::<Uuid>().ok())
                    {
                        let event = StoredEvent {
                            kind: kind.clone(),
                            payload: payload.clone(),
                            created_at: Utc::now(),
                        };
                        for artifact in action_artifacts(turn_uuid, &[event]) {
                            artifacts.retain(|known| known.get("id") != artifact.get("id"));
                            artifacts.push(artifact.clone());
                            send("artifact", &artifact).await;
                        }
                    }
                }
                "dispatch" => {
                    let tasks = payload
                        .get("tasks")
                        .and_then(Value::as_array)
                        .cloned()
                        .unwrap_or_default();
                    let mapped_tasks: Vec<Value> = tasks
                        .iter()
                        .map(|task| {
                            json!({
                                "taskId": task.get("task_id").cloned().unwrap_or(Value::Null),
                                "title": task.get("title").cloned().unwrap_or(Value::Null),
                                "agent": task.get("agent").cloned().unwrap_or(Value::Null),
                            })
                        })
                        .collect();
                    let dispatched_run = payload
                        .get("run_id")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                        .or_else(|| run_id.map(|id| id.to_string()));
                    if let Some(started_artifact) = artifacts.iter_mut().find(|artifact| {
                        artifact.get("kind").and_then(Value::as_str) == Some("plan")
                            && artifact
                                .get("orders")
                                .and_then(Value::as_array)
                                .is_some_and(|orders| !orders.is_empty())
                    }) {
                        started_artifact["tasks"] = json!(tasks
                            .iter()
                            .map(|task| json!({
                                "taskId": task.get("task_id").cloned().unwrap_or(Value::String(String::new())),
                                "title": task.get("title").cloned().unwrap_or(Value::String(String::new())),
                            }))
                            .collect::<Vec<_>>());
                        if let Some(run_text) = &dispatched_run {
                            started_artifact["runId"] = json!(run_text);
                        }
                        let updated = started_artifact.clone();
                        send("artifact", &updated).await;
                    }
                    send(
                        "dispatch",
                        &json!({
                            "turn_id": assistant_id.clone().unwrap_or_default(),
                            "run_id": dispatched_run,
                            "tasks": mapped_tasks,
                        }),
                    )
                    .await;
                }
                "done" => {
                    stopped = payload.get("stopped") == Some(&json!(true));
                    if let Some(text) = payload.get("model").and_then(Value::as_str) {
                        model = Some(text.to_string());
                    }
                    if let Some(kept) = payload.get("context") {
                        turn_context = kept.clone();
                    }
                }
                "error" => {
                    failed = true;
                    let message = payload
                        .get("message")
                        .and_then(Value::as_str)
                        .unwrap_or("The turn failed")
                        .to_string();
                    send("error", &json!({ "error": message })).await;
                    break;
                }
                _ => {}
            }
        }

        if !started {
            send(
                "turn_start",
                &json!({
                    "userTurnId": user_turn_id.to_string(),
                    "assistantTurnId": Uuid::new_v4().to_string(),
                    "sessionId": session_id_clone,
                }),
            )
            .await;
        }
        if !failed {
            let content = answer.trim().to_string();
            if content.is_empty() && !stopped {
                send(
                    "error",
                    &json!({ "error": "The Orchestrator ended the turn without any text." }),
                )
                .await;
            } else {
                let duration_ms = (Utc::now() - started_at).num_milliseconds().max(1);
                let metrics = json!({ "durationMs": duration_ms, "provider": "control-plane" });
                let mut turn = json!({
                    "id": assistant_id.clone().unwrap_or_default(),
                    "sessionId": session_id_clone,
                    "role": "assistant",
                    "content": content,
                    "toolCalls": [],
                    "artifacts": artifacts,
                    "metrics": metrics,
                    "state": if stopped { "stopped" } else { "done" },
                    "createdAt": Utc::now(),
                });
                if let Some(project_raw) = &project_raw_for_turn {
                    turn["projectId"] = json!(project_raw);
                }
                if let Some(model_name) = &model {
                    turn["model"] = json!(model_name);
                }
                if !turn_context.is_null() {
                    turn["context"] = turn_context;
                }
                send(
                    "done",
                    &json!({ "turn": turn, "metrics": turn.get("metrics").cloned().unwrap_or(Value::Null) }),
                )
                .await;
            }
        }
    });

    use axum::response::sse::{KeepAlive, Sse};
    Sse::new(tokio_stream::wrappers::ReceiverStream::new(rx))
        .keep_alive(KeepAlive::default())
        .into_response()
}

#[cfg(test)]
mod tests {
    fn event(kind: &str, payload: Value, age_seconds: i64) -> StoredEvent {
        StoredEvent {
            kind: kind.into(),
            payload,
            created_at: chrono::Utc::now() - chrono::Duration::seconds(age_seconds),
        }
    }

    #[test]
    fn an_answer_says_at_once_whether_it_works_ended_or_failed() {
        let error = event("error", json!({"message": "No model"}), 1);
        let done = event("done", json!({}), 1);
        let stopped = event("done", json!({"stopped": true}), 1);
        assert_eq!(answer_state(&[], "", true), ("running", None));
        assert_eq!(
            answer_state(&[error], "", true),
            ("failed", Some("No model".to_string()))
        );
        assert_eq!(answer_state(&[done], "Hi", false), ("done", None));
        assert_eq!(answer_state(&[stopped], "Hal", false), ("stopped", None));
        // Nobody is writing it any more: no waiting for a limit to pass.
        assert_eq!(answer_state(&[], "", false).0, "failed");
        // Answers written before the closing event was kept.
        assert_eq!(answer_state(&[], "Old", false), ("done", None));
    }

    #[test]
    fn a_server_action_is_a_card_that_says_where_it_stands() {
        let turn = Uuid::new_v4();
        let events = vec![
            event(
                "action_done",
                json!({"index": 0, "action": "Stop every worker running in A", "ok": true, "message": "Stopped 1 run(s) in A."}),
                5,
            ),
            event(
                "action_pending",
                json!({"index": 1, "description": "Merge the branch b of A into the main branch"}),
                5,
            ),
            event(
                "action_pending",
                json!({"index": 2, "description": "Discard the branch c of A and remove its workspace"}),
                5,
            ),
            event(
                "action_done",
                json!({"index": 2, "ok": true, "cancelled": true, "message": "Dropped."}),
                1,
            ),
            event(
                "action_pending",
                json!({"index": 3, "description": "Approve the request “Deploy”"}),
                5,
            ),
            event(
                "action_done",
                json!({"index": 3, "ok": false, "message": "No pending request is called “Deploy”."}),
                1,
            ),
            event(
                "action_pending",
                json!({"index": 4, "description": "Reject the request “Old”"}),
                3600,
            ),
        ];
        assert_eq!(app_changes_state(&events), None);
        let window = |state: &str| event("action_done", json!({ "window": state }), 0);
        let taken = [window("taken")];
        assert_eq!(app_changes_state(&taken).as_deref(), Some("taken"));
        let made = [window("taken"), window("done")];
        assert_eq!(app_changes_state(&made).as_deref(), Some("done"));
        assert!(action_artifacts(turn, &made).is_empty());
        let cards = action_artifacts(turn, &events);
        let states: Vec<&str> = cards
            .iter()
            .map(|c| c["actionState"].as_str().unwrap())
            .collect();
        assert_eq!(states, ["done", "pending", "dropped", "failed", "expired"]);
        assert_eq!(cards[0]["title"], "Stop every worker running in A");
        assert_eq!(
            cards[1]["title"],
            "Merge the branch b of A into the main branch"
        );
        assert_eq!(
            cards[3]["summary"],
            "No pending request is called “Deploy”."
        );
        assert!(cards.iter().all(|c| c["kind"] == "action"));
    }

    use super::*;

    #[test]
    fn an_order_is_titled_by_its_goal_not_by_its_header() {
        let order = "---\nmodel: auto\nkind: file\n---\nGOAL:  divide rejects zero.\n1. step";
        assert_eq!(goal_line(order).as_deref(), Some("divide rejects zero."));
        assert_eq!(goal_line("---\nmodel: auto\n---\nno goal"), None);
        assert_eq!(goal_line("GOAL:   "), None);
    }

    #[test]
    fn a_picture_is_recognised_by_type_or_by_name_and_stays_out_of_the_text() {
        assert_eq!(image_media_type("image/png", "x"), Some("image/png"));
        assert_eq!(image_media_type("image/jpg", "x"), Some("image/jpeg"));
        assert_eq!(image_media_type("", "Shot.PNG"), Some("image/png"));
        assert_eq!(image_media_type("application/pdf", "a.pdf"), None);
        // An SVG is text the model can read, not a picture it is shown.
        assert_eq!(image_media_type("image/svg+xml", "a.svg"), None);

        let attached = [StreamAttachment {
            name: "shot.png".into(),
            mime_type: "image/png".into(),
            data_base64: "AAAA".into(),
        }];
        let text = with_attached_files("Look", &attached);
        assert!(text.contains("Attached picture shot.png."));
        assert!(!text.contains("cannot read"), "{text}");
    }

    fn turn_uuid() -> Uuid {
        Uuid::parse_str("11111111-2222-3333-4444-555555555555").expect("uuid")
    }

    #[test]
    fn chat_model_id_prefixes_only_bare_cli_models() {
        let bare = json!({"modelId": "gpt-5-codex", "cliId": "codex-cli"});
        assert_eq!(chat_model_id(&bare).as_deref(), Some("codex:gpt-5-codex"));
        let encoded = json!({"modelId": "codex:gpt-5-codex", "cliId": "codex-cli"});
        assert_eq!(
            chat_model_id(&encoded).as_deref(),
            Some("codex:gpt-5-codex"),
            "an encoded id is never prefixed twice"
        );
        let own_default = json!({"modelId": "", "cliId": "open-code"});
        assert_eq!(chat_model_id(&own_default), None);
        let auto = json!({"modelId": "auto", "cliId": "codex-cli"});
        assert_eq!(chat_model_id(&auto).as_deref(), Some("auto"));
        let unknown_cli = json!({"modelId": "gpt-5", "cliId": "gemini-cli"});
        assert_eq!(
            chat_model_id(&unknown_cli).as_deref(),
            Some("gpt-5"),
            "CLIs without a chat backend keep the bare id"
        );
    }

    #[test]
    fn plan_artifact_is_stable_and_carries_dispatch() {
        let turn_id = turn_uuid();
        let plan = json!({
            "valid": true,
            "orders": [{
                "index": 1, "text": "Do the thing", "valid": true,
                "goal": "Thing goal", "files": ["src/a.rs"], "violations": []
            }]
        });
        let dispatch = json!({
            "run_id": "run-1",
            "tasks": [{ "task_id": "t-1", "title": "Do the thing", "agent": "dev" }]
        });
        let first = plan_artifact(turn_id, &plan, Some(&dispatch));
        let second = plan_artifact(turn_id, &plan, Some(&dispatch));
        assert_eq!(first, second);
        assert_eq!(first["id"], format!("art-{turn_id}"));
        assert_eq!(first["orders"], json!(["Do the thing"]));
        assert_eq!(first["runId"], "run-1");
        assert_eq!(first["tasks"][0]["taskId"], "t-1");
        assert_eq!(first["steps"][0]["status"], "approved");
    }

    #[test]
    fn plan_artifact_refusal_lists_reasons_without_orders() {
        let plan = json!({
            "valid": false,
            "orders": [{
                "index": 1, "text": "Bad order", "valid": false,
                "goal": "", "files": [],
                "violations": [{ "code": "no_files", "message": "name a file" }]
            }]
        });
        let artifact = plan_artifact(turn_uuid(), &plan, None);
        assert!(artifact.get("orders").is_none(), "{artifact}");
        assert_eq!(artifact["summary"], "Rejected: name a file");
        assert_eq!(artifact["steps"][0]["status"], "rejected");
    }
}
