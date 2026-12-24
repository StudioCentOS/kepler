//! Brain-notes adapter (R7): the four scoped Brains of one project (owner, team,
//! project, agents) over the canonical scoped store, in the shapes the desktop
//! gateway served. Reachability follows the gateway: a note is visible through a
//! project only when its scope is the project, its team, one of the team's
//! agents, or the owner's own scope for an owner caller.

use axum::{
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{
    api::auth::node_error,
    auth::AuthContext,
    brain::scoped::{
        BrainScopeTarget, NearDuplicateSuggestion, ScopedBrainEntry, ScopedBrainEntryDraft,
        ScopedBrainEntryPatch,
    },
    error::ApiError,
    evidence_stages::{card_stages, task_stages, StageFacts},
    governance::can_access_project_id,
    state::AppState,
};

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/v1/projects/{project_id}/brain-notes",
            get(list_notes).post(create_note),
        )
        .route(
            "/api/v1/projects/{project_id}/brain-notes/trash",
            post(trash_notes),
        )
        .route(
            "/api/v1/projects/{project_id}/brain-notes/{entry_id}",
            axum::routing::patch(patch_note),
        )
        .route(
            "/api/v1/projects/{project_id}/brain-notes/{entry_id}/promote",
            post(promote_note),
        )
        .route("/api/v1/plan/tasks", get(plan_task_statuses))
}

const ACCESS_DENIED: &str = "Access denied: you are not assigned to this project";
const NOTE_KINDS: &[&str] = &[
    "context",
    "decision",
    "standard",
    "policy",
    "lesson",
    "runbook",
    "pattern",
    "preference",
    "memory",
];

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

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct TeamAgentRef {
    pub id: String,
    pub name: String,
    pub role: String,
}

struct NotesContext {
    project_id: Uuid,
    team_id: Option<Uuid>,
    agents: Vec<TeamAgentRef>,
    owner_visible: bool,
}

async fn resolve_context(
    state: &AppState,
    context: &AuthContext,
    project_raw: &str,
) -> Result<NotesContext, Response> {
    let project_uuid = project_raw.trim().parse::<Uuid>().ok();
    let Some(project_uuid) = project_uuid else {
        return Err(node_error(StatusCode::NOT_FOUND, "Project not found"));
    };
    let exists: bool = sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS (SELECT 1 FROM projects WHERE organization_id = $1 AND id = $2)",
    )
    .bind(context.organization.id)
    .bind(project_uuid)
    .fetch_one(&state.db)
    .await
    .unwrap_or(false);
    if !exists {
        return Err(node_error(StatusCode::NOT_FOUND, "Project not found"));
    }
    if !can_access_project_id(state, context, Some(project_uuid)).await {
        return Err(node_error(StatusCode::FORBIDDEN, ACCESS_DENIED));
    }
    let team_id: Option<Uuid> = sqlx::query_scalar(
        "SELECT id FROM project_teams WHERE project_id = $1 ORDER BY created_at ASC LIMIT 1",
    )
    .bind(project_uuid)
    .fetch_optional(&state.db)
    .await
    .unwrap_or(None);
    let agent_rows: Vec<(Uuid, String, String)> = sqlx::query_as(
        "SELECT a.id, a.name, m.role FROM team_members m \
         JOIN agent_registrations a ON a.id = m.agent_id \
         JOIN team_versions tv ON tv.id = m.team_version_id \
         JOIN project_teams pt ON pt.id = tv.team_id \
         WHERE pt.project_id = $1 AND tv.version = pt.current_version \
         ORDER BY a.name ASC",
    )
    .bind(project_uuid)
    .fetch_all(&state.db)
    .await
    .unwrap_or_default();
    Ok(NotesContext {
        project_id: project_uuid,
        team_id,
        agents: agent_rows
            .into_iter()
            .map(|(id, name, role)| TeamAgentRef {
                id: id.to_string(),
                name,
                role,
            })
            .collect(),
        owner_visible: context.role == crate::auth::Role::Owner,
    })
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct BrainNoteRecord {
    pub id: Uuid,
    pub scope: String,
    #[serde(rename = "scopeId")]
    pub scope_id: Uuid,
    pub kind: String,
    pub title: String,
    pub content: String,
    pub tags: Vec<String>,
    pub status: String,
    pub version: i32,
    #[serde(rename = "sourceEntryId")]
    pub source_entry_id: Option<Uuid>,
    #[serde(rename = "updatedAt")]
    pub updated_at: DateTime<Utc>,
}

