//! Brain sessions and orchestration plans: the deterministic plan engine over PostgreSQL.
//! Sessions own messages (JSONB), messages create plans, plans own steps, evidence and review
//! comments.

use std::collections::{HashMap, HashSet};

use axum::{
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{
    api::auth::node_error,
    auth::{AuthContext, Role},
    brain::{
        bench::{self, BenchBoardRecord},
        plan_engine::{
            classify_brain_request, detect_project_from_prompt, format_mode_label, redact_secrets,
            relevant_files_for, retrieve_scored_memory, valid_mode_hint, MemoryCandidate,
            PolicyInfo, ProjectRef, RepoRef, StepRecord,
        },
        scoped::{BrainScopeTarget, HumanMemoryDraft},
    },
    error::ApiError,
    governance::can_access_project_id,
    state::AppState,
};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/brain/bench", get(bench_board))
        .route("/api/v1/brain/context", get(brain_context))
        .route(
            "/api/v1/brain/sessions",
            get(list_sessions).post(create_session),
        )
        .route(
            "/api/v1/brain/sessions/{session_id}",
            axum::routing::delete(delete_session),
        )
        .route(
            "/api/v1/brain/sessions/{session_id}/messages",
            post(send_message),
        )
        .route("/api/v1/brain/plans", get(list_plans))
        .route("/api/v1/brain/launch", post(launch_plan_handler))
        .route(
            "/api/v1/brain/plans/{plan_id}/review-comments",
            post(add_review_comment),
        )
        .route(
            "/api/v1/brain/plans/{plan_id}/evidence",
            post(attach_evidence),
        )
        .route(
            "/api/v1/brain/plans/{plan_id}/complete",
            post(complete_plan),
        )
}

pub(crate) const ACCESS_DENIED: &str = "Access denied: you are not assigned to this project";
const VALID_EVIDENCE_KINDS: &[&str] = &[
    "test_run",
    "pr",
    "commit",
    "ci_workflow",
    "security_scan",
    "audit_log",
    "document",
    "manual_verification",
];

pub(crate) async fn auth_or_node_error(
    state: &AppState,
    headers: &HeaderMap,
) -> Result<AuthContext, Response> {
    crate::api::auth::require_auth(state, headers)
        .await
        .map_err(|_| node_error(StatusCode::UNAUTHORIZED, "Authentication required"))
}

pub(crate) fn require_writer_node(role: Role, permission: &str) -> Result<(), Response> {
    if role.can_create_project() {
        Ok(())
    } else {
        Err(node_error(
            StatusCode::FORBIDDEN,
            format!("Insufficient role permissions ({permission} required)"),
        ))
    }
}

pub(crate) fn s(value: &Option<String>, max: usize) -> String {
    value
        .as_deref()
        .unwrap_or("")
        .trim()
        .chars()
        .take(max)
        .collect()
}

pub(crate) fn so(value: &Option<String>, max: usize) -> Option<String> {
    let text = s(value, max);
    if text.is_empty() {
        None
    } else {
        Some(text)
    }
}

