//! Durable worker questions: a task can ask for a decision or missing input,
//! the request stays open until a workspace writer answers or cancels it, and
//! resolution is recorded as an event and an audit entry. These requests are a
//! separate stream and never replace the existing approval or workflow gates.

use axum::{
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    routing::{get, post},
    Json, Router,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::PgPool;
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::{
    api::guards,
    audit::{audit_best_effort, NewAudit},
    auth::AuthContext,
    error::ApiError,
    inbox::{add_notification, NewNotification},
    state::AppState,
};

pub const QUESTION_STATUSES: [&str; 3] = ["open", "answered", "cancelled"];

/// True when a question carries one of the durable lifecycle states.
pub fn question_status_is_valid(status: &str) -> bool {
    QUESTION_STATUSES.contains(&status)
}

fn normalize_options(options: Option<Value>) -> Result<Value, ApiError> {
    match options {
        None | Some(Value::Null) => Ok(json!([])),
        Some(Value::Array(items)) => Ok(Value::Array(items)),
        Some(_) => Err(ApiError::validation("options must be a JSON array")),
    }
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/v1/tasks/{task_id}/questions",
            post(create_question).get(list_task_questions),
        )
        .route("/api/v1/questions", get(list_questions))
        .route(
            "/api/v1/questions/{question_id}/answer",
            post(answer_question),
        )
        .route(
            "/api/v1/questions/{question_id}/cancel",
            post(cancel_question),
        )
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct TaskQuestionRecord {
    pub id: Uuid,
    #[serde(rename = "organizationId")]
    pub organization_id: Uuid,
    #[serde(rename = "projectId")]
    pub project_id: Uuid,
    #[serde(rename = "runId")]
    pub run_id: Uuid,
    #[serde(rename = "taskId")]
    pub task_id: Uuid,
    pub question: String,
    #[schema(value_type = Object)]
    pub options: Value,
    pub status: String,
    pub answer: Option<String>,
    #[serde(rename = "answeredBy")]
    pub answered_by: Option<Uuid>,
    #[serde(rename = "createdAt")]
    pub created_at: DateTime<Utc>,
    #[serde(rename = "answeredAt")]
    pub answered_at: Option<DateTime<Utc>>,
    #[serde(rename = "updatedAt")]
    pub updated_at: DateTime<Utc>,
}

#[derive(sqlx::FromRow)]
struct TaskQuestionRow {
    id: Uuid,
    organization_id: Uuid,
    project_id: Uuid,
    run_id: Uuid,
    task_id: Uuid,
    question: String,
    options: Value,
    status: String,
    answer: Option<String>,
    answered_by: Option<Uuid>,
    created_at: DateTime<Utc>,
    answered_at: Option<DateTime<Utc>>,
    updated_at: DateTime<Utc>,
}

impl From<TaskQuestionRow> for TaskQuestionRecord {
    fn from(row: TaskQuestionRow) -> Self {
        Self {
            id: row.id,
            organization_id: row.organization_id,
            project_id: row.project_id,
            run_id: row.run_id,
            task_id: row.task_id,
            question: row.question,
            options: row.options,
            status: row.status,
            answer: row.answer,
            answered_by: row.answered_by,
            created_at: row.created_at,
            answered_at: row.answered_at,
            updated_at: row.updated_at,
        }
    }
}

const QUESTION_COLUMNS: &str = "id, organization_id, project_id, run_id, task_id, question, \
    options, status, answer, answered_by, created_at, answered_at, updated_at";

#[derive(Debug, Clone, Default)]
pub struct QuestionFilter {
    pub status: Option<String>,
    pub project_id: Option<Uuid>,
    pub run_id: Option<Uuid>,
    pub task_id: Option<Uuid>,
    pub limit: Option<i64>,
    /// The projects the reader may open; `None` for every project of the organization.
    pub visible: Option<Vec<Uuid>>,
}

#[derive(Clone)]
pub struct QuestionStore {
    pool: PgPool,
}

impl QuestionStore {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn create(
        &self,
        organization_id: Uuid,
        project_id: Uuid,
        run_id: Uuid,
        task_id: Uuid,
        question: String,
        options: Value,
    ) -> anyhow::Result<TaskQuestionRecord> {
        let row = sqlx::query_as::<_, TaskQuestionRow>(&format!(
            "INSERT INTO task_input_requests \
                (organization_id, project_id, run_id, task_id, question, options) \
             VALUES ($1, $2, $3, $4, $5, $6) \
             RETURNING {QUESTION_COLUMNS}"
        ))
        .bind(organization_id)
        .bind(project_id)
        .bind(run_id)
        .bind(task_id)
        .bind(question)
        .bind(options)
        .fetch_one(&self.pool)
        .await?;
        Ok(row.into())
    }

    pub async fn get(
        &self,
        organization_id: Uuid,
        question_id: Uuid,
    ) -> anyhow::Result<Option<TaskQuestionRecord>> {
        let row = sqlx::query_as::<_, TaskQuestionRow>(&format!(
            "SELECT {QUESTION_COLUMNS} FROM task_input_requests \
             WHERE id = $1 AND organization_id = $2"
        ))
        .bind(question_id)
        .bind(organization_id)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.map(Into::into))
    }

    pub async fn list(
        &self,
        organization_id: Uuid,
        filter: &QuestionFilter,
    ) -> anyhow::Result<Vec<TaskQuestionRecord>> {
        let limit = filter.limit.unwrap_or(200).clamp(1, 500);
        let rows = sqlx::query_as::<_, TaskQuestionRow>(&format!(
            "SELECT {QUESTION_COLUMNS} FROM task_input_requests \
             WHERE organization_id = $1 \
               AND ($2::text IS NULL OR status = $2) \
               AND ($3::uuid IS NULL OR project_id = $3) \
               AND ($4::uuid IS NULL OR run_id = $4) \
               AND ($5::uuid IS NULL OR task_id = $5) \
               AND ($7::uuid[] IS NULL OR project_id = ANY($7)) \
             ORDER BY created_at DESC, id DESC \
             LIMIT $6"
        ))
        .bind(organization_id)
        .bind(filter.status.as_deref())
        .bind(filter.project_id)
        .bind(filter.run_id)
        .bind(filter.task_id)
        .bind(limit)
        .bind(filter.visible.clone())
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.into_iter().map(Into::into).collect())
    }

    pub async fn answer(
        &self,
        organization_id: Uuid,
        question_id: Uuid,
        answer: &str,
        answered_by: Uuid,
    ) -> anyhow::Result<Option<TaskQuestionRecord>> {
        let row = sqlx::query_as::<_, TaskQuestionRow>(&format!(
            "UPDATE task_input_requests \
             SET status = 'answered', answer = $3, answered_by = $4, \
                 answered_at = now(), updated_at = now() \
             WHERE id = $1 AND organization_id = $2 AND status = 'open' \
             RETURNING {QUESTION_COLUMNS}"
        ))
        .bind(question_id)
        .bind(organization_id)
        .bind(answer)
        .bind(answered_by)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.map(Into::into))
    }

    pub async fn cancel(
        &self,
        organization_id: Uuid,
        question_id: Uuid,
    ) -> anyhow::Result<Option<TaskQuestionRecord>> {
        let row = sqlx::query_as::<_, TaskQuestionRow>(&format!(
            "UPDATE task_input_requests \
             SET status = 'cancelled', updated_at = now() \
             WHERE id = $1 AND organization_id = $2 AND status = 'open' \
             RETURNING {QUESTION_COLUMNS}"
        ))
        .bind(question_id)
        .bind(organization_id)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.map(Into::into))
    }
}

