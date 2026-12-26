use std::convert::Infallible;

use axum::{
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::{
        sse::{Event, KeepAlive, Sse},
        IntoResponse, Response,
    },
    routing::{get, patch, post},
    Json, Router,
};
use futures::{Stream, StreamExt};
use serde::Deserialize;
use serde_json::{json, Value};
use tokio_stream::wrappers::BroadcastStream;
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use super::models::{EvidenceRecord, Memory, ProjectTree, Run, SwarmEvent, Task};
use crate::{
    api::guards,
    error::ApiError,
    inbox::{add_notification, NewNotification},
    state::AppState,
};

#[derive(Debug, Deserialize, ToSchema)]
pub struct CreateRunPayload {
    pub project_id: Uuid,
    pub goal: String,
}

#[derive(Debug, Deserialize, IntoParams, ToSchema)]
pub struct ListRunsParams {
    /// Project to list the swarm runs of. Omit it for the Command Center's organization list.
    pub project_id: Option<Uuid>,
}

/// The Command Center dispatch form payload (old Node shape). Kept beside the swarm
/// `CreateRunPayload` so the existing project-scoped API keeps its contract.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct NodeCreateRunPayload {
    #[serde(default, alias = "agent_id")]
    agent_id: Option<String>,
    #[serde(default, alias = "project_id")]
    project_id: Option<String>,
    #[serde(default, alias = "repository_id")]
    repository_id: Option<String>,
    #[serde(default, alias = "task_id")]
    task_id: Option<String>,
    #[serde(default)]
    branch: Option<String>,
    #[serde(default)]
    summary: Option<String>,
    #[serde(default)]
    goal: Option<String>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct CreateTaskPayload {
    pub agent: String,
    pub title: String,
    #[serde(default)]
    pub depends_on: Vec<Uuid>,
    pub acceptance_criteria: String,
    #[serde(default)]
    pub priority: i32,
}

#[derive(Debug, Deserialize, IntoParams, ToSchema)]
pub struct ReadyTasksParams {
    pub limit: Option<u32>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct UpdateTaskPayload {
    pub status: String,
    pub result_summary: Option<String>,
    /// What was checked and its result. A card reaches `done` only with one.
    #[serde(default, rename = "addEvidence")]
    pub add_evidence: Option<String>,
    /// Why a card is `blocked`, in one sentence the person can answer.
    #[serde(default, rename = "blockedReason")]
    pub blocked_reason: Option<String>,
    /// `owner` puts the card in the column of what waits for a person: money, contracts, releases,
    /// personal data. Every other stop is the agents' to clear.
    #[serde(default, rename = "blockedBy")]
    pub blocked_by: Option<String>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct CreateEvidencePayload {
    pub run_id: Uuid,
    pub commit_sha: String,
    pub commands: Vec<String>,
    pub exit_codes: Vec<i32>,
    pub test_report: String,
    pub artifact_url: Option<String>,
    pub passed: bool,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct CreateMemoryPayload {
    pub agent: String,
    pub kind: String,
    pub title: String,
    pub content: String,
    #[serde(default = "default_importance")]
    pub importance: u8,
}

#[derive(Debug, Deserialize, IntoParams, ToSchema)]
pub struct SearchMemoryParams {
    pub q: Option<String>,
    /// Include `draft` memories. Off by default: the Brain reads approved text only.
    #[serde(default)]
    pub include_draft: bool,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct UpdateMemoryPayload {
    /// One of `draft`, `approved`, `rejected`.
    pub status: String,
    pub reviewer: Option<String>,
}

fn default_importance() -> u8 {
    5
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/runs", post(create_run).get(list_runs))
        .route("/api/v1/runs/{run_id}", get(get_run))
        .route("/api/v1/runs/{run_id}/stop", post(stop_run))
        .route("/api/v1/runs/{run_id}/tasks", post(create_task))
        .route("/api/v1/runs/{run_id}/tasks/ready", get(ready_tasks))
        .route("/api/v1/tasks/{task_id}", get(get_task).patch(update_task))
        .route(
            "/api/v1/tasks/{task_id}/evidence",
            post(create_evidence).get(list_evidence),
        )
        .route(
            "/api/v1/projects/{project_id}/memories",
            post(add_memory).get(search_memories),
        )
        .route(
            "/api/v1/projects/{project_id}/memories/{memory_id}",
            patch(update_memory),
        )
        .route("/api/v1/projects/{project_id}/tree", get(project_tree))
        .route("/api/v1/runs/{run_id}/events", get(stream_events))
}

#[utoipa::path(
    post,
    path = "/api/v1/runs",
    tag = "runs",
    request_body(content = serde_json::Value, description = "Fields: `summary`, `agentId`, `projectId`, `repositoryId`, `taskId`."),
    responses(
        (status = 200, description = "Run created (swarm shape: bare Run)", body = Run),
        (status = 201, description = "Run created (Command Center shape: { run })", body = serde_json::Value),
        (status = 400, description = "Invalid Command Center payload", body = crate::api::auth::NodeErrorBody),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Forbidden", body = ApiError),
        (status = 422, description = "Validation error", body = ApiError)
    )
)]
pub async fn create_run(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    if is_node_run_payload(&body) {
        return create_node_run(state, headers, body).await;
    }
    let payload: CreateRunPayload = match serde_json::from_value(body) {
        Ok(payload) => payload,
        Err(error) => return ApiError::validation(error.to_string()).into_response(),
    };
    if let Err(error) = guards::ensure_project_access(&state, &headers, payload.project_id).await {
        return error.into_response();
    }
    match create_pinned_run(&state, payload.project_id, payload.goal, None).await {
        Ok((run, _event)) => Json(run).into_response(),
        Err(error) => error.into_response(),
    }
}

#[utoipa::path(
    get,
    path = "/api/v1/runs",
    tag = "runs",
    params(ListRunsParams),
    responses(
        (status = 200, description = "Project runs as a bare array when project_id is given; otherwise { runs: AgentRun[] } for the Command Center", body = serde_json::Value),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Forbidden", body = ApiError)
    )
)]
pub async fn list_runs(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(params): Query<ListRunsParams>,
) -> Response {
    if let Some(project_id) = params.project_id {
        if let Err(error) = guards::ensure_project_access(&state, &headers, project_id).await {
            return error.into_response();
        }
        let runs = match state.swarm.list_runs(project_id).await {
            Ok(runs) => runs,
            Err(error) => return ApiError::internal(error).into_response(),
        };
        return Json(runs).into_response();
    }

    let context = match crate::api::auth::require_auth(&state, &headers).await {
        Ok(context) => context,
        Err(_) => {
            return crate::api::auth::node_error(
                StatusCode::UNAUTHORIZED,
                "Authentication required",
            );
        }
    };
    let privileged = matches!(
        context.role,
        crate::auth::Role::Owner | crate::auth::Role::Admin
    );
    let runs = match state
        .swarm
        .list_visible_runs(context.organization.id, context.user.id, privileged)
        .await
    {
        Ok(runs) => runs,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let ids: Vec<Uuid> = runs.iter().map(|run| run.id).collect();
    let events = match state.swarm.events_by_run(&ids).await {
        Ok(events) => events,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let fallback_agent = orchestrator_agent_id(&state, context.organization.id).await;
    let node_runs: Vec<Value> = runs
        .iter()
        .map(|run| {
            let run_events = events.get(&run.id).map(Vec::as_slice).unwrap_or(&[]);
            node_run(run, run_events, &fallback_agent)
        })
        .collect();
    Json(json!({ "runs": node_runs })).into_response()
}

#[utoipa::path(
    get,
    path = "/api/v1/runs/{run_id}",
    tag = "runs",
    params(("run_id" = Uuid, Path, description = "Run identifier")),
    responses(
        (status = 200, description = "Run retrieved", body = Run),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Forbidden", body = ApiError),
        (status = 422, description = "Run not found", body = ApiError)
    )
)]
pub async fn get_run(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(run_id): Path<Uuid>,
) -> Result<Json<Run>, ApiError> {
    guards::ensure_run_access(&state, &headers, run_id).await?;

    state
        .swarm
        .get_run(run_id)
        .await
        .map_err(ApiError::internal)?
        .map(Json)
        .ok_or_else(|| ApiError::validation("Run not found"))
}

