use axum::http::HeaderMap;
use sqlx::Row;
use uuid::Uuid;

use crate::{
    auth::{AuthContext, Role},
    error::ApiError,
    governance::can_access_project_id,
    state::AppState,
};

use super::auth::require_auth;

pub async fn require_auth_context(
    state: &AppState,
    headers: &HeaderMap,
) -> Result<AuthContext, ApiError> {
    require_auth(state, headers).await
}

/// A session whose role may change things: everyone but a viewer.
pub async fn require_writer(
    state: &AppState,
    headers: &HeaderMap,
) -> Result<AuthContext, ApiError> {
    let context = require_auth(state, headers).await?;
    if !context.role.can_create_project() {
        return Err(ApiError::forbidden("Viewers have read-only access"));
    }
    Ok(context)
}

/// A task id taken from a request body must belong to the run that was authorized.
pub async fn ensure_task_in_run(
    state: &AppState,
    task_id: Uuid,
    run_id: Uuid,
) -> Result<(), ApiError> {
    let found: Option<Uuid> = sqlx::query_scalar("SELECT run_id FROM tasks WHERE id = $1")
        .bind(task_id)
        .fetch_optional(&state.db)
        .await
        .map_err(ApiError::internal)?;

    if found != Some(run_id) {
        return Err(ApiError::validation("Task not found in this run"));
    }
    Ok(())
}

pub async fn ensure_project_access(
    state: &AppState,
    headers: &HeaderMap,
    project_id: Uuid,
) -> Result<AuthContext, ApiError> {
    let context = require_auth(state, headers).await?;

    let organization_id: Option<Uuid> =
        sqlx::query_scalar("SELECT organization_id FROM projects WHERE id = $1")
            .bind(project_id)
            .fetch_optional(&state.db)
            .await
            .map_err(ApiError::internal)?;

    // Somebody who may not open it is told the same as for a project that does not exist.
    if organization_id == Some(context.organization.id)
        && can_access_project_id(state, &context, Some(project_id)).await
    {
        return Ok(context);
    }
    Err(ApiError::validation("Project not found"))
}

/// The projects of the organization a person may open: all of them for an owner or an admin,
/// otherwise the ones they own or belong to. A private one is there
/// for its owner in person, never for an agent. It is the rule of `can_access_project_id`, for lists.
pub(crate) struct VisibleProjects(Option<Vec<Uuid>>);

impl VisibleProjects {
    /// What belongs to no project belongs to the whole organization.
    pub(crate) fn sees(&self, project_id: Option<Uuid>) -> bool {
        match (&self.0, project_id) {
            (None, _) | (_, None) => true,
            (Some(ids), Some(project_id)) => ids.contains(&project_id),
        }
    }

    /// For a query: `NULL` means every project.
    pub(crate) fn ids(&self) -> Option<Vec<Uuid>> {
        self.0.clone()
    }
}

/// Whether a person may read or continue a conversation: every message of it is in a project they may
/// open, or in none.
pub(crate) async fn conversation_open(
    state: &AppState,
    context: &AuthContext,
    conversation_id: &str,
) -> Result<bool, ApiError> {
    let Some(ids) = visible_projects(state, context).await?.ids() else {
        return Ok(true);
    };
    sqlx::query_scalar(
        "SELECT NOT EXISTS (SELECT 1 FROM orchestrator_turns WHERE organization_id = $1 \
         AND conversation_id = $2 AND project_id IS NOT NULL AND NOT (project_id = ANY($3)))",
    )
    .bind(context.organization.id)
    .bind(conversation_id)
    .bind(ids)
    .fetch_one(&state.db)
    .await
    .map_err(ApiError::internal)
}

/// The same, for a change to it: a conversation the organization keeps nothing of is not there.
pub(crate) async fn conversation_here(
    state: &AppState,
    context: &AuthContext,
    conversation_id: &str,
) -> Result<bool, ApiError> {
    let kept: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM orchestrator_turns WHERE organization_id = $1 AND conversation_id = $2) \
         OR EXISTS (SELECT 1 FROM brain_sessions WHERE organization_id = $1 AND id::text = $2) \
         OR EXISTS (SELECT 1 FROM brain_conversations WHERE organization_id = $1 AND session_id = $2) \
         OR EXISTS (SELECT 1 FROM brain_checkpoints WHERE organization_id = $1 AND session_id = $2)",
    )
    .bind(context.organization.id)
    .bind(conversation_id)
    .fetch_one(&state.db)
    .await
    .map_err(ApiError::internal)?;
    Ok(kept && conversation_open(state, context, conversation_id).await?)
}