impl From<&ScopedBrainEntry> for BrainNoteRecord {
    fn from(entry: &ScopedBrainEntry) -> Self {
        BrainNoteRecord {
            id: entry.id,
            scope: entry.scope.clone(),
            scope_id: entry.scope_id,
            kind: entry.kind.clone(),
            title: entry.title.clone(),
            content: entry.content.clone(),
            tags: entry.tags.clone(),
            status: entry.status.clone(),
            version: entry.version,
            source_entry_id: entry.source_entry_id,
            updated_at: entry.updated_at,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct BrainNotesView {
    #[serde(rename = "teamId")]
    pub team_id: Option<Uuid>,
    pub agents: Vec<TeamAgentRef>,
    pub notes: Vec<BrainNoteRecord>,
    #[serde(rename = "ownerVisible")]
    pub owner_visible: bool,
    pub unavailable: Vec<String>,
}

fn reachable(notes_context: &NotesContext, entry: &ScopedBrainEntry, user_id: Uuid) -> bool {
    match entry.scope.as_str() {
        "owner" => notes_context.owner_visible && entry.scope_id == user_id,
        "project" => entry.scope_id == notes_context.project_id,
        "team" => Some(entry.scope_id) == notes_context.team_id,
        "agent" => notes_context
            .agents
            .iter()
            .any(|agent| agent.id == entry.scope_id.to_string()),
        _ => false,
    }
}

/// A whole folder goes in one request.
const TRASH_MAX: usize = 2000;

#[derive(Debug, Deserialize)]
pub struct ListNotesQuery {
    #[serde(default)]
    trash: bool,
}

/// Notes to delete, or to put back.
#[derive(Debug, Deserialize, ToSchema)]
pub struct TrashPayload {
    pub ids: Vec<Uuid>,
    /// Put them back instead, each with the status it had.
    #[serde(default)]
    pub restore: bool,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct TrashResponse {
    /// The notes that moved, as they are now.
    pub notes: Vec<BrainNoteRecord>,
    /// How many stayed where they were, because the caller may not move them.
    pub refused: usize,
}

#[utoipa::path(
    post,
    path = "/api/v1/projects/{project_id}/brain-notes/trash",
    tag = "brain",
    params(("project_id" = String, Path, description = "Project identifier")),
    request_body = TrashPayload,
    responses(
        (status = 200, description = "The notes that moved", body = TrashResponse),
        (status = 400, description = "No notes, or too many", body = crate::api::auth::NodeErrorBody),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Forbidden", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "Project or note not found", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn trash_notes(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(project_id): Path<String>,
    Json(body): Json<TrashPayload>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = require_writer_node(context.role, "projects:write") {
        return response;
    }
    let notes_context = match resolve_context(&state, &context, &project_id).await {
        Ok(ctx) => ctx,
        Err(response) => return response,
    };
    if body.ids.is_empty() || body.ids.len() > TRASH_MAX {
        return node_error(StatusCode::BAD_REQUEST, "Name 1 to 2000 notes.");
    }
    // Every note is checked before the first one moves: a wrong id changes nothing.
    for id in &body.ids {
        if let Err(response) =
            reachable_entry(&state, &context, &notes_context, &id.to_string()).await
        {
            return response;
        }
    }
    let mut notes = Vec::with_capacity(body.ids.len());
    let mut refused = 0;
    for id in &body.ids {
        let moved = state
            .scoped_brain
            .set_trashed(
                context.organization.id,
                *id,
                !body.restore,
                context.user.id,
                context.role.can_manage_members(),
            )
            .await;
        match moved {
            Ok(Some(entry)) => notes.push(BrainNoteRecord::from(&entry)),
            Ok(None) => {}
            Err(error) if error.is::<crate::brain::scoped::ScopedBrainEditForbidden>() => {
                refused += 1;
            }
            Err(error) => return ApiError::internal(error).into_response(),
        }
    }
    if notes.is_empty() && refused > 0 {
        return node_error(
            StatusCode::FORBIDDEN,
            "Members can delete only their own draft notes.",
        );
    }
    Json(TrashResponse { notes, refused }).into_response()
}

#[utoipa::path(
    get,
    path = "/api/v1/projects/{project_id}/brain-notes",
    tag = "brain",
    params(
        ("project_id" = String, Path, description = "Project identifier"),
        ("trash" = Option<bool>, Query, description = "Only the notes deleted in the last 30 days")
    ),
    responses(
        (status = 200, description = "Brain notes view", body = BrainNotesView),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Forbidden", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "Project not found", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn list_notes(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(project_id): Path<String>,
    Query(query): Query<ListNotesQuery>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    let notes_context = match resolve_context(&state, &context, &project_id).await {
        Ok(ctx) => ctx,
        Err(response) => return response,
    };
    let org = context.organization.id;
    let mut targets: Vec<(String, BrainScopeTarget)> = Vec::new();
    if notes_context.owner_visible {
        targets.push((
            "owner".to_string(),
            BrainScopeTarget {
                scope: "owner".to_string(),
                owner_user_id: Some(context.user.id),
                team_id: None,
                project_id: None,
                agent_id: None,
            },
        ));
    }
    targets.push((
        "project".to_string(),
        BrainScopeTarget {
            scope: "project".to_string(),
            owner_user_id: None,
            team_id: None,
            project_id: Some(notes_context.project_id),
            agent_id: None,
        },
    ));
    if let Some(team_id) = notes_context.team_id {
        targets.push((
            "team".to_string(),
            BrainScopeTarget {
                scope: "team".to_string(),
                owner_user_id: None,
                team_id: Some(team_id),
                project_id: None,
                agent_id: None,
            },
        ));
    }
    for agent in &notes_context.agents {
        if let Ok(agent_uuid) = agent.id.parse::<Uuid>() {
            targets.push((
                "agent".to_string(),
                BrainScopeTarget {
                    scope: "agent".to_string(),
                    owner_user_id: None,
                    team_id: None,
                    project_id: None,
                    agent_id: Some(agent_uuid),
                },
            ));
        }
    }

    let trash = if query.trash {
        match state.scoped_brain.trash(org).await {
            Ok(ids) => ids,
            Err(error) => return ApiError::internal(error).into_response(),
        }
    } else {
        Default::default()
    };
    let mut notes: Vec<BrainNoteRecord> = Vec::new();
    let mut unavailable: Vec<String> = Vec::new();
    for (scope_name, target) in &targets {
        match state.scoped_brain.list(org, target, None, None).await {
            Ok(entries) => {
                for entry in entries {
                    let shown = if query.trash {
                        trash.contains(&entry.id)
                    } else {
                        entry.status != "archived"
                    };
                    if shown {
                        notes.push(BrainNoteRecord::from(&entry));
                    }
                }
            }
            Err(error) => {
                tracing::warn!(%error, scope = scope_name, "brain-notes target read failed");
                if !unavailable.contains(scope_name) {
                    unavailable.push(scope_name.clone());
                }
            }
        }
    }
    Json(BrainNotesView {
        team_id: notes_context.team_id,
        agents: notes_context.agents.clone(),
        notes,
        owner_visible: notes_context.owner_visible,
        unavailable,
    })
    .into_response()
}

fn resolve_scope_target(
    notes_context: &NotesContext,
    scope_value: Option<&str>,
    agent_id_value: Option<&str>,
    user_id: Uuid,
) -> Option<BrainScopeTarget> {
    match scope_value {
        Some("owner") => {
            if notes_context.owner_visible {
                Some(BrainScopeTarget {
                    scope: "owner".to_string(),
                    owner_user_id: Some(user_id),
                    team_id: None,
                    project_id: None,
                    agent_id: None,
                })
            } else {
                None
            }
        }
        Some("project") => Some(BrainScopeTarget {
            scope: "project".to_string(),
            owner_user_id: None,
            team_id: None,
            project_id: Some(notes_context.project_id),
            agent_id: None,
        }),
        Some("team") => notes_context.team_id.map(|team_id| BrainScopeTarget {
            scope: "team".to_string(),
            owner_user_id: None,
            team_id: Some(team_id),
            project_id: None,
            agent_id: None,
        }),
        Some("agent") => {
            let wanted = agent_id_value?;
            let agent = notes_context
                .agents
                .iter()
                .find(|agent| agent.id == wanted)?;
            agent
                .id
                .parse::<Uuid>()
                .ok()
                .map(|agent_uuid| BrainScopeTarget {
                    scope: "agent".to_string(),
                    owner_user_id: None,
                    team_id: None,
                    project_id: None,
                    agent_id: Some(agent_uuid),
                })
        }
        _ => None,
    }
}

fn str_field(body: &Value, key: &str, max_chars: usize) -> String {
    match body.get(key).and_then(Value::as_str) {
        Some(text) => text.trim().chars().take(max_chars).collect(),
        None => String::new(),
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct BrainNoteResponse {
    pub note: BrainNoteRecord,
    #[serde(rename = "suggestedEntryId", skip_serializing_if = "Option::is_none")]
    pub suggested_entry_id: Option<Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub suggestion: Option<NearDuplicateSuggestion>,
}

#[utoipa::path(
    post,
    path = "/api/v1/projects/{project_id}/brain-notes",
    tag = "brain",
    params(("project_id" = String, Path, description = "Project identifier")),
    request_body(content = serde_json::Value, description = "Fields: `scope`, `agentId`, `kind`, `title`, `content`, `tags`."),
    responses(
        (status = 201, description = "Note created", body = BrainNoteResponse),
        (status = 400, description = "Validation error", body = crate::api::auth::NodeErrorBody),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Forbidden", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "Project not found", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn create_note(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(project_id): Path<String>,
    Json(body): Json<Value>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = require_writer_node(context.role, "projects:write") {
        return response;
    }
    let notes_context = match resolve_context(&state, &context, &project_id).await {
        Ok(ctx) => ctx,
        Err(response) => return response,
    };
    let scope_value = body.get("scope").and_then(Value::as_str);
    let agent_value = body.get("agentId").and_then(Value::as_str);
    let Some(target) =
        resolve_scope_target(&notes_context, scope_value, agent_value, context.user.id)
    else {
        return node_error(
            StatusCode::FORBIDDEN,
            "You cannot write to that Brain from this project.",
        );
    };
    let kind_raw = str_field(&body, "kind", 40);
    let kind = if NOTE_KINDS.contains(&kind_raw.as_str()) {
        kind_raw
    } else {
        "context".to_string()
    };
    let title = str_field(&body, "title", 4000);
    let content = str_field(&body, "content", 200_000);
    if title.trim().is_empty() || title.trim().len() > 200 {
        return node_error(
            StatusCode::BAD_REQUEST,
            "Brain title must contain 1 to 200 characters.",
        );
    }
    if content.len() > 100_000 {
        return node_error(
            StatusCode::BAD_REQUEST,
            "Brain content must be at most 100000 bytes.",
        );
    }
    let tags: Vec<String> = body
        .get("tags")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(|text| text.trim().chars().take(80).collect::<String>())
                .filter(|text| !text.is_empty())
                .take(20)
                .collect::<Vec<String>>()
        })
        .unwrap_or_default();
    let created = state
        .scoped_brain
        .create_with_suggestion(
            context.organization.id,
            &target,
            ScopedBrainEntryDraft {
                kind,
                title,
                content,
                tags,
                source_entry_id: None,
                actor_id: context.user.id,
            },
        )
        .await;
    match created {
        Ok((entry, suggestion)) => (
            StatusCode::CREATED,
            Json(BrainNoteResponse {
                note: BrainNoteRecord::from(&entry),
                suggested_entry_id: suggestion.as_ref().map(|item| item.id),
                suggestion,
            }),
        )
            .into_response(),
        Err(error) => ApiError::from_brain_error(error).into_response(),
    }
}

async fn reachable_entry(
    state: &AppState,
    context: &AuthContext,
    notes_context: &NotesContext,
    entry_raw: &str,
) -> Result<ScopedBrainEntry, Response> {
    let Ok(entry_uuid) = entry_raw.trim().parse::<Uuid>() else {
        return Err(node_error(StatusCode::NOT_FOUND, "Note not found"));
    };
    let entry = state
        .scoped_brain
        .get(context.organization.id, entry_uuid)
        .await
        .map_err(|error| ApiError::internal(error).into_response())?;
    let Some(entry) = entry else {
        return Err(node_error(StatusCode::NOT_FOUND, "Note not found"));
    };
    if !reachable(notes_context, &entry, context.user.id) {
        return Err(node_error(StatusCode::NOT_FOUND, "Note not found"));
    }
    Ok(entry)
}

#[utoipa::path(
    patch,
    path = "/api/v1/projects/{project_id}/brain-notes/{entry_id}",
    tag = "brain",
    params(
        ("project_id" = String, Path, description = "Project identifier"),
        ("entry_id" = String, Path, description = "Note identifier")
    ),
    request_body(content = serde_json::Value, description = "Fields: `title`, `content`, `tags`, `status`."),
    responses(
        (status = 200, description = "Note updated", body = BrainNoteResponse),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Forbidden", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "Project or note not found", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn patch_note(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((project_id, entry_id)): Path<(String, String)>,
    Json(body): Json<Value>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = require_writer_node(context.role, "projects:write") {
        return response;
    }
    let notes_context = match resolve_context(&state, &context, &project_id).await {
        Ok(ctx) => ctx,
        Err(response) => return response,
    };
    let entry = match reachable_entry(&state, &context, &notes_context, &entry_id).await {
        Ok(entry) => entry,
        Err(response) => return response,
    };
    let title = body
        .get("title")
        .and_then(Value::as_str)
        .map(|text| text.trim().chars().take(4000).collect::<String>());
    let content = body
        .get("content")
        .and_then(Value::as_str)
        .map(|text| text.trim().chars().take(200_000).collect::<String>());
    let tags = body.get("tags").and_then(Value::as_array).map(|items| {
        items
            .iter()
            .filter_map(Value::as_str)
            .map(|text| text.trim().chars().take(80).collect::<String>())
            .filter(|text| !text.is_empty())
            .take(20)
            .collect::<Vec<_>>()
    });
    let status = body
        .get("status")
        .and_then(Value::as_str)
        .filter(|value| ["draft", "active", "archived"].contains(value))
        .map(str::to_string);
    let updated = state
        .scoped_brain
        .update(
            context.organization.id,
            entry.id,
            ScopedBrainEntryPatch {
                title,
                content,
                tags,
                status,
                actor_id: context.user.id,
                can_manage: context.role.can_manage_members(),
            },
        )
        .await;
    match updated {
        Ok(Some(entry)) => Json(BrainNoteResponse {
            note: BrainNoteRecord::from(&entry),
            suggested_entry_id: None,
            suggestion: None,
        })
        .into_response(),
        Ok(None) => node_error(StatusCode::NOT_FOUND, "Note not found"),
        Err(error) => {
            if error
                .downcast_ref::<crate::brain::scoped::ScopedBrainEditForbidden>()
                .is_some()
            {
                let _ = entry;
                node_error(
                    StatusCode::FORBIDDEN,
                    "Members can modify only their own draft Brain entries.",
                )
            } else if let Some(blocked) =
                error.downcast_ref::<crate::brain::defense::MemoryDefenseBlocked>()
            {
                node_error(StatusCode::UNPROCESSABLE_ENTITY, blocked.to_string())
            } else {
                let message = error.to_string();
                if message.contains("Approved engineering decisions") {
                    node_error(StatusCode::CONFLICT, message)
                } else {
                    ApiError::internal(error).into_response()
                }
            }
        }
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/projects/{project_id}/brain-notes/{entry_id}/promote",
    tag = "brain",
    params(
        ("project_id" = String, Path, description = "Project identifier"),
        ("entry_id" = String, Path, description = "Note identifier")
    ),
    request_body(content = serde_json::Value, description = "Fields: `targetScope`, `agentId`."),
    responses(
        (status = 201, description = "Note promoted", body = BrainNoteResponse),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Forbidden", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "Project or note not found", body = crate::api::auth::NodeErrorBody),
        (status = 422, description = "Promotion not allowed", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn promote_note(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((project_id, entry_id)): Path<(String, String)>,
    Json(body): Json<Value>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = require_writer_node(context.role, "projects:write") {
        return response;
    }
    let notes_context = match resolve_context(&state, &context, &project_id).await {
        Ok(ctx) => ctx,
        Err(response) => return response,
    };
    let entry = match reachable_entry(&state, &context, &notes_context, &entry_id).await {
        Ok(entry) => entry,
        Err(response) => return response,
    };
    let target_scope = body.get("targetScope").and_then(Value::as_str);
    let agent_value = body.get("agentId").and_then(Value::as_str);
    let Some(target) =
        resolve_scope_target(&notes_context, target_scope, agent_value, context.user.id)
    else {
        return node_error(
            StatusCode::FORBIDDEN,
            "You cannot copy into that Brain from this project.",
        );
    };
    if !context.role.can_manage_members() {
        return node_error(
            StatusCode::FORBIDDEN,
            "Only an owner or admin can promote Brain entries.",
        );
    }
    if entry.status != "active" {
        return node_error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "Only an active Brain entry can be promoted.",
        );
    }
    // The hierarchy is Owner -> Team -> Project -> Agent, and an agent note can also be copied
    // back up to its own project's team (the Brain Vault offers "Copy to team").
    let transition_ok = match (entry.scope.as_str(), target.scope.as_str()) {
        ("owner", "team") => true,
        ("agent", "team") => true,
        ("team", "project") => {
            // The team must belong to this project, and the target is this project.
            let source_project: Option<Uuid> =
                sqlx::query_scalar("SELECT project_id FROM project_teams WHERE id = $1")
                    .bind(entry.scope_id)
                    .fetch_optional(&state.db)
                    .await
                    .unwrap_or(None);
            source_project == Some(notes_context.project_id)
        }
        ("project", "agent") => {
            // The agent must be dedicated to the source project.
            let agent_project: Option<Option<Uuid>> = match target.agent_id {
                Some(agent_uuid) => sqlx::query_scalar(
                    "SELECT project_id FROM agent_registrations WHERE id = $1 AND organization_id = $2",
                )
                .bind(agent_uuid)
                .bind(context.organization.id)
                .fetch_optional(&state.db)
                .await
                .unwrap_or(None),
                None => None,
            };
            agent_project.flatten() == Some(entry.scope_id)
        }
        _ => false,
    };
    if !transition_ok {
        let (status, message) = match (entry.scope.as_str(), target.scope.as_str()) {
            ("team", "project") => (
                StatusCode::FORBIDDEN,
                "A Team Brain entry can only be promoted to its own project.",
            ),
            ("project", "agent") => (
                StatusCode::FORBIDDEN,
                "Project Brain can only be promoted to an agent dedicated to the same project.",
            ),
            _ => (
                StatusCode::UNPROCESSABLE_ENTITY,
                "Brain promotions must follow Owner -> Team -> Project -> Agent, or copy an agent note to its team.",
            ),
        };
        return node_error(status, message);
    }
    match state
        .scoped_brain
        .promote(context.organization.id, &entry, &target, context.user.id)
        .await
    {
        Ok(promoted) => (
            StatusCode::CREATED,
            Json(BrainNoteResponse {
                note: BrainNoteRecord::from(&promoted),
                suggested_entry_id: None,
                suggestion: None,
            }),
        )
            .into_response(),
        Err(error) => ApiError::from_brain_error(error).into_response(),
    }
}

#[derive(Debug, Deserialize)]
pub struct PlanTasksQuery {
    #[serde(default)]
    pub ids: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct PlanTaskStatusRecord {
    #[serde(rename = "taskId")]
    pub task_id: String,
    pub status: String,
    pub summary: String,
    /// Evidence taxonomy: the plan exists and has not started running.
    #[serde(rename = "planNotRun")]
    pub plan_not_run: bool,
    /// Evidence taxonomy: a worker reported the code done, with or without verified tests.
    #[serde(rename = "codeReportedDone")]
    pub code_reported_done: bool,
    /// Evidence taxonomy: a verification or test run passed and is recorded as evidence.
    #[serde(rename = "testVerified")]
    pub test_verified: bool,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct PlanTasksResponse {
    pub tasks: Vec<PlanTaskStatusRecord>,
}

#[derive(sqlx::FromRow)]
struct PlanCardStageRow {
    status: String,
    summary: Option<String>,
    linked_task: Option<Uuid>,
    task_status: Option<String>,
    task_summary: Option<String>,
    has_attempt: bool,
    attempt_done: bool,
    has_evidence: bool,
    passing_evidence: bool,
}

#[derive(sqlx::FromRow)]
struct PlanTaskStageRow {
    status: String,
    summary: Option<String>,
    has_attempt: bool,
    attempt_done: bool,
    has_evidence: bool,
    passing_evidence: bool,
}

#[utoipa::path(
    get,
    path = "/api/v1/plan/tasks",
    tag = "brain",
    params(("ids" = Option<String>, Query, description = "Comma-separated task ids")),
    responses(
        (status = 200, description = "Task statuses", body = PlanTasksResponse),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn plan_task_statuses(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<PlanTasksQuery>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    let org = context.organization.id;
    let visible = match crate::api::guards::visible_projects(&state, &context).await {
        Ok(visible) => visible.ids(),
        Err(error) => return error.into_response(),
    };
    let raw_ids: String = query.ids.unwrap_or_default().chars().take(800).collect();
    let ids: Vec<Uuid> = raw_ids
        .split(',')
        .filter_map(|part| part.trim().parse::<Uuid>().ok())
        .take(20)
        .collect();
    let mut tasks: Vec<PlanTaskStatusRecord> = Vec::new();
    for task_id in ids {
        let row: Option<PlanCardStageRow> = sqlx::query_as(
            "SELECT c.status AS status, c.blocked_reason AS summary, \
                 c.control_plane_task_id AS linked_task, t.status AS task_status, \
                 t.result_summary AS task_summary, \
                 COALESCE(EXISTS(SELECT 1 FROM task_attempts a WHERE a.task_id = t.id), false) AS has_attempt, \
                 COALESCE(EXISTS(SELECT 1 FROM task_attempts a WHERE a.task_id = t.id AND a.status = 'done'), false) AS attempt_done, \
                 COALESCE(EXISTS(SELECT 1 FROM evidence_records e WHERE e.task_id = t.id), false) AS has_evidence, \
                 COALESCE(EXISTS(SELECT 1 FROM evidence_records e WHERE e.task_id = t.id AND e.passed = true), false) AS passing_evidence \
             FROM project_task_cards c LEFT JOIN tasks t ON t.id = c.control_plane_task_id \
             WHERE c.organization_id = $1 AND c.id = $2 \
               AND ($3::uuid[] IS NULL OR c.project_id IS NULL OR c.project_id = ANY($3))",
        )
        .bind(org)
        .bind(task_id)
        .bind(&visible)
        .fetch_optional(&state.db)
        .await
        .unwrap_or(None);
        if let Some(row) = row {
            let stages = if let Some(task_status) = row.task_status.as_deref() {
                task_stages(
                    task_status,
                    row.task_summary.as_deref(),
                    StageFacts {
                        has_attempt: row.has_attempt,
                        attempt_done: row.attempt_done,
                        has_evidence: row.has_evidence,
                        passing_evidence: row.passing_evidence,
                    },
                )
            } else {
                card_stages(
                    &row.status,
                    row.linked_task.is_some(),
                    StageFacts::default(),
                )
            };
            tasks.push(PlanTaskStatusRecord {
                task_id: task_id.to_string(),
                status: row.status,
                summary: row.summary.unwrap_or_default(),
                plan_not_run: stages.plan_not_run,
                code_reported_done: stages.code_reported_done,
                test_verified: stages.test_verified,
            });
            continue;
        }
        let task: Option<PlanTaskStageRow> = sqlx::query_as(
            "SELECT t.status AS status, t.result_summary AS summary, \
                 EXISTS(SELECT 1 FROM task_attempts a WHERE a.task_id = t.id) AS has_attempt, \
                 EXISTS(SELECT 1 FROM task_attempts a WHERE a.task_id = t.id AND a.status = 'done') AS attempt_done, \
                 EXISTS(SELECT 1 FROM evidence_records e WHERE e.task_id = t.id) AS has_evidence, \
                 EXISTS(SELECT 1 FROM evidence_records e WHERE e.task_id = t.id AND e.passed = true) AS passing_evidence \
             FROM tasks t \
             JOIN runs r ON r.id = t.run_id \
             JOIN projects p ON p.id = r.project_id \
             WHERE p.organization_id = $1 AND t.id = $2 \
               AND ($3::uuid[] IS NULL OR p.id = ANY($3))",
        )
        .bind(org)
        .bind(task_id)
        .bind(&visible)
        .fetch_optional(&state.db)
        .await
        .unwrap_or(None);
        if let Some(task) = task {
            let stages = task_stages(
                &task.status,
                task.summary.as_deref(),
                StageFacts {
                    has_attempt: task.has_attempt,
                    attempt_done: task.attempt_done,
                    has_evidence: task.has_evidence,
                    passing_evidence: task.passing_evidence,
                },
            );
            tasks.push(PlanTaskStatusRecord {
                task_id: task_id.to_string(),
                status: task.status,
                summary: task.summary.unwrap_or_default(),
                plan_not_run: stages.plan_not_run,
                code_reported_done: stages.code_reported_done,
                test_verified: stages.test_verified,
            });
        }
    }
    Json(PlanTasksResponse { tasks }).into_response()
}
