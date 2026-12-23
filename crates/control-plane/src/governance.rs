//! Governance core (R4b): approval requests with the self-approval rule, budget limits
//! (integer cents inside, USD numbers on the wire) and governance policies seeded per
//! organization. Shapes and error texts mirror the Node handlers exactly; gates map
//! Node permissions onto the four Rust roles (decide and governance:write are
//! Owner/Admin only, matching Node's exclusion of the developer-equivalent member).

use axum::{
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{delete, get, post},
    Json, Router,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{
    api::auth::node_error,
    auth::{AuthContext, Role},
    error::ApiError,
    inbox::{add_notification, NewNotification},
    state::AppState,
};

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/v1/approvals",
            get(list_approvals).post(create_approval),
        )
        .route(
            "/api/v1/approvals/{approval_id}/decide",
            post(decide_approval),
        )
        .route("/api/v1/budgets", get(list_budgets).post(create_budget))
        .route("/api/v1/budgets/{budget_id}", delete(delete_budget))
        .route("/api/v1/policies", get(list_policies))
        .route("/api/v1/policies/{policy_id}", delete(delete_policy))
}

const DEFAULT_POLICIES: &[(&str, &str, &str, &[&str])] = &[
    (
        "Production Deployment Human Approval",
        "deployment",
        "Requires explicit approval from Owner, Admin, Tech Lead, DevOps, or Reviewer before production rollout.",
        &["deployment", "critical_file_edit"],
    ),
    (
        "RBAC & Policy Change Review",
        "security",
        "All access escalations and policy modifications are logged immutably and require governance review.",
        &["access_change", "policy_change"],
    ),
];