#[derive(Debug, serde::Serialize, ToSchema)]
pub struct StopRunResponse {
    /// The stopped run: Command Center `AgentRun` fields plus the swarm `Run` fields.
    #[schema(value_type = Object)]
    pub run: Value,
}

#[utoipa::path(
    post,
    path = "/api/v1/runs/{run_id}/stop",
    tag = "runs",
    params(("run_id" = Uuid, Path, description = "Run identifier")),
    responses(
        (status = 200, description = "Run stopped", body = StopRunResponse),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Forbidden", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "Run not found", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn stop_run(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(run_id): Path<Uuid>,
) -> Response {
    let context = match crate::api::auth::require_auth(&state, &headers).await {
        Ok(context) => context,
        Err(_) => {
            return crate::api::auth::node_error(
                axum::http::StatusCode::UNAUTHORIZED,
                "Authentication required",
            );
        }
    };
    if !context.role.can_create_project() {
        return crate::api::auth::node_error(
            axum::http::StatusCode::FORBIDDEN,
            "Insufficient role permissions (runs:manage required)",
        );
    }
    let run = match state.swarm.get_run(run_id).await {
        Ok(run) => run,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let Some(run) = run else {
        return crate::api::auth::node_error(axum::http::StatusCode::NOT_FOUND, "Run not found");
    };
    let project_org: Option<Uuid> =
        sqlx::query_scalar("SELECT organization_id FROM projects WHERE id = $1")
            .bind(run.project_id)
            .fetch_optional(&state.db)
            .await
            .unwrap_or(None);
    if project_org != Some(context.organization.id)
        || !crate::governance::can_access_project_id(&state, &context, Some(run.project_id)).await
    {
        return crate::api::auth::node_error(
            axum::http::StatusCode::FORBIDDEN,
            "Access denied: you are not assigned to this project",
        );
    }
    // Rust runs are internal (no provider/external id), so the OpenHands stop
    // branch of Node's handler has no counterpart here.
    let updated = match state
        .swarm
        .update_run(run_id, "stopped".to_string(), run.current_round)
        .await
    {
        Ok(updated) => updated,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let Some(updated) = updated else {
        return crate::api::auth::node_error(axum::http::StatusCode::NOT_FOUND, "Run not found");
    };
    let _ = state
        .swarm
        .append_event(
            run_id,
            "kepler".to_string(),
            "run_stopped".to_string(),
            json!({ "run_id": run_id, "status": "stopped" }),
        )
        .await;
    let cancelled = state.run_engines.cancel(run_id).await;
    if cancelled > 0 {
        tracing::info!(%run_id, cancelled, "stopped live swarm engines for a run");
    }
    let events = match state.swarm.events_since(run_id, 0).await {
        Ok(events) => events,
        Err(error) => {
            tracing::warn!(%error, %run_id, "failed to read events for the stopped run");
            Vec::new()
        }
    };
    let fallback_agent = orchestrator_agent_id(&state, context.organization.id).await;
    let node = node_run(&updated, &events, &fallback_agent);
    // Keep the swarm Run fields as well: project boards read project_id, goal and the rest,
    // while the Command Center reads the camelCase AgentRun fields.
    let stopped = merge_swarm_run(node, &updated);
    crate::audit::audit_best_effort(
        &state.db,
        context.organization.id,
        crate::audit::NewAudit {
            actor_user_id: Some(context.user.id),
            actor_email: context.user.email.clone(),
            actor_role: context.role.as_str().to_string(),
            action: "run:stop".to_string(),
            resource_type: "run".to_string(),
            resource_id: Some(run_id.to_string()),
            outcome: "success",
            details: format!("Stopped agent run {run_id}"),
        },
    )
    .await;
    Json(StopRunResponse { run: stopped }).into_response()
}

#[utoipa::path(
    post,
    path = "/api/v1/runs/{run_id}/tasks",
    tag = "tasks",
    params(("run_id" = Uuid, Path, description = "Run identifier")),
    request_body = CreateTaskPayload,
    responses(
        (status = 200, description = "Task created", body = Task),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Forbidden", body = ApiError),
        (status = 422, description = "Validation error", body = ApiError)
    )
)]
pub async fn create_task(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(run_id): Path<Uuid>,
    Json(payload): Json<CreateTaskPayload>,
) -> Result<Json<Task>, ApiError> {
    guards::ensure_run_access(&state, &headers, run_id).await?;

    if state
        .swarm
        .get_run(run_id)
        .await
        .map_err(ApiError::internal)?
        .is_none()
    {
        return Err(ApiError::validation("Run not found"));
    }

    let task = state
        .swarm
        .create_task_with_priority(
            run_id,
            payload.agent,
            payload.title,
            payload.depends_on,
            payload.acceptance_criteria,
            payload.priority,
        )
        .await
        .map_err(ApiError::from_store_error)?;

    state
        .swarm
        .append_event(
            run_id,
            task.agent.clone(),
            "task_created".to_string(),
            json!({ "task_id": task.id, "title": task.title }),
        )
        .await
        .map_err(ApiError::internal)?;

    Ok(Json(task))
}

