use axum::{
    extract::{Path, Query, State},
    http::HeaderMap,
    routing::{get, patch, post},
    Json, Router,
};
use serde::Serialize;
use utoipa::ToSchema;
use uuid::Uuid;

use super::models::{
    BrainSearchParams, BrainSearchResult, CreateDecisionPayload, CreateLessonPayload,
    CreateOrganizationBrainPayload, Decision, Lesson, LessonEffect, ListBrainParams,
    OrganizationBrainEntry, OrganizationBrainSearchParams, OrganizationBrainSearchResult,
    UpdateDecisionPayload, UpdateLessonPayload, UpdateOrganizationBrainPayload,
};
use crate::api::guards;
use crate::auth::Role;
use crate::error::ApiError;
use crate::state::AppState;

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/v1/projects/{project_id}/decisions",
            post(create_decision).get(list_decisions),
        )
        .route("/api/v1/decisions/{decision_id}", patch(update_decision))
        .route(
            "/api/v1/projects/{project_id}/lessons",
            post(create_lesson).get(list_lessons),
        )
        .route("/api/v1/lessons/{lesson_id}", patch(update_lesson))
        .route("/api/v1/lessons/{lesson_id}/effect", get(lesson_effect))
        .route(
            "/api/v1/projects/{project_id}/brain/search",
            get(search_brain),
        )
        .route("/api/v1/brain/capabilities", get(brain_capabilities))
        .route(
            "/api/v1/organizations/{organization_id}/brain/entries",
            post(create_organization_entry).get(list_organization_entries),
        )
        .route(
            "/api/v1/organizations/{organization_id}/brain/search",
            get(search_organization_brain),
        )
        .route(
            "/api/v1/organization-brain/{entry_id}",
            get(get_organization_entry)
                .patch(update_organization_entry)
                .delete(delete_organization_entry),
        )
        .merge(super::scoped_api::router())
        .merge(super::memory::router())
        .merge(super::recall::router())
        .merge(super::doctrine::router())
        .merge(super::memory_layers::router())
        .merge(super::stream::router())
        .merge(super::plans::router())
        .merge(super::phase9::router())
        .merge(super::verticals::router())
        .merge(super::repo_study::router())
        .merge(super::browser::router())
        .merge(super::notes::router())
        .merge(super::model_routes::router())
        .merge(super::governor::router())
}

async fn ensure_organization_access(
    state: &AppState,
    headers: &HeaderMap,
    organization_id: Uuid,
) -> Result<crate::auth::AuthContext, ApiError> {
    let context = guards::require_auth_context(state, headers).await?;

    if context.organization.id != organization_id {
        return Err(ApiError::validation("Organization not found"));
    }

    Ok(context)
}

async fn ensure_organization_entry_access(
    state: &AppState,
    headers: &HeaderMap,
    entry_id: Uuid,
) -> Result<crate::auth::AuthContext, ApiError> {
    let context = guards::require_auth_context(state, headers).await?;

    let organization_id: Option<Uuid> =
        sqlx::query_scalar("SELECT organization_id FROM organization_brain_entries WHERE id = $1")
            .bind(entry_id)
            .fetch_optional(&state.db)
            .await
            .map_err(ApiError::internal)?;

    match organization_id {
        Some(organization_id) if organization_id == context.organization.id => Ok(context),
        Some(_) => Err(ApiError::validation("Organization brain entry not found")),
        None => Err(ApiError::validation("Organization brain entry not found")),
    }
}

fn can_contribute(role: Role) -> bool {
    matches!(role, Role::Owner | Role::Admin | Role::Member)
}

fn can_manage(role: Role) -> bool {
    matches!(role, Role::Owner | Role::Admin)
}

