use axum::{
    extract::{Path, State},
    http::HeaderMap,
    routing::{get, post},
    Json, Router,
};
use chrono::{DateTime, Utc};
use kepler_skills_engine::{
    adapt_skill_for_cli, builtin_catalog_seeds, parse_skill_markdown, select_contextual_skills,
    with_builtin_text, ReviewStatus, ScriptPolicy, SkillAdaptation, SkillPermissions,
    SkillProvenance, SkillRecord,
};
use serde::{Deserialize, Serialize};
use sqlx::{PgPool, Row};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{api::guards, error::ApiError, state::AppState};

pub mod worker;

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct SkillDto {
    pub id: Uuid,
    pub slug: String,
    pub name: String,
    pub description: String,
    pub version: String,
    pub content_sha256: String,
    pub compatible_clis: Vec<String>,
    pub review_status: String,
    pub enabled: bool,
    pub model_invocable: bool,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct ImportSkillPayload {
    pub markdown: String,
    pub author: String,
    pub license: String,
    pub source_repo: Option<String>,
    pub source_commit: Option<String>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct ReviewSkillPayload {
    pub approved: bool,
    pub enabled: bool,
    #[serde(default)]
    pub allow_scripts: bool,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct SelectSkillsPayload {
    pub task_query: String,
    pub target_cli: String,
    pub max_skills: Option<usize>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct AdaptedSkillDto {
    pub slug: String,
    pub name: String,
    pub adaptation: serde_json::Value,
}

#[derive(Clone)]
pub struct SkillsStore {
    pool: PgPool,
}

impl SkillsStore {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    pub async fn seed_defaults_if_empty(&self, organization_id: Uuid) -> anyhow::Result<()> {
        let count: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM skills_registry WHERE organization_id = $1")
                .bind(organization_id)
                .fetch_one(&self.pool)
                .await?;
        if count > 0 {
            return Ok(());
        }
        for seed in builtin_catalog_seeds() {
            let _ = self.upsert_skill(organization_id, &seed).await;
        }
        Ok(())
    }

    pub async fn upsert_skill(
        &self,
        organization_id: Uuid,
        skill: &SkillRecord,
    ) -> anyhow::Result<SkillDto> {
        let review_str = review_status_str(skill.review_status);
        sqlx::query(
            "INSERT INTO skills_registry (id, organization_id, slug, name, description, version, content_sha256, body, compatible_clis, provenance, permissions, review_status, enabled, created_at, model_invocable) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15) ON CONFLICT (organization_id, slug) DO UPDATE SET name = EXCLUDED.name, description = EXCLUDED.description, version = EXCLUDED.version, content_sha256 = EXCLUDED.content_sha256, body = EXCLUDED.body, compatible_clis = EXCLUDED.compatible_clis, model_invocable = EXCLUDED.model_invocable",
        )
        .bind(skill.id)
        .bind(organization_id)
        .bind(&skill.slug)
        .bind(&skill.name)
        .bind(&skill.description)
        .bind(&skill.version)
        .bind(&skill.content_sha256)
        .bind(&skill.body)
        .bind(serde_json::to_value(&skill.compatible_clis)?)
        .bind(serde_json::to_value(&skill.provenance)?)
        .bind(serde_json::to_value(&skill.permissions)?)
        .bind(review_str)
        .bind(skill.enabled)
        .bind(skill.created_at)
        .bind(skill.model_invocable)
        .execute(&self.pool)
        .await?;

        Ok(SkillDto {
            id: skill.id,
            slug: skill.slug.clone(),
            name: skill.name.clone(),
            description: skill.description.clone(),
            version: skill.version.clone(),
            content_sha256: skill.content_sha256.clone(),
            compatible_clis: skill.compatible_clis.clone(),
            review_status: review_str.into(),
            enabled: skill.enabled,
            model_invocable: skill.model_invocable,
            created_at: skill.created_at,
        })
    }

    pub async fn list_records(&self, organization_id: Uuid) -> anyhow::Result<Vec<SkillRecord>> {
        self.seed_defaults_if_empty(organization_id).await?;
        let rows = sqlx::query(
            "SELECT id, slug, name, description, version, content_sha256, body, compatible_clis, provenance, permissions, review_status, enabled, created_at, model_invocable FROM skills_registry WHERE organization_id = $1 ORDER BY slug ASC",
        )
        .bind(organization_id)
        .fetch_all(&self.pool)
        .await?;

        rows.iter()
            .map(|row| record_from_row(row).map(with_builtin_text))
            .collect()
    }

    /// One registry row by slug, without seeding the builtin catalog
    /// (the marketplace install path needs the existence check alone).
    pub async fn find_by_slug(
        &self,
        organization_id: Uuid,
        slug: &str,
    ) -> anyhow::Result<Option<SkillRecord>> {
        let row = sqlx::query(
            "SELECT id, slug, name, description, version, content_sha256, body, compatible_clis, provenance, permissions, review_status, enabled, created_at, model_invocable FROM skills_registry WHERE organization_id = $1 AND slug = $2",
        )
        .bind(organization_id)
        .bind(slug)
        .fetch_optional(&self.pool)
        .await?;
        row.as_ref().map(record_from_row).transpose()
    }

    pub async fn review_skill(
        &self,
        organization_id: Uuid,
        skill_id: Uuid,
        approved: bool,
        enabled: bool,
        allow_scripts: bool,
    ) -> anyhow::Result<bool> {
        let status = if approved { "reviewed" } else { "rejected" };
        let perms = SkillPermissions {
            script_policy: if approved && allow_scripts {
                ScriptPolicy::Sandboxed
            } else {
                ScriptPolicy::Blocked
            },
            ..SkillPermissions::default()
        };
        let affected = sqlx::query(
            "UPDATE skills_registry SET review_status = $3, enabled = $4, permissions = $5 WHERE id = $1 AND organization_id = $2",
        )
        .bind(skill_id)
        .bind(organization_id)
        .bind(status)
        .bind(approved && enabled)
        .bind(serde_json::to_value(&perms)?)
        .execute(&self.pool)
        .await?
        .rows_affected();
        Ok(affected > 0)
    }
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/skills", get(list_skills))
        .route("/api/v1/skills/import", post(import_skill))
        .route("/api/v1/skills/{skill_id}/review", post(review_skill))
        .route("/api/v1/skills/select", post(select_skills))
}

#[utoipa::path(
    get,
    path = "/api/v1/skills",
    tag = "skills",
    responses(
        (status = 200, description = "Skills in organization registry", body = Vec<SkillDto>),
        (status = 401, description = "Unauthorized", body = ApiError)
    )
)]
pub async fn list_skills(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Vec<SkillDto>>, ApiError> {
    let context = guards::require_auth_context(&state, &headers).await?;
    let records = state
        .skills
        .list_records(context.organization.id)
        .await
        .map_err(ApiError::internal)?;
    Ok(Json(records.into_iter().map(to_dto).collect()))
}

#[utoipa::path(
    post,
    path = "/api/v1/skills/import",
    tag = "skills",
    request_body = ImportSkillPayload,
    responses(
        (status = 200, description = "Skill imported as unreviewed", body = SkillDto),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Forbidden", body = ApiError),
        (status = 422, description = "Validation error", body = ApiError)
    )
)]
pub async fn import_skill(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<ImportSkillPayload>,
) -> Result<Json<SkillDto>, ApiError> {
    let context = guards::require_auth_context(&state, &headers).await?;
    if !context.role.can_create_project() {
        return Err(ApiError::forbidden("Viewers cannot import skills"));
    }
    let skill = parse_skill_markdown(
        &payload.markdown,
        SkillProvenance {
            author: payload.author,
            license: payload.license,
            source_repo: payload.source_repo,
            source_commit: payload.source_commit,
        },
    )
    .map_err(|err| ApiError::validation(err.to_string()))?;

    let dto = state
        .skills
        .upsert_skill(context.organization.id, &skill)
        .await
        .map_err(ApiError::internal)?;
    Ok(Json(dto))
}

#[utoipa::path(
    post,
    path = "/api/v1/skills/{skill_id}/review",
    tag = "skills",
    params(("skill_id" = Uuid, Path, description = "Skill identifier")),
    request_body = ReviewSkillPayload,
    responses(
        (status = 204, description = "Skill review updated"),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Forbidden", body = ApiError),
        (status = 422, description = "Skill not found", body = ApiError)
    )
)]
pub async fn review_skill(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(skill_id): Path<Uuid>,
    Json(payload): Json<ReviewSkillPayload>,
) -> Result<axum::http::StatusCode, ApiError> {
    let context = guards::require_auth_context(&state, &headers).await?;
    if !context.role.can_manage_members() {
        return Err(ApiError::forbidden(
            "Only admins or owners can review skills",
        ));
    }
    let updated = state
        .skills
        .review_skill(
            context.organization.id,
            skill_id,
            payload.approved,
            payload.enabled,
            payload.allow_scripts,
        )
        .await
        .map_err(ApiError::internal)?;

    if updated {
        Ok(axum::http::StatusCode::NO_CONTENT)
    } else {
        Err(ApiError::validation("Skill not found"))
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/skills/select",
    tag = "skills",
    request_body = SelectSkillsPayload,
    responses(
        (status = 200, description = "Contextually selected and adapted skills", body = Vec<AdaptedSkillDto>),
        (status = 401, description = "Unauthorized", body = ApiError)
    )
)]
pub async fn select_skills(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<SelectSkillsPayload>,
) -> Result<Json<Vec<AdaptedSkillDto>>, ApiError> {
    let context = guards::require_auth_context(&state, &headers).await?;
    let records = state
        .skills
        .list_records(context.organization.id)
        .await
        .map_err(ApiError::internal)?;

    let selected = select_contextual_skills(
        &records,
        &payload.task_query,
        &payload.target_cli,
        payload.max_skills.unwrap_or(4),
    );
    let out = selected
        .into_iter()
        .map(|s| {
            let adaptation: SkillAdaptation = adapt_skill_for_cli(s, &payload.target_cli);
            AdaptedSkillDto {
                slug: s.slug.clone(),
                name: s.name.clone(),
                adaptation: serde_json::to_value(&adaptation).unwrap_or_default(),
            }
        })
        .collect();
    Ok(Json(out))
}

