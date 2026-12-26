use axum::{
    extract::{Path, State},
    http::HeaderMap,
    routing::{get, post},
    Json, Router,
};
use chrono::{DateTime, Utc};
use kepler_creative_engine::{create_design_brief, record_visual_qa, VisualQaReport};
use serde::{Deserialize, Serialize};
use sqlx::Row;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{api::guards, error::ApiError, state::AppState};

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct CreativeBriefDto {
    pub id: Uuid,
    pub organization_id: Uuid,
    pub project_id: Option<Uuid>,
    pub title: String,
    pub art_direction: String,
    pub target_routes: Vec<String>,
    pub stage: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct CreateBriefPayload {
    pub project_id: Option<Uuid>,
    pub title: String,
    pub art_direction: String,
    #[serde(default)]
    pub target_routes: Vec<String>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct RecordQaPayload {
    pub desktop_overflow: bool,
    pub mobile_overflow: bool,
    pub console_errors: usize,
    pub http_errors: usize,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct VisualQaResultDto {
    pub brief_id: Uuid,
    pub passed: bool,
    pub stage: String,
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/v1/creative/briefs",
            get(list_briefs).post(create_brief),
        )
        .route(
            "/api/v1/creative/briefs/{brief_id}/qa",
            post(record_brief_qa),
        )
        .route(
            "/api/v1/creative/briefs/{brief_id}/approve",
            post(approve_brief),
        )
}

#[utoipa::path(
    get,
    path = "/api/v1/creative/briefs",
    tag = "creative",
    responses(
        (status = 200, description = "Creative briefs", body = Vec<CreativeBriefDto>),
        (status = 401, description = "Unauthorized", body = ApiError)
    )
)]
pub async fn list_briefs(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Vec<CreativeBriefDto>>, ApiError> {
    let context = guards::require_auth_context(&state, &headers).await?;
    let visible = crate::api::guards::visible_projects(&state, &context).await?;
    let rows = sqlx::query(
        "SELECT id, organization_id, project_id, title, art_direction, target_routes, stage, created_at FROM creative_briefs WHERE organization_id = $1 AND ($2::uuid[] IS NULL OR project_id IS NULL OR project_id = ANY($2)) ORDER BY created_at DESC LIMIT 50",
    )
    .bind(context.organization.id)
    .bind(visible.ids())
    .fetch_all(&state.db)
    .await
    .map_err(ApiError::internal)?;

    let out = rows
        .into_iter()
        .map(|r| {
            Ok(CreativeBriefDto {
                id: r.try_get(0)?,
                organization_id: r.try_get(1)?,
                project_id: r.try_get(2)?,
                title: r.try_get(3)?,
                art_direction: r.try_get(4)?,
                target_routes: serde_json::from_value(r.try_get(5)?)?,
                stage: r.try_get(6)?,
                created_at: r.try_get(7)?,
            })
        })
        .collect::<anyhow::Result<Vec<_>>>()
        .map_err(ApiError::internal)?;

    Ok(Json(out))
}

#[utoipa::path(
    post,
    path = "/api/v1/creative/briefs",
    tag = "creative",
    request_body = CreateBriefPayload,
    responses(
        (status = 200, description = "Creative brief created", body = CreativeBriefDto),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Forbidden", body = ApiError),
        (status = 422, description = "Validation error", body = ApiError)
    )
)]
pub async fn create_brief(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<CreateBriefPayload>,
) -> Result<Json<CreativeBriefDto>, ApiError> {
    let context = guards::require_auth_context(&state, &headers).await?;
    if let Some(project_id) = payload.project_id {
        guards::ensure_project_access(&state, &headers, project_id).await?;
    }
    if !context.role.can_create_project() {
        return Err(ApiError::forbidden("Viewers cannot create creative briefs"));
    }

    let brief = create_design_brief(payload.title, payload.art_direction, payload.target_routes)
        .map_err(|err| ApiError::validation(err.to_string()))?;

    sqlx::query(
        "INSERT INTO creative_briefs (id, organization_id, project_id, title, art_direction, target_routes, stage, created_at) VALUES ($1, $2, $3, $4, $5, $6, 'brief', $7)",
    )
    .bind(brief.id)
    .bind(context.organization.id)
    .bind(payload.project_id)
    .bind(&brief.title)
    .bind(&brief.art_direction)
    .bind(serde_json::to_value(&brief.target_routes).unwrap_or_default())
    .bind(brief.created_at)
    .execute(&state.db)
    .await
    .map_err(ApiError::internal)?;

    Ok(Json(CreativeBriefDto {
        id: brief.id,
        organization_id: context.organization.id,
        project_id: payload.project_id,
        title: brief.title,
        art_direction: brief.art_direction,
        target_routes: brief.target_routes,
        stage: "brief".into(),
        created_at: brief.created_at,
    }))
}