#[utoipa::path(
    post,
    path = "/api/v1/projects/{project_id}/decisions",
    tag = "brain",
    params(("project_id" = Uuid, Path, description = "Project identifier")),
    request_body = CreateDecisionPayload,
    responses(
        (status = 200, description = "Decision created", body = Decision),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Forbidden", body = ApiError)
    )
)]
pub async fn create_decision(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(project_id): Path<Uuid>,
    Json(payload): Json<CreateDecisionPayload>,
) -> Result<Json<Decision>, ApiError> {
    guards::ensure_project_access(&state, &headers, project_id).await?;

    let decision = state
        .brain
        .create_decision(
            project_id,
            payload.title,
            payload.context,
            payload.decision,
            payload.consequences,
            payload.alternatives,
            payload.created_by,
        )
        .await
        .map_err(ApiError::from_brain_error)?;

    Ok(Json(decision))
}

#[utoipa::path(
    get,
    path = "/api/v1/projects/{project_id}/decisions",
    tag = "brain",
    params(
        ("project_id" = Uuid, Path, description = "Project identifier"),
        ListBrainParams
    ),
    responses(
        (status = 200, description = "Decisions retrieved", body = Vec<Decision>),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Forbidden", body = ApiError)
    )
)]
pub async fn list_decisions(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(project_id): Path<Uuid>,
    Query(params): Query<ListBrainParams>,
) -> Result<Json<Vec<Decision>>, ApiError> {
    guards::ensure_project_access(&state, &headers, project_id).await?;

    let decisions = state
        .brain
        .list_decisions(project_id, params.status)
        .await
        .map_err(ApiError::internal)?;

    Ok(Json(decisions))
}

#[utoipa::path(
    patch,
    path = "/api/v1/decisions/{decision_id}",
    tag = "brain",
    params(("decision_id" = Uuid, Path, description = "Decision identifier")),
    request_body = UpdateDecisionPayload,
    responses(
        (status = 200, description = "Decision updated", body = Decision),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Forbidden", body = ApiError),
        (status = 422, description = "Validation error", body = ApiError)
    )
)]
pub async fn update_decision(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(decision_id): Path<Uuid>,
    Json(payload): Json<UpdateDecisionPayload>,
) -> Result<Json<Decision>, ApiError> {
    guards::ensure_decision_access(&state, &headers, decision_id).await?;

    state
        .brain
        .update_decision_status(decision_id, payload.status)
        .await
        .map_err(ApiError::from_store_error)?
        .map(Json)
        .ok_or_else(|| ApiError::validation("Decision not found"))
}

#[utoipa::path(
    post,
    path = "/api/v1/projects/{project_id}/lessons",
    tag = "brain",
    params(("project_id" = Uuid, Path, description = "Project identifier")),
    request_body = CreateLessonPayload,
    responses(
        (status = 200, description = "Lesson created", body = Lesson),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Forbidden", body = ApiError)
    )
)]
pub async fn create_lesson(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(project_id): Path<Uuid>,
    Json(payload): Json<CreateLessonPayload>,
) -> Result<Json<Lesson>, ApiError> {
    guards::ensure_project_access(&state, &headers, project_id).await?;

    let lesson = state
        .brain
        .create_lesson(
            project_id,
            payload.statement,
            payload.evidence,
            payload.root_cause,
            payload.remediation,
            payload.regression_test,
        )
        .await
        .map_err(ApiError::from_brain_error)?;

    Ok(Json(lesson))
}

#[utoipa::path(
    get,
    path = "/api/v1/projects/{project_id}/lessons",
    tag = "brain",
    params(
        ("project_id" = Uuid, Path, description = "Project identifier"),
        ListBrainParams
    ),
    responses(
        (status = 200, description = "Lessons retrieved", body = Vec<Lesson>),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Forbidden", body = ApiError)
    )
)]
pub async fn list_lessons(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(project_id): Path<Uuid>,
    Query(params): Query<ListBrainParams>,
) -> Result<Json<Vec<Lesson>>, ApiError> {
    guards::ensure_project_access(&state, &headers, project_id).await?;

    let lessons = state
        .brain
        .list_lessons(project_id, params.status)
        .await
        .map_err(ApiError::internal)?;

    Ok(Json(lessons))
}

