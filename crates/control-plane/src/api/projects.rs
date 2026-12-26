use axum::{
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{
    api::{
        auth::{node_error, require_auth, OkResponse},
        guards,
    },
    domain::{CreateProjectRequest, Project, ProjectRecord},
    error::ApiError,
    state::AppState,
};

#[derive(Debug, Serialize, ToSchema)]
pub struct ProjectListResponse {
    pub items: Vec<Project>,
    /// The same projects in the shape the Command Center renders.
    pub projects: Vec<ProjectRecord>,
}

#[utoipa::path(
    get,
    path = "/api/v1/projects",
    tag = "projects",
    responses(
        (status = 200, description = "Projects retrieved", body = ProjectListResponse),
        (status = 401, description = "Unauthorized", body = ApiError)
    )
)]
pub async fn list_projects(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<ProjectListResponse>, ApiError> {
    let context = require_auth(&state, &headers).await?;
    let visible = crate::api::guards::visible_projects(&state, &context).await?;
    let mut projects = state
        .list_projects(context.organization.id)
        .await
        .map_err(ApiError::internal)?;
    let mut records = state
        .list_project_records(context.organization.id)
        .await
        .map_err(ApiError::internal)?;

    projects.retain(|project| visible.sees(Some(project.id)));
    records.retain(|project| visible.sees(Some(project.id)));

    Ok(Json(ProjectListResponse {
        items: projects,
        projects: records,
    }))
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct CreateProjectPayload {
    pub name: String,
    #[serde(default)]
    pub key: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub environment: Option<String>,
    #[serde(default, rename = "memberIds")]
    pub member_ids: Vec<Uuid>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct CreateProjectResponse {
    pub project: ProjectRecord,
    #[serde(flatten)]
    pub flat: Project,
}

/// The short handle, derived exactly as Node derives it: the requested key cleaned to
/// uppercase alphanumerics (first 12 chars), else the name's first four, else `PRJ`.
fn derive_project_key(raw_key: Option<&str>, name: &str) -> String {
    fn clean(text: &str) -> String {
        text.chars()
            .filter(|ch| ch.is_ascii_alphanumeric())
            .map(|ch| ch.to_ascii_uppercase())
            .collect()
    }
    if let Some(raw) = raw_key {
        let truncated: String = raw.chars().take(12).collect();
        let cleaned = clean(&truncated);
        if !cleaned.is_empty() {
            return cleaned;
        }
    }
    let from_name: String = name.chars().take(4).collect();
    let cleaned = clean(&from_name);
    if cleaned.is_empty() {
        "PRJ".to_string()
    } else {
        cleaned
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/projects",
    tag = "projects",
    request_body = CreateProjectPayload,
    responses(
        (status = 201, description = "Project created", body = CreateProjectResponse),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Forbidden", body = ApiError),
        (status = 422, description = "Validation error", body = ApiError)
    )
)]
pub async fn create_project(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<CreateProjectPayload>,
) -> Result<(StatusCode, Json<CreateProjectResponse>), ApiError> {
    let context = require_auth(&state, &headers).await?;

    if !context.role.can_create_project() {
        return Err(ApiError::forbidden("Viewer cannot create projects"));
    }

    let name = payload.name.trim().to_string();
    if name.len() < 2 {
        return Err(ApiError::validation(
            "Project name must be at least 2 characters",
        ));
    }

    let environment = match payload.environment.as_deref() {
        Some("staging" | "development") => payload.environment.clone(),
        _ => Some("production".to_string()),
    };
    let request = CreateProjectRequest {
        key: Some(derive_project_key(payload.key.as_deref(), &name)),
        name,
        description: payload.description,
        environment,
        member_ids: payload.member_ids,
    };
    let project = state
        .create_project(request, context.organization.id, Some(context.user.id))
        .await
        .map_err(ApiError::internal)?;
    let record = state
        .get_project_record(project.id)
        .await
        .map_err(ApiError::internal)?
        .ok_or_else(|| ApiError::internal("created project vanished"))?;

    Ok((
        StatusCode::CREATED,
        Json(CreateProjectResponse {
            project: record,
            flat: project,
        }),
    ))
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct UpdateProjectPayload {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub environment: Option<String>,
    /// The branch where accepted work is saved and pushed; empty goes back to `dev`.
    #[serde(default, rename = "workBranch")]
    pub work_branch: Option<String>,
    /// Where checks that compile Rust run, as `ssh` names it; empty is this computer.
    #[serde(default, rename = "buildHost")]
    pub build_host: Option<String>,
    /// Where the project lives. A new home replaces the old one whole.
    #[serde(default)]
    pub home: Option<ProjectHome>,
    /// Only its owner sees it, and no agent does.
    #[serde(default)]
    pub private: Option<bool>,
}

/// A folder on a machine the terminals are joined to.
#[derive(Debug, Deserialize, ToSchema)]
pub struct ProjectHome {
    /// As the program of the terminals names it; empty is this computer.
    #[serde(default)]
    pub machine: String,
    /// Written from the root; empty forgets the home.
    #[serde(default)]
    pub folder: String,
}

impl ProjectHome {
    /// Why it cannot be a home. Both words reach the program of the terminals, so neither may look like an option.
    fn refusal(&self) -> Option<&'static str> {
        let plain = |letter: char| letter.is_ascii_alphanumeric() || "-_.".contains(letter);
        if self.machine.len() > 64
            || self.machine.starts_with('-')
            || !self.machine.chars().all(plain)
        {
            return Some("Choose one of the machines the terminals are joined to.");
        }
        let folder = &self.folder;
        if folder.is_empty() {
            return (!self.machine.is_empty()).then_some("Write the folder of the project too.");
        }
        let steps_back = folder.split('/').any(|part| part == "..");
        let odd = folder.len() > 400 || folder.contains(char::is_control);
        (!folder.starts_with('/') || steps_back || odd)
            .then_some("Write the whole path of the folder, from the root.")
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct UpdateProjectResponse {
    pub project: ProjectRecord,
}

fn require_project_writer(role: crate::auth::Role) -> Result<(), Response> {
    if role.can_create_project() {
        Ok(())
    } else {
        Err(node_error(
            StatusCode::FORBIDDEN,
            "Insufficient role permissions (projects:write required)",
        ))
    }
}

#[utoipa::path(
    patch,
    path = "/api/v1/projects/{project_id}",
    tag = "projects",
    params(("project_id" = Uuid, Path, description = "Project identifier")),
    request_body = UpdateProjectPayload,
    responses(
        (status = 200, description = "Project updated", body = UpdateProjectResponse),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Insufficient permissions", body = crate::api::auth::NodeErrorBody),
        (status = 422, description = "Validation error or project not found", body = ApiError)
    )
)]
pub async fn update_project(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(project_id): Path<Uuid>,
    Json(payload): Json<UpdateProjectPayload>,
) -> Response {
    let context = match guards::ensure_project_access(&state, &headers, project_id).await {
        Ok(context) => context,
        Err(error) => return error.into_response(),
    };
    if let Err(response) = require_project_writer(context.role) {
        return response;
    }
    let name = match payload.name {
        Some(raw) => {
            let trimmed = raw.trim();
            if trimmed.len() < 2 {
                return ApiError::validation("Project name must be at least 2 characters")
                    .into_response();
            }
            Some(trimmed.to_string())
        }
        None => None,
    };
    let status = match payload.status {
        Some(status) if matches!(status.as_str(), "active" | "paused" | "archived") => Some(status),
        Some(status) => {
            return ApiError::validation(format!(
                "Unknown project status \"{status}\": use active, paused or archived"
            ))
            .into_response();
        }
        None => None,
    };
    let environment = match payload.environment {
        Some(environment)
            if matches!(
                environment.as_str(),
                "production" | "staging" | "development"
            ) =>
        {
            Some(environment)
        }
        Some(environment) => {
            return ApiError::validation(format!(
                "Unknown project environment \"{environment}\": use production, staging or development"
            ))
            .into_response();
        }
        None => None,
    };
    let work_branch = payload.work_branch.map(|name| name.trim().to_string());
    if let Some(name) = work_branch.as_deref() {
        // Where the work goes is a choice of a person.
        if crate::api::auth::is_agent(&headers) {
            return node_error(
                StatusCode::FORBIDDEN,
                "Only a person chooses the working branch of a project.",
            );
        }
        let refusal = crate::work_branch::refusal(name).filter(|_| !name.is_empty());
        if let Some(reason) = refusal {
            return ApiError::validation(reason).into_response();
        }
    }
    let build_host = payload.build_host.map(|name| name.trim().to_string());
    if let Some(name) = build_host.as_deref() {
        // Checks are written by models and run there: a person says which machine that is.
        if crate::api::auth::is_agent(&headers) {
            return node_error(
                StatusCode::FORBIDDEN,
                "Only a person chooses where a project is compiled.",
            );
        }
        if !name.is_empty() && !kepler_swarm_engine::is_destination(name) {
            return ApiError::validation(
                "Write the machine as user@host, with a user made only for builds and never root.",
            )
            .into_response();
        }
    }
    let home = payload.home.map(|home| ProjectHome {
        machine: home.machine.trim().to_string(),
        folder: home.folder.trim().to_string(),
    });
    if let Some(home) = home.as_ref() {
        // An agent starts there with the rights of its owner: a person says where.
        if crate::api::auth::is_agent(&headers) {
            return node_error(
                StatusCode::FORBIDDEN,
                "Only a person chooses where a project lives.",
            );
        }
        if let Some(why) = home.refusal() {
            return ApiError::validation(why).into_response();
        }
    }
    if payload.private.is_some() {
        if crate::api::auth::is_agent(&headers) {
            return node_error(
                StatusCode::FORBIDDEN,
                "Only a person makes a project private.",
            );
        }
        match state.get_project_record(project_id).await {
            Ok(Some(project)) if project.owner_id == Some(context.user.id) => {}
            Ok(_) => {
                return node_error(
                    StatusCode::FORBIDDEN,
                    "Only the owner of a project makes it private.",
                )
            }
            Err(error) => return ApiError::internal(error).into_response(),
        }
    }
    match state
        .update_project_record(
            project_id,
            name.as_deref(),
            payload.description.as_deref(),
            status.as_deref(),
            environment.as_deref(),
            work_branch.as_deref(),
            build_host.as_deref(),
            home.as_ref()
                .map(|home| (home.machine.as_str(), home.folder.as_str())),
            payload.private,
        )
        .await
    {
        Ok(project) => Json(UpdateProjectResponse { project }).into_response(),
        Err(error) => ApiError::internal(error).into_response(),
    }
}

#[utoipa::path(
    delete,
    path = "/api/v1/projects/{project_id}",
    tag = "projects",
    params(("project_id" = Uuid, Path, description = "Project identifier")),
    responses(
        (status = 200, description = "Project deleted", body = OkResponse),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Insufficient permissions", body = crate::api::auth::NodeErrorBody),
        (status = 422, description = "Project not found", body = ApiError)
    )
)]
pub async fn delete_project(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(project_id): Path<Uuid>,
) -> Response {
    let context = match guards::ensure_project_access(&state, &headers, project_id).await {
        Ok(context) => context,
        Err(error) => return error.into_response(),
    };
    if let Err(response) = require_project_writer(context.role) {
        return response;
    }
    match state.delete_project(project_id).await {
        Ok(_) => Json(OkResponse { ok: true }).into_response(),
        Err(error) => ApiError::internal(error).into_response(),
    }
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct AddMemberPayload {
    #[serde(rename = "userId")]
    pub user_id: String,
}

#[utoipa::path(
    post,
    path = "/api/v1/projects/{project_id}/members",
    tag = "projects",
    params(("project_id" = Uuid, Path, description = "Project identifier")),
    request_body = AddMemberPayload,
    responses(
        (status = 200, description = "Member added", body = UpdateProjectResponse),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Insufficient permissions", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "User not found", body = crate::api::auth::NodeErrorBody),
        (status = 422, description = "Project not found", body = ApiError)
    )
)]
pub async fn add_project_member(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(project_id): Path<Uuid>,
    Json(payload): Json<AddMemberPayload>,
) -> Response {
    let context = match guards::ensure_project_access(&state, &headers, project_id).await {
        Ok(context) => context,
        Err(error) => return error.into_response(),
    };
    if let Err(response) = require_project_writer(context.role) {
        return response;
    }
    let Ok(target_user_id) = payload.user_id.parse::<Uuid>() else {
        return node_error(StatusCode::NOT_FOUND, "User not found");
    };
    let known: Option<Uuid> = match sqlx::query_scalar(
        "SELECT user_id FROM memberships WHERE organization_id = $1 AND user_id = $2",
    )
    .bind(context.organization.id)
    .bind(target_user_id)
    .fetch_optional(&state.db)
    .await
    {
        Ok(known) => known,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    if known.is_none() {
        return node_error(StatusCode::NOT_FOUND, "User not found");
    }
    match state.add_project_member(project_id, target_user_id).await {
        Ok(project) => Json(UpdateProjectResponse { project }).into_response(),
        Err(error) => ApiError::internal(error).into_response(),
    }
}

#[utoipa::path(
    delete,
    path = "/api/v1/projects/{project_id}/members/{user_id}",
    tag = "projects",
    params(
        ("project_id" = Uuid, Path, description = "Project identifier"),
        ("user_id" = Uuid, Path, description = "User identifier")
    ),
    responses(
        (status = 200, description = "Member removed", body = UpdateProjectResponse),
        (status = 400, description = "Cannot remove the project owner", body = crate::api::auth::NodeErrorBody),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Insufficient permissions", body = crate::api::auth::NodeErrorBody),
        (status = 422, description = "Project not found", body = ApiError)
    )
)]
pub async fn remove_project_member(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((project_id, user_id)): Path<(Uuid, Uuid)>,
) -> Response {
    let context = match guards::ensure_project_access(&state, &headers, project_id).await {
        Ok(context) => context,
        Err(error) => return error.into_response(),
    };
    if let Err(response) = require_project_writer(context.role) {
        return response;
    }
    let record = match state.get_project_record(project_id).await {
        Ok(Some(record)) => record,
        Ok(None) => return ApiError::validation("Project not found").into_response(),
        Err(error) => return ApiError::internal(error).into_response(),
    };
    if record.owner_id == Some(user_id) {
        return node_error(StatusCode::BAD_REQUEST, "Cannot remove the project owner");
    }
    match state.remove_project_member(project_id, user_id).await {
        Ok(project) => Json(UpdateProjectResponse { project }).into_response(),
        Err(error) => ApiError::internal(error).into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::derive_project_key;

    #[test]
    fn project_keys_follow_the_node_derivation() {
        assert_eq!(derive_project_key(Some("alp"), "Alpha"), "ALP");
        assert_eq!(derive_project_key(Some("a-b_c!"), "Alpha"), "ABC");
        assert_eq!(derive_project_key(Some(""), "Beta"), "BETA");
        assert_eq!(derive_project_key(None, "Gamma"), "GAMM");
        assert_eq!(derive_project_key(None, "!!!"), "PRJ");
        assert_eq!(
            derive_project_key(Some("longer-than-twelve"), "Alpha"),
            "LONGERTHAN"
        );
    }
}