#[derive(sqlx::FromRow)]
struct TaskScope {
    organization_id: Uuid,
    project_id: Uuid,
    run_id: Uuid,
    agent: String,
    title: String,
}

async fn task_scope(state: &AppState, task_id: Uuid) -> Result<TaskScope, ApiError> {
    let scope = sqlx::query_as::<_, TaskScope>(
        "SELECT p.organization_id, r.project_id, t.run_id, t.agent, t.title \
         FROM tasks t \
         JOIN runs r ON r.id = t.run_id \
         JOIN projects p ON p.id = r.project_id \
         WHERE t.id = $1",
    )
    .bind(task_id)
    .fetch_optional(&state.db)
    .await
    .map_err(ApiError::internal)?;
    scope.ok_or_else(|| ApiError::validation("Task not found"))
}

async fn scoped_task(
    state: &AppState,
    context: &AuthContext,
    task_id: Uuid,
) -> Result<TaskScope, ApiError> {
    let scope = task_scope(state, task_id).await?;
    if scope.organization_id != context.organization.id
        || !crate::governance::can_access_project_id(state, context, Some(scope.project_id)).await
    {
        return Err(ApiError::validation("Task not found"));
    }
    Ok(scope)
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct CreateQuestionPayload {
    pub question: String,
    #[serde(default)]
    pub options: Option<Value>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct TaskQuestionResponse {
    pub question: TaskQuestionRecord,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct TaskQuestionListResponse {
    pub questions: Vec<TaskQuestionRecord>,
}

#[utoipa::path(
    post,
    path = "/api/v1/tasks/{task_id}/questions",
    tag = "questions",
    params(("task_id" = Uuid, Path, description = "Task identifier")),
    request_body = CreateQuestionPayload,
    responses(
        (status = 201, description = "Worker question created", body = TaskQuestionResponse),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Forbidden", body = ApiError),
        (status = 422, description = "Validation error", body = ApiError)
    )
)]
pub async fn create_question(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(task_id): Path<Uuid>,
    Json(payload): Json<CreateQuestionPayload>,
) -> Result<(StatusCode, Json<TaskQuestionResponse>), ApiError> {
    let context = guards::require_writer(&state, &headers).await?;
    let scope = scoped_task(&state, &context, task_id).await?;
    let question: String = payload.question.trim().chars().take(4000).collect();
    if question.is_empty() {
        return Err(ApiError::validation("Question is required"));
    }
    let options = normalize_options(payload.options)?;
    let record = state
        .questions
        .create(
            scope.organization_id,
            scope.project_id,
            scope.run_id,
            task_id,
            question.clone(),
            options.clone(),
        )
        .await
        .map_err(ApiError::internal)?;

    state
        .swarm
        .append_event(
            scope.run_id,
            scope.agent.clone(),
            "task_needs_input".to_string(),
            json!({
                "task_id": task_id,
                "run_id": scope.run_id,
                "project_id": scope.project_id,
                "question_id": record.id,
                "question": record.question,
                "options": record.options,
            }),
        )
        .await
        .map_err(ApiError::internal)?;

    let title: String = record.question.chars().take(160).collect();
    if let Err(error) = add_notification(
        &state,
        scope.organization_id,
        NewNotification {
            source: "agent",
            severity: "warning",
            kind: "needs_you",
            title: format!("Worker needs input: {title}"),
            body: format!("Task \"{}\" asked: {}", scope.title, record.question),
            project_id: Some(scope.project_id),
            task_id: Some(task_id),
            session_id: None,
            approval_id: None,
            workspace_id: None,
            entity_type: Some("question".to_string()),
            entity_id: Some(record.id.to_string()),
            assigned_user_id: None,
            mentioned_user_ids: Vec::new(),
        },
    )
    .await
    {
        tracing::warn!(%error, question = %record.id, "failed to create the needs_you notification");
    }
    state.realtime.publish_to(
        scope.organization_id,
        "task:updated",
        Some(task_id.to_string()),
        Some(json!({
            "event": "question_created",
            "questionId": record.id,
            "taskId": task_id,
        })),
    );
    Ok((
        StatusCode::CREATED,
        Json(TaskQuestionResponse { question: record }),
    ))
}

#[derive(Debug, Deserialize, IntoParams)]
pub struct ListTaskQuestionsQuery {
    pub status: Option<String>,
}

#[utoipa::path(
    get,
    path = "/api/v1/tasks/{task_id}/questions",
    tag = "questions",
    params(
        ("task_id" = Uuid, Path, description = "Task identifier"),
        ListTaskQuestionsQuery
    ),
    responses(
        (status = 200, description = "Questions of the task, newest first", body = TaskQuestionListResponse),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 422, description = "Validation error", body = ApiError)
    )
)]
pub async fn list_task_questions(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(task_id): Path<Uuid>,
    Query(query): Query<ListTaskQuestionsQuery>,
) -> Result<Json<TaskQuestionListResponse>, ApiError> {
    let context = guards::require_auth_context(&state, &headers).await?;
    scoped_task(&state, &context, task_id).await?;
    let status = validate_status_filter(query.status)?;
    let questions = state
        .questions
        .list(
            context.organization.id,
            &QuestionFilter {
                status,
                task_id: Some(task_id),
                ..QuestionFilter::default()
            },
        )
        .await
        .map_err(ApiError::internal)?;
    Ok(Json(TaskQuestionListResponse { questions }))
}