#[utoipa::path(
    patch,
    path = "/api/v1/lessons/{lesson_id}",
    tag = "brain",
    params(("lesson_id" = Uuid, Path, description = "Lesson identifier")),
    request_body = UpdateLessonPayload,
    responses(
        (status = 200, description = "Lesson updated", body = Lesson),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Forbidden", body = ApiError),
        (status = 422, description = "Validation error", body = ApiError)
    )
)]
pub async fn update_lesson(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(lesson_id): Path<Uuid>,
    Json(payload): Json<UpdateLessonPayload>,
) -> Result<Json<Lesson>, ApiError> {
    let context = guards::ensure_lesson_access(&state, &headers, lesson_id).await?;
    if !can_manage(context.role) || crate::api::auth::is_agent(&headers) {
        return Err(ApiError::forbidden(
            "Only an owner or an admin can verify or reject a lesson",
        ));
    }

    state
        .brain
        .update_lesson_status(
            lesson_id,
            payload.status,
            Some(context.user.id.to_string()),
            payload.check,
        )
        .await
        .map_err(ApiError::from_store_error)?
        .map(Json)
        .ok_or_else(|| ApiError::validation("Lesson not found"))
}

#[utoipa::path(
    get,
    path = "/api/v1/lessons/{lesson_id}/effect",
    tag = "brain",
    params(("lesson_id" = Uuid, Path, description = "Lesson identifier")),
    responses(
        (status = 200, description = "How often the rule recurs per review, before and after approval. A frequency, not proof", body = LessonEffect),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Forbidden", body = ApiError),
        (status = 422, description = "Lesson not found", body = ApiError)
    )
)]
pub async fn lesson_effect(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(lesson_id): Path<Uuid>,
) -> Result<Json<LessonEffect>, ApiError> {
    guards::ensure_lesson_access(&state, &headers, lesson_id).await?;

    state
        .brain
        .lesson_effect(lesson_id)
        .await
        .map_err(ApiError::internal)?
        .map(Json)
        .ok_or_else(|| ApiError::validation("Lesson not found"))
}

#[utoipa::path(
    get,
    path = "/api/v1/projects/{project_id}/brain/search",
    tag = "brain",
    params(
        ("project_id" = Uuid, Path, description = "Project identifier"),
        BrainSearchParams
    ),
    responses(
        (status = 200, description = "Brain search results", body = BrainSearchResult),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Forbidden", body = ApiError)
    )
)]
pub async fn search_brain(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(project_id): Path<Uuid>,
    Query(params): Query<BrainSearchParams>,
) -> Result<Json<BrainSearchResult>, ApiError> {
    let context = guards::ensure_project_access(&state, &headers, project_id).await?;

    let mut result = state
        .brain
        .search(project_id, params.q.clone())
        .await
        .map_err(ApiError::internal)?;

    // The decisions and lessons tables are not where notes are written: the scoped store is.
    let target = super::scoped::BrainScopeTarget {
        scope: "project".into(),
        owner_user_id: None,
        team_id: None,
        project_id: Some(project_id),
        agent_id: None,
    };
    if params.semantic.unwrap_or(false) {
        let query = params.q.clone().unwrap_or_default();
        if let Some(entries) = state
            .scoped_brain
            .semantic_search(context.organization.id, &target, &query, 100)
            .await
            .map_err(ApiError::internal)?
        {
            result.entries = entries;
            result.semantic_search = true;
            return Ok(Json(result));
        }
    }
    result.entries = state
        .scoped_brain
        .list(
            context.organization.id,
            &target,
            params.q,
            Some("active".into()),
        )
        .await
        .map_err(ApiError::internal)?;

    Ok(Json(result))
}

