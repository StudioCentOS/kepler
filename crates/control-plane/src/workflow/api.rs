use axum::{
    extract::{Path, Query, State},
    http::HeaderMap,
    routing::{get, post},
    Json, Router,
};
use serde::Deserialize;
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use super::models::{
    ApproveWorkflowPayload, ClaimWorkflowPayload, CompleteWorkflowPayload, CreateWorkflowPayload,
    FailWorkflowPayload, WorkflowExecution,
};
use crate::{api::guards, error::ApiError, state::AppState};

#[derive(Debug, Deserialize, IntoParams, ToSchema)]
pub struct ListWorkflowsParams {
    pub run_id: Uuid,
}

pub fn router() -> Router<AppState> {
    Router::new()
        // GET on this path is registered by the visual_workflows router,
        // which dispatches on the presence of `run_id`: with it, its handler
        // calls `list_workflows` below unchanged; without it, the visual
        // list answers. See visual_workflows/mod.rs.
        .route("/api/v1/workflows", post(create_workflow))
        .route("/api/v1/workflows/claim", post(claim_next_workflow))
        .route("/api/v1/workflows/recover", post(recover_workflows))
        .route("/api/v1/workflows/{workflow_id}", get(get_workflow))
        .route(
            "/api/v1/workflows/{workflow_id}/claim",
            post(claim_workflow),
        )
        .route(
            "/api/v1/workflows/{workflow_id}/complete",
            post(complete_workflow),
        )
        .route("/api/v1/workflows/{workflow_id}/fail", post(fail_workflow))
        .route(
            "/api/v1/workflows/{workflow_id}/pause",
            post(pause_workflow),
        )
        .route(
            "/api/v1/workflows/{workflow_id}/resume",
            post(resume_workflow),
        )
        .route(
            "/api/v1/workflows/{workflow_id}/approve",
            post(approve_workflow),
        )
        .route(
            "/api/v1/workflows/{workflow_id}/cancel",
            post(cancel_workflow),
        )
}

#[utoipa::path(
    post,
    path = "/api/v1/workflows",
    tag = "workflows",
    request_body = CreateWorkflowPayload,
    responses(
        (status = 200, description = "Workflow created", body = WorkflowExecution),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Forbidden", body = ApiError)
    )
)]
pub async fn create_workflow(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<CreateWorkflowPayload>,
) -> Result<Json<WorkflowExecution>, ApiError> {
    guards::ensure_run_access(&state, &headers, payload.run_id).await?;
    if let Some(task_id) = payload.task_id {
        guards::ensure_task_in_run(&state, task_id, payload.run_id).await?;
    }

    let workflow = state
        .workflows
        .create(
            payload.run_id,
            payload.task_id,
            payload.workflow_type,
            payload.max_attempts,
            payload.timeout_seconds,
            payload.approval_required,
            payload.approval_reason,
            payload.idempotency_key,
        )
        .await
        .map_err(ApiError::from_store_error)?;

    Ok(Json(workflow))
}

#[utoipa::path(
    get,
    path = "/api/v1/workflows",
    tag = "workflows",
    params(ListWorkflowsParams),
    responses(
        (status = 200, description = "Workflows retrieved", body = Vec<WorkflowExecution>),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Forbidden", body = ApiError)
    )
)]
pub async fn list_workflows(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(params): Query<ListWorkflowsParams>,
) -> Result<Json<Vec<WorkflowExecution>>, ApiError> {
    guards::ensure_run_access(&state, &headers, params.run_id).await?;

    let workflows = state
        .workflows
        .list(params.run_id)
        .await
        .map_err(ApiError::internal)?;

    Ok(Json(workflows))
}

#[utoipa::path(
    get,
    path = "/api/v1/workflows/{workflow_id}",
    tag = "workflows",
    params(("workflow_id" = Uuid, Path, description = "Workflow identifier")),
    responses(
        (status = 200, description = "Workflow retrieved", body = WorkflowExecution),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Forbidden", body = ApiError),
        (status = 422, description = "Workflow not found", body = ApiError)
    )
)]
pub async fn get_workflow(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(workflow_id): Path<Uuid>,
) -> Result<Json<WorkflowExecution>, ApiError> {
    guards::ensure_workflow_access(&state, &headers, workflow_id).await?;

    state
        .workflows
        .get(workflow_id)
        .await
        .map_err(ApiError::internal)?
        .map(Json)
        .ok_or_else(|| ApiError::validation("Workflow not found"))
}