pub(crate) async fn actor_name(state: &AppState, user_id: Uuid, email_fallback: &str) -> String {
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

/// Projects the caller may see: privileged roles see the org, others their own
/// and member projects. Used to filter lists the Node way (canAccessProjectId).
pub(crate) async fn accessible_project_ids(
    state: &AppState,
    context: &AuthContext,
) -> HashSet<Uuid> {
    if matches!(context.role, Role::Owner | Role::Admin) {
        let rows: Vec<Uuid> =
            sqlx::query_scalar("SELECT id FROM projects WHERE organization_id = $1")
                .bind(context.organization.id)
                .fetch_all(&state.db)
                .await
                .unwrap_or_default();
        return rows.into_iter().collect();
    }
    let rows: Vec<Uuid> = sqlx::query_scalar(
        "SELECT id FROM projects WHERE organization_id = $1 AND (owner_id = $2 \
         OR EXISTS (SELECT 1 FROM project_members pm WHERE pm.project_id = projects.id AND pm.user_id = $2))",
    )
    .bind(context.organization.id)
    .bind(context.user.id)
    .fetch_all(&state.db)
    .await
    .unwrap_or_default();
    rows.into_iter().collect()
}

pub(crate) fn can_see(
    privileged: bool,
    accessible: &HashSet<Uuid>,
    project_id: Option<Uuid>,
) -> bool {
    privileged
        || project_id.is_none()
        || project_id
            .map(|id| accessible.contains(&id))
            .unwrap_or(false)
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct SessionRecord {
    pub id: Uuid,
    pub title: String,
    #[serde(rename = "projectId", skip_serializing_if = "Option::is_none")]
    pub project_id: Option<Uuid>,
    pub status: String,
    #[serde(rename = "activePlanId", skip_serializing_if = "Option::is_none")]
    pub active_plan_id: Option<Uuid>,
    pub messages: Vec<Value>,
    #[serde(rename = "createdByUserId", skip_serializing_if = "Option::is_none")]
    pub created_by_user_id: Option<Uuid>,
    #[serde(rename = "createdByName", skip_serializing_if = "Option::is_none")]
    pub created_by_name: Option<String>,
    #[serde(rename = "createdAt")]
    pub created_at: DateTime<Utc>,
    #[serde(rename = "updatedAt")]
    pub updated_at: DateTime<Utc>,
}

#[derive(sqlx::FromRow)]
struct SessionRow {
    id: Uuid,
    project_id: Option<Uuid>,
    title: String,
    status: String,
    active_plan_id: Option<Uuid>,
    messages: Value,
    created_by: Option<Uuid>,
    created_by_name: String,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

const SESSION_COLUMNS: &str = "id, project_id, title, status, active_plan_id, messages, \
    created_by, created_by_name, created_at, updated_at";

impl From<SessionRow> for SessionRecord {
    fn from(row: SessionRow) -> Self {
        SessionRecord {
            id: row.id,
            title: row.title,
            project_id: row.project_id,
            status: row.status,
            active_plan_id: row.active_plan_id,
            messages: row.messages.as_array().cloned().unwrap_or_default(),
            created_by_user_id: row.created_by,
            created_by_name: if row.created_by_name.is_empty() {
                None
            } else {
                Some(row.created_by_name)
            },
            created_at: row.created_at,
            updated_at: row.updated_at,
        }
    }
}

async fn load_session(
    state: &AppState,
    organization_id: Uuid,
    session_id: Uuid,
) -> anyhow::Result<Option<SessionRecord>> {
    let row = sqlx::query_as::<_, SessionRow>(&format!(
        "SELECT {SESSION_COLUMNS} FROM brain_sessions WHERE organization_id = $1 AND id = $2"
    ))
    .bind(organization_id)
    .bind(session_id)
    .fetch_optional(&state.db)
    .await?;
    Ok(row.map(SessionRecord::from))
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct PlanRecord {
    pub id: Uuid,
    #[serde(rename = "sessionId")]
    pub session_id: Uuid,
    #[serde(rename = "projectId", skip_serializing_if = "Option::is_none")]
    pub project_id: Option<Uuid>,
    pub title: String,
    pub objective: String,
    pub mode: String,
    pub stage: String,
    #[serde(rename = "riskLevel")]
    pub risk_level: String,
    #[serde(rename = "deliveryState")]
    pub delivery_state: String,
    pub paused: bool,
    #[serde(rename = "involvedVerticalIds")]
    pub involved_vertical_ids: Vec<String>,
    #[serde(rename = "securityPolicyGate")]
    pub security_policy_gate: Value,
    pub steps: Vec<StepRecord>,
    pub evidence: Vec<Value>,
    #[serde(rename = "reviewComments")]
    pub review_comments: Vec<Value>,
    /// Collaboration artifacts (Phase 9). Persisted inside the `review_comments`
    /// JSONB document under an internal marker and partitioned back out on read:
    /// the document model has no artifacts column and no migration was in scope.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub artifacts: Vec<Value>,
    /// Automated review reports for this plan, newest first (Phase 9), persisted
    /// alongside the artifacts in the same document.
    #[serde(rename = "reviews", skip_serializing_if = "Vec::is_empty")]
    pub reviews: Vec<Value>,
    #[serde(rename = "reviewReportId", skip_serializing_if = "Option::is_none")]
    pub review_report_id: Option<String>,
    #[serde(rename = "prUrl", skip_serializing_if = "Option::is_none")]
    pub pr_url: Option<String>,
    #[serde(rename = "estimatedCostUsd")]
    pub estimated_cost_usd: f64,
    #[serde(rename = "actualCostUsd")]
    pub actual_cost_usd: f64,
    #[serde(rename = "createdBy", skip_serializing_if = "Option::is_none")]
    pub created_by: Option<String>,
    #[serde(rename = "createdAt")]
    pub created_at: DateTime<Utc>,
    #[serde(rename = "updatedAt")]
    pub updated_at: DateTime<Utc>,
    #[serde(rename = "completedAt", skip_serializing_if = "Option::is_none")]
    pub completed_at: Option<DateTime<Utc>>,
}

#[derive(sqlx::FromRow)]
pub(crate) struct PlanRow {
    id: Uuid,
    session_id: Uuid,
    project_id: Option<Uuid>,
    title: String,
    objective: String,
    mode: String,
    stage: String,
    risk_level: String,
    delivery_state: String,
    paused: bool,
    involved_vertical_ids: Vec<String>,
    security_gate: Value,
    steps: Value,
    evidence: Value,
    review_comments: Value,
    created_by: String,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
    completed_at: Option<DateTime<Utc>>,
}

pub(crate) const PLAN_COLUMNS: &str = "id, session_id, project_id, title, objective, mode, stage, \
    risk_level, delivery_state, paused, involved_vertical_ids, security_gate, steps, \
    evidence, review_comments, created_by, created_at, updated_at, completed_at";

/// Internal markers partitioning the plan's `review_comments` JSONB document into
/// review comments (unmarked), collaboration artifacts, review reports and one
/// plan-meta entry carrying `reviewReportId`/`prUrl` (Phase 9 document model).
pub(crate) const ARTIFACT_MARKER: &str = "_keplerArtifact";
pub(crate) const REVIEW_MARKER: &str = "_keplerReview";
pub(crate) const PLAN_META_MARKER: &str = "_keplerPlanMeta";

fn marked(document: &Value, marker: &str) -> Value {
    let mut stamped = document.clone();
    if let Some(object) = stamped.as_object_mut() {
        object.insert(marker.to_string(), Value::Bool(true));
    }
    stamped
}

fn unmarked(document: &Value, marker: &str) -> Value {
    let mut clean = document.clone();
    if let Some(object) = clean.as_object_mut() {
        object.remove(marker);
    }
    clean
}

impl From<PlanRow> for PlanRecord {
    fn from(row: PlanRow) -> Self {
        let mut comments: Vec<Value> = Vec::new();
        let mut artifacts: Vec<Value> = Vec::new();
        let mut reviews: Vec<Value> = Vec::new();
        let mut review_report_id: Option<String> = None;
        let mut pr_url: Option<String> = None;
        for document in row.review_comments.as_array().cloned().unwrap_or_default() {
            let is_marked =
                |marker: &str| document.get(marker).and_then(Value::as_bool) == Some(true);
            if is_marked(PLAN_META_MARKER) {
                review_report_id = document
                    .get("reviewReportId")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                pr_url = document
                    .get("prUrl")
                    .and_then(Value::as_str)
                    .map(str::to_string);
            } else if is_marked(REVIEW_MARKER) {
                reviews.push(unmarked(&document, REVIEW_MARKER));
            } else if is_marked(ARTIFACT_MARKER) {
                artifacts.push(unmarked(&document, ARTIFACT_MARKER));
            } else {
                comments.push(document);
            }
        }
        PlanRecord {
            id: row.id,
            session_id: row.session_id,
            project_id: row.project_id,
            title: row.title,
            objective: row.objective,
            mode: row.mode,
            stage: row.stage,
            risk_level: row.risk_level,
            delivery_state: row.delivery_state,
            paused: row.paused,
            involved_vertical_ids: row.involved_vertical_ids,
            security_policy_gate: row.security_gate,
            steps: serde_json::from_value(row.steps).unwrap_or_default(),
            evidence: row.evidence.as_array().cloned().unwrap_or_default(),
            review_comments: comments,
            artifacts,
            reviews,
            review_report_id,
            pr_url,
            estimated_cost_usd: 0.0,
            actual_cost_usd: 0.0,
            created_by: if row.created_by.is_empty() {
                None
            } else {
                Some(row.created_by)
            },
            created_at: row.created_at,
            updated_at: row.updated_at,
            completed_at: row.completed_at,
        }
    }
}

impl PlanRecord {
    /// The full `review_comments` document to persist: plain comments in order,
    /// then artifacts and review reports (newest first, marker-stamped) and the
    /// plan-meta entry when a review report id or PR url is set.
    pub(crate) fn stored_review_comment_documents(&self) -> Vec<Value> {
        let mut documents = self.review_comments.clone();
        documents.extend(
            self.artifacts
                .iter()
                .map(|artifact| marked(artifact, ARTIFACT_MARKER)),
        );
        documents.extend(
            self.reviews
                .iter()
                .map(|review| marked(review, REVIEW_MARKER)),
        );
        if self.review_report_id.is_some() || self.pr_url.is_some() {
            let mut meta = serde_json::Map::new();
            meta.insert(PLAN_META_MARKER.to_string(), Value::Bool(true));
            meta.insert(
                "reviewReportId".to_string(),
                self.review_report_id
                    .clone()
                    .map_or(Value::Null, Value::String),
            );
            meta.insert(
                "prUrl".to_string(),
                self.pr_url.clone().map_or(Value::Null, Value::String),
            );
            documents.push(Value::Object(meta));
        }
        documents
    }
}

/// Loads one plan row `FOR UPDATE` inside the caller's transaction (Phase 9
/// lifecycle mutations, where Node mutates shared plan state in place).
pub(crate) async fn load_plan_for_update(
    tx: &mut sqlx::PgConnection,
    organization_id: Uuid,
    plan_id: Uuid,
) -> anyhow::Result<Option<PlanRecord>> {
    let row = sqlx::query_as::<_, PlanRow>(&format!(
        "SELECT {PLAN_COLUMNS} FROM brain_plans WHERE organization_id = $1 AND id = $2 FOR UPDATE"
    ))
    .bind(organization_id)
    .bind(plan_id)
    .fetch_optional(&mut *tx)
    .await?;
    Ok(row.map(PlanRecord::from))
}

pub(crate) async fn load_plan(
    state: &AppState,
    organization_id: Uuid,
    plan_id: Uuid,
) -> anyhow::Result<Option<PlanRecord>> {
    let row = sqlx::query_as::<_, PlanRow>(&format!(
        "SELECT {PLAN_COLUMNS} FROM brain_plans WHERE organization_id = $1 AND id = $2"
    ))
    .bind(organization_id)
    .bind(plan_id)
    .fetch_optional(&state.db)
    .await?;
    Ok(row.map(PlanRecord::from))
}

pub(crate) async fn load_policies(state: &AppState, organization_id: Uuid) -> Vec<PolicyInfo> {
    sqlx::query_as::<_, (String, String, String, Vec<String>)>(
        "SELECT name, description, enforcement, require_approval_for \
         FROM governance_policies WHERE organization_id = $1",
    )
    .bind(organization_id)
    .fetch_all(&state.db)
    .await
    .unwrap_or_default()
    .into_iter()
    .map(
        |(name, description, enforcement, require_approval_for)| PolicyInfo {
            name,
            description,
            enforcement,
            require_approval_for,
        },
    )
    .collect()
}

fn parse_path_uuid(raw: &str) -> Option<Uuid> {
    raw.trim().parse::<Uuid>().ok()
}

#[utoipa::path(
    get,
    path = "/api/v1/brain/bench",
    tag = "brain",
    responses(
        (status = 200, description = "Bench board", body = BenchBoardRecord),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn bench_board(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if let Err(response) = auth_or_node_error(&state, &headers).await {
        return response;
    }
    let mut board = bench::build_bench_board(
        bench::load_route_table().as_ref(),
        bench::load_engines_state().as_ref(),
    );
    board.last_run = bench::read_last_bench_run();
    Json(board).into_response()
}

#[derive(Debug, Deserialize)]
pub struct BrainContextQuery {
    #[serde(rename = "projectId", default)]
    pub project_id: Option<String>,
}

#[utoipa::path(
    get,
    path = "/api/v1/brain/context",
    tag = "brain",
    params(("projectId" = Option<String>, Query, description = "Project identifier")),
    responses(
        (status = 200, description = "Project context bundle", body = serde_json::Value),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Forbidden", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "Project not found", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn brain_context(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<BrainContextQuery>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    let org = context.organization.id;
    let requested = so(&query.project_id, 64);
    let mut project: Option<ProjectRef> = None;
    if let Some(raw) = &requested {
        let parsed = raw.parse::<Uuid>().ok();
        let row = match parsed {
            Some(project_id) => {
                sqlx::query_as::<_, (Uuid, Uuid, String, String, String, String, String)>(
                    "SELECT id, organization_id, key, name, environment, status, description \
                 FROM projects WHERE id = $1",
                )
                .bind(project_id)
                .fetch_optional(&state.db)
                .await
            }
            None => Ok(None),
        };
        let row = match row {
            Ok(row) => row,
            Err(error) => return ApiError::internal(error).into_response(),
        };
        let Some((id, owner_org, key, name, environment, status, description)) = row else {
            return node_error(StatusCode::NOT_FOUND, "Project not found");
        };
        if owner_org != org || !can_access_project_id(&state, &context, Some(id)).await {
            return node_error(StatusCode::FORBIDDEN, ACCESS_DENIED);
        }
        project = Some(ProjectRef {
            id,
            key,
            name,
            environment,
            status,
            description,
        });
    }

    let accessible = accessible_project_ids(&state, &context).await;
    let privileged = matches!(context.role, Role::Owner | Role::Admin);
    let project_filter = project.as_ref().map(|p| p.id);
    let seen = |pid: Option<Uuid>| match project_filter {
        Some(wanted) => pid == Some(wanted),
        None => can_see(privileged, &accessible, pid),
    };

    #[derive(sqlx::FromRow)]
    struct RepoRow {
        id: Uuid,
        project_id: Uuid,
        full_name: String,
        default_branch: String,
        sync_status: String,
        index_status: Option<String>,
        indexed_commit_sha: Option<String>,
        snapshot: Option<Value>,
    }
    let repos = sqlx::query_as::<_, RepoRow>(
        "SELECT id, project_id, full_name, default_branch, sync_status, index_status, \
         indexed_commit_sha, snapshot FROM repositories WHERE organization_id = $1 \
         ORDER BY created_at DESC",
    )
    .bind(org)
    .fetch_all(&state.db)
    .await
    .unwrap_or_default();
    let scoped_repos: Vec<&RepoRow> = repos
        .iter()
        .filter(|repo| seen(Some(repo.project_id)))
        .collect();

    let mut tech_stack: Vec<String> = Vec::new();
    let mut open_prs: Vec<Value> = Vec::new();
    for repo in &scoped_repos {
        if let Some(language) = repo
            .snapshot
            .as_ref()
            .and_then(|snap| snap.get("language"))
            .and_then(Value::as_str)
        {
            if !tech_stack.iter().any(|t| t == language) {
                tech_stack.push(language.to_string());
            }
        }
        if let Some(prs) = repo
            .snapshot
            .as_ref()
            .and_then(|snap| snap.get("pullRequests"))
            .and_then(Value::as_array)
        {
            for pr in prs {
                if pr.get("state").and_then(Value::as_str) == Some("open") {
                    open_prs.push(json!({
                        "repoFullName": repo.full_name,
                        "number": pr.get("number").cloned().unwrap_or(Value::Null),
                        "title": pr.get("title").and_then(Value::as_str).unwrap_or(""),
                        "author": pr.get("author").and_then(Value::as_str).unwrap_or(""),
                        "url": pr.get("url").and_then(Value::as_str).unwrap_or(""),
                    }));
                }
            }
        }
    }

    #[derive(sqlx::FromRow)]
    struct KrRow {
        name: String,
        files_indexed: i32,
        last_commit_sha: Option<String>,
        status: String,
        indexed_at: DateTime<Utc>,
    }
    let kr_rows = sqlx::query_as::<_, KrRow>(
        "SELECT name, files_indexed, last_commit_sha, status, indexed_at \
         FROM knowledge_repositories WHERE organization_id = $1 \
           AND ($2::uuid IS NULL OR project_id = $2)",
    )
    .bind(org)
    .bind(project_filter)
    .fetch_all(&state.db)
    .await
    .unwrap_or_default();
    if project_filter.is_some() && !kr_rows.is_empty() {
        let langs: Vec<String> = sqlx::query_scalar(
            "SELECT DISTINCT language FROM knowledge_nodes \
             WHERE organization_id = $1 AND repository_id IN \
               (SELECT id FROM knowledge_repositories WHERE organization_id = $1 AND project_id = $2) \
             ORDER BY language LIMIT 20",
        )
        .bind(org)
        .bind(project_filter)
        .fetch_all(&state.db)
        .await
        .unwrap_or_default();
        for lang in langs {
            if !tech_stack.iter().any(|t| t == &lang) {
                tech_stack.push(lang);
            }
        }
    }
    let intelligence_summary = if kr_rows.is_empty() {
        Value::Null
    } else {
        let node_names: Vec<String> = if let Some(pid) = project_filter {
            sqlx::query_scalar(
                "SELECT DISTINCT n.name FROM knowledge_nodes n \
                 JOIN knowledge_repositories kr ON kr.id = n.repository_id \
                 WHERE n.organization_id = $1 AND kr.project_id = $2 ORDER BY n.name LIMIT 12",
            )
            .bind(org)
            .bind(pid)
            .fetch_all(&state.db)
            .await
            .unwrap_or_default()
        } else {
            Vec::new()
        };
        json!({
            "indexedRepositories": kr_rows.len(),
            "totalFilesIndexed": kr_rows.iter().map(|r| r.files_indexed).sum::<i32>(),
            "totalApiEndpoints": 0,
            "totalDatabaseSchemas": 0,
            "totalTestSuites": 0,
            "architectureNodes": node_names,
            "provenance": kr_rows.iter().map(|r| json!({
                "repositoryFullName": r.name,
                "branch": "",
                "commitSha": r.last_commit_sha.as_deref().map(|sha| sha.chars().take(12).collect::<String>()).unwrap_or_default(),
                "indexedAt": r.indexed_at,
                "status": r.status,
            })).collect::<Vec<_>>(),
        })
    };

    let memory_rows = state
        .scoped_brain
        .list_human_memories(org, false)
        .await
        .unwrap_or_default();
    let candidates = memory_candidates(&memory_rows);
    let scoped_memory = match crate::brain::recall::recall_memory_candidates(
        &state.db,
        org,
        project_filter,
        &[],
        "",
        &accessible,
        privileged,
        20,
    )
    .await
    {
        Ok(hits) => hits,
        Err(error) => {
            tracing::warn!(%error, "SQL memory recall failed; using in-memory oracle");
            retrieve_scored_memory(
                &candidates,
                project_filter,
                &[],
                "",
                &accessible,
                privileged,
                20,
            )
        }
    };

    let policies = load_policies(&state, org).await;
    let security_constraints: Vec<String> = policies
        .iter()
        .filter(|p| p.enforcement == "enforce")
        .map(|p| format!("{}: {}", p.name, p.description))
        .collect();

    let active_tasks: Vec<Value> = sqlx::query_as::<_, (Uuid, String, String, String, String, Option<String>)>(
        "SELECT id, key, title, status, priority, vertical_id FROM project_task_cards \
         WHERE organization_id = $1 AND status <> 'done' \
           AND ($2::uuid IS NULL OR project_id = $2) ORDER BY seq DESC LIMIT 10",
    )
    .bind(org)
    .bind(project_filter)
    .fetch_all(&state.db)
    .await
    .unwrap_or_default()
    .into_iter()
    .map(|(id, key, title, status, priority, vertical_id)| {
        json!({ "id": id, "key": key, "title": title, "status": status, "priority": priority, "verticalId": vertical_id })
    })
    .collect();

    let recent_runs: Vec<Value> = sqlx::query_as::<_, (Uuid, String, String)>(
        "SELECT id, status, goal FROM runs WHERE project_id = $1 ORDER BY created_at DESC LIMIT 8",
    )
    .bind(project_filter)
    .fetch_all(&state.db)
    .await
    .unwrap_or_default()
    .into_iter()
    .map(
        |(id, status, goal)| json!({ "id": id, "provider": "", "status": status, "summary": goal }),
    )
    .collect();

    let active_incidents: Vec<Value> = sqlx::query_as::<_, (Uuid, String, String, String)>(
        "SELECT id, title, severity, status FROM incidents \
         WHERE organization_id = $1 AND status <> 'resolved' \
           AND ($2::uuid IS NULL OR project_id = $2) ORDER BY created_at DESC LIMIT 6",
    )
    .bind(org)
    .bind(project_filter)
    .fetch_all(&state.db)
    .await
    .unwrap_or_default()
    .into_iter()
    .map(|(id, title, severity, status)| json!({ "id": id, "title": title, "severity": severity, "status": status }))
    .collect();

    let adrs: Vec<Value> = sqlx::query_as::<_, (Uuid, String, DateTime<Utc>)>(
        "SELECT id, title, updated_at FROM knowledge_documents \
         WHERE organization_id = $1 AND category = 'adr' \
           AND ($2::uuid IS NULL OR project_id = $2) ORDER BY updated_at DESC LIMIT 8",
    )
    .bind(org)
    .bind(project_filter)
    .fetch_all(&state.db)
    .await
    .unwrap_or_default()
    .into_iter()
    .map(|(id, title, updated_at)| json!({ "id": id, "title": title, "updatedAt": updated_at }))
    .collect();

    let technical_debt: Vec<Value> = scoped_memory
        .iter()
        .filter(|m| m.memory_type == "technical_debt")
        .take(6)
        .map(|m| json!({ "id": m.id, "title": m.title, "content": m.content }))
        .collect();
    let recent_decisions: Vec<Value> = scoped_memory
        .iter()
        .filter(|m| m.memory_type == "engineering_decision" || m.status == "approved_decision")
        .take(8)
        .map(|m| {
            json!({
                "id": m.id, "title": m.title, "version": m.version,
                "status": m.status, "updatedAt": m.updated_at,
            })
        })
        .collect();

    let bundle = json!({
        "project": project.as_ref().map(|p| json!({
            "id": p.id, "key": p.key, "name": p.name,
            "description": p.description, "environment": p.environment, "status": p.status,
        })),
        "repositories": scoped_repos.iter().map(|repo| json!({
            "id": repo.id,
            "fullName": repo.full_name,
            "defaultBranch": repo.default_branch,
            "language": repo.snapshot.as_ref().and_then(|snap| snap.get("language")).and_then(Value::as_str),
            "syncStatus": repo.sync_status,
            "indexStatus": repo.index_status,
            "indexedCommitSha": repo.indexed_commit_sha,
        })).collect::<Vec<_>>(),
        "techStack": tech_stack,
        "intelligenceSummary": intelligence_summary,
        "activeTasks": active_tasks,
        "openPullRequests": open_prs.into_iter().take(10).collect::<Vec<_>>(),
        "recentRuns": recent_runs,
        "activeIncidents": active_incidents,
        "adrs": adrs,
        "technicalDebt": technical_debt,
        "securityConstraints": security_constraints,
        "recentDecisions": recent_decisions,
        "scopedMemoryCount": scoped_memory.len(),
        // The count alone says a note exists, not which; list what will be injected.
        "scopedMemory": scoped_memory
            .iter()
            .take(30)
            .map(|m| json!({
                "id": m.id, "title": m.title, "type": m.memory_type, "status": m.status,
            }))
            .collect::<Vec<_>>(),
    });
    Json(json!({ "context": bundle })).into_response()
}

pub(crate) fn memory_candidates(
    rows: &[crate::brain::scoped::HumanMemoryRow],
) -> Vec<MemoryCandidate> {
    rows.iter()
        .map(|row| {
            let record = crate::brain::memory::MemoryEntryRecord::from(row.clone());
            MemoryCandidate {
                id: record.id,
                memory_type: record.memory_type,
                title: record.title,
                content: record.content,
                status: record.status,
                project_id: record.project_id,
                vertical_id: record.vertical_id,
                confidence: record.confidence,
                version: record.version,
                updated_at: record.updated_at,
            }
        })
        .collect()
}

#[derive(Debug, Serialize, ToSchema)]
pub struct SessionListResponse {
    pub sessions: Vec<SessionRecord>,
}

#[utoipa::path(
    get,
    path = "/api/v1/brain/sessions",
    tag = "brain",
    responses(
        (status = 200, description = "Brain sessions", body = SessionListResponse),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn list_sessions(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    let accessible = accessible_project_ids(&state, &context).await;
    let privileged = matches!(context.role, Role::Owner | Role::Admin);
    let rows = sqlx::query_as::<_, SessionRow>(&format!(
        "SELECT {SESSION_COLUMNS} FROM brain_sessions WHERE organization_id = $1 \
         ORDER BY created_at DESC, id DESC"
    ))
    .bind(context.organization.id)
    .fetch_all(&state.db)
    .await;
    match rows {
        Ok(rows) => {
            let mut sessions: Vec<SessionRecord> = rows
                .into_iter()
                .map(SessionRecord::from)
                .filter(|session| can_see(privileged, &accessible, session.project_id))
                .collect();
            name_leads(&state, context.organization.id, &mut sessions).await;
            Json(SessionListResponse { sessions }).into_response()
        }
        Err(error) => ApiError::internal(error).into_response(),
    }
}

/// Every project has a conversation called "Lead": in a list they are told apart by what was asked.
async fn name_leads(state: &AppState, organization: Uuid, sessions: &mut [SessionRecord]) {
    use crate::orchestrator::chat::lead;
    let unnamed = |session: &SessionRecord| {
        session.title == lead::UNTITLED && session.project_id == Some(session.id)
    };
    let ids: Vec<String> = sessions
        .iter()
        .filter(|session| unnamed(session))
        .map(|session| session.id.to_string())
        .collect();
    if ids.is_empty() {
        return;
    }
    match lead::titles(&state.db, organization, &ids).await {
        Ok(titles) => {
            for session in sessions.iter_mut().filter(|session| unnamed(session)) {
                if let Some(title) = titles.get(&session.id.to_string()) {
                    session.title.clone_from(title);
                }
            }
        }
        Err(error) => {
            tracing::warn!(%error, "the conversations of the leads keep their plain title")
        }
    }
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct CreateSessionPayload {
    #[serde(default)]
    pub title: Option<String>,
    #[serde(rename = "projectId", default)]
    pub project_id: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct SessionResponse {
    pub session: SessionRecord,
}

#[utoipa::path(
    post,
    path = "/api/v1/brain/sessions",
    tag = "brain",
    request_body = CreateSessionPayload,
    responses(
        (status = 201, description = "Session created", body = SessionResponse),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Forbidden", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn create_session(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<CreateSessionPayload>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    let raw_project = so(&body.project_id, 64);
    let mut project_id: Option<Uuid> = None;
    if let Some(raw) = &raw_project {
        let parsed = raw.parse::<Uuid>().ok();
        let allowed = match parsed {
            Some(pid) => {
                // Privileged callers pass the access rule even for a missing project
                // (Node parity), but the FK cannot store a dangling reference: a
                // project outside the organization is denied uniformly.
                let exists: bool = sqlx::query_scalar(
                    "SELECT EXISTS (SELECT 1 FROM projects WHERE organization_id = $1 AND id = $2)",
                )
                .bind(context.organization.id)
                .bind(pid)
                .fetch_one(&state.db)
                .await
                .unwrap_or(false);
                exists && can_access_project_id(&state, &context, Some(pid)).await
            }
            None => false,
        };
        if !allowed {
            return node_error(StatusCode::FORBIDDEN, ACCESS_DENIED);
        }
        project_id = parsed;
    }
    let title = so(&body.title, 120).unwrap_or_else(|| "New Engineering Session".to_string());
    let name = actor_name(&state, context.user.id, &context.user.email).await;
    let session_id = Uuid::new_v4();
    let row = sqlx::query_as::<_, SessionRow>(&format!(
        "INSERT INTO brain_sessions \
            (id, organization_id, project_id, title, created_by, created_by_name) \
         VALUES ($1, $2, $3, $4, $5, $6) RETURNING {SESSION_COLUMNS}"
    ))
    .bind(session_id)
    .bind(context.organization.id)
    .bind(project_id)
    .bind(&title)
    .bind(context.user.id)
    .bind(&name)
    .fetch_one(&state.db)
    .await;
    match row {
        Ok(row) => (
            StatusCode::CREATED,
            Json(SessionResponse {
                session: row.into(),
            }),
        )
            .into_response(),
        Err(error) => ApiError::internal(error).into_response(),
    }
}

#[utoipa::path(
    delete,
    path = "/api/v1/brain/sessions/{session_id}",
    tag = "brain",
    params(("session_id" = String, Path, description = "Session identifier")),
    responses(
        (status = 200, description = "Session deleted", body = crate::api::auth::OkResponse),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Forbidden", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "Session not found", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn delete_session(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(session_id): Path<String>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = require_writer_node(context.role, "tasks:write") {
        return response;
    }
    let Some(session_uuid) = parse_path_uuid(&session_id) else {
        return node_error(StatusCode::NOT_FOUND, "Brain session not found");
    };
    let session = match load_session(&state, context.organization.id, session_uuid).await {
        Ok(session) => session,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let Some(session) = session else {
        return node_error(StatusCode::NOT_FOUND, "Brain session not found");
    };
    if !can_access_project_id(&state, &context, session.project_id).await {
        return node_error(StatusCode::FORBIDDEN, ACCESS_DENIED);
    }
    match sqlx::query("DELETE FROM brain_sessions WHERE organization_id = $1 AND id = $2")
        .bind(context.organization.id)
        .bind(session_uuid)
        .execute(&state.db)
        .await
    {
        Ok(_) => Json(crate::api::auth::OkResponse { ok: true }).into_response(),
        Err(error) => ApiError::internal(error).into_response(),
    }
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct SendMessagePayload {
    #[serde(default)]
    pub content: Option<String>,
    #[serde(rename = "projectId", default)]
    pub project_id: Option<String>,
    #[serde(rename = "modeHint", default)]
    pub mode_hint: Option<String>,
    #[serde(rename = "createTasks", default)]
    pub create_tasks: Option<bool>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct SendMessageResponse {
    pub session: SessionRecord,
    pub plan: PlanRecord,
    pub approval: Option<Value>,
    #[serde(rename = "memoriesUsed")]
    pub memories_used: Vec<crate::brain::memory::MemoryEntryRecord>,
    #[serde(rename = "modelResolution")]
    pub model_resolution: Value,
}

pub(crate) async fn load_project_ref(
    state: &AppState,
    organization_id: Uuid,
    project_id: Uuid,
) -> anyhow::Result<Option<ProjectRef>> {
    let row = sqlx::query_as::<_, (Uuid, String, String, String, String, String)>(
        "SELECT id, key, name, environment, status, description FROM projects \
         WHERE organization_id = $1 AND id = $2",
    )
    .bind(organization_id)
    .bind(project_id)
    .fetch_optional(&state.db)
    .await?;
    Ok(row.map(
        |(id, key, name, environment, status, description)| ProjectRef {
            id,
            key,
            name,
            environment,
            status,
            description,
        },
    ))
}

#[utoipa::path(
    post,
    path = "/api/v1/brain/sessions/{session_id}/messages",
    tag = "brain",
    params(("session_id" = String, Path, description = "Session identifier")),
    request_body = SendMessagePayload,
    responses(
        (status = 201, description = "Plan created", body = SendMessageResponse),
        (status = 400, description = "Validation error", body = crate::api::auth::NodeErrorBody),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Forbidden", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "Session not found", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn send_message(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(session_id): Path<String>,
    Json(body): Json<SendMessagePayload>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = require_writer_node(context.role, "tasks:write") {
        return response;
    }
    let org = context.organization.id;
    let session_uuid = parse_path_uuid(&session_id);
    let idempotency_key: Option<String> = headers
        .get("idempotency-key")
        .and_then(|value| value.to_str().ok())
        .map(|value| value.trim().chars().take(120).collect::<String>())
        .filter(|value| !value.is_empty());
    if let (Some(key), Some(session_uuid)) = (&idempotency_key, session_uuid) {
        let cached: Option<(i32, Value)> = sqlx::query_as(
            "SELECT status, payload FROM brain_plan_idempotency \
             WHERE organization_id = $1 AND user_id = $2 AND session_id = $3 AND idempotency_key = $4",
        )
        .bind(org)
        .bind(context.user.id)
        .bind(session_uuid)
        .bind(key)
        .fetch_optional(&state.db)
        .await
        .unwrap_or(None);
        if let Some((status, payload)) = cached {
            let status_code = StatusCode::from_u16(status as u16).unwrap_or(StatusCode::CREATED);
            return (status_code, Json(payload)).into_response();
        }
    }

    let Some(session_uuid) = session_uuid else {
        return node_error(StatusCode::NOT_FOUND, "Brain session not found");
    };
    let session = match load_session(&state, org, session_uuid).await {
        Ok(session) => session,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let Some(session) = session else {
        return node_error(StatusCode::NOT_FOUND, "Brain session not found");
    };
    if !can_access_project_id(&state, &context, session.project_id).await {
        return node_error(StatusCode::FORBIDDEN, ACCESS_DENIED);
    }

    let prompt_raw = s(&body.content, 4000);
    if prompt_raw.chars().count() < 3 {
        return node_error(
            StatusCode::BAD_REQUEST,
            "Message content must be at least 3 characters",
        );
    }
    let prompt = redact_secrets(&prompt_raw);
    let raw_project = so(&body.project_id, 64);
    let mut project_uuid: Option<Uuid> = session.project_id;
    if let Some(raw) = &raw_project {
        let parsed = raw.parse::<Uuid>().ok();
        let allowed = match parsed {
            Some(pid) => can_access_project_id(&state, &context, Some(pid)).await,
            None => matches!(context.role, Role::Owner | Role::Admin),
        };
        if !allowed {
            return node_error(StatusCode::FORBIDDEN, ACCESS_DENIED);
        }
        project_uuid = parsed;
    }
    let mode_hint = valid_mode_hint(body.mode_hint.as_deref());

    let accessible = accessible_project_ids(&state, &context).await;
    let privileged = matches!(context.role, Role::Owner | Role::Admin);
    let project_rows: Vec<(Uuid, String, String, String, String, String)> = sqlx::query_as(
        "SELECT id, key, name, environment, status, description FROM projects \
             WHERE organization_id = $1 ORDER BY created_at DESC",
    )
    .bind(org)
    .fetch_all(&state.db)
    .await
    .unwrap_or_default();
    let accessible_projects: Vec<ProjectRef> = project_rows
        .into_iter()
        .filter(|(id, _, _, _, _, _)| can_see(privileged, &accessible, Some(*id)))
        .map(
            |(id, key, name, environment, status, description)| ProjectRef {
                id,
                key,
                name,
                environment,
                status,
                description,
            },
        )
        .collect();
    let repo_rows: Vec<(Option<Uuid>, String, String)> = sqlx::query_as(
        "SELECT project_id, full_name, name FROM repositories WHERE organization_id = $1",
    )
    .bind(org)
    .fetch_all(&state.db)
    .await
    .unwrap_or_default();
    let accessible_repos: Vec<RepoRef> = repo_rows
        .into_iter()
        .filter(|(pid, _, _)| can_see(privileged, &accessible, *pid))
        .map(|(project_id, full_name, name)| RepoRef {
            project_id,
            full_name,
            name,
        })
        .collect();

    let detected = match project_uuid {
        Some(pid) => Some(pid),
        None => detect_project_from_prompt(&prompt, &accessible_projects, &accessible_repos),
    };
    let project: Option<ProjectRef> = match detected {
        Some(pid) => match load_project_ref(&state, org, pid).await {
            Ok(found) => found,
            Err(error) => return ApiError::internal(error).into_response(),
        },
        None => None,
    };
    let project_uuid = project.as_ref().map(|p| p.id);

    let policies = load_policies(&state, org).await;
    let classification = classify_brain_request(&prompt, &policies, mode_hint.as_deref());

    let memory_rows = state
        .scoped_brain
        .list_human_memories(org, false)
        .await
        .unwrap_or_default();
    let candidates = memory_candidates(&memory_rows);
    let relevant = match crate::brain::recall::recall_memory_candidates(
        &state.db,
        org,
        project_uuid,
        &classification.involved_vertical_ids,
        &prompt,
        &accessible,
        privileged,
        10,
    )
    .await
    {
        Ok(hits) => hits,
        Err(error) => {
            tracing::warn!(%error, "SQL memory recall failed; using in-memory oracle");
            retrieve_scored_memory(
                &candidates,
                project_uuid,
                &classification.involved_vertical_ids,
                &prompt,
                &accessible,
                privileged,
                10,
            )
        }
    };
    let memories_used_records: Vec<crate::brain::memory::MemoryEntryRecord> = memory_rows
        .iter()
        .filter(|row| relevant.iter().any(|m| m.id == row.id))
        .map(|row| crate::brain::memory::MemoryEntryRecord::from(row.clone()))
        .collect();
    // Keep scoring order in the response.
    let memories_used_records: Vec<crate::brain::memory::MemoryEntryRecord> = relevant
        .iter()
        .filter_map(|wanted| {
            memories_used_records
                .iter()
                .find(|record| record.id == wanted.id)
                .cloned()
        })
        .collect();

    let now = Utc::now();
    let mut created_approval: Option<Uuid> = None;
    let mut approval_json: Option<Value> = None;
    if classification.requires_human_approval {
        let approval_id = Uuid::new_v4();
        let user_label = actor_name(&state, context.user.id, &context.user.email).await;
        let title: String = format!(
            "[Brain System 3] {}",
            prompt.chars().take(88).collect::<String>()
        );
        let resource = match &project {
            Some(p) => format!("{} ({})", p.key, p.environment),
            None => "workspace".to_string(),
        };
        let rationale = classification.reasons.join("; ");
        let context_text = format!(
            "Security Vertical V04 intercepted high-risk orchestration request. Involved verticals: {}.",
            classification.involved_vertical_ids.join(", ")
        );
        let inserted = sqlx::query(
            "INSERT INTO approvals \
                (id, organization_id, type, title, requester_name, requester_type, requester_user_id, \
                 project_id, resource, risk_level, context, rationale, evidence, status) \
             VALUES ($1, $2, $3, $4, $5, 'agent', $6, $7, $8, $9, $10, $11, '{}', 'pending')",
        )
        .bind(approval_id)
        .bind(org)
        .bind(&classification.approval_type)
        .bind(&title)
        .bind(format!("AutCir Brain (for {user_label})"))
        .bind(context.user.id)
        .bind(project_uuid)
        .bind(&resource)
        .bind(&classification.risk_level)
        .bind(&context_text)
        .bind(&rationale)
        .execute(&state.db)
        .await;
        if let Err(error) = inserted {
            return ApiError::internal(error).into_response();
        }
        created_approval = Some(approval_id);
        let severity = if classification.risk_level == "critical" {
            "critical"
        } else {
            "warning"
        };
        let _ = crate::inbox::add_notification(
            &state,
            org,
            crate::inbox::NewNotification {
                source: "approval",
                severity,
                kind: "needs_you",
                title: format!("Brain System 3 approval required: {title}"),
                body: rationale.clone(),
                project_id: project_uuid,
                task_id: None,
                session_id: None,
                approval_id: Some(approval_id),
                workspace_id: None,
                entity_type: Some("approval".to_string()),
                entity_id: Some(approval_id.to_string()),
                assigned_user_id: None,
                mentioned_user_ids: Vec::new(),
            },
        )
        .await;
        approval_json = Some(json!({
            "id": approval_id,
            "type": classification.approval_type,
            "title": title,
            "requesterName": format!("AutCir Brain (for {user_label})"),
            "requesterType": "agent",
            "requesterUserId": context.user.id,
            "projectId": project_uuid,
            "resource": resource,
            "riskLevel": classification.risk_level,
            "context": context_text,
            "rationale": rationale,
            "evidence": [],
            "status": "pending",
            "createdAt": now,
        }));
    }

    // Agent assignment: the seeded vertical agent when enabled (R5.5 simplification).
    let mut assignments: HashMap<String, (String, String)> = HashMap::new();
    for vertical_id in &classification.involved_vertical_ids {
        if let Ok(Some(agent)) = state.agents.get_by_slug(org, vertical_id).await {
            if agent.enabled {
                assignments.insert(
                    vertical_id.clone(),
                    (
                        agent.id.to_string(),
                        format!(
                            "Auto-assigned to {} ({}, adapter=connected)",
                            agent.name, agent.runtime
                        ),
                    ),
                );
            }
        }
    }

    let built = crate::brain::plan_engine::build_orchestration_plan(
        &prompt,
        &classification,
        project.as_ref(),
        relevant.len(),
        created_approval.map(|id| id.to_string()),
        &assignments,
        now,
    );
    let mut steps = built.steps;
    bench::annotate_step_routes(&mut steps, Some(&classification.risk_level));

    // Context packages from the knowledge index of this project.
    let (node_names, file_paths, indexed_sha, indexed_files) =
        load_knowledge_for_project(&state, org, project_uuid).await;
    let project_summary = match &project {
        Some(p) => format!(
            "{} ({}) · env={} · {}",
            p.key,
            p.name,
            p.environment,
            if p.description.is_empty() {
                "Active project".to_string()
            } else {
                p.description.clone()
            }
        ),
        None => "Workspace-wide scope (no specific project attached)".to_string(),
    };
    let repo_context = if accessible_repos.is_empty() {
        "No repository attached yet".to_string()
    } else {
        accessible_repos
            .iter()
            .take(3)
            .map(|repo| format!("{} (branch=main)", repo.full_name))
            .collect::<Vec<_>>()
            .join("; ")
    };
    let approvable_memories: Vec<String> = relevant
        .iter()
        .filter(|m| m.status == "approved_decision" || m.memory_type == "engineering_decision")
        .take(5)
        .map(|m| {
            format!(
                "[v{}] {}: {}",
                m.version,
                m.title,
                m.content.chars().take(140).collect::<String>()
            )
        })
        .collect();
    let security_policy: Vec<String> = policies
        .iter()
        .filter(|p| p.enforcement == "enforce")
        .map(|p| format!("{}: {}", p.name, p.description))
        .collect();
    let dep_titles_by_id: HashMap<String, String> = steps
        .iter()
        .map(|step| (step.id.clone(), format!("{} ({})", step.title, step.status)))
        .collect();
    for step in steps.iter_mut() {
        let vertical_const = crate::brain::plan_engine::core_vertical(&step.vertical_id);
        let mut constraints: Vec<String> = vertical_const
            .map(|v| {
                v.escalation_rules
                    .iter()
                    .take(3)
                    .map(|r| r.to_string())
                    .collect()
            })
            .unwrap_or_default();
        if let Some(v) = vertical_const {
            constraints.push(format!(
                "Max concurrent runs for {}: {}",
                v.code, v.max_concurrent_runs
            ));
            constraints.push(format!(
                "Max cost per run: ${}",
                trim_cost(v.max_cost_per_run_usd)
            ));
        }
        let dep_titles: Vec<String> = step
            .depends_on_step_ids
            .iter()
            .filter_map(|dep_id| dep_titles_by_id.get(dep_id).cloned())
            .collect();
        step.context_package = Some(crate::brain::plan_engine::ContextPackageRecord {
            step_id: step.id.clone(),
            vertical_id: step.vertical_id.clone(),
            project_summary: Some(project_summary.clone()),
            repository_context: Some(repo_context.clone()),
            task_spec: Some(format!("{}\nObjective: {}", step.title, prompt)),
            relevant_architecture_nodes: node_names.clone(),
            dependencies: Some(dep_titles),
            approved_decisions: Some(approvable_memories.clone()),
            security_policy: Some(security_policy.clone()),
            generated_at: Some(now),
            expected_output: Some(
                vertical_const
                    .map(|v| v.completion_criteria.join("; "))
                    .filter(|text| !text.is_empty())
                    .unwrap_or_else(|| {
                        "Verifiable diff, test evidence, and completion summary.".to_string()
                    }),
            ),
            indexed_commit_sha: indexed_sha.clone(),
            relevant_files: relevant_files_for(&step.vertical_id, &file_paths),
            constraints,
        });
    }

    let plan_id = Uuid::new_v4();
    let title: String = {
        let trimmed = prompt.trim();
        let mut text: String = trimmed.chars().take(96).collect();
        if trimmed.chars().count() > 96 {
            text.push_str("...");
        }
        text
    };
    let gate = json!({
        "required": classification.requires_human_approval,
        "blocked": classification.requires_human_approval,
        "reason": if classification.reasons.is_empty() { Value::Null } else { json!(classification.reasons.join("; ")) },
        "approvalId": created_approval.map(|id| json!(id.to_string())).unwrap_or(Value::Null),
    });
    let steps_value: Vec<Value> = steps
        .iter()
        .map(|step| serde_json::to_value(step).unwrap_or(Value::Null))
        .collect();

    // The plan row lands first: task cards reference it by FK.
    let inserted_plan = sqlx::query_as::<_, PlanRow>(&format!(
        "INSERT INTO brain_plans \
            (id, organization_id, session_id, project_id, title, objective, mode, stage, risk_level, \
             involved_vertical_ids, security_gate, steps, created_by) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13) \
         RETURNING {PLAN_COLUMNS}"
    ))
    .bind(plan_id)
    .bind(org)
    .bind(session_uuid)
    .bind(project_uuid)
    .bind(&title)
    .bind(&prompt)
    .bind(&classification.mode)
    .bind(&built.stage)
    .bind(&classification.risk_level)
    .bind(&built.ordered_vertical_ids)
    .bind(&gate)
    .bind(json!(steps_value))
    .bind(&context.user.email)
    .fetch_one(&state.db)
    .await;
    let plan_row = match inserted_plan {
        Ok(row) => row,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let mut plan_record: PlanRecord = plan_row.into();

    // createTasks: one board card per step when a project is bound.
    if body.create_tasks == Some(true) {
        let mut created_any = false;
        if let Some(project_ref) = &project {
            for step in steps.iter_mut() {
                match create_plan_task_card(&state, &context, project_ref, step, &plan_id, &prompt)
                    .await
                {
                    Ok(card_id) => {
                        step.task_id = Some(card_id.to_string());
                        created_any = true;
                    }
                    Err(error) => return ApiError::internal(error).into_response(),
                }
            }
        }
        if created_any {
            let updated_steps: Vec<Value> = steps
                .iter()
                .map(|step| serde_json::to_value(step).unwrap_or(Value::Null))
                .collect();
            if let Err(error) = sqlx::query(
                "UPDATE brain_plans SET steps = $3, updated_at = now() \
                 WHERE organization_id = $1 AND id = $2",
            )
            .bind(org)
            .bind(plan_id)
            .bind(json!(updated_steps))
            .execute(&state.db)
            .await
            {
                return ApiError::internal(error).into_response();
            }
            plan_record.steps = steps.clone();
        }
    }

    let vertical_labels = built
        .ordered_vertical_ids
        .iter()
        .map(|id| match crate::brain::plan_engine::core_vertical(id) {
            Some(v) => format!("{} {}", v.code, v.name),
            None => id.clone(),
        })
        .collect::<Vec<_>>()
        .join(", ");
    let mut summary_lines: Vec<String> = vec![
        format!(
            "Orchestration Mode: {} (Risk: {})",
            format_mode_label(&classification.mode),
            classification.risk_level.to_uppercase()
        ),
        format!(
            "Project Scope: {}",
            match &project {
                Some(p) => format!("{} — {} ({})", p.key, p.name, p.environment),
                None =>
                    "Workspace-wide (select a project to bind repositories & tasks)".to_string(),
            }
        ),
        format!(
            "Involved Verticals ({}): {}",
            built.ordered_vertical_ids.len(),
            vertical_labels
        ),
        format!(
            "Scoped Memory Retrieved: {} entr{}",
            relevant.len(),
            if relevant.len() == 1 { "y" } else { "ies" }
        ),
    ];
    if indexed_files > 0 {
        let tokens: Vec<String> = prompt
            .to_lowercase()
            .split(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '_' || ch == '-'))
            .filter(|token| token.chars().count() >= 3)
            .map(str::to_string)
            .collect();
        let matched: Vec<&String> = file_paths
            .iter()
            .filter(|path| {
                let lower = path.to_lowercase();
                tokens.iter().any(|token| lower.contains(token))
            })
            .take(5)
            .collect();
        if !matched.is_empty() {
            summary_lines.push(format!(
                "Code map: relevant files -> {}",
                matched
                    .iter()
                    .map(|path| path.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        } else {
            summary_lines.push(format!(
                "Code map: {indexed_files} files read, none named in the request"
            ));
        }
    } else {
        summary_lines
            .push("Code map: the code was not read yet (Settings, Projects, Code map)".to_string());
    }
    for (index, step) in steps.iter().enumerate() {
        let code = crate::brain::plan_engine::core_vertical(&step.vertical_id)
            .map(|v| v.code)
            .unwrap_or(&step.vertical_id);
        summary_lines.push(format!(
            "Step {} ({}, {}/{}): {}",
            index + 1,
            code,
            step.kind.as_deref().unwrap_or("codice"),
            step.level.as_deref().unwrap_or("medio"),
            step.route
                .as_ref()
                .and_then(|route| route.note.as_deref())
                .unwrap_or("no route table: the default agent and model apply")
        ));
    }
    summary_lines.push(
        "Model Router: No configured model route (configure in Governance -> Model Router)"
            .to_string(),
    );
    summary_lines.push(if classification.requires_human_approval {
        format!(
            "SECURITY GATE ACTIVE (V04): Automatic execution is BLOCKED pending human approval ({}). Agents cannot self-approve.",
            created_approval
                .map(|id| id.to_string())
                .unwrap_or_default()
        )
    } else {
        format!(
            "Plan {} ready with {} parallel-DAG step(s). Schedule steps, run automated review, and attach verifiable evidence before delivery.",
            plan_id,
            steps.len()
        )
    });

    let author_name = actor_name(&state, context.user.id, &context.user.email).await;
    let user_message = json!({
        "id": Uuid::new_v4().to_string(),
        "role": "user",
        "content": prompt,
        "createdAt": now,
        "authorName": author_name,
    });
    let brain_message = json!({
        "id": Uuid::new_v4().to_string(),
        "role": "brain",
        "content": summary_lines.join("\n"),
        "createdAt": now,
        "authorName": "AutCir Central Brain",
        "planId": plan_id.to_string(),
        "involvedVerticalIds": built.ordered_vertical_ids,
        "mode": classification.mode,
        "stage": built.stage,
        "events": serde_json::to_value(&built.events).unwrap_or(Value::Null),
    });

    let mut messages = session.messages.clone();
    messages.push(user_message);
    messages.push(brain_message);
    let auto_title = if messages.len() == 2 && session.title == "New Engineering Session" {
        let mut text: String = prompt.chars().take(64).collect();
        if prompt.chars().count() > 64 {
            text.push_str("...");
        }
        Some(text)
    } else {
        None
    };
    let updated = sqlx::query_as::<_, SessionRow>(&format!(
        "UPDATE brain_sessions SET messages = $3, active_plan_id = $4, \
            project_id = COALESCE(project_id, $5), \
            title = COALESCE($6, title), updated_at = $7 \
         WHERE organization_id = $1 AND id = $2 RETURNING {SESSION_COLUMNS}"
    ))
    .bind(org)
    .bind(session_uuid)
    .bind(json!(messages))
    .bind(plan_id)
    .bind(project_uuid)
    .bind(auto_title.as_deref())
    .bind(now)
    .fetch_one(&state.db)
    .await;
    let session_record: SessionRecord = match updated {
        Ok(row) => row.into(),
        Err(error) => return ApiError::internal(error).into_response(),
    };

    let model_resolution = json!({
        "selected": Value::Null,
        "fallbackChain": [],
        "reason": "No configured & enabled model routes in Governance -> Model Router. Register and configure a real provider route first.",
    });
    let payload = SendMessageResponse {
        session: session_record,
        plan: plan_record,
        approval: approval_json,
        memories_used: memories_used_records,
        model_resolution,
    };
    let payload_value = serde_json::to_value(&payload).unwrap_or(Value::Null);
    if let Some(key) = &idempotency_key {
        let _ = sqlx::query(
            "INSERT INTO brain_plan_idempotency \
                (organization_id, user_id, session_id, idempotency_key, status, payload) \
             VALUES ($1, $2, $3, $4, 201, $5) ON CONFLICT DO NOTHING",
        )
        .bind(org)
        .bind(context.user.id)
        .bind(session_uuid)
        .bind(key)
        .bind(&payload_value)
        .execute(&state.db)
        .await;
    }
    (StatusCode::CREATED, Json(payload)).into_response()
}

fn trim_cost(value: f64) -> String {
    if value.fract() == 0.0 {
        format!("{}", value as i64)
    } else {
        format!("{value}")
    }
}

pub(crate) async fn load_knowledge_for_project(
    state: &AppState,
    organization_id: Uuid,
    project_id: Option<Uuid>,
) -> (Vec<String>, Vec<String>, Option<String>, i64) {
    let Some(project_id) = project_id else {
        return (Vec::new(), Vec::new(), None, 0);
    };
    let files_indexed: i64 = sqlx::query_scalar(
        "SELECT COALESCE(SUM(files_indexed), 0) FROM knowledge_repositories \
         WHERE organization_id = $1 AND project_id = $2",
    )
    .bind(organization_id)
    .bind(project_id)
    .fetch_one(&state.db)
    .await
    .unwrap_or(0);
    let sha: Option<String> = sqlx::query_scalar(
        "SELECT last_commit_sha FROM knowledge_repositories \
         WHERE organization_id = $1 AND project_id = $2 AND last_commit_sha IS NOT NULL \
         ORDER BY indexed_at DESC LIMIT 1",
    )
    .bind(organization_id)
    .bind(project_id)
    .fetch_optional(&state.db)
    .await
    .ok()
    .flatten();
    let node_rows: Vec<(String, String)> = sqlx::query_as(
        "SELECT DISTINCT n.name, n.file_path FROM knowledge_nodes n \
         JOIN knowledge_repositories kr ON kr.id = n.repository_id \
         WHERE n.organization_id = $1 AND kr.project_id = $2 ORDER BY n.name LIMIT 200",
    )
    .bind(organization_id)
    .bind(project_id)
    .fetch_all(&state.db)
    .await
    .unwrap_or_default();
    let mut names: Vec<String> = Vec::new();
    let mut files: Vec<String> = Vec::new();
    for (name, file) in node_rows {
        if !names.contains(&name) {
            names.push(name);
        }
        if !files.contains(&file) {
            files.push(file);
        }
    }
    names.truncate(6);
    (
        names,
        files,
        sha.map(|text| text.chars().take(12).collect()),
        files_indexed,
    )
}

async fn create_plan_task_card(
    state: &AppState,
    context: &AuthContext,
    project: &ProjectRef,
    step: &mut StepRecord,
    plan_id: &Uuid,
    objective: &str,
) -> anyhow::Result<Uuid> {
    let status = if step.status == "awaiting_approval" || step.status == "blocked" {
        "blocked"
    } else {
        "todo"
    };
    let mut tx = state.db.begin().await?;
    let key = crate::project_cards::next_card_key(&mut tx, project.id, &project.key).await?;
    let card_id = Uuid::new_v4();
    let title: String = step.title.chars().take(190).collect();
    sqlx::query(
        "INSERT INTO project_task_cards \
            (id, organization_id, project_id, key, title, description, status, priority, \
             assignee_agent_id, blocked_reason, vertical_id, plan_id, created_by) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13)",
    )
    .bind(card_id)
    .bind(context.organization.id)
    .bind(project.id)
    .bind(&key)
    .bind(&title)
    .bind(format!(
        "Delegated by Central Brain plan {plan_id}.\nObjective: {objective}"
    ))
    .bind(status)
    .bind(step.priority.as_deref().unwrap_or("medium"))
    .bind(step.assigned_agent_id.as_deref())
    .bind(if step.status == "awaiting_approval" {
        Some("Awaiting System 3 human approval")
    } else {
        None
    })
    .bind(&step.vertical_id)
    .bind(plan_id)
    .bind(context.user.id)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "INSERT INTO project_card_events (card_id, actor, summary) VALUES ($1, 'AutCir Brain', $2)",
    )
    .bind(card_id)
    .bind(format!("Created from plan {plan_id}"))
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(card_id)
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct LaunchPlanPayload {
    #[serde(rename = "projectId", default)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub goal: Option<String>,
    #[serde(default)]
    pub orders: Option<Value>,
    /// The answer the plan came from: the launch is written there, so the plan reads as started.
    #[serde(rename = "turnId", default)]
    pub turn_id: Option<Uuid>,
    /// Work that passes its check and its review goes on the working branch, as for the lead of a project.
    /// Without it the work waits in its own copy: two models compared on one plan must not both land.
    #[serde(default)]
    pub save: bool,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct LaunchedTaskRecord {
    #[serde(rename = "taskId")]
    pub task_id: Uuid,
    pub title: String,
    pub agent: String,
    /// Evidence taxonomy: the plan exists and has not started running.
    #[serde(rename = "planNotRun")]
    pub plan_not_run: bool,
    /// Evidence taxonomy: a worker reported the code done, with or without verified tests.
    #[serde(rename = "codeReportedDone")]
    pub code_reported_done: bool,
    /// Evidence taxonomy: a verification or test run passed and is recorded as evidence.
    #[serde(rename = "testVerified")]
    pub test_verified: bool,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct LaunchPlanResponse {
    #[serde(rename = "runId")]
    pub run_id: Uuid,
    pub tasks: Vec<LaunchedTaskRecord>,
}

#[utoipa::path(
    post,
    path = "/api/v1/brain/launch",
    tag = "brain",
    request_body = LaunchPlanPayload,
    responses(
        (status = 202, description = "Orders dispatched", body = LaunchPlanResponse),
        (status = 400, description = "Validation error", body = crate::api::auth::NodeErrorBody),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Forbidden or budget exceeded", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "Project not found", body = crate::api::auth::NodeErrorBody),
        (status = 409, description = "No local folder attached", body = crate::api::auth::NodeErrorBody),
        (status = 502, description = "Dispatch failed", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn launch_plan_handler(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<LaunchPlanPayload>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = require_writer_node(context.role, "runs:manage") {
        return response;
    }
    let orders: Vec<String> = match body.orders.as_ref().and_then(Value::as_array) {
        Some(raw) => raw
            .iter()
            .map(|value| {
                value.as_str().and_then(|text| {
                    if text.trim().is_empty() || text.chars().count() > 8000 {
                        None
                    } else {
                        Some(text.to_string())
                    }
                })
            })
            .collect::<Option<Vec<_>>>()
            .unwrap_or_default(),
        None => Vec::new(),
    };
    let raw_len = body
        .orders
        .as_ref()
        .and_then(Value::as_array)
        .map(Vec::len)
        .unwrap_or(0);
    if orders.is_empty() || orders.len() > 20 || orders.len() != raw_len {
        return node_error(
            StatusCode::BAD_REQUEST,
            "orders must be 1 to 20 non-empty texts",
        );
    }
    let org = context.organization.id;
    let parsed_project = so(&body.project_id, 64).and_then(|raw| raw.parse::<Uuid>().ok());
    let Some(project_id) = parsed_project else {
        return node_error(StatusCode::NOT_FOUND, "Project not found");
    };
    let project_org: Option<Uuid> =
        sqlx::query_scalar("SELECT organization_id FROM projects WHERE id = $1")
            .bind(project_id)
            .fetch_optional(&state.db)
            .await
            .unwrap_or(None);
    let Some(project_org) = project_org else {
        return node_error(StatusCode::NOT_FOUND, "Project not found");
    };
    if project_org != org || !can_access_project_id(&state, &context, Some(project_id)).await {
        return node_error(StatusCode::FORBIDDEN, ACCESS_DENIED);
    }
    let budgets: Vec<crate::brain::plan_engine::BudgetRow> =
        sqlx::query_as::<_, (String, Option<String>, String, String, i64, i64)>(&format!(
            "SELECT scope, scope_id, scope_name, status, spent_cents, monthly_limit_cents \
         FROM {} WHERE organization_id = $1",
            crate::spending::BUDGETS
        ))
        .bind(org)
        .fetch_all(&state.db)
        .await
        .unwrap_or_default()
        .into_iter()
        .map(
            |(scope, scope_id, name, status, spent_cents, monthly_limit_cents)| {
                crate::brain::plan_engine::BudgetRow {
                    scope,
                    scope_id,
                    name,
                    status,
                    spent_cents,
                    monthly_limit_cents,
                }
            },
        )
        .collect();
    if crate::brain::plan_engine::budget_blocked(&budgets, Some(project_id)) {
        return node_error(
            StatusCode::FORBIDDEN,
            "Launch blocked: the monthly budget is exceeded.",
        );
    }
    // The folder the workers would get: the newest one, as `worktree_jobs` picks it.
    let root: Option<String> = sqlx::query_scalar(
        "SELECT local_path FROM repositories \
         WHERE organization_id = $1 AND project_id = $2 AND local_path IS NOT NULL \
         ORDER BY created_at DESC LIMIT 1",
    )
    .bind(org)
    .bind(project_id)
    .fetch_optional(&state.db)
    .await
    .unwrap_or(None);
    let Some(root) = root else {
        return node_error(
            StatusCode::CONFLICT,
            "Attach a local folder to this project before launching workers.",
        );
    };
    if let Err(message) = crate::repositories::refuse_whole_home(std::path::Path::new(&root)) {
        return node_error(StatusCode::CONFLICT, message);
    }
    // An order that cannot run is the caller's mistake: say so with its own status and message, not as
    // a bad gateway (a proxy in front replaces the body of a 502 and hides the reason).
    let mut broken = Vec::new();
    for (index, text) in orders.iter().enumerate() {
        if let Err(violations) = crate::orchestrator::orders::validate_order(text) {
            for violation in violations {
                broken.push(format!("order {}: {}", index + 1, violation.message));
            }
        }
    }
    if !broken.is_empty() {
        return node_error(StatusCode::UNPROCESSABLE_ENTITY, broken.join(" "));
    }
    let goal = so(&body.goal, 500).unwrap_or_else(|| format!("Launch {} order(s)", orders.len()));
    let actor = actor_name(&state, context.user.id, &context.user.email).await;
    match crate::routines::launch_plan_core(
        &state,
        org,
        project_id,
        &goal,
        context.user.id,
        &actor,
        &orders,
        None,
        None,
        body.save,
    )
    .await
    {
        Ok((run_id, tasks, _cards)) => {
            if let Some(turn_id) = body.turn_id {
                let started: Vec<_> = tasks
                    .iter()
                    .map(|task| (task.task_id, task.title.clone(), task.agent.clone()))
                    .collect();
                // The workers are at work either way: a failure here is not a failed launch.
                if let Err(error) = crate::orchestrator::chat::plans::record_launch(
                    &state.db, org, project_id, turn_id, run_id, &started,
                )
                .await
                {
                    tracing::warn!(%error, %turn_id, "the launch was not written on its plan");
                }
            }
            (
                StatusCode::ACCEPTED,
                Json(LaunchPlanResponse {
                    run_id,
                    tasks: tasks
                        .into_iter()
                        .map(|task| {
                            let stages = crate::evidence_stages::dispatched_stages();
                            LaunchedTaskRecord {
                                task_id: task.task_id,
                                title: task.title,
                                agent: task.agent,
                                plan_not_run: stages.plan_not_run,
                                code_reported_done: stages.code_reported_done,
                                test_verified: stages.test_verified,
                            }
                        })
                        .collect(),
                }),
            )
                .into_response()
        }
        Err(message) => node_error(StatusCode::BAD_GATEWAY, message),
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct PlanListResponse {
    pub plans: Vec<PlanRecord>,
}

#[utoipa::path(
    get,
    path = "/api/v1/brain/plans",
    tag = "brain",
    responses(
        (status = 200, description = "Orchestration plans", body = PlanListResponse),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn list_plans(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    let accessible = accessible_project_ids(&state, &context).await;
    let privileged = matches!(context.role, Role::Owner | Role::Admin);
    let rows = sqlx::query_as::<_, PlanRow>(&format!(
        "SELECT {PLAN_COLUMNS} FROM brain_plans WHERE organization_id = $1 \
         ORDER BY created_at DESC, id DESC"
    ))
    .bind(context.organization.id)
    .fetch_all(&state.db)
    .await;
    match rows {
        Ok(rows) => {
            let plans: Vec<PlanRecord> = rows
                .into_iter()
                .map(PlanRecord::from)
                .filter(|plan| can_see(privileged, &accessible, plan.project_id))
                .collect();
            Json(PlanListResponse { plans }).into_response()
        }
        Err(error) => ApiError::internal(error).into_response(),
    }
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct ReviewCommentPayload {
    #[serde(rename = "planRevision", default)]
    pub plan_revision: Option<String>,
    #[serde(rename = "targetKey", default)]
    pub target_key: Option<String>,
    #[serde(rename = "targetLabel", default)]
    pub target_label: Option<String>,
    #[serde(default)]
    pub body: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ReviewCommentResponse {
    pub comment: Value,
}

#[utoipa::path(
    post,
    path = "/api/v1/brain/plans/{plan_id}/review-comments",
    tag = "brain",
    params(("plan_id" = String, Path, description = "Plan identifier")),
    request_body = ReviewCommentPayload,
    responses(
        (status = 201, description = "Comment added", body = ReviewCommentResponse),
        (status = 400, description = "Validation error", body = crate::api::auth::NodeErrorBody),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Forbidden", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "Plan not found", body = crate::api::auth::NodeErrorBody),
        (status = 409, description = "Stale revision or comment limit", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn add_review_comment(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(plan_id): Path<String>,
    Json(body): Json<ReviewCommentPayload>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if !context.role.can_create_project() {
        return node_error(
            StatusCode::FORBIDDEN,
            "You do not have permission to review plans.",
        );
    }
    let Some(plan_uuid) = parse_path_uuid(&plan_id) else {
        return node_error(StatusCode::NOT_FOUND, "Orchestration plan not found");
    };
    let plan = match load_plan(&state, context.organization.id, plan_uuid).await {
        Ok(plan) => plan,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let Some(plan) = plan else {
        return node_error(StatusCode::NOT_FOUND, "Orchestration plan not found");
    };
    if !can_access_project_id(&state, &context, plan.project_id).await {
        return node_error(StatusCode::FORBIDDEN, ACCESS_DENIED);
    }
    let revision_matches = body
        .plan_revision
        .as_deref()
        .and_then(|raw| raw.trim().parse::<DateTime<Utc>>().ok())
        .map(|parsed| parsed == plan.created_at)
        .unwrap_or(false);
    if !revision_matches {
        return node_error(
            StatusCode::CONFLICT,
            "Reload the plan before adding feedback.",
        );
    }
    let target_key = s(&body.target_key, 120);
    let target_label = redact_secrets(&s(&body.target_label, 180));
    let comment_body = redact_secrets(&s(&body.body, 3000));
    if target_key.is_empty() || target_label.is_empty() || comment_body.is_empty() {
        return node_error(
            StatusCode::BAD_REQUEST,
            "A plan section and feedback are required.",
        );
    }
    if plan.review_comments.len() >= 200 {
        return node_error(
            StatusCode::CONFLICT,
            "This plan has reached its review comment limit.",
        );
    }
    let author = actor_name(&state, context.user.id, &context.user.email).await;
    let comment = json!({
        "id": Uuid::new_v4().to_string(),
        "planRevision": plan.created_at,
        "targetKey": target_key,
        "targetLabel": target_label,
        "body": comment_body,
        "author": author,
        "createdAt": Utc::now(),
    });
    // Phase 9 artifacts/reviews share this document; rewrite the merged set so
    // appending a comment never drops them.
    let mut plan = plan;
    plan.review_comments.push(comment.clone());
    match sqlx::query(
        "UPDATE brain_plans SET review_comments = $3, updated_at = now() \
         WHERE organization_id = $1 AND id = $2",
    )
    .bind(context.organization.id)
    .bind(plan_uuid)
    .bind(json!(plan.stored_review_comment_documents()))
    .execute(&state.db)
    .await
    {
        Ok(_) => (StatusCode::CREATED, Json(ReviewCommentResponse { comment })).into_response(),
        Err(error) => ApiError::internal(error).into_response(),
    }
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct EvidencePayload {
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub summary: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(rename = "stepId", default)]
    pub step_id: Option<String>,
    #[serde(rename = "runId", default)]
    pub run_id: Option<String>,
    #[serde(rename = "commitSha", default)]
    pub commit_sha: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct EvidenceResponse {
    pub plan: PlanRecord,
    pub evidence: Value,
}

fn sanitize_http_url(raw: &str) -> Option<String> {
    let parsed = reqwest::Url::parse(raw.trim()).ok()?;
    if parsed.scheme() != "http" && parsed.scheme() != "https" {
        return None;
    }
    Some(parsed.to_string())
}

#[utoipa::path(
    post,
    path = "/api/v1/brain/plans/{plan_id}/evidence",
    tag = "brain",
    params(("plan_id" = String, Path, description = "Plan identifier")),
    request_body = EvidencePayload,
    responses(
        (status = 201, description = "Evidence attached", body = EvidenceResponse),
        (status = 400, description = "Validation error", body = crate::api::auth::NodeErrorBody),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Forbidden", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "Plan or step not found", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn attach_evidence(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(plan_id): Path<String>,
    Json(body): Json<EvidencePayload>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = require_writer_node(context.role, "tasks:write") {
        return response;
    }
    let Some(plan_uuid) = parse_path_uuid(&plan_id) else {
        return node_error(StatusCode::NOT_FOUND, "Orchestration plan not found");
    };
    let org = context.organization.id;
    let mut tx = match state.db.begin().await {
        Ok(tx) => tx,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let plan_row = match sqlx::query_as::<_, PlanRow>(&format!(
        "SELECT {PLAN_COLUMNS} FROM brain_plans WHERE organization_id = $1 AND id = $2 FOR UPDATE"
    ))
    .bind(org)
    .bind(plan_uuid)
    .fetch_optional(&mut *tx)
    .await
    {
        Ok(row) => row,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let Some(plan_row) = plan_row else {
        return node_error(StatusCode::NOT_FOUND, "Orchestration plan not found");
    };
    let mut plan: PlanRecord = plan_row.into();
    if !can_access_project_id(&state, &context, plan.project_id).await {
        return node_error(StatusCode::FORBIDDEN, ACCESS_DENIED);
    }
    let title = s(&body.title, 180);
    let summary = redact_secrets(&s(&body.summary, 1000));
    let kind = so(&body.kind, 40)
        .filter(|value| VALID_EVIDENCE_KINDS.contains(&value.as_str()))
        .unwrap_or_else(|| "test_run".to_string());
    let step_id = so(&body.step_id, 64);
    if title.chars().count() < 3 || summary.chars().count() < 3 {
        return node_error(
            StatusCode::BAD_REQUEST,
            "Evidence title and verifiable summary are required (>=3 chars)",
        );
    }
    let now = Utc::now();
    let default_sha: Option<String> = match plan.project_id {
        Some(pid) => sqlx::query_scalar(
            "SELECT last_commit_sha FROM knowledge_repositories \
             WHERE organization_id = $1 AND project_id = $2 AND last_commit_sha IS NOT NULL \
             ORDER BY indexed_at DESC LIMIT 1",
        )
        .bind(org)
        .bind(pid)
        .fetch_optional(&mut *tx)
        .await
        .ok()
        .flatten()
        .map(|sha: String| sha.chars().take(12).collect()),
        None => None,
    };
    let mut reference = json!({
        "id": Uuid::new_v4().simple().to_string()[..16].to_string(),
        "kind": kind,
        "title": title,
        "summary": summary,
        "verifiedBy": context.user.email,
        "verifiedAt": now,
    });
    if let Some(url) = so(&body.url, 300).and_then(|raw| sanitize_http_url(&raw)) {
        reference["url"] = json!(url);
    }
    if let Some(run_id) = so(&body.run_id, 64) {
        reference["runId"] = json!(run_id);
    }
    let commit_sha = so(&body.commit_sha, 64).or(default_sha);
    if let Some(sha) = &commit_sha {
        reference["commitSha"] = json!(sha);
    }

    if let Some(wanted_step) = &step_id {
        let Some(step) = plan.steps.iter_mut().find(|step| &step.id == wanted_step) else {
            return node_error(StatusCode::NOT_FOUND, "Orchestration step not found");
        };
        if reference.get("runId").is_none() {
            if let Some(run_id) = &step.run_id {
                reference["runId"] = json!(run_id);
            }
        }
        step.evidence.push(reference.clone());
        step.status = "completed".to_string();
        step.completed_at = Some(now);
        let step_map: HashMap<String, String> = plan
            .steps
            .iter()
            .map(|step| (step.id.clone(), step.status.clone()))
            .collect();
        for candidate in plan.steps.iter_mut() {
            if candidate.status == "pending"
                && candidate
                    .depends_on_step_ids
                    .iter()
                    .all(|dep| step_map.get(dep).map(|status| status.as_str()) == Some("completed"))
            {
                candidate.status = "ready".to_string();
            }
        }
    }
    plan.evidence.push(reference.clone());
    plan.stage = "review".to_string();
    plan.updated_at = now;

    let steps_value: Vec<Value> = plan
        .steps
        .iter()
        .map(|step| serde_json::to_value(step).unwrap_or(Value::Null))
        .collect();
    let updated = sqlx::query_as::<_, PlanRow>(&format!(
        "UPDATE brain_plans SET steps = $3, evidence = $4, stage = 'review', updated_at = $5 \
         WHERE organization_id = $1 AND id = $2 RETURNING {PLAN_COLUMNS}"
    ))
    .bind(org)
    .bind(plan_uuid)
    .bind(json!(steps_value))
    .bind(json!(plan.evidence))
    .bind(now)
    .fetch_one(&mut *tx)
    .await;
    match updated {
        Ok(row) => {
            if let Err(error) = tx.commit().await {
                return ApiError::internal(error).into_response();
            }
            (
                StatusCode::CREATED,
                Json(EvidenceResponse {
                    plan: row.into(),
                    evidence: reference,
                }),
            )
                .into_response()
        }
        Err(error) => ApiError::internal(error).into_response(),
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct CompletePlanResponse {
    pub plan: PlanRecord,
    #[serde(rename = "memoryEntry")]
    pub memory_entry: crate::brain::memory::MemoryEntryRecord,
}

#[utoipa::path(
    post,
    path = "/api/v1/brain/plans/{plan_id}/complete",
    tag = "brain",
    params(("plan_id" = String, Path, description = "Plan identifier")),
    responses(
        (status = 200, description = "Plan completed", body = CompletePlanResponse),
        (status = 400, description = "Completion gate rejected", body = crate::api::auth::NodeErrorBody),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Forbidden", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "Plan not found", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn complete_plan(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(plan_id): Path<String>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = require_writer_node(context.role, "tasks:write") {
        return response;
    }
    let Some(plan_uuid) = parse_path_uuid(&plan_id) else {
        return node_error(StatusCode::NOT_FOUND, "Orchestration plan not found");
    };
    let org = context.organization.id;
    let mut tx = match state.db.begin().await {
        Ok(tx) => tx,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let plan_row = match sqlx::query_as::<_, PlanRow>(&format!(
        "SELECT {PLAN_COLUMNS} FROM brain_plans WHERE organization_id = $1 AND id = $2 FOR UPDATE"
    ))
    .bind(org)
    .bind(plan_uuid)
    .fetch_optional(&mut *tx)
    .await
    {
        Ok(row) => row,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let Some(plan_row) = plan_row else {
        return node_error(StatusCode::NOT_FOUND, "Orchestration plan not found");
    };
    let mut plan: PlanRecord = plan_row.into();
    if !can_access_project_id(&state, &context, plan.project_id).await {
        return node_error(StatusCode::FORBIDDEN, ACCESS_DENIED);
    }
    let gate_required = plan
        .security_policy_gate
        .get("required")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let approval_id_raw = plan
        .security_policy_gate
        .get("approvalId")
        .and_then(Value::as_str)
        .and_then(|raw| raw.parse::<Uuid>().ok());
    let approval_status: Option<String> = match approval_id_raw {
        Some(approval_uuid) => sqlx::query_scalar(
            "SELECT status FROM approvals WHERE organization_id = $1 AND id = $2",
        )
        .bind(org)
        .bind(approval_uuid)
        .fetch_optional(&mut *tx)
        .await
        .unwrap_or(None),
        None => None,
    };
    let evidence_count = plan.evidence.len()
        + plan
            .steps
            .iter()
            .map(|step| step.evidence.len())
            .sum::<usize>();
    if let Err(reason) = crate::brain::plan_engine::can_complete_plan(
        gate_required,
        approval_status.as_deref(),
        evidence_count,
    ) {
        return node_error(StatusCode::BAD_REQUEST, reason);
    }

    let now = Utc::now();
    plan.stage = "completion".to_string();
    if plan.delivery_state == "in_progress" {
        plan.delivery_state = "completed".to_string();
    }
    plan.completed_at = Some(now);
    plan.updated_at = now;
    for step in plan.steps.iter_mut() {
        if step.status != "completed" {
            step.status = "completed".to_string();
            step.completed_at = Some(now);
        }
    }
    let evidence_refs: Vec<String> = plan
        .evidence
        .iter()
        .map(|evidence| {
            format!(
                "{}:{}",
                evidence.get("kind").and_then(Value::as_str).unwrap_or(""),
                evidence.get("title").and_then(Value::as_str).unwrap_or("")
            )
        })
        .collect();
    let steps_value: Vec<Value> = plan
        .steps
        .iter()
        .map(|step| serde_json::to_value(step).unwrap_or(Value::Null))
        .collect();
    let updated = sqlx::query_as::<_, PlanRow>(&format!(
        "UPDATE brain_plans SET stage = 'completion', delivery_state = $3, steps = $4, \
            completed_at = $5, updated_at = $5 \
         WHERE organization_id = $1 AND id = $2 RETURNING {PLAN_COLUMNS}"
    ))
    .bind(org)
    .bind(plan_uuid)
    .bind(&plan.delivery_state)
    .bind(json!(steps_value))
    .bind(now)
    .fetch_one(&mut *tx)
    .await;
    let updated_plan: PlanRecord = match updated {
        Ok(row) => row.into(),
        Err(error) => return ApiError::internal(error).into_response(),
    };

    let memory_content = redact_secrets(&format!(
        "Mode: {}. Verticals: {}. Evidence count: {}. Verified by {}.",
        format_mode_label(&updated_plan.mode),
        updated_plan.involved_vertical_ids.join(", "),
        updated_plan.evidence.len(),
        context.user.email
    ));
    let target = match updated_plan.project_id {
        Some(pid) => BrainScopeTarget {
            scope: "project".to_string(),
            owner_user_id: None,
            team_id: None,
            project_id: Some(pid),
            agent_id: None,
        },
        None => BrainScopeTarget {
            scope: "organization".to_string(),
            owner_user_id: None,
            team_id: None,
            project_id: None,
            agent_id: None,
        },
    };
    let author = actor_name(&state, context.user.id, &context.user.email).await;
    let memory_row = match state
        .scoped_brain
        .create_human_memory(
            org,
            &target,
            HumanMemoryDraft {
                kind: "context".to_string(),
                memory_type: "run_history".to_string(),
                title: format!("Completed Plan: {}", updated_plan.title),
                content: memory_content,
                repository_id: None,
                vertical: updated_plan.involved_vertical_ids.first().cloned(),
                source: format!("brain_plan:{plan_uuid}"),
                author_name: author,
                confidence: 1.0,
                evidence_refs,
                approved_decision: false,
                fact_type: "world".to_string(),
                actor_id: context.user.id,
            },
        )
        .await
    {
        Ok(row) => row,
        Err(error) => return ApiError::from_brain_error(error).into_response(),
    };
    let memory_entry = crate::brain::memory::MemoryEntryRecord::from(memory_row);

    let completion_message = json!({
        "id": Uuid::new_v4().to_string(),
        "role": "brain",
        "content": format!(
            "Plan {} completed and verified with {} evidence reference(s). Recorded outcome in Central Brain Memory ({}).",
            plan_uuid,
            updated_plan.evidence.len(),
            memory_entry.id
        ),
        "createdAt": now,
        "authorName": "AutCir Central Brain",
        "planId": plan_uuid.to_string(),
        "involvedVerticalIds": updated_plan.involved_vertical_ids,
        "mode": updated_plan.mode,
        "stage": "completion",
    });
    if let Err(error) = sqlx::query(
        "UPDATE brain_sessions SET messages = messages || $3::jsonb, updated_at = $4 \
         WHERE organization_id = $1 AND id = $2",
    )
    .bind(org)
    .bind(updated_plan.session_id)
    .bind(json!([completion_message]))
    .bind(now)
    .execute(&mut *tx)
    .await
    {
        return ApiError::internal(error).into_response();
    }
    if let Err(error) = tx.commit().await {
        return ApiError::internal(error).into_response();
    }
    Json(CompletePlanResponse {
        plan: updated_plan,
        memory_entry,
    })
    .into_response()
}