#[utoipa::path(
    post,
    path = "/api/v1/creative/briefs/{brief_id}/qa",
    tag = "creative",
    params(("brief_id" = Uuid, Path, description = "Creative brief identifier")),
    request_body = RecordQaPayload,
    responses(
        (status = 200, description = "Visual QA recorded", body = VisualQaResultDto),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Forbidden", body = ApiError),
        (status = 422, description = "Brief not found", body = ApiError)
    )
)]
pub async fn record_brief_qa(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(brief_id): Path<Uuid>,
    Json(payload): Json<RecordQaPayload>,
) -> Result<Json<VisualQaResultDto>, ApiError> {
    let context = guards::require_auth_context(&state, &headers).await?;
    if !context.role.can_create_project() {
        return Err(ApiError::forbidden("Viewers cannot record visual QA"));
    }

    let report: VisualQaReport = record_visual_qa(
        brief_id,
        payload.desktop_overflow,
        payload.mobile_overflow,
        payload.console_errors,
        payload.http_errors,
    );
    let next_stage = if report.passed { "output" } else { "brief" };

    let visible = crate::api::guards::visible_projects(&state, &context).await?;
    let affected = sqlx::query(
        "UPDATE creative_briefs SET qa_report = $3, stage = $4 WHERE id = $1 AND organization_id = $2 AND ($5::uuid[] IS NULL OR project_id IS NULL OR project_id = ANY($5))",
    )
    .bind(brief_id)
    .bind(context.organization.id)
    .bind(serde_json::to_value(&report).unwrap_or_default())
    .bind(next_stage)
    .bind(visible.ids())
    .execute(&state.db)
    .await
    .map_err(ApiError::internal)?
    .rows_affected();

    if affected == 0 {
        return Err(ApiError::validation("Creative brief not found"));
    }

    Ok(Json(VisualQaResultDto {
        brief_id,
        passed: report.passed,
        stage: next_stage.into(),
    }))
}

#[utoipa::path(
    post,
    path = "/api/v1/creative/briefs/{brief_id}/approve",
    tag = "creative",
    params(("brief_id" = Uuid, Path, description = "Creative brief identifier")),
    responses(
        (status = 200, description = "Creative brief approved", body = VisualQaResultDto),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Forbidden", body = ApiError),
        (status = 422, description = "QA missing or failed", body = ApiError)
    )
)]
pub async fn approve_brief(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(brief_id): Path<Uuid>,
) -> Result<Json<VisualQaResultDto>, ApiError> {
    let context = guards::require_auth_context(&state, &headers).await?;
    if !context.role.can_manage_members() {
        return Err(ApiError::forbidden(
            "Only admins or owners can approve creative briefs",
        ));
    }

    let qa_val: Option<Option<serde_json::Value>> = sqlx::query_scalar(
        "SELECT qa_report FROM creative_briefs WHERE id = $1 AND organization_id = $2",
    )
    .bind(brief_id)
    .bind(context.organization.id)
    .fetch_optional(&state.db)
    .await
    .map_err(ApiError::internal)?;

    let Some(maybe_qa) = qa_val else {
        return Err(ApiError::validation("Creative brief not found"));
    };
    let passed = maybe_qa
        .as_ref()
        .and_then(|v| v.get("passed"))
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    if !passed {
        return Err(ApiError::validation(
            "Cannot approve creative brief without passing Visual QA",
        ));
    }

    sqlx::query(
        "UPDATE creative_briefs SET stage = 'approved' WHERE id = $1 AND organization_id = $2",
    )
    .bind(brief_id)
    .bind(context.organization.id)
    .execute(&state.db)
    .await
    .map_err(ApiError::internal)?;

    Ok(Json(VisualQaResultDto {
        brief_id,
        passed: true,
        stage: "approved".into(),
    }))
}
