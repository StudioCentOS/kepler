//! Knowledge documents (R5.1): markdown runbooks and ADRs with category, source of truth
//! and linked tasks, in the exact shapes the Command Center renders.

use axum::{
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::get,
    Json, Router,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{
    api::{auth::node_error, guards},
    error::ApiError,
    state::AppState,
};

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/v1/documents",
            get(list_documents).post(create_document),
        )
        .route(
            "/api/v1/documents/{document_id}",
            axum::routing::patch(patch_document).delete(delete_document),
        )
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct KnowledgeDocumentRecord {
    pub id: Uuid,
    pub title: String,
    pub category: String,
    #[serde(rename = "sourceOfTruth")]
    pub source_of_truth: String,
    #[serde(rename = "sourceUrl", skip_serializing_if = "Option::is_none")]
    pub source_url: Option<String>,
    #[serde(rename = "projectId", skip_serializing_if = "Option::is_none")]
    pub project_id: Option<Uuid>,
    #[serde(rename = "repositoryId", skip_serializing_if = "Option::is_none")]
    pub repository_id: Option<Uuid>,
    #[serde(rename = "linkedTaskIds")]
    pub linked_task_ids: Vec<String>,
    #[serde(rename = "contentMarkdown")]
    pub content_markdown: String,
    #[serde(rename = "authorName")]
    pub author_name: String,
    #[serde(rename = "updatedByName")]
    pub updated_by_name: String,
    #[serde(rename = "createdAt")]
    pub created_at: DateTime<Utc>,
    #[serde(rename = "updatedAt")]
    pub updated_at: DateTime<Utc>,
}

