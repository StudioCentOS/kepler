use axum::{
    extract::{Path, State},
    http::HeaderMap,
    routing::{get, post},
    Json, Router,
};
use uuid::Uuid;

use super::models::{
    validate_reviewer_model_separation, validate_roster, TeamVersion, TeamView, UpdateTeamPayload,
};
use crate::{api::guards, error::ApiError, state::AppState};

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/v1/projects/{project_id}/team",
            get(get_team).put(update_team),
        )
        .route(
            "/api/v1/projects/{project_id}/team/versions",
            get(list_team_versions),
        )
        .route("/api/v1/teams/propose", post(super::propose::propose_team))
}

#[utoipa::path(
    get,
    path = "/api/v1/projects/{project_id}/team",
    tag = "teams",
    params(("project_id" = Uuid, Path, description = "Project identifier")),
    responses(
        (status = 200, description = "Team, current version, roster and available agents", body = TeamView),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Forbidden", body = ApiError),
        (status = 404, description = "The project has no team", body = ApiError),
        (status = 422, description = "Project not found", body = ApiError)
    )
)]
pub async fn get_team(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(project_id): Path<Uuid>,
) -> Result<Json<TeamView>, ApiError> {
    guards::ensure_project_access(&state, &headers, project_id).await?;

    state
        .teams
        .view(project_id)
        .await
        .map_err(ApiError::internal)?
        .map(Json)
        .ok_or_else(|| ApiError::not_found("This project has no team."))
}

#[utoipa::path(
    put,
    path = "/api/v1/projects/{project_id}/team",
    tag = "teams",
    params(("project_id" = Uuid, Path, description = "Project identifier")),
    request_body = UpdateTeamPayload,
    responses(
        (status = 200, description = "New roster version written", body = TeamView),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Forbidden", body = ApiError),
        (status = 404, description = "The project has no team", body = ApiError),
        (status = 422, description = "Validation error", body = ApiError)
    )
)]
pub async fn update_team(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(project_id): Path<Uuid>,
    Json(payload): Json<UpdateTeamPayload>,
) -> Result<Json<TeamView>, ApiError> {
    let context = guards::ensure_project_access(&state, &headers, project_id).await?;

    if !context.role.can_create_project() {
        return Err(ApiError::forbidden("Viewers cannot change a project team"));
    }

    validate_roster(&payload.members).map_err(ApiError::validation)?;

    let team = state
        .teams
        .get_by_project(project_id)
        .await
        .map_err(ApiError::internal)?
        .ok_or_else(|| ApiError::not_found("This project has no team."))?;

    // Every member must be a registered, enabled agent in this organization.
    // Organization-wide agents can join any project team; a project-scoped agent can only
    // join the team for that same project.
    let mut roster_agents = Vec::with_capacity(payload.members.len());
    for member in &payload.members {
        guards::ensure_agent_access(&state, &headers, member.agent_id).await?;
        let agent = state
            .agents
            .get(member.agent_id)
            .await
            .map_err(ApiError::internal)?
            .ok_or_else(|| ApiError::validation("Team member agent not found."))?;
        if !agent.enabled {
            return Err(ApiError::validation(format!(
                "Agent {} is disabled and cannot be assigned to a team.",
                agent.name
            )));
        }
        if agent
            .project_id
            .is_some_and(|assigned_project_id| assigned_project_id != project_id)
        {
            return Err(ApiError::forbidden(format!(
                "Agent {} is assigned to another project.",
                agent.name
            )));
        }
        roster_agents.push(agent);
    }
    validate_reviewer_model_separation(&payload.members, &roster_agents)
        .map_err(ApiError::validation)?;

    state
        .teams
        .replace_roster(project_id, &payload.members, &payload.note, None)
        .await
        .map(Json)
        .map_err(|error| {
            tracing::warn!(%error, team = %team.id, "failed to write the roster version");
            ApiError::internal(error)
        })
}

#[utoipa::path(
    get,
    path = "/api/v1/projects/{project_id}/team/versions",
    tag = "teams",
    params(("project_id" = Uuid, Path, description = "Project identifier")),
    responses(
        (status = 200, description = "Versions, newest first", body = Vec<TeamVersion>),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Forbidden", body = ApiError),
        (status = 404, description = "The project has no team", body = ApiError),
        (status = 422, description = "Project not found", body = ApiError)
    )
)]
pub async fn list_team_versions(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(project_id): Path<Uuid>,
) -> Result<Json<Vec<TeamVersion>>, ApiError> {
    guards::ensure_project_access(&state, &headers, project_id).await?;

    let team = state
        .teams
        .get_by_project(project_id)
        .await
        .map_err(ApiError::internal)?
        .ok_or_else(|| ApiError::not_found("This project has no team."))?;

    let versions = state
        .teams
        .list_versions(team.id)
        .await
        .map_err(ApiError::internal)?;

    Ok(Json(versions))
}