fn record_from_row(row: &sqlx::postgres::PgRow) -> anyhow::Result<SkillRecord> {
    let review_str: String = row.try_get(10)?;
    let provenance: SkillProvenance = serde_json::from_value(row.try_get(8)?)?;
    let permissions: SkillPermissions = serde_json::from_value(row.try_get(9)?)?;
    Ok(SkillRecord {
        id: row.try_get(0)?,
        slug: row.try_get(1)?,
        name: row.try_get(2)?,
        description: row.try_get(3)?,
        version: row.try_get(4)?,
        content_sha256: row.try_get(5)?,
        body: row.try_get(6)?,
        compatible_clis: serde_json::from_value(row.try_get(7)?)?,
        provenance,
        permissions,
        review_status: parse_review_status(&review_str),
        enabled: row.try_get(11)?,
        model_invocable: row.try_get(13)?,
        created_at: row.try_get(12)?,
    })
}

fn to_dto(s: SkillRecord) -> SkillDto {
    SkillDto {
        id: s.id,
        slug: s.slug,
        name: s.name,
        description: s.description,
        version: s.version,
        content_sha256: s.content_sha256,
        compatible_clis: s.compatible_clis,
        review_status: review_status_str(s.review_status).into(),
        enabled: s.enabled,
        model_invocable: s.model_invocable,
        created_at: s.created_at,
    }
}

fn review_status_str(status: ReviewStatus) -> &'static str {
    match status {
        ReviewStatus::Unreviewed => "unreviewed",
        ReviewStatus::Reviewed => "reviewed",
        ReviewStatus::Rejected => "rejected",
    }
}

fn parse_review_status(s: &str) -> ReviewStatus {
    match s {
        "reviewed" => ReviewStatus::Reviewed,
        "rejected" => ReviewStatus::Rejected,
        _ => ReviewStatus::Unreviewed,
    }
}
