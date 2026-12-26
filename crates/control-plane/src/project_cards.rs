//! Project task cards (R4c): the board cards the Command Center drags around, a separate
//! aggregate from swarm run tasks. A card may follow one swarm task via
//! `control_plane_task_id`; `record_launched_cards` creates cards at dispatch and
//! `sync_card_for_task` mirrors worker outcomes back onto them (actor `Kepler` events),
//! which is what routine card triggers listen to.

use std::collections::HashMap;

use axum::{
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{delete, get, post},
    Json, Router,
};
use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::Value;
use sqlx::Row;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{
    api::auth::node_error,
    auth::AuthContext,
    error::ApiError,
    evidence_stages::{card_stages, EvidenceStages, StageFacts},
    inbox::{add_notification, NewNotification},
    state::AppState,
};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/tasks", get(list_cards).post(create_card))
        .route("/api/v1/tasks/{task_id}", delete(delete_card))
        .route("/api/v1/tasks/{task_id}/move", post(move_card))
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct CardEventRecord {
    pub id: Uuid,
    pub timestamp: DateTime<Utc>,
    pub actor: String,
    pub summary: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub r#type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct CardRecord {
    pub id: Uuid,
    #[serde(skip)]
    pub organization_id: Uuid,
    pub key: String,
    #[serde(rename = "projectId")]
    pub project_id: Uuid,
    #[serde(rename = "repositoryId", skip_serializing_if = "Option::is_none")]
    pub repository_id: Option<Uuid>,
    pub title: String,
    pub description: String,
    pub status: String,
    pub priority: String,
    #[serde(rename = "assigneeUserId", skip_serializing_if = "Option::is_none")]
    pub assignee_user_id: Option<Uuid>,
    #[serde(rename = "assigneeAgentId", skip_serializing_if = "Option::is_none")]
    pub assignee_agent_id: Option<String>,
    #[serde(rename = "blockedReason", skip_serializing_if = "Option::is_none")]
    pub blocked_reason: Option<String>,
    #[serde(rename = "blockedBy", skip_serializing_if = "Option::is_none")]
    pub blocked_by: Option<String>,
    #[serde(rename = "dueDate", skip_serializing_if = "Option::is_none")]
    pub due_date: Option<String>,
    #[serde(rename = "linkedPrUrl", skip_serializing_if = "Option::is_none")]
    pub linked_pr_url: Option<String>,
    #[serde(rename = "sourceProvider", skip_serializing_if = "Option::is_none")]
    pub source_provider: Option<String>,
    #[serde(rename = "sourceUrl", skip_serializing_if = "Option::is_none")]
    pub source_url: Option<String>,
    #[serde(rename = "sourceRef", skip_serializing_if = "Option::is_none")]
    pub source_ref: Option<String>,
    #[serde(rename = "dependencyTaskIds")]
    pub dependency_task_ids: Vec<Uuid>,
    #[serde(rename = "linkedRunIds")]
    pub linked_run_ids: Vec<Uuid>,
    #[serde(rename = "controlPlaneTaskId", skip_serializing_if = "Option::is_none")]
    pub control_plane_task_id: Option<Uuid>,
    #[serde(rename = "workerName", skip_serializing_if = "Option::is_none")]
    pub worker_name: Option<String>,
    #[serde(rename = "routineId", skip_serializing_if = "Option::is_none")]
    pub routine_id: Option<Uuid>,
    #[serde(rename = "verticalId", skip_serializing_if = "Option::is_none")]
    pub vertical_id: Option<String>,
    #[serde(rename = "planId", skip_serializing_if = "Option::is_none")]
    pub plan_id: Option<Uuid>,
    /// The goal of the same project this card works toward.
    #[serde(rename = "goalId", skip_serializing_if = "Option::is_none")]
    pub goal_id: Option<Uuid>,
    /// The card this one sits under; absent for a root. Any depth.
    #[serde(rename = "parentId", skip_serializing_if = "Option::is_none")]
    pub parent_id: Option<Uuid>,
    /// Order among the cards that share a parent, ascending.
    pub position: i64,
    pub evidence: Vec<String>,
    /// Evidence taxonomy: the plan exists and has not started running.
    #[serde(rename = "planNotRun")]
    pub plan_not_run: bool,
    /// Evidence taxonomy: a worker reported the code done, with or without verified tests.
    #[serde(rename = "codeReportedDone")]
    pub code_reported_done: bool,
    /// Evidence taxonomy: a verification or test run passed and is recorded as evidence.
    #[serde(rename = "testVerified")]
    pub test_verified: bool,
    #[serde(rename = "createdBy")]
    pub created_by: Uuid,
    #[serde(rename = "createdAt")]
    pub created_at: DateTime<Utc>,
    #[serde(rename = "updatedAt")]
    pub updated_at: DateTime<Utc>,
    pub events: Vec<CardEventRecord>,
}