#[utoipa::path(
    get,
    path = "/api/v1/runs/{run_id}/tasks/ready",
    tag = "tasks",
    params(
        ("run_id" = Uuid, Path, description = "Run identifier"),
        ReadyTasksParams
    ),
    responses(
        (status = 200, description = "Ready tasks retrieved", body = Vec<Task>),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Forbidden", body = ApiError)
    )
)]
pub async fn ready_tasks(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(run_id): Path<Uuid>,
    Query(params): Query<ReadyTasksParams>,
) -> Result<Json<Vec<Task>>, ApiError> {
    guards::ensure_run_access(&state, &headers, run_id).await?;

    let max_concurrency = params.limit.unwrap_or(10).clamp(1, 100) as usize;
    let tasks = state
        .swarm
        .ready_tasks(run_id, max_concurrency)
        .await
        .map_err(ApiError::internal)?;

    Ok(Json(tasks))
}

#[utoipa::path(
    get,
    path = "/api/v1/tasks/{task_id}",
    tag = "tasks",
    params(("task_id" = Uuid, Path, description = "Task identifier")),
    responses(
        (status = 200, description = "Task retrieved", body = Task),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Forbidden", body = ApiError),
        (status = 422, description = "Task not found", body = ApiError)
    )
)]
pub async fn get_task(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(task_id): Path<Uuid>,
) -> Result<Response, ApiError> {
    // Unified dispatch (R4c): a project task card answers first by id, then the
    // swarm run task, exactly as the Node board reads one `/tasks/{id}` space.
    let context = guards::require_auth_context(&state, &headers).await?;
    if let Some(card) = crate::project_cards::load_card(&state, context.organization.id, task_id)
        .await
        .map_err(ApiError::internal)?
    {
        if !crate::governance::can_access_project_id(&state, &context, Some(card.project_id)).await
            || crate::roadmap::hidden_from(&state.db, &context, card.id).await?
        {
            return Err(ApiError::validation("Task not found"));
        }
        return Ok(Json(card).into_response());
    }
    guards::ensure_task_access(&state, &headers, task_id).await?;

    let task = state
        .swarm
        .get_task(task_id)
        .await
        .map_err(ApiError::internal)?
        .ok_or_else(|| ApiError::validation("Task not found"))?;
    let pending_questions = state
        .questions
        .list(
            context.organization.id,
            &crate::questions::QuestionFilter {
                status: Some("open".to_string()),
                task_id: Some(task_id),
                ..crate::questions::QuestionFilter::default()
            },
        )
        .await
        .unwrap_or_default();
    let mut value = serde_json::to_value(&task).map_err(ApiError::internal)?;
    if let Some(object) = value.as_object_mut() {
        object.insert(
            "pendingQuestions".to_string(),
            serde_json::to_value(pending_questions).map_err(ApiError::internal)?,
        );
    }
    Ok(Json(value).into_response())
}

#[utoipa::path(
    patch,
    path = "/api/v1/tasks/{task_id}",
    tag = "tasks",
    params(("task_id" = Uuid, Path, description = "Task identifier")),
    request_body = UpdateTaskPayload,
    responses(
        (status = 200, description = "Task updated", body = Task),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Forbidden", body = ApiError),
        (status = 422, description = "Validation error", body = ApiError)
    )
)]
pub async fn update_task(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(task_id): Path<Uuid>,
    Json(payload): Json<Value>,
) -> Result<Response, ApiError> {
    // Unified dispatch (R4c): card-first by id; swarm tasks keep the old contract.
    let context = guards::require_auth_context(&state, &headers).await?;
    if let Some(card) = crate::project_cards::load_card(&state, context.organization.id, task_id)
        .await
        .map_err(ApiError::internal)?
    {
        if !crate::governance::can_access_project_id(&state, &context, Some(card.project_id)).await
        {
            return Err(ApiError::validation("Task not found"));
        }
        return Ok(
            crate::project_cards::patch_card_response(&state, &context, card, &payload).await,
        );
    }
    guards::ensure_task_access(&state, &headers, task_id).await?;

    let status = payload
        .get("status")
        .and_then(Value::as_str)
        .ok_or_else(|| ApiError::validation("status is required"))?
        .to_string();
    let result_summary = payload
        .get("result_summary")
        .and_then(Value::as_str)
        .map(str::to_string);
    let task = state
        .swarm
        .update_task(task_id, status, result_summary)
        .await
        .map_err(ApiError::internal)?
        .ok_or_else(|| ApiError::validation("Task not found"))?;

    state
        .swarm
        .append_event(
            task.run_id,
            task.agent.clone(),
            "task_updated".to_string(),
            json!({ "task_id": task.id, "status": task.status }),
        )
        .await
        .map_err(ApiError::internal)?;

    if matches!(task.status.as_str(), "done" | "failed") {
        if let Ok(project_id) =
            sqlx::query_scalar::<_, Uuid>("SELECT project_id FROM runs WHERE id = $1")
                .bind(task.run_id)
                .fetch_one(&state.db)
                .await
        {
            let finished = task.status == "done";
            let _ = add_notification(
                &state,
                context.organization.id,
                NewNotification {
                    source: "system",
                    severity: if finished { "info" } else { "critical" },
                    kind: if finished { "finished" } else { "failed" },
                    title: format!(
                        "Task {}: {}",
                        if finished { "finished" } else { "failed" },
                        task.title
                    ),
                    body: task
                        .result_summary
                        .clone()
                        .unwrap_or_else(|| task.title.clone()),
                    project_id: Some(project_id),
                    task_id: Some(task.id),
                    session_id: None,
                    approval_id: None,
                    workspace_id: None,
                    entity_type: Some("task".to_string()),
                    entity_id: Some(task.id.to_string()),
                    assigned_user_id: None,
                    mentioned_user_ids: Vec::new(),
                },
            )
            .await;
        }
    }

    Ok(Json(task).into_response())
}