#[utoipa::path(
    post,
    path = "/api/v1/workflows/claim",
    tag = "workflows",
    request_body = ClaimWorkflowPayload,
    responses(
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Forbidden", body = ApiError),
        (status = 200, description = "Workflow claimed", body = WorkflowExecution),
        (status = 422, description = "No workflow available", body = ApiError)
    )
)]
pub async fn claim_next_workflow(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(_payload): Json<ClaimWorkflowPayload>,
) -> Result<Json<WorkflowExecution>, ApiError> {
    // A runner works for the whole organization; a person, for the projects they may open.
    let (organization_id, visible) =
        match crate::api::auth::runner_token_context(&state, &headers).await? {
            Some(context) => (context.organization.id, None),
            None => {
                let context = guards::require_writer(&state, &headers).await?;
                let visible = guards::visible_projects(&state, &context).await?;
                (context.organization.id, visible.ids())
            }
        };

    state
        .workflows
        .claim_next(organization_id, visible)
        .await
        .map_err(ApiError::internal)?
        .map(Json)
        .ok_or_else(|| ApiError::validation("No workflow available"))
}

/// A runner service token may report the result of a workflow of its own organization; a user
/// session goes through the usual workflow ownership guard. Any other route rejects the token.
async fn authorize_workflow_result(
    state: &AppState,
    headers: &HeaderMap,
    workflow_id: Uuid,
) -> Result<(), ApiError> {
    if let Some(context) = crate::api::auth::runner_token_context(state, headers).await? {
        let organization_id: Option<Uuid> = sqlx::query_scalar(
            "SELECT p.organization_id FROM workflow_executions w \
             JOIN runs r ON r.id = w.run_id \
             JOIN projects p ON p.id = r.project_id \
             WHERE w.id = $1",
        )
        .bind(workflow_id)
        .fetch_optional(&state.db)
        .await
        .map_err(ApiError::internal)?;
        if organization_id != Some(context.organization.id) {
            return Err(ApiError::validation("Workflow not found"));
        }
        return Ok(());
    }
    guards::ensure_workflow_access(state, headers, workflow_id).await?;
    Ok(())
}

#[utoipa::path(
    post,
    path = "/api/v1/workflows/recover",
    tag = "workflows",
    responses(
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Forbidden", body = ApiError),
        (status = 200, description = "Stale workflows recovered", body = serde_json::Value)
    )
)]
pub async fn recover_workflows(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<serde_json::Value>, ApiError> {
    let context = guards::require_writer(&state, &headers).await?;

    let recovered = state
        .workflows
        .recover_stale(Some(context.organization.id))
        .await
        .map_err(ApiError::internal)?;

    Ok(Json(serde_json::json!({ "recovered": recovered })))
}

#[utoipa::path(
    post,
    path = "/api/v1/workflows/{workflow_id}/claim",
    tag = "workflows",
    params(("workflow_id" = Uuid, Path, description = "Workflow identifier")),
    responses(
        (status = 200, description = "Workflow claimed", body = WorkflowExecution),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Forbidden", body = ApiError),
        (status = 422, description = "No workflow available", body = ApiError)
    )
)]
pub async fn claim_workflow(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(workflow_id): Path<Uuid>,
) -> Result<Json<WorkflowExecution>, ApiError> {
    guards::ensure_workflow_access(&state, &headers, workflow_id).await?;

    state
        .workflows
        .claim_by_id(workflow_id)
        .await
        .map_err(ApiError::internal)?
        .map(Json)
        .ok_or_else(|| ApiError::validation("No workflow available"))
}

#[utoipa::path(
    post,
    path = "/api/v1/workflows/{workflow_id}/complete",
    tag = "workflows",
    params(("workflow_id" = Uuid, Path, description = "Workflow identifier")),
    request_body = CompleteWorkflowPayload,
    responses(
        (status = 200, description = "Workflow completed", body = WorkflowExecution),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Forbidden", body = ApiError),
        (status = 422, description = "Workflow not running or attempt stale", body = ApiError)
    )
)]
pub async fn complete_workflow(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(workflow_id): Path<Uuid>,
    Json(payload): Json<CompleteWorkflowPayload>,
) -> Result<Json<WorkflowExecution>, ApiError> {
    authorize_workflow_result(&state, &headers, workflow_id).await?;

    state
        .workflows
        .complete(workflow_id, payload.result_summary, payload.attempt)
        .await
        .map_err(ApiError::internal)?
        .map(Json)
        .ok_or_else(|| ApiError::validation("Workflow is not running or attempt is stale"))
}

