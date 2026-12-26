//! Dispatch: turn validated orders into isolated workers, then review them.
//!
//! One order becomes one task, one worktree, one branch and one worker process. The engine is
//! `kepler-swarm-engine`, which owns the waves, the file perimeter, the retries and the report;
//! this module decides which agent runs each order, runs the cold review afterwards, and records
//! the evidence and the verdict. A task reaches `done` only with passing evidence and an OK review.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use kepler_swarm_engine::{
    compiles_rust,
    routing::{thompson_order, ModelRecord},
    AgentLaunch, BuildHost, OutputKind, PlannedTask, SwarmConfig, SwarmEngine, SwarmEvent,
    SwarmPlan, TaskOutcome, TaskReport, WorktreeError, WorktreeManager,
};
use rand::Rng;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use super::calibration;
use super::orders::{changes_rust, Order};
use super::review::{
    parse_verdict, read_only, review_prompt, reviewer_launch, reviewer_name, ReviewVerdict,
};
use crate::agents::AgentRegistration;
use crate::error::ApiError;
use crate::state::AppState;
use crate::store_core::for_agents;
use crate::swarm::attempts;
use crate::swarm::models::{may_complete, CompletionGate};
use crate::swarm::store::RoleModelHistory;
use crate::teams::{member_for_order, reviewer_member, OrderRef, TeamMember};
use crate::tool_outputs::ControlPlaneOutputSink;

/// How long a task attempt holds its lease. A renewal loop is the next step: until it exists, the
/// lease is one hour, longer than the task timeout, so a live worker never loses its own task.
const ATTEMPT_LEASE_SECS: i64 = 3600;

/// The CLI that runs a `model:` line: the segment before the first slash names the runtime, the
/// rest is the model id the CLI receives. Some CLIs want a provider inside the id too, so their
/// order reads `opencode/opencode/<model>`: the first segment is the runtime, the rest is passed
/// to `opencode run -m` unchanged.
pub fn launch_for_model(raw: &str) -> Result<AgentLaunch, String> {
    let raw = raw.trim();
    if is_worker_alias(raw) {
        return worker_chain(&default_worker(
            std::env::var("KEPLER_WORKER_MODEL").ok().as_deref(),
        )?);
    }
    worker_chain(raw)
}

/// `KEPLER_WORKER_MODEL` and `KEPLER_REVIEW_MODEL` may list several models of one runtime, comma separated: when one stays
/// silent, the next one takes the task over.
pub(super) fn worker_chain(configured: &str) -> Result<AgentLaunch, String> {
    let mut entries = configured
        .split(',')
        .map(str::trim)
        .filter(|entry| !entry.is_empty());
    let mut launch = single_launch(entries.next().unwrap_or_default())?;
    for entry in entries {
        let next = single_launch(entry)?;
        if next.runtime != launch.runtime {
            return Err(format!(
                "A list of models has one runtime: \"{entry}\" is not {}.",
                launch.runtime
            ));
        }
        launch.fallbacks.extend(next.model);
    }
    Ok(launch)
}

fn single_launch(raw: &str) -> Result<AgentLaunch, String> {
    let (alias, model) = raw.split_once('/').unwrap_or((raw, ""));
    let model = model.trim();
    if model.is_empty() {
        return Err(format!(
            "The order names \"{raw}\": write `<runtime>/<model>`, for example `opencode/nemotron-3-nano`."
        ));
    }
    let (runtime, binary) = match alias.trim().to_ascii_lowercase().as_str() {
        "opencode" => ("opencode", "opencode"),
        "claude" | "claude_code" | "claude-code" => ("claude_code", "claude"),
        "codex" | "codex-cli" => ("codex", "codex"),
        "gemini" | "gemini_cli" | "gemini-cli" => ("gemini_cli", "gemini"),
        "qwen" | "qwen_code" | "qwen-code" => ("qwen_code", "qwen"),
        "cursor" | "cursor-agent" => ("cursor", "cursor-agent"),
        "aider" => ("aider", "aider"),
        "antigravity" | "agy" => ("antigravity", "antigravity"),
        other => {
            return Err(format!(
                "Unknown runtime \"{other}\" in \"{raw}\": use opencode, claude, codex, gemini, qwen, cursor, aider or antigravity."
            ))
        }
    };
    Ok(AgentLaunch {
        runtime: runtime.to_string(),
        command: binary.to_string(),
        base_args: Vec::new(),
        model: Some(model.to_string()),
        fallbacks: Vec::new(),
        timeout_secs: Some(900),
        env: BTreeMap::new(),
    })
}

/// `auto` leaves the choice to Kepler. `coder` is what earlier planner prompts wrote.
fn is_worker_alias(model: &str) -> bool {
    matches!(model.to_ascii_lowercase().as_str(), "auto" | "coder")
}

/// The `runtime/model` behind `model: auto`, from the setting `KEPLER_WORKER_MODEL`.
fn default_worker(fixed: Option<&str>) -> Result<String, String> {
    fixed
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .ok_or_else(|| "The order leaves the model to Kepler: set KEPLER_WORKER_MODEL.".to_string())
}

pub fn launch_for_order(order: &Order) -> Result<AgentLaunch, String> {
    launch_for_model(&order.model)
}

/// Below this many tasks of a role in the project, the organization's history for that role is
/// trusted instead: a project that has barely tried a role has not learned anything yet.
const ROLE_MIN_PROJECT_TASKS: u64 = 3;

/// The role an order was written for: its vertical, else its kind. It keys the outcome history.
pub fn role_key(order: &Order) -> String {
    order
        .vertical
        .as_deref()
        .map(str::trim)
        .filter(|vertical| !vertical.is_empty())
        .unwrap_or_else(|| order.kind.trim())
        .to_ascii_lowercase()
}

/// First-attempt records for one role. The project's own numbers win once it has enough of them;
/// until then the organization's numbers for the role stand in. Empty means no history at all.
pub fn role_records(history: &[RoleModelHistory]) -> Vec<ModelRecord> {
    let project_total: u64 = history.iter().map(|entry| entry.project_tasks).sum();
    let own = project_total >= ROLE_MIN_PROJECT_TASKS;
    let clamp = |value: u64| value.min(u32::MAX as u64) as u32;
    history
        .iter()
        .filter_map(|entry| {
            let (tasks, passed) = if own {
                (entry.project_tasks, entry.project_passed)
            } else {
                (entry.organization_tasks, entry.organization_passed)
            };
            (tasks > 0).then(|| ModelRecord {
                model: entry.model.clone(),
                passed_first_attempt: clamp(passed),
                other: clamp(tasks.saturating_sub(passed)),
            })
        })
        .collect()
}

/// Orders the configured `KEPLER_WORKER_MODEL` chain with Thompson sampling over the project's
/// first-attempt verify history: Beta(1 + passed, 1 + other) per model, configured order for ties.
/// Models with no history keep the Beta(1, 1) prior and are sampled like the others.
pub fn routed_worker_chain<R: Rng + ?Sized>(
    configured: Option<&str>,
    records: &[ModelRecord],
    rng: &mut R,
) -> Result<AgentLaunch, String> {
    let raw = default_worker(configured)?;
    let mut keyed: Vec<(String, String)> = Vec::new();
    for entry in raw
        .split(',')
        .map(str::trim)
        .filter(|entry| !entry.is_empty())
    {
        let launch = single_launch(entry)?;
        let key = launch_label(&launch);
        if !keyed.iter().any(|(existing, _)| existing == &key) {
            keyed.push((key, entry.to_string()));
        }
    }
    if keyed.is_empty() {
        return worker_chain(&raw);
    }
    let model_records: Vec<ModelRecord> = keyed
        .iter()
        .map(|(key, _)| {
            let (passed, other) = records
                .iter()
                .find(|record| &record.model == key)
                .map(|record| (record.passed_first_attempt, record.other))
                .unwrap_or((0, 0));
            ModelRecord {
                model: key.clone(),
                passed_first_attempt: passed,
                other,
            }
        })
        .collect();
    let order = thompson_order(&model_records, rng);
    let ordered: Vec<String> = order
        .iter()
        .filter_map(|model| {
            keyed
                .iter()
                .find(|(key, _)| key == model)
                .map(|(_, entry)| entry.clone())
        })
        .collect();
    worker_chain(&ordered.join(","))
}

/// Puts `lead` in front of the chain. The configured models stay behind it as fallbacks; a model of
/// another runtime cannot lead, because one launch has one command.
fn led_by(mut launch: AgentLaunch, lead: Option<&str>) -> AgentLaunch {
    let Some(lead) = lead
        .and_then(|raw| single_launch(raw).ok())
        .filter(|lead| lead.runtime == launch.runtime && lead.model.is_some())
    else {
        return launch;
    };
    let configured = launch.model.take().into_iter().chain(launch.fallbacks);
    launch.fallbacks = configured
        .filter(|model| Some(model) != lead.model.as_ref())
        .collect();
    launch.model = lead.model;
    launch
}

/// The most one order of an agent may cost, given to the tool that runs it. Claude Code is the only
/// one that takes a limit; one written by hand in the arguments stays.
fn with_cost_limit(runtime: &str, mut args: Vec<String>, most_usd: f64) -> Vec<String> {
    let flag = "--max-budget-usd";
    if runtime == kepler_agent_adapters::CLAUDE_CODE_RUNTIME
        && most_usd > 0.0
        && !args.iter().any(|arg| arg.starts_with(flag))
    {
        args.extend([flag.to_string(), most_usd.to_string()]);
    }
    args
}

/// The launch of a registered agent: runtime, command, args, env and model come from the pool row,
/// not from the order's `model:` string. That is what makes the registry drive the work.
pub fn launch_for_registration(registration: &AgentRegistration) -> AgentLaunch {
    AgentLaunch {
        runtime: registration.runtime.clone(),
        command: registration.command.clone(),
        base_args: with_cost_limit(
            &registration.runtime,
            registration.args.clone(),
            registration.max_cost_per_run_usd,
        ),
        model: registration.model.clone(),
        fallbacks: Vec::new(),
        timeout_secs: Some(900),
        env: registration.env.clone(),
    }
}

/// The seeded roster names a runtime and no model. Such an agent runs the model Kepler already
/// resolved for the same runtime, instead of whatever the CLI happens to default to.
fn inherit_model(mut launch: AgentLaunch, fallback: Option<&AgentLaunch>) -> AgentLaunch {
    let unset = launch.model.as_deref().is_none_or(|m| m.trim().is_empty());
    if let Some(fallback) = fallback.filter(|f| unset && f.runtime == launch.runtime) {
        launch.model = fallback.model.clone();
        launch.fallbacks = fallback.fallbacks.clone();
    }
    launch
}

/// The reviewer must not be the model that wrote the change: the first reviewer model that did not
/// write it, or else one of the worker's other models, untried ones first.
fn other_than_writer(
    mut reviewer: AgentLaunch,
    worker: &AgentLaunch,
    written: &[String],
) -> AgentLaunch {
    let Some(writer) = written
        .last()
        .filter(|_| reviewer.runtime == worker.runtime)
    else {
        return reviewer;
    };
    let workers = || worker.model.iter().chain(&worker.fallbacks);
    let mut candidates: Vec<String> = Vec::new();
    for model in reviewer
        .model
        .iter()
        .chain(&reviewer.fallbacks)
        .chain(workers().filter(|model| !written.contains(model)))
        .chain(workers())
    {
        if model != writer && !candidates.contains(model) {
            candidates.push(model.clone());
        }
    }
    if !candidates.is_empty() {
        reviewer.model = Some(candidates.remove(0));
        reviewer.fallbacks = candidates;
    }
    reviewer
}