#[utoipa::path(
    post,
    path = "/api/v1/tasks/{task_id}/evidence",
    tag = "evidence",
    params(("task_id" = Uuid, Path, description = "Task identifier")),
    request_body = CreateEvidencePayload,
    responses(
        (status = 200, description = "Evidence created", body = EvidenceRecord),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Forbidden", body = ApiError)
    )
)]
pub async fn create_evidence(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(task_id): Path<Uuid>,
    Json(payload): Json<CreateEvidencePayload>,
) -> Result<Json<EvidenceRecord>, ApiError> {
    guards::ensure_task_access(&state, &headers, task_id).await?;
    guards::ensure_task_in_run(&state, task_id, payload.run_id).await?;

    let evidence = state
        .swarm
        .create_evidence(
            task_id,
            payload.run_id,
            payload.commit_sha,
            payload.commands,
            payload.exit_codes,
            payload.test_report,
            payload.artifact_url,
            payload.passed,
        )
        .await
        .map_err(ApiError::internal)?;

    state
        .swarm
        .append_event(
            payload.run_id,
            "system".to_string(),
            "evidence_created".to_string(),
            json!({ "task_id": task_id, "passed": payload.passed }),
        )
        .await
        .map_err(ApiError::internal)?;

    Ok(Json(evidence))
}

#[utoipa::path(
    get,
    path = "/api/v1/tasks/{task_id}/evidence",
    tag = "evidence",
    params(("task_id" = Uuid, Path, description = "Task identifier")),
    responses(
        (status = 200, description = "Evidence retrieved", body = Vec<EvidenceRecord>),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Forbidden", body = ApiError)
    )
)]
pub async fn list_evidence(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(task_id): Path<Uuid>,
) -> Result<Json<Vec<EvidenceRecord>>, ApiError> {
    guards::ensure_task_access(&state, &headers, task_id).await?;

    let evidence = state
        .swarm
        .list_evidence(task_id)
        .await
        .map_err(ApiError::internal)?;

    Ok(Json(evidence))
}

#[utoipa::path(
    post,
    path = "/api/v1/projects/{project_id}/memories",
    tag = "memories",
    params(("project_id" = Uuid, Path, description = "Project identifier")),
    request_body = CreateMemoryPayload,
    responses(
        (status = 200, description = "Memory created", body = Memory),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Forbidden", body = ApiError)
    )
)]
pub async fn add_memory(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(project_id): Path<Uuid>,
    Json(payload): Json<CreateMemoryPayload>,
) -> Result<Json<Memory>, ApiError> {
    guards::ensure_project_access(&state, &headers, project_id).await?;

    let memory = state
        .swarm
        .add_memory(
            project_id,
            payload.agent,
            payload.kind,
            payload.title,
            payload.content,
            payload.importance,
        )
        .await
        .map_err(ApiError::from_brain_error)?;

    Ok(Json(memory))
}

#[utoipa::path(
    get,
    path = "/api/v1/projects/{project_id}/memories",
    tag = "memories",
    params(
        ("project_id" = Uuid, Path, description = "Project identifier"),
        SearchMemoryParams
    ),
    responses(
        (status = 200, description = "Memories retrieved", body = Vec<Memory>),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Forbidden", body = ApiError)
    )
)]
pub async fn search_memories(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(project_id): Path<Uuid>,
    Query(params): Query<SearchMemoryParams>,
) -> Result<Json<Vec<Memory>>, ApiError> {
    guards::ensure_project_access(&state, &headers, project_id).await?;

    let memories = state
        .swarm
        .search_memories(project_id, params.q, params.include_draft)
        .await
        .map_err(ApiError::internal)?;

    Ok(Json(memories))
}

#[utoipa::path(
    patch,
    path = "/api/v1/projects/{project_id}/memories/{memory_id}",
    tag = "memories",
    params(
        ("project_id" = Uuid, Path, description = "Project identifier"),
        ("memory_id" = Uuid, Path, description = "Memory identifier")
    ),
    request_body = UpdateMemoryPayload,
    responses(
        (status = 200, description = "Memory governance updated", body = Memory),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Forbidden", body = ApiError),
        (status = 404, description = "Memory not found", body = ApiError),
        (status = 422, description = "Invalid status", body = ApiError)
    )
)]
pub async fn update_memory(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((project_id, memory_id)): Path<(Uuid, Uuid)>,
    Json(payload): Json<UpdateMemoryPayload>,
) -> Result<Json<Memory>, ApiError> {
    guards::ensure_project_access(&state, &headers, project_id).await?;

    state
        .swarm
        .update_memory_governance(project_id, memory_id, payload.status, payload.reviewer)
        .await
        .map_err(ApiError::from_store_error)?
        .map(Json)
        .ok_or_else(|| ApiError::not_found("Memory not found"))
}

#[utoipa::path(
    get,
    path = "/api/v1/projects/{project_id}/tree",
    tag = "projects",
    params(("project_id" = Uuid, Path, description = "Project identifier")),
    responses(
        (status = 200, description = "Project tree retrieved", body = ProjectTree),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Forbidden", body = ApiError)
    )
)]
pub async fn project_tree(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(project_id): Path<Uuid>,
) -> Result<Json<ProjectTree>, ApiError> {
    guards::ensure_project_access(&state, &headers, project_id).await?;

    let tree = state
        .swarm
        .project_tree(project_id)
        .await
        .map_err(ApiError::internal)?;

    Ok(Json(tree))
}

fn is_node_run_payload(body: &Value) -> bool {
    body.get("summary").is_some()
        || body.get("agentId").is_some()
        || body.get("projectId").is_some()
        || body.get("repositoryId").is_some()
        || body.get("taskId").is_some()
}

fn node_provider(runtime: &str) -> &'static str {
    match runtime {
        "claude_code" => "claude_code",
        "codex" => "codex",
        "opencode" | "herdr" => "herdr",
        _ => "openhands",
    }
}

fn node_error_from_api(error: ApiError) -> Response {
    let status = match error.code.as_str() {
        "unauthorized" => StatusCode::UNAUTHORIZED,
        "forbidden" => StatusCode::FORBIDDEN,
        "validation_error" => StatusCode::BAD_REQUEST,
        "not_found" => StatusCode::NOT_FOUND,
        "conflict" => StatusCode::CONFLICT,
        "not_configured" => StatusCode::NOT_IMPLEMENTED,
        _ => StatusCode::INTERNAL_SERVER_ERROR,
    };
    crate::api::auth::node_error(status, error.message)
}