#[utoipa::path(
    post,
    path = "/api/v1/workflows/{workflow_id}/fail",
    tag = "workflows",
    params(("workflow_id" = Uuid, Path, description = "Workflow identifier")),
    request_body = FailWorkflowPayload,
    responses(
        (status = 200, description = "Workflow failed", body = WorkflowExecution),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Forbidden", body = ApiError),
        (status = 422, description = "Workflow not found or attempt stale", body = ApiError)
    )
)]
pub async fn fail_workflow(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(workflow_id): Path<Uuid>,
    Json(payload): Json<FailWorkflowPayload>,
) -> Result<Json<WorkflowExecution>, ApiError> {
    authorize_workflow_result(&state, &headers, workflow_id).await?;

    state
        .workflows
        .fail(workflow_id, payload.error, payload.attempt)
        .await
        .map_err(ApiError::internal)?
        .map(Json)
        .ok_or_else(|| ApiError::validation("Workflow not found or attempt is stale"))
}

#[utoipa::path(
    post,
    path = "/api/v1/workflows/{workflow_id}/pause",
    tag = "workflows",
    params(("workflow_id" = Uuid, Path, description = "Workflow identifier")),
    responses(
        (status = 200, description = "Workflow paused", body = WorkflowExecution),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Forbidden", body = ApiError),
        (status = 422, description = "Workflow not found", body = ApiError)
    )
)]
pub async fn pause_workflow(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(workflow_id): Path<Uuid>,
) -> Result<Json<WorkflowExecution>, ApiError> {
    guards::ensure_workflow_access(&state, &headers, workflow_id).await?;

    state
        .workflows
        .pause(workflow_id)
        .await
        .map_err(ApiError::internal)?
        .map(Json)
        .ok_or_else(|| ApiError::validation("Workflow not found"))
}

#[utoipa::path(
    post,
    path = "/api/v1/workflows/{workflow_id}/resume",
    tag = "workflows",
    params(("workflow_id" = Uuid, Path, description = "Workflow identifier")),
    responses(
        (status = 200, description = "Workflow resumed", body = WorkflowExecution),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Forbidden", body = ApiError),
        (status = 422, description = "Workflow not found", body = ApiError)
    )
)]
pub async fn resume_workflow(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(workflow_id): Path<Uuid>,
) -> Result<Json<WorkflowExecution>, ApiError> {
    guards::ensure_workflow_access(&state, &headers, workflow_id).await?;

    state
        .workflows
        .resume(workflow_id)
        .await
        .map_err(ApiError::internal)?
        .map(Json)
        .ok_or_else(|| ApiError::validation("Workflow not found"))
}

#[utoipa::path(
    post,
    path = "/api/v1/workflows/{workflow_id}/approve",
    tag = "workflows",
    params(("workflow_id" = Uuid, Path, description = "Workflow identifier")),
    request_body = ApproveWorkflowPayload,
    responses(
        (status = 200, description = "Workflow approved", body = WorkflowExecution),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Forbidden", body = ApiError),
        (status = 422, description = "Workflow not waiting approval", body = ApiError)
    )
)]
pub async fn approve_workflow(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(workflow_id): Path<Uuid>,
    Json(payload): Json<ApproveWorkflowPayload>,
) -> Result<Json<WorkflowExecution>, ApiError> {
    guards::ensure_workflow_access(&state, &headers, workflow_id).await?;

    state
        .workflows
        .approve(workflow_id, payload.approved_by)
        .await
        .map_err(ApiError::internal)?
        .map(Json)
        .ok_or_else(|| ApiError::validation("Workflow is not waiting for approval"))
}

#[utoipa::path(
    post,
    path = "/api/v1/workflows/{workflow_id}/cancel",
    tag = "workflows",
    params(("workflow_id" = Uuid, Path, description = "Workflow identifier")),
    responses(
        (status = 200, description = "Workflow cancelled", body = WorkflowExecution),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Forbidden", body = ApiError),
        (status = 422, description = "Workflow not found", body = ApiError)
    )
)]
pub async fn cancel_workflow(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(workflow_id): Path<Uuid>,
) -> Result<Json<WorkflowExecution>, ApiError> {
    guards::ensure_workflow_access(&state, &headers, workflow_id).await?;

    state
        .workflows
        .cancel(workflow_id)
        .await
        .map_err(ApiError::internal)?
        .map(Json)
        .ok_or_else(|| ApiError::validation("Workflow not found"))
}