/// The reviewers that are not known to be silent. When that would leave nobody, the list stays as it was.
fn that_answer(mut reviewer: AgentLaunch, silent: &[String]) -> AgentLaunch {
    let mut left: Vec<String> = reviewer
        .model
        .iter()
        .chain(&reviewer.fallbacks)
        .filter(|model| !silent.contains(model))
        .cloned()
        .collect();
    if !left.is_empty() {
        reviewer.model = Some(left.remove(0));
        reviewer.fallbacks = left;
    }
    reviewer
}

/// How many reviewers are asked before a review without a verdict counts as failed.
pub(super) const MAX_REVIEWERS: usize = 3;

/// One launch for each model that may review, in order. The review changes model by itself, because it
/// must do so for more than silence: an answer without a verdict, a changed file, an error.
///
/// A reviewer with nobody behind it is asked twice: work must not count as refused because the only
/// reviewer once said nothing.
fn reviewers_in_order(reviewer: &AgentLaunch) -> Vec<AgentLaunch> {
    let mut reviewers: Vec<AgentLaunch> = std::iter::once(reviewer.model.clone())
        .chain(reviewer.fallbacks.iter().cloned().map(Some))
        .take(MAX_REVIEWERS)
        .map(|model| AgentLaunch {
            model,
            fallbacks: Vec::new(),
            ..reviewer.clone()
        })
        .collect();
    if let [only] = reviewers.as_slice() {
        reviewers.push(only.clone());
    }
    reviewers
}

/// The readable name of a launch, recorded on the attempt and on the review row.
pub fn launch_label(launch: &AgentLaunch) -> String {
    match launch.model.as_deref().map(str::trim) {
        Some(model) if !model.is_empty() => format!("{}/{model}", launch.runtime),
        _ => format!("{}/default", launch.runtime),
    }
}

/// The readable part of a task: the stem of its first file, so `src/greet.rs` becomes `greet`.
fn task_name(order: &Order) -> String {
    order
        .files
        .first()
        .and_then(|file| file.rsplit(['/', '\\']).next())
        .map(|name| name.split('.').next().unwrap_or(name))
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .unwrap_or("order")
        .to_string()
}

/// Builds the plan and refuses it before any work starts: duplicate task names, overlapping
/// perimeters in the same wave, unknown runtimes and orders without a check are rejected here.
pub fn plan_for_orders(goal: &str, orders: &[Order]) -> Result<SwarmPlan, String> {
    plan_for_orders_with_launches(goal, orders, &[])
}

/// The same plan, with a launch already resolved from the pinned roster. A `Some` hint wins over
/// the order's `runtime/model` string; `None` keeps the string as the fallback.
pub fn plan_for_orders_with_launches(
    goal: &str,
    orders: &[Order],
    hints: &[Option<AgentLaunch>],
) -> Result<SwarmPlan, String> {
    let mut tasks = Vec::with_capacity(orders.len());
    for (index, order) in orders.iter().enumerate() {
        if order.kind.trim() == "review" {
            return Err(
                "A review order is not needed: every order is reviewed after its worker."
                    .to_string(),
            );
        }
        if order.verify.as_deref().unwrap_or("").trim().is_empty() {
            return Err(format!(
                "The order for \"{}\" has no `verify:` command, so nothing can prove the work.",
                order.goal
            ));
        }
        let launch = match hints.get(index).and_then(Option::as_ref) {
            Some(launch) => launch.clone(),
            None => launch_for_order(order)?,
        };
        tasks.push(PlannedTask {
            id: task_name(order),
            prompt: order.mandate(),
            owned_paths: order.files.clone(),
            depends_on: Vec::new(),
            launch: Some(launch),
            verify: order.verify.clone(),
            // A report order changes nothing: the engine then counts "no changes" as success.
            read_only: order.kind.trim() == "report",
        });
    }
    let plan = SwarmPlan {
        goal: goal.to_string(),
        tasks,
    };
    plan.waves().map_err(|error| error.to_string())?;
    Ok(plan)
}

/// Branch prefixes are scoped to the run. A flat `work/<name>` collides with the branch a previous
/// run left behind, and the second run then fails before its worker starts.
fn run_branch_prefix(kind: &str, run_id: Uuid) -> String {
    let short: String = run_id.simple().to_string().chars().take(8).collect();
    format!("{kind}/{short}")
}

/// The directory that holds one sub-directory per run, outside any repository.
pub(crate) fn worktree_base() -> Option<PathBuf> {
    if let Some(root) = std::env::var_os("KEPLER_WORKTREE_ROOT") {
        return Some(PathBuf::from(root));
    }
    std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".cache/kepler/worktrees"))
}

/// Where the worktrees live: outside the repository, one directory per run.
pub(super) fn worktree_root(run_id: Uuid) -> Result<PathBuf, ApiError> {
    worktree_base()
        .map(|base| base.join(run_id.to_string()))
        .ok_or_else(|| {
            ApiError::validation("HOME is not set, so the worktree root cannot be chosen.")
        })
}

/// The folder the workers start from: the indexed repository, else the one attached to the project.
pub(super) async fn repository_root(
    state: &AppState,
    organization: Uuid,
    project_id: Uuid,
) -> Result<String, ApiError> {
    let root: Option<String> = sqlx::query_scalar(
        "SELECT root_path FROM knowledge_repositories WHERE project_id = $1 ORDER BY indexed_at DESC LIMIT 1",
    )
    .bind(project_id)
    .fetch_optional(&state.db)
    .await
    .map_err(ApiError::internal)?;
    if let Some(root) = root {
        return Ok(root);
    }
    super::chat::attached_folder(&state.db, organization, project_id)
        .await
        .map(|folder| folder.to_string_lossy().into_owned())
        .ok_or_else(|| {
            ApiError::validation(
                "This project has no folder on this machine: add one before dispatching.",
            )
        })
}

/// Tells every open client that this run's tasks changed, so the panel shows who is working now
/// without waiting for the person to press a button.
pub(super) async fn announce(state: &AppState, run_id: Uuid) {
    if let Ok(organization) = organization_id(state, run_id).await {
        state
            .realtime
            .publish_to(organization, "task:updated", Some(run_id.to_string()), None);
    }
}