#[derive(sqlx::FromRow)]
struct DocumentRow {
    id: Uuid,
    title: String,
    category: String,
    source_of_truth: String,
    source_url: Option<String>,
    project_id: Option<Uuid>,
    repository_id: Option<Uuid>,
    linked_task_ids: Vec<String>,
    content_markdown: String,
    author_name: String,
    updated_by_name: String,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

impl From<DocumentRow> for KnowledgeDocumentRecord {
    fn from(row: DocumentRow) -> Self {
        KnowledgeDocumentRecord {
            id: row.id,
            title: row.title,
            category: row.category,
            source_of_truth: row.source_of_truth,
            source_url: row.source_url,
            project_id: row.project_id,
            repository_id: row.repository_id,
            linked_task_ids: row.linked_task_ids,
            content_markdown: row.content_markdown,
            author_name: row.author_name,
            updated_by_name: row.updated_by_name,
            created_at: row.created_at,
            updated_at: row.updated_at,
        }
    }
}

const COLUMNS: &str = "id, title, category, source_of_truth, source_url, project_id, \
    repository_id, linked_task_ids, content_markdown, author_name, updated_by_name, \
    created_at, updated_at";

fn str_trunc(value: &str, max_chars: usize) -> String {
    value.trim().chars().take(max_chars).collect()
}

fn sanitize_url(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let parsed = reqwest::Url::parse(trimmed).ok()?;
    if parsed.scheme() != "http" && parsed.scheme() != "https" {
        return None;
    }
    Some(parsed.to_string())
}

async fn actor_name(state: &AppState, user_id: Uuid, email_fallback: &str) -> String {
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

fn require_writer_node(role: crate::auth::Role, permission: &str) -> Result<(), Response> {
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
pub struct DocumentListResponse {
    pub documents: Vec<KnowledgeDocumentRecord>,
}

#[utoipa::path(
    get,
    path = "/api/v1/documents",
    tag = "documents",
    responses(
        (status = 200, description = "Organization documents, newest first", body = DocumentListResponse),
        (status = 401, description = "Unauthorized", body = ApiError)
    )
)]
pub async fn list_documents(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<DocumentListResponse>, ApiError> {
    let context = crate::api::auth::require_auth(&state, &headers).await?;
    let visible = crate::api::guards::visible_projects(&state, &context).await?;
    let rows = sqlx::query_as::<_, DocumentRow>(&format!(
        "SELECT {COLUMNS} FROM knowledge_documents WHERE organization_id = $1 \
         AND ($2::uuid[] IS NULL OR project_id IS NULL OR project_id = ANY($2)) ORDER BY created_at DESC"
    ))
    .bind(context.organization.id)
    .bind(visible.ids())
    .fetch_all(&state.db)
    .await
    .map_err(ApiError::internal)?;
    Ok(Json(DocumentListResponse {
        documents: rows
            .into_iter()
            .map(KnowledgeDocumentRecord::from)
            .collect(),
    }))
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct CreateDocumentPayload {
    pub title: String,
    #[serde(default, rename = "projectId")]
    pub project_id: Option<String>,
    #[serde(default)]
    pub category: Option<String>,
    #[serde(default, rename = "sourceOfTruth")]
    pub source_of_truth: Option<String>,
    #[serde(default, rename = "sourceUrl")]
    pub source_url: Option<String>,
    #[serde(default, rename = "repositoryId")]
    pub repository_id: Option<String>,
    #[serde(default, rename = "linkedTaskIds")]
    pub linked_task_ids: Vec<String>,
    #[serde(default, rename = "contentMarkdown")]
    pub content_markdown: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct DocumentResponse {
    pub document: KnowledgeDocumentRecord,
}

#[utoipa::path(
    post,
    path = "/api/v1/documents",
    tag = "documents",
    request_body = CreateDocumentPayload,
    responses(
        (status = 201, description = "Document created", body = DocumentResponse),
        (status = 400, description = "Validation error", body = crate::api::auth::NodeErrorBody),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Insufficient permissions", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn create_document(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<CreateDocumentPayload>,
) -> Response {
    let context = match crate::api::auth::require_auth(&state, &headers).await {
        Ok(context) => context,
        Err(error) => return error.into_response(),
    };
    if let Err(response) = require_writer_node(context.role, "docs:write") {
        return response;
    }
    let title = str_trunc(&payload.title, 200);
    if title.chars().count() < 2 {
        return node_error(
            StatusCode::BAD_REQUEST,
            "Document title must be at least 2 characters",
        );
    }
    let project_uuid = payload
        .project_id
        .as_deref()
        .and_then(|raw| raw.trim().parse::<Uuid>().ok());
    if payload.project_id.is_some() && project_uuid.is_none() {
        return node_error(
            StatusCode::FORBIDDEN,
            "Access denied: you are not assigned to this project",
        );
    }
    if let Some(project_id) = project_uuid {
        if let Err(error) = guards::ensure_project_access(&state, &headers, project_id).await {
            return error.into_response();
        }
    }
    let repository_uuid = payload
        .repository_id
        .as_deref()
        .and_then(|raw| raw.trim().parse::<Uuid>().ok());
    if payload.repository_id.is_some() && repository_uuid.is_none() {
        return node_error(StatusCode::BAD_REQUEST, "Repository not found");
    }
    if let Some(repository_id) = repository_uuid {
        let known: Option<Uuid> = match sqlx::query_scalar(
            "SELECT id FROM repositories WHERE id = $1 AND organization_id = $2",
        )
        .bind(repository_id)
        .bind(context.organization.id)
        .fetch_optional(&state.db)
        .await
        {
            Ok(known) => known,
            Err(error) => return ApiError::internal(error).into_response(),
        };
        if known.is_none() {
            return node_error(StatusCode::BAD_REQUEST, "Repository not found");
        }
    }
    let category = match payload.category.as_deref() {
        Some(
            value @ ("adr" | "runbook" | "incident_report" | "deployment_notes" | "checklist"),
        ) => value.to_string(),
        _ => "adr".to_string(),
    };
    let source_of_truth = match payload.source_of_truth.as_deref() {
        Some(value @ ("eros" | "repository" | "local")) => value.to_string(),
        _ => "local".to_string(),
    };
    let source_url = payload
        .source_url
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .and_then(sanitize_url);
    let linked_task_ids: Vec<String> = payload.linked_task_ids.iter().take(20).cloned().collect();
    let content = payload
        .content_markdown
        .as_deref()
        .map(|text| text.chars().take(40_000).collect::<String>())
        .unwrap_or_default();
    let author = actor_name(&state, context.user.id, &context.user.email).await;
    let inserted = sqlx::query_as::<_, DocumentRow>(&format!(
        "INSERT INTO knowledge_documents \
            (organization_id, project_id, repository_id, title, category, source_of_truth, \
             source_url, linked_task_ids, content_markdown, author_name, updated_by_name) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $10) \
         RETURNING {COLUMNS}"
    ))
    .bind(context.organization.id)
    .bind(project_uuid)
    .bind(repository_uuid)
    .bind(&title)
    .bind(&category)
    .bind(&source_of_truth)
    .bind(source_url)
    .bind(&linked_task_ids)
    .bind(&content)
    .bind(&author)
    .fetch_one(&state.db)
    .await;
    match inserted {
        Ok(row) => (
            StatusCode::CREATED,
            Json(DocumentResponse {
                document: KnowledgeDocumentRecord::from(row),
            }),
        )
            .into_response(),
        Err(error) => ApiError::internal(error).into_response(),
    }
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct PatchDocumentPayload {
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub category: Option<String>,
    #[serde(default, rename = "sourceOfTruth")]
    pub source_of_truth: Option<String>,
    #[serde(default, rename = "sourceUrl")]
    pub source_url: Option<Option<String>>,
    #[serde(default, rename = "contentMarkdown")]
    pub content_markdown: Option<String>,
}

#[utoipa::path(
    patch,
    path = "/api/v1/documents/{document_id}",
    tag = "documents",
    params(("document_id" = Uuid, Path, description = "Document identifier")),
    request_body = PatchDocumentPayload,
    responses(
        (status = 200, description = "Document updated", body = DocumentResponse),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Insufficient permissions", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "Document not found", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn patch_document(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(document_id): Path<Uuid>,
    Json(payload): Json<PatchDocumentPayload>,
) -> Response {
    let context = match crate::api::auth::require_auth(&state, &headers).await {
        Ok(context) => context,
        Err(error) => return error.into_response(),
    };
    if let Err(response) = require_writer_node(context.role, "docs:write") {
        return response;
    }
    let existing = match sqlx::query_as::<_, DocumentRow>(&format!(
        "SELECT {COLUMNS} FROM knowledge_documents WHERE id = $1 AND organization_id = $2"
    ))
    .bind(document_id)
    .bind(context.organization.id)
    .fetch_optional(&state.db)
    .await
    {
        Ok(existing) => existing,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let Some(existing) = existing else {
        return node_error(StatusCode::NOT_FOUND, "Document not found");
    };
    if !crate::governance::can_access_project_id(&state, &context, existing.project_id).await {
        return node_error(StatusCode::NOT_FOUND, "Document not found");
    }
    let title = payload
        .title
        .as_deref()
        .map(str::trim)
        .filter(|value| value.chars().count() >= 2)
        .map(|value| value.chars().take(200).collect::<String>())
        .unwrap_or_else(|| existing.title.clone());
    let category = payload
        .category
        .as_deref()
        .filter(|value| {
            matches!(
                *value,
                "adr" | "runbook" | "incident_report" | "deployment_notes" | "checklist"
            )
        })
        .map(str::to_string)
        .unwrap_or_else(|| existing.category.clone());
    let source_of_truth = payload
        .source_of_truth
        .as_deref()
        .filter(|value| matches!(*value, "eros" | "repository" | "local"))
        .map(str::to_string)
        .unwrap_or_else(|| existing.source_of_truth.clone());
    let source_url = match payload.source_url {
        Some(Some(value)) => sanitize_url(&value),
        Some(None) => None,
        None => existing.source_url.clone(),
    };
    let content = payload
        .content_markdown
        .as_deref()
        .map(|text| text.chars().take(40_000).collect::<String>())
        .unwrap_or_else(|| existing.content_markdown.clone());
    let updated_by = actor_name(&state, context.user.id, &context.user.email).await;
    let updated = sqlx::query_as::<_, DocumentRow>(&format!(
        "UPDATE knowledge_documents SET title = $3, category = $4, source_of_truth = $5, \
         source_url = $6, content_markdown = $7, updated_by_name = $8, updated_at = now() \
         WHERE id = $1 AND organization_id = $2 \
         RETURNING {COLUMNS}"
    ))
    .bind(document_id)
    .bind(context.organization.id)
    .bind(&title)
    .bind(&category)
    .bind(&source_of_truth)
    .bind(source_url)
    .bind(&content)
    .bind(&updated_by)
    .fetch_one(&state.db)
    .await;
    match updated {
        Ok(row) => Json(DocumentResponse {
            document: KnowledgeDocumentRecord::from(row),
        })
        .into_response(),
        Err(error) => ApiError::internal(error).into_response(),
    }
}

#[utoipa::path(
    delete,
    path = "/api/v1/documents/{document_id}",
    tag = "documents",
    params(("document_id" = Uuid, Path, description = "Document identifier")),
    responses(
        (status = 200, description = "Document deleted", body = crate::api::auth::OkResponse),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Insufficient permissions", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "Document not found", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn delete_document(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(document_id): Path<Uuid>,
) -> Response {
    let context = match crate::api::auth::require_auth(&state, &headers).await {
        Ok(context) => context,
        Err(error) => return error.into_response(),
    };
    if let Err(response) = require_writer_node(context.role, "docs:write") {
        return response;
    }
    let visible = match crate::api::guards::visible_projects(&state, &context).await {
        Ok(visible) => visible,
        Err(error) => return error.into_response(),
    };
    let result =
        sqlx::query("DELETE FROM knowledge_documents WHERE id = $1 AND organization_id = $2 AND ($3::uuid[] IS NULL OR project_id IS NULL OR project_id = ANY($3))")
            .bind(document_id)
            .bind(context.organization.id)
            .bind(visible.ids())
            .execute(&state.db)
            .await;
    match result {
        Ok(result) if result.rows_affected() > 0 => {
            Json(crate::api::auth::OkResponse { ok: true }).into_response()
        }
        Ok(_) => node_error(StatusCode::NOT_FOUND, "Document not found"),
        Err(error) => ApiError::internal(error).into_response(),
    }
}
