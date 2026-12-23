//! Phase 9 remainder (R5.5 follow-up): the multi-agent scheduler readout, and the plan lifecycle routes
//! (schedule, pause, resume, cancel, step retry, workspaces, artifacts,
//! automated review, human review decision, delivery) ported from Node's
//! `server/intelligence/router.ts` (PART A/B/C) with its exact error strings.
//!
//! Document model (no migration, per the slice contract): workspaces live
//! embedded in their step document (`StepRecord::workspace`), artifacts and
//! review reports live in the plan's `review_comments` JSONB document under
//! internal markers (see `plans.rs`). OpenHands dispatch/pause/stop and the
//! sandbox diff path have no Rust counterpart yet: steps become `assigned`
//! with an isolated workspace, `externalResults`/`dispatchedRuns` are empty,
//! and the GitHub PR path of deliver uses `KEPLER_GITHUB_TOKEN` like the
//! repositories surface.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use axum::{
    extract::{Path as AxumPath, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{delete, get, post},
    Json, Router,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{
    api::auth::node_error,
    audit::{audit_best_effort, NewAudit},
    auth::{AuthContext, Role},
    brain::{
        plan_engine::{
            budget_exceeded_name, can_complete_plan, core_vertical, redact_secrets,
            relevant_files_for, retrieve_scored_memory, BudgetRow, ContextPackageRecord,
            PolicyInfo, ProjectRef, StepRecord, WorkspaceRecord,
        },
        plans::{
            accessible_project_ids, auth_or_node_error, load_knowledge_for_project, load_plan,
            load_plan_for_update, load_policies, memory_candidates, s, so, PlanRecord,
            ACCESS_DENIED,
        },
    },
    error::ApiError,
    governance::can_access_project_id,
    state::AppState,
};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/brain/scheduler", get(scheduler_status))
        .route(
            "/api/v1/brain/plans/{plan_id}/schedule",
            post(schedule_plan),
        )
        .route("/api/v1/brain/plans/{plan_id}/pause", post(pause_plan))
        .route("/api/v1/brain/plans/{plan_id}/resume", post(resume_plan))
        .route("/api/v1/brain/plans/{plan_id}/cancel", post(cancel_plan))
        .route(
            "/api/v1/brain/plans/{plan_id}/steps/{step_id}/retry",
            post(retry_step),
        )
        .route(
            "/api/v1/brain/plans/{plan_id}/workspaces",
            get(list_plan_workspaces),
        )
        .route(
            "/api/v1/brain/workspaces/{workspace_id}/diff",
            get(workspace_diff_handler),
        )
        .route(
            "/api/v1/brain/workspaces/{workspace_id}",
            delete(delete_workspace_handler),
        )
        .route(
            "/api/v1/brain/plans/{plan_id}/artifacts",
            post(create_plan_artifact),
        )
        .route(
            "/api/v1/brain/plans/{plan_id}/reviews",
            get(list_plan_reviews),
        )
        .route(
            "/api/v1/brain/plans/{plan_id}/review",
            post(run_plan_review_handler),
        )
        .route(
            "/api/v1/brain/reviews/{review_id}/decide",
            post(decide_review_handler),
        )
        .route(
            "/api/v1/brain/plans/{plan_id}/deliver",
            post(deliver_plan_handler),
        )
}

// ---------------------------------------------------------------------------
// Shared handler helpers
// ---------------------------------------------------------------------------

fn parse_path_uuid(raw: &str) -> Option<Uuid> {
    raw.trim().parse::<Uuid>().ok()
}

fn require_writer(context: &AuthContext, permission: &str) -> Result<(), Response> {
    crate::brain::plans::require_writer_node(context.role, permission)
}

async fn audit(
    state: &AppState,
    context: &AuthContext,
    action: &str,
    resource_type: &str,
    resource_id: Option<String>,
    details: String,
) {
    audit_best_effort(
        &state.db,
        context.organization.id,
        NewAudit {
            actor_user_id: Some(context.user.id),
            actor_email: context.user.email.clone(),
            actor_role: context.role.as_str().to_string(),
            action: action.to_string(),
            resource_type: resource_type.to_string(),
            resource_id,
            outcome: "success",
            details,
        },
    )
    .await;
}

async fn persist_plan_tx(
    tx: &mut sqlx::PgConnection,
    organization_id: Uuid,
    plan: &PlanRecord,
) -> anyhow::Result<()> {
    let steps_value: Vec<Value> = plan
        .steps
        .iter()
        .map(|step| serde_json::to_value(step).unwrap_or(Value::Null))
        .collect();
    sqlx::query(
        "UPDATE brain_plans SET stage = $3, delivery_state = $4, paused = $5, \
         security_gate = $6, steps = $7, evidence = $8, review_comments = $9, \
         completed_at = $10, updated_at = $11 \
         WHERE organization_id = $1 AND id = $2",
    )
    .bind(organization_id)
    .bind(plan.id)
    .bind(&plan.stage)
    .bind(&plan.delivery_state)
    .bind(plan.paused)
    .bind(&plan.security_policy_gate)
    .bind(json!(steps_value))
    .bind(json!(plan.evidence))
    .bind(json!(plan.stored_review_comment_documents()))
    .bind(plan.completed_at)
    .bind(plan.updated_at)
    .execute(&mut *tx)
    .await?;
    Ok(())
}

async fn begin_tx(state: &AppState) -> Result<sqlx::Transaction<'_, sqlx::Postgres>, Response> {
    state
        .db
        .begin()
        .await
        .map_err(|error| ApiError::internal(error).into_response())
}

async fn access_or_deny(
    state: &AppState,
    context: &AuthContext,
    project_id: Option<Uuid>,
) -> Result<(), Response> {
    if can_access_project_id(state, context, project_id).await {
        Ok(())
    } else {
        Err(node_error(StatusCode::FORBIDDEN, ACCESS_DENIED))
    }
}

fn short_id(prefix: &str) -> String {
    format!("{prefix}-{}", &Uuid::new_v4().simple().to_string()[..8])
}

fn finding_id() -> String {
    format!("rf-{}", &Uuid::new_v4().simple().to_string()[..6])
}

fn truncate_chars(text: &str, max: usize) -> String {
    text.chars().take(max).collect()
}

fn str_port(value: Option<&Value>, max: usize) -> String {
    match value.and_then(Value::as_str) {
        Some(text) => text.trim().chars().take(max).collect(),
        None => String::new(),
    }
}

fn str_arr_port(value: Option<&Value>, max_items: usize, max_len: usize) -> Vec<String> {
    match value.and_then(Value::as_array) {
        Some(items) => items
            .iter()
            .filter_map(Value::as_str)
            .map(|text| text.trim().chars().take(max_len).collect::<String>())
            .filter(|text| !text.is_empty())
            .take(max_items)
            .collect(),
        None => Vec::new(),
    }
}

/// Node's `sanitizeSlug` from `execution/workspace.ts`.
fn sanitize_slug(raw: &str) -> String {
    let cleaned: String = raw
        .to_lowercase()
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric() || *ch == '_' || *ch == '-')
        .collect();
    let sliced: String = cleaned.chars().take(32).collect();
    if sliced.is_empty() {
        "task".to_string()
    } else {
        sliced
    }
}

fn trim_cost(value: f64) -> String {
    if value.fract() == 0.0 {
        format!("{}", value as i64)
    } else {
        format!("{value}")
    }
}

// ---------------------------------------------------------------------------
// Scheduler configuration and the pure selection/lifecycle logic
// ---------------------------------------------------------------------------

/// Node's `DEFAULT_SCHEDULER_CONFIG` (`execution/scheduler.ts`).
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct SchedulerConfigRecord {
    #[serde(rename = "maxConcurrentAgents")]
    pub max_concurrent_agents: i32,
    #[serde(rename = "defaultTimeoutMs")]
    pub default_timeout_ms: i64,
    #[serde(rename = "maxRetries")]
    pub max_retries: i32,
    #[serde(rename = "backoffBaseMs")]
    pub backoff_base_ms: i64,
}

pub const DEFAULT_SCHEDULER_CONFIG: SchedulerConfigRecord = SchedulerConfigRecord {
    max_concurrent_agents: 3,
    default_timeout_ms: 120_000,
    max_retries: 2,
    backoff_base_ms: 2_000,
};