#[derive(Debug, Serialize, ToSchema)]
pub struct BrainCapabilities {
    /// True when the database has pgvector and the Brain embedding column.
    #[serde(rename = "semanticSearch")]
    pub semantic_search: bool,
    #[serde(rename = "embeddingDimensions")]
    pub embedding_dimensions: u32,
}

#[utoipa::path(
    get,
    path = "/api/v1/brain/capabilities",
    tag = "brain",
    responses(
        (status = 200, description = "Optional Brain features available on this database", body = BrainCapabilities),
        (status = 401, description = "Unauthorized", body = ApiError)
    )
)]
pub async fn brain_capabilities(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<BrainCapabilities>, ApiError> {
    guards::require_auth_context(&state, &headers).await?;
    let semantic_search = super::similarity::pgvector_available(&state.db)
        .await
        .map_err(ApiError::internal)?;
    Ok(Json(BrainCapabilities {
        semantic_search,
        embedding_dimensions: super::similarity::EMBEDDING_DIMENSIONS as u32,
    }))
}

#[utoipa::path(
    post,
    path = "/api/v1/organizations/{organization_id}/brain/entries",
    tag = "organization-brain",
    params(("organization_id" = Uuid, Path, description = "Organization identifier")),
    request_body = CreateOrganizationBrainPayload,
    responses(
        (status = 200, description = "Organization brain entry created", body = OrganizationBrainEntry),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Forbidden", body = ApiError),
        (status = 422, description = "Validation error", body = ApiError)
    )
)]
pub async fn create_organization_entry(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(organization_id): Path<Uuid>,
    Json(payload): Json<CreateOrganizationBrainPayload>,
) -> Result<Json<OrganizationBrainEntry>, ApiError> {
    let context = ensure_organization_access(&state, &headers, organization_id).await?;

    if !can_contribute(context.role) {
        return Err(ApiError::forbidden(
            "Viewer role cannot create organization brain entries",
        ));
    }

    if let Some(project_id) = payload.project_id {
        guards::ensure_project_access(&state, &headers, project_id).await?;
    }

    let entry = state
        .brain
        .create_organization_entry(
            organization_id,
            payload.project_id,
            payload.kind,
            payload.title,
            payload.content,
            payload.tags,
            payload.status,
            payload.supersedes_id,
            context.user.id,
        )
        .await
        .map_err(ApiError::from_store_error)?;

    Ok(Json(entry))
}

#[utoipa::path(
    get,
    path = "/api/v1/organizations/{organization_id}/brain/entries",
    tag = "organization-brain",
    params(
        ("organization_id" = Uuid, Path, description = "Organization identifier"),
        OrganizationBrainSearchParams
    ),
    responses(
        (status = 200, description = "Organization brain entries retrieved", body = Vec<OrganizationBrainEntry>),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Forbidden", body = ApiError)
    )
)]
pub async fn list_organization_entries(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(organization_id): Path<Uuid>,
    Query(params): Query<OrganizationBrainSearchParams>,
) -> Result<Json<Vec<OrganizationBrainEntry>>, ApiError> {
    ensure_organization_access(&state, &headers, organization_id).await?;
    if let Some(project_id) = params.project_id {
        guards::ensure_project_access(&state, &headers, project_id).await?;
    }

    let entries = state
        .brain
        .list_organization_entries(
            organization_id,
            params.kind,
            params.status,
            params.project_id,
        )
        .await
        .map_err(ApiError::internal)?;

    Ok(Json(entries))
}