#[derive(sqlx::FromRow)]
struct CardRow {
    id: Uuid,
    organization_id: Uuid,
    key: String,
    project_id: Uuid,
    repository_id: Option<Uuid>,
    title: String,
    description: String,
    status: String,
    priority: String,
    assignee_user_id: Option<Uuid>,
    assignee_agent_id: Option<String>,
    dependency_task_ids: Vec<Uuid>,
    blocked_reason: Option<String>,
    blocked_by: Option<String>,
    due_date: Option<String>,
    linked_pr_url: Option<String>,
    source_provider: Option<String>,
    source_url: Option<String>,
    source_ref: Option<String>,
    linked_run_ids: Vec<Uuid>,
    control_plane_task_id: Option<Uuid>,
    worker_name: Option<String>,
    routine_id: Option<Uuid>,
    vertical_id: Option<String>,
    plan_id: Option<Uuid>,
    goal_id: Option<Uuid>,
    parent_id: Option<Uuid>,
    position: i64,
    evidence: Vec<String>,
    created_by: Uuid,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

const CARD_COLUMNS: &str =
    "id, organization_id, key, project_id, repository_id, title, description, status, \
    priority, assignee_user_id, assignee_agent_id, dependency_task_ids, blocked_reason, \
    blocked_by, due_date, linked_pr_url, source_provider, source_url, source_ref, \
    linked_run_ids, control_plane_task_id, worker_name, routine_id, vertical_id, plan_id, \
    goal_id, parent_id, position, evidence, created_by, created_at, updated_at";

impl CardRow {
    fn into_record(self, events: Vec<CardEventRecord>, stages: EvidenceStages) -> CardRecord {
        CardRecord {
            id: self.id,
            organization_id: self.organization_id,
            key: self.key,
            project_id: self.project_id,
            repository_id: self.repository_id,
            title: self.title,
            description: self.description,
            status: self.status,
            priority: self.priority,
            assignee_user_id: self.assignee_user_id,
            assignee_agent_id: self.assignee_agent_id,
            dependency_task_ids: self.dependency_task_ids,
            blocked_reason: self.blocked_reason,
            blocked_by: self.blocked_by,
            due_date: self.due_date,
            linked_pr_url: self.linked_pr_url,
            source_provider: self.source_provider,
            source_url: self.source_url,
            source_ref: self.source_ref,
            linked_run_ids: self.linked_run_ids,
            control_plane_task_id: self.control_plane_task_id,
            worker_name: self.worker_name,
            routine_id: self.routine_id,
            vertical_id: self.vertical_id,
            plan_id: self.plan_id,
            goal_id: self.goal_id,
            parent_id: self.parent_id,
            position: self.position,
            evidence: self.evidence,
            plan_not_run: stages.plan_not_run,
            code_reported_done: stages.code_reported_done,
            test_verified: stages.test_verified,
            created_by: self.created_by,
            created_at: self.created_at,
            updated_at: self.updated_at,
            events,
        }
    }
}

#[derive(sqlx::FromRow)]
struct EventRow {
    card_id: Uuid,
    id: Uuid,
    created_at: DateTime<Utc>,
    actor: String,
    summary: String,
    event_type: Option<String>,
    message: Option<String>,
}

async fn load_events(
    state: &AppState,
    card_ids: &[Uuid],
) -> anyhow::Result<HashMap<Uuid, Vec<CardEventRecord>>> {
    let mut grouped: HashMap<Uuid, Vec<CardEventRecord>> = HashMap::new();
    if card_ids.is_empty() {
        return Ok(grouped);
    }
    let rows = sqlx::query_as::<_, EventRow>(
        "SELECT card_id, id, created_at, actor, summary, type AS event_type, message \
         FROM project_card_events WHERE card_id = ANY($1) ORDER BY card_id, seq ASC",
    )
    .bind(card_ids)
    .fetch_all(&state.db)
    .await?;
    for row in rows {
        grouped
            .entry(row.card_id)
            .or_default()
            .push(CardEventRecord {
                id: row.id,
                timestamp: row.created_at,
                actor: row.actor,
                summary: row.summary,
                r#type: row.event_type,
                message: row.message,
            });
    }
    Ok(grouped)
}

async fn assemble(state: &AppState, rows: Vec<CardRow>) -> anyhow::Result<Vec<CardRecord>> {
    let ids: Vec<Uuid> = rows.iter().map(|row| row.id).collect();
    let events = load_events(state, &ids).await?;
    let stages = card_stages_for_rows(state, &rows).await?;
    Ok(rows
        .into_iter()
        .map(|row| {
            let id = row.id;
            let stages = stages.get(&id).copied().unwrap_or_default();
            row.into_record(events.get(&id).cloned().unwrap_or_default(), stages)
        })
        .collect())
}

/// Stages for a batch of cards, reading the linked swarm task's attempts and evidence once.
async fn card_stages_for_rows(
    state: &AppState,
    rows: &[CardRow],
) -> anyhow::Result<HashMap<Uuid, EvidenceStages>> {
    let task_ids: Vec<Uuid> = rows
        .iter()
        .filter_map(|row| row.control_plane_task_id)
        .collect();
    let mut facts = HashMap::new();
    if !task_ids.is_empty() {
        let task_rows = sqlx::query(
            "SELECT t.id, \
                 EXISTS(SELECT 1 FROM task_attempts a WHERE a.task_id = t.id), \
                 EXISTS(SELECT 1 FROM task_attempts a WHERE a.task_id = t.id AND a.status = 'done'), \
                 EXISTS(SELECT 1 FROM evidence_records e WHERE e.task_id = t.id), \
                 EXISTS(SELECT 1 FROM evidence_records e WHERE e.task_id = t.id AND e.passed = true) \
                     AND strpos(COALESCE(t.result_summary, ''), $2) = 0 \
             FROM tasks t WHERE t.id = ANY($1)",
        )
        .bind(&task_ids)
        .bind(crate::evidence_stages::UNPROVEN_MARK)
        .fetch_all(&state.db)
        .await?;
        for row in task_rows {
            let task_id: Uuid = row.try_get(0)?;
            facts.insert(
                task_id,
                StageFacts {
                    has_attempt: row.try_get(1)?,
                    attempt_done: row.try_get(2)?,
                    has_evidence: row.try_get(3)?,
                    passing_evidence: row.try_get(4)?,
                },
            );
        }
    }
    Ok(rows
        .iter()
        .map(|row| {
            let linked = row.control_plane_task_id.is_some();
            let observed = row
                .control_plane_task_id
                .and_then(|id| facts.get(&id))
                .copied()
                .unwrap_or_default();
            (row.id, card_stages(&row.status, linked, observed))
        })
        .collect())
}

pub(crate) async fn load_card(
    state: &AppState,
    organization_id: Uuid,
    card_id: Uuid,
) -> anyhow::Result<Option<CardRecord>> {
    let row = sqlx::query_as::<_, CardRow>(&format!(
        "SELECT {CARD_COLUMNS} FROM project_task_cards WHERE id = $1 AND organization_id = $2"
    ))
    .bind(card_id)
    .bind(organization_id)
    .fetch_optional(&state.db)
    .await?;
    match row {
        Some(row) => Ok(Some(assemble(state, vec![row]).await?.remove(0))),
        None => Ok(None),
    }
}

pub(crate) async fn load_card_by_control_plane_task(
    state: &AppState,
    control_plane_task_id: Uuid,
) -> anyhow::Result<Option<CardRecord>> {
    let row = sqlx::query_as::<_, CardRow>(&format!(
        "SELECT {CARD_COLUMNS} FROM project_task_cards WHERE control_plane_task_id = $1"
    ))
    .bind(control_plane_task_id)
    .fetch_optional(&state.db)
    .await?;
    match row {
        Some(row) => Ok(Some(assemble(state, vec![row]).await?.remove(0))),
        None => Ok(None),
    }
}

/// Node's `str(value, max)`: non-strings become "", then trim and slice to max chars.
pub(crate) fn str_port(value: Option<&Value>, max_chars: usize) -> String {
    match value.and_then(|v| v.as_str()) {
        Some(text) => text.trim().chars().take(max_chars).collect(),
        None => String::new(),
    }
}

pub(crate) fn opt_str_port(value: Option<&Value>, max_chars: usize) -> Option<String> {
    let text = str_port(value, max_chars);
    if text.is_empty() {
        None
    } else {
        Some(text)
    }
}

fn sanitize_http_url(raw: &str) -> Option<String> {
    let parsed = reqwest::Url::parse(raw.trim()).ok()?;
    if parsed.scheme() != "http" && parsed.scheme() != "https" {
        return None;
    }
    Some(parsed.to_string())
}

/// The products whose work Kepler shows and never changes: it is done where it lives.
pub(crate) const READ_ONLY_SOURCES: [&str; 1] = ["er0s"];

/// Where a card comes from: the product and its own name for the work there.
struct CardSource {
    provider: String,
    reference: String,
    url: Option<String>,
}

fn card_source(body: &Value) -> Option<CardSource> {
    Some(CardSource {
        provider: opt_str_port(body.get("sourceProvider"), 40)?,
        reference: opt_str_port(body.get("sourceRef"), 200)?,
        url: body
            .get("sourceUrl")
            .and_then(Value::as_str)
            .and_then(sanitize_http_url),
    })
}

/// What stands for "done" when a card gets there. An agent brings something to look at; the word of a
/// person is a proof, and it is written down as theirs.
fn proof_of_done(
    agent: bool,
    proven: bool,
    evidence: &mut Vec<String>,
    actor: &str,
) -> Result<(), &'static str> {
    if proven || !evidence.is_empty() {
        return Ok(());
    }
    if agent {
        return Err("Done needs a proof: send addEvidence with what was checked and its result.");
    }
    evidence.push(format!("Accepted by {actor}"));
    Ok(())
}

/// The next board key of a project: its prefix and the next number counted inside that project, so
/// every board starts at 1. The advisory lock makes two cards created at once get two numbers, and
/// `UNIQUE (project_id, key)` is the backstop.
pub(crate) async fn next_card_key(
    tx: &mut sqlx::PgConnection,
    project_id: Uuid,
    project_key: &str,
) -> Result<String, sqlx::Error> {
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
        .bind(format!("card-key:{project_id}"))
        .execute(&mut *tx)
        .await?;
    let next: i64 = sqlx::query_scalar(
        "SELECT COALESCE(MAX(substring(key from '-([0-9]{1,15})$')::bigint), 0) + 1 \
         FROM project_task_cards WHERE project_id = $1",
    )
    .bind(project_id)
    .fetch_one(&mut *tx)
    .await?;
    Ok(format!("{}-{}", task_key_prefix(project_key), next))
}

pub(crate) fn task_key_prefix(project_key: &str) -> String {
    let mut prefix: String = project_key
        .to_uppercase()
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric())
        .take(6)
        .collect();
    if prefix.is_empty() {
        prefix = "AUT".to_string();
    }
    prefix
}