async fn organization_id(state: &AppState, run_id: Uuid) -> Result<Uuid, ApiError> {
    let id: Option<Uuid> = sqlx::query_scalar(
        "SELECT p.organization_id FROM runs r JOIN projects p ON p.id = r.project_id WHERE r.id = $1",
    )
    .bind(run_id)
    .fetch_optional(&state.db)
    .await
    .map_err(ApiError::internal)?;
    id.ok_or_else(|| ApiError::validation("Run not found"))
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct DispatchedTask {
    pub task_id: Uuid,
    pub order_index: usize,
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

/// Everything the background half needs for one task: the row it writes, the plan id the engine
/// reports under, the order for the review, the launch that ran it and the attempt it opened.
struct Assignment {
    dispatched: DispatchedTask,
    plan_id: String,
    order: Order,
    worker: AgentLaunch,
    attempt_id: Option<Uuid>,
    /// Accepted work goes on the working branch by itself.
    save: bool,
}

/// What a worker delivered, kept with a review that gave no verdict: the review alone can then be asked
/// again, on this work and no other.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct Delivery {
    pub order: Order,
    /// `runtime/model` of the worker and of the models behind it. Never its settings: they hold keys.
    pub worker: String,
    pub models: Vec<String>,
    pub branch: String,
    pub commit: String,
    pub folder: PathBuf,
    pub files: Vec<String>,
    pub unproven: Option<String>,
    pub save: bool,
}

impl Delivery {
    fn of(assignment: &Assignment, result: &TaskReport) -> Option<Self> {
        let worker = &assignment.worker;
        let chain: Vec<String> = std::iter::once(worker.model.clone())
            .chain(worker.fallbacks.iter().cloned().map(Some))
            .map(|model| {
                launch_label(&AgentLaunch {
                    model,
                    ..worker.clone()
                })
            })
            .collect();
        Some(Self {
            order: assignment.order.clone(),
            worker: chain.join(","),
            models: result.models.clone(),
            branch: result.branch.clone()?,
            commit: result.commit_sha.clone()?,
            folder: result.worktree_path.clone()?,
            files: result.changed_files.clone(),
            unproven: result.unproven.clone(),
            save: assignment.save,
        })
    }

    pub fn report(&self) -> TaskReport {
        TaskReport {
            outcome: TaskOutcome::Succeeded,
            branch: Some(self.branch.clone()),
            commit_sha: Some(self.commit.clone()),
            worktree_path: Some(self.folder.clone()),
            changed_files: self.files.clone(),
            models: self.models.clone(),
            unproven: self.unproven.clone(),
            ..empty_report(TaskOutcome::Succeeded)
        }
    }
}

/// The worker of an order, resolved from the run's pinned roster. `None` means the roster, the
/// member or the registration is missing, and the order's `runtime/model` string is the fallback.
async fn resolve_worker(
    state: &AppState,
    members: &[TeamMember],
    order: &Order,
    routed_auto: Option<&AgentLaunch>,
) -> Option<(Uuid, AgentLaunch, String)> {
    let order_ref = OrderRef {
        agent_id: order.agent_id,
        role: order.role.as_deref(),
        vertical: order.vertical.as_deref(),
    };
    let member = member_for_order(members, &order_ref)?;
    let registration = state.agents.get(member.agent_id).await.ok().flatten()?;
    if !registration.enabled {
        tracing::warn!(agent = %registration.id, "the roster names a disabled agent");
        return None;
    }
    let fallback = match routed_auto {
        Some(launch) if is_worker_alias(order.model.trim()) => Some(launch.clone()),
        _ => launch_for_order(order).ok(),
    };
    let launch = inherit_model(launch_for_registration(&registration), fallback.as_ref());
    Some((member.id, launch, registration.system_prompt))
}

/// The reviewer of the pinned version. `None` keeps today's behaviour: `KEPLER_REVIEW_MODEL`, or
/// the worker itself when that variable is unset.
pub(super) async fn resolve_reviewer(
    state: &AppState,
    members: &[TeamMember],
) -> Option<(Uuid, AgentLaunch)> {
    let member = reviewer_member(members)?;
    let registration = state.agents.get(member.agent_id).await.ok().flatten()?;
    if !registration.enabled {
        tracing::warn!(agent = %registration.id, "the roster names a disabled reviewer");
        return None;
    }
    let configured = std::env::var("KEPLER_REVIEW_MODEL").ok();
    let fallback = launch_for_model(configured.as_deref().unwrap_or("auto")).ok();
    let launch = inherit_model(launch_for_registration(&registration), fallback.as_ref());
    Some((member.id, launch))
}

/// Creates one task per order, starts the workers in the background and returns immediately.
/// The outcome lands on each task, on the evidence and review tables and on the run event stream.
pub async fn dispatch_run(
    state: &AppState,
    run_id: Uuid,
    orders: Vec<Order>,
) -> Result<Vec<DispatchedTask>, ApiError> {
    dispatch(state, run_id, orders, false, None).await
}

/// Starts a run of a project's lead: work that passes its check and its review is saved on the
/// working branch by itself, as decision 0030 says. `caller` is who hears about the orders that fail.
pub async fn dispatch_for_lead(
    state: &AppState,
    run_id: Uuid,
    orders: Vec<Order>,
    caller: Option<LeadCaller>,
) -> Result<Vec<DispatchedTask>, ApiError> {
    dispatch(state, run_id, orders, true, caller).await
}

const NOWHERE_TO_COMPILE: &str =
    "This computer does not compile Rust, and the project has no build machine. \
    Write one in Settings, Projects, Where Rust is compiled, then start again.";

/// Whether the check of the order runs the compiler.
pub(super) fn compiles(order: &Order) -> bool {
    compiles_rust(order.verify.as_deref().unwrap_or_default())
}

/// The build machine of the project. A database that does not answer stops the work: it would compile here.
async fn build_host(state: &AppState, project: Uuid) -> Result<Option<BuildHost>, ApiError> {
    let destination: Option<Option<String>> =
        sqlx::query_scalar("SELECT build_host FROM projects WHERE id = $1")
            .bind(project)
            .fetch_optional(&state.db)
            .await
            .map_err(ApiError::internal)?;
    Ok(destination.flatten().map(|destination| BuildHost {
        destination,
        folder: project.to_string(),
    }))
}

async fn dispatch(
    state: &AppState,
    run_id: Uuid,
    orders: Vec<Order>,
    save: bool,
    caller: Option<LeadCaller>,
) -> Result<Vec<DispatchedTask>, ApiError> {
    let run = state
        .swarm
        .get_run(run_id)
        .await
        .map_err(ApiError::internal)?
        .ok_or_else(|| ApiError::validation("Run not found"))?;
    let organization = organization_id(state, run_id).await?;
    let root = repository_root(state, organization, run.project_id).await?;
    let build_host = build_host(state, run.project_id).await?;
    let here = std::env::var("KEPLER_COMPILE_HERE").as_deref() != Ok("off");
    if !here && build_host.is_none() && orders.iter().any(compiles) {
        return Err(ApiError::validation(NOWHERE_TO_COMPILE));
    }
    // Before any task exists: work on a project with no place to save it does not start.
    let chosen = crate::work_branch::chosen(&state.db, run.project_id)
        .await
        .map_err(ApiError::validation)?;
    let branch = chosen.as_deref().unwrap_or(crate::work_branch::DEFAULT);
    crate::work_branch::ready(Path::new(&root), branch)
        .await
        .map_err(ApiError::validation)?;

    // The roster of the version this run pinned at creation. A later version never reaches it.
    let members = match run.team_version_id {
        Some(version_id) => state
            .teams
            .members(version_id)
            .await
            .map_err(ApiError::internal)?,
        None => Vec::new(),
    };

    // The `auto` chain is ordered per role from first-attempt outcomes: the role's history in this
    // project, else in the organization, else everything this project has done.
    let mut routed_by_role: HashMap<String, AgentLaunch> = HashMap::new();
    let configured = std::env::var("KEPLER_WORKER_MODEL")
        .ok()
        .filter(|value| !value.trim().is_empty());
    // Without the setting, keep the old fallback: a registered agent with its own model can still
    // run, and an order left without any model fails with the validation error below.
    if let Some(configured) = configured.as_deref() {
        let mut project_wide: Option<Vec<ModelRecord>> = None;
        for order in orders
            .iter()
            .filter(|order| is_worker_alias(order.model.trim()))
        {
            let role = role_key(order);
            if routed_by_role.contains_key(&role) {
                continue;
            }
            let history = state
                .swarm
                .role_model_history(organization, run.project_id, &role)
                .await
                .map_err(ApiError::internal)?;
            let mut records = role_records(&history);
            if records.is_empty() {
                if project_wide.is_none() {
                    let stats = state
                        .swarm
                        .project_model_stats(run.project_id)
                        .await
                        .map_err(ApiError::internal)?;
                    project_wide = Some(
                        stats
                            .iter()
                            .map(|stat| ModelRecord {
                                model: stat.model.clone(),
                                passed_first_attempt: stat.passed_first_attempt.min(u32::MAX as u64)
                                    as u32,
                                other: stat
                                    .tasks
                                    .saturating_sub(stat.passed_first_attempt)
                                    .min(u32::MAX as u64)
                                    as u32,
                            })
                            .collect(),
                    );
                }
                records = project_wide.clone().unwrap_or_default();
            }
            let launch = {
                let mut rng = rand::thread_rng();
                routed_worker_chain(Some(configured), &records, &mut rng)
                    .map_err(ApiError::validation)?
            };
            let chosen = crate::teamswarm::choose_model(&order.kind, &order.files).await;
            routed_by_role.insert(role, led_by(launch, chosen.as_deref()));
        }
    }

    let mut hints: Vec<Option<AgentLaunch>> = Vec::with_capacity(orders.len());
    let mut personas: Vec<String> = Vec::with_capacity(orders.len());
    let skills = state.skills.for_prompts(organization).await;
    for order in &orders {
        let routed = routed_by_role.get(&role_key(order));
        let (hint, persona) = match resolve_worker(state, &members, order, routed).await {
            Some((_, launch, persona)) => (Some(launch), persona),
            None => (
                if is_worker_alias(order.model.trim()) {
                    routed.cloned()
                } else {
                    None
                },
                String::new(),
            ),
        };
        hints.push(hint);
        // The worker also reads the approved Brain notes, its own included.
        let agent_id = member_for_order(
            &members,
            &OrderRef {
                agent_id: order.agent_id,
                role: order.role.as_deref(),
                vertical: order.vertical.as_deref(),
            },
        )
        .map(|member| member.agent_id);
        let notes = crate::brain::prompt::load(&state.db, run.project_id, agent_id).await;
        let agent = match agent_id {
            Some(id) => state.agents.get(id).await.ok().flatten(),
            None => None,
        };
        if let Some(Some(hint)) = hints.last_mut() {
            let servers = for_agents::load(
                &state.db,
                organization,
                Some(run.project_id),
                agent.as_ref(),
            )
            .await;
            for_agents::equip(hint, &servers);
        }
        let assigned = agent.map(|agent| agent.assigned_skill_slugs);
        let assigned = assigned.unwrap_or_default();
        let taught = crate::skills::worker::block(&skills, &assigned, &order.mandate());
        let persona = Some(persona).filter(|persona| !persona.trim().is_empty());
        let parts: Vec<String> = [persona, notes, taught].into_iter().flatten().collect();
        personas.push(parts.join("\n\n"));
    }

    let mut plan =
        plan_for_orders_with_launches(&run.goal, &orders, &hints).map_err(ApiError::validation)?;

    // The specialist's job description goes in front of the shared rules and the order.
    for (task, persona) in plan.tasks.iter_mut().zip(&personas) {
        if !persona.trim().is_empty() {
            task.prompt = format!("{persona}\n\n{}", task.prompt);
        }
    }

    let plan_ids: Vec<String> = plan.tasks.iter().map(|task| task.id.clone()).collect();
    let mut spawned = Vec::with_capacity(orders.len());
    let mut assignments = Vec::with_capacity(orders.len());
    for (index, order) in orders.iter().enumerate() {
        let task = state
            .swarm
            .create_task(
                run_id,
                order.model.clone(),
                order.goal.clone(),
                Vec::new(),
                order.check.join("\n"),
            )
            .await
            .map_err(ApiError::internal)?;
        let worker = plan.tasks[index]
            .launch
            .clone()
            .ok_or_else(|| ApiError::internal("the plan lost the launch of a task"))?;

        // The attempt opens before the worker starts. TODO: renew the lease on an interval while
        // the worker runs; until then the lease is longer than the task timeout.
        let attempt_id = match attempts::start_attempt(
            &state.db,
            task.id,
            Some(&launch_label(&worker)),
            ATTEMPT_LEASE_SECS,
        )
        .await
        {
            Ok(Some(attempt)) => Some(attempt.id),
            Ok(None) => {
                tracing::warn!(task = %task.id, "another attempt already holds this task's lease");
                None
            }
            Err(error) => {
                tracing::warn!(%error, task = %task.id, "failed to open the task attempt");
                None
            }
        };

        // The row says what the worker is doing: left at `pending` until the end, the card read
        // "Waiting" for the whole run while the swarm panel said "Working".
        if attempt_id.is_some() {
            if let Err(error) = state
                .swarm
                .update_task(task.id, "running".to_string(), None)
                .await
            {
                tracing::warn!(%error, task = %task.id, "failed to mark the task as running");
            }
        }

        let stages = crate::evidence_stages::dispatched_stages();
        let record = DispatchedTask {
            task_id: task.id,
            order_index: index,
            title: task.title,
            agent: task.agent,
            plan_not_run: stages.plan_not_run,
            code_reported_done: stages.code_reported_done,
            test_verified: stages.test_verified,
        };
        spawned.push(record.clone());
        assignments.push(Assignment {
            dispatched: record,
            plan_id: plan_ids[index].clone(),
            order: order.clone(),
            worker,
            attempt_id,
            save,
        });
    }

    let carried = super::cut_off::carry(run_id);
    state
        .swarm
        .update_run(run_id, "executing".into(), run.current_round)
        .await
        .map_err(ApiError::internal)?;
    announce(state, run_id).await;

    let worktrees = worktree_root(run_id)?;
    let review_model = std::env::var("KEPLER_REVIEW_MODEL").ok();
    let reviewer = resolve_reviewer(state, &members).await;
    let state = state.clone();
    tokio::spawn(async move {
        let _carried = carried;
        let _held = super::cut_off::hold(&state, run_id).await;
        run_workers(
            state,
            run_id,
            organization,
            run.project_id,
            plan,
            assignments,
            root,
            worktrees,
            reviewer,
            review_model,
            save,
            build_host,
            caller,
        )
        .await;
    });

    Ok(spawned)
}

#[allow(clippy::too_many_arguments)]
async fn run_workers(
    state: AppState,
    run_id: Uuid,
    organization: Uuid,
    project_id: Uuid,
    plan: SwarmPlan,
    tasks: Vec<Assignment>,
    root: String,
    worktrees: PathBuf,
    reviewer: Option<(Uuid, AgentLaunch)>,
    review_model: Option<String>,
    save: bool,
    build_host: Option<BuildHost>,
    caller: Option<LeadCaller>,
) {
    let Some(worker) = plan.tasks.first().and_then(|task| task.launch.clone()) else {
        tracing::warn!(%run_id, "dispatch received a plan with no task");
        finish_run(&state, run_id, true, 0, None).await;
        return;
    };
    if run_is_stopped(&state, run_id).await {
        return;
    }
    let parallel = std::env::var("KEPLER_DISPATCH_PARALLEL")
        .ok()
        .and_then(|value| value.parse::<usize>().ok())
        .filter(|value| *value > 0)
        .unwrap_or(4);
    let task_ids: BTreeMap<String, Uuid> = tasks
        .iter()
        .map(|assignment| (assignment.plan_id.clone(), assignment.dispatched.task_id))
        .collect();
    // A limit that cannot be read stops the work: it is there for money.
    let spend_limit = match crate::spending::left(&state.db, organization, project_id).await {
        Ok(limit) => limit,
        Err(error) => {
            tracing::warn!(%error, %run_id, "failed to read the spending limits");
            Some(("unreadable, try again".to_string(), 0.0))
        }
    };
    let output_sink = Arc::new(ControlPlaneOutputSink::new(
        state.tool_outputs.clone(),
        organization,
        project_id,
        run_id,
        task_ids,
        None,
    ));
    let engine = SwarmEngine::new(
        state.runtime.clone(),
        WorktreeManager::new(&root, &worktrees).with_flat_prefix(run_branch_prefix("work", run_id)),
        SwarmConfig {
            max_parallel: parallel,
            base_ref: "HEAD".to_string(),
            worker,
            verify_command: None,
            verify_sandbox: std::env::var("KEPLER_VERIFY_SANDBOX").as_deref() != Ok("off"),
            build_host,
            max_retries: 1,
            silence_secs: Some(120),
            task_timeout_secs: Some(1800),
            inject_guidance: true,
            cleanup_worktrees: false,
            output_limit: 4000,
            board_dir: None,
            prices_path: std::env::var_os("KEPLER_PRICES").map(PathBuf::from),
            cost_warn_usd: std::env::var("KEPLER_COST_WARN_USD")
                .ok()
                .and_then(|value| value.parse().ok()),
            cost_floor_usd: std::env::var("KEPLER_COST_FLOOR_USD")
                .ok()
                .and_then(|value| value.parse().ok()),
            spend_limit,
        },
    )
    .with_owner(organization, project_id)
    .with_output_sink(output_sink)
    .with_output_kind(OutputKind::Worker);

    let engine_token = state.run_engines.register(run_id, engine.clone());
    if run_is_stopped(&state, run_id).await {
        state.run_engines.unregister(run_id, engine_token);
        return;
    }
    for assignment in &tasks {
        let _ = state
            .swarm
            .append_event(
                run_id,
                "orchestrator".to_string(),
                "order_sent".to_string(),
                order_sent(assignment),
            )
            .await;
    }
    let forward = forward_swarm_events(&state, run_id, engine.subscribe(), false);
    let needs: BTreeMap<String, Vec<String>> = plan
        .tasks
        .iter()
        .map(|task| (task.id.clone(), task.depends_on.clone()))
        .collect();
    let Some(outcome) = super::cut_off::unless_stopping(engine.run(plan)).await else {
        return;
    };
    state.run_engines.unregister(run_id, engine_token);
    drop(engine);
    let _ = forward.await;

    let mut spent_usd: Option<f64> = None;
    let mut copy = None;
    let mut unproven = 0;
    // Rust that no compiler has read: it stays in its copy.
    let mut uncompiled = BTreeSet::new();
    // The orders that passed, with the branch of their work.
    let mut accepted: BTreeMap<String, String> = BTreeMap::new();
    // The copies that still hold work of this run.
    let mut kept: Vec<PathBuf> = Vec::new();
    let failed = match outcome {
        Ok(report) => {
            let by_name: BTreeMap<String, &TaskReport> = report
                .tasks
                .iter()
                .map(|task| (task.task_id.clone(), task))
                .collect();
            let mut failed = !report.conflicts.is_empty();
            // An order that only reports commits nothing, so there is nothing to save.
            let changed = report.tasks.iter().any(|task| task.commit_sha.is_some());
            if changed && report.integration_branch.is_some() {
                copy = Some(worktrees.join("integration"));
            }
            for assignment in &tasks {
                let Some(result) = by_name.get(&assignment.plan_id) else {
                    let message = "the engine returned no report for this task".to_string();
                    record_failure(&state, run_id, assignment, &message).await;
                    failed = true;
                    continue;
                };
                let ended = finalize_task(
                    &state,
                    run_id,
                    organization,
                    project_id,
                    assignment,
                    result,
                    &root,
                    &worktrees,
                    reviewer.as_ref(),
                    review_model.as_deref(),
                );
                let Some((done, cost)) = super::cut_off::unless_stopping(ended).await else {
                    return;
                };
                spent_usd = add_money(spent_usd, cost);
                if changes_rust(&result.changed_files) && !compiles(&assignment.order) {
                    uncompiled.insert(result.task_id.clone());
                }
                let merged = done && !report.conflicts.contains(&result.task_id);
                if let (true, Some(branch), Some(_)) =
                    (merged, result.branch.as_ref(), result.commit_sha.as_ref())
                {
                    accepted.insert(result.task_id.clone(), branch.clone());
                }
                if done && result.unproven.is_some() {
                    unproven += 1;
                }
                if !done {
                    failed = true;
                }
                // What succeeded and merged is in the integration copy; the rest is only in its own.
                // A failed worker may have written without a commit.
                let own = result.worktree_path.as_ref().filter(|path| {
                    !merged
                        && (result.commit_sha.is_some() || !result.changed_files.is_empty())
                        && path.exists()
                });
                if let Some(path) = own {
                    kept.push(path.clone());
                }
            }
            failed
        }
        Err(error) => {
            let message = error.to_string();
            for assignment in &tasks {
                record_failure(&state, run_id, assignment, &message).await;
            }
            true
        }
    };
    let save = save && !run_is_stopped(&state, run_id).await;
    let mut partial = false;
    if save && failed && copy.is_some() {
        // One order that fails does not hold back the others. The integration copy has the refused work
        // too, so what passed is put together again in a copy of its own.
        accepted = stands_alone(accepted, &needs);
        if !accepted.is_empty() {
            uncompiled.retain(|id| accepted.contains_key(id));
            match gather(&root, &worktrees, run_id, "accepted", accepted.values()).await {
                Ok(gathered) => {
                    partial = true;
                    copy = Some(gathered);
                }
                Err(error) => {
                    tracing::warn!(%error, %run_id, "the accepted work could not be put together");
                }
            }
        }
    }
    let saves = save && (!failed || partial);
    if !partial {
        kept.extend(copy.iter().cloned());
    }
    if !saves || partial {
        say_kept(&state, run_id, organization, project_id, &kept, failed).await;
    }
    if let Some(copy) = copy.filter(|_| saves) {
        save_work(
            &state,
            run_id,
            organization,
            project_id,
            Path::new(&root),
            &copy,
            !uncompiled.is_empty(),
            partial,
        )
        .await;
    }
    finish_run(&state, run_id, failed, unproven, spent_usd).await;
    if let Some(caller) = caller.filter(|_| save && failed) {
        super::chat::lead::hear_failures(&state, caller, organization, project_id, run_id).await;
    }
}

/// Who started the run of a lead: the lead answers again with the same permissions and model.
#[derive(Debug, Clone)]
pub struct LeadCaller {
    pub headers: axum::http::HeaderMap,
    pub model: Option<String>,
    pub effort: Option<String>,
}

/// The accepted work that needs nothing that was refused: a branch carries the work it was built on.
fn stands_alone(
    mut accepted: BTreeMap<String, String>,
    needs: &BTreeMap<String, Vec<String>>,
) -> BTreeMap<String, String> {
    loop {
        let left: BTreeMap<String, String> = accepted
            .iter()
            .filter(|(id, _)| {
                needs
                    .get(*id)
                    .is_none_or(|needs| needs.iter().all(|need| accepted.contains_key(need)))
            })
            .map(|(id, branch)| (id.clone(), branch.clone()))
            .collect();
        if left.len() == accepted.len() {
            return left;
        }
        accepted = left;
    }
}

/// Merges `branches` in a new copy of the project and gives back its folder.
pub(super) async fn gather(
    root: &str,
    worktrees: &Path,
    run_id: Uuid,
    name: &str,
    branches: impl Iterator<Item = &String>,
) -> Result<PathBuf, WorktreeError> {
    let manager =
        WorktreeManager::new(root, worktrees).with_flat_prefix(run_branch_prefix("work", run_id));
    let copy = manager.create(run_id, name, "HEAD").await?;
    for branch in branches {
        manager.merge(&copy, branch).await?;
    }
    Ok(copy.path)
}

const UNCOMPILED: &str =
    "It changes Rust code and its check never ran the compiler. Give the order a \
    `verify:` with `cargo check` or `cargo test`, or compile it and merge it by hand.";

/// One at a time: two runs of a project share its folder.
pub(super) static SAVING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Puts the accepted work on the project's working branch, pushes it, and says in the run's thread
/// where it is. Work that is still only on this machine is shown as not safe, there and in the alerts.
/// `uncompiled` work does not even reach the branch, because the next push would take it along.
#[allow(clippy::too_many_arguments)]
pub(super) async fn save_work(
    state: &AppState,
    run_id: Uuid,
    organization: Uuid,
    project_id: Uuid,
    root: &Path,
    copy: &Path,
    uncompiled: bool,
    partial: bool,
) {
    // The repair of a defect goes beside the working branch, whoever saves it.
    match crate::defects::keep::of_run(&state.db, run_id).await {
        Ok(None) => {}
        Ok(Some(defect)) => {
            let whole = !partial && !uncompiled;
            let kept = crate::defects::keep::keep(state, defect, run_id, root, copy, whole).await;
            let _ = state
                .swarm
                .append_event(
                    run_id,
                    "orchestrator".to_string(),
                    "work_kept".to_string(),
                    serde_json::json!({
                        "accepted": kept.is_ok(),
                        "folders": [copy.display().to_string()],
                        "reference": kept.as_ref().ok(),
                        "reason": kept.as_ref().err(),
                    }),
                )
                .await;
            return;
        }
        Err(error) => {
            // It could be a repair: it stays in its copy rather than reach the branch.
            tracing::error!(%error, %run_id, "it is not known whether the run repairs a defect");
            say_kept(
                state,
                run_id,
                organization,
                project_id,
                &[copy.to_path_buf()],
                true,
            )
            .await;
            return;
        }
    }
    let _saving = SAVING.lock().await;
    let saved = match crate::work_branch::chosen(&state.db, project_id).await {
        Ok(_) if uncompiled => Err(UNCOMPILED.to_string()),
        Ok(chosen) => crate::workspace::save_on_working_branch(root, copy, chosen.as_deref())
            .await
            .map(|branch| (branch, chosen)),
        Err(reason) => Err(reason),
    };
    // The merge that holds the work: with its name the work can be taken back.
    let commit = match &saved {
        Ok(_) => crate::workspace::git_output(root, &["rev-parse", "HEAD"], 5)
            .await
            .ok()
            .map(|commit| commit.trim().to_string()),
        Err(_) => None,
    };
    let (branch, reason) = match saved {
        Ok((branch, chosen)) => {
            let working = chosen.as_deref().unwrap_or(crate::work_branch::DEFAULT);
            let pushed = super::safekeeping::push(root, &branch, working).await;
            (Some(branch), pushed.err())
        }
        Err(reason) => (None, Some(reason)),
    };
    let _ = state
        .swarm
        .append_event(
            run_id,
            "orchestrator".to_string(),
            "work_saved".to_string(),
            serde_json::json!({
                "saved": branch.is_some(),
                "partial": partial,
                "branch": branch,
                "commit": commit,
                "safe": reason.is_none(),
                "reason": reason,
            }),
        )
        .await;
    let Some(reason) = reason else {
        return;
    };
    tracing::warn!(%run_id, %reason, "the work of the run is only on this machine");
    let place = branch.map_or_else(
        || format!("in its own copy, {}", copy.display()),
        |branch| format!("on {branch} in {}", root.display()),
    );
    let body = format!("Accepted work is {place}, and was not pushed. {reason}");
    alert_not_safe(
        state,
        run_id,
        organization,
        project_id,
        "work not safe",
        body,
    )
    .await;
}

/// Says where the work of a run is when it was not saved: refused, stopped, or waiting for a merge.
/// Nothing deletes these copies by itself.
pub(super) async fn say_kept(
    state: &AppState,
    run_id: Uuid,
    organization: Uuid,
    project_id: Uuid,
    kept: &[PathBuf],
    refused: bool,
) {
    if kept.is_empty() {
        return;
    }
    let folders: Vec<String> = kept.iter().map(|path| path.display().to_string()).collect();
    let _ = state
        .swarm
        .append_event(
            run_id,
            "orchestrator".to_string(),
            "work_kept".to_string(),
            serde_json::json!({ "accepted": !refused, "folders": folders }),
        )
        .await;
    // Work that waits for a merge has its buttons on the card, so it needs no alert.
    if refused {
        let body = format!(
            "The work was not accepted, so it was neither saved nor pushed. It is kept in {}. Kepler does not delete it by itself.",
            folders.join(" and ")
        );
        alert_not_safe(
            state,
            run_id,
            organization,
            project_id,
            "work not accepted",
            body,
        )
        .await;
    }
}

pub(super) async fn alert_not_safe(
    state: &AppState,
    run_id: Uuid,
    organization: Uuid,
    project_id: Uuid,
    what: &str,
    body: String,
) {
    let project: Option<String> = sqlx::query_scalar("SELECT name FROM projects WHERE id = $1")
        .bind(project_id)
        .fetch_optional(&state.db)
        .await
        .ok()
        .flatten();
    if let Err(error) = crate::inbox::add_notification(
        state,
        organization,
        crate::inbox::NewNotification {
            source: "agent",
            severity: "warning",
            kind: "failed",
            title: format!(
                "{}: {what}, only on this machine",
                project.as_deref().unwrap_or("A project")
            ),
            body,
            project_id: Some(project_id),
            task_id: None,
            session_id: None,
            approval_id: None,
            workspace_id: None,
            entity_type: Some("run".to_string()),
            entity_id: Some(run_id.to_string()),
            assigned_user_id: None,
            mentioned_user_ids: Vec::new(),
        },
    )
    .await
    {
        tracing::warn!(%error, %run_id, "failed to say that the work is not safe");
    }
}

/// True when the task reached `done`: worker succeeded, evidence passed and the review said OK.
#[allow(clippy::too_many_arguments)]
async fn finalize_task(
    state: &AppState,
    run_id: Uuid,
    organization: Uuid,
    project_id: Uuid,
    assignment: &Assignment,
    result: &TaskReport,
    repo: &str,
    worktrees: &Path,
    reviewer: Option<&(Uuid, AgentLaunch)>,
    review_model: Option<&str>,
) -> (bool, Option<f64>) {
    let dispatched = &assignment.dispatched;
    if let (Some(branch), Some(path)) = (result.branch.as_deref(), result.worktree_path.as_ref()) {
        if let Err(error) = crate::worktree_jobs::record_swarm_ready_job(
            &state.db,
            organization,
            project_id,
            run_id,
            dispatched.task_id,
            branch,
            &path.display().to_string(),
        )
        .await
        {
            tracing::warn!(%error, task = %dispatched.task_id, "failed to record the task worktree for retry reuse");
        }
    }
    if !result.succeeded() {
        let message = summary_for(result);
        record_status(state, run_id, assignment, "failed", &message, result).await;
        return (false, result.cost_usd);
    }

    let order = &assignment.order;
    let verify_command = order.verify.clone().unwrap_or_default();
    let exit_code = result.verify_exit_code;
    // A report order commits nothing, so its evidence is the check alone.
    let report_only = order.kind.trim() == "report";
    let evidence_passed = exit_code == Some(0) && (report_only || result.commit_sha.is_some());
    // Green, and no proof that the check looks at this work.
    let unproven = result.unproven.as_deref().filter(|_| !report_only);
    let commands = if verify_command.trim().is_empty() {
        Vec::new()
    } else {
        vec![verify_command]
    };
    let evidence_commands = commands.clone();
    let evidence_exit_codes: Vec<i32> = exit_code.into_iter().collect();
    let evidence_test_report = bounded_test_report(result);
    if let Err(error) = state
        .swarm
        .create_evidence(
            dispatched.task_id,
            run_id,
            result.commit_sha.clone().unwrap_or_default(),
            commands,
            evidence_exit_codes.clone(),
            evidence_test_report,
            None,
            evidence_passed,
        )
        .await
    {
        tracing::warn!(%error, task = %dispatched.task_id, "failed to record the evidence");
    }

    // The thread follows the run: what the worker changed, which check ran, and what it said.
    let _ = state
        .swarm
        .append_event(
            run_id,
            dispatched.agent.clone(),
            "evidence".to_string(),
            serde_json::json!({
                "task_id": dispatched.task_id,
                "passed": evidence_passed,
                "unproven": unproven,
                "commit_sha": result.commit_sha,
                "commands": evidence_commands,
                "exit_codes": evidence_exit_codes,
            }),
        )
        .await;

    let review = if report_only {
        // Nothing changed, so there is nothing for a reviewer to read; the check decided.
        ReviewOutcome {
            verdict: ReviewVerdict {
                ok: true,
                score: None,
                notes: vec!["Report order: no change to review.".to_string()],
            },
            reviewer: "report".to_string(),
            cost_usd: None,
            answered: true,
        }
    } else {
        run_review(
            state,
            run_id,
            organization,
            project_id,
            dispatched.task_id,
            order,
            result,
            repo,
            worktrees,
            &assignment.worker,
            reviewer,
            review_model,
            0,
        )
        .await
    };
    let verdict_text = if review.verdict.ok { "ok" } else { "fail" };
    let reviewer_member_id = reviewer.map(|(member_id, _)| *member_id);
    let review_id = match state
        .swarm
        .create_review(
            organization,
            dispatched.task_id,
            run_id,
            review.reviewer.clone(),
            reviewer_member_id,
            verdict_text.to_string(),
            review.verdict.score,
            review
                .reviewer
                .split_once('/')
                .and_then(|(_, model)| (model != "default").then(|| model.to_string())),
            review.verdict.notes.join("\n"),
            result.changed_files.clone(),
        )
        .await
    {
        Ok(recorded) => Some(recorded.id),
        Err(error) => {
            tracing::warn!(%error, task = %dispatched.task_id, "failed to record the review");
            None
        }
    };

    // The verdict belongs in the thread as well as in the reviews table: the owner reads the run
    // where it started, not in a separate screen.
    let _ = state
        .swarm
        .append_event(
            run_id,
            review.reviewer.clone(),
            "review".to_string(),
            serde_json::json!({
                "task_id": dispatched.task_id,
                "reviewer": review.reviewer,
                "passed": review.verdict.ok,
                "verdict": verdict_text,
                "notes": review.verdict.notes,
                "answered": review.answered,
                "delivery": (!review.answered).then(|| Delivery::of(assignment, result)).flatten(),
            }),
        )
        .await;

    // A failed review writes a draft lesson, never a rule: only a person makes it one. The notes are
    // untrusted text. The
    // occurrence is keyed by the review row, so re-processing this review cannot count it twice.
    if !review.verdict.ok {
        match review_id {
            Some(review_id) => {
                if let Err(error) = state
                    .brain
                    .record_review_lessons(
                        project_id,
                        &review.reviewer,
                        run_id,
                        dispatched.task_id,
                        review_id,
                        &review.verdict.notes,
                    )
                    .await
                {
                    tracing::warn!(%error, task = %dispatched.task_id, "failed to record a lesson from the failed review");
                }
            }
            None => {
                tracing::warn!(
                    task = %dispatched.task_id,
                    "the review row was not written, so its lesson has no occurrence to key"
                );
            }
        }
    }

    let gate = state
        .swarm
        .completion_gate(dispatched.task_id)
        .await
        .unwrap_or(CompletionGate {
            passing_evidence: false,
            latest_review_ok: false,
        });
    let done = may_complete(&gate);
    if let (true, false, Some(review_id)) = (done, report_only, review_id) {
        if let Err(error) = state
            .brain
            .prove_lessons(project_id, review_id, &result.changed_files)
            .await
        {
            tracing::warn!(%error, task = %dispatched.task_id, "failed to prove the lessons of the files");
        }
    }
    let cost = add_money(result.cost_usd, review.cost_usd);
    let mut summary = summary_for(result);
    summary.push_str(&format!(
        "; reviewer={}; verdict={}; evidence_passed={evidence_passed}; cost_usd={cost:?}",
        review.reviewer, verdict_text
    ));
    if !review.verdict.ok {
        summary.push_str(&format!(
            "; review notes: {}",
            review.verdict.notes.join(" | ")
        ));
    }
    if let Some(reason) = unproven {
        summary.push_str(crate::evidence_stages::UNPROVEN_MARK);
        summary.push_str(reason);
    }
    if report_only && done {
        // A report is its answer: without it the owner sees "Done" and nothing to read.
        let full = match result.worker_output_id.as_deref() {
            Some(handle) => state
                .tool_outputs
                .full_content(organization, handle)
                .await
                .ok()
                .flatten(),
            None => None,
        };
        let answer = report_answer(full.as_deref().unwrap_or(&result.worker_output));
        if !answer.is_empty() {
            summary.push_str(REPORT_MARK);
            summary.push_str(&answer);
        }
    }
    let status = if done { "done" } else { "failed" };
    record_status(state, run_id, assignment, status, &summary, result).await;
    (done, cost)
}

pub(super) struct ReviewOutcome {
    pub verdict: ReviewVerdict,
    pub reviewer: String,
    /// What the review itself cost, when the runtime told us.
    pub cost_usd: Option<f64>,
    /// A reviewer gave a verdict. Without one the work was refused, and nobody judged it.
    pub answered: bool,
}

/// Runs the cold review on the worker's branch. A reviewer that gives no verdict, or changes a file,
/// is replaced by the next model, in a copy of its own. When nobody gives one it is a `FAIL`, never a
/// pass.
///
/// `asked_before` counts the reviewers of an earlier review, whose copies are still there.
#[allow(clippy::too_many_arguments)]
pub(super) async fn run_review(
    state: &AppState,
    run_id: Uuid,
    organization: Uuid,
    project_id: Uuid,
    task_id: Uuid,
    order: &Order,
    result: &TaskReport,
    repo: &str,
    worktrees: &Path,
    worker: &AgentLaunch,
    reviewer: Option<&(Uuid, AgentLaunch)>,
    review_model: Option<&str>,
    asked_before: usize,
) -> ReviewOutcome {
    let reviewer_process = match reviewer {
        Some((_, launch)) => launch.clone(),
        // No reviewer role in the pinned version: keep the old behaviour exactly.
        None => match reviewer_launch(worker, review_model) {
            Ok(launch) => launch,
            Err(reason) => return failed_review("reviewer-runtime", reason),
        },
    };
    let reviewer_process = other_than_writer(reviewer_process, worker, &result.models);
    let reviewer_process = that_answer(reviewer_process, &crate::teamswarm::silent_models().await);
    let reviewer_process = read_only(reviewer_process);
    let name = reviewer_name(&reviewer_process);

    let Some(branch) = result.branch.as_deref() else {
        return failed_review(&name, "the worker produced no branch to review");
    };
    let diff = match WorktreeManager::new(repo, worktrees)
        .diff_between("HEAD", branch)
        .await
    {
        Ok(diff) => diff,
        Err(error) => return failed_review(&name, format!("cannot read the diff: {error}")),
    };

    let prompt = review_prompt(
        order,
        &result.changed_files,
        &diff,
        result.unproven.as_deref(),
    );

    let reviewers = reviewers_in_order(&reviewer_process);
    let mut cost_usd = None;
    let mut last = failed_review(&name, "no reviewer could be started");
    for (index, launch) in reviewers.iter().enumerate() {
        // The first keeps the plain name; a second copy with the same one would collide.
        let id = match index + asked_before {
            0 => format!("review-{}", task_name(order)),
            before => format!("review-{}-{}", task_name(order), before + 1),
        };
        let ask = |id: String, prompt: String| async move {
            ask_reviewer(
                state,
                run_id,
                organization,
                project_id,
                task_id,
                order,
                repo,
                worktrees,
                branch,
                &id,
                &prompt,
                launch,
            )
            .await
        };
        // A reserve that nobody has seen judge is tried on known works before it votes.
        let is_reserve = launch.model != reviewers[0].model;
        let mut spent = None;
        let trusted = !is_reserve || {
            let (votes, cost) = votes_well(&reviewer_name(launch), &id, ask).await;
            spent = cost;
            votes
        };
        let asked = if trusted {
            ask(id.clone(), prompt.clone()).await
        } else {
            Err(failed_review(
                &reviewer_name(launch),
                "this reviewer did not judge two known works as they are, so it does not vote",
            ))
        };
        cost_usd = add_money(cost_usd, spent);
        let (mut review, answered) = match asked {
            Ok(review) => (review, true),
            Err(review) => (review, false),
        };
        cost_usd = add_money(cost_usd, review.cost_usd);
        review.cost_usd = cost_usd;
        if answered || run_is_stopped(state, run_id).await {
            return review;
        }
        if let Some(next) = reviewers.get(index + 1) {
            say_next_reviewer(state, run_id, &id, index, launch, next, &review).await;
        }
        last = review;
    }
    last
}

/// Whether a reserve reviewer judges the known works as they are, and what the trial cost. One that did
/// not answer is not remembered: it can be tried again at the next review.
async fn votes_well<F>(
    reviewer: &str,
    id: &str,
    ask: impl Fn(String, String) -> F,
) -> (bool, Option<f64>)
where
    F: std::future::Future<Output = Result<ReviewOutcome, ReviewOutcome>>,
{
    if let Some(votes) = calibration::known(reviewer) {
        return (votes, None);
    }
    let mut cost = None;
    for work in calibration::known_works() {
        match ask(format!("{id}-{}", work.name), work.prompt.clone()).await {
            Ok(review) => {
                cost = add_money(cost, review.cost_usd);
                if !work.is_judged_well(&review.verdict) {
                    calibration::remember(reviewer, false);
                    return (false, cost);
                }
            }
            Err(review) => return (false, add_money(cost, review.cost_usd)),
        }
    }
    calibration::remember(reviewer, true);
    (true, cost)
}

/// Says in the thread that another model takes the review, and why.
async fn say_next_reviewer(
    state: &AppState,
    run_id: Uuid,
    id: &str,
    index: usize,
    from: &AgentLaunch,
    to: &AgentLaunch,
    review: &ReviewOutcome,
) {
    let event = SwarmEvent::ModelDowngraded {
        task_id: id.to_string(),
        attempt: index as u32 + 2,
        from: from.model.clone(),
        to: to.model.clone().unwrap_or_default(),
        reason: truncate_chars(&review.verdict.notes.join(" "), 200),
    };
    if let Ok(payload) = serde_json::to_value(&event) {
        let _ = state
            .swarm
            .append_event(
                run_id,
                "swarm".to_string(),
                "swarm_event".to_string(),
                payload,
            )
            .await;
    }
}

/// Asks one reviewer. `Ok` is a verdict, good or bad; `Err` is a review that did not happen.
#[allow(clippy::too_many_arguments)]
async fn ask_reviewer(
    state: &AppState,
    run_id: Uuid,
    organization: Uuid,
    project_id: Uuid,
    task_id: Uuid,
    order: &Order,
    repo: &str,
    worktrees: &Path,
    branch: &str,
    id: &str,
    prompt: &str,
    reviewer: &AgentLaunch,
) -> Result<ReviewOutcome, ReviewOutcome> {
    let name = reviewer_name(reviewer);
    let task = PlannedTask {
        id: id.to_string(),
        prompt: prompt.to_string(),
        owned_paths: Vec::new(),
        depends_on: Vec::new(),
        launch: Some(reviewer.clone()),
        verify: None,
        read_only: true,
    };
    let review_task_ids = BTreeMap::from([(task.id.clone(), task_id)]);
    let review_sink = Arc::new(ControlPlaneOutputSink::new(
        state.tool_outputs.clone(),
        organization,
        project_id,
        run_id,
        review_task_ids,
        Some(task_id),
    ));
    let engine = SwarmEngine::new(
        state.runtime.clone(),
        WorktreeManager::new(repo, worktrees).with_flat_prefix(run_branch_prefix("review", run_id)),
        SwarmConfig {
            max_parallel: 1,
            base_ref: branch.to_string(),
            worker: reviewer.clone(),
            verify_command: None,
            verify_sandbox: true,
            build_host: None,
            max_retries: 0,
            silence_secs: Some(120),
            task_timeout_secs: Some(600),
            inject_guidance: false,
            cleanup_worktrees: false,
            output_limit: 4000,
            board_dir: None,
            prices_path: std::env::var_os("KEPLER_PRICES").map(PathBuf::from),
            cost_warn_usd: std::env::var("KEPLER_COST_WARN_USD")
                .ok()
                .and_then(|value| value.parse().ok()),
            cost_floor_usd: std::env::var("KEPLER_COST_FLOOR_USD")
                .ok()
                .and_then(|value| value.parse().ok()),
            spend_limit: None,
        },
    )
    .with_owner(organization, project_id)
    .with_output_sink(review_sink)
    .with_output_kind(OutputKind::Review);
    let plan = SwarmPlan {
        goal: format!("review: {}", order.goal),
        tasks: vec![task],
    };
    let engine_token = state.run_engines.register(run_id, engine.clone());
    if run_is_stopped(state, run_id).await {
        state.run_engines.unregister(run_id, engine_token);
        drop(engine);
        return Err(failed_review(&name, "the run was stopped"));
    }
    let forward = forward_swarm_events(state, run_id, engine.subscribe(), true);

    let outcome = match engine.run(plan).await {
        Ok(report) => match report.tasks.first() {
            Some(review) if review.succeeded() => {
                let full_output = match review.worker_output_id.as_deref() {
                    Some(handle) => state
                        .tool_outputs
                        .full_content(organization, handle)
                        .await
                        .ok()
                        .flatten()
                        .unwrap_or_else(|| review.worker_output.clone()),
                    None => review.worker_output.clone(),
                };
                match parse_verdict(&full_output) {
                    Some(verdict) => Ok(ReviewOutcome {
                        verdict,
                        reviewer: name,
                        cost_usd: review.cost_usd,
                        answered: true,
                    }),
                    None => Err(ReviewOutcome {
                        cost_usd: review.cost_usd,
                        ..failed_review(
                            &name,
                            "the reviewer did not answer OK, or FAIL with a reason, so there is no verdict",
                        )
                    }),
                }
            }
            Some(review) => Err(ReviewOutcome {
                cost_usd: review.cost_usd,
                ..failed_review(&name, summary_for(review))
            }),
            None => Err(failed_review(&name, "the review engine returned no report")),
        },
        Err(error) => Err(failed_review(&name, error.to_string())),
    };
    state.run_engines.unregister(run_id, engine_token);
    drop(engine);
    let _ = forward.await;
    outcome
}

/// What the board of a run shows of an order: what was asked and of whom. Never the launch settings of
/// the worker: they hold keys.
fn order_sent(assignment: &Assignment) -> serde_json::Value {
    let order = &assignment.order;
    serde_json::json!({
        "task_id": assignment.dispatched.task_id,
        "name": assignment.plan_id,
        "worker": launch_label(&assignment.worker),
        "goal": order.goal,
        "files": order.files,
        "read": order.read,
        "steps": order.steps,
        "check": order.check,
    })
}

/// Persists the engine's events on the run stream. The review forwards only downgrades: its
/// worker lifecycle is already reported by the review event.
fn forward_swarm_events(
    state: &AppState,
    run_id: Uuid,
    mut events: tokio::sync::broadcast::Receiver<SwarmEvent>,
    only_downgrades: bool,
) -> tokio::task::JoinHandle<()> {
    let state = state.clone();
    tokio::spawn(async move {
        loop {
            match events.recv().await {
                Ok(event) => {
                    if only_downgrades && !matches!(event, SwarmEvent::ModelDowngraded { .. }) {
                        continue;
                    }
                    if let Ok(payload) = serde_json::to_value(&event) {
                        let _ = state
                            .swarm
                            .append_event(
                                run_id,
                                "swarm".to_string(),
                                "swarm_event".to_string(),
                                payload,
                            )
                            .await;
                    }
                }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            }
        }
    })
}

fn failed_review(reviewer: &str, reason: impl Into<String>) -> ReviewOutcome {
    ReviewOutcome {
        verdict: ReviewVerdict {
            ok: false,
            score: None,
            notes: vec![reason.into()],
        },
        reviewer: reviewer.to_string(),
        cost_usd: None,
        answered: false,
    }
}

fn add_money(left: Option<f64>, right: Option<f64>) -> Option<f64> {
    match (left, right) {
        (Some(left), Some(right)) => Some(left + right),
        (left, None) => left,
        (None, right) => right,
    }
}

fn truncate_chars(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        text.to_string()
    } else {
        text.chars().take(max).collect()
    }
}

