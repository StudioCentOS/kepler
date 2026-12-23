//! Durable workspace worktree creation jobs and failed-task retry reuse.
//!
//! A job row in `worktree_jobs` records one branch/path creation attempt with status
//! `queued -> fetching -> checkout -> ready`, or `failed`/`cancelled`. The Git fetch and worktree
//! add run in a spawned Tokio task; failed or cancelled creations remove only the fresh worktree
//! directory and never delete a branch. Jobs are scoped by organization and project, and branch
//! names, base refs and paths are validated before any Git command.
//!
//! Retrying a failed task (`POST /api/v1/tasks/{task_id}/retry`) records a durable `task_retries`
//! row and a retry worktree job. When the task already has a worktree job whose path/branch is
//! present, the same worktree is marked reused and no second worktree is created. When the path is
//! gone but the branch remains, the worktree is reattached to that branch. Full worker relaunch
//! stays with orchestrator dispatch; the retry endpoint resets the task to `pending` and leaves
//! the branch/worktree ready for dispatch.

use axum::{
    extract::{Path as AxumPath, Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::{PgPool, Row};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::{
    api::auth::node_error,
    auth::{AuthContext, Role},
    error::ApiError,
    governance::can_access_project_id,
    state::AppState,
    workspace::{self, Root},
};

const JOB_COLUMNS: &str = "id, organization_id, project_id, repository_id, task_id, run_id, kind, \
    branch, path, base_ref, fetch_remote, status, error, reused, retry_of, attempt, created_by, \
    created_at, updated_at, started_at, finished_at";

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeJob {
    pub id: Uuid,
    pub organization_id: Uuid,
    pub project_id: Uuid,
    pub repository_id: Option<Uuid>,
    pub task_id: Option<Uuid>,
    pub run_id: Option<Uuid>,
    pub kind: String,
    pub branch: String,
    pub path: Option<String>,
    pub base_ref: Option<String>,
    pub fetch_remote: bool,
    pub status: String,
    pub error: Option<String>,
    pub reused: bool,
    pub retry_of: Option<Uuid>,
    pub attempt: i32,
    pub created_by: Option<Uuid>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub started_at: Option<DateTime<Utc>>,
    pub finished_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TaskRetryRecord {
    pub id: Uuid,
    pub organization_id: Uuid,
    pub project_id: Uuid,
    pub task_id: Uuid,
    pub worktree_job_id: Option<Uuid>,
    pub branch: Option<String>,
    pub path: Option<String>,
    pub reused: bool,
    pub attempt: i32,
    pub created_by: Option<Uuid>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RetryTaskResponse {
    pub task: crate::swarm::models::Task,
    pub retry: TaskRetryRecord,
    pub worktree_job: Option<WorktreeJob>,
    pub reused: bool,
    pub branch: Option<String>,
    pub path: Option<String>,
}

fn map_job(row: &sqlx::postgres::PgRow) -> anyhow::Result<WorktreeJob> {
    Ok(WorktreeJob {
        id: row.try_get(0)?,
        organization_id: row.try_get(1)?,
        project_id: row.try_get(2)?,
        repository_id: row.try_get(3)?,
        task_id: row.try_get(4)?,
        run_id: row.try_get(5)?,
        kind: row.try_get(6)?,
        branch: row.try_get(7)?,
        path: row.try_get(8)?,
        base_ref: row.try_get(9)?,
        fetch_remote: row.try_get(10)?,
        status: row.try_get(11)?,
        error: row.try_get(12)?,
        reused: row.try_get(13)?,
        retry_of: row.try_get(14)?,
        attempt: row.try_get(15)?,
        created_by: row.try_get(16)?,
        created_at: row.try_get(17)?,
        updated_at: row.try_get(18)?,
        started_at: row.try_get(19)?,
        finished_at: row.try_get(20)?,
    })
}

fn map_retry(row: &sqlx::postgres::PgRow) -> anyhow::Result<TaskRetryRecord> {
    Ok(TaskRetryRecord {
        id: row.try_get(0)?,
        organization_id: row.try_get(1)?,
        project_id: row.try_get(2)?,
        task_id: row.try_get(3)?,
        worktree_job_id: row.try_get(4)?,
        branch: row.try_get(5)?,
        path: row.try_get(6)?,
        reused: row.try_get(7)?,
        attempt: row.try_get(8)?,
        created_by: row.try_get(9)?,
        created_at: row.try_get(10)?,
    })
}

fn truncate_error(message: &str) -> String {
    workspace::sanitize_output(message)
        .chars()
        .take(300)
        .collect()
}

pub(crate) fn parse_optional_uuid(
    raw: Option<&str>,
    field: &str,
) -> Result<Option<Uuid>, ApiError> {
    match raw.map(str::trim).filter(|value| !value.is_empty()) {
        Some(value) => value
            .parse::<Uuid>()
            .map(Some)
            .map_err(|_| ApiError::validation(format!("{field} must be a UUID"))),
        None => Ok(None),
    }
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/v1/workspace/worktrees/jobs",
            get(list_worktree_jobs).post(start_worktree_job),
        )
        .route(
            "/api/v1/workspace/worktrees/jobs/{job_id}",
            get(get_worktree_job),
        )
        .route(
            "/api/v1/workspace/worktrees/jobs/{job_id}/cancel",
            post(cancel_worktree_job),
        )
        .route("/api/v1/tasks/{task_id}/retry", post(retry_task))
        .route(
            "/api/v1/tasks/{task_id}/review-again",
            post(crate::orchestrator::review_again::review_again),
        )
        .route(
            "/api/v1/runs/{run_id}/take-back",
            post(crate::orchestrator::take_back::take_back),
        )
}

#[derive(Debug, Deserialize, Default, ToSchema)]
pub struct StartWorktreeJobPayload {
    pub branch: String,
    #[serde(default, rename = "projectId")]
    pub project_id: Option<String>,
    #[serde(default, rename = "repositoryId")]
    pub repository_id: Option<String>,
    #[serde(default, rename = "baseRef")]
    pub base_ref: Option<String>,
    #[serde(default)]
    pub fetch: bool,
    #[serde(default, rename = "taskId")]
    pub task_id: Option<String>,
    #[serde(default, rename = "runId")]
    pub run_id: Option<String>,
}

#[derive(Debug, Deserialize, Default, IntoParams, ToSchema)]
pub struct WorktreeJobQuery {
    #[serde(default, rename = "projectId")]
    pub project_id: Option<String>,
    #[serde(default, rename = "repositoryId")]
    pub repository_id: Option<String>,
    #[serde(default, rename = "taskId")]
    pub task_id: Option<String>,
    #[serde(default)]
    pub status: Option<String>,
}

pub(crate) struct JobStartInput {
    pub branch: String,
    pub base_ref: Option<String>,
    pub fetch: bool,
    pub task_id: Option<Uuid>,
    pub run_id: Option<Uuid>,
    pub kind: String,
}

pub(crate) async fn validate_task_run(
    state: &AppState,
    organization_id: Uuid,
    project_id: Uuid,
    task_id: Option<Uuid>,
    run_id: Option<Uuid>,
) -> Result<(Option<Uuid>, Option<Uuid>), ApiError> {
    let mut resolved_run = run_id;
    if let Some(task_id) = task_id {
        let task_run: Option<Uuid> = sqlx::query_scalar(
            "SELECT r.id FROM tasks t JOIN runs r ON r.id = t.run_id \
             JOIN projects p ON p.id = r.project_id \
             WHERE t.id = $1 AND r.project_id = $2 AND p.organization_id = $3",
        )
        .bind(task_id)
        .bind(project_id)
        .bind(organization_id)
        .fetch_optional(&state.db)
        .await
        .map_err(ApiError::internal)?;
        let Some(task_run) = task_run else {
            return Err(ApiError::validation("Task not found for this project"));
        };
        if let Some(given) = resolved_run {
            if given != task_run {
                return Err(ApiError::validation(
                    "Task does not belong to the supplied run",
                ));
            }
        } else {
            resolved_run = Some(task_run);
        }
    }
    if let Some(given) = resolved_run {
        let found: Option<Uuid> = sqlx::query_scalar(
            "SELECT r.id FROM runs r JOIN projects p ON p.id = r.project_id \
             WHERE r.id = $1 AND r.project_id = $2 AND p.organization_id = $3",
        )
        .bind(given)
        .bind(project_id)
        .bind(organization_id)
        .fetch_optional(&state.db)
        .await
        .map_err(ApiError::internal)?;
        if found.is_none() {
            return Err(ApiError::validation("Run not found for this project"));
        }
    }
    Ok((task_id, resolved_run))
}

#[allow(clippy::too_many_arguments)]
async fn insert_job(
    db: &PgPool,
    organization_id: Uuid,
    project_id: Uuid,
    repository_id: Option<Uuid>,
    task_id: Option<Uuid>,
    run_id: Option<Uuid>,
    kind: &str,
    branch: &str,
    path: Option<&str>,
    base_ref: Option<&str>,
    fetch_remote: bool,
    status: &str,
    error: Option<&str>,
    reused: bool,
    retry_of: Option<Uuid>,
    attempt: i32,
    created_by: Option<Uuid>,
) -> Result<WorktreeJob, ApiError> {
    let now = Utc::now();
    let started_at = (status != "queued").then_some(now);
    let finished_at = matches!(status, "ready" | "failed" | "cancelled").then_some(now);
    let sql = format!(
        "INSERT INTO worktree_jobs \
         (id, organization_id, project_id, repository_id, task_id, run_id, kind, branch, path, \
          base_ref, fetch_remote, status, error, reused, retry_of, attempt, created_by, created_at, \
          updated_at, started_at, finished_at) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17, $18, $18, $19, $20) \
         RETURNING {JOB_COLUMNS}"
    );
    let row = sqlx::query(&sql)
        .bind(Uuid::new_v4())
        .bind(organization_id)
        .bind(project_id)
        .bind(repository_id)
        .bind(task_id)
        .bind(run_id)
        .bind(kind)
        .bind(branch)
        .bind(path)
        .bind(base_ref)
        .bind(fetch_remote)
        .bind(status)
        .bind(error)
        .bind(reused)
        .bind(retry_of)
        .bind(attempt)
        .bind(created_by)
        .bind(now)
        .bind(started_at)
        .bind(finished_at)
        .fetch_one(db)
        .await
        .map_err(|error| match error {
            sqlx::Error::Database(ref db_error) if db_error.is_unique_violation() => {
                ApiError::conflict("A worktree job already exists for this branch or path.")
            }
            other => ApiError::internal(other),
        })?;
    map_job(&row).map_err(ApiError::internal)
}

pub(crate) async fn start_worktree_job_inner(
    state: &AppState,
    context: &AuthContext,
    root: &Root,
    input: JobStartInput,
) -> Result<WorktreeJob, ApiError> {
    let project_id = root
        .project_id
        .ok_or_else(|| ApiError::validation("Project checkout not found"))?;
    let repository_id = root
        .repository_id
        .ok_or_else(|| ApiError::validation("Attached repository not found"))?;
    let plan = workspace::workspace_worktree_plan(&root.path, &input.branch)
        .map_err(ApiError::validation)?;
    let base_ref = workspace::validate_optional_base_ref(input.base_ref.as_deref())
        .map_err(ApiError::validation)?;
    let (task_id, run_id) = validate_task_run(
        state,
        context.organization.id,
        project_id,
        input.task_id,
        input.run_id,
    )
    .await?;

    if plan.target.exists() {
        return Err(ApiError::conflict("Worktree already exists at this path."));
    }
    let branch_ref = format!("refs/heads/{}", plan.branch);
    if workspace::git_output(
        &root.path,
        &["rev-parse", "--verify", "--quiet", &branch_ref],
        3,
    )
    .await
    .is_ok()
    {
        return Err(ApiError::conflict("Branch already exists."));
    }
    let duplicate: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM worktree_jobs \
         WHERE organization_id = $1 AND project_id = $2 AND repository_id = $3 \
         AND status IN ('queued', 'fetching', 'checkout', 'ready') \
         AND (branch = $4 OR path = $5))",
    )
    .bind(context.organization.id)
    .bind(project_id)
    .bind(repository_id)
    .bind(&plan.branch)
    .bind(plan.target.display().to_string())
    .fetch_one(&state.db)
    .await
    .map_err(ApiError::internal)?;
    if duplicate {
        return Err(ApiError::conflict(
            "A worktree job already exists for this branch or path.",
        ));
    }

    let target_text = plan.target.display().to_string();
    let job = insert_job(
        &state.db,
        context.organization.id,
        project_id,
        Some(repository_id),
        task_id,
        run_id,
        &input.kind,
        &plan.branch,
        Some(&target_text),
        base_ref.as_deref(),
        input.fetch,
        "queued",
        None,
        false,
        None,
        1,
        Some(context.user.id),
    )
    .await?;
    let state_clone = state.clone();
    let job_id = job.id;
    tokio::spawn(async move {
        run_job(state_clone, job_id).await;
    });
    Ok(job)
}

async fn load_job(
    db: &PgPool,
    organization_id: Uuid,
    job_id: Uuid,
) -> anyhow::Result<Option<WorktreeJob>> {
    let sql =
        format!("SELECT {JOB_COLUMNS} FROM worktree_jobs WHERE id = $1 AND organization_id = $2");
    let row = sqlx::query(&sql)
        .bind(job_id)
        .bind(organization_id)
        .fetch_optional(db)
        .await?;
    row.as_ref().map(map_job).transpose()
}

async fn load_job_unscoped(db: &PgPool, job_id: Uuid) -> anyhow::Result<Option<WorktreeJob>> {
    let sql = format!("SELECT {JOB_COLUMNS} FROM worktree_jobs WHERE id = $1");
    let row = sqlx::query(&sql).bind(job_id).fetch_optional(db).await?;
    row.as_ref().map(map_job).transpose()
}

async fn transition_status(
    db: &PgPool,
    job_id: Uuid,
    from: &str,
    to: &str,
) -> anyhow::Result<bool> {
    let now = Utc::now();
    let changed = sqlx::query(
        "UPDATE worktree_jobs SET status = $3, updated_at = $4, \
         started_at = COALESCE(started_at, $4) \
         WHERE id = $1 AND status = $2",
    )
    .bind(job_id)
    .bind(from)
    .bind(to)
    .bind(now)
    .execute(db)
    .await?
    .rows_affected();
    Ok(changed > 0)
}

enum JobPrep {
    Cancelled,
    Ready {
        root: std::path::PathBuf,
        path: std::path::PathBuf,
    },
}

async fn execute_job(state: &AppState, job: &WorktreeJob) -> Result<JobPrep, String> {
    let local_path: Option<String> = match job.repository_id {
        Some(repository_id) => sqlx::query_scalar(
            "SELECT local_path FROM repositories \
             WHERE id = $1 AND organization_id = $2 AND project_id = $3",
        )
        .bind(repository_id)
        .bind(job.organization_id)
        .bind(job.project_id)
        .fetch_optional(&state.db)
        .await
        .map_err(|error| truncate_error(&error.to_string()))?,
        None => sqlx::query_scalar(
            "SELECT local_path FROM repositories \
             WHERE organization_id = $1 AND project_id = $2 AND local_path IS NOT NULL \
             ORDER BY created_at DESC LIMIT 1",
        )
        .bind(job.organization_id)
        .bind(job.project_id)
        .fetch_optional(&state.db)
        .await
        .map_err(|error| truncate_error(&error.to_string()))?,
    };
    let Some(local_path) = local_path.filter(|value| !value.trim().is_empty()) else {
        return Err("Repository checkout is no longer attached.".to_string());
    };
    let root = std::path::PathBuf::from(local_path);
    if !root.is_dir() {
        return Err("Repository checkout directory is missing.".to_string());
    }

    if job.fetch_remote {
        workspace::git_output(&root, &["fetch", "--no-tags", "origin"], 60)
            .await
            .map_err(|error| truncate_error(&format!("git fetch failed: {error}")))?;
    }
    if !transition_status(&state.db, job.id, "fetching", "checkout")
        .await
        .map_err(|error| truncate_error(&error.to_string()))?
    {
        return Ok(JobPrep::Cancelled);
    }
    let Some(path_text) = job.path.as_deref().filter(|value| !value.trim().is_empty()) else {
        return Err("Worktree job has no target path.".to_string());
    };
    let target = std::path::PathBuf::from(path_text);
    let entry = workspace::create_isolated_worktree_at(
        &root,
        &job.branch,
        &target,
        job.base_ref.as_deref(),
        false,
    )
    .await?;
    Ok(JobPrep::Ready {
        root,
        path: std::path::PathBuf::from(entry.path),
    })
}

async fn cleanup_worktree_keep_branch(root: &std::path::Path, path: &std::path::Path) {
    let path_text = path.display().to_string();
    let _ = workspace::git_output(root, &["worktree", "remove", "--force", &path_text], 8).await;
    if path.exists() {
        let _ = tokio::fs::remove_dir_all(path).await;
    }
}

async fn run_job(state: AppState, job_id: Uuid) {
    let Ok(Some(job)) = load_job_unscoped(&state.db, job_id).await else {
        return;
    };
    if job.status != "queued" {
        return;
    }
    if !transition_status(&state.db, job_id, "queued", "fetching")
        .await
        .unwrap_or(false)
    {
        return;
    }
    match execute_job(&state, &job).await {
        Ok(JobPrep::Cancelled) => {}
        Ok(JobPrep::Ready { root, path }) => {
            let now = Utc::now();
            let path_text = path.display().to_string();
            let changed = sqlx::query(
                "UPDATE worktree_jobs SET status = 'ready', path = $2, error = NULL, \
                 finished_at = $3, updated_at = $3, started_at = COALESCE(started_at, $3) \
                 WHERE id = $1 AND status = 'checkout'",
            )
            .bind(job_id)
            .bind(&path_text)
            .bind(now)
            .execute(&state.db)
            .await;
            match changed {
                Ok(result) if result.rows_affected() > 0 => {}
                _ => {
                    // Cancelled while Git was running: remove the fresh directory, keep branch.
                    cleanup_worktree_keep_branch(&root, &path).await;
                }
            }
        }
        Err(error) => {
            let now = Utc::now();
            let message = truncate_error(&error);
            let _ = sqlx::query(
                "UPDATE worktree_jobs SET status = 'failed', error = $2, finished_at = $3, \
                 updated_at = $3 WHERE id = $1 AND status IN ('queued', 'fetching', 'checkout')",
            )
            .bind(job_id)
            .bind(&message)
            .bind(now)
            .execute(&state.db)
            .await;
        }
    }
}

/// The project is in the caller's organization, and the caller owns it, is a member of it, or runs
/// the organization: the rule the list of runs follows.
async fn project_of(
    state: &AppState,
    headers: &HeaderMap,
    context: &AuthContext,
    project_id: Uuid,
) -> Result<(), Response> {
    workspace::project_access(state, headers, Some(project_id)).await?;
    if can_access_project_id(state, context, Some(project_id)).await {
        return Ok(());
    }
    Err(ApiError::validation("Project not found").into_response())
}

#[utoipa::path(
    post,
    path = "/api/v1/workspace/worktrees/jobs",
    tag = "workspace-worktrees",
    request_body = StartWorktreeJobPayload,
    responses(
        (status = 202, description = "Worktree creation job queued", body = WorktreeJob),
        (status = 400, description = "Validation error", body = crate::api::auth::NodeErrorBody),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions", body = crate::api::auth::NodeErrorBody),
        (status = 409, description = "Duplicate branch or path", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn start_worktree_job(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<StartWorktreeJobPayload>,
) -> Response {
    let context = match workspace::auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = workspace::require_writer_node(context.role, "runs:manage") {
        return response;
    }
    if let Err(response) = workspace::host_gate("Host workspace edits disabled.") {
        return response;
    }
    let project_id = match parse_optional_uuid(payload.project_id.as_deref(), "projectId") {
        Ok(value) => value,
        Err(error) => return error.into_response(),
    };
    let repository_id = match parse_optional_uuid(payload.repository_id.as_deref(), "repositoryId")
    {
        Ok(value) => value,
        Err(error) => return error.into_response(),
    };
    let task_id = match parse_optional_uuid(payload.task_id.as_deref(), "taskId") {
        Ok(value) => value,
        Err(error) => return error.into_response(),
    };
    let run_id = match parse_optional_uuid(payload.run_id.as_deref(), "runId") {
        Ok(value) => value,
        Err(error) => return error.into_response(),
    };
    if let Some(project_id) = project_id {
        if let Err(response) = project_of(&state, &headers, &context, project_id).await {
            return response;
        }
    }
    let root =
        match workspace::resolve_root(&state, context.organization.id, project_id, repository_id)
            .await
        {
            Ok(root) => root,
            Err(error) => return error.into_response(),
        };
    let Some(root) = root else {
        return node_error(
            StatusCode::CONFLICT,
            "Attach a local git checkout before creating isolated worktrees.",
        );
    };
    if let Some(root_project) = root.project_id {
        if project_id != Some(root_project) {
            if let Err(response) = project_of(&state, &headers, &context, root_project).await {
                return response;
            }
        }
    }
    let input = JobStartInput {
        branch: payload.branch,
        base_ref: payload.base_ref,
        fetch: payload.fetch,
        task_id,
        run_id,
        kind: "workspace".to_string(),
    };
    match start_worktree_job_inner(&state, &context, &root, input).await {
        Ok(job) => (StatusCode::ACCEPTED, Json(job)).into_response(),
        Err(error) => error.into_response(),
    }
}

#[utoipa::path(
    get,
    path = "/api/v1/workspace/worktrees/jobs",
    tag = "workspace-worktrees",
    params(WorktreeJobQuery),
    responses(
        (status = 200, description = "Worktree creation jobs", body = serde_json::Value),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Host workspace access disabled", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn list_worktree_jobs(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<WorktreeJobQuery>,
) -> Response {
    let context = match workspace::auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = workspace::host_gate("Host workspace access disabled.") {
        return response;
    }
    let project_id = match parse_optional_uuid(query.project_id.as_deref(), "projectId") {
        Ok(value) => value,
        Err(error) => return error.into_response(),
    };
    let task_id = match parse_optional_uuid(query.task_id.as_deref(), "taskId") {
        Ok(value) => value,
        Err(error) => return error.into_response(),
    };
    if let Some(project_id) = project_id {
        if let Err(response) = project_of(&state, &headers, &context, project_id).await {
            return response;
        }
    }
    let sql = format!(
        "SELECT {JOB_COLUMNS} FROM worktree_jobs \
         WHERE organization_id = $1 \
           AND ($2::uuid IS NULL OR project_id = $2) \
           AND ($3::uuid IS NULL OR task_id = $3) \
           AND ($4::text IS NULL OR status = $4) \
           AND ($5::bool OR EXISTS (SELECT 1 FROM projects p WHERE p.id = worktree_jobs.project_id \
                AND (p.owner_id = $6 OR EXISTS (SELECT 1 FROM project_members pm \
                     WHERE pm.project_id = p.id AND pm.user_id = $6)))) \
         ORDER BY created_at DESC LIMIT 200"
    );
    let rows = match sqlx::query(&sql)
        .bind(context.organization.id)
        .bind(project_id)
        .bind(task_id)
        .bind(query.status.as_deref())
        .bind(matches!(context.role, Role::Owner | Role::Admin))
        .bind(context.user.id)
        .fetch_all(&state.db)
        .await
    {
        Ok(rows) => rows,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let jobs = rows
        .iter()
        .filter_map(|row| map_job(row).ok())
        .collect::<Vec<_>>();
    Json(json!({ "jobs": jobs })).into_response()
}

#[utoipa::path(
    get,
    path = "/api/v1/workspace/worktrees/jobs/{job_id}",
    tag = "workspace-worktrees",
    params(("job_id" = Uuid, Path, description = "Worktree job identifier")),
    responses(
        (status = 200, description = "Worktree creation job", body = WorktreeJob),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "Worktree job not found", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn get_worktree_job(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(job_id): AxumPath<Uuid>,
) -> Response {
    let context = match workspace::auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = workspace::host_gate("Host workspace access disabled.") {
        return response;
    }
    let job = match load_job(&state.db, context.organization.id, job_id).await {
        Ok(Some(job)) => job,
        Ok(None) => return node_error(StatusCode::NOT_FOUND, "Worktree job not found."),
        Err(error) => return ApiError::internal(error).into_response(),
    };
    if !can_access_project_id(&state, &context, Some(job.project_id)).await {
        return node_error(StatusCode::NOT_FOUND, "Worktree job not found.");
    }
    Json(job).into_response()
}

#[utoipa::path(
    post,
    path = "/api/v1/workspace/worktrees/jobs/{job_id}/cancel",
    tag = "workspace-worktrees",
    params(("job_id" = Uuid, Path, description = "Worktree job identifier")),
    responses(
        (status = 200, description = "Worktree job cancelled", body = WorktreeJob),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "Worktree job not found", body = crate::api::auth::NodeErrorBody),
        (status = 409, description = "Job already finished", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn cancel_worktree_job(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(job_id): AxumPath<Uuid>,
) -> Response {
    let context = match workspace::auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = workspace::require_writer_node(context.role, "runs:manage") {
        return response;
    }
    if let Err(response) = workspace::host_gate("Host workspace edits disabled.") {
        return response;
    }
    let job = match load_job(&state.db, context.organization.id, job_id).await {
        Ok(Some(job)) => job,
        Ok(None) => return node_error(StatusCode::NOT_FOUND, "Worktree job not found."),
        Err(error) => return ApiError::internal(error).into_response(),
    };
    if !can_access_project_id(&state, &context, Some(job.project_id)).await {
        return node_error(StatusCode::NOT_FOUND, "Worktree job not found.");
    }
    if is_terminal(&job.status) {
        return node_error(StatusCode::CONFLICT, "Worktree job is already finished.");
    }
    let now = Utc::now();
    let changed = sqlx::query(
        "UPDATE worktree_jobs SET status = 'cancelled', error = 'Cancelled by request.', \
         finished_at = $2, updated_at = $2 \
         WHERE id = $1 AND organization_id = $3 \
         AND status IN ('queued', 'fetching', 'checkout')",
    )
    .bind(job_id)
    .bind(now)
    .bind(context.organization.id)
    .execute(&state.db)
    .await;
    match changed {
        Ok(result) if result.rows_affected() > 0 => {}
        Ok(_) => return node_error(StatusCode::CONFLICT, "Worktree job is already finished."),
        Err(error) => return ApiError::internal(error).into_response(),
    }
    match load_job(&state.db, context.organization.id, job_id).await {
        Ok(Some(job)) => Json(job).into_response(),
        Ok(None) => node_error(StatusCode::NOT_FOUND, "Worktree job not found."),
        Err(error) => ApiError::internal(error).into_response(),
    }
}

fn retry_path_allowed(repo_root: &std::path::Path, raw_path: &str) -> Option<std::path::PathBuf> {
    let path = std::path::PathBuf::from(raw_path);
    if !path.is_absolute() {
        return None;
    }
    let mut normalized = std::path::PathBuf::new();
    for component in path.components() {
        match component {
            std::path::Component::ParentDir => return None,
            other => normalized.push(other.as_os_str()),
        }
    }
    let root_canon = std::fs::canonicalize(repo_root).ok()?;
    let managed = root_canon.join(".kepler-worktrees");
    if normalized.starts_with(&managed) && normalized != managed {
        return Some(normalized);
    }
    let mut allowed_roots: Vec<std::path::PathBuf> = Vec::new();
    if let Some(value) = std::env::var_os("KEPLER_WORKTREE_ROOT") {
        let root = std::path::PathBuf::from(value);
        if let Ok(canon) = std::fs::canonicalize(&root) {
            allowed_roots.push(canon);
        } else {
            allowed_roots.push(root);
        }
    }
    if let Some(home) = std::env::var_os("HOME") {
        let home_path = std::path::PathBuf::from(home);
        let cache = home_path.join(".cache/kepler/worktrees");
        if let Ok(canon) = std::fs::canonicalize(&cache) {
            allowed_roots.push(canon);
        } else if let Ok(home_canon) = std::fs::canonicalize(&home_path) {
            allowed_roots.push(home_canon.join(".cache/kepler/worktrees"));
        }
    }
    for allowed in allowed_roots {
        if normalized.starts_with(&allowed) && normalized != allowed {
            return Some(normalized);
        }
    }
    None
}

async fn resolve_repo_for_retry(
    state: &AppState,
    organization_id: Uuid,
    project_id: Uuid,
    preferred_repository_id: Option<Uuid>,
) -> Result<Option<(Uuid, String)>, ApiError> {
    if let Some(repository_id) = preferred_repository_id {
        let row: Option<(Uuid, String)> = sqlx::query_as(
            "SELECT id, local_path FROM repositories \
             WHERE id = $1 AND organization_id = $2 AND project_id = $3 AND local_path IS NOT NULL",
        )
        .bind(repository_id)
        .bind(organization_id)
        .bind(project_id)
        .fetch_optional(&state.db)
        .await
        .map_err(ApiError::internal)?;
        if row.is_some() {
            return Ok(row);
        }
    }
    sqlx::query_as(
        "SELECT id, local_path FROM repositories \
         WHERE organization_id = $1 AND project_id = $2 AND local_path IS NOT NULL \
         ORDER BY created_at DESC LIMIT 1",
    )
    .bind(organization_id)
    .bind(project_id)
    .fetch_optional(&state.db)
    .await
    .map_err(ApiError::internal)
}

#[allow(clippy::too_many_arguments)]
async fn insert_retry_record(
    state: &AppState,
    context: &AuthContext,
    project_id: Uuid,
    task_id: Uuid,
    worktree_job_id: Option<Uuid>,
    branch: Option<&str>,
    path: Option<&str>,
    reused: bool,
    attempt: i32,
) -> Result<TaskRetryRecord, ApiError> {
    let row = sqlx::query(
        "INSERT INTO task_retries \
         (id, organization_id, project_id, task_id, worktree_job_id, branch, path, reused, attempt, created_by) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10) \
         RETURNING id, organization_id, project_id, task_id, worktree_job_id, branch, path, reused, attempt, created_by, created_at",
    )
    .bind(Uuid::new_v4())
    .bind(context.organization.id)
    .bind(project_id)
    .bind(task_id)
    .bind(worktree_job_id)
    .bind(branch)
    .bind(path)
    .bind(reused)
    .bind(attempt)
    .bind(context.user.id)
    .fetch_one(&state.db)
    .await
    .map_err(ApiError::internal)?;
    map_retry(&row).map_err(ApiError::internal)
}

#[utoipa::path(
    post,
    path = "/api/v1/tasks/{task_id}/retry",
    tag = "tasks",
    params(("task_id" = Uuid, Path, description = "Task identifier")),
    responses(
        (status = 200, description = "Failed task retry recorded; existing worktree reused when available", body = RetryTaskResponse),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Forbidden", body = ApiError),
        (status = 409, description = "Task is not failed or worktree reuse conflicted", body = ApiError),
        (status = 422, description = "Task not found", body = ApiError)
    )
)]
pub async fn retry_task(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(task_id): AxumPath<Uuid>,
) -> Response {
    let context = match workspace::auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = workspace::require_writer_node(context.role, "runs:manage") {
        return response;
    }
    let scope: Option<(Uuid, Uuid, Uuid)> = match sqlx::query_as(
        "SELECT r.project_id, r.id, p.organization_id FROM tasks t \
         JOIN runs r ON r.id = t.run_id JOIN projects p ON p.id = r.project_id \
         WHERE t.id = $1",
    )
    .bind(task_id)
    .fetch_optional(&state.db)
    .await
    {
        Ok(row) => row,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let Some((project_id, run_id, organization_id)) = scope else {
        return ApiError::validation("Task not found").into_response();
    };
    if organization_id != context.organization.id
        || !can_access_project_id(&state, &context, Some(project_id)).await
    {
        return ApiError::validation("Task not found").into_response();
    }
    let task = match state.swarm.get_task(task_id).await {
        Ok(Some(task)) => task,
        Ok(None) => return ApiError::validation("Task not found").into_response(),
        Err(error) => return ApiError::internal(error).into_response(),
    };
    if task.status != "failed" {
        return ApiError::conflict("Only a failed task can be retried.").into_response();
    }
    let retry_count: i64 =
        match sqlx::query_scalar("SELECT COUNT(*) FROM task_retries WHERE task_id = $1")
            .bind(task_id)
            .fetch_one(&state.db)
            .await
        {
            Ok(count) => count,
            Err(error) => return ApiError::internal(error).into_response(),
        };
    let attempt = i32::try_from(retry_count.saturating_add(1)).unwrap_or(1);

    let existing_sql = format!(
        "SELECT {JOB_COLUMNS} FROM worktree_jobs \
         WHERE organization_id = $1 AND project_id = $2 AND task_id = $3 \
           AND path IS NOT NULL \
         ORDER BY created_at DESC LIMIT 1"
    );
    let existing = match sqlx::query(&existing_sql)
        .bind(context.organization.id)
        .bind(project_id)
        .bind(task_id)
        .fetch_optional(&state.db)
        .await
    {
        Ok(Some(row)) => match map_job(&row) {
            Ok(job) => Some(job),
            Err(error) => return ApiError::internal(error).into_response(),
        },
        Ok(None) => None,
        Err(error) => return ApiError::internal(error).into_response(),
    };

    let repo = match resolve_repo_for_retry(
        &state,
        context.organization.id,
        project_id,
        existing.as_ref().and_then(|job| job.repository_id),
    )
    .await
    {
        Ok(repo) => repo,
        Err(error) => return error.into_response(),
    };

    let mut worktree_job: Option<WorktreeJob> = None;
    let mut reused = false;
    let mut branch_out: Option<String> = None;
    let mut path_out: Option<String> = None;

    if let Some(existing_job) = existing.as_ref() {
        let existing_branch = existing_job.branch.clone();
        let existing_path = existing_job.path.clone().unwrap_or_default();
        branch_out = Some(existing_branch.clone());
        path_out = Some(existing_path.clone());
        let path_exists = std::path::Path::new(&existing_path).exists();
        if path_exists {
            match workspace::git_output(
                std::path::Path::new(&existing_path),
                &["rev-parse", "--abbrev-ref", "HEAD"],
                3,
            )
            .await
            {
                Ok(current) if current.trim() == existing_branch => {
                    reused = true;
                }
                Ok(_) => {
                    return ApiError::conflict(
                        "Existing worktree path is checked out on another branch.",
                    )
                    .into_response();
                }
                Err(error) => {
                    return ApiError::conflict(format!(
                        "Existing worktree path is not readable: {}",
                        truncate_error(&error)
                    ))
                    .into_response();
                }
            }
            let job = match insert_job(
                &state.db,
                context.organization.id,
                project_id,
                existing_job
                    .repository_id
                    .or(repo.as_ref().map(|(id, _)| *id)),
                Some(task_id),
                Some(run_id),
                "retry",
                &existing_branch,
                Some(&existing_path),
                existing_job.base_ref.as_deref(),
                false,
                "ready",
                None,
                true,
                Some(existing_job.id),
                existing_job.attempt.saturating_add(1),
                Some(context.user.id),
            )
            .await
            {
                Ok(job) => job,
                Err(error) => return error.into_response(),
            };
            worktree_job = Some(job);
        } else if let Some((_, local_path)) = repo.as_ref() {
            let Some(target) = retry_path_allowed(std::path::Path::new(local_path), &existing_path)
            else {
                return ApiError::conflict(
                    "Existing worktree path is outside allowed worktree roots.",
                )
                .into_response();
            };
            let root = std::path::Path::new(local_path);
            let branch_ref = format!("refs/heads/{existing_branch}");
            let branch_exists =
                workspace::git_output(root, &["rev-parse", "--verify", "--quiet", &branch_ref], 3)
                    .await
                    .is_ok();
            if branch_exists {
                let _ = workspace::git_output(root, &["worktree", "prune"], 5).await;
                match workspace::create_isolated_worktree_at(
                    root,
                    &existing_branch,
                    &target,
                    existing_job.base_ref.as_deref(),
                    true,
                )
                .await
                {
                    Ok(entry) => {
                        reused = true;
                        branch_out = Some(entry.branch.clone());
                        path_out = Some(entry.path.clone());
                        let job = match insert_job(
                            &state.db,
                            context.organization.id,
                            project_id,
                            existing_job
                                .repository_id
                                .or(repo.as_ref().map(|(id, _)| *id)),
                            Some(task_id),
                            Some(run_id),
                            "retry",
                            &entry.branch,
                            Some(&entry.path),
                            existing_job.base_ref.as_deref(),
                            false,
                            "ready",
                            None,
                            true,
                            Some(existing_job.id),
                            existing_job.attempt.saturating_add(1),
                            Some(context.user.id),
                        )
                        .await
                        {
                            Ok(job) => job,
                            Err(error) => return error.into_response(),
                        };
                        worktree_job = Some(job);
                    }
                    Err(error) => {
                        let failed = insert_job(
                            &state.db,
                            context.organization.id,
                            project_id,
                            existing_job
                                .repository_id
                                .or(repo.as_ref().map(|(id, _)| *id)),
                            Some(task_id),
                            Some(run_id),
                            "retry",
                            &existing_branch,
                            Some(&existing_path),
                            existing_job.base_ref.as_deref(),
                            false,
                            "failed",
                            Some(&truncate_error(&error)),
                            false,
                            Some(existing_job.id),
                            existing_job.attempt.saturating_add(1),
                            Some(context.user.id),
                        )
                        .await;
                        let _ = failed;
                        return ApiError::conflict(format!(
                            "Could not reattach the existing branch: {}",
                            truncate_error(&error)
                        ))
                        .into_response();
                    }
                }
            } else {
                // Branch and path both missing: pick a free retry branch/path under the managed
                // root so the old ready row's unique branch/path is not duplicated.
                let short: String = task_id.simple().to_string().chars().take(8).collect();
                let mut suffix = 1u32;
                let (plan_branch, plan_target) = loop {
                    let slug = format!("task-{short}-retry-{}-{suffix}", attempt);
                    match workspace::workspace_worktree_plan(root, &slug) {
                        Ok(plan) => {
                            let branch_ref = format!("refs/heads/{}", plan.branch);
                            let branch_in_use = workspace::git_output(
                                root,
                                &["rev-parse", "--verify", "--quiet", &branch_ref],
                                3,
                            )
                            .await
                            .is_ok();
                            if !plan.target.exists() && !branch_in_use {
                                break (plan.branch, plan.target);
                            }
                            suffix = suffix.saturating_add(1);
                            if suffix > 20 {
                                return ApiError::conflict(
                                    "Could not find a free retry branch name.",
                                )
                                .into_response();
                            }
                        }
                        Err(error) => return ApiError::validation(error).into_response(),
                    }
                };
                let target_text = plan_target.display().to_string();
                branch_out = Some(plan_branch.clone());
                path_out = Some(target_text.clone());
                let job = match insert_job(
                    &state.db,
                    context.organization.id,
                    project_id,
                    existing_job
                        .repository_id
                        .or(repo.as_ref().map(|(id, _)| *id)),
                    Some(task_id),
                    Some(run_id),
                    "retry",
                    &plan_branch,
                    Some(&target_text),
                    existing_job.base_ref.as_deref(),
                    false,
                    "queued",
                    None,
                    false,
                    Some(existing_job.id),
                    existing_job.attempt.saturating_add(1),
                    Some(context.user.id),
                )
                .await
                {
                    Ok(job) => job,
                    Err(error) => return error.into_response(),
                };
                let state_clone = state.clone();
                let job_id = job.id;
                tokio::spawn(async move {
                    run_job(state_clone, job_id).await;
                });
                worktree_job = Some(job);
            }
        }
    } else if let Some((repository_id, local_path)) = repo.as_ref() {
        let root = std::path::Path::new(local_path);
        let short: String = task_id.simple().to_string().chars().take(8).collect();
        let mut suffix = 1u32;
        let (plan_branch, plan_target) = loop {
            let slug = format!("task-{short}-retry-{}-{suffix}", attempt);
            match workspace::workspace_worktree_plan(root, &slug) {
                Ok(plan) => {
                    let branch_exists = workspace::git_output(
                        root,
                        &[
                            "rev-parse",
                            "--verify",
                            "--quiet",
                            &format!("refs/heads/{}", plan.branch),
                        ],
                        3,
                    )
                    .await
                    .is_ok();
                    if !plan.target.exists() && !branch_exists {
                        break (plan.branch, plan.target);
                    }
                    suffix = suffix.saturating_add(1);
                    if suffix > 20 {
                        return ApiError::conflict("Could not find a free retry branch name.")
                            .into_response();
                    }
                }
                Err(error) => return ApiError::validation(error).into_response(),
            }
        };
        let target_text = plan_target.display().to_string();
        branch_out = Some(plan_branch.clone());
        path_out = Some(target_text.clone());
        let job = match insert_job(
            &state.db,
            context.organization.id,
            project_id,
            Some(*repository_id),
            Some(task_id),
            Some(run_id),
            "retry",
            &plan_branch,
            Some(&target_text),
            None,
            false,
            "queued",
            None,
            false,
            None,
            attempt,
            Some(context.user.id),
        )
        .await
        {
            Ok(job) => job,
            Err(error) => return error.into_response(),
        };
        let state_clone = state.clone();
        let job_id = job.id;
        tokio::spawn(async move {
            run_job(state_clone, job_id).await;
        });
        worktree_job = Some(job);
    }

    let retry = match insert_retry_record(
        &state,
        &context,
        project_id,
        task_id,
        worktree_job.as_ref().map(|job| job.id),
        branch_out.as_deref(),
        path_out.as_deref(),
        reused,
        attempt,
    )
    .await
    {
        Ok(retry) => retry,
        Err(error) => return error.into_response(),
    };
    let summary = match (branch_out.as_deref(), reused) {
        (Some(branch), true) => {
            format!("Retry {attempt} queued; reusing worktree branch {branch}.")
        }
        (Some(branch), false) => format!("Retry {attempt} queued on worktree branch {branch}."),
        (None, _) => format!("Retry {attempt} queued."),
    };
    let updated_task = match state
        .swarm
        .update_task(task_id, "pending".to_string(), Some(summary))
        .await
    {
        Ok(Some(task)) => task,
        Ok(None) => return ApiError::validation("Task not found").into_response(),
        Err(error) => return ApiError::from_store_error(error).into_response(),
    };
    let _ = state
        .swarm
        .append_event(
            run_id,
            updated_task.agent.clone(),
            "task_retried".to_string(),
            json!({
                "task_id": task_id,
                "retry_id": retry.id,
                "worktree_job_id": retry.worktree_job_id,
                "branch": branch_out,
                "path": path_out,
                "reused": reused,
                "attempt": attempt,
            }),
        )
        .await;
    Json(RetryTaskResponse {
        task: updated_task,
        retry,
        worktree_job,
        reused,
        branch: branch_out,
        path: path_out,
    })
    .into_response()
}

/// Records a completed swarm worktree against its task so a later retry can reuse it.
pub(crate) async fn record_swarm_ready_job(
    pool: &PgPool,
    organization_id: Uuid,
    project_id: Uuid,
    run_id: Uuid,
    task_id: Uuid,
    branch: &str,
    path: &str,
) -> anyhow::Result<Option<WorktreeJob>> {
    let repository_id: Option<Uuid> = sqlx::query_scalar(
        "SELECT id FROM repositories \
         WHERE organization_id = $1 AND project_id = $2 AND local_path IS NOT NULL \
         ORDER BY created_at DESC LIMIT 1",
    )
    .bind(organization_id)
    .bind(project_id)
    .fetch_optional(pool)
    .await?;
    let now = Utc::now();
    let sql = format!(
        "INSERT INTO worktree_jobs \
         (id, organization_id, project_id, repository_id, task_id, run_id, kind, branch, path, \
          base_ref, fetch_remote, status, reused, attempt, created_at, updated_at, started_at, finished_at) \
         VALUES ($1, $2, $3, $4, $5, $6, 'swarm', $7, $8, 'HEAD', false, 'ready', false, 1, $9, $9, $9, $9) \
         ON CONFLICT DO NOTHING RETURNING {JOB_COLUMNS}"
    );
    let row = sqlx::query(&sql)
        .bind(Uuid::new_v4())
        .bind(organization_id)
        .bind(project_id)
        .bind(repository_id)
        .bind(task_id)
        .bind(run_id)
        .bind(branch)
        .bind(path)
        .bind(now)
        .fetch_optional(pool)
        .await?;
    row.as_ref().map(map_job).transpose()
}

/// Records a synchronously created workspace worktree so retries and job listings can find it.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn record_workspace_ready_job(
    state: &AppState,
    context: &AuthContext,
    root: &Root,
    branch: &str,
    path: &str,
    base_ref: Option<&str>,
    task_id: Option<Uuid>,
    run_id: Option<Uuid>,
) -> Result<Option<WorktreeJob>, ApiError> {
    let project_id = root
        .project_id
        .ok_or_else(|| ApiError::validation("Project checkout not found"))?;
    let repository_id = root.repository_id;
    let (task_id, run_id) =
        validate_task_run(state, context.organization.id, project_id, task_id, run_id).await?;
    let duplicate: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM worktree_jobs \
         WHERE organization_id = $1 AND project_id = $2 AND repository_id IS NOT DISTINCT FROM $3 \
         AND status IN ('queued', 'fetching', 'checkout', 'ready') \
         AND (branch = $4 OR path = $5))",
    )
    .bind(context.organization.id)
    .bind(project_id)
    .bind(repository_id)
    .bind(branch)
    .bind(path)
    .fetch_one(&state.db)
    .await
    .map_err(ApiError::internal)?;
    if duplicate {
        return Ok(None);
    }
    let job = insert_job(
        &state.db,
        context.organization.id,
        project_id,
        repository_id,
        task_id,
        run_id,
        "workspace",
        branch,
        Some(path),
        base_ref,
        false,
        "ready",
        None,
        false,
        None,
        1,
        Some(context.user.id),
    )
    .await?;
    Ok(Some(job))
}

fn is_terminal(status: &str) -> bool {
    matches!(status, "ready" | "failed" | "cancelled")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminal_statuses_are_recognised() {
        assert!(is_terminal("ready"));
        assert!(is_terminal("failed"));
        assert!(is_terminal("cancelled"));
        assert!(!is_terminal("queued"));
        assert!(!is_terminal("fetching"));
        assert!(!is_terminal("checkout"));
    }

    #[test]
    fn retry_paths_must_stay_under_managed_roots() {
        let root = std::env::temp_dir().join(format!("kepler-retry-path-{}", Uuid::new_v4()));
        std::fs::create_dir_all(root.join(".kepler-worktrees")).expect("managed root");
        let managed = root.join(".kepler-worktrees/feat");
        assert!(retry_path_allowed(&root, &managed.display().to_string()).is_some());
        assert!(retry_path_allowed(&root, "/etc/passwd").is_none());
        assert!(retry_path_allowed(&root, &format!("{}/../escape", root.display())).is_none());
        assert!(retry_path_allowed(&root, "relative/path").is_none());
        let _ = std::fs::remove_dir_all(&root);
    }
}