async fn orchestrator_agent_id(state: &AppState, organization_id: Uuid) -> String {
    state
        .agents
        .get_by_slug(organization_id, crate::agents::ORCHESTRATOR_SLUG)
        .await
        .ok()
        .flatten()
        .map(|agent| agent.id.to_string())
        .unwrap_or_else(|| crate::agents::ORCHESTRATOR_SLUG.to_string())
}

async fn create_pinned_run(
    state: &AppState,
    project_id: Uuid,
    goal: String,
    extra: Option<Value>,
) -> Result<(Run, SwarmEvent), ApiError> {
    if goal.trim().is_empty() {
        return Err(ApiError::validation("Run goal cannot be empty"));
    }

    // The run pins the team version it starts with; a later roster change never reaches it.
    let version = state
        .teams
        .current_version(project_id)
        .await
        .map_err(ApiError::internal)?
        .ok_or_else(|| {
            ApiError::validation(
                "This project has no team version to pin: add its team before creating a run.",
            )
        })?;

    let run = state
        .swarm
        .create_run(project_id, goal, Some(version.id))
        .await
        .map_err(ApiError::internal)?;

    let mut payload = json!({
        "goal": run.goal,
        "team_version_id": version.id,
        "team_version": version.version,
    });
    if let (Some(extra), Some(destination)) = (extra, payload.as_object_mut()) {
        if let Some(source) = extra.as_object() {
            for (key, value) in source {
                destination.insert(key.clone(), value.clone());
            }
        }
    }
    let event = state
        .swarm
        .append_event(
            run.id,
            "system".to_string(),
            "run_created".to_string(),
            payload,
        )
        .await
        .map_err(ApiError::internal)?;
    Ok((run, event))
}

async fn create_node_run(state: AppState, headers: HeaderMap, body: Value) -> Response {
    let context = match crate::api::auth::require_auth(&state, &headers).await {
        Ok(context) => context,
        Err(_) => {
            return crate::api::auth::node_error(
                StatusCode::UNAUTHORIZED,
                "Authentication required",
            );
        }
    };
    if !context.role.can_create_project() {
        return crate::api::auth::node_error(
            StatusCode::FORBIDDEN,
            "Insufficient role permissions (runs:manage required)",
        );
    }
    let payload: NodeCreateRunPayload = match serde_json::from_value(body) {
        Ok(payload) => payload,
        Err(error) => {
            return crate::api::auth::node_error(
                StatusCode::BAD_REQUEST,
                format!("Invalid run request: {error}"),
            );
        }
    };
    let summary = payload
        .summary
        .or(payload.goal)
        .unwrap_or_default()
        .trim()
        .to_string();
    if summary.chars().count() < 3 {
        return crate::api::auth::node_error(
            StatusCode::BAD_REQUEST,
            "Run objective / prompt summary is required",
        );
    }

    let mut agent_id: Option<String> = None;
    let mut provider: Option<&'static str> = None;
    let mut agent_project: Option<Uuid> = None;
    if let Some(raw) = payload
        .agent_id
        .as_deref()
        .map(str::trim)
        .filter(|raw| !raw.is_empty())
    {
        let Some(agent_uuid) = raw.parse::<Uuid>().ok() else {
            return crate::api::auth::node_error(
                StatusCode::BAD_REQUEST,
                "Select a registered agent first",
            );
        };
        let agent = match state.agents.get(agent_uuid).await {
            Ok(Some(agent)) if agent.organization_id == context.organization.id => agent,
            Ok(_) => {
                return crate::api::auth::node_error(
                    StatusCode::BAD_REQUEST,
                    "Select a registered agent first",
                );
            }
            Err(error) => return ApiError::internal(error).into_response(),
        };
        if let Some(project_id) = agent.project_id {
            if !crate::governance::can_access_project_id(&state, &context, Some(project_id)).await {
                return crate::api::auth::node_error(
                    StatusCode::FORBIDDEN,
                    "Access denied: you are not assigned to this project",
                );
            }
            agent_project = Some(project_id);
        }
        provider = Some(node_provider(&agent.runtime));
        agent_id = Some(agent.id.to_string());
    }

    let mut repository_id: Option<String> = None;
    let mut repository_project: Option<Uuid> = None;
    let mut repository_branch: Option<String> = None;
    if let Some(raw) = payload
        .repository_id
        .as_deref()
        .map(str::trim)
        .filter(|raw| !raw.is_empty())
    {
        if let Ok(repository_uuid) = raw.parse::<Uuid>() {
            match sqlx::query_as::<_, (Uuid, String)>(
                "SELECT project_id, default_branch FROM repositories WHERE id = $1 AND organization_id = $2",
            )
            .bind(repository_uuid)
            .bind(context.organization.id)
            .fetch_optional(&state.db)
            .await
            {
                Ok(Some((project_id, default_branch))) => {
                    repository_project = Some(project_id);
                    repository_branch = Some(default_branch);
                    repository_id = Some(repository_uuid.to_string());
                }
                Ok(None) => {}
                Err(error) => return ApiError::internal(error).into_response(),
            }
        }
    }
    let branch = payload
        .branch
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(|value| value.chars().take(120).collect::<String>())
        .or_else(|| repository_branch.filter(|value| !value.trim().is_empty()));

    let mut task_id: Option<String> = None;
    let mut task_project: Option<Uuid> = None;
    if let Some(raw) = payload
        .task_id
        .as_deref()
        .map(str::trim)
        .filter(|raw| !raw.is_empty())
    {
        if let Ok(task_uuid) = raw.parse::<Uuid>() {
            let card_project: Option<Uuid> = match sqlx::query_scalar(
                "SELECT project_id FROM project_task_cards WHERE id = $1 AND organization_id = $2",
            )
            .bind(task_uuid)
            .bind(context.organization.id)
            .fetch_optional(&state.db)
            .await
            {
                Ok(project) => project,
                Err(error) => return ApiError::internal(error).into_response(),
            };
            let project = match card_project {
                Some(project) => Some(project),
                None => match sqlx::query_scalar(
                    "SELECT r.project_id FROM tasks t JOIN runs r ON r.id = t.run_id JOIN projects p ON p.id = r.project_id WHERE t.id = $1 AND p.organization_id = $2",
                )
                .bind(task_uuid)
                .bind(context.organization.id)
                .fetch_optional(&state.db)
                .await
                {
                    Ok(project) => project,
                    Err(error) => return ApiError::internal(error).into_response(),
                },
            };
            if let Some(project) = project {
                task_project = Some(project);
                task_id = Some(task_uuid.to_string());
            }
        }
    }

    let mut explicit_project: Option<Uuid> = None;
    if let Some(raw) = payload
        .project_id
        .as_deref()
        .map(str::trim)
        .filter(|raw| !raw.is_empty())
    {
        let Some(project_uuid) = raw.parse::<Uuid>().ok() else {
            return crate::api::auth::node_error(
                StatusCode::BAD_REQUEST,
                "Valid projectId is required",
            );
        };
        let organization: Option<Uuid> =
            sqlx::query_scalar("SELECT organization_id FROM projects WHERE id = $1")
                .bind(project_uuid)
                .fetch_optional(&state.db)
                .await
                .unwrap_or(None);
        if organization != Some(context.organization.id) {
            return crate::api::auth::node_error(
                StatusCode::BAD_REQUEST,
                "Valid projectId is required",
            );
        }
        if !crate::governance::can_access_project_id(&state, &context, Some(project_uuid)).await {
            return crate::api::auth::node_error(
                StatusCode::FORBIDDEN,
                "Access denied: you are not assigned to this project",
            );
        }
        explicit_project = Some(project_uuid);
    }

    let project_id = match explicit_project
        .or(repository_project)
        .or(task_project)
        .or(agent_project)
    {
        Some(project_id) => {
            if !crate::governance::can_access_project_id(&state, &context, Some(project_id)).await {
                return crate::api::auth::node_error(
                    StatusCode::FORBIDDEN,
                    "Access denied: you are not assigned to this project",
                );
            }
            project_id
        }
        None => {
            let privileged = matches!(
                context.role,
                crate::auth::Role::Owner | crate::auth::Role::Admin
            );
            let projects: Vec<Uuid> = match sqlx::query_scalar(
                "SELECT p.id FROM projects p WHERE p.organization_id = $1 AND NOT p.private \
                 AND ($2::bool OR p.owner_id = $3 OR EXISTS (SELECT 1 FROM project_members pm WHERE pm.project_id = p.id AND pm.user_id = $3)) \
                 ORDER BY p.created_at DESC",
            )
            .bind(context.organization.id)
            .bind(privileged)
            .bind(context.user.id)
            .fetch_all(&state.db)
            .await
            {
                Ok(projects) => projects,
                Err(error) => return ApiError::internal(error).into_response(),
            };
            match projects.as_slice() {
                [only] => *only,
                [] => {
                    return crate::api::auth::node_error(
                        StatusCode::BAD_REQUEST,
                        "Create a project before dispatching a run",
                    );
                }
                _ => {
                    return crate::api::auth::node_error(
                        StatusCode::BAD_REQUEST,
                        "Select a project for this run",
                    );
                }
            }
        }
    };

    let mut metadata = serde_json::Map::new();
    metadata.insert("source".to_string(), json!("command_center"));
    metadata.insert("triggered_by".to_string(), json!(context.user.email));
    if let Some(agent_id) = agent_id {
        metadata.insert("agent_id".to_string(), json!(agent_id));
    }
    if let Some(provider) = provider {
        metadata.insert("provider".to_string(), json!(provider));
    }
    if let Some(repository_id) = repository_id {
        metadata.insert("repository_id".to_string(), json!(repository_id));
    }
    if let Some(branch) = branch {
        metadata.insert("branch".to_string(), json!(branch));
    }
    if let Some(task_id) = task_id {
        metadata.insert("task_id".to_string(), json!(task_id));
    }

    let (run, event) =
        match create_pinned_run(&state, project_id, summary, Some(Value::Object(metadata))).await {
            Ok(created) => created,
            Err(error) => return node_error_from_api(error),
        };
    let fallback_agent = orchestrator_agent_id(&state, context.organization.id).await;
    let node = node_run(&run, std::slice::from_ref(&event), &fallback_agent);
    (StatusCode::CREATED, Json(json!({ "run": node }))).into_response()
}