pub(crate) async fn actor_name(state: &AppState, user_id: Uuid, email_fallback: &str) -> String {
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

pub(crate) async fn auth_context(
    state: &AppState,
    headers: &HeaderMap,
) -> Result<AuthContext, Response> {
    crate::api::auth::require_auth(state, headers)
        .await
        .map_err(|_| node_error(StatusCode::UNAUTHORIZED, "Authentication required"))
}

pub(crate) fn require_writer_node(
    role: crate::auth::Role,
    permission: &str,
) -> Result<(), Response> {
    if role.can_create_project() {
        Ok(())
    } else {
        Err(node_error(
            StatusCode::FORBIDDEN,
            format!("Insufficient role permissions ({permission} required)"),
        ))
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct CardListResponse {
    pub tasks: Vec<CardRecord>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct CardResponse {
    pub task: CardRecord,
}

#[utoipa::path(
    get,
    path = "/api/v1/tasks",
    tag = "tasks",
    responses(
        (status = 200, description = "Project task cards, newest first", body = CardListResponse),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn list_cards(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<CardListResponse>, ApiError> {
    let context = match auth_context(&state, &headers).await {
        Ok(context) => context,
        Err(_) => return Err(ApiError::unauthorized("Authentication required")),
    };
    let visible = crate::api::guards::visible_projects(&state, &context).await?;
    let rows = sqlx::query_as::<_, CardRow>(&format!(
        "SELECT {CARD_COLUMNS} FROM project_task_cards WHERE organization_id = $1 \
         AND ($2::uuid[] IS NULL OR project_id IS NULL OR project_id = ANY($2)) \
         AND NOT EXISTS (SELECT 1 FROM card_requests r WHERE r.card_id = project_task_cards.id \
             AND r.personal AND ($4 OR r.owner_id <> $3)) ORDER BY seq DESC"
    ))
    .bind(context.organization.id)
    .bind(visible.ids())
    .bind(context.user.id)
    .bind(context.agent)
    .fetch_all(&state.db)
    .await
    .map_err(ApiError::internal)?;
    Ok(Json(CardListResponse {
        tasks: assemble(&state, rows).await.map_err(ApiError::internal)?,
    }))
}

#[utoipa::path(
    post,
    path = "/api/v1/tasks",
    tag = "tasks",
    request_body(content = serde_json::Value, description = "Fields: `title`, `projectId`, `status`, `priority`, `description`, `repositoryId`, `assigneeUserId`, `assigneeAgentId`, `goalId`, `dependencyTaskIds`, `blockedReason`, `blockedBy`, `dueDate`, `linkedPrUrl`, `parentId`, `addEvidence`, `sourceProvider`, `sourceRef`, `sourceUrl`. `status` is one of backlog, todo, in_progress, in_review, blocked, done. Done needs `addEvidence` from an agent. `blockedBy` is `owner` only when a person must decide. The same `sourceProvider` and `sourceRef` update the card that is there."),
    responses(
        (status = 201, description = "Card created", body = CardResponse),
        (status = 400, description = "Validation error", body = crate::api::auth::NodeErrorBody),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn create_card(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    let context = match auth_context(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = require_writer_node(context.role, "tasks:write") {
        return response;
    }
    let title = str_port(body.get("title"), 200);
    if title.chars().count() < 2 {
        return node_error(
            StatusCode::BAD_REQUEST,
            "Task title must be at least 2 characters",
        );
    }
    let project_uuid = str_port(body.get("projectId"), 64).parse::<Uuid>().ok();
    let (project_id, project_key) = match project_uuid {
        Some(project_id) => {
            let row: Option<(Uuid, String, bool)> = match sqlx::query_as(
                "SELECT id, key, EXISTS (SELECT 1 FROM projects p WHERE p.id = $1 AND p.organization_id = $2) \
                 FROM projects WHERE id = $1 AND organization_id = $2",
            )
            .bind(project_id)
            .bind(context.organization.id)
            .fetch_optional(&state.db)
            .await
            {
                Ok(row) => row,
                Err(error) => return ApiError::internal(error).into_response(),
            };
            match row {
                Some((id, key, _))
                    if crate::governance::can_access_project_id(&state, &context, Some(id))
                        .await =>
                {
                    (id, key)
                }
                _ => return node_error(StatusCode::BAD_REQUEST, "Valid projectId is required"),
            }
        }
        None => return node_error(StatusCode::BAD_REQUEST, "Valid projectId is required"),
    };

    let source = card_source(&body);
    if let Some(source) = &source {
        let known =
            match card_from_source(&state.db, context.organization.id, project_id, source).await {
                Ok(known) => known,
                Err(error) => return ApiError::internal(error).into_response(),
            };
        if let Some(id) = known {
            return patch_from_source(&state, &context, id, &body).await;
        }
    }

    let status_raw = str_port(body.get("status"), 40);
    let status = if matches!(
        status_raw.as_str(),
        "backlog" | "todo" | "in_progress" | "in_review" | "blocked" | "done"
    ) {
        status_raw.clone()
    } else {
        "todo".to_string()
    };
    let priority_raw = str_port(body.get("priority"), 40);
    let priority = if matches!(
        priority_raw.as_str(),
        "critical" | "high" | "medium" | "low"
    ) {
        priority_raw.clone()
    } else {
        "medium".to_string()
    };
    let description = str_port(body.get("description"), 4000);
    let repository_id =
        parse_existing_repository(&state, context.organization.id, body.get("repositoryId")).await;
    let assignee_user_id = parse_existing_user(&state, body.get("assigneeUserId")).await;
    let assignee_agent_id = opt_str_port(body.get("assigneeAgentId"), 64);
    let goal_id = match body.get("goalId").and_then(|v| v.as_str()) {
        Some(raw) if !raw.trim().is_empty() => {
            match crate::project_goals::goal_of_project(
                &state.db,
                context.organization.id,
                project_id,
                raw,
            )
            .await
            {
                Ok(Some(id)) => Some(id),
                Ok(None) => {
                    return node_error(
                        StatusCode::BAD_REQUEST,
                        "goalId is not a goal of this project",
                    )
                }
                Err(error) => return ApiError::internal(error).into_response(),
            }
        }
        _ => None,
    };
    let dependency_task_ids = parse_uuid_list(body.get("dependencyTaskIds"), 20);
    let (blocked_reason, blocked_by) = if status == "blocked" {
        (
            opt_str_port(body.get("blockedReason"), 400),
            opt_str_port(body.get("blockedBy"), 120),
        )
    } else {
        (None, None)
    };
    let due_date = opt_str_port(body.get("dueDate"), 40);
    let linked_pr_url = body
        .get("linkedPrUrl")
        .and_then(|v| v.as_str())
        .and_then(sanitize_http_url);

    let parent_id_raw = str_port(body.get("parentId"), 64);
    let parent_uuid = if parent_id_raw.is_empty() {
        None
    } else {
        Some(parent_id_raw.parse::<Uuid>().ok())
    };
    let actor = actor_name(&state, context.user.id, &context.user.email).await;
    let mut evidence: Vec<String> = opt_str_port(body.get("addEvidence"), 500)
        .into_iter()
        .collect();
    if status == "done" {
        if let Err(why) = proof_of_done(context.agent, false, &mut evidence, &actor) {
            return node_error(StatusCode::CONFLICT, why);
        }
    }

    let mut tx = match state.db.begin().await {
        Ok(tx) => tx,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let key = match next_card_key(&mut tx, project_id, &project_key).await {
        Ok(key) => key,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    // The key holds the project's lock: a second request with the same work finds the first card here.
    if let Some(source) = &source {
        match card_from_source(&mut *tx, context.organization.id, project_id, source).await {
            Ok(Some(id)) => {
                drop(tx);
                return patch_from_source(&state, &context, id, &body).await;
            }
            Ok(None) => {}
            Err(error) => return ApiError::internal(error).into_response(),
        }
    }
    // A parent is a card of this same project; the new card goes last among its siblings.
    let parent_id: Option<Uuid> = match parent_uuid {
        None => None,
        Some(None) => {
            return node_error(
                StatusCode::BAD_REQUEST,
                "parentId is not a card of this project",
            )
        }
        Some(Some(parent)) => {
            let found: Option<Uuid> = match sqlx::query_scalar(
                "SELECT id FROM project_task_cards WHERE id = $1 AND project_id = $2 AND organization_id = $3",
            )
            .bind(parent)
            .bind(project_id)
            .bind(context.organization.id)
            .fetch_optional(&mut *tx)
            .await
            {
                Ok(found) => found,
                Err(error) => return ApiError::internal(error).into_response(),
            };
            match found {
                Some(id) => Some(id),
                None => {
                    return node_error(
                        StatusCode::BAD_REQUEST,
                        "parentId is not a card of this project",
                    )
                }
            }
        }
    };
    let card_id = Uuid::new_v4();
    let inserted = sqlx::query_as::<_, CardRow>(
        r#"
        INSERT INTO project_task_cards
            (id, organization_id, project_id, key, title, description, repository_id, status,
             priority, assignee_user_id, assignee_agent_id, dependency_task_ids, blocked_reason,
             blocked_by, due_date, linked_pr_url, created_by, goal_id, parent_id, evidence,
             source_provider, source_ref, source_url, position)
        VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17, $18, $19,
                $20, $21, $22, $23,
                COALESCE((SELECT MAX(position) FROM project_task_cards
                           WHERE project_id = $3 AND parent_id IS NOT DISTINCT FROM $19), 0) + 1024)
        RETURNING id, organization_id, key, project_id, repository_id, title, description, status, priority,
                  assignee_user_id, assignee_agent_id, dependency_task_ids, blocked_reason,
                  blocked_by, due_date, linked_pr_url, source_provider, source_url, source_ref,
                  linked_run_ids, control_plane_task_id, worker_name, routine_id, vertical_id,
                  plan_id, goal_id, parent_id, position, evidence, created_by, created_at, updated_at
        "#,
    )
    .bind(card_id)
    .bind(context.organization.id)
    .bind(project_id)
    .bind(&key)
    .bind(&title)
    .bind(&description)
    .bind(repository_id)
    .bind(&status)
    .bind(&priority)
    .bind(assignee_user_id)
    .bind(assignee_agent_id.as_deref())
    .bind(&dependency_task_ids)
    .bind(blocked_reason.as_deref())
    .bind(blocked_by.as_deref())
    .bind(due_date.as_deref())
    .bind(linked_pr_url.as_deref())
    .bind(context.user.id)
    .bind(goal_id)
    .bind(parent_id)
    .bind(&evidence)
    .bind(source.as_ref().map(|source| source.provider.as_str()))
    .bind(source.as_ref().map(|source| source.reference.as_str()))
    .bind(source.as_ref().and_then(|source| source.url.as_deref()))
    .fetch_one(&mut *tx)
    .await;
    let row = match inserted {
        Ok(row) => row,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    if let Err(error) =
        sqlx::query("INSERT INTO project_card_events (card_id, actor, summary) VALUES ($1, $2, $3)")
            .bind(card_id)
            .bind(&actor)
            .bind(format!("Created task {key}"))
            .execute(&mut *tx)
            .await
    {
        return ApiError::internal(error).into_response();
    }
    if let Err(error) = tx.commit().await {
        return ApiError::internal(error).into_response();
    }

    state
        .realtime
        .changed(context.organization.id, Some(project_id), "task_created");
    if let Some(assignee) = assignee_user_id {
        if assignee != context.user.id {
            let severity = if priority == "critical" {
                "critical"
            } else {
                "info"
            };
            let _ = add_notification(
                &state,
                context.organization.id,
                NewNotification {
                    source: "system",
                    severity,
                    kind: "needs_you",
                    title: format!("Assigned {key}: {title}"),
                    body: format!("Assigned by {actor} ({priority} priority)"),
                    project_id: Some(project_id),
                    task_id: None,
                    session_id: None,
                    approval_id: None,
                    workspace_id: None,
                    entity_type: Some("task".to_string()),
                    entity_id: Some(card_id.to_string()),
                    assigned_user_id: Some(assignee),
                    mentioned_user_ids: Vec::new(),
                },
            )
            .await;
        }
    }

    let record = CardRowIntoRecord::from_row(
        row,
        load_events(&state, &[card_id]).await.unwrap_or_default(),
    );
    (StatusCode::CREATED, Json(CardResponse { task: record })).into_response()
}

struct CardRowIntoRecord;

impl CardRowIntoRecord {
    fn from_row(row: CardRow, events: HashMap<Uuid, Vec<CardEventRecord>>) -> CardRecord {
        let id = row.id;
        let stages = card_stages(
            &row.status,
            row.control_plane_task_id.is_some(),
            StageFacts::default(),
        );
        row.into_record(events.get(&id).cloned().unwrap_or_default(), stages)
    }
}

async fn parse_existing_repository(
    state: &AppState,
    organization_id: Uuid,
    value: Option<&Value>,
) -> Option<Uuid> {
    let raw = str_port(value, 64);
    if raw.is_empty() {
        return None;
    }
    let uuid: Uuid = raw.parse().ok()?;
    sqlx::query_scalar("SELECT id FROM repositories WHERE id = $1 AND organization_id = $2")
        .bind(uuid)
        .bind(organization_id)
        .fetch_optional(&state.db)
        .await
        .ok()
        .flatten()
}

async fn parse_existing_user(state: &AppState, value: Option<&Value>) -> Option<Uuid> {
    let raw = str_port(value, 64);
    if raw.is_empty() {
        return None;
    }
    let uuid: Uuid = raw.parse().ok()?;
    sqlx::query_scalar("SELECT id FROM users WHERE id = $1")
        .bind(uuid)
        .fetch_optional(&state.db)
        .await
        .ok()
        .flatten()
}

fn parse_uuid_list(value: Option<&Value>, max: usize) -> Vec<Uuid> {
    match value.and_then(|v| v.as_array()) {
        Some(items) => items
            .iter()
            .filter_map(|item| item.as_str())
            .filter_map(|text| text.trim().parse::<Uuid>().ok())
            .take(max)
            .collect(),
        None => Vec::new(),
    }
}

/// Who changes a card: somebody on the board, or the product the work lives in.
#[derive(PartialEq)]
enum Origin {
    Board,
    Source,
}

pub(crate) async fn patch_card_response(
    state: &AppState,
    context: &AuthContext,
    card: CardRecord,
    body: &Value,
) -> Response {
    patch_card(state, context, card, body, Origin::Board).await
}

/// The card that already holds this work of another product: the oldest, when the owner linked a second one.
async fn card_from_source<'e>(
    db: impl sqlx::PgExecutor<'e>,
    organization_id: Uuid,
    project_id: Uuid,
    source: &CardSource,
) -> Result<Option<Uuid>, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT id FROM project_task_cards WHERE project_id = $1 AND organization_id = $2 \
         AND source_provider = $3 AND source_ref = $4 ORDER BY created_at, id LIMIT 1",
    )
    .bind(project_id)
    .bind(organization_id)
    .bind(&source.provider)
    .bind(&source.reference)
    .fetch_optional(db)
    .await
}

async fn patch_from_source(
    state: &AppState,
    context: &AuthContext,
    id: Uuid,
    body: &Value,
) -> Response {
    match load_card(state, context.organization.id, id).await {
        Ok(Some(card)) => patch_card(state, context, card, body, Origin::Source).await,
        Ok(None) => node_error(StatusCode::NOT_FOUND, "Task not found"),
        Err(error) => ApiError::internal(error).into_response(),
    }
}

async fn patch_card(
    state: &AppState,
    context: &AuthContext,
    card: CardRecord,
    body: &Value,
    origin: Origin,
) -> Response {
    let elsewhere = card
        .source_provider
        .as_deref()
        .is_some_and(|provider| READ_ONLY_SOURCES.contains(&provider));
    if elsewhere && origin == Origin::Board {
        return node_error(
            StatusCode::CONFLICT,
            "This work lives in another product. Open it there to change it.",
        );
    }
    let proven = card.test_verified;
    if let Err(response) = require_writer_node(context.role, "tasks:write") {
        return response;
    }
    let mut tx = match state.db.begin().await {
        Ok(tx) => tx,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let locked: Option<CardRow> = match sqlx::query_as::<_, CardRow>(&format!(
        "SELECT {CARD_COLUMNS} FROM project_task_cards WHERE id = $1 AND organization_id = $2 FOR UPDATE"
    ))
    .bind(card.id)
    .bind(context.organization.id)
    .fetch_optional(&mut *tx)
    .await
    {
        Ok(row) => row,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let Some(current) = locked else {
        return node_error(StatusCode::NOT_FOUND, "Task not found");
    };

    let mut changes: Vec<String> = Vec::new();
    let mut title = current.title.clone();
    if let Some(raw_title) = body.get("title").and_then(|v| v.as_str()) {
        if raw_title.trim().chars().count() >= 2 {
            title = str_port(Some(&Value::String(raw_title.to_string())), 200);
            if title != current.title {
                changes.push("title".to_string());
            }
        }
    }
    let description = match body.get("description") {
        Some(value) if value.is_string() => str_port(Some(value), 4000),
        _ => current.description.clone(),
    };
    let mut status = current.status.clone();
    if let Some(next) = body.get("status").and_then(|v| v.as_str()).filter(|value| {
        matches!(
            *value,
            "backlog" | "todo" | "in_progress" | "in_review" | "blocked" | "done"
        )
    }) {
        if next != status {
            changes.push(format!("status {status} -> {next}"));
            status = next.to_string();
        }
    }
    let mut priority = current.priority.clone();
    if let Some(next) = body
        .get("priority")
        .and_then(|v| v.as_str())
        .filter(|value| matches!(*value, "critical" | "high" | "medium" | "low"))
    {
        if next != priority {
            changes.push(format!("priority {priority} -> {next}"));
            priority = next.to_string();
        }
    }
    let presence = |key: &str| body.as_object().is_some_and(|map| map.contains_key(key));
    let assignee_user_id = if presence("assigneeUserId") {
        parse_existing_user(state, body.get("assigneeUserId")).await
    } else {
        current.assignee_user_id
    };
    let assignee_agent_id = if presence("assigneeAgentId") {
        opt_str_port(body.get("assigneeAgentId"), 64)
    } else {
        current.assignee_agent_id.clone()
    };
    let mut goal_id = current.goal_id;
    if presence("goalId") {
        let raw = body.get("goalId").and_then(|v| v.as_str()).unwrap_or("");
        let next = if raw.trim().is_empty() {
            None
        } else {
            match crate::project_goals::goal_of_project(
                &state.db,
                context.organization.id,
                current.project_id,
                raw,
            )
            .await
            {
                Ok(Some(id)) => Some(id),
                Ok(None) => {
                    return node_error(
                        StatusCode::BAD_REQUEST,
                        "goalId is not a goal of this project",
                    )
                }
                Err(error) => return ApiError::internal(error).into_response(),
            }
        };
        if next != goal_id {
            changes.push("goal".to_string());
            goal_id = next;
        }
    }
    let blocked_reason = if presence("blockedReason") {
        opt_str_port(body.get("blockedReason"), 400)
    } else {
        current.blocked_reason.clone()
    };
    let blocked_by = if presence("blockedBy") {
        opt_str_port(body.get("blockedBy"), 120)
    } else {
        current.blocked_by.clone()
    };
    let due_date = if presence("dueDate") {
        opt_str_port(body.get("dueDate"), 40)
    } else {
        current.due_date.clone()
    };
    let linked_pr_url = if presence("linkedPrUrl") {
        body.get("linkedPrUrl")
            .and_then(|v| v.as_str())
            .and_then(sanitize_http_url)
    } else {
        current.linked_pr_url.clone()
    };
    let mut dependency_task_ids = current.dependency_task_ids.clone();
    if presence("dependencyTaskIds") {
        if let Some(items) = body.get("dependencyTaskIds").and_then(|v| v.as_array()) {
            let mut kept: Vec<Uuid> = Vec::new();
            for item in items {
                let Some(text) = item.as_str() else { continue };
                let Ok(uuid) = text.trim().parse::<Uuid>() else {
                    continue;
                };
                if uuid == current.id {
                    continue;
                }
                let same_project: Option<Uuid> = sqlx::query_scalar(
                    "SELECT id FROM project_task_cards WHERE id = $1 AND project_id = $2",
                )
                .bind(uuid)
                .bind(current.project_id)
                .fetch_optional(&mut *tx)
                .await
                .unwrap_or(None);
                if same_project.is_some() {
                    kept.push(uuid);
                }
                if kept.len() >= 20 {
                    break;
                }
            }
            dependency_task_ids = kept;
            changes.push("sub-cards".to_string());
        }
    }
    let mut evidence = current.evidence.clone();
    if let Some(raw) = body.get("addEvidence").and_then(|v| v.as_str()) {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            let line: String = trimmed.chars().take(500).collect();
            // A product that tells the same thing every hour says it once.
            if !evidence.contains(&line) {
                evidence.push(line);
                changes.push("evidence added".to_string());
            }
        }
    }
    let actor = actor_name(state, context.user.id, &context.user.email).await;
    // Everything a person can read on a card, besides its state, its place and its people.
    let writes_words = [
        "title",
        "description",
        "blockedReason",
        "addEvidence",
        "linkedPrUrl",
        "goalId",
    ]
    .iter()
    .any(|field| presence(field));
    if let Err(refused) = crate::roadmap::board_change(
        &mut tx,
        context,
        current.id,
        (&current.status, &status),
        writes_words,
        &actor,
    )
    .await
    {
        return node_refusal(refused);
    }
    if status == "done" && current.status != "done" {
        if let Err(why) = proof_of_done(context.agent, proven, &mut evidence, &actor) {
            return node_error(StatusCode::CONFLICT, why);
        }
    }
    let source_url = body
        .get("sourceUrl")
        .and_then(Value::as_str)
        .filter(|_| origin == Origin::Source)
        .and_then(sanitize_http_url)
        .or(current.source_url);
    // A product read again with nothing new leaves the date alone, or every card would look fresh.
    let touched = origin == Origin::Board
        || !changes.is_empty()
        || description != current.description
        || blocked_by != current.blocked_by;

    if let Err(error) = sqlx::query(
        "UPDATE project_task_cards SET title = $2, description = $3, status = $4, priority = $5, \
         assignee_user_id = $6, assignee_agent_id = $7, dependency_task_ids = $8, \
         blocked_reason = $9, blocked_by = $10, due_date = $11, linked_pr_url = $12, \
         evidence = $13, goal_id = $15, source_url = $16, \
         updated_at = CASE WHEN $17 THEN now() ELSE updated_at END \
         WHERE id = $1 AND organization_id = $14",
    )
    .bind(current.id)
    .bind(&title)
    .bind(&description)
    .bind(&status)
    .bind(&priority)
    .bind(assignee_user_id)
    .bind(assignee_agent_id.as_deref())
    .bind(&dependency_task_ids)
    .bind(blocked_reason.as_deref())
    .bind(blocked_by.as_deref())
    .bind(due_date.as_deref())
    .bind(linked_pr_url.as_deref())
    .bind(&evidence)
    .bind(context.organization.id)
    .bind(goal_id)
    .bind(source_url.as_deref())
    .bind(touched)
    .execute(&mut *tx)
    .await
    {
        return ApiError::internal(error).into_response();
    }
    if !changes.is_empty() {
        if let Err(error) = sqlx::query(
            "INSERT INTO project_card_events (card_id, actor, summary) VALUES ($1, $2, $3)",
        )
        .bind(current.id)
        .bind(&actor)
        .bind(changes.join(", "))
        .execute(&mut *tx)
        .await
        {
            return ApiError::internal(error).into_response();
        }
    }
    if let Err(error) = tx.commit().await {
        return ApiError::internal(error).into_response();
    }
    state.realtime.changed(
        context.organization.id,
        Some(current.project_id),
        "task_updated",
    );
    match load_card(state, context.organization.id, current.id).await {
        Ok(Some(record)) => Json(CardResponse { task: record }).into_response(),
        Ok(None) => node_error(StatusCode::NOT_FOUND, "Task not found"),
        Err(error) => ApiError::internal(error).into_response(),
    }
}

/// A refusal of the Roadmap, in the words the board reads.
fn node_refusal(refused: ApiError) -> Response {
    let status = match refused.code.as_str() {
        "not_found" => StatusCode::NOT_FOUND,
        "conflict" => StatusCode::CONFLICT,
        _ => return refused.into_response(),
    };
    node_error(status, refused.message)
}

/// Where a card goes in the tree: under `parentId` (absent or empty for a root), before the sibling
/// `beforeId` (absent or empty for the end).
#[utoipa::path(
    post,
    path = "/api/v1/tasks/{task_id}/move",
    tag = "tasks",
    params(("task_id" = String, Path, description = "Task identifier")),
    request_body(content = serde_json::Value, description = "Fields: `parentId`, `beforeId`. It moves the card in the tree. Its status changes with `update_task`."),
    responses(
        (status = 200, description = "Card moved; its siblings are renumbered", body = CardResponse),
        (status = 400, description = "Parent or sibling is not valid, or the move would put a card under itself", body = crate::api::auth::NodeErrorBody),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "Card not found", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn move_card(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(task_id): Path<String>,
    Json(body): Json<Value>,
) -> Response {
    let context = match auth_context(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = require_writer_node(context.role, "tasks:write") {
        return response;
    }
    let Ok(card_id) = task_id.parse::<Uuid>() else {
        return node_error(StatusCode::NOT_FOUND, "Task not found");
    };
    let optional_id = |key: &str| -> Result<Option<Uuid>, ()> {
        let raw = str_port(body.get(key), 64);
        if raw.is_empty() {
            Ok(None)
        } else {
            raw.parse::<Uuid>().map(Some).map_err(|_| ())
        }
    };
    let (Ok(parent_id), Ok(before_id)) = (optional_id("parentId"), optional_id("beforeId")) else {
        return node_error(StatusCode::BAD_REQUEST, "parentId or beforeId is not valid");
    };
    let mut tx = match state.db.begin().await {
        Ok(tx) => tx,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let current: Option<(Uuid, String, Option<Uuid>)> = match sqlx::query_as(
        "SELECT project_id, key, parent_id FROM project_task_cards \
         WHERE id = $1 AND organization_id = $2 FOR UPDATE",
    )
    .bind(card_id)
    .bind(context.organization.id)
    .fetch_optional(&mut *tx)
    .await
    {
        Ok(row) => row,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let Some((project_id, key, _old_parent)) = current else {
        return node_error(StatusCode::NOT_FOUND, "Task not found");
    };
    if !crate::governance::can_access_project_id(&state, &context, Some(project_id)).await {
        return node_error(StatusCode::NOT_FOUND, "Task not found");
    }
    match crate::roadmap::hidden_from(&state.db, &context, card_id).await {
        Ok(false) => {}
        Ok(true) => return node_error(StatusCode::NOT_FOUND, "Task not found"),
        Err(error) => return error.into_response(),
    }
    // Moves of one project are serialised, so two moves cannot each look valid and together make a loop.
    if let Err(error) = sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
        .bind(format!("card-tree:{project_id}"))
        .execute(&mut *tx)
        .await
    {
        return ApiError::internal(error).into_response();
    }
    let mut parent_label: Option<String> = None;
    if let Some(parent) = parent_id {
        let found: Option<String> = match sqlx::query_scalar(
            "SELECT key FROM project_task_cards WHERE id = $1 AND project_id = $2",
        )
        .bind(parent)
        .bind(project_id)
        .fetch_optional(&mut *tx)
        .await
        {
            Ok(found) => found,
            Err(error) => return ApiError::internal(error).into_response(),
        };
        let Some(parent_key) = found else {
            return node_error(
                StatusCode::BAD_REQUEST,
                "parentId is not a card of this project",
            );
        };
        parent_label = Some(parent_key);
        // Not under itself, and not under anything that hangs below it.
        let loops: bool = match sqlx::query_scalar(
            "WITH RECURSIVE below(id) AS ( \
                 SELECT $1::uuid \
                 UNION \
                 SELECT c.id FROM project_task_cards c JOIN below b ON c.parent_id = b.id \
             ) SELECT EXISTS (SELECT 1 FROM below WHERE id = $2)",
        )
        .bind(card_id)
        .bind(parent)
        .fetch_one(&mut *tx)
        .await
        {
            Ok(loops) => loops,
            Err(error) => return ApiError::internal(error).into_response(),
        };
        if loops {
            return node_error(
                StatusCode::BAD_REQUEST,
                "A card cannot move under itself or under one of its own sub-cards",
            );
        }
    }
    let siblings: Vec<Uuid> = match sqlx::query_scalar(
        "SELECT id FROM project_task_cards \
         WHERE project_id = $1 AND parent_id IS NOT DISTINCT FROM $2 AND id <> $3 \
         ORDER BY position, seq",
    )
    .bind(project_id)
    .bind(parent_id)
    .bind(card_id)
    .fetch_all(&mut *tx)
    .await
    {
        Ok(rows) => rows,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let index = match before_id {
        None => siblings.len(),
        Some(before) => match siblings.iter().position(|id| *id == before) {
            Some(index) => index,
            None => {
                return node_error(
                    StatusCode::BAD_REQUEST,
                    "beforeId is not a card under that parent",
                )
            }
        },
    };
    let mut ordered = siblings;
    ordered.insert(index, card_id);
    let positions: Vec<i64> = (1..=ordered.len() as i64).map(|n| n * 1024).collect();
    if let Err(error) = sqlx::query(
        "UPDATE project_task_cards c SET position = o.position, \
             parent_id = CASE WHEN c.id = $3 THEN $4 ELSE c.parent_id END, \
             updated_at = CASE WHEN c.id = $3 THEN now() ELSE c.updated_at END \
         FROM unnest($1::uuid[], $2::bigint[]) AS o(id, position) WHERE c.id = o.id",
    )
    .bind(&ordered)
    .bind(&positions)
    .bind(card_id)
    .bind(parent_id)
    .execute(&mut *tx)
    .await
    {
        return ApiError::internal(error).into_response();
    }
    let actor = actor_name(&state, context.user.id, &context.user.email).await;
    let summary = match parent_label {
        Some(parent_key) => format!("moved under {parent_key}"),
        None => "moved to the top level".to_string(),
    };
    if let Err(error) =
        sqlx::query("INSERT INTO project_card_events (card_id, actor, summary) VALUES ($1, $2, $3)")
            .bind(card_id)
            .bind(&actor)
            .bind(format!("{key}: {summary}"))
            .execute(&mut *tx)
            .await
    {
        return ApiError::internal(error).into_response();
    }
    if let Err(error) = tx.commit().await {
        return ApiError::internal(error).into_response();
    }
    state
        .realtime
        .changed(context.organization.id, Some(project_id), "task_moved");
    match load_card(&state, context.organization.id, card_id).await {
        Ok(Some(record)) => Json(CardResponse { task: record }).into_response(),
        Ok(None) => node_error(StatusCode::NOT_FOUND, "Task not found"),
        Err(error) => ApiError::internal(error).into_response(),
    }
}

#[utoipa::path(
    delete,
    path = "/api/v1/tasks/{task_id}",
    tag = "tasks",
    params(("task_id" = String, Path, description = "Task identifier")),
    responses(
        (status = 200, description = "Card deleted", body = crate::api::auth::OkResponse),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "Card not found", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn delete_card(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(task_id): Path<String>,
) -> Response {
    let context = match auth_context(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = require_writer_node(context.role, "tasks:write") {
        return response;
    }
    let Ok(uuid) = task_id.parse::<Uuid>() else {
        return node_error(StatusCode::NOT_FOUND, "Task not found");
    };
    let card = match load_card(&state, context.organization.id, uuid).await {
        Ok(Some(card)) => card,
        Ok(None) => return node_error(StatusCode::NOT_FOUND, "Task not found"),
        Err(error) => return ApiError::internal(error).into_response(),
    };
    if !crate::governance::can_access_project_id(&state, &context, Some(card.project_id)).await {
        return node_error(StatusCode::NOT_FOUND, "Task not found");
    }
    match crate::roadmap::hidden_from(&state.db, &context, uuid).await {
        Ok(false) => {}
        Ok(true) => return node_error(StatusCode::NOT_FOUND, "Task not found"),
        Err(error) => return error.into_response(),
    }
    let mut tx = match state.db.begin().await {
        Ok(tx) => tx,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    if let Err(refused) = crate::roadmap::may_delete(&mut tx, &context, uuid).await {
        return node_refusal(refused);
    }
    let deleted =
        match sqlx::query("DELETE FROM project_task_cards WHERE id = $1 AND organization_id = $2")
            .bind(uuid)
            .bind(context.organization.id)
            .execute(&mut *tx)
            .await
        {
            Ok(result) => result,
            Err(error) => return ApiError::internal(error).into_response(),
        };
    if deleted.rows_affected() == 0 {
        return node_error(StatusCode::NOT_FOUND, "Task not found");
    }
    if let Err(error) = sqlx::query(
        "UPDATE project_task_cards SET dependency_task_ids = array_remove(dependency_task_ids, $1), \
         updated_at = now() WHERE organization_id = $2 AND $1 = ANY(dependency_task_ids)",
    )
    .bind(uuid)
    .bind(context.organization.id)
    .execute(&mut *tx)
    .await
    {
        return ApiError::internal(error).into_response();
    }
    match tx.commit().await {
        Ok(()) => {
            state
                .realtime
                .changed(context.organization.id, None, "task_deleted");
            Json(crate::api::auth::OkResponse { ok: true }).into_response()
        }
        Err(error) => ApiError::internal(error).into_response(),
    }
}

pub(crate) struct RemoteStatusChange {
    pub status: &'static str,
    pub summary: String,
    pub blocked_reason: Option<String>,
    pub blocked_by: Option<String>,
}

/// The pure core of launched-card following: only in-progress cards move.
pub(crate) fn apply_remote_status(
    card_status: &str,
    swarm_status: &str,
    result_summary: &str,
) -> Option<RemoteStatusChange> {
    if card_status != "in_progress" {
        return None;
    }
    match swarm_status {
        "done" => {
            let branch = extract_branch(result_summary);
            Some(RemoteStatusChange {
                status: "in_review",
                summary: match branch {
                    Some(branch) => format!("Ready to review on {branch}, not merged"),
                    None => "Ready to review".to_string(),
                },
                blocked_reason: None,
                blocked_by: None,
            })
        }
        "failed" => {
            let head = result_summary
                .split("; exit_code=")
                .next()
                .unwrap_or_default();
            // The worker did its part and the reviewer refused: the reason is what the reviewer wrote.
            let refused = result_summary.split_once("; review notes: ");
            let reason = match refused {
                Some((_, notes)) => format!("The reviewer refused it: {}", notes.trim()),
                None if head.trim() == "succeeded" => "The reviewer refused it".to_string(),
                None => head
                    .strip_prefix("failed: ")
                    .unwrap_or(head)
                    .trim()
                    .to_string(),
            };
            let reason = if reason.is_empty() {
                "The worker failed".to_string()
            } else {
                reason.chars().take(400).collect::<String>()
            };
            Some(RemoteStatusChange {
                status: "blocked",
                summary: reason.clone(),
                blocked_reason: Some(reason),
                blocked_by: Some("worker".to_string()),
            })
        }
        _ => None,
    }
}

fn extract_branch(summary: &str) -> Option<String> {
    let marker = "branch=Some(\"";
    let start = summary.find(marker)? + marker.len();
    let rest = &summary[start..];
    let end = rest.find('"')?;
    let branch = &rest[..end];
    if branch.is_empty() {
        None
    } else {
        Some(branch.to_string())
    }
}

/// Creates one card per dispatched task (idempotent per swarm task via the partial unique
/// index), then immediately applies any already-terminal worker outcome so fast workers do
/// not wait for the outcome hook.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn record_launched_cards(
    state: &AppState,
    organization_id: Uuid,
    project_id: Uuid,
    run_id: Uuid,
    actor_id: Uuid,
    actor_name: &str,
    tasks: &[(Uuid, String, String)],
    routine_id: Option<Uuid>,
) -> anyhow::Result<Vec<CardRecord>> {
    let project_key: String = sqlx::query_scalar("SELECT key FROM projects WHERE id = $1")
        .bind(project_id)
        .fetch_one(&state.db)
        .await
        .unwrap_or_default();
    let mut created: Vec<CardRecord> = Vec::new();
    for (task_id, title, agent) in tasks {
        let mut tx = state.db.begin().await?;
        let key = next_card_key(&mut tx, project_id, &project_key).await?;
        let card_id = Uuid::new_v4();
        let inserted = sqlx::query_as::<_, CardRow>(
            r#"
            INSERT INTO project_task_cards
                (id, organization_id, project_id, key, title, status, priority, linked_run_ids,
                 control_plane_task_id, worker_name, routine_id, created_by)
            VALUES ($1, $2, $3, $4, $5, 'in_progress', 'medium', ARRAY[$6], $7, $8, $9, $10)
            ON CONFLICT (control_plane_task_id) WHERE control_plane_task_id IS NOT NULL DO NOTHING
            RETURNING id, organization_id, key, project_id, repository_id, title, description, status, priority,
                      assignee_user_id, assignee_agent_id, dependency_task_ids, blocked_reason,
                      blocked_by, due_date, linked_pr_url, source_provider, source_url, source_ref,
                      linked_run_ids, control_plane_task_id, worker_name, routine_id, vertical_id,
                      plan_id, goal_id, parent_id, position, evidence, created_by, created_at, updated_at
            "#,
        )
        .bind(card_id)
        .bind(organization_id)
        .bind(project_id)
        .bind(&key)
        .bind(title.chars().take(200).collect::<String>())
        .bind(run_id)
        .bind(task_id)
        .bind(if agent.is_empty() { None } else { Some(agent.as_str()) })
        .bind(routine_id)
        .bind(actor_id)
        .fetch_optional(&mut *tx)
        .await?;
        let Some(row) = inserted else {
            tx.commit().await?;
            continue;
        };
        sqlx::query("INSERT INTO project_card_events (card_id, actor, summary) VALUES ($1, $2, 'Launched workers')")
            .bind(card_id)
            .bind(actor_name)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        let mut record = CardRowIntoRecord::from_row(
            row,
            load_events(state, &[card_id]).await.unwrap_or_default(),
        );
        record.linked_run_ids = vec![run_id];
        created.push(record);
    }
    // Catch-up: a worker may already be terminal before its card existed.
    let mut moved: Vec<CardRecord> = Vec::new();
    for record in &created {
        if let Some(task_id) = record.control_plane_task_id {
            if sync_card_for_task(state, task_id).await.unwrap_or(false) {
                if let Ok(Some(updated)) = load_card(state, organization_id, record.id).await {
                    moved.push(updated);
                }
            }
        }
    }
    if !moved.is_empty() {
        on_cards_moved(state, &moved).await;
    }
    Ok(created)
}

/// Mirrors one swarm task's terminal outcome onto its card. Returns whether the card moved.
pub(crate) async fn sync_card_for_task(state: &AppState, task_id: Uuid) -> anyhow::Result<bool> {
    sync_card(state, task_id, None).await
}

/// The same, for an order that was cut off: `place` says on the card where its work was left.
pub(crate) async fn sync_card(
    state: &AppState,
    task_id: Uuid,
    place: Option<&str>,
) -> anyhow::Result<bool> {
    let Some(card) = load_card_by_control_plane_task(state, task_id).await? else {
        return Ok(false);
    };
    if card.status != "in_progress" {
        return Ok(false);
    }
    let Some(task) = state.swarm.get_task(task_id).await? else {
        return Ok(false);
    };
    let Some(mut change) = apply_remote_status(
        &card.status,
        &task.status,
        task.result_summary.as_deref().unwrap_or_default(),
    ) else {
        return Ok(false);
    };
    if let (Some(place), Some(reason)) = (place, change.blocked_reason.as_mut()) {
        reason.push(' ');
        reason.push_str(place);
        change.summary.clone_from(reason);
    }
    let mut tx = state.db.begin().await?;
    sqlx::query(
        "UPDATE project_task_cards SET status = $3, blocked_reason = COALESCE($4, blocked_reason), \
         blocked_by = COALESCE($5, blocked_by), updated_at = now() \
         WHERE id = $1 AND organization_id = $2",
    )
    .bind(card.id)
    .bind(card.organization_id)
    .bind(change.status)
    .bind(change.blocked_reason.as_deref())
    .bind(change.blocked_by.as_deref())
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "INSERT INTO project_card_events (card_id, actor, summary) VALUES ($1, 'Kepler', $2)",
    )
    .bind(card.id)
    .bind(&change.summary)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    state
        .realtime
        .changed(card.organization_id, Some(card.project_id), "task_updated");
    let updated = load_card(state, card.organization_id, card.id)
        .await?
        .expect("card still exists after sync");
    on_cards_moved(state, std::slice::from_ref(&updated)).await;
    Ok(true)
}

/// The routines that wait for a card that stops, for one stopped outside this module.
pub(crate) async fn on_cards_stopped(state: &AppState, organization_id: Uuid, card: Uuid) {
    match load_card(state, organization_id, card).await {
        Ok(Some(card)) => on_cards_moved(state, std::slice::from_ref(&card)).await,
        Ok(None) => {}
        Err(error) => tracing::warn!(%error, %card, "failed to read a card that stopped"),
    }
}

/// Fires card-triggered routines for freshly moved cards. Routine-owned cards never
/// trigger (their own work must not start another routine).
pub(crate) async fn on_cards_moved(state: &AppState, cards: &[CardRecord]) {
    for card in cards {
        if card.routine_id.is_some() {
            continue;
        }
        let (trigger_kind, reason_verb) = match card.status.as_str() {
            "blocked" => ("card_failed", "failed"),
            "in_review" => ("card_ready", "ready"),
            _ => continue,
        };
        let last_summary = card
            .events
            .last()
            .map(|event| event.summary.as_str())
            .unwrap_or_default();
        let detail_line = card
            .blocked_reason
            .as_deref()
            .filter(|text| !text.is_empty())
            .unwrap_or(last_summary);
        let context = format!("Card {}: {}\n{}", card.key, card.title, detail_line);
        let routines = match crate::routines::routines_for_card_trigger(
            state,
            card.organization_id,
            card.project_id,
            trigger_kind,
        )
        .await
        {
            Ok(routines) => routines,
            Err(error) => {
                tracing::warn!(%error, "failed to list card-triggered routines");
                continue;
            }
        };
        for routine in routines {
            let reason = format!("{reason_verb}: {}", card.key);
            let brain = std::sync::Arc::new(crate::routines::ControlPlaneBrain);
            let runner = crate::routines::run_routine_boxed(
                state.clone(),
                brain,
                routine.id,
                reason,
                context.clone(),
            );
            tokio::spawn(async move {
                runner.await;
            });
        }
    }
}

/// Creates a task card from an external source inside the caller's transaction.
/// Returns the new card id and its board key; the caller links its own record to it.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn create_sourced_card(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    organization_id: Uuid,
    project_id: Uuid,
    project_key: &str,
    repository_id: Option<Uuid>,
    title: &str,
    description: &str,
    source_provider: &str,
    source_url: Option<&str>,
    source_ref: Option<&str>,
    created_by: Uuid,
    actor: &str,
    event_summary: &str,
) -> anyhow::Result<(Uuid, String)> {
    let key = next_card_key(tx, project_id, project_key).await?;
    let card_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO project_task_cards \
            (id, organization_id, project_id, key, title, description, repository_id, status, \
             priority, source_provider, source_url, source_ref, created_by) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, 'todo', 'medium', $8, $9, $10, $11)",
    )
    .bind(card_id)
    .bind(organization_id)
    .bind(project_id)
    .bind(&key)
    .bind(title.chars().take(200).collect::<String>())
    .bind(description.chars().take(4000).collect::<String>())
    .bind(repository_id)
    .bind(source_provider)
    .bind(source_url)
    .bind(source_ref)
    .bind(created_by)
    .execute(&mut **tx)
    .await?;
    sqlx::query("INSERT INTO project_card_events (card_id, actor, summary) VALUES ($1, $2, $3)")
        .bind(card_id)
        .bind(actor)
        .bind(event_summary)
        .execute(&mut **tx)
        .await?;
    Ok((card_id, key))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_follow_the_node_prefix_rules() {
        assert_eq!(task_key_prefix("sal-!"), "SAL");
        assert_eq!(task_key_prefix(""), "AUT");
        assert_eq!(task_key_prefix("longername"), "LONGER");
        assert_eq!(task_key_prefix("beta!"), "BETA");
    }

    #[test]
    fn remote_status_translation_matches_node() {
        let ready = apply_remote_status(
            "in_progress",
            "done",
            "finished; branch=Some(\"work/x/task-a\"); exit_code=0",
        )
        .expect("done moves the card");
        assert_eq!(ready.status, "in_review");
        assert_eq!(
            ready.summary,
            "Ready to review on work/x/task-a, not merged"
        );

        let ready_anon = apply_remote_status("in_progress", "done", "ok").expect("done moves");
        assert_eq!(ready_anon.summary, "Ready to review");

        let failed = apply_remote_status(
            "in_progress",
            "failed",
            "failed: wrote outside owned paths; exit_code=1",
        )
        .expect("failed moves the card");
        assert_eq!(failed.status, "blocked");
        assert_eq!(
            failed.blocked_reason.as_deref(),
            Some("wrote outside owned paths")
        );
        assert_eq!(failed.blocked_by.as_deref(), Some("worker"));

        let refused = apply_remote_status(
            "in_progress",
            "failed",
            "succeeded; exit_code=Some(0); reviewer=x/y; verdict=fail; evidence_passed=true; \
             cost_usd=None; review notes: a.py:3 the docstring is missing",
        )
        .expect("a refusal moves the card");
        assert_eq!(
            refused.blocked_reason.as_deref(),
            Some("The reviewer refused it: a.py:3 the docstring is missing"),
            "a blocked card never says that the work succeeded"
        );

        assert!(apply_remote_status("todo", "done", "").is_none());
        assert!(apply_remote_status("in_progress", "running", "").is_none());
    }

    /// Runs only with `KEPLER_TEST_DATABASE_URL`, like the other PostgreSQL cases.
    #[tokio::test]
    async fn each_project_numbers_its_own_cards_from_one() {
        let Ok(url) = std::env::var("KEPLER_TEST_DATABASE_URL") else {
            eprintln!("KEPLER_TEST_DATABASE_URL is unset: skipping the card key case");
            return;
        };
        let pool = sqlx::PgPool::connect(&url).await.expect("test database");
        sqlx::migrate!("../../migrations")
            .run(&pool)
            .await
            .expect("migrations");
        let (organization, first, second) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        let user: Uuid = sqlx::query_scalar(
            "INSERT INTO users (email, password_hash) VALUES ($1, 'x') RETURNING id",
        )
        .bind(format!("keys-{organization}@example.test"))
        .fetch_one(&pool)
        .await
        .expect("user");
        sqlx::query("INSERT INTO organizations (id, name) VALUES ($1, 'card-keys')")
            .bind(organization)
            .execute(&pool)
            .await
            .expect("organization");
        // Two projects whose keys share the six-letter prefix: they collided on the old global UNIQUE key.
        for (id, key) in [(first, "longername1"), (second, "longername2")] {
            sqlx::query(
                "INSERT INTO projects (id, organization_id, name, key) VALUES ($1, $2, $3, $4)",
            )
            .bind(id)
            .bind(organization)
            .bind(key)
            .bind(key)
            .execute(&pool)
            .await
            .expect("project");
        }
        let add = |project: Uuid, project_key: &'static str| {
            let pool = pool.clone();
            async move {
                let mut tx = pool.begin().await.expect("transaction");
                let key = next_card_key(&mut tx, project, project_key)
                    .await
                    .expect("key");
                sqlx::query(
                    "INSERT INTO project_task_cards (organization_id, project_id, key, title, created_by) \
                     VALUES ($1, $2, $3, 'card', $4)",
                )
                .bind(organization)
                .bind(project)
                .bind(&key)
                .bind(user)
                .execute(&mut *tx)
                .await
                .expect("card");
                tx.commit().await.expect("commit");
                key
            }
        };

        // Eight cards created at once in one project get eight different numbers.
        let mut keys = futures::future::join_all((0..8).map(|_| add(first, "longername1"))).await;
        keys.sort_by_key(|key| key.rsplit('-').next().and_then(|n| n.parse::<u32>().ok()));
        let expected: Vec<String> = (1..=8).map(|n| format!("LONGER-{n}")).collect();
        assert_eq!(keys, expected);

        // The other project starts at one, with the same prefix.
        assert_eq!(add(second, "longername2").await, "LONGER-1");
        // A deleted card does not stop the count of the cards that remain.
        sqlx::query("DELETE FROM project_task_cards WHERE project_id = $1 AND key = 'LONGER-3'")
            .bind(first)
            .execute(&pool)
            .await
            .expect("delete");
        assert_eq!(add(first, "longername1").await, "LONGER-9");

        for table in ["project_task_cards", "projects"] {
            sqlx::query(&format!("DELETE FROM {table} WHERE organization_id = $1"))
                .bind(organization)
                .execute(&pool)
                .await
                .expect("cleanup rows");
        }
        sqlx::query("DELETE FROM organizations WHERE id = $1")
            .bind(organization)
            .execute(&pool)
            .await
            .expect("cleanup");
        sqlx::query("DELETE FROM users WHERE id = $1")
            .bind(user)
            .execute(&pool)
            .await
            .expect("cleanup user");
    }
}