/// `evidence_records.test_report` stays a bounded preview and handle reference, never full output.
fn bounded_test_report(result: &TaskReport) -> String {
    let mut report = result.worker_output.clone();
    if let Some(verify) = &result.verify_output {
        if !report.is_empty() {
            report.push('\n');
        }
        report.push_str("verify:\n");
        report.push_str(verify);
    }
    truncate_chars(&report, 8000)
}

/// Where a report's answer starts in a task summary; the card reads everything after it.
const REPORT_MARK: &str = "; report: ";

/// The worker's answer for a report order: the end of its output, where a CLI writes what it
/// found, without colour codes or the handle line, cut at the start of a line and bounded so the
/// summary stays a summary.
fn report_answer(worker_output: &str) -> String {
    const LIMIT: usize = 1500;
    let mut clean = String::with_capacity(worker_output.len());
    let mut chars = worker_output.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' && chars.peek() == Some(&'[') {
            for next in chars.by_ref() {
                if next.is_ascii_alphabetic() {
                    break;
                }
            }
        } else {
            clean.push(c);
        }
    }
    let text = clean
        .lines()
        .filter(|line| !line.trim_start().starts_with("[output "))
        .collect::<Vec<_>>()
        .join("\n");
    let text = text.trim();
    let total = text.chars().count();
    if total <= LIMIT {
        return text.to_string();
    }
    let tail: String = text.chars().skip(total - LIMIT).collect();
    match tail.split_once('\n') {
        Some((_, rest)) if !rest.trim().is_empty() => rest.trim().to_string(),
        _ => tail,
    }
}