pub(crate) async fn visible_projects(
    state: &AppState,
    context: &AuthContext,
) -> Result<VisibleProjects, ApiError> {
    let every = matches!(context.role, Role::Owner | Role::Admin);
    let (hidden, ids): (bool, Option<Vec<Uuid>>) = sqlx::query_as(
        "SELECT COALESCE(bool_or(NOT open), false), array_agg(id) FILTER (WHERE open) FROM ( \
           SELECT id, (NOT private OR (owner_id = $2 AND NOT $4)) \
             AND ($3 OR owner_id = $2 OR EXISTS (SELECT 1 FROM project_members pm \
                  WHERE pm.project_id = projects.id AND pm.user_id = $2)) AS open \
           FROM projects WHERE organization_id = $1) seen",
    )
    .bind(context.organization.id)
    .bind(context.user.id)
    .bind(every)
    .bind(context.agent)
    .fetch_one(&state.db)
    .await
    .map_err(ApiError::internal)?;
    // An owner who sees everything keeps the short answer; one hidden project is enough for a list.
    if every && !hidden {
        return Ok(VisibleProjects(None));
    }
    Ok(VisibleProjects(Some(ids.unwrap_or_default())))
}

pub async fn ensure_run_access(
    state: &AppState,
    headers: &HeaderMap,
    run_id: Uuid,
) -> Result<AuthContext, ApiError> {
    let project_id: Option<Uuid> = sqlx::query_scalar("SELECT project_id FROM runs WHERE id = $1")
        .bind(run_id)
        .fetch_optional(&state.db)
        .await
        .map_err(ApiError::internal)?;

    let project_id = project_id.ok_or_else(|| ApiError::validation("Run not found"))?;

    ensure_project_access(state, headers, project_id).await
}

pub async fn ensure_task_access(
    state: &AppState,
    headers: &HeaderMap,
    task_id: Uuid,
) -> Result<AuthContext, ApiError> {
    let project_id: Option<Uuid> = sqlx::query_scalar(
        "SELECT r.project_id FROM tasks t JOIN runs r ON r.id = t.run_id WHERE t.id = $1",
    )
    .bind(task_id)
    .fetch_optional(&state.db)
    .await
    .map_err(ApiError::internal)?;

    let project_id = project_id.ok_or_else(|| ApiError::validation("Task not found"))?;

    ensure_project_access(state, headers, project_id).await
}

pub async fn ensure_workflow_access(
    state: &AppState,
    headers: &HeaderMap,
    workflow_id: Uuid,
) -> Result<AuthContext, ApiError> {
    let project_id: Option<Uuid> = sqlx::query_scalar(
        "SELECT r.project_id FROM workflow_executions w JOIN runs r ON r.id = w.run_id WHERE w.id = $1",
    )
    .bind(workflow_id)
    .fetch_optional(&state.db)
    .await
    .map_err(ApiError::internal)?;

    let project_id = project_id.ok_or_else(|| ApiError::validation("Workflow not found"))?;

    ensure_project_access(state, headers, project_id).await
}

pub async fn ensure_agent_access(
    state: &AppState,
    headers: &HeaderMap,
    agent_id: Uuid,
) -> Result<AuthContext, ApiError> {
    let context = require_auth(state, headers).await?;

    let agent =
        sqlx::query("SELECT organization_id, project_id FROM agent_registrations WHERE id = $1")
            .bind(agent_id)
            .fetch_optional(&state.db)
            .await
            .map_err(ApiError::internal)?;

    let Some(agent) = agent else {
        return Err(ApiError::validation("Agent not found"));
    };

    let organization_id: Uuid = agent
        .try_get("organization_id")
        .map_err(ApiError::internal)?;
    let project_id: Option<Uuid> = agent.try_get("project_id").map_err(ApiError::internal)?;

    if organization_id != context.organization.id {
        return Err(ApiError::validation("Agent not found"));
    }

    if let Some(project_id) = project_id {
        return ensure_project_access(state, headers, project_id).await;
    }

    Ok(context)
}

pub async fn ensure_decision_access(
    state: &AppState,
    headers: &HeaderMap,
    decision_id: Uuid,
) -> Result<AuthContext, ApiError> {
    let project_id: Option<Uuid> =
        sqlx::query_scalar("SELECT project_id FROM decisions WHERE id = $1")
            .bind(decision_id)
            .fetch_optional(&state.db)
            .await
            .map_err(ApiError::internal)?;

    let project_id = project_id.ok_or_else(|| ApiError::validation("Decision not found"))?;

    ensure_project_access(state, headers, project_id).await
}

pub async fn ensure_lesson_access(
    state: &AppState,
    headers: &HeaderMap,
    lesson_id: Uuid,
) -> Result<AuthContext, ApiError> {
    let project_id: Option<Uuid> =
        sqlx::query_scalar("SELECT project_id FROM lessons WHERE id = $1")
            .bind(lesson_id)
            .fetch_optional(&state.db)
            .await
            .map_err(ApiError::internal)?;

    let project_id = project_id.ok_or_else(|| ApiError::validation("Lesson not found"))?;

    ensure_project_access(state, headers, project_id).await
}