fn node_run_status(status: &str) -> &str {
    match status {
        "queued" | "pending" => "queued",
        "executing" | "running" | "in_progress" => "running",
        "awaiting_approval" => "awaiting_approval",
        "done" | "completed" | "succeeded" => "succeeded",
        "failed" | "error" => "failed",
        "stopped" | "cancelled" | "canceled" => "stopped",
        other => other,
    }
}

fn node_event_level(event: &SwarmEvent) -> &'static str {
    match event.kind.as_str() {
        "run_finished" => match event.payload.get("status").and_then(Value::as_str) {
            Some("failed") => "error",
            Some("stopped") => "warn",
            _ => "info",
        },
        "task_dispatched" => match event.payload.get("status").and_then(Value::as_str) {
            Some("failed") => "error",
            Some("stopped" | "cancelled") => "warn",
            _ => "info",
        },
        "evidence" | "review" => {
            if event.payload.get("passed").and_then(Value::as_bool) == Some(false) {
                "warn"
            } else {
                "info"
            }
        }
        "run_stopped" => "warn",
        _ => "info",
    }
}

fn event_message(event: &SwarmEvent) -> String {
    if let Some(message) = event.payload.get("message").and_then(Value::as_str) {
        if !message.trim().is_empty() {
            return message.chars().take(500).collect();
        }
    }
    let text = match event.kind.as_str() {
        "run_created" => event
            .payload
            .get("goal")
            .and_then(Value::as_str)
            .unwrap_or("Run created")
            .to_string(),
        "run_stopped" => "Run stopped".to_string(),
        "run_finished" => {
            let status = event
                .payload
                .get("status")
                .and_then(Value::as_str)
                .unwrap_or("finished");
            let mut line = format!("Run finished: {status}");
            if run_is_unproven(event) {
                line.push_str(" (not proven)");
            }
            if let Some(conflicts) = event
                .payload
                .get("conflicts")
                .and_then(Value::as_array)
                .filter(|items| !items.is_empty())
            {
                line.push_str(&format!(" ({} conflict(s))", conflicts.len()));
            }
            line
        }
        "task_dispatched" => {
            if let Some(summary) = event
                .payload
                .get("summary")
                .and_then(Value::as_str)
                .filter(|summary| !summary.trim().is_empty())
            {
                summary.to_string()
            } else {
                let status = event
                    .payload
                    .get("status")
                    .and_then(Value::as_str)
                    .unwrap_or("updated");
                let task = event
                    .payload
                    .get("task_id")
                    .and_then(Value::as_str)
                    .unwrap_or("task");
                format!("Task {task}: {status}")
            }
        }
        "review" => {
            let verdict = event
                .payload
                .get("verdict")
                .and_then(Value::as_str)
                .unwrap_or("review");
            let notes = event
                .payload
                .get("notes")
                .and_then(Value::as_array)
                .map(|notes| {
                    notes
                        .iter()
                        .filter_map(Value::as_str)
                        .collect::<Vec<_>>()
                        .join(" | ")
                })
                .unwrap_or_default();
            if notes.is_empty() {
                format!("Review verdict: {verdict}")
            } else {
                format!("Review verdict: {verdict} ({notes})")
            }
        }
        "evidence" => {
            let passed = event
                .payload
                .get("passed")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            match event.payload.get("unproven").and_then(Value::as_str) {
                Some(reason) if passed => format!("Evidence not proven: {reason}"),
                _ => format!("Evidence {}", if passed { "passed" } else { "failed" }),
            }
        }
        "order_sent" => {
            let said = |key| event.payload.get(key).and_then(Value::as_str).unwrap_or("");
            format!("Order to {}: {}", said("name"), said("goal"))
        }
        "swarm_event" => {
            serde_json::to_string(&event.payload).unwrap_or_else(|_| "Swarm event".to_string())
        }
        _ => {
            if event.payload.is_null() {
                event.kind.clone()
            } else {
                format!("{} {}", event.kind, event.payload)
            }
        }
    };
    text.chars().take(500).collect()
}