fn summary_for(result: &TaskReport) -> String {
    match &result.outcome {
        TaskOutcome::Succeeded => format!(
            "succeeded; exit_code={:?}; branch={:?}; files={:?}; models={:?}; cost_usd={:?}",
            result.exit_code, result.branch, result.changed_files, result.models, result.cost_usd
        ),
        TaskOutcome::Failed(reason) => format!(
            "failed: {reason}; exit_code={:?}; models={:?}",
            result.exit_code, result.models
        ),
        TaskOutcome::Skipped(reason) => format!("skipped: {reason}"),
        TaskOutcome::Cancelled => "cancelled".to_string(),
    }
}

fn empty_report(outcome: TaskOutcome) -> TaskReport {
    TaskReport {
        task_id: String::new(),
        outcome,
        attempts: 0,
        branch: None,
        worktree_path: None,
        changed_files: Vec::new(),
        exit_code: None,
        models: Vec::new(),
        commit_sha: None,
        verify_exit_code: None,
        unproven: None,
        input_tokens: None,
        output_tokens: None,
        cost_usd: None,
        duration_ms: 0,
        worker_output: String::new(),
        worker_output_id: None,
        worker_output_bytes: 0,
        worker_output_truncated: false,
        verify_output: None,
        verify_output_id: None,
        verify_output_bytes: 0,
        verify_output_truncated: false,
    }
}