#[derive(Debug, Deserialize, IntoParams)]
pub struct ListQuestionsQuery {
    pub status: Option<String>,
    #[serde(default, rename = "project_id", alias = "projectId")]
    pub project_id: Option<Uuid>,
    #[serde(default, rename = "run_id", alias = "runId")]
    pub run_id: Option<Uuid>,
    #[serde(default, rename = "task_id", alias = "taskId")]
    pub task_id: Option<Uuid>,
    pub limit: Option<i64>,
}

fn validate_status_filter(status: Option<String>) -> Result<Option<String>, ApiError> {
    match status {
        None => Ok(None),
        Some(status) if question_status_is_valid(&status) => Ok(Some(status)),
        Some(_) => Err(ApiError::validation(
            "status must be open, answered or cancelled",
        )),
    }
}

#[utoipa::path(
    get,
    path = "/api/v1/questions",
    tag = "questions",
    params(ListQuestionsQuery),
    responses(
        (status = 200, description = "Questions visible in the caller's organization", body = TaskQuestionListResponse),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Forbidden", body = ApiError),
        (status = 422, description = "Validation error", body = ApiError)
    )
)]
pub async fn list_questions(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<ListQuestionsQuery>,
) -> Result<Json<TaskQuestionListResponse>, ApiError> {
    let context = guards::require_auth_context(&state, &headers).await?;
    if let Some(project_id) = query.project_id {
        guards::ensure_project_access(&state, &headers, project_id).await?;
    }
    if let Some(run_id) = query.run_id {
        guards::ensure_run_access(&state, &headers, run_id).await?;
    }
    if let Some(task_id) = query.task_id {
        scoped_task(&state, &context, task_id).await?;
    }
    let visible = crate::api::guards::visible_projects(&state, &context).await?;
    let status = validate_status_filter(query.status)?;
    let questions = state
        .questions
        .list(
            context.organization.id,
            &QuestionFilter {
                status,
                project_id: query.project_id,
                run_id: query.run_id,
                task_id: query.task_id,
                limit: query.limit,
                visible: visible.ids(),
            },
        )
        .await
        .map_err(ApiError::internal)?;
    Ok(Json(TaskQuestionListResponse { questions }))
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct AnswerQuestionPayload {
    pub answer: String,
}

#[utoipa::path(
    post,
    path = "/api/v1/questions/{question_id}/answer",
    tag = "questions",
    params(("question_id" = Uuid, Path, description = "Question identifier")),
    request_body = AnswerQuestionPayload,
    responses(
        (status = 200, description = "Question answered", body = TaskQuestionResponse),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Forbidden", body = ApiError),
        (status = 404, description = "Question not found", body = ApiError),
        (status = 409, description = "Question is no longer open", body = ApiError),
        (status = 422, description = "Validation error", body = ApiError)
    )
)]
pub async fn answer_question(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(question_id): Path<Uuid>,
    Json(payload): Json<AnswerQuestionPayload>,
) -> Result<Json<TaskQuestionResponse>, ApiError> {
    let context = guards::require_writer(&state, &headers).await?;
    let answer: String = payload.answer.trim().chars().take(8000).collect();
    if answer.is_empty() {
        return Err(ApiError::validation("Answer is required"));
    }
    let existing = state
        .questions
        .get(context.organization.id, question_id)
        .await
        .map_err(ApiError::internal)?
        .ok_or_else(|| ApiError::not_found("Question not found"))?;
    if !crate::governance::can_access_project_id(&state, &context, Some(existing.project_id)).await
    {
        return Err(ApiError::not_found("Question not found"));
    }
    if existing.status != "open" {
        return Err(ApiError::conflict(format!(
            "Question is already {}",
            existing.status
        )));
    }
    let updated = state
        .questions
        .answer(
            context.organization.id,
            question_id,
            &answer,
            context.user.id,
        )
        .await
        .map_err(ApiError::internal)?
        .ok_or_else(|| ApiError::conflict("Question is no longer open"))?;

    state
        .swarm
        .append_event(
            updated.run_id,
            "system".to_string(),
            "task_input_answered".to_string(),
            json!({
                "question_id": updated.id,
                "task_id": updated.task_id,
                "run_id": updated.run_id,
                "project_id": updated.project_id,
                "answer": updated.answer,
                "answered_by": updated.answered_by,
            }),
        )
        .await
        .map_err(ApiError::internal)?;

    audit_best_effort(
        &state.db,
        context.organization.id,
        NewAudit {
            actor_user_id: Some(context.user.id),
            actor_email: context.user.email.clone(),
            actor_role: context.role.as_str().to_string(),
            action: "question:answer".to_string(),
            resource_type: "task_input_request".to_string(),
            resource_id: Some(updated.id.to_string()),
            outcome: "success",
            details: format!(
                "Answered question for task {} in run {}: {}",
                updated.task_id,
                updated.run_id,
                updated.question.chars().take(200).collect::<String>()
            ),
        },
    )
    .await;
    state.realtime.publish_to(
        context.organization.id,
        "task:updated",
        Some(updated.task_id.to_string()),
        Some(json!({
            "event": "question_answered",
            "questionId": updated.id,
            "taskId": updated.task_id,
        })),
    );
    Ok(Json(TaskQuestionResponse { question: updated }))
}