fn node_run_event(event: &SwarmEvent) -> Value {
    let mut item = serde_json::Map::new();
    item.insert("id".to_string(), json!(event.id.to_string()));
    item.insert("timestamp".to_string(), json!(event.created_at));
    item.insert("level".to_string(), json!(node_event_level(event)));
    item.insert("message".to_string(), json!(event_message(event)));
    if !event.kind.is_empty() {
        item.insert("step".to_string(), json!(event.kind));
    }
    Value::Object(item)
}

/// A run that finished with work its checks do not look at.
fn run_is_unproven(event: &SwarmEvent) -> bool {
    event.kind == "run_finished"
        && event
            .payload
            .get("unproven")
            .and_then(Value::as_u64)
            .is_some_and(|count| count > 0)
}

fn node_run_cost(events: &[SwarmEvent]) -> f64 {
    events
        .iter()
        .rev()
        .find(|event| event.kind == "run_finished")
        .and_then(|event| event.payload.get("cost_usd"))
        .and_then(Value::as_f64)
        .unwrap_or(0.0)
}

fn node_run(run: &Run, events: &[SwarmEvent], fallback_agent_id: &str) -> Value {
    let metadata = events
        .iter()
        .find(|event| event.kind == "run_created")
        .map(|event| &event.payload);
    let status = node_run_status(&run.status);
    let mut out = serde_json::Map::new();
    out.insert("id".to_string(), json!(run.id));
    out.insert("projectId".to_string(), json!(run.project_id));
    if let Some(repository_id) = metadata
        .and_then(|meta| meta.get("repository_id"))
        .and_then(Value::as_str)
    {
        out.insert("repositoryId".to_string(), json!(repository_id));
    }
    if let Some(branch) = metadata
        .and_then(|meta| meta.get("branch"))
        .and_then(Value::as_str)
    {
        out.insert("branch".to_string(), json!(branch));
    }
    let agent_id = metadata
        .and_then(|meta| meta.get("agent_id"))
        .and_then(Value::as_str)
        .unwrap_or(fallback_agent_id);
    out.insert("agentId".to_string(), json!(agent_id));
    if let Some(task_id) = metadata
        .and_then(|meta| meta.get("task_id"))
        .and_then(Value::as_str)
    {
        out.insert("taskId".to_string(), json!(task_id));
    }
    let provider = metadata
        .and_then(|meta| meta.get("provider"))
        .and_then(Value::as_str)
        .unwrap_or("herdr");
    out.insert("provider".to_string(), json!(provider));
    out.insert("status".to_string(), json!(status));
    if events.iter().any(run_is_unproven) {
        out.insert("unproven".to_string(), json!(true));
    }
    out.insert("summary".to_string(), json!(run.goal));
    out.insert("startedAt".to_string(), json!(run.created_at));
    out.insert("costUsd".to_string(), json!(node_run_cost(events)));
    if matches!(status, "succeeded" | "failed" | "stopped") {
        out.insert("endedAt".to_string(), json!(run.updated_at));
        let duration_ms = (run.updated_at - run.created_at).num_milliseconds().max(0);
        out.insert("durationMs".to_string(), json!(duration_ms));
    }
    let mapped_events: Vec<Value> = events.iter().map(node_run_event).collect();
    out.insert("events".to_string(), Value::Array(mapped_events));
    let logs: Vec<String> = events
        .iter()
        .map(|event| {
            format!(
                "[{}] {}: {}",
                event.created_at.to_rfc3339(),
                event.kind,
                event_message(event)
            )
        })
        .collect();
    out.insert("logs".to_string(), json!(logs));
    out.insert("evidence".to_string(), json!([]));
    let triggered_by = metadata
        .and_then(|meta| meta.get("triggered_by"))
        .and_then(Value::as_str)
        .unwrap_or("kepler");
    out.insert("triggeredBy".to_string(), json!(triggered_by));
    Value::Object(out)
}

fn merge_swarm_run(node: Value, run: &Run) -> Value {
    let mut merged = match node {
        Value::Object(map) => map,
        _ => serde_json::Map::new(),
    };
    if let Value::Object(fields) = serde_json::to_value(run).unwrap_or(Value::Null) {
        for (key, value) in fields {
            merged.entry(key).or_insert(value);
        }
    }
    Value::Object(merged)
}

fn to_sse_event(event: SwarmEvent) -> Event {
    Event::default()
        .id(event.id.to_string())
        .event(event.kind.clone())
        .data(serde_json::to_string(&event).unwrap_or_else(|_| "{}".to_string()))
}