async fn record_failure(state: &AppState, run_id: Uuid, assignment: &Assignment, summary: &str) {
    record_status(
        state,
        run_id,
        assignment,
        "failed",
        summary,
        &empty_report(TaskOutcome::Failed(summary.to_string())),
    )
    .await;
}

/// The model the task's first attempt ran with, as `runtime/model`. The launch's runtime is the
/// same for every entry of a chain because `worker_chain` refuses mixed runtimes.
fn worker_model_key(worker: &AgentLaunch, result: &TaskReport) -> String {
    match result
        .models
        .first()
        .map(|model| model.trim())
        .filter(|model| !model.is_empty())
    {
        Some(model) => format!("{}/{model}", worker.runtime),
        None => launch_label(worker),
    }
}

/// The routing row written for one finished task.
#[derive(Debug, Clone, PartialEq)]
struct TaskOutcomeRow {
    worker_model: String,
    attempts: i32,
    verify_exit_code: Option<i32>,
    verify_passed: bool,
    passed_first_attempt: bool,
    seconds: f64,
    cost_usd: Option<f64>,
}

fn task_outcome_row(worker: &AgentLaunch, result: &TaskReport) -> TaskOutcomeRow {
    let verify_passed = result.verify_exit_code == Some(0) && result.commit_sha.is_some();
    TaskOutcomeRow {
        worker_model: worker_model_key(worker, result),
        attempts: result.attempts as i32,
        verify_exit_code: result.verify_exit_code,
        verify_passed,
        passed_first_attempt: verify_passed && result.attempts <= 1,
        seconds: result.duration_ms as f64 / 1000.0,
        cost_usd: result.cost_usd,
    }
}