#[utoipa::path(
    get,
    path = "/api/v1/organizations/{organization_id}/brain/search",
    tag = "organization-brain",
    params(
        ("organization_id" = Uuid, Path, description = "Organization identifier"),
        OrganizationBrainSearchParams
    ),
    responses(
        (status = 200, description = "Organization brain search results", body = OrganizationBrainSearchResult),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Forbidden", body = ApiError)
    )
)]
pub async fn search_organization_brain(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(organization_id): Path<Uuid>,
    Query(params): Query<OrganizationBrainSearchParams>,
) -> Result<Json<OrganizationBrainSearchResult>, ApiError> {
    ensure_organization_access(&state, &headers, organization_id).await?;
    if let Some(project_id) = params.project_id {
        guards::ensure_project_access(&state, &headers, project_id).await?;
    }

    let mut result = state
        .brain
        .search_organization_brain(
            organization_id,
            params.q.clone(),
            params.kind.clone(),
            params.status.clone(),
            params.project_id,
        )
        .await
        .map_err(ApiError::internal)?;
    result.scoped_entries = state
        .scoped_brain
        .search_organization(
            organization_id,
            params.q,
            params.kind,
            params.status,
            params.project_id,
        )
        .await
        .map_err(ApiError::internal)?;

    Ok(Json(result))
}

#[utoipa::path(
    get,
    path = "/api/v1/organization-brain/{entry_id}",
    tag = "organization-brain",
    params(("entry_id" = Uuid, Path, description = "Organization brain entry identifier")),
    responses(
        (status = 200, description = "Organization brain entry retrieved", body = OrganizationBrainEntry),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Forbidden", body = ApiError),
        (status = 422, description = "Entry not found", body = ApiError)
    )
)]
pub async fn get_organization_entry(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(entry_id): Path<Uuid>,
) -> Result<Json<OrganizationBrainEntry>, ApiError> {
    ensure_organization_entry_access(&state, &headers, entry_id).await?;

    state
        .brain
        .get_organization_entry(entry_id)
        .await
        .map_err(ApiError::internal)?
        .map(Json)
        .ok_or_else(|| ApiError::validation("Organization brain entry not found"))
}

#[utoipa::path(
    patch,
    path = "/api/v1/organization-brain/{entry_id}",
    tag = "organization-brain",
    params(("entry_id" = Uuid, Path, description = "Organization brain entry identifier")),
    request_body = UpdateOrganizationBrainPayload,
    responses(
        (status = 200, description = "Organization brain entry updated", body = OrganizationBrainEntry),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Forbidden", body = ApiError),
        (status = 422, description = "Validation error", body = ApiError)
    )
)]
pub async fn update_organization_entry(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(entry_id): Path<Uuid>,
    Json(payload): Json<UpdateOrganizationBrainPayload>,
) -> Result<Json<OrganizationBrainEntry>, ApiError> {
    let context = ensure_organization_entry_access(&state, &headers, entry_id).await?;

    if !can_contribute(context.role) {
        return Err(ApiError::forbidden(
            "Viewer role cannot update organization brain entries",
        ));
    }

    state
        .brain
        .update_organization_entry(
            entry_id,
            payload.title,
            payload.content,
            payload.tags,
            payload.status,
            payload.supersedes_id,
            context.user.id,
        )
        .await
        .map_err(ApiError::from_store_error)?
        .map(Json)
        .ok_or_else(|| ApiError::validation("Organization brain entry not found"))
}

#[utoipa::path(
    delete,
    path = "/api/v1/organization-brain/{entry_id}",
    tag = "organization-brain",
    params(("entry_id" = Uuid, Path, description = "Organization brain entry identifier")),
    responses(
        (status = 204, description = "Organization brain entry deleted"),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Forbidden", body = ApiError),
        (status = 422, description = "Entry not found", body = ApiError)
    )
)]
pub async fn delete_organization_entry(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(entry_id): Path<Uuid>,
) -> Result<axum::http::StatusCode, ApiError> {
    let context = ensure_organization_entry_access(&state, &headers, entry_id).await?;

    if !can_manage(context.role) {
        return Err(ApiError::forbidden(
            "Only owner or admin can delete organization brain entries",
        ));
    }

    let deleted = state
        .brain
        .delete_organization_entry(entry_id)
        .await
        .map_err(ApiError::internal)?;

    if deleted {
        Ok(axum::http::StatusCode::NO_CONTENT)
    } else {
        Err(ApiError::validation("Organization brain entry not found"))
    }
}