#[utoipa::path(
    get,
    path = "/api/v1/runs/{run_id}/events",
    tag = "events",
    params(("run_id" = Uuid, Path, description = "Run identifier")),
    responses(
        (status = 200, description = "Event stream", content_type = "text/event-stream"),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Forbidden", body = ApiError)
    )
)]
pub async fn stream_events(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(run_id): Path<Uuid>,
) -> Result<Sse<impl Stream<Item = Result<Event, Infallible>>>, ApiError> {
    guards::ensure_run_access(&state, &headers, run_id).await?;

    let since = headers
        .get("last-event-id")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<u64>().ok())
        .unwrap_or(0);

    let receiver = state.swarm.subscribe();

    let replay = match state.swarm.events_since(run_id, since).await {
        Ok(events) => events,
        Err(error) => {
            tracing::warn!(%error, "failed to replay swarm events");
            Vec::new()
        }
    };

    let last_replayed = replay.last().map(|event| event.id).unwrap_or(since);

    let replay_stream = futures::stream::iter(
        replay
            .into_iter()
            .map(|event| Ok::<Event, Infallible>(to_sse_event(event))),
    );

    let live_stream = BroadcastStream::new(receiver).filter_map(move |result| async move {
        match result {
            Ok(event) if event.run_id == run_id && event.id > last_replayed => {
                Some(Ok::<Event, Infallible>(to_sse_event(event)))
            }
            _ => None,
        }
    });

    Ok(Sse::new(replay_stream.chain(live_stream)).keep_alive(KeepAlive::default()))
}

#[cfg(test)]
mod tests {
    use chrono::{TimeZone, Utc};
    use uuid::Uuid;

    use super::*;

    fn test_run(status: &str) -> Run {
        Run {
            id: Uuid::from_u128(7),
            project_id: Uuid::from_u128(9),
            goal: "Ship the fix".to_string(),
            status: status.to_string(),
            current_round: 1,
            team_version_id: None,
            budget_reserved_cents: 0,
            created_at: Utc.with_ymd_and_hms(2026, 1, 1, 0, 0, 0).unwrap(),
            updated_at: Utc.with_ymd_and_hms(2026, 1, 1, 0, 0, 5).unwrap(),
        }
    }

    fn test_event(id: u64, kind: &str, payload: Value) -> SwarmEvent {
        SwarmEvent {
            id,
            run_id: Uuid::from_u128(7),
            agent: "system".to_string(),
            kind: kind.to_string(),
            payload,
            created_at: Utc.with_ymd_and_hms(2026, 1, 1, 0, 0, 0).unwrap(),
        }
    }

    #[test]
    fn command_center_run_gets_agent_run_fields_and_keeps_events() {
        let run = test_run("done");
        let events = vec![
            test_event(
                1,
                "run_created",
                json!({
                    "goal": "Ship the fix",
                    "source": "command_center",
                    "agent_id": "agent-1",
                    "provider": "herdr",
                    "repository_id": "repo-1",
                    "branch": "main",
                    "task_id": "task-1",
                    "triggered_by": "owner@example.com"
                }),
            ),
            test_event(
                2,
                "run_finished",
                json!({ "status": "done", "conflicts": [], "cost_usd": 1.25 }),
            ),
        ];

        let node = node_run(&run, &events, "fallback-agent");

        assert_eq!(node["id"], json!(run.id.to_string()));
        assert_eq!(node["projectId"], json!(run.project_id.to_string()));
        assert_eq!(node["repositoryId"], json!("repo-1"));
        assert_eq!(node["branch"], json!("main"));
        assert_eq!(node["agentId"], json!("agent-1"));
        assert_eq!(node["taskId"], json!("task-1"));
        assert_eq!(node["provider"], json!("herdr"));
        assert_eq!(node["status"], json!("succeeded"));
        assert_eq!(node["summary"], json!("Ship the fix"));
        assert_eq!(node["costUsd"], json!(1.25));
        assert_eq!(node["durationMs"], json!(5000));
        assert_eq!(node["triggeredBy"], json!("owner@example.com"));
        assert_eq!(node["events"].as_array().map(Vec::len), Some(2));
        assert_eq!(node["events"][0]["step"], json!("run_created"));
        assert_eq!(node["events"][0]["message"], json!("Ship the fix"));
        assert_eq!(node["events"][1]["level"], json!("info"));
        assert_eq!(node["logs"].as_array().map(Vec::len), Some(2));
        assert_eq!(node["evidence"], json!([]));
    }

    #[test]
    fn command_center_run_falls_back_to_orchestrator_when_metadata_is_absent() {
        let run = test_run("queued");
        let event = test_event(1, "run_created", json!({ "goal": "Plan only" }));
        let node = node_run(&run, &[event], "orchestrator-id");
        assert_eq!(node["agentId"], json!("orchestrator-id"));
        assert_eq!(node["provider"], json!("herdr"));
        assert_eq!(node["status"], json!("queued"));
        assert!(node.get("endedAt").is_none());
        assert!(node.get("durationMs").is_none());
    }

    #[test]
    fn swarm_statuses_map_to_command_center_statuses() {
        let cases = [
            ("queued", "queued"),
            ("executing", "running"),
            ("running", "running"),
            ("done", "succeeded"),
            ("completed", "succeeded"),
            ("failed", "failed"),
            ("stopped", "stopped"),
            ("cancelled", "stopped"),
        ];
        for (swarm, ui) in cases {
            assert_eq!(node_run_status(swarm), ui, "{swarm}");
        }
    }

    #[test]
    fn failed_and_stopped_events_are_visible_at_the_right_level() {
        let failed = test_event(
            2,
            "run_finished",
            json!({ "status": "failed", "conflicts": ["src/a.rs"] }),
        );
        assert_eq!(node_event_level(&failed), "error");
        let stopped = test_event(3, "run_stopped", json!({ "status": "stopped" }));
        assert_eq!(node_event_level(&stopped), "warn");
    }

    #[test]
    fn node_and_swarm_create_payloads_are_told_apart() {
        assert!(is_node_run_payload(
            &json!({ "agentId": "a", "summary": "goal" })
        ));
        assert!(is_node_run_payload(
            &json!({ "projectId": "p", "summary": "goal" })
        ));
        assert!(!is_node_run_payload(
            &json!({ "project_id": Uuid::new_v4(), "goal": "goal" })
        ));
    }
}