async fn record_status(
    state: &AppState,
    run_id: Uuid,
    assignment: &Assignment,
    status: &str,
    summary: &str,
    result: &TaskReport,
) {
    let dispatched = &assignment.dispatched;
    if let Err(error) = state
        .swarm
        .update_task(
            dispatched.task_id,
            status.to_string(),
            Some(summary.to_string()),
        )
        .await
    {
        tracing::warn!(%error, task = %dispatched.task_id, status, "failed to record the task outcome");
    }
    announce(state, run_id).await;

    // Mirror the terminal outcome onto the board card this task was launched with (R4c);
    // the sync itself fires any card-triggered routines for the moved card. Spawned so
    // the dispatch future does not cycle through the routine launcher back into dispatch.
    if matches!(status, "done" | "failed") {
        let sync_state = state.clone();
        let task_id = dispatched.task_id;
        tokio::spawn(async move {
            if let Err(error) = crate::project_cards::sync_card_for_task(&sync_state, task_id).await
            {
                tracing::warn!(%error, task = %task_id, "failed to sync the task card");
            }
        });
    }

    // The attempt records what the worker did: done when it succeeded, regardless of the review
    // that follows, so the exit code on the attempt is the worker's.
    if let Some(attempt_id) = assignment.attempt_id {
        let outcome = if result.succeeded() { "done" } else { "failed" };
        if let Err(error) = attempts::finish(&state.db, attempt_id, outcome, result.exit_code).await
        {
            tracing::warn!(%error, %attempt_id, "failed to close the task attempt");
        }
    }

    // The routing row stores what this task cost in time, money and first-attempt success.
    let row = task_outcome_row(&assignment.worker, result);
    if let Err(error) = state
        .swarm
        .record_task_outcome(
            dispatched.task_id,
            &row.worker_model,
            row.attempts,
            row.verify_exit_code,
            row.verify_passed,
            row.passed_first_attempt,
            row.seconds,
            row.cost_usd,
            &role_key(&assignment.order),
        )
        .await
    {
        tracing::warn!(%error, task = %dispatched.task_id, "failed to record the task model outcome");
    }

    let _ = state
        .swarm
        .append_event(
            run_id,
            dispatched.agent.clone(),
            "task_dispatched".to_string(),
            serde_json::json!({
                "task_id": dispatched.task_id,
                "status": status,
                "exit_code": result.exit_code,
                "changed_files": result.changed_files,
                "models": result.models,
                "commit_sha": result.commit_sha,
                "unproven": summary.contains(crate::evidence_stages::UNPROVEN_MARK),
                "summary": summary,
            }),
        )
        .await;
}

async fn run_is_stopped(state: &AppState, run_id: Uuid) -> bool {
    state
        .swarm
        .get_run(run_id)
        .await
        .ok()
        .flatten()
        .is_some_and(|run| run.status == "stopped")
}