pub fn available_capacity(active: i64, max_concurrent: i32) -> i64 {
    (max_concurrent as i64 - active).max(0)
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct SkippedStepRecord {
    #[serde(rename = "stepId")]
    pub step_id: String,
    pub reason: String,
}

#[derive(Debug, Clone)]
pub enum AgentAssignment {
    Assigned { agent_id: String, reason: String },
    BudgetExhausted { agent_name: String },
    Unavailable,
}

#[derive(Debug, Clone)]
pub struct EligibleStep {
    pub index: usize,
    pub agent_id: Option<String>,
    pub reason: String,
}

#[derive(Debug, Clone)]
pub struct ScheduleSelection {
    pub eligible: Vec<EligibleStep>,
    pub skipped: Vec<SkippedStepRecord>,
    pub capacity_remaining: i32,
    pub active_count: i64,
}

const NO_AGENT_REASON: &str =
    "No connected agent available for this vertical — authorized for supervised/manual execution in isolated workspace";

/// Node's pending->ready promotion: every dependency `completed` (a missing
/// dependency never counts as completed).
pub fn promote_ready_steps(steps: &mut [StepRecord]) {
    let status_by_id: HashMap<String, String> = steps
        .iter()
        .map(|step| (step.id.clone(), step.status.clone()))
        .collect();
    for step in steps.iter_mut() {
        if step.status == "pending"
            && step
                .depends_on_step_ids
                .iter()
                .all(|dep| status_by_id.get(dep).map(String::as_str) == Some("completed"))
        {
            step.status = "ready".to_string();
        }
    }
}

/// Node's schedule-time gate unblock for lane-0 steps.
pub fn unblock_gate_steps(steps: &mut [StepRecord]) {
    let status_by_id: HashMap<String, String> = steps
        .iter()
        .map(|step| (step.id.clone(), step.status.clone()))
        .collect();
    for step in steps.iter_mut() {
        if step.status == "awaiting_approval" || step.status == "blocked" {
            let deps_complete = step
                .depends_on_step_ids
                .iter()
                .all(|dep| status_by_id.get(dep).map(String::as_str) == Some("completed"));
            step.status = if deps_complete { "ready" } else { "pending" }.to_string();
        }
    }
}

/// Port of `selectReadyStepsToSchedule` minus persistence: paused and budget
/// short-circuits, pending promotion, then ready steps up to capacity with the
/// caller's agent resolver (`budget.exceeded` naming lives in the resolver).
pub fn select_ready_steps(
    steps: &mut [StepRecord],
    paused: bool,
    project_budget_name: Option<String>,
    active_across: i64,
    max_concurrent: i32,
    mut agent_for: impl FnMut(&StepRecord, &HashSet<String>) -> AgentAssignment,
) -> ScheduleSelection {
    let capacity_remaining = available_capacity(active_across, max_concurrent) as i32;
    if paused {
        return ScheduleSelection {
            eligible: Vec::new(),
            skipped: vec![SkippedStepRecord {
                step_id: "*".to_string(),
                reason: "Plan execution is paused by operator".to_string(),
            }],
            capacity_remaining,
            active_count: active_across,
        };
    }
    if let Some(name) = project_budget_name {
        return ScheduleSelection {
            eligible: Vec::new(),
            skipped: vec![SkippedStepRecord {
                step_id: "*".to_string(),
                reason: format!("Budget \"{name}\" exceeded"),
            }],
            capacity_remaining: 0,
            active_count: active_across,
        };
    }

    promote_ready_steps(steps);

    let mut eligible: Vec<EligibleStep> = Vec::new();
    let mut skipped: Vec<SkippedStepRecord> = Vec::new();
    let mut claimed: HashSet<String> = HashSet::new();
    for (index, step) in steps.iter().enumerate() {
        if step.status != "ready" {
            continue;
        }
        if eligible.len() as i32 >= capacity_remaining {
            skipped.push(SkippedStepRecord {
                step_id: step.id.clone(),
                reason: format!("Concurrency limit reached (maxConcurrentAgents={max_concurrent})"),
            });
            continue;
        }
        match agent_for(step, &claimed) {
            AgentAssignment::Assigned { agent_id, reason } => {
                claimed.insert(agent_id.clone());
                eligible.push(EligibleStep {
                    index,
                    agent_id: Some(agent_id),
                    reason,
                });
            }
            AgentAssignment::BudgetExhausted { agent_name } => {
                skipped.push(SkippedStepRecord {
                    step_id: step.id.clone(),
                    reason: format!("Agent {agent_name} budget exhausted"),
                });
            }
            AgentAssignment::Unavailable => {
                eligible.push(EligibleStep {
                    index,
                    agent_id: None,
                    reason: NO_AGENT_REASON.to_string(),
                });
            }
        }
    }
    ScheduleSelection {
        eligible,
        skipped,
        capacity_remaining,
        active_count: active_across,
    }
}

/// Lifecycle transition table (pure): pause/resume/cancel mutate exactly the
/// fields Node's handlers mutate, nothing more.
pub fn apply_pause(plan: &mut PlanRecord, now: DateTime<Utc>) {
    plan.paused = true;
    plan.updated_at = now;
}

pub fn apply_resume(plan: &mut PlanRecord, now: DateTime<Utc>) {
    plan.paused = false;
    plan.updated_at = now;
}

pub fn apply_cancel(plan: &mut PlanRecord, now: DateTime<Utc>) {
    plan.paused = false;
    plan.stage = "blocked".to_string();
    plan.updated_at = now;
    for step in plan.steps.iter_mut() {
        if step.status != "completed" {
            step.status = "cancelled".to_string();
        }
    }
}

#[derive(Debug)]
pub struct RetryOutcome {
    pub retry_count: i32,
    pub next_retry_at: DateTime<Utc>,
    pub backoff_ms: i64,
}

/// Node's step-retry arithmetic with its exact limit string.
pub fn retry_decision(
    current_retries: i32,
    max_retries: i32,
    backoff_base_ms: i64,
    now: DateTime<Utc>,
) -> Result<RetryOutcome, String> {
    if current_retries >= max_retries {
        return Err(format!("Step exceeded maximum retry limit ({max_retries})"));
    }
    let shift = current_retries.clamp(0, 30) as u32;
    let backoff_ms = backoff_base_ms.saturating_mul(1_i64 << shift);
    Ok(RetryOutcome {
        retry_count: current_retries + 1,
        next_retry_at: now + chrono::Duration::milliseconds(backoff_ms),
        backoff_ms,
    })
}

// ---------------------------------------------------------------------------
// Scheduler readout
// ---------------------------------------------------------------------------

#[derive(Debug, Serialize, ToSchema)]
pub struct SchedulerResponse {
    pub config: SchedulerConfigRecord,
    #[serde(rename = "activeConcurrentSteps")]
    pub active_concurrent_steps: i64,
    #[serde(rename = "availableCapacity")]
    pub available_capacity: i64,
}

async fn count_active_steps(state: &AppState, organization_id: Uuid) -> anyhow::Result<i64> {
    let rows: Vec<Value> =
        sqlx::query_scalar("SELECT steps FROM brain_plans WHERE organization_id = $1")
            .bind(organization_id)
            .fetch_all(&state.db)
            .await?;
    let mut active: i64 = 0;
    for steps_value in rows {
        let steps: Vec<StepRecord> = serde_json::from_value(steps_value).unwrap_or_default();
        active += steps
            .iter()
            .filter(|step| step.status == "running" || step.status == "assigned")
            .count() as i64;
    }
    Ok(active)
}

#[utoipa::path(
    get,
    path = "/api/v1/brain/scheduler",
    tag = "brain",
    responses(
        (status = 200, description = "Scheduler state", body = SchedulerResponse),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn scheduler_status(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    let active = match count_active_steps(&state, context.organization.id).await {
        Ok(active) => active,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    Json(SchedulerResponse {
        available_capacity: available_capacity(
            active,
            DEFAULT_SCHEDULER_CONFIG.max_concurrent_agents,
        ),
        active_concurrent_steps: active,
        config: DEFAULT_SCHEDULER_CONFIG.clone(),
    })
    .into_response()
}

// ---------------------------------------------------------------------------
// Workspace inspection (git worktrees provisioned at schedule time)
// ---------------------------------------------------------------------------

/// Node's changed-file parsing from `git status --porcelain` output.
pub fn parse_changed_files(porcelain: &str) -> Vec<String> {
    porcelain
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .filter_map(|line| {
            let mut chars = line.chars();
            chars.next();
            chars.next();
            let rest: String = chars.collect();
            let trimmed = rest.trim();
            let without_arrow = trimmed
                .strip_prefix("->")
                .map(|rest| rest.trim_start())
                .unwrap_or(trimmed);
            if without_arrow.is_empty() {
                None
            } else {
                Some(without_arrow.to_string())
            }
        })
        .collect()
}

pub struct DiffInspection {
    pub changed_files: Vec<String>,
    pub diff: String,
    pub status: String,
    pub error: Option<String>,
}

async fn inspect_workspace_diff(
    workspace: &WorkspaceRecord,
    repo_root: Option<&Path>,
) -> DiffInspection {
    let stored_diff = workspace.diff_preview.clone().unwrap_or_default();
    let is_copy = workspace.mode.as_deref() == Some("agent_copy");
    // A copy outlives the step that used it: once the step is cleaned, its copy is not its diff.
    if is_copy && workspace.status == "cleaned" {
        return DiffInspection {
            changed_files: workspace.changed_files.clone(),
            diff: stored_diff,
            status: "cleaned".to_string(),
            error: None,
        };
    }
    if !(is_copy || workspace.mode.as_deref() == Some("git_worktree"))
        || workspace.worktree_path.is_none()
    {
        return DiffInspection {
            changed_files: workspace.changed_files.clone(),
            diff: stored_diff,
            status: workspace.status.clone(),
            error: Some(
                if workspace.mode.as_deref() == Some("openhands_sandbox") {
                    "Workspace is managed inside external OpenHands sandbox."
                } else {
                    "No local git worktree active for this step."
                }
                .to_string(),
            ),
        };
    }
    let path_str = workspace.worktree_path.clone().expect("checked above");
    let path = PathBuf::from(&path_str);
    if !path.exists() {
        return DiffInspection {
            changed_files: workspace.changed_files.clone(),
            diff: stored_diff,
            status: "cleaned".to_string(),
            error: None,
        };
    }
    if is_copy {
        if !crate::agent_copy::is_agent_copy(&path) {
            return DiffInspection {
                changed_files: workspace.changed_files.clone(),
                diff: stored_diff,
                status: "cleaned".to_string(),
                error: None,
            };
        }
    } else if let Some(root) = repo_root {
        if crate::workspace::confined_worktree(root, &path_str).is_none() {
            return DiffInspection {
                changed_files: workspace.changed_files.clone(),
                diff: stored_diff,
                status: "cleaned".to_string(),
                error: None,
            };
        }
    }
    let status_raw = crate::workspace::git_output(&path, &["status", "--porcelain"], 3)
        .await
        .unwrap_or_default();
    let changed_files = parse_changed_files(&status_raw);
    let diff_raw = crate::workspace::git_output(&path, &["diff", "HEAD"], 4)
        .await
        .unwrap_or_default();
    let diff = redact_secrets(&truncate_chars(&diff_raw, 24_000));
    DiffInspection {
        status: if changed_files.is_empty() {
            "active".to_string()
        } else {
            "diff_ready".to_string()
        },
        changed_files,
        diff,
        error: None,
    }
}

#[derive(Debug, Clone)]
struct RepoLite {
    id: Uuid,
    full_name: String,
    default_branch: String,
    indexed_commit_sha: Option<String>,
    local_path: Option<String>,
}

async fn load_project_repos(
    state: &AppState,
    organization_id: Uuid,
    project_id: Option<Uuid>,
) -> Vec<RepoLite> {
    let Some(project_id) = project_id else {
        return Vec::new();
    };
    sqlx::query_as::<_, (Uuid, String, String, Option<String>, Option<String>)>(
        "SELECT id, full_name, default_branch, indexed_commit_sha, local_path \
         FROM repositories WHERE organization_id = $1 AND project_id = $2 \
         ORDER BY created_at DESC",
    )
    .bind(organization_id)
    .bind(project_id)
    .fetch_all(&state.db)
    .await
    .unwrap_or_default()
    .into_iter()
    .map(
        |(id, full_name, default_branch, indexed_commit_sha, local_path)| RepoLite {
            id,
            full_name,
            default_branch,
            indexed_commit_sha,
            local_path,
        },
    )
    .collect()
}

async fn provision_workspace(
    plan: &PlanRecord,
    step: &StepRecord,
    primary_repo: Option<&RepoLite>,
    chosen: Result<Option<String>, String>,
    ts: DateTime<Utc>,
) -> WorkspaceRecord {
    let id = short_id("wks");
    let branch_name = format!(
        "autcir/{}-{}",
        sanitize_slug(&plan.id.to_string()),
        sanitize_slug(&step.id)
    );
    let base = WorkspaceRecord {
        id: id.clone(),
        plan_id: plan.id.to_string(),
        step_id: step.id.clone(),
        project_id: plan.project_id.map(|p| p.to_string()),
        repository_id: primary_repo.map(|r| r.id.to_string()),
        repository_full_name: primary_repo.map(|r| r.full_name.clone()),
        mode: None,
        branch_name: branch_name.clone(),
        worktree_path: None,
        base_commit_sha: None,
        status: "created".to_string(),
        changed_files: Vec::new(),
        diff_preview: None,
        error: None,
        created_at: ts,
        updated_at: ts,
    };

    let Some(repo) = primary_repo else {
        return WorkspaceRecord {
            mode: Some("no_local_repo_attached".to_string()),
            error: Some(
                "No local git repository path attached; workspace isolation delegated to external runner or attach a local repository path."
                    .to_string(),
            ),
            ..base
        };
    };
    let Some(local_path) = repo
        .local_path
        .as_deref()
        .filter(|path| !path.trim().is_empty())
    else {
        return WorkspaceRecord {
            mode: Some("no_local_repo_attached".to_string()),
            error: Some(
                "No local git repository path attached; workspace isolation delegated to external runner or attach a local repository path."
                    .to_string(),
            ),
            ..base
        };
    };

    let root = PathBuf::from(local_path);
    let head = crate::workspace::git_output(&root, &["rev-parse", "HEAD"], 3).await;
    let head_sha = match head {
        Ok(text) => text.trim().to_string(),
        Err(error) => {
            return WorkspaceRecord {
                mode: Some("git_worktree".to_string()),
                status: "failed".to_string(),
                error: Some(format!(
                    "Target path is not a valid Git repository with commits: {}",
                    redact_secrets(&truncate_chars(&error, 300))
                )),
                ..base
            };
        }
    };
    // The step's agent (or the agent of its vertical when none is assigned) works in its own copy on
    // the working branch; the project's checkout gets no branch and no worktree (decision 0028).
    let agent = step
        .assigned_agent_id
        .as_deref()
        .filter(|id| !id.trim().is_empty())
        .unwrap_or(step.vertical_id.as_str());
    let copy = match chosen {
        Ok(branch) => crate::agent_copy::agent_copy(&root, agent, branch.as_deref()).await,
        Err(error) => Err(error),
    };
    match copy {
        Ok(copy) => WorkspaceRecord {
            mode: Some("agent_copy".to_string()),
            // The commit the copy starts from: the project's checkout may be on another branch.
            base_commit_sha: crate::workspace::git_output(&copy.path, &["rev-parse", "HEAD"], 3)
                .await
                .ok()
                .map(|sha| sha.trim().to_string()),
            branch_name: copy.branch,
            worktree_path: Some(copy.path.display().to_string()),
            status: "active".to_string(),
            ..base
        },
        Err(error) => WorkspaceRecord {
            mode: Some("agent_copy".to_string()),
            status: "failed".to_string(),
            base_commit_sha: Some(head_sha),
            error: Some(redact_secrets(&truncate_chars(&error, 300))),
            ..base
        },
    }
}

async fn find_workspace_plan(
    state: &AppState,
    organization_id: Uuid,
    workspace_id: &str,
) -> Option<(Uuid, usize)> {
    let rows = sqlx::query_as::<_, PlanListRow>(
        "SELECT id, organization_id, session_id, project_id, title, objective, mode, stage, \
         risk_level, delivery_state, paused, involved_vertical_ids, security_gate, steps, \
         evidence, review_comments, created_by, created_at, updated_at, completed_at \
         FROM brain_plans WHERE organization_id = $1 ORDER BY created_at DESC",
    )
    .bind(organization_id)
    .fetch_all(&state.db)
    .await
    .ok()?;
    for row in rows {
        let plan: PlanRecord = row.into();
        if let Some(position) = plan.steps.iter().position(|step| {
            step.workspace
                .as_ref()
                .map(|ws| ws.id == workspace_id)
                .unwrap_or(false)
        }) {
            return Some((plan.id, position));
        }
    }
    None
}

// `PlanRow` conversion reused through a local alias row mirroring `plans.rs`.
type PlanListRow = crate::brain::plans::PlanRow;

// ---------------------------------------------------------------------------
// Plan lifecycle handlers
// ---------------------------------------------------------------------------

#[derive(Debug, Serialize, ToSchema)]
pub struct SchedulePlanResponse {
    pub plan: PlanRecord,
    #[serde(rename = "scheduledCount")]
    pub scheduled_count: usize,
    pub skipped: Vec<SkippedStepRecord>,
    pub workspaces: Vec<WorkspaceRecord>,
    #[serde(rename = "dispatchedRuns")]
    pub dispatched_runs: Vec<Value>,
}

#[utoipa::path(
    post,
    path = "/api/v1/brain/plans/{plan_id}/schedule",
    tag = "brain",
    params(("plan_id" = String, Path, description = "Plan identifier")),
    responses(
        (status = 200, description = "Plan scheduled", body = SchedulePlanResponse),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Forbidden or security gate blocked", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "Plan not found", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn schedule_plan(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(plan_id): AxumPath<String>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = require_writer(&context, "runs:manage") {
        return response;
    }
    let Some(plan_uuid) = parse_path_uuid(&plan_id) else {
        return node_error(StatusCode::NOT_FOUND, "Orchestration plan not found");
    };
    let org = context.organization.id;

    // Prep reads on the pool (repos, budgets, agents, memories, knowledge).
    let accessible = accessible_project_ids(&state, &context).await;
    let privileged = matches!(context.role, Role::Owner | Role::Admin);

    let mut tx = match begin_tx(&state).await {
        Ok(tx) => tx,
        Err(response) => return response,
    };
    let loaded = match load_plan_for_update(&mut tx, org, plan_uuid).await {
        Ok(plan) => plan,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let Some(mut plan) = loaded else {
        return node_error(StatusCode::NOT_FOUND, "Orchestration plan not found");
    };
    if let Err(response) = access_or_deny(&state, &context, plan.project_id).await {
        return response;
    }

    // Strictly enforce the System 3 human approval gate (Node wording).
    let gate_required = plan
        .security_policy_gate
        .get("required")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if gate_required {
        let approval_uuid = plan
            .security_policy_gate
            .get("approvalId")
            .and_then(Value::as_str)
            .and_then(|raw| raw.parse::<Uuid>().ok());
        let approval_status: Option<String> = match approval_uuid {
            Some(uuid) => sqlx::query_scalar(
                "SELECT status FROM approvals WHERE organization_id = $1 AND id = $2",
            )
            .bind(org)
            .bind(uuid)
            .fetch_optional(&mut *tx)
            .await
            .unwrap_or(None),
            None => None,
        };
        if approval_status.as_deref() != Some("approved") {
            return node_error(
                StatusCode::FORBIDDEN,
                format!(
                    "Scheduling blocked by Security Vertical V04: human approval is {}.",
                    approval_status.as_deref().unwrap_or("missing")
                ),
            );
        }
        if let Some(object) = plan.security_policy_gate.as_object_mut() {
            object.insert("blocked".to_string(), Value::Bool(false));
        }
        unblock_gate_steps(&mut plan.steps);
    }

    let project_ref: Option<ProjectRef> = match plan.project_id {
        Some(pid) => crate::brain::plans::load_project_ref(&state, org, pid)
            .await
            .unwrap_or(None),
        None => None,
    };
    let repos = load_project_repos(&state, org, plan.project_id).await;
    let primary_repo = repos
        .iter()
        .find(|repo| {
            repo.local_path
                .as_deref()
                .is_some_and(|path| !path.trim().is_empty())
        })
        .or_else(|| repos.first());
    let project_summary = match &project_ref {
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
    let repo_context = if repos.is_empty() {
        "No repository attached yet".to_string()
    } else {
        repos
            .iter()
            .take(3)
            .map(|repo| match &repo.indexed_commit_sha {
                Some(sha) => format!(
                    "{} (branch={}, commit={})",
                    repo.full_name,
                    repo.default_branch,
                    sha.chars().take(10).collect::<String>()
                ),
                None => format!("{} (branch={})", repo.full_name, repo.default_branch),
            })
            .collect::<Vec<_>>()
            .join("; ")
    };

    let budgets: Vec<BudgetRow> =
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
            |(scope, scope_id, name, status, spent_cents, monthly_limit_cents)| BudgetRow {
                scope,
                scope_id,
                name,
                status,
                spent_cents,
                monthly_limit_cents,
            },
        )
        .collect();
    let project_budget_name = budget_exceeded_name(&budgets, plan.project_id, None);

    let agents = state
        .agents
        .list(org, plan.project_id)
        .await
        .unwrap_or_default()
        .into_iter()
        .filter(|agent| {
            privileged
                || agent.project_id.is_none()
                || agent
                    .project_id
                    .map(|pid| accessible.contains(&pid))
                    .unwrap_or(false)
        })
        .collect::<Vec<_>>();

    let active_across = count_active_steps(&state, org).await.unwrap_or(0);

    let memory_rows = state
        .scoped_brain
        .list_human_memories(org, false)
        .await
        .unwrap_or_default();
    let candidates = memory_candidates(&memory_rows);
    let relevant = match crate::brain::recall::recall_memory_candidates(
        &state.db,
        org,
        plan.project_id,
        &plan.involved_vertical_ids,
        &plan.objective,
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
                plan.project_id,
                &plan.involved_vertical_ids,
                &plan.objective,
                &accessible,
                privileged,
                10,
            )
        }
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
    let policies: Vec<PolicyInfo> = load_policies(&state, org).await;
    let security_policy: Vec<String> = policies
        .iter()
        .filter(|p| p.enforcement == "enforce")
        .map(|p| format!("{}: {}", p.name, p.description))
        .collect();

    let (node_names, file_paths, indexed_sha, _indexed_files) =
        load_knowledge_for_project(&state, org, plan.project_id).await;

    let plan_project_id = plan.project_id;
    let selection = select_ready_steps(
        &mut plan.steps,
        plan.paused,
        project_budget_name,
        active_across,
        DEFAULT_SCHEDULER_CONFIG.max_concurrent_agents,
        |step, claimed| {
            let assigned_uuid = step
                .assigned_agent_id
                .as_deref()
                .and_then(|raw| raw.parse::<Uuid>().ok());
            let candidate = agents
                .iter()
                .find(|agent| {
                    agent.enabled
                        && !claimed.contains(&agent.id.to_string())
                        && assigned_uuid == Some(agent.id)
                })
                .or_else(|| {
                    agents.iter().find(|agent| {
                        agent.enabled
                            && agent.slug.as_deref() == Some(step.vertical_id.as_str())
                            && !claimed.contains(&agent.id.to_string())
                    })
                });
            match candidate {
                None => AgentAssignment::Unavailable,
                Some(agent) => {
                    let agent_id = agent.id.to_string();
                    if budget_exceeded_name(&budgets, plan_project_id, Some(&agent_id)).is_some() {
                        AgentAssignment::BudgetExhausted {
                            agent_name: agent.name.clone(),
                        }
                    } else {
                        AgentAssignment::Assigned {
                            reason: format!(
                                "Assigned to {} ({}, adapter=connected)",
                                agent.name, agent.runtime
                            ),
                            agent_id,
                        }
                    }
                }
            }
        },
    );

    let ts = Utc::now();
    let eligible_count = selection.eligible.len();
    if eligible_count > 0 {
        plan.stage = "execution".to_string();
        plan.updated_at = ts;
    }

    let mut created_workspaces: Vec<WorkspaceRecord> = Vec::new();
    for eligible in &selection.eligible {
        let (step_id, vertical_id, step_title, needs_workspace) = {
            let step = &plan.steps[eligible.index];
            (
                step.id.clone(),
                step.vertical_id.clone(),
                step.title.clone(),
                step.workspace.is_none()
                    || step
                        .workspace
                        .as_ref()
                        .map(|ws| ws.status == "cleaned")
                        .unwrap_or(true),
            )
        };
        let dep_titles: Vec<String> = {
            let wanted: HashSet<&str> = plan.steps[eligible.index]
                .depends_on_step_ids
                .iter()
                .map(String::as_str)
                .collect();
            plan.steps
                .iter()
                .filter(|s| wanted.contains(s.id.as_str()))
                .map(|s| format!("{} ({})", s.title, s.status))
                .collect()
        };
        let relevant_files = relevant_files_for(&vertical_id, &file_paths);
        let vertical = core_vertical(&vertical_id);
        let mut constraints: Vec<String> = vertical
            .map(|v| {
                v.escalation_rules
                    .iter()
                    .take(3)
                    .map(|r| r.to_string())
                    .collect()
            })
            .unwrap_or_default();
        if let Some(v) = vertical {
            constraints.push(format!(
                "Max concurrent runs for {}: {}",
                v.code, v.max_concurrent_runs
            ));
            constraints.push(format!(
                "Max cost per run: ${}",
                trim_cost(v.max_cost_per_run_usd)
            ));
        }
        let context_pkg = ContextPackageRecord {
            step_id: step_id.clone(),
            vertical_id: vertical_id.clone(),
            project_summary: Some(project_summary.clone()),
            repository_context: Some(repo_context.clone()),
            task_spec: Some(format!("{}\nObjective: {}", step_title, plan.objective)),
            relevant_architecture_nodes: node_names.clone(),
            dependencies: Some(dep_titles),
            approved_decisions: Some(approvable_memories.clone()),
            security_policy: Some(security_policy.clone()),
            generated_at: Some(ts),
            expected_output: Some(
                vertical
                    .map(|v| v.completion_criteria.join("; "))
                    .filter(|text| !text.is_empty())
                    .unwrap_or_else(|| {
                        "Verifiable diff, test evidence, and completion summary.".to_string()
                    }),
            ),
            indexed_commit_sha: indexed_sha.clone(),
            relevant_files: relevant_files.clone(),
            constraints,
        };

        let new_workspace = if needs_workspace {
            let step_snapshot = plan.steps[eligible.index].clone();
            let chosen = match plan.project_id {
                Some(project) => crate::work_branch::chosen(&state.db, project).await,
                None => Ok(None),
            };
            Some(provision_workspace(&plan, &step_snapshot, primary_repo, chosen, ts).await)
        } else {
            None
        };

        let (branch_name, ws_mode, summary_files_len) = {
            let step = &mut plan.steps[eligible.index];
            step.context_package = Some(context_pkg);
            if step.started_at.is_none() {
                step.started_at = Some(ts);
            }
            if let Some(ws) = new_workspace {
                step.workspace_id = Some(ws.id.clone());
                created_workspaces.push(ws.clone());
                step.workspace = Some(ws);
            }
            step.assigned_agent_id = eligible.agent_id.clone();
            step.status = "assigned".to_string();
            let ws = step.workspace.clone().expect("workspace provisioned above");
            step.output_summary = Some(format!(
                "{} · isolated workspace={} ({}).",
                eligible.reason,
                ws.mode.as_deref().unwrap_or(""),
                ws.branch_name
            ));
            (
                ws.branch_name.clone(),
                ws.mode.clone().unwrap_or_default(),
                relevant_files.len(),
            )
        };

        let vertical_code = core_vertical(&vertical_id)
            .map(|v| v.code.to_string())
            .unwrap_or_else(|| vertical_id.clone());
        let artifact = json!({
            "id": short_id("art"),
            "planId": plan.id.to_string(),
            "stepId": step_id,
            "verticalId": vertical_id,
            "agentId": eligible.agent_id,
            "kind": "handoff",
            "title": format!("Context Package & Workspace Provisioned ({vertical_code})"),
            "summary": format!(
                "Branch {branch_name} ({ws_mode}) · {summary_files_len} relevant file(s) scoped · commit={}",
                indexed_sha.as_deref().unwrap_or("n/a")
            ),
            "filePaths": relevant_files.iter().take(8).cloned().collect::<Vec<_>>(),
            "createdBy": context.user.email.clone(),
            "createdAt": ts,
        });
        plan.artifacts.insert(0, artifact);
    }

    if let Err(error) = persist_plan_tx(&mut tx, org, &plan).await {
        return ApiError::internal(error).into_response();
    }
    if let Err(error) = tx.commit().await {
        return ApiError::internal(error).into_response();
    }
    audit(
        &state,
        &context,
        "brain:plan_schedule",
        "orchestration_plan",
        Some(plan.id.to_string()),
        format!(
            "Scheduled {eligible_count} parallel step(s) (workspaces={}, openhandsRuns=0, skipped={})",
            created_workspaces.len(),
            selection.skipped.len()
        ),
    )
    .await;

    Json(SchedulePlanResponse {
        plan,
        scheduled_count: eligible_count,
        skipped: selection.skipped,
        workspaces: created_workspaces,
        dispatched_runs: Vec::new(),
    })
    .into_response()
}

#[derive(Debug, Serialize, ToSchema)]
pub struct PauseResumePlanResponse {
    pub plan: PlanRecord,
    #[serde(rename = "externalResults")]
    pub external_results: Vec<Value>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct CancelPlanResponse {
    pub plan: PlanRecord,
}

async fn mutate_plan_simple(
    state: &AppState,
    context: &AuthContext,
    raw_plan_id: &str,
    audit_action: &str,
    audit_details: impl Fn(&PlanRecord) -> String,
    apply: impl Fn(&mut PlanRecord, DateTime<Utc>),
) -> Result<PlanRecord, Response> {
    let Some(plan_uuid) = parse_path_uuid(raw_plan_id) else {
        return Err(node_error(
            StatusCode::NOT_FOUND,
            "Orchestration plan not found",
        ));
    };
    let org = context.organization.id;
    let mut tx = begin_tx(state).await?;
    let loaded = load_plan_for_update(&mut tx, org, plan_uuid)
        .await
        .map_err(|e| ApiError::internal(e).into_response())?;
    let Some(mut plan) = loaded else {
        return Err(node_error(
            StatusCode::NOT_FOUND,
            "Orchestration plan not found",
        ));
    };
    access_or_deny(state, context, plan.project_id).await?;
    let now = Utc::now();
    apply(&mut plan, now);
    persist_plan_tx(&mut tx, org, &plan)
        .await
        .map_err(|e| ApiError::internal(e).into_response())?;
    tx.commit()
        .await
        .map_err(|e| ApiError::internal(e).into_response())?;
    audit(
        state,
        context,
        audit_action,
        "orchestration_plan",
        Some(plan.id.to_string()),
        audit_details(&plan),
    )
    .await;
    Ok(plan)
}

/// Shared guard + load for the pause/resume/cancel family (identical Node
/// 404/access prologue differs only in the audit line and the transition).
macro_rules! lifecycle_handler {
    ($name:ident, $path:literal, $apply:expr, $action:literal, $verb:expr) => {
        #[utoipa::path(
            post,
            path = $path,
            tag = "brain",
            params(("plan_id" = String, Path, description = "Plan identifier")),
            responses(
                (status = 200, description = "Plan updated", body = PauseResumePlanResponse),
                (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
                (status = 403, description = "Forbidden", body = crate::api::auth::NodeErrorBody),
                (status = 404, description = "Plan not found", body = crate::api::auth::NodeErrorBody)
            )
        )]
        pub async fn $name(
            State(state): State<AppState>,
            headers: HeaderMap,
            AxumPath(plan_id): AxumPath<String>,
        ) -> Response {
            let context = match auth_or_node_error(&state, &headers).await {
                Ok(context) => context,
                Err(response) => return response,
            };
            if let Err(response) = require_writer(&context, "runs:manage") {
                return response;
            }
            match mutate_plan_simple(
                &state,
                &context,
                &plan_id,
                $action,
                |plan| format!("{} orchestration plan {}", $verb, plan.id),
                $apply,
            )
            .await
            {
                Ok(plan) => Json(PauseResumePlanResponse {
                    plan,
                    external_results: Vec::new(),
                })
                .into_response(),
                Err(response) => response,
            }
        }
    };
}

lifecycle_handler!(
    pause_plan,
    "/api/v1/brain/plans/{plan_id}/pause",
    |plan: &mut PlanRecord, now: DateTime<Utc>| apply_pause(plan, now),
    "brain:plan_pause",
    "Paused"
);

lifecycle_handler!(
    resume_plan,
    "/api/v1/brain/plans/{plan_id}/resume",
    |plan: &mut PlanRecord, now: DateTime<Utc>| apply_resume(plan, now),
    "brain:plan_resume",
    "Resumed"
);

#[utoipa::path(
    post,
    path = "/api/v1/brain/plans/{plan_id}/cancel",
    tag = "brain",
    params(("plan_id" = String, Path, description = "Plan identifier")),
    responses(
        (status = 200, description = "Plan cancelled", body = CancelPlanResponse),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Forbidden", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "Plan not found", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn cancel_plan(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(plan_id): AxumPath<String>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = require_writer(&context, "runs:manage") {
        return response;
    }
    match mutate_plan_simple(
        &state,
        &context,
        &plan_id,
        "brain:plan_cancel",
        |plan| format!("Cancelled orchestration plan {}", plan.id),
        |plan: &mut PlanRecord, now: DateTime<Utc>| apply_cancel(plan, now),
    )
    .await
    {
        Ok(plan) => Json(CancelPlanResponse { plan }).into_response(),
        Err(response) => response,
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct RetryStepResponse {
    pub plan: PlanRecord,
    pub step: StepRecord,
}

#[utoipa::path(
    post,
    path = "/api/v1/brain/plans/{plan_id}/steps/{step_id}/retry",
    tag = "brain",
    params(
        ("plan_id" = String, Path, description = "Plan identifier"),
        ("step_id" = String, Path, description = "Step identifier")
    ),
    responses(
        (status = 200, description = "Step queued for retry", body = RetryStepResponse),
        (status = 400, description = "Retry limit exceeded", body = crate::api::auth::NodeErrorBody),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Forbidden", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "Plan or step not found", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn retry_step(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath((plan_id, step_id)): AxumPath<(String, String)>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = require_writer(&context, "runs:manage") {
        return response;
    }
    let Some(plan_uuid) = parse_path_uuid(&plan_id) else {
        return node_error(StatusCode::NOT_FOUND, "Orchestration plan not found");
    };
    let org = context.organization.id;
    let mut tx = match begin_tx(&state).await {
        Ok(tx) => tx,
        Err(response) => return response,
    };
    let loaded = match load_plan_for_update(&mut tx, org, plan_uuid).await {
        Ok(plan) => plan,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let Some(mut plan) = loaded else {
        return node_error(StatusCode::NOT_FOUND, "Orchestration plan not found");
    };
    if let Err(response) = access_or_deny(&state, &context, plan.project_id).await {
        return response;
    }
    let wanted_step = step_id.trim().chars().take(64).collect::<String>();
    let Some(index) = plan.steps.iter().position(|step| step.id == wanted_step) else {
        return node_error(StatusCode::NOT_FOUND, "Orchestration step not found");
    };
    let step = &plan.steps[index];
    let max_retries = step
        .max_retries
        .unwrap_or(DEFAULT_SCHEDULER_CONFIG.max_retries);
    let outcome = match retry_decision(
        step.retry_count,
        max_retries,
        DEFAULT_SCHEDULER_CONFIG.backoff_base_ms,
        Utc::now(),
    ) {
        Ok(outcome) => outcome,
        Err(reason) => return node_error(StatusCode::BAD_REQUEST, reason),
    };
    let step = &mut plan.steps[index];
    step.retry_count = outcome.retry_count;
    step.status = "ready".to_string();
    step.next_retry_at = Some(outcome.next_retry_at);
    step.output_summary = Some(format!(
        "Queued for retry #{} (backoff {}ms)",
        outcome.retry_count, outcome.backoff_ms
    ));
    plan.updated_at = Utc::now();
    let step_clone = plan.steps[index].clone();
    if let Err(error) = persist_plan_tx(&mut tx, org, &plan).await {
        return ApiError::internal(error).into_response();
    }
    if let Err(error) = tx.commit().await {
        return ApiError::internal(error).into_response();
    }
    audit(
        &state,
        &context,
        "brain:step_retry",
        "orchestration_step",
        Some(step_clone.id.clone()),
        format!(
            "Scheduled retry #{} for step {} in plan {}",
            step_clone.retry_count, step_clone.id, plan.id
        ),
    )
    .await;
    Json(RetryStepResponse {
        plan,
        step: step_clone,
    })
    .into_response()
}

#[derive(Debug, Serialize, ToSchema)]
pub struct PlanWorkspacesResponse {
    pub workspaces: Vec<WorkspaceRecord>,
}

#[utoipa::path(
    get,
    path = "/api/v1/brain/plans/{plan_id}/workspaces",
    tag = "brain",
    params(("plan_id" = String, Path, description = "Plan identifier")),
    responses(
        (status = 200, description = "Plan workspaces", body = PlanWorkspacesResponse),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Forbidden", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "Plan not found", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn list_plan_workspaces(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(plan_id): AxumPath<String>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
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
    if let Err(response) = access_or_deny(&state, &context, plan.project_id).await {
        return response;
    }
    let workspaces = plan
        .steps
        .iter()
        .filter_map(|step| step.workspace.clone())
        .collect();
    Json(PlanWorkspacesResponse { workspaces }).into_response()
}

async fn repo_root_for(
    state: &AppState,
    organization_id: Uuid,
    workspace: &WorkspaceRecord,
) -> Option<PathBuf> {
    let repo_uuid = workspace
        .repository_id
        .as_deref()
        .and_then(|raw| raw.parse::<Uuid>().ok())?;
    let local: Option<String> = sqlx::query_scalar(
        "SELECT local_path FROM repositories WHERE organization_id = $1 AND id = $2",
    )
    .bind(organization_id)
    .bind(repo_uuid)
    .fetch_optional(&state.db)
    .await
    .ok()
    .flatten();
    local
        .filter(|path| !path.trim().is_empty())
        .map(PathBuf::from)
}

#[utoipa::path(
    get,
    path = "/api/v1/brain/workspaces/{workspace_id}/diff",
    tag = "brain",
    params(("workspace_id" = String, Path, description = "Workspace identifier")),
    responses(
        (status = 200, description = "Workspace diff", body = serde_json::Value),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Forbidden", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "Workspace not found", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn workspace_diff_handler(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(workspace_id): AxumPath<String>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    let org = context.organization.id;
    let workspace_param = workspace_id.trim().chars().take(64).collect::<String>();
    let Some((plan_uuid, _)) = find_workspace_plan(&state, org, &workspace_param).await else {
        return node_error(StatusCode::NOT_FOUND, "Workspace not found");
    };
    let mut tx = match begin_tx(&state).await {
        Ok(tx) => tx,
        Err(response) => return response,
    };
    let loaded = match load_plan_for_update(&mut tx, org, plan_uuid).await {
        Ok(plan) => plan,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let Some(mut plan) = loaded else {
        return node_error(StatusCode::NOT_FOUND, "Workspace not found");
    };
    if let Err(response) = access_or_deny(&state, &context, plan.project_id).await {
        return response;
    }
    let Some(index) = plan.steps.iter().position(|step| {
        step.workspace
            .as_ref()
            .map(|ws| ws.id == workspace_param)
            .unwrap_or(false)
    }) else {
        return node_error(StatusCode::NOT_FOUND, "Workspace not found");
    };
    let workspace = plan.steps[index]
        .workspace
        .clone()
        .expect("position checked");
    let repo_root = repo_root_for(&state, org, &workspace).await;
    let inspection = inspect_workspace_diff(&workspace, repo_root.as_deref()).await;

    let mut updated = workspace.clone();
    updated.changed_files = inspection.changed_files.clone();
    updated.diff_preview = Some(inspection.diff.clone());
    updated.status = inspection.status.clone();
    updated.updated_at = Utc::now();
    plan.steps[index].workspace = Some(updated.clone());
    if let Err(error) = persist_plan_tx(&mut tx, org, &plan).await {
        return ApiError::internal(error).into_response();
    }
    if let Err(error) = tx.commit().await {
        return ApiError::internal(error).into_response();
    }

    let mut body = json!({
        "workspace": updated,
        "changedFiles": inspection.changed_files,
        "diff": inspection.diff,
        "status": inspection.status,
    });
    if let Some(error) = inspection.error {
        body["error"] = json!(error);
    }
    Json(body).into_response()
}

#[derive(Debug, Serialize, ToSchema)]
pub struct WorkspaceResponse {
    pub workspace: WorkspaceRecord,
}

#[utoipa::path(
    delete,
    path = "/api/v1/brain/workspaces/{workspace_id}",
    tag = "brain",
    params(("workspace_id" = String, Path, description = "Workspace identifier")),
    responses(
        (status = 200, description = "Workspace cleaned", body = WorkspaceResponse),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Forbidden", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "Workspace not found", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn delete_workspace_handler(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(workspace_id): AxumPath<String>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = require_writer(&context, "runs:manage") {
        return response;
    }
    let org = context.organization.id;
    let workspace_param = workspace_id.trim().chars().take(64).collect::<String>();
    let Some((plan_uuid, _)) = find_workspace_plan(&state, org, &workspace_param).await else {
        return node_error(StatusCode::NOT_FOUND, "Workspace not found");
    };
    let mut tx = match begin_tx(&state).await {
        Ok(tx) => tx,
        Err(response) => return response,
    };
    let loaded = match load_plan_for_update(&mut tx, org, plan_uuid).await {
        Ok(plan) => plan,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let Some(mut plan) = loaded else {
        return node_error(StatusCode::NOT_FOUND, "Workspace not found");
    };
    if let Err(response) = access_or_deny(&state, &context, plan.project_id).await {
        return response;
    }
    let Some(index) = plan.steps.iter().position(|step| {
        step.workspace
            .as_ref()
            .map(|ws| ws.id == workspace_param)
            .unwrap_or(false)
    }) else {
        return node_error(StatusCode::NOT_FOUND, "Workspace not found");
    };
    let mut workspace = plan.steps[index]
        .workspace
        .clone()
        .expect("position checked");
    let branch_name = workspace.branch_name.clone();

    if workspace.mode.as_deref() == Some("git_worktree") {
        if let (Some(path_str), Some(root)) = (
            workspace.worktree_path.clone(),
            repo_root_for(&state, org, &workspace).await,
        ) {
            if let Some(confined) = crate::workspace::confined_worktree(&root, &path_str) {
                let _ = crate::workspace::git_output(
                    &root,
                    &[
                        "worktree",
                        "remove",
                        "--force",
                        &confined.display().to_string(),
                    ],
                    8,
                )
                .await;
                let _ =
                    crate::workspace::git_output(&root, &["branch", "-D", &branch_name], 8).await;
                if confined.exists() {
                    let _ = tokio::fs::remove_dir_all(&confined).await;
                }
            }
        }
    }
    workspace.status = "cleaned".to_string();
    workspace.updated_at = Utc::now();
    plan.steps[index].workspace = Some(workspace.clone());
    if let Err(error) = persist_plan_tx(&mut tx, org, &plan).await {
        return ApiError::internal(error).into_response();
    }
    if let Err(error) = tx.commit().await {
        return ApiError::internal(error).into_response();
    }
    audit(
        &state,
        &context,
        "workspace:cleanup",
        "workspace",
        Some(workspace.id.clone()),
        format!(
            "Cleaned isolated workspace {} (branch={})",
            workspace.id, branch_name
        ),
    )
    .await;
    Json(WorkspaceResponse { workspace }).into_response()
}

// ---------------------------------------------------------------------------
// Artifacts
// ---------------------------------------------------------------------------

const VALID_ARTIFACT_KINDS: &[&str] = &[
    "handoff",
    "finding",
    "architecture_decision",
    "code_change",
    "evidence",
    "review_comment",
    "dependency_update",
    "completion_report",
];

#[derive(Debug, Deserialize, ToSchema)]
pub struct CreateArtifactPayload {
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub summary: Option<String>,
    #[serde(rename = "verticalId", default)]
    pub vertical_id: Option<String>,
    #[serde(rename = "stepId", default)]
    pub step_id: Option<String>,
    #[serde(rename = "agentId", default)]
    pub agent_id: Option<String>,
    #[serde(rename = "filePaths", default)]
    pub file_paths: Option<Value>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct CreateArtifactResponse {
    pub plan: PlanRecord,
    pub artifact: Value,
}

#[utoipa::path(
    post,
    path = "/api/v1/brain/plans/{plan_id}/artifacts",
    tag = "brain",
    params(("plan_id" = String, Path, description = "Plan identifier")),
    request_body = CreateArtifactPayload,
    responses(
        (status = 201, description = "Artifact recorded", body = CreateArtifactResponse),
        (status = 400, description = "Validation error", body = crate::api::auth::NodeErrorBody),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Forbidden", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "Plan not found", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn create_plan_artifact(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(plan_id): AxumPath<String>,
    Json(body): Json<CreateArtifactPayload>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = require_writer(&context, "tasks:write") {
        return response;
    }
    let Some(plan_uuid) = parse_path_uuid(&plan_id) else {
        return node_error(StatusCode::NOT_FOUND, "Orchestration plan not found");
    };
    let org = context.organization.id;
    let mut tx = match begin_tx(&state).await {
        Ok(tx) => tx,
        Err(response) => return response,
    };
    let loaded = match load_plan_for_update(&mut tx, org, plan_uuid).await {
        Ok(plan) => plan,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let Some(mut plan) = loaded else {
        return node_error(StatusCode::NOT_FOUND, "Orchestration plan not found");
    };
    if let Err(response) = access_or_deny(&state, &context, plan.project_id).await {
        return response;
    }
    let title = s(&body.title, 180);
    let summary = redact_secrets(&s(&body.summary, 1500));
    let kind = so(&body.kind, 64)
        .filter(|value| VALID_ARTIFACT_KINDS.contains(&value.as_str()))
        .unwrap_or_else(|| "handoff".to_string());
    let vertical_id = so(&body.vertical_id, 64)
        .or_else(|| plan.involved_vertical_ids.first().cloned())
        .unwrap_or_else(|| "v01-architecture".to_string());
    if title.chars().count() < 3 || summary.chars().count() < 3 {
        return node_error(
            StatusCode::BAD_REQUEST,
            "Artifact title and summary are required (>=3 chars)",
        );
    }
    let now = Utc::now();
    let mut artifact = json!({
        "id": short_id("art"),
        "planId": plan.id.to_string(),
        "verticalId": vertical_id,
        "kind": kind,
        "title": title,
        "summary": summary,
        "filePaths": str_arr_port(body.file_paths.as_ref(), 30, 260),
        "createdBy": context.user.email.clone(),
        "createdAt": now,
    });
    if let Some(step_id) = so(&body.step_id, 64) {
        artifact["stepId"] = json!(step_id);
    }
    if let Some(agent_id) = so(&body.agent_id, 64) {
        artifact["agentId"] = json!(agent_id);
    }
    plan.artifacts.insert(0, artifact.clone());
    plan.updated_at = now;
    if let Err(error) = persist_plan_tx(&mut tx, org, &plan).await {
        return ApiError::internal(error).into_response();
    }
    if let Err(error) = tx.commit().await {
        return ApiError::internal(error).into_response();
    }
    audit(
        &state,
        &context,
        "brain:artifact_create",
        "collaboration_artifact",
        Some(
            artifact
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
        ),
        format!(
            "Recorded {} artifact \"{}\" on plan {}",
            artifact.get("kind").and_then(Value::as_str).unwrap_or(""),
            artifact.get("title").and_then(Value::as_str).unwrap_or(""),
            plan.id
        ),
    )
    .await;
    (
        StatusCode::CREATED,
        Json(CreateArtifactResponse { plan, artifact }),
    )
        .into_response()
}

// ---------------------------------------------------------------------------
// Automated review (pure report builder) + review/decide routes
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct InspectedWorkspace {
    pub step_id: String,
    pub branch_name: String,
    pub changed_files: Vec<String>,
    pub diff: String,
}

/// Secret-token scan matching Node's review regex families.
pub fn contains_secret_pattern(line: &str) -> bool {
    fn run_after(line: &str, marker: &str, min: usize, allowed: fn(char) -> bool) -> bool {
        let mut from = 0;
        while let Some(pos) = line[from..].find(marker) {
            let start = from + pos + marker.len();
            let run = line[start..].chars().take_while(|ch| allowed(*ch)).count();
            if run >= min {
                return true;
            }
            from = from + pos + marker.len();
        }
        false
    }
    run_after(line, "ghp_", 20, |ch| ch.is_ascii_alphanumeric())
        || run_after(line, "sk-", 20, |ch| ch.is_ascii_alphanumeric())
        || run_after(line, "AKIA", 16, |ch| {
            ch.is_ascii_uppercase() || ch.is_ascii_digit()
        })
}

/// Unsafe-pattern scan matching Node's `eval(`/`dangerouslySetInnerHTML` check.
pub fn contains_unsafe_pattern(line: &str) -> bool {
    if line.contains("dangerouslySetInnerHTML") {
        return true;
    }
    let mut from = 0;
    while let Some(pos) = line[from..].find("eval") {
        let at = from + pos;
        let before_ok = at == 0
            || !line[..at]
                .chars()
                .next_back()
                .map(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '$')
                .unwrap_or(false);
        if before_ok {
            let after = &line[at + 4..];
            let skipped = after.chars().take_while(|ch| ch.is_whitespace()).count();
            if after[skipped..].starts_with('(') {
                return true;
            }
        }
        from = at + 4;
    }
    false
}

/// Port of `runAutomatedPlanReview` over already-inspected workspaces.
pub fn run_automated_review(
    plan_id: &str,
    project_id: Option<&str>,
    inspected: &[InspectedWorkspace],
    total_evidence: usize,
    high_security_findings: usize,
    now: DateTime<Utc>,
) -> Value {
    let mut file_order: Vec<String> = Vec::new();
    let mut touchers: HashMap<String, Vec<String>> = HashMap::new();
    let mut checked_files: Vec<String> = Vec::new();
    let mut findings: Vec<Value> = Vec::new();

    for ws in inspected {
        for file in &ws.changed_files {
            if !checked_files.contains(file) {
                checked_files.push(file.clone());
            }
            if !touchers.contains_key(file) {
                file_order.push(file.clone());
            }
            touchers
                .entry(file.clone())
                .or_default()
                .push(format!("{} ({})", ws.step_id, ws.branch_name));
        }
        for line in ws.diff.lines() {
            if !line.starts_with('+') || line.starts_with("+++") {
                continue;
            }
            if contains_secret_pattern(line) {
                findings.push(json!({
                    "id": finding_id(),
                    "severity": "error",
                    "category": "security",
                    "summary": format!("Potential secret/token added in workspace {} (redacted).", ws.branch_name),
                }));
            }
            if contains_unsafe_pattern(line) {
                findings.push(json!({
                    "id": finding_id(),
                    "severity": "error",
                    "category": "security",
                    "summary": format!("Unsafe execution/XSS pattern detected in diff for {}.", ws.branch_name),
                }));
            }
        }
    }

    let mut conflicts: Vec<String> = Vec::new();
    for file in &file_order {
        let list = &touchers[file];
        if list.len() > 1 {
            let msg = format!(
                "Concurrent edit conflict on \"{file}\" touched by: {}",
                list.join(" & ")
            );
            conflicts.push(msg.clone());
            findings.push(json!({
                "id": finding_id(),
                "severity": "error",
                "category": "conflict",
                "filePath": file,
                "summary": msg,
            }));
        }
    }

    let source_exts = [".ts", ".tsx", ".js", ".jsx", ".py", ".rs"];
    let changed_sources = checked_files
        .iter()
        .filter(|f| {
            source_exts.iter().any(|ext| f.ends_with(ext))
                && !f.contains(".test.")
                && !f.contains(".spec.")
        })
        .count();
    let changed_tests = checked_files
        .iter()
        .filter(|f| f.contains(".test.") || f.contains(".spec."))
        .count();
    if changed_sources > 0 && changed_tests == 0 {
        findings.push(json!({
            "id": finding_id(),
            "severity": "warning",
            "category": "testing",
            "summary": format!("{changed_sources} source file(s) modified with no test file changes detected."),
        }));
    }

    if total_evidence == 0 {
        findings.push(json!({
            "id": finding_id(),
            "severity": "warning",
            "category": "testing",
            "summary": "No verifiable execution evidence attached yet (attach test run, CI workflow, commit, or PR before final delivery).",
        }));
    } else {
        findings.push(json!({
            "id": finding_id(),
            "severity": "info",
            "category": "testing",
            "summary": format!("{total_evidence} verifiable evidence reference(s) recorded across plan and steps."),
        }));
    }

    if high_security_findings > 0 {
        findings.push(json!({
            "id": finding_id(),
            "severity": "warning",
            "category": "architecture",
            "summary": format!("The last security scan reports {high_security_findings} high-severity static security finding(s) in indexed repo."),
        }));
    }

    let has_blocking = findings
        .iter()
        .any(|f| f.get("severity").and_then(Value::as_str) == Some("error"));
    let mut report = json!({
        "id": short_id("rev"),
        "planId": plan_id,
        "reviewerVerticalIds": ["v09-code-review", "v04-security", "v07-qa"],
        "checkedFiles": checked_files,
        "conflicts": conflicts,
        "findings": findings,
        "status": if has_blocking { "changes_requested" } else { "verified_ready_for_human" },
        "selfApprovalBlocked": true,
        "createdAt": now,
    });
    if let Some(project) = project_id {
        report["projectId"] = json!(project);
    }
    report
}

#[derive(Debug, Serialize, ToSchema)]
pub struct PlanReviewsResponse {
    pub reviews: Vec<Value>,
}

#[utoipa::path(
    get,
    path = "/api/v1/brain/plans/{plan_id}/reviews",
    tag = "brain",
    params(("plan_id" = String, Path, description = "Plan identifier")),
    responses(
        (status = 200, description = "Plan reviews", body = PlanReviewsResponse),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Forbidden", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "Plan not found", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn list_plan_reviews(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(plan_id): AxumPath<String>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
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
    if let Err(response) = access_or_deny(&state, &context, plan.project_id).await {
        return response;
    }
    Json(PlanReviewsResponse {
        reviews: plan.reviews,
    })
    .into_response()
}

#[derive(Debug, Serialize, ToSchema)]
pub struct RunReviewResponse {
    pub plan: PlanRecord,
    pub review: Value,
}

#[utoipa::path(
    post,
    path = "/api/v1/brain/plans/{plan_id}/review",
    tag = "brain",
    params(("plan_id" = String, Path, description = "Plan identifier")),
    responses(
        (status = 201, description = "Review run", body = RunReviewResponse),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Forbidden", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "Plan not found", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn run_plan_review_handler(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(plan_id): AxumPath<String>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = require_writer(&context, "tasks:write") {
        return response;
    }
    let Some(plan_uuid) = parse_path_uuid(&plan_id) else {
        return node_error(StatusCode::NOT_FOUND, "Orchestration plan not found");
    };
    let org = context.organization.id;
    let mut tx = match begin_tx(&state).await {
        Ok(tx) => tx,
        Err(response) => return response,
    };
    let loaded = match load_plan_for_update(&mut tx, org, plan_uuid).await {
        Ok(plan) => plan,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let Some(mut plan) = loaded else {
        return node_error(StatusCode::NOT_FOUND, "Orchestration plan not found");
    };
    if let Err(response) = access_or_deny(&state, &context, plan.project_id).await {
        return response;
    }

    let ts = Utc::now();
    let mut inspected: Vec<InspectedWorkspace> = Vec::new();
    let mut root_cache: HashMap<String, Option<PathBuf>> = HashMap::new();
    // Steps of one agent share its copy: the copy is reviewed once, not as a conflict with itself.
    let mut reviewed_copies: Vec<String> = Vec::new();
    for step in plan.steps.iter_mut() {
        let Some(ws) = step.workspace.clone() else {
            continue;
        };
        let cache_key = ws.repository_id.clone().unwrap_or_default();
        if !root_cache.contains_key(&cache_key) {
            let root = repo_root_for(&state, org, &ws).await;
            root_cache.insert(cache_key.clone(), root);
        }
        let root = root_cache.get(&cache_key).cloned().flatten();
        let inspection = inspect_workspace_diff(&ws, root.as_deref()).await;
        let mut updated = ws.clone();
        updated.changed_files = inspection.changed_files.clone();
        if !inspection.diff.is_empty() {
            updated.diff_preview = Some(inspection.diff.clone());
        }
        updated.status = inspection.status.clone();
        updated.updated_at = ts;
        step.workspace = Some(updated);
        if let Some(path) = ws
            .worktree_path
            .as_ref()
            .filter(|_| ws.mode.as_deref() == Some("agent_copy"))
        {
            if reviewed_copies.contains(path) {
                continue;
            }
            reviewed_copies.push(path.clone());
        }
        inspected.push(InspectedWorkspace {
            step_id: ws.step_id.clone(),
            branch_name: ws.branch_name.clone(),
            changed_files: inspection.changed_files,
            diff: inspection.diff,
        });
    }

    let total_evidence = plan.evidence.len()
        + plan
            .steps
            .iter()
            .map(|step| step.evidence.len())
            .sum::<usize>();
    let project_string = plan.project_id.map(|p| p.to_string());
    let report = run_automated_review(
        &plan.id.to_string(),
        project_string.as_deref(),
        &inspected,
        total_evidence,
        0,
        ts,
    );
    let report_id = report
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let report_status = report
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let checked_files: Vec<String> = report
        .get("checkedFiles")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let conflicts_len = report
        .get("conflicts")
        .and_then(Value::as_array)
        .map(Vec::len)
        .unwrap_or(0);
    let findings_len = report
        .get("findings")
        .and_then(Value::as_array)
        .map(Vec::len)
        .unwrap_or(0);

    plan.reviews.insert(0, report.clone());
    plan.review_report_id = Some(report_id.clone());
    plan.stage = "review".to_string();
    if report_status == "verified_ready_for_human"
        && plan.delivery_state != "approved"
        && plan.delivery_state != "delivered"
    {
        plan.delivery_state = "verified".to_string();
    }
    plan.updated_at = ts;
    plan.artifacts.insert(
        0,
        json!({
            "id": short_id("art"),
            "planId": plan.id.to_string(),
            "verticalId": "v09-code-review",
            "kind": "review_comment",
            "title": format!("Automated Review Report ({report_status})"),
            "summary": format!(
                "Checked {} file(s), {} conflict(s), {} finding(s). Self-approval strictly blocked.",
                checked_files.len(), conflicts_len, findings_len
            ),
            "filePaths": checked_files.iter().take(12).cloned().collect::<Vec<_>>(),
            "createdBy": "Review Engine (V09/V04/V07)",
            "createdAt": ts,
        }),
    );

    if let Err(error) = persist_plan_tx(&mut tx, org, &plan).await {
        return ApiError::internal(error).into_response();
    }
    if let Err(error) = tx.commit().await {
        return ApiError::internal(error).into_response();
    }
    audit(
        &state,
        &context,
        "brain:review_run",
        "review_report",
        Some(report_id.clone()),
        format!(
            "Ran automated review on plan {}: status={}, conflicts={}, findings={}",
            plan.id, report_status, conflicts_len, findings_len
        ),
    )
    .await;
    (
        StatusCode::CREATED,
        Json(RunReviewResponse {
            plan,
            review: report,
        }),
    )
        .into_response()
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct DecideReviewPayload {
    #[serde(default)]
    pub decision: Option<String>,
    #[serde(default)]
    pub note: Option<String>,
    #[serde(rename = "githubHead", default)]
    pub github_head: Option<Value>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct DecideReviewResponse {
    pub review: Value,
    pub plan: PlanRecord,
}

fn sha_is_valid(sha: &str) -> bool {
    (40..=64).contains(&sha.len())
        && sha
            .chars()
            .all(|ch| ch.is_ascii_hexdigit() && !ch.is_ascii_uppercase())
}

async fn find_review_plan(
    state: &AppState,
    organization_id: Uuid,
    review_id: &str,
) -> Option<(Uuid, usize)> {
    let rows = sqlx::query_as::<_, PlanListRow>(
        "SELECT id, organization_id, session_id, project_id, title, objective, mode, stage, \
         risk_level, delivery_state, paused, involved_vertical_ids, security_gate, steps, \
         evidence, review_comments, created_by, created_at, updated_at, completed_at \
         FROM brain_plans WHERE organization_id = $1 ORDER BY created_at DESC",
    )
    .bind(organization_id)
    .fetch_all(&state.db)
    .await
    .ok()?;
    for row in rows {
        let plan: PlanRecord = row.into();
        if let Some(position) = plan
            .reviews
            .iter()
            .position(|review| review.get("id").and_then(Value::as_str) == Some(review_id))
        {
            return Some((plan.id, position));
        }
    }
    None
}

#[utoipa::path(
    post,
    path = "/api/v1/brain/reviews/{review_id}/decide",
    tag = "brain",
    params(("review_id" = String, Path, description = "Review report identifier")),
    request_body = DecideReviewPayload,
    responses(
        (status = 200, description = "Review decided", body = DecideReviewResponse),
        (status = 400, description = "Validation error", body = crate::api::auth::NodeErrorBody),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Forbidden", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "Review report not found", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn decide_review_handler(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(review_id): AxumPath<String>,
    Json(body): Json<DecideReviewPayload>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = require_writer(&context, "approvals:decide") {
        return response;
    }
    let org = context.organization.id;
    let wanted = review_id.trim().chars().take(80).collect::<String>();
    let Some((plan_uuid, _)) = find_review_plan(&state, org, &wanted).await else {
        return node_error(StatusCode::NOT_FOUND, "Review report not found");
    };
    let mut tx = match begin_tx(&state).await {
        Ok(tx) => tx,
        Err(response) => return response,
    };
    let loaded = match load_plan_for_update(&mut tx, org, plan_uuid).await {
        Ok(plan) => plan,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let Some(mut plan) = loaded else {
        return node_error(StatusCode::NOT_FOUND, "Review report not found");
    };
    if let Err(response) = access_or_deny(&state, &context, plan.project_id).await {
        return response;
    }
    let Some(position) = plan
        .reviews
        .iter()
        .position(|review| review.get("id").and_then(Value::as_str) == Some(wanted.as_str()))
    else {
        return node_error(StatusCode::NOT_FOUND, "Review report not found");
    };
    let mut report = plan.reviews[position].clone();

    let decision_raw = body.decision.as_deref().unwrap_or("");
    let decision = match decision_raw {
        "approve" => "human_approved",
        "reject" => "rejected",
        _ => {
            return node_error(
                StatusCode::BAD_REQUEST,
                "Decision must be \"approve\" or \"reject\"",
            );
        }
    };
    let conflicts_len = report
        .get("conflicts")
        .and_then(Value::as_array)
        .map(Vec::len)
        .unwrap_or(0);
    if decision == "human_approved" && conflicts_len > 0 {
        return node_error(
            StatusCode::BAD_REQUEST,
            "Cannot approve review while unresolved multi-agent file conflicts exist",
        );
    }

    let mut approved_head: Option<Value> = None;
    if decision == "human_approved" {
        if let Some(candidate) = &body.github_head {
            let repository_id = str_port(candidate.get("repositoryId"), 80);
            let branch = str_port(candidate.get("branch"), 120);
            let sha = str_port(candidate.get("sha"), 64).to_lowercase();
            let report_project = report
                .get("projectId")
                .and_then(Value::as_str)
                .and_then(|raw| raw.parse::<Uuid>().ok());
            let repository_ok = match repository_id.parse::<Uuid>() {
                Ok(repo_uuid) => {
                    let row: Option<(String, Option<Uuid>)> = sqlx::query_as(
                        "SELECT provider, project_id FROM repositories \
                         WHERE organization_id = $1 AND id = $2",
                    )
                    .bind(org)
                    .bind(repo_uuid)
                    .fetch_optional(&mut *tx)
                    .await
                    .unwrap_or(None);
                    match row {
                        Some((provider, repo_project)) => {
                            provider == "github" && repo_project == report_project
                        }
                        None => false,
                    }
                }
                Err(_) => false,
            };
            if !repository_ok || branch.is_empty() || !sha_is_valid(&sha) {
                return node_error(
                    StatusCode::BAD_REQUEST,
                    "Select the repository and enter the reviewed branch and commit SHA.",
                );
            }
            approved_head = Some(json!({
                "repositoryId": repository_id,
                "branch": branch,
                "sha": sha,
            }));
        }
    }

    let ts = Utc::now();
    if let Some(object) = report.as_object_mut() {
        match &approved_head {
            Some(head) => {
                object.insert("approvedGitHubHead".to_string(), head.clone());
            }
            None => {
                object.remove("approvedGitHubHead");
            }
        }
        object.insert("status".to_string(), json!(decision));
        object.insert("decidedBy".to_string(), json!(context.user.email));
        object.insert("decidedAt".to_string(), json!(ts));
        match so(&body.note, 400) {
            Some(note_text) => {
                object.insert("decisionNote".to_string(), json!(note_text));
            }
            None => {
                object.remove("decisionNote");
            }
        }
    }
    plan.reviews[position] = report.clone();
    if decision == "human_approved" {
        plan.delivery_state = "approved".to_string();
    }
    plan.updated_at = ts;
    if let Err(error) = persist_plan_tx(&mut tx, org, &plan).await {
        return ApiError::internal(error).into_response();
    }
    if let Err(error) = tx.commit().await {
        return ApiError::internal(error).into_response();
    }
    audit(
        &state,
        &context,
        "brain:review_decide",
        "review_report",
        Some(wanted.clone()),
        format!(
            "Human reviewer {} marked review {} as {}",
            context.user.email, wanted, decision
        ),
    )
    .await;
    Json(DecideReviewResponse {
        review: report,
        plan,
    })
    .into_response()
}

// ---------------------------------------------------------------------------
// Delivery (gate + optional GitHub PR)
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize, ToSchema)]
pub struct DeliverPlanPayload {
    #[serde(rename = "createPullRequest", default)]
    pub create_pull_request: Option<bool>,
    #[serde(rename = "headBranch", default)]
    pub head_branch: Option<String>,
    #[serde(rename = "repositoryId", default)]
    pub repository_id: Option<String>,
    #[serde(rename = "prTitle", default)]
    pub pr_title: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct DeliverPlanResponse {
    pub plan: PlanRecord,
    #[serde(rename = "prUrl", skip_serializing_if = "Option::is_none")]
    pub pr_url: Option<String>,
}

fn delivering_set() -> &'static Mutex<HashSet<String>> {
    static DELIVERING: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    DELIVERING.get_or_init(|| Mutex::new(HashSet::new()))
}

fn validate_github_slug(full_name: &str) -> Option<(String, String)> {
    let trimmed = full_name.trim();
    let (owner, name) = trimmed.split_once('/')?;
    let name = name.strip_suffix(".git").unwrap_or(name);
    let valid_part = |part: &str| {
        !part.is_empty()
            && part
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '.' | '-'))
    };
    if valid_part(owner) && valid_part(name) && !name.contains('/') {
        Some((owner.to_string(), name.to_string()))
    } else {
        None
    }
}

fn url_encode_segment(value: &str) -> String {
    let mut out = String::new();
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char)
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

fn github_client() -> Option<reqwest::Client> {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .build()
        .ok()
}

async fn fetch_github_branch_sha(
    full_name: &str,
    branch: &str,
    token: Option<&str>,
) -> Option<String> {
    let (owner, name) = validate_github_slug(full_name)?;
    let url = format!(
        "https://api.github.com/repos/{}/{}/branches/{}",
        url_encode_segment(&owner),
        url_encode_segment(&name),
        url_encode_segment(branch)
    );
    let mut request = github_client()?
        .get(&url)
        .header(reqwest::header::ACCEPT, "application/vnd.github+json")
        .header(
            reqwest::header::USER_AGENT,
            "AutCir-DevOps-Command-Center/1.0",
        )
        .header("X-GitHub-Api-Version", "2022-11-28");
    if let Some(token) = token {
        request = request.header(reqwest::header::AUTHORIZATION, format!("Bearer {token}"));
    }
    let response = request.send().await.ok()?;
    if !response.status().is_success() {
        return None;
    }
    let data: Value = response.json().await.ok()?;
    data.get("commit")
        .and_then(|c| c.get("sha"))
        .and_then(Value::as_str)
        .map(str::to_string)
}

struct PrOutcome {
    ok: bool,
    url: Option<String>,
    head_sha: Option<String>,
    error: Option<String>,
}

async fn create_github_pr(
    full_name: &str,
    token: Option<&str>,
    title: &str,
    body: &str,
    head: &str,
    base: &str,
) -> PrOutcome {
    let Some(token) = token else {
        return PrOutcome {
            ok: false,
            url: None,
            head_sha: None,
            error: Some(
                "GitHub token with repo pull-request write scope is required to create a PR"
                    .to_string(),
            ),
        };
    };
    let Some((owner, name)) = validate_github_slug(full_name) else {
        return PrOutcome {
            ok: false,
            url: None,
            head_sha: None,
            error: Some("Invalid owner/repo slug".to_string()),
        };
    };
    let url = format!(
        "https://api.github.com/repos/{}/{}/pulls",
        url_encode_segment(&owner),
        url_encode_segment(&name)
    );
    let Some(client) = github_client() else {
        return PrOutcome {
            ok: false,
            url: None,
            head_sha: None,
            error: Some("GitHub PR creation failed".to_string()),
        };
    };
    let sent = client
        .post(&url)
        .header(reqwest::header::ACCEPT, "application/vnd.github+json")
        .header(
            reqwest::header::USER_AGENT,
            "AutCir-DevOps-Command-Center/1.0",
        )
        .header("X-GitHub-Api-Version", "2022-11-28")
        .header(reqwest::header::AUTHORIZATION, format!("Bearer {token}"))
        .json(&json!({ "title": title, "body": body, "head": head, "base": base }))
        .send()
        .await;
    let response = match sent {
        Ok(response) => response,
        Err(error) => {
            return PrOutcome {
                ok: false,
                url: None,
                head_sha: None,
                error: Some(redact_secrets(&format!(
                    "GitHub PR creation failed: {error}"
                ))),
            };
        }
    };
    if !response.status().is_success() {
        let status = response.status().as_u16();
        return PrOutcome {
            ok: false,
            url: None,
            head_sha: None,
            error: Some(redact_secrets(&format!(
                "GitHub PR creation failed (HTTP {status})"
            ))),
        };
    }
    match response.json::<Value>().await {
        Ok(data) => PrOutcome {
            ok: true,
            url: data
                .get("html_url")
                .and_then(Value::as_str)
                .map(str::to_string),
            head_sha: data
                .get("head")
                .and_then(|h| h.get("sha"))
                .and_then(Value::as_str)
                .map(str::to_string),
            error: None,
        },
        Err(_) => PrOutcome {
            ok: true,
            url: None,
            head_sha: None,
            error: None,
        },
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/brain/plans/{plan_id}/deliver",
    tag = "brain",
    params(("plan_id" = String, Path, description = "Plan identifier")),
    request_body = DeliverPlanPayload,
    responses(
        (status = 200, description = "Plan delivered", body = DeliverPlanResponse),
        (status = 400, description = "Delivery gate blocked", body = crate::api::auth::NodeErrorBody),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Forbidden", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "Plan not found", body = crate::api::auth::NodeErrorBody),
        (status = 409, description = "Delivery conflicted", body = crate::api::auth::NodeErrorBody),
        (status = 502, description = "GitHub PR creation failed", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn deliver_plan_handler(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(plan_id): AxumPath<String>,
    Json(body): Json<DeliverPlanPayload>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = require_writer(&context, "approvals:decide") {
        return response;
    }
    let Some(plan_uuid) = parse_path_uuid(&plan_id) else {
        return node_error(StatusCode::NOT_FOUND, "Orchestration plan not found");
    };
    let org = context.organization.id;
    let plan_key = plan_uuid.to_string();

    let existing = match load_plan(&state, org, plan_uuid).await {
        Ok(plan) => plan,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let Some(existing) = existing else {
        return node_error(StatusCode::NOT_FOUND, "Orchestration plan not found");
    };
    if let Err(response) = access_or_deny(&state, &context, existing.project_id).await {
        return response;
    }
    if delivering_set()
        .lock()
        .map(|set| set.contains(&plan_key))
        .unwrap_or(false)
    {
        return node_error(StatusCode::CONFLICT, "Delivery is already in progress.");
    }
    let create_pr = body.create_pull_request == Some(true);
    if existing.delivery_state == "delivered" && (!create_pr || existing.pr_url.is_some()) {
        return Json(DeliverPlanResponse {
            pr_url: existing.pr_url.clone(),
            plan: existing,
        })
        .into_response();
    }
    if let Ok(mut set) = delivering_set().lock() {
        set.insert(plan_key.clone());
    }
    let response = deliver_inner(&state, &context, plan_uuid, &body, create_pr).await;
    if let Ok(mut set) = delivering_set().lock() {
        set.remove(&plan_key);
    }
    response
}

async fn deliver_inner(
    state: &AppState,
    context: &AuthContext,
    plan_uuid: Uuid,
    body: &DeliverPlanPayload,
    create_pr: bool,
) -> Response {
    let org = context.organization.id;

    // Phase A: gate checks and PR preconditions under the row lock.
    struct PrCapture {
        full_name: String,
        default_branch: String,
        head_branch: String,
        approved_sha: String,
        approved_head: Value,
        latest_review_id: String,
    }
    let capture: Option<PrCapture>;
    let existing_pr_url: Option<String>;
    {
        let mut tx = match begin_tx(state).await {
            Ok(tx) => tx,
            Err(response) => return response,
        };
        let loaded = match load_plan_for_update(&mut tx, org, plan_uuid).await {
            Ok(plan) => plan,
            Err(error) => return ApiError::internal(error).into_response(),
        };
        let Some(plan) = loaded else {
            return node_error(StatusCode::NOT_FOUND, "Orchestration plan not found");
        };
        if let Err(response) = access_or_deny(state, context, plan.project_id).await {
            return response;
        }
        existing_pr_url = plan.pr_url.clone();

        let gate_required = plan
            .security_policy_gate
            .get("required")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let approval_uuid = plan
            .security_policy_gate
            .get("approvalId")
            .and_then(Value::as_str)
            .and_then(|raw| raw.parse::<Uuid>().ok());
        let approval_status: Option<String> = match approval_uuid {
            Some(uuid) => sqlx::query_scalar(
                "SELECT status FROM approvals WHERE organization_id = $1 AND id = $2",
            )
            .bind(org)
            .bind(uuid)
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
        if let Err(reason) =
            can_complete_plan(gate_required, approval_status.as_deref(), evidence_count)
        {
            return node_error(
                StatusCode::BAD_REQUEST,
                format!("Delivery blocked: {reason}"),
            );
        }

        let latest_review = plan.reviews.first().cloned();
        if let Some(review) = &latest_review {
            let conflicts = review
                .get("conflicts")
                .and_then(Value::as_array)
                .map(Vec::len)
                .unwrap_or(0);
            if conflicts > 0 {
                return node_error(
                    StatusCode::BAD_REQUEST,
                    "Delivery blocked: unresolved file conflicts in latest review report",
                );
            }
        }

        capture = if create_pr {
            let review = latest_review.clone();
            if review
                .as_ref()
                .and_then(|r| r.get("status"))
                .and_then(Value::as_str)
                != Some("human_approved")
            {
                return node_error(
                    StatusCode::CONFLICT,
                    "GitHub delivery requires an approved human review.",
                );
            }
            let review = review.expect("status checked");
            let github_repos: Vec<(Uuid, String, String)> = sqlx::query_as(
                "SELECT id, full_name, default_branch FROM repositories \
                 WHERE organization_id = $1 AND project_id = $2 AND provider = 'github'",
            )
            .bind(org)
            .bind(plan.project_id)
            .fetch_all(&mut *tx)
            .await
            .unwrap_or_default();
            let requested_id = so(&body.repository_id, 80);
            let gh_repo = match &requested_id {
                Some(wanted) => github_repos
                    .iter()
                    .find(|(id, _, _)| id.to_string() == *wanted)
                    .cloned(),
                None => {
                    if github_repos.len() == 1 {
                        github_repos.first().cloned()
                    } else {
                        None
                    }
                }
            };
            if gh_repo.is_none() && (requested_id.is_some() || github_repos.len() > 1) {
                return node_error(
                    StatusCode::BAD_REQUEST,
                    "Select the GitHub repository for PR delivery.",
                );
            }
            let head_branch = so(&body.head_branch, 120);
            let Some((gh_id, gh_full_name, gh_default_branch)) = gh_repo else {
                return node_error(
                    StatusCode::BAD_REQUEST,
                    "Select the GitHub repository and head branch before PR delivery.",
                );
            };
            let Some(head_branch) = head_branch else {
                return node_error(
                    StatusCode::BAD_REQUEST,
                    "Select the GitHub repository and head branch before PR delivery.",
                );
            };
            let approved = review.get("approvedGitHubHead").cloned();
            let approved_ok = approved.as_ref().is_some_and(|head| {
                head.get("repositoryId").and_then(Value::as_str) == Some(gh_id.to_string().as_str())
                    && head.get("branch").and_then(Value::as_str) == Some(head_branch.as_str())
            });
            if !approved_ok {
                return node_error(
                    StatusCode::CONFLICT,
                    "Approve this repository, branch and commit in Review before delivery.",
                );
            }
            let approved = approved.expect("checked");
            Some(PrCapture {
                approved_sha: approved
                    .get("sha")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                full_name: gh_full_name,
                default_branch: gh_default_branch,
                head_branch,
                approved_head: approved,
                latest_review_id: review
                    .get("id")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
            })
        } else {
            None
        };
        if let Err(error) = tx.commit().await {
            return ApiError::internal(error).into_response();
        }
    }

    let mut pr_url = existing_pr_url;
    if let Some(cap) = &capture {
        let token = crate::repositories::github_token();
        let remote_sha =
            fetch_github_branch_sha(&cap.full_name, &cap.head_branch, token.as_deref()).await;
        if remote_sha.as_deref() != Some(cap.approved_sha.as_str()) {
            return node_error(
                StatusCode::CONFLICT,
                "GitHub branch does not match the reviewed commit. Review it again before delivery.",
            );
        }
        // Re-verify the review did not change while checking GitHub.
        let current = match load_plan(state, org, plan_uuid).await {
            Ok(plan) => plan,
            Err(error) => return ApiError::internal(error).into_response(),
        };
        if let Some(plan_now) = &current {
            let latest_now = plan_now.reviews.first();
            let unchanged = latest_now.is_some_and(|review| {
                review.get("id").and_then(Value::as_str) == Some(cap.latest_review_id.as_str())
                    && review.get("status").and_then(Value::as_str) == Some("human_approved")
                    && review.get("approvedGitHubHead") == Some(&cap.approved_head)
            });
            if !unchanged {
                return node_error(
                    StatusCode::CONFLICT,
                    "The review changed while checking the GitHub branch.",
                );
            }
        }
        let plan_title = current
            .as_ref()
            .map(|p| p.title.clone())
            .unwrap_or_default();
        let title = so(&body.pr_title, 180).unwrap_or_else(|| format!("[Kepler] {plan_title}"));
        let pr_body = format!(
            "Plan {}. Reviewed commit: {}. Approved by: {}.",
            plan_uuid, cap.approved_sha, context.user.email
        );
        let outcome = create_github_pr(
            &cap.full_name,
            token.as_deref(),
            &title,
            &pr_body,
            &cap.head_branch,
            &cap.default_branch,
        )
        .await;
        if !outcome.ok
            || outcome.url.is_none()
            || outcome.head_sha.as_deref() != Some(cap.approved_sha.as_str())
        {
            let mut payload = json!({
                "error": outcome.error.unwrap_or_else(|| {
                    "GitHub did not confirm the reviewed commit. Check the pull request on GitHub."
                        .to_string()
                }),
            });
            if let Some(url) = outcome.url {
                payload["prUrl"] = json!(url);
            }
            return (StatusCode::BAD_GATEWAY, Json(payload)).into_response();
        }
        pr_url = outcome.url;
    }

    // Phase C: apply the delivery under the row lock.
    let mut tx = match begin_tx(state).await {
        Ok(tx) => tx,
        Err(response) => return response,
    };
    let loaded = match load_plan_for_update(&mut tx, org, plan_uuid).await {
        Ok(plan) => plan,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let Some(mut plan) = loaded else {
        return node_error(StatusCode::NOT_FOUND, "Orchestration plan not found");
    };
    if let Some(cap) = &capture {
        let latest_now = plan.reviews.first();
        let unchanged = latest_now.is_some_and(|review| {
            review.get("id").and_then(Value::as_str) == Some(cap.latest_review_id.as_str())
                && review.get("status").and_then(Value::as_str) == Some("human_approved")
                && review.get("approvedGitHubHead") == Some(&cap.approved_head)
        });
        if !unchanged {
            return node_error(
                StatusCode::CONFLICT,
                "The review changed while checking the GitHub branch.",
            );
        }
    }
    let ts = Utc::now();
    plan.stage = "completion".to_string();
    plan.delivery_state = "delivered".to_string();
    if plan.completed_at.is_none() {
        plan.completed_at = Some(ts);
    }
    plan.pr_url = pr_url.clone();
    plan.updated_at = ts;
    let evidence_len = plan.evidence.len();
    if let Err(error) = persist_plan_tx(&mut tx, org, &plan).await {
        return ApiError::internal(error).into_response();
    }
    if let Err(error) = tx.commit().await {
        return ApiError::internal(error).into_response();
    }
    audit(
        state,
        context,
        "brain:plan_deliver",
        "orchestration_plan",
        Some(plan.id.to_string()),
        format!(
            "Delivered plan {} (evidence={}{})",
            plan.id,
            evidence_len,
            pr_url
                .as_ref()
                .map(|url| format!(", pr={url}"))
                .unwrap_or_default()
        ),
    )
    .await;
    Json(DeliverPlanResponse { plan, pr_url }).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_step(id: &str, vertical_id: &str, status: &str, deps: &[&str]) -> StepRecord {
        StepRecord {
            id: id.to_string(),
            order: 0,
            title: format!("step {id}"),
            vertical_id: vertical_id.to_string(),
            kind: None,
            level: None,
            lane: None,
            depends_on_step_ids: deps.iter().map(|d| d.to_string()).collect(),
            assigned_agent_id: None,
            priority: None,
            risk_level: None,
            execution_mode: None,
            status: status.to_string(),
            approval_id: None,
            workspace_id: None,
            workspace: None,
            started_at: None,
            next_retry_at: None,
            task_id: None,
            run_id: None,
            context_package: None,
            route: None,
            retry_count: 0,
            max_retries: Some(2),
            output_summary: None,
            completed_at: None,
            evidence: Vec::new(),
        }
    }

    fn test_plan(steps: Vec<StepRecord>) -> PlanRecord {
        let now = Utc::now();
        PlanRecord {
            id: Uuid::new_v4(),
            session_id: Uuid::new_v4(),
            project_id: None,
            title: "plan".to_string(),
            objective: "objective".to_string(),
            mode: "system2_coordinated".to_string(),
            stage: "planning".to_string(),
            risk_level: "low".to_string(),
            delivery_state: "in_progress".to_string(),
            paused: false,
            involved_vertical_ids: vec!["v02-backend".to_string()],
            security_policy_gate: json!({}),
            steps,
            evidence: Vec::new(),
            review_comments: Vec::new(),
            artifacts: Vec::new(),
            reviews: Vec::new(),
            review_report_id: None,
            pr_url: None,
            estimated_cost_usd: 0.0,
            actual_cost_usd: 0.0,
            created_by: None,
            created_at: now,
            updated_at: now,
            completed_at: None,
        }
    }

    #[test]
    fn scheduler_promotes_and_caps_by_capacity() {
        let mut steps = vec![
            test_step("s1", "v02-backend", "completed", &[]),
            test_step("s2", "v03-frontend", "pending", &["s1"]),
            test_step("s3", "v07-qa", "ready", &[]),
            test_step("s4", "v11-documentation", "ready", &[]),
        ];
        let selection = select_ready_steps(&mut steps, false, None, 2, 3, |_step, _claimed| {
            AgentAssignment::Unavailable
        });
        assert_eq!(selection.capacity_remaining, 1);
        assert_eq!(selection.eligible.len(), 1);
        assert_eq!(steps[1].status, "ready");
        assert_eq!(selection.skipped.len(), 2);
        assert!(selection
            .skipped
            .iter()
            .all(|s| s.reason == "Concurrency limit reached (maxConcurrentAgents=3)"));
    }

    #[test]
    fn scheduler_paused_and_budget_short_circuits() {
        let mut steps = vec![test_step("s1", "v02-backend", "ready", &[])];
        let paused = select_ready_steps(&mut steps, true, None, 0, 3, |_step, _claimed| {
            AgentAssignment::Unavailable
        });
        assert!(paused.eligible.is_empty());
        assert_eq!(paused.skipped[0].step_id, "*");
        assert_eq!(
            paused.skipped[0].reason,
            "Plan execution is paused by operator"
        );

        let budgeted = select_ready_steps(
            &mut steps,
            false,
            Some("Organization Budget".to_string()),
            0,
            3,
            |_step, _claimed| AgentAssignment::Unavailable,
        );
        assert!(budgeted.eligible.is_empty());
        assert_eq!(budgeted.capacity_remaining, 0);
        assert_eq!(
            budgeted.skipped[0].reason,
            "Budget \"Organization Budget\" exceeded"
        );
    }

    #[test]
    fn scheduler_agent_budget_exhaustion_skips_one_step() {
        let mut steps = vec![
            test_step("s1", "v02-backend", "ready", &[]),
            test_step("s2", "v03-frontend", "ready", &[]),
        ];
        let selection = select_ready_steps(&mut steps, false, None, 0, 3, |step, _claimed| {
            if step.id == "s1" {
                AgentAssignment::BudgetExhausted {
                    agent_name: "Backend Bot".to_string(),
                }
            } else {
                AgentAssignment::Unavailable
            }
        });
        assert_eq!(selection.eligible.len(), 1);
        assert_eq!(selection.eligible[0].index, 1);
        assert_eq!(
            selection.skipped[0].reason,
            "Agent Backend Bot budget exhausted"
        );
    }

    #[test]
    fn lifecycle_transition_table() {
        let now = Utc::now();
        let mut plan = test_plan(vec![
            test_step("s1", "v02-backend", "ready", &[]),
            test_step("s2", "v07-qa", "completed", &[]),
            test_step("s3", "v03-frontend", "running", &[]),
        ]);
        apply_pause(&mut plan, now);
        assert!(plan.paused);
        apply_resume(&mut plan, now);
        assert!(!plan.paused);
        apply_cancel(&mut plan, now);
        assert!(!plan.paused);
        assert_eq!(plan.stage, "blocked");
        let statuses: Vec<&str> = plan.steps.iter().map(|s| s.status.as_str()).collect();
        assert_eq!(statuses, vec!["cancelled", "completed", "cancelled"]);
    }

    #[test]
    fn retry_backoff_and_limit() {
        let now = Utc::now();
        let first = retry_decision(0, 2, 2000, now).expect("first retry");
        assert_eq!(first.retry_count, 1);
        assert_eq!(first.backoff_ms, 2000);
        assert_eq!(
            first.next_retry_at,
            now + chrono::Duration::milliseconds(2000)
        );
        let second = retry_decision(1, 2, 2000, now).expect("second retry");
        assert_eq!(second.backoff_ms, 4000);
        assert_eq!(
            retry_decision(2, 2, 2000, now).expect_err("limit"),
            "Step exceeded maximum retry limit (2)"
        );
    }

    #[test]
    fn gate_unblock_uses_completed_deps() {
        let mut steps = vec![
            test_step("s1", "v04-security", "awaiting_approval", &[]),
            test_step("s2", "v02-backend", "blocked", &["s1"]),
            test_step("s3", "v07-qa", "blocked", &[]),
        ];
        unblock_gate_steps(&mut steps);
        assert_eq!(steps[0].status, "ready");
        assert_eq!(steps[1].status, "pending");
        assert_eq!(steps[2].status, "ready");
    }

    #[test]
    fn review_conflicts_secret_and_clean_paths() {
        let now = Utc::now();
        let conflicted = vec![
            InspectedWorkspace {
                step_id: "s1".to_string(),
                branch_name: "autcir/p-s1".to_string(),
                changed_files: vec!["src/shared.ts".to_string()],
                diff: format!("+export const token = 'ghp_{}';\n", "12345678901234567890"),
            },
            InspectedWorkspace {
                step_id: "s2".to_string(),
                branch_name: "autcir/p-s2".to_string(),
                changed_files: vec!["src/shared.ts".to_string()],
                diff: String::new(),
            },
        ];
        let report = run_automated_review("plan-1", Some("proj-1"), &conflicted, 0, 0, now);
        assert_eq!(report["status"], "changes_requested");
        assert_eq!(report["conflicts"].as_array().map(Vec::len), Some(1));
        assert!(report["conflicts"][0]
            .as_str()
            .unwrap_or("")
            .contains("Concurrent edit conflict"));
        let categories: Vec<&str> = report["findings"]
            .as_array()
            .expect("findings")
            .iter()
            .filter_map(|f| f.get("category").and_then(Value::as_str))
            .collect();
        assert!(categories.contains(&"security"), "{categories:?}");
        assert!(categories.contains(&"conflict"), "{categories:?}");
        assert_eq!(report["selfApprovalBlocked"], true);

        let clean = run_automated_review("plan-1", None, &[], 2, 0, now);
        assert_eq!(clean["status"], "verified_ready_for_human");
        assert_eq!(clean["conflicts"], json!([]));
        assert!(clean["findings"]
            .as_array()
            .expect("findings")
            .iter()
            .any(|f| f["summary"]
                .as_str()
                .unwrap_or("")
                .contains("2 verifiable evidence")));
    }

    #[test]
    fn secret_and_unsafe_line_scanners() {
        assert!(contains_secret_pattern("+ ghp_12345678901234567890"));
        assert!(!contains_secret_pattern("+ ghp_1234"));
        assert!(contains_secret_pattern("AKIAIOSFODNN7EXAMPLE"));
        assert!(contains_unsafe_pattern("+ eval (userInput)"));
        assert!(!contains_unsafe_pattern("+ retrieve(data)"));
        assert!(contains_unsafe_pattern("dangerouslySetInnerHTML"));
    }

    #[test]
    fn changed_files_parse_porcelain() {
        let raw = " M src/a.ts\n?? src/new.ts\nR  old.ts -> new.ts\n";
        let parsed = parse_changed_files(raw);
        assert_eq!(parsed[0], "src/a.ts");
        assert_eq!(parsed[1], "src/new.ts");
        assert_eq!(parsed[2], "old.ts -> new.ts");
    }

    #[test]
    fn slug_sanitization_matches_node() {
        assert_eq!(sanitize_slug("ABC-Def_123"), "abc-def_123");
        assert_eq!(sanitize_slug(""), "task");
        assert_eq!(sanitize_slug("a/b.c"), "abc");
        assert_eq!(sanitize_slug(&"x".repeat(40)).len(), 32);
    }
}