#[utoipa::path(
    post,
    path = "/api/v1/questions/{question_id}/cancel",
    tag = "questions",
    params(("question_id" = Uuid, Path, description = "Question identifier")),
    responses(
        (status = 200, description = "Question cancelled", body = TaskQuestionResponse),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Forbidden", body = ApiError),
        (status = 404, description = "Question not found", body = ApiError),
        (status = 409, description = "Question is no longer open", body = ApiError)
    )
)]
pub async fn cancel_question(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(question_id): Path<Uuid>,
) -> Result<Json<TaskQuestionResponse>, ApiError> {
    let context = guards::require_writer(&state, &headers).await?;
    let existing = state
        .questions
        .get(context.organization.id, question_id)
        .await
        .map_err(ApiError::internal)?
        .ok_or_else(|| ApiError::not_found("Question not found"))?;
    if !crate::governance::can_access_project_id(&state, &context, Some(existing.project_id)).await
    {
        return Err(ApiError::not_found("Question not found"));
    }
    if existing.status != "open" {
        return Err(ApiError::conflict(format!(
            "Question is already {}",
            existing.status
        )));
    }
    let updated = state
        .questions
        .cancel(context.organization.id, question_id)
        .await
        .map_err(ApiError::internal)?
        .ok_or_else(|| ApiError::conflict("Question is no longer open"))?;

    state
        .swarm
        .append_event(
            updated.run_id,
            "system".to_string(),
            "task_input_cancelled".to_string(),
            json!({
                "question_id": updated.id,
                "task_id": updated.task_id,
                "run_id": updated.run_id,
                "project_id": updated.project_id,
                "cancelled_by": context.user.id,
            }),
        )
        .await
        .map_err(ApiError::internal)?;

    audit_best_effort(
        &state.db,
        context.organization.id,
        NewAudit {
            actor_user_id: Some(context.user.id),
            actor_email: context.user.email.clone(),
            actor_role: context.role.as_str().to_string(),
            action: "question:cancel".to_string(),
            resource_type: "task_input_request".to_string(),
            resource_id: Some(updated.id.to_string()),
            outcome: "success",
            details: format!(
                "Cancelled question for task {} in run {}",
                updated.task_id, updated.run_id
            ),
        },
    )
    .await;
    Ok(Json(TaskQuestionResponse { question: updated }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn question_statuses_are_closed() {
        for status in ["open", "answered", "cancelled"] {
            assert!(question_status_is_valid(status), "{status}");
        }
        for status in ["", "OPEN", "pending", "closed", "done"] {
            assert!(!question_status_is_valid(status), "{status}");
        }
    }

    #[test]
    fn options_default_to_an_empty_array_and_refuse_other_shapes() {
        assert_eq!(normalize_options(None).expect("default"), json!([]));
        assert_eq!(
            normalize_options(Some(Value::Null)).expect("null"),
            json!([])
        );
        let items = json!(["yes", "no"]);
        assert_eq!(
            normalize_options(Some(items.clone())).expect("array"),
            items
        );
        assert!(normalize_options(Some(json!({ "a": 1 }))).is_err());
        assert!(normalize_options(Some(json!("yes"))).is_err());
    }
}