pub(super) async fn finish_run(
    state: &AppState,
    run_id: Uuid,
    failed: bool,
    unproven: usize,
    spent_usd: Option<f64>,
) {
    // A stop requested while the workers ran wins over whatever the engine reports afterwards.
    let stopped = run_is_stopped(state, run_id).await;
    let status = if stopped {
        "stopped"
    } else if failed {
        "failed"
    } else {
        "done"
    };
    if !stopped {
        if let Err(error) = state.swarm.update_run(run_id, status.to_string(), 0).await {
            tracing::warn!(%error, %run_id, "failed to record the run outcome");
        }
    }
    let _ = state
        .swarm
        .append_event(
            run_id,
            "orchestrator".to_string(),
            "run_finished".to_string(),
            serde_json::json!({ "status": status, "unproven": unproven, "cost_usd": spent_usd }),
        )
        .await;
    announce(state, run_id).await;
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_cost_limit_of_an_agent_reaches_the_tool_that_takes_one() {
        let own = vec!["--max-budget-usd=3".to_string()];
        assert_eq!(
            with_cost_limit("claude_code", vec![], 2.5),
            ["--max-budget-usd", "2.5"]
        );
        assert_eq!(with_cost_limit("claude_code", own.clone(), 2.5), own);
        assert!(with_cost_limit("opencode", vec![], 2.5).is_empty());
    }

    #[test]
    fn accepted_work_built_on_refused_work_is_not_saved() {
        let names = |ids: &[&str]| ids.iter().map(|id| id.to_string()).collect::<Vec<_>>();
        let accepted: BTreeMap<String, String> = ["a", "c", "d"]
            .map(|id| (id.to_string(), format!("work/{id}")))
            .into();
        // `b` was refused, `c` was built on it and `d` on `c`.
        let needs = [
            ("a", names(&[])),
            ("c", names(&["b"])),
            ("d", names(&["c"])),
        ]
        .map(|(id, needs)| (id.to_string(), needs))
        .into();
        let left = stands_alone(accepted, &needs);
        assert_eq!(left.into_keys().collect::<Vec<_>>(), ["a"]);
    }

    #[test]
    fn the_chosen_model_leads_and_the_configured_ones_stay_behind_it() {
        let chain = || worker_chain("opencode/a/one,opencode/b/two").expect("chain");
        let led = led_by(chain(), Some("opencode/b/two"));
        assert_eq!(led.model.as_deref(), Some("b/two"));
        assert_eq!(led.fallbacks, ["a/one"]);
        let led = led_by(chain(), Some("opencode/c/three"));
        assert_eq!(led.model.as_deref(), Some("c/three"));
        assert_eq!(led.fallbacks, ["a/one", "b/two"]);
        assert_eq!(led_by(chain(), None), chain());
        assert_eq!(led_by(chain(), Some("claude/opus")), chain());
    }

    #[test]
    fn a_roster_agent_without_a_model_keeps_the_one_the_order_resolved() {
        let registered = launch_for_model("opencode/x/y").expect("launch");
        let unset = AgentLaunch {
            model: None,
            ..registered.clone()
        };
        let from_order = launch_for_model("opencode/openvidia/kimi").expect("launch");
        assert_eq!(
            inherit_model(unset.clone(), Some(&from_order))
                .model
                .as_deref(),
            Some("openvidia/kimi")
        );
        // A model set on the registration wins, and a model of another runtime is never borrowed.
        assert_eq!(
            inherit_model(registered, Some(&from_order))
                .model
                .as_deref(),
            Some("x/y")
        );
        let claude = launch_for_model("claude/sonnet").expect("launch");
        assert_eq!(inherit_model(unset, Some(&claude)).model, None);
    }

    #[test]
    fn auto_resolves_to_the_model_of_the_setting() {
        assert_eq!(
            default_worker(Some(" opencode/x/y ")).as_deref(),
            Ok("opencode/x/y")
        );
        assert!(default_worker(Some(" ")).is_err());
        assert!(default_worker(None).is_err());

        let chain = worker_chain("opencode/a/one, opencode/b/two,").expect("chain");
        assert_eq!(chain.model.as_deref(), Some("a/one"));
        assert_eq!(chain.fallbacks, vec!["b/two".to_string()]);
        assert!(worker_chain("opencode/a/one,claude/sonnet").is_err());
    }

    use super::*;

    fn order(model: &str, files: &[&str]) -> Order {
        Order {
            model: model.to_string(),
            kind: "file".to_string(),
            files: files.iter().map(|file| file.to_string()).collect(),
            read: Vec::new(),
            goal: "Do the thing.".to_string(),
            steps: files
                .iter()
                .map(|file| format!("Create `{file}`."))
                .collect(),
            check: vec!["It exists.".to_string()],
            verify: Some("true".to_string()),
            agent_id: None,
            role: None,
            vertical: None,
        }
    }

    #[test]
    fn the_board_shows_the_order_and_never_the_settings_of_the_worker() {
        let mut worker = launch_for_model("opencode/x/y").expect("launch");
        worker.env.insert("PROVIDER_KEY".into(), "hidden".into());
        let sent = order_sent(&Assignment {
            dispatched: DispatchedTask {
                task_id: Uuid::from_u128(1),
                order_index: 0,
                title: "Do the thing.".into(),
                agent: "auto".into(),
                plan_not_run: true,
                code_reported_done: false,
                test_verified: false,
            },
            plan_id: "a".into(),
            order: order("auto", &["a.rs"]),
            worker,
            attempt_id: None,
            save: false,
        });
        assert_eq!(sent["name"], "a");
        assert_eq!(sent["worker"], "opencode/x/y");
        assert_eq!(sent["files"], serde_json::json!(["a.rs"]));
        assert_eq!(sent["task_id"], Uuid::from_u128(1).to_string());
        assert!(!sent.to_string().contains("hidden"));
    }

    #[test]
    fn the_role_of_an_order_is_its_vertical_then_its_kind() {
        let mut ordered = order("auto", &["a.rs"]);
        assert_eq!(role_key(&ordered), "file");
        ordered.vertical = Some(" V02-Backend ".to_string());
        assert_eq!(role_key(&ordered), "v02-backend");
        ordered.vertical = Some("  ".to_string());
        assert_eq!(role_key(&ordered), "file");
    }

    fn history(model: &str, org: (u64, u64), project: (u64, u64)) -> RoleModelHistory {
        RoleModelHistory {
            model: model.to_string(),
            organization_tasks: org.0,
            organization_passed: org.1,
            project_tasks: project.0,
            project_passed: project.1,
        }
    }

    #[test]
    fn a_role_uses_the_project_numbers_once_the_project_has_enough_of_them() {
        let rows = vec![
            history("opencode/a", (20, 2), (2, 2)),
            history("opencode/b", (20, 18), (1, 0)),
        ];
        let records = role_records(&rows);
        let a = records.iter().find(|r| r.model == "opencode/a").expect("a");
        let b = records.iter().find(|r| r.model == "opencode/b").expect("b");
        // Three tasks of this role in the project: its own numbers decide, not the organization's.
        assert_eq!((a.passed_first_attempt, a.other), (2, 0));
        assert_eq!((b.passed_first_attempt, b.other), (0, 1));
    }

    #[test]
    fn a_role_the_project_has_barely_tried_borrows_the_organization_numbers() {
        let rows = vec![
            history("opencode/a", (20, 2), (1, 1)),
            history("opencode/b", (20, 18), (1, 1)),
        ];
        let records = role_records(&rows);
        let a = records.iter().find(|r| r.model == "opencode/a").expect("a");
        let b = records.iter().find(|r| r.model == "opencode/b").expect("b");
        assert_eq!((a.passed_first_attempt, a.other), (2, 18));
        assert_eq!((b.passed_first_attempt, b.other), (18, 2));
    }

    #[test]
    fn a_role_without_any_history_gives_no_records() {
        assert!(role_records(&[]).is_empty());
        assert!(role_records(&[history("opencode/a", (0, 0), (0, 0))]).is_empty());
    }

    #[test]
    fn branch_prefixes_are_scoped_to_the_run() {
        let first = Uuid::from_u128(0x1111_2222_3333_4444_5555_6666_7777_8888);
        let second = Uuid::from_u128(0x9999_aaaa_bbbb_cccc_dddd_eeee_ffff_0000);

        assert_eq!(run_branch_prefix("work", first), "work/11112222");
        assert_ne!(
            run_branch_prefix("work", first),
            run_branch_prefix("work", second)
        );
        assert_eq!(run_branch_prefix("review", first), "review/11112222");
    }

    #[test]
    fn maps_a_model_line_to_the_cli_that_runs_it() {
        let launch =
            launch_for_order(&order("opencode/opencode/nemotron-3-nano", &["src/a.rs"])).unwrap();
        assert_eq!(launch.runtime, "opencode");
        assert_eq!(launch.command, "opencode");
        assert_eq!(
            launch.model.as_deref(),
            Some("opencode/nemotron-3-nano"),
            "the runtime is the first segment; OpenCode receives the provider-qualified id"
        );

        let claude = launch_for_order(&order("claude/sonnet", &["src/a.rs"])).unwrap();
        assert_eq!(claude.runtime, "claude_code");
        assert_eq!(claude.command, "claude");

        assert!(launch_for_order(&order("opencode", &["src/a.rs"])).is_err());
        assert!(launch_for_order(&order("nope/x", &["src/a.rs"])).is_err());
    }

    #[test]
    fn a_report_answer_is_the_clean_end_of_the_output() {
        let output = "\u{1b}[0m> build\nsearching\n\u{1b}[0m$ \u{1b}[0mfind .\nThere are 42 Rust files.\n- core: 30\n[output out_abc123: 40 B; retrieve/search by id]";
        assert_eq!(
            report_answer(output),
            "> build\nsearching\n$ find .\nThere are 42 Rust files.\n- core: 30"
        );
        assert_eq!(
            report_answer("[output out_abc123: 0 B; retrieve/search by id]"),
            ""
        );
        let long = format!("{}\nthe answer\nsecond line", "noise line\n".repeat(400));
        let answer = report_answer(&long);
        assert!(answer.chars().count() <= 1500, "{}", answer.chars().count());
        assert!(answer.ends_with("the answer\nsecond line") && answer.starts_with("noise line"));
    }

    #[test]
    fn a_worker_that_failed_or_was_skipped_cannot_be_done() {
        let failed = TaskReport {
            task_id: "a".to_string(),
            outcome: TaskOutcome::Failed("exit code 1".to_string()),
            attempts: 1,
            branch: None,
            worktree_path: None,
            changed_files: Vec::new(),
            exit_code: Some(1),
            models: Vec::new(),
            commit_sha: None,
            verify_exit_code: None,
            unproven: None,
            input_tokens: None,
            output_tokens: None,
            cost_usd: None,
            duration_ms: 0,
            worker_output: String::new(),
            worker_output_id: None,
            worker_output_bytes: 0,
            worker_output_truncated: false,
            verify_output: None,
            verify_output_id: None,
            verify_output_bytes: 0,
            verify_output_truncated: false,
        };
        assert!(summary_for(&failed).contains("exit code 1"));
        assert!(!failed.succeeded());
    }

    #[test]
    fn only_a_report_order_becomes_a_read_only_task() {
        let mut report = order("opencode/a", &["src/a.rs"]);
        report.kind = "report".to_string();
        let plan = plan_for_orders("goal", &[report]).expect("valid plan");
        assert!(plan.tasks[0].read_only, "a report changes nothing");

        let plan = plan_for_orders("goal", &[order("opencode/a", &["src/a.rs"])]).expect("plan");
        assert!(
            !plan.tasks[0].read_only,
            "a file order must still change something"
        );
    }

    #[test]
    fn builds_one_task_per_order_and_refuses_overlapping_perimeters() {
        let plan = plan_for_orders(
            "goal",
            &[
                order("opencode/a", &["src/a.rs"]),
                order("claude/sonnet", &["src/b.rs"]),
            ],
        )
        .expect("valid plan");
        assert_eq!(plan.tasks.len(), 2);
        assert_eq!(plan.tasks[0].id, "a");
        assert_eq!(
            plan.tasks[1].launch.as_ref().unwrap().runtime,
            "claude_code",
            "each task keeps the runtime its own order named"
        );
        assert_eq!(
            plan.tasks[0].verify.as_deref(),
            Some("true"),
            "the order's verify command travels with its task"
        );
        assert!(!plan.tasks[0].read_only);

        let overlap = plan_for_orders(
            "goal",
            &[
                order("opencode/a", &["src/lib.rs"]),
                order("opencode/b", &["src"]),
            ],
        );
        assert!(overlap.is_err(), "overlapping perimeters must be refused");

        let duplicate = plan_for_orders(
            "goal",
            &[
                order("opencode/a", &["src/a.rs"]),
                order("opencode/a", &["test/a.rs"]),
            ],
        );
        assert!(duplicate.is_err(), "two tasks cannot share a name");
    }

    #[test]
    fn an_order_without_a_check_or_a_separate_review_order_is_refused() {
        let mut unchecked = order("opencode/a", &["src/a.rs"]);
        unchecked.verify = None;
        assert!(plan_for_orders("goal", &[unchecked]).is_err());

        let mut review = order("opencode/a", &["src/a.rs"]);
        review.kind = "review".to_string();
        let error = plan_for_orders("goal", &[review]).unwrap_err();
        assert!(error.contains("reviewed after its worker"));
    }

    #[test]
    fn a_run_needs_passing_evidence_and_an_ok_review_to_be_done() {
        assert!(may_complete(&CompletionGate {
            passing_evidence: true,
            latest_review_ok: true,
        }));
        assert!(!may_complete(&CompletionGate {
            passing_evidence: true,
            latest_review_ok: false,
        }));
        assert!(!may_complete(&CompletionGate {
            passing_evidence: false,
            latest_review_ok: true,
        }));
    }

    #[test]
    fn routed_chain_prefers_the_model_with_the_better_first_attempt_record() {
        use rand::rngs::StdRng;
        use rand::SeedableRng;

        let records = vec![
            ModelRecord {
                model: "opencode/b/two".to_string(),
                passed_first_attempt: 0,
                other: 20,
            },
            ModelRecord {
                model: "opencode/a/one".to_string(),
                passed_first_attempt: 20,
                other: 0,
            },
        ];
        let mut rng = StdRng::seed_from_u64(7);
        let launch = routed_worker_chain(Some("opencode/b/two,opencode/a/one"), &records, &mut rng)
            .expect("routed chain");
        assert_eq!(launch.runtime, "opencode");
        assert_eq!(launch.model.as_deref(), Some("a/one"));
        assert_eq!(launch.fallbacks, vec!["b/two".to_string()]);

        // No history: every configured model is still in the chain, each exactly once.
        let empty: Vec<ModelRecord> = Vec::new();
        let mut rng = StdRng::seed_from_u64(11);
        let launch = routed_worker_chain(
            Some("opencode/a/one, opencode/b/two, opencode/c/three"),
            &empty,
            &mut rng,
        )
        .expect("chain with no history");
        let mut models = launch.model.clone().into_iter().collect::<Vec<_>>();
        models.extend(launch.fallbacks.clone());
        models.sort();
        assert_eq!(models, vec!["a/one", "b/two", "c/three"]);

        // The same seed gives the same order.
        let mut first_rng = StdRng::seed_from_u64(99);
        let first = routed_worker_chain(
            Some("opencode/a/one,opencode/b/two"),
            &empty,
            &mut first_rng,
        )
        .expect("first");
        let mut second_rng = StdRng::seed_from_u64(99);
        let second = routed_worker_chain(
            Some("opencode/a/one,opencode/b/two"),
            &empty,
            &mut second_rng,
        )
        .expect("second");
        assert_eq!(first.model, second.model);
        assert_eq!(first.fallbacks, second.fallbacks);

        assert!(routed_worker_chain(None, &records, &mut rng).is_err());
    }

    #[test]
    fn a_finished_task_row_carries_model_attempts_verify_seconds_and_cost() {
        let report = || TaskReport {
            task_id: "task".to_string(),
            outcome: TaskOutcome::Succeeded,
            attempts: 1,
            branch: None,
            worktree_path: None,
            changed_files: Vec::new(),
            exit_code: Some(0),
            models: vec!["a/one".to_string()],
            commit_sha: Some("abc".to_string()),
            verify_exit_code: Some(0),
            unproven: None,
            input_tokens: None,
            output_tokens: None,
            cost_usd: Some(0.4),
            duration_ms: 1500,
            worker_output: String::new(),
            worker_output_id: None,
            worker_output_bytes: 0,
            worker_output_truncated: false,
            verify_output: None,
            verify_output_id: None,
            verify_output_bytes: 0,
            verify_output_truncated: false,
        };
        let worker = worker_chain("opencode/a/one,opencode/b/two").expect("chain");
        let mut finished = report();
        let row = task_outcome_row(&worker, &finished);
        assert_eq!(row.worker_model, "opencode/a/one");
        assert_eq!(row.attempts, 1);
        assert_eq!(row.verify_exit_code, Some(0));
        assert!(row.verify_passed);
        assert!(row.passed_first_attempt);
        assert!((row.seconds - 1.5).abs() < f64::EPSILON);
        assert_eq!(row.cost_usd, Some(0.4));

        // Passed on a second attempt: verify passed, but not on the first attempt.
        finished.attempts = 2;
        finished.models = vec!["a/one".to_string(), "b/two".to_string()];
        finished.duration_ms = 4000;
        let row = task_outcome_row(&worker, &finished);
        assert_eq!(row.worker_model, "opencode/a/one");
        assert!(row.verify_passed);
        assert!(!row.passed_first_attempt);
        assert!((row.seconds - 4.0).abs() < f64::EPSILON);

        // A task that never reached verification keeps the launch model label.
        let mut failed = report();
        failed.outcome = TaskOutcome::Failed("silent".to_string());
        failed.attempts = 0;
        failed.commit_sha = None;
        failed.verify_exit_code = None;
        failed.models = Vec::new();
        let row = task_outcome_row(&worker, &failed);
        assert_eq!(row.worker_model, "opencode/a/one");
        assert_eq!(row.attempts, 0);
        assert!(!row.verify_passed);
        assert!(!row.passed_first_attempt);
    }

    #[test]
    fn the_reviewer_is_never_the_model_that_wrote() {
        let worker = worker_chain("opencode/a/one,opencode/b/two,opencode/c/three").unwrap();
        let reviewer = single_launch("opencode/b/two").unwrap();
        let written = ["a/one".to_string(), "b/two".to_string()];

        let chosen = other_than_writer(reviewer.clone(), &worker, &written);
        assert_eq!(chosen.model.as_deref(), Some("c/three"));

        let untouched = other_than_writer(reviewer.clone(), &worker, &written[..1]);
        assert_eq!(untouched.model, reviewer.model);
    }

    #[test]
    fn a_silent_model_does_not_review() {
        let reviewers = worker_chain("opencode/a/one,opencode/b/two,opencode/c/three").unwrap();
        let chosen = that_answer(
            reviewers.clone(),
            &["a/one".to_string(), "c/three".to_string()],
        );
        assert_eq!(chosen.model.as_deref(), Some("b/two"));
        assert!(chosen.fallbacks.is_empty());

        let all = ["a/one", "b/two", "c/three"].map(String::from);
        let nobody_left = that_answer(reviewers.clone(), &all);
        assert_eq!(nobody_left.model, reviewers.model);
        assert_eq!(nobody_left.fallbacks, reviewers.fallbacks);
    }

    #[test]
    fn a_review_asks_three_models_at_most_one_at_a_time() {
        let models = "opencode/a/one,opencode/b/two,opencode/c/three,opencode/d/four";
        let asked = reviewers_in_order(&worker_chain(models).expect("chain"));
        let names: Vec<_> = asked
            .iter()
            .filter_map(|one| one.model.as_deref())
            .collect();
        assert_eq!(names, ["a/one", "b/two", "c/three"]);
        assert!(asked.iter().all(|one| one.fallbacks.is_empty()));
        // The only one there is gets a second chance to answer.
        let alone = reviewers_in_order(&worker_chain("opencode/a/one").expect("chain"));
        assert_eq!(alone.len(), 2);
        assert_eq!(alone[0], alone[1]);
    }
}