/// Seeds the two default policies for a new organization (also seeded for existing orgs
/// by migration 0036). Runs inside the caller's transaction where there is one.
pub async fn seed_policies_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    organization_id: Uuid,
) -> anyhow::Result<()> {
    for &(name, category, description, scopes) in DEFAULT_POLICIES {
        sqlx::query(
            r#"
            INSERT INTO governance_policies
                (organization_id, name, category, enforcement, description, require_approval_for, updated_by)
            VALUES ($1, $2, $3, 'enforce', $4, $5, 'system')
            ON CONFLICT (organization_id, name) DO NOTHING
            "#,
        )
        .bind(organization_id)
        .bind(name)
        .bind(category)
        .bind(description)
        .bind(scopes)
        .execute(&mut **tx)
        .await?;
    }
    Ok(())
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

async fn auth_context(state: &AppState, headers: &HeaderMap) -> Result<AuthContext, Response> {
    crate::api::auth::require_auth(state, headers)
        .await
        .map_err(|_| node_error(StatusCode::UNAUTHORIZED, "Authentication required"))
}

fn require_permission(_role: Role, allowed: bool, permission: &str) -> Result<(), Response> {
    if allowed {
        Ok(())
    } else {
        Err(node_error(
            StatusCode::FORBIDDEN,
            format!("Insufficient role permissions ({permission} required)"),
        ))
    }
}

/// Node's `canAccessProjectId`: privileged roles pass outright, org-wide items (no project)
/// pass, otherwise the caller must own the project or be a project member. A missing or
/// foreign project never passes for non-privileged callers.
pub(crate) async fn can_access_project_id(
    state: &AppState,
    context: &AuthContext,
    project_id: Option<Uuid>,
) -> bool {
    if matches!(context.role, Role::Owner | Role::Admin) {
        return true;
    }
    let Some(project_id) = project_id else {
        return true;
    };
    let row: Option<(Uuid, Option<Uuid>)> =
        match sqlx::query_as("SELECT organization_id, owner_id FROM projects WHERE id = $1")
            .bind(project_id)
            .fetch_optional(&state.db)
            .await
        {
            Ok(row) => row,
            Err(_) => return false,
        };
    let Some((organization_id, owner_id)) = row else {
        return false;
    };
    if organization_id != context.organization.id {
        return false;
    }
    if owner_id == Some(context.user.id) {
        return true;
    }
    sqlx::query_scalar::<_, Uuid>(
        "SELECT user_id FROM project_members WHERE project_id = $1 AND user_id = $2",
    )
    .bind(project_id)
    .bind(context.user.id)
    .fetch_optional(&state.db)
    .await
    .ok()
    .flatten()
    .is_some()
}

fn str_trunc(value: &str, max_chars: usize) -> String {
    value.trim().chars().take(max_chars).collect()
}

fn opt_str(value: &Option<String>, max_chars: usize) -> Option<String> {
    let text = str_trunc(value.as_deref().unwrap_or_default(), max_chars);
    if text.is_empty() {
        None
    } else {
        Some(text)
    }
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct ApprovalRecord {
    pub id: Uuid,
    #[serde(rename = "type")]
    pub approval_type: String,
    pub title: String,
    #[serde(rename = "requesterName")]
    pub requester_name: String,
    #[serde(rename = "requesterType")]
    pub requester_type: String,
    #[serde(rename = "requesterUserId", skip_serializing_if = "Option::is_none")]
    pub requester_user_id: Option<Uuid>,
    #[serde(rename = "projectId", skip_serializing_if = "Option::is_none")]
    pub project_id: Option<Uuid>,
    #[serde(rename = "repositoryId", skip_serializing_if = "Option::is_none")]
    pub repository_id: Option<String>,
    #[serde(rename = "runId", skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
    #[serde(rename = "taskId", skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    pub resource: String,
    #[serde(rename = "riskLevel")]
    pub risk_level: String,
    pub context: String,
    pub rationale: String,
    pub evidence: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deadline: Option<String>,
    pub status: String,
    #[serde(rename = "decidedByUserId", skip_serializing_if = "Option::is_none")]
    pub decided_by_user_id: Option<Uuid>,
    #[serde(rename = "decidedByName", skip_serializing_if = "Option::is_none")]
    pub decided_by_name: Option<String>,
    #[serde(rename = "decisionNote", skip_serializing_if = "Option::is_none")]
    pub decision_note: Option<String>,
    #[serde(rename = "decidedAt", skip_serializing_if = "Option::is_none")]
    pub decided_at: Option<DateTime<Utc>>,
    #[serde(rename = "createdAt")]
    pub created_at: DateTime<Utc>,
}

#[derive(sqlx::FromRow)]
struct ApprovalRow {
    id: Uuid,
    approval_type: String,
    title: String,
    requester_name: String,
    requester_type: String,
    requester_user_id: Option<Uuid>,
    project_id: Option<Uuid>,
    repository_id: Option<String>,
    run_id: Option<String>,
    task_id: Option<String>,
    resource: String,
    risk_level: String,
    context: String,
    rationale: String,
    evidence: Vec<String>,
    deadline: Option<String>,
    status: String,
    decided_by_user_id: Option<Uuid>,
    decided_by_name: Option<String>,
    decision_note: Option<String>,
    decided_at: Option<DateTime<Utc>>,
    created_at: DateTime<Utc>,
}

impl From<ApprovalRow> for ApprovalRecord {
    fn from(row: ApprovalRow) -> Self {
        ApprovalRecord {
            id: row.id,
            approval_type: row.approval_type,
            title: row.title,
            requester_name: row.requester_name,
            requester_type: row.requester_type,
            requester_user_id: row.requester_user_id,
            project_id: row.project_id,
            repository_id: row.repository_id,
            run_id: row.run_id,
            task_id: row.task_id,
            resource: row.resource,
            risk_level: row.risk_level,
            context: row.context,
            rationale: row.rationale,
            evidence: row.evidence,
            deadline: row.deadline,
            status: row.status,
            decided_by_user_id: row.decided_by_user_id,
            decided_by_name: row.decided_by_name,
            decision_note: row.decision_note,
            decided_at: row.decided_at,
            created_at: row.created_at,
        }
    }
}

const APPROVAL_COLUMNS: &str = "id, type AS approval_type, title, requester_name, requester_type, \
    requester_user_id, project_id, repository_id, run_id, task_id, resource, risk_level, \
    context, rationale, evidence, deadline, status, decided_by_user_id, decided_by_name, \
    decision_note, decided_at, created_at";

#[derive(Debug, Serialize, ToSchema)]
pub struct ApprovalListResponse {
    pub approvals: Vec<ApprovalRecord>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ApprovalResponse {
    pub approval: ApprovalRecord,
}

#[utoipa::path(
    get,
    path = "/api/v1/approvals",
    tag = "governance",
    responses(
        (status = 200, description = "Approvals visible to the caller, newest first", body = ApprovalListResponse),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn list_approvals(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<ApprovalListResponse>, ApiError> {
    let context = crate::api::auth::require_auth(&state, &headers).await?;
    let privileged = matches!(context.role, Role::Owner | Role::Admin);
    let rows = sqlx::query_as::<_, ApprovalRow>(&format!(
        r#"
        SELECT {APPROVAL_COLUMNS}
        FROM approvals a
        LEFT JOIN projects p ON p.id = a.project_id
        WHERE a.organization_id = $1
          AND (
            a.project_id IS NULL
            OR $2
            OR p.owner_id = $3
            OR EXISTS (
                SELECT 1 FROM project_members pm
                WHERE pm.project_id = a.project_id AND pm.user_id = $3
            )
          )
        ORDER BY a.created_at DESC
        "#,
        APPROVAL_COLUMNS = APPROVAL_COLUMNS
            .split(", ")
            .map(|col| format!("a.{col}"))
            .collect::<Vec<_>>()
            .join(", ")
    ))
    .bind(context.organization.id)
    .bind(privileged)
    .bind(context.user.id)
    .fetch_all(&state.db)
    .await
    .map_err(ApiError::internal)?;
    Ok(Json(ApprovalListResponse {
        approvals: rows.into_iter().map(ApprovalRecord::from).collect(),
    }))
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct CreateApprovalPayload {
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub resource: Option<String>,
    #[serde(default, rename = "projectId")]
    pub project_id: Option<String>,
    #[serde(default, rename = "repositoryId")]
    pub repository_id: Option<String>,
    #[serde(default, rename = "runId")]
    pub run_id: Option<String>,
    #[serde(default, rename = "taskId")]
    pub task_id: Option<String>,
    #[serde(default, rename = "type")]
    pub approval_type: Option<String>,
    #[serde(default, rename = "riskLevel")]
    pub risk_level: Option<String>,
    #[serde(default, rename = "requesterName")]
    pub requester_name: Option<String>,
    #[serde(default, rename = "requesterType")]
    pub requester_type: Option<String>,
    #[serde(default)]
    pub context: Option<String>,
    #[serde(default)]
    pub rationale: Option<String>,
    #[serde(default)]
    pub evidence: Vec<serde_json::Value>,
    #[serde(default)]
    pub deadline: Option<String>,
}

#[utoipa::path(
    post,
    path = "/api/v1/approvals",
    tag = "governance",
    request_body = CreateApprovalPayload,
    responses(
        (status = 201, description = "Approval requested", body = ApprovalResponse),
        (status = 400, description = "Validation error", body = crate::api::auth::NodeErrorBody),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn create_approval(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<CreateApprovalPayload>,
) -> Response {
    let context = match auth_context(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = require_permission(
        context.role,
        context.role.can_create_project(),
        "approvals:request",
    ) {
        return response;
    }
    let title = str_trunc(payload.title.as_deref().unwrap_or_default(), 200);
    let resource = str_trunc(payload.resource.as_deref().unwrap_or_default(), 240);
    if title.chars().count() < 3 || resource.chars().count() < 2 {
        return node_error(
            StatusCode::BAD_REQUEST,
            "Title and target resource are required",
        );
    }
    let project_uuid = payload
        .project_id
        .as_deref()
        .and_then(|raw| raw.trim().parse::<Uuid>().ok());
    if payload.project_id.is_some() && !can_access_project_id(&state, &context, project_uuid).await
    {
        return node_error(
            StatusCode::FORBIDDEN,
            "Access denied: you are not assigned to this project",
        );
    }
    let approval_type = match payload.approval_type.as_deref() {
        Some(
            value @ ("plan" | "pull_request" | "critical_file_edit" | "deployment"
            | "access_change" | "policy_change"),
        ) => value.to_string(),
        _ => "plan".to_string(),
    };
    let risk_level = match payload.risk_level.as_deref() {
        Some(value @ ("low" | "medium" | "high" | "critical")) => value.to_string(),
        _ => "medium".to_string(),
    };
    let requester_type = if payload.requester_type.as_deref() == Some("agent") {
        "agent"
    } else {
        "user"
    }
    .to_string();
    let requester_name = {
        let provided = str_trunc(payload.requester_name.as_deref().unwrap_or_default(), 100);
        if provided.is_empty() {
            actor_name(&state, context.user.id, &context.user.email).await
        } else {
            provided
        }
    };
    let evidence: Vec<String> = payload
        .evidence
        .iter()
        .filter_map(|item| item.as_str().map(str::to_string))
        .take(10)
        .collect();
    let inserted = sqlx::query_as::<_, ApprovalRow>(
        "INSERT INTO approvals \
            (organization_id, type, title, requester_name, requester_type, requester_user_id, \
             project_id, repository_id, run_id, task_id, resource, risk_level, context, \
             rationale, evidence, deadline) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16) \
         RETURNING id, type AS approval_type, title, requester_name, requester_type, \
                   requester_user_id, project_id, repository_id, run_id, task_id, resource, \
                   risk_level, context, rationale, evidence, deadline, status, \
                   decided_by_user_id, decided_by_name, decision_note, decided_at, created_at",
    )
    .bind(context.organization.id)
    .bind(&approval_type)
    .bind(&title)
    .bind(&requester_name)
    .bind(&requester_type)
    .bind(context.user.id)
    .bind(project_uuid)
    .bind(opt_str(&payload.repository_id, 64))
    .bind(opt_str(&payload.run_id, 64))
    .bind(opt_str(&payload.task_id, 64))
    .bind(&resource)
    .bind(&risk_level)
    .bind(str_trunc(
        payload.context.as_deref().unwrap_or_default(),
        2000,
    ))
    .bind(str_trunc(
        payload.rationale.as_deref().unwrap_or_default(),
        2000,
    ))
    .bind(&evidence)
    .bind(opt_str(&payload.deadline, 40))
    .fetch_one(&state.db)
    .await;
    let row = match inserted {
        Ok(row) => row,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let record = ApprovalRecord::from(row);
    let severity = if risk_level == "critical" || risk_level == "high" {
        "critical"
    } else {
        "warning"
    };
    let notification_task_id = match record
        .task_id
        .as_deref()
        .and_then(|id| id.parse::<Uuid>().ok())
    {
        Some(task_id) => {
            let known: bool = sqlx::query_scalar(
                r#"SELECT EXISTS (
                    SELECT 1 FROM tasks t
                    JOIN runs r ON r.id = t.run_id
                    JOIN projects p ON p.id = r.project_id
                    WHERE t.id = $1 AND p.organization_id = $2
                )"#,
            )
            .bind(task_id)
            .bind(context.organization.id)
            .fetch_one(&state.db)
            .await
            .unwrap_or(false);
            known.then_some(task_id)
        }
        None => None,
    };
    let _ = add_notification(
        &state,
        context.organization.id,
        NewNotification {
            source: "approval",
            severity,
            kind: "needs_you",
            title: format!("Approval requested: {title}"),
            body: format!("{approval_type} on {resource} ({risk_level} risk)"),
            project_id: project_uuid,
            task_id: notification_task_id,
            session_id: None,
            approval_id: Some(record.id),
            workspace_id: None,
            entity_type: Some("approval".to_string()),
            entity_id: Some(record.id.to_string()),
            assigned_user_id: None,
            mentioned_user_ids: Vec::new(),
        },
    )
    .await;
    (
        StatusCode::CREATED,
        Json(ApprovalResponse { approval: record }),
    )
        .into_response()
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct DecideApprovalPayload {
    pub decision: String,
    #[serde(default)]
    pub note: Option<String>,
}

#[utoipa::path(
    post,
    path = "/api/v1/approvals/{approval_id}/decide",
    tag = "governance",
    params(("approval_id" = Uuid, Path, description = "Approval identifier")),
    request_body = DecideApprovalPayload,
    responses(
        (status = 200, description = "Approval decided", body = ApprovalResponse),
        (status = 400, description = "Validation error", body = crate::api::auth::NodeErrorBody),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "Approval not found", body = crate::api::auth::NodeErrorBody),
        (status = 409, description = "Approval already finalized", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn decide_approval(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(approval_id): Path<Uuid>,
    Json(payload): Json<DecideApprovalPayload>,
) -> Response {
    let context = match auth_context(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = require_permission(
        context.role,
        context.role.can_manage_members(),
        "approvals:decide",
    ) {
        return response;
    }
    let existing = match sqlx::query_as::<_, ApprovalRow>(
        "SELECT id, type AS approval_type, title, requester_name, requester_type, \
         requester_user_id, project_id, repository_id, run_id, task_id, resource, risk_level, \
         context, rationale, evidence, deadline, status, decided_by_user_id, decided_by_name, \
         decision_note, decided_at, created_at \
         FROM approvals WHERE id = $1 AND organization_id = $2",
    )
    .bind(approval_id)
    .bind(context.organization.id)
    .fetch_optional(&state.db)
    .await
    {
        Ok(existing) => existing,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let Some(existing) = existing else {
        return node_error(StatusCode::NOT_FOUND, "Approval request not found");
    };
    if !can_access_project_id(&state, &context, existing.project_id).await {
        return node_error(
            StatusCode::FORBIDDEN,
            "Access denied: you are not assigned to this project",
        );
    }
    if existing.requester_user_id == Some(context.user.id) {
        let other_approver: bool = sqlx::query_scalar(
            r#"
            SELECT EXISTS (
                SELECT 1 FROM memberships m
                JOIN users u ON u.id = m.user_id
                WHERE m.organization_id = $1
                  AND m.user_id <> $2
                  AND u.status = 'active'
                  AND m.role IN ('owner', 'admin')
            )
            "#,
        )
        .bind(context.organization.id)
        .bind(context.user.id)
        .fetch_one(&state.db)
        .await
        .unwrap_or(false);
        if other_approver {
            return node_error(
                StatusCode::FORBIDDEN,
                "Self-approval is blocked: the requester cannot decide their own approval while another approver exists",
            );
        }
    }
    if existing.status != "pending" {
        return node_error(
            StatusCode::CONFLICT,
            format!("Approval already finalized ({})", existing.status),
        );
    }
    if payload.decision != "approved" && payload.decision != "rejected" {
        return node_error(
            StatusCode::BAD_REQUEST,
            "Decision must be \"approved\" or \"rejected\"",
        );
    }
    let decider = actor_name(&state, context.user.id, &context.user.email).await;
    let note = payload
        .note
        .as_deref()
        .map(|text| str_trunc(text, 1000))
        .filter(|text| !text.is_empty());
    let updated = sqlx::query_as::<_, ApprovalRow>(
        "UPDATE approvals SET status = $3, decided_by_user_id = $4, decided_by_name = $5, \
         decision_note = $6, decided_at = now() \
         WHERE id = $1 AND organization_id = $2 AND status = 'pending' \
         RETURNING id, type AS approval_type, title, requester_name, requester_type, \
                   requester_user_id, project_id, repository_id, run_id, task_id, resource, \
                   risk_level, context, rationale, evidence, deadline, status, \
                   decided_by_user_id, decided_by_name, decision_note, decided_at, created_at",
    )
    .bind(approval_id)
    .bind(context.organization.id)
    .bind(&payload.decision)
    .bind(context.user.id)
    .bind(&decider)
    .bind(note)
    .fetch_optional(&state.db)
    .await;
    match updated {
        Ok(Some(row)) => Json(ApprovalResponse {
            approval: ApprovalRecord::from(row),
        })
        .into_response(),
        Ok(None) => node_error(
            StatusCode::CONFLICT,
            format!("Approval already finalized ({})", existing.status),
        ),
        Err(error) => ApiError::internal(error).into_response(),
    }
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct PolicyRecord {
    pub id: Uuid,
    pub name: String,
    pub category: String,
    pub enforcement: String,
    pub description: String,
    #[serde(rename = "requireApprovalFor")]
    pub require_approval_for: Vec<String>,
    #[serde(rename = "updatedBy")]
    pub updated_by: String,
    #[serde(rename = "updatedAt")]
    pub updated_at: DateTime<Utc>,
}

#[derive(sqlx::FromRow)]
struct PolicyRow {
    id: Uuid,
    name: String,
    category: String,
    enforcement: String,
    description: String,
    require_approval_for: Vec<String>,
    updated_by: String,
    updated_at: DateTime<Utc>,
}

impl From<PolicyRow> for PolicyRecord {
    fn from(row: PolicyRow) -> Self {
        PolicyRecord {
            id: row.id,
            name: row.name,
            category: row.category,
            enforcement: row.enforcement,
            description: row.description,
            require_approval_for: row.require_approval_for,
            updated_by: row.updated_by,
            updated_at: row.updated_at,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct PolicyListResponse {
    pub policies: Vec<PolicyRecord>,
}

#[utoipa::path(
    get,
    path = "/api/v1/policies",
    tag = "governance",
    responses(
        (status = 200, description = "Governance policies", body = PolicyListResponse),
        (status = 401, description = "Unauthorized", body = ApiError)
    )
)]
pub async fn list_policies(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<PolicyListResponse>, ApiError> {
    let context = crate::api::auth::require_auth(&state, &headers).await?;
    let rows = sqlx::query_as::<_, PolicyRow>(
        r#"
        SELECT id, name, category, enforcement, description, require_approval_for, updated_by, updated_at
        FROM governance_policies
        WHERE organization_id = $1
        ORDER BY updated_at DESC, name ASC
        "#,
    )
    .bind(context.organization.id)
    .fetch_all(&state.db)
    .await
    .map_err(ApiError::internal)?;
    Ok(Json(PolicyListResponse {
        policies: rows.into_iter().map(PolicyRecord::from).collect(),
    }))
}

#[utoipa::path(
    delete,
    path = "/api/v1/policies/{policy_id}",
    tag = "governance",
    params(("policy_id" = Uuid, Path, description = "Policy identifier")),
    responses(
        (status = 200, description = "Policy deleted", body = crate::api::auth::OkResponse),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Insufficient permissions", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "Policy not found", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn delete_policy(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(policy_id): Path<Uuid>,
) -> Response {
    let context = match auth_context(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = require_permission(
        context.role,
        context.role.can_manage_members(),
        "governance:write",
    ) {
        return response;
    }
    match sqlx::query("DELETE FROM governance_policies WHERE id = $1 AND organization_id = $2")
        .bind(policy_id)
        .bind(context.organization.id)
        .execute(&state.db)
        .await
    {
        Ok(result) if result.rows_affected() > 0 => {
            Json(crate::api::auth::OkResponse { ok: true }).into_response()
        }
        Ok(_) => node_error(StatusCode::NOT_FOUND, "Policy not found"),
        Err(error) => ApiError::internal(error).into_response(),
    }
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct BudgetRecord {
    pub id: Uuid,
    pub scope: String,
    #[serde(rename = "scopeId", skip_serializing_if = "Option::is_none")]
    pub scope_id: Option<String>,
    #[serde(rename = "scopeName")]
    pub scope_name: String,
    #[serde(rename = "monthlyLimitUsd")]
    pub monthly_limit_usd: f64,
    #[serde(rename = "spentUsd")]
    pub spent_usd: f64,
    #[serde(rename = "alertThresholdPct")]
    pub alert_threshold_pct: f64,
    pub status: String,
    #[serde(rename = "updatedAt")]
    pub updated_at: DateTime<Utc>,
}

#[derive(sqlx::FromRow)]
struct BudgetRow {
    id: Uuid,
    scope: String,
    scope_id: Option<String>,
    scope_name: String,
    monthly_limit_cents: i64,
    spent_cents: i64,
    alert_threshold_pct: f64,
    status: String,
    updated_at: DateTime<Utc>,
}

impl From<BudgetRow> for BudgetRecord {
    fn from(row: BudgetRow) -> Self {
        BudgetRecord {
            id: row.id,
            scope: row.scope,
            scope_id: row.scope_id,
            scope_name: row.scope_name,
            monthly_limit_usd: row.monthly_limit_cents as f64 / 100.0,
            spent_usd: row.spent_cents as f64 / 100.0,
            alert_threshold_pct: row.alert_threshold_pct,
            status: row.status,
            updated_at: row.updated_at,
        }
    }
}

const BUDGET_COLUMNS: &str = "id, scope, scope_id, scope_name, monthly_limit_cents, \
    spent_cents, alert_threshold_pct, status, updated_at";

#[derive(Debug, Serialize, ToSchema)]
pub struct BudgetListResponse {
    pub budgets: Vec<BudgetRecord>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct BudgetResponse {
    pub budget: BudgetRecord,
}

#[utoipa::path(
    get,
    path = "/api/v1/budgets",
    tag = "governance",
    responses(
        (status = 200, description = "Budget limits", body = BudgetListResponse),
        (status = 401, description = "Unauthorized", body = ApiError)
    )
)]
pub async fn list_budgets(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<BudgetListResponse>, ApiError> {
    let context = crate::api::auth::require_auth(&state, &headers).await?;
    let rows = sqlx::query_as::<_, BudgetRow>(&format!(
        "SELECT {BUDGET_COLUMNS} FROM {} WHERE organization_id = $1 ORDER BY updated_at DESC",
        crate::spending::BUDGETS
    ))
    .bind(context.organization.id)
    .fetch_all(&state.db)
    .await
    .map_err(ApiError::internal)?;
    Ok(Json(BudgetListResponse {
        budgets: rows.into_iter().map(BudgetRecord::from).collect(),
    }))
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct CreateBudgetPayload {
    #[serde(default, rename = "scopeName")]
    pub scope_name: Option<String>,
    #[serde(default, rename = "monthlyLimitUsd")]
    pub monthly_limit_usd: Option<f64>,
    #[serde(default, rename = "spentUsd")]
    pub spent_usd: Option<f64>,
    #[serde(default, rename = "alertThresholdPct")]
    pub alert_threshold_pct: Option<f64>,
    #[serde(default)]
    pub scope: Option<String>,
    #[serde(default, rename = "scopeId")]
    pub scope_id: Option<String>,
}

const BUDGET_NO_PROJECT: &str = "Say which project this limit is for";
const BUDGET_INVALID: &str = "Valid budget scope name and positive monthly USD limit are required";

fn usd_to_cents(value: f64) -> Option<i64> {
    if !value.is_finite() {
        return None;
    }
    let cents = (value * 100.0).round();
    if cents > i64::MAX as f64 {
        return None;
    }
    Some(cents as i64)
}

#[utoipa::path(
    post,
    path = "/api/v1/budgets",
    tag = "governance",
    request_body = CreateBudgetPayload,
    responses(
        (status = 201, description = "Budget created", body = BudgetResponse),
        (status = 400, description = "Validation error", body = crate::api::auth::NodeErrorBody),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn create_budget(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<CreateBudgetPayload>,
) -> Response {
    let context = match auth_context(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = require_permission(
        context.role,
        context.role.can_manage_members(),
        "governance:write",
    ) {
        return response;
    }
    if payload.scope.as_deref() == Some("project") && opt_str(&payload.scope_id, 64).is_none() {
        return node_error(StatusCode::BAD_REQUEST, BUDGET_NO_PROJECT);
    }
    let scope_name = str_trunc(payload.scope_name.as_deref().unwrap_or_default(), 120);
    let monthly_cents = payload
        .monthly_limit_usd
        .filter(|value| value.is_finite() && *value > 0.0)
        .and_then(usd_to_cents)
        .filter(|cents| *cents > 0);
    let Some(monthly_cents) = monthly_cents.filter(|_| scope_name.chars().count() >= 2) else {
        return node_error(StatusCode::BAD_REQUEST, BUDGET_INVALID);
    };
    let spent_cents = payload
        .spent_usd
        .filter(|value| value.is_finite())
        .map(|value| usd_to_cents(value.max(0.0)).unwrap_or(0).max(0))
        .unwrap_or(0);
    let threshold = payload
        .alert_threshold_pct
        .filter(|value| value.is_finite())
        .unwrap_or(80.0)
        .clamp(10.0, 100.0);
    let scope = match payload.scope.as_deref() {
        Some("project") => "project",
        Some("agent") => "agent",
        _ => "organization",
    }
    .to_string();
    let ratio = spent_cents as f64 / monthly_cents as f64 * 100.0;
    let status = if ratio >= 100.0 {
        "exceeded"
    } else if ratio >= threshold {
        "warning"
    } else {
        "healthy"
    };
    let inserted = sqlx::query_as::<_, BudgetRow>(&format!(
        "INSERT INTO budget_limits \
            (organization_id, scope, scope_id, scope_name, monthly_limit_cents, spent_cents, alert_threshold_pct, status) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8) \
         RETURNING {BUDGET_COLUMNS}"
    ))
    .bind(context.organization.id)
    .bind(&scope)
    .bind(opt_str(&payload.scope_id, 64))
    .bind(&scope_name)
    .bind(monthly_cents)
    .bind(spent_cents)
    .bind(threshold)
    .bind(status)
    .fetch_one(&state.db)
    .await;
    let counted = match inserted {
        Ok(row) => {
            sqlx::query_as::<_, BudgetRow>(&format!(
                "SELECT {BUDGET_COLUMNS} FROM {} WHERE id = $1",
                crate::spending::BUDGETS
            ))
            .bind(row.id)
            .fetch_one(&state.db)
            .await
        }
        Err(error) => Err(error),
    };
    match counted {
        Ok(row) => (
            StatusCode::CREATED,
            Json(BudgetResponse {
                budget: BudgetRecord::from(row),
            }),
        )
            .into_response(),
        Err(error) => ApiError::internal(error).into_response(),
    }
}

#[utoipa::path(
    delete,
    path = "/api/v1/budgets/{budget_id}",
    tag = "governance",
    params(("budget_id" = Uuid, Path, description = "Budget identifier")),
    responses(
        (status = 200, description = "Budget deleted", body = crate::api::auth::OkResponse),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "Budget limit not found", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn delete_budget(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(budget_id): Path<Uuid>,
) -> Response {
    let context = match auth_context(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = require_permission(
        context.role,
        context.role.can_manage_members(),
        "governance:write",
    ) {
        return response;
    }
    match sqlx::query("DELETE FROM budget_limits WHERE id = $1 AND organization_id = $2")
        .bind(budget_id)
        .bind(context.organization.id)
        .execute(&state.db)
        .await
    {
        Ok(result) if result.rows_affected() > 0 => {
            Json(crate::api::auth::OkResponse { ok: true }).into_response()
        }
        Ok(_) => node_error(StatusCode::NOT_FOUND, "Budget limit not found"),
        Err(error) => ApiError::internal(error).into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn budget_validation_rejects_non_positive_limits() {
        assert_eq!(usd_to_cents(10.005), Some(1001));
        assert_eq!(usd_to_cents(0.001), Some(0));
        assert_eq!(usd_to_cents(f64::NAN), None);
        assert_eq!(usd_to_cents(f64::INFINITY), None);
        assert_eq!(usd_to_cents(1e30), None);
    }
}
