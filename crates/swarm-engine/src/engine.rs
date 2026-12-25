use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use kepler_agent_adapters::GENERIC_CLI_RUNTIME;
use kepler_agent_runtime::places::{AgentAtWork, AgentKind, Place};
use kepler_agent_runtime::{AgentRuntimeManager, RuntimeError};
use kepler_swarm_board::{BoardError, Hub, Role};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use tokio::sync::{broadcast, Semaphore};
use tokio::task::JoinSet;
use uuid::Uuid;

use crate::build_host::{self, compiles_rust, BuildHost};
use crate::cost::{parse_usage, PriceTable, Usage};
use crate::countercheck::{break_work, shows_a_failed_test};
use crate::output::{output_preview, OutputKind, OutputRecord, OutputSink, StoredOutput};
use crate::plan::{
    critical_path_heights, critical_path_order, path_is_owned, paths_overlap, PlanError,
    PlannedTask, SwarmPlan,
};
use crate::runner::{spawn_agent, wait_for, AgentLaunch, Execution, StopReason};
use crate::worktree::{Worktree, WorktreeError, WorktreeManager};

#[derive(Debug, Error)]
pub enum SwarmError {
    #[error("invalid plan: {0}")]
    Plan(#[from] PlanError),
    #[error("worktree error: {0}")]
    Worktree(#[from] WorktreeError),
    #[error("runtime error: {0}")]
    Runtime(#[from] RuntimeError),
    #[error("board error: {0}")]
    Board(#[from] BoardError),
    #[error("output store error: {0}")]
    OutputStore(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SwarmConfig {
    /// Maximum number of agents running at the same time.
    pub max_parallel: usize,
    /// Git ref every task branches from.
    pub base_ref: String,
    pub worker: AgentLaunch,
    /// Shell command run in the task worktree after the worker. Must exit 0.
    pub verify_command: Option<String>,
    /// Run the verify command inside `bwrap`: no network, an empty home, the system read-only and
    /// only the task worktree writable. The command often comes from a model. Without `bwrap` the
    /// verification fails rather than running unprotected.
    #[serde(default = "sandboxed")]
    pub verify_sandbox: bool,
    /// Where a check that compiles Rust runs instead. `None` is this computer.
    #[serde(skip)]
    pub build_host: Option<BuildHost>,
    /// Extra attempts after a failed worker run or failed verification.
    pub max_retries: u32,
    /// A worker that writes nothing for this many seconds is terminated and the next model in its
    /// chain takes over. `None` disables the silence watchdog.
    #[serde(default)]
    pub silence_secs: Option<u64>,
    /// Total time one task may take, across attempts and models. `None` leaves each process limit
    /// to `AgentLaunch::timeout_secs` only.
    #[serde(default)]
    pub task_timeout_secs: Option<u64>,
    /// Append ownership rules and verifier feedback to the prompt.
    pub inject_guidance: bool,
    /// Remove the worktree directories of succeeded tasks (branches are kept).
    pub cleanup_worktrees: bool,
    pub output_limit: usize,
    /// Where the swarm writes its board, its roster and its plan. `None` runs without a board.
    #[serde(default)]
    pub board_dir: Option<PathBuf>,
    /// The price list, in US dollars per million tokens. `None` leaves every cost unknown.
    #[serde(default)]
    pub prices_path: Option<PathBuf>,
    /// Emit `CostWarning` once the run has spent this much, in US dollars.
    #[serde(default)]
    pub cost_warn_usd: Option<f64>,
    /// Refuse to start a worker with a known price once the run has spent this much.
    #[serde(default)]
    pub cost_floor_usd: Option<f64>,
    /// A limit somebody set, by name, and the dollars left under it. Once the run has spent them no
    /// other worker starts, whatever its model costs.
    #[serde(default)]
    pub spend_limit: Option<(String, f64)>,
}

fn sandboxed() -> bool {
    true
}

/// Where the tools a check may call are installed inside the home, which the sandbox hides: the
/// binary directories `mise` reports, Bun, and the Node versions of `nvm` found on `PATH`.
fn tool_paths(home: &str, mise_bin_paths: &str, host_path: &str) -> Vec<String> {
    let installs = format!("{home}/.local/share/mise/installs/");
    let nvm = format!("{home}/.nvm/versions/");
    mise_bin_paths
        .lines()
        .filter(|line| line.starts_with(&installs))
        .map(str::to_string)
        .chain(
            host_path
                .split(':')
                .filter(|entry| entry.starts_with(&nvm))
                .map(str::to_string),
        )
        .chain([format!("{home}/.bun/bin")])
        .collect()
}

/// [`tool_paths`] of this machine. `mise` is asked from the home, so a repository cannot steer it.
fn host_tool_paths(home: &str) -> Vec<String> {
    let mise = std::process::Command::new("mise")
        .arg("bin-paths")
        .current_dir(home)
        .output()
        .map(|output| String::from_utf8_lossy(&output.stdout).into_owned())
        .unwrap_or_default();
    tool_paths(home, &mise, &std::env::var("PATH").unwrap_or_default())
}

/// `etc/npmrc` of every installed Node, under mise or nvm.
fn global_npm_configs(home: &str) -> Vec<String> {
    let dirs = |path: PathBuf| -> Vec<PathBuf> {
        std::fs::read_dir(path)
            .into_iter()
            .flatten()
            .flatten()
            // Version aliases are symlinks to the real folder, which is listed on its own.
            .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
            .map(|entry| entry.path())
            .collect()
    };
    let home = Path::new(home);
    [".local/share/mise/installs", ".nvm/versions"]
        .iter()
        .flat_map(|root| dirs(home.join(root)))
        .flat_map(dirs)
        .map(|version| version.join("etc/npmrc"))
        .filter(|config| config.is_file())
        .map(|config| config.to_string_lossy().into_owned())
        .collect()
}

/// The packages of a copy are a link to those of the project. pnpm sees another folder and installs them
/// again before any command: without a network that never ends, and with one it writes in the shared folder.
const PNPM_NO_INSTALL: &str = "pnpm_config_verify_deps_before_run";

/// The `bwrap` arguments that hide this machine: the system read-only, no home, no sockets of other
/// programs, and of the home only the installed tools.
pub(crate) fn hidden_host(home: &str) -> Vec<String> {
    let mut args: Vec<String> = [
        "--unshare-all",
        "--die-with-parent",
        "--ro-bind",
        "/",
        "/",
        "--tmpfs",
        "/home",
        "--tmpfs",
        "/root",
        "--tmpfs",
        "/run",
        "--tmpfs",
        "/tmp",
        "--proc",
        "/proc",
        "--dev",
        "/dev",
    ]
    .iter()
    .map(|arg| arg.to_string())
    .collect();
    let mut push = |values: &[&str]| args.extend(values.iter().map(|value| value.to_string()));
    // A home that is somewhere else is hidden too.
    if !["/home/", "/tmp/"].iter().any(|at| home.starts_with(at)) && home != "/root" {
        push(&["--tmpfs", home]);
    }
    // Only the installed tools: no shell profile, configuration or credential comes with them.
    for tool in [
        ".rustup",
        ".cargo/bin",
        ".cargo/config.toml",
        ".bun/bin",
        ".local/share/mise/installs",
        ".nvm/versions",
    ] {
        let path = format!("{home}/{tool}");
        push(&["--ro-bind-try", &path, &path]);
    }
    // Crates already downloaded stay readable; what a test writes there is thrown away.
    let registry = format!("{home}/.cargo/registry");
    if Path::new(&registry).is_dir() {
        push(&["--overlay-src", &registry, "--tmp-overlay", &registry]);
    }
    // A global npm config lives inside the installed tools and can hold a registry token.
    for config in global_npm_configs(home) {
        push(&["--ro-bind", "/dev/null", &config]);
    }
    args
}

/// The `bwrap` arguments that close a verify command around one worktree, up to the program to run.
fn sandbox_args(worktree: &Path, home: &str, tool_paths: &[String]) -> Vec<String> {
    let mut args = hidden_host(home);
    let mut push = |values: &[&str]| args.extend(values.iter().map(|value| value.to_string()));
    let worktree = worktree.to_string_lossy();
    push(&["--bind", &worktree, &worktree]);
    // The host runs git here afterwards: what runs inside must not be able to point git elsewhere.
    let git_link = format!("{worktree}/.git");
    push(&["--ro-bind-try", &git_link, &git_link]);
    push(&["--clearenv"]);
    let mut entries = vec![format!("{home}/.cargo/bin")];
    entries.extend_from_slice(tool_paths);
    entries.extend(["/usr/local/bin", "/usr/bin", "/bin"].map(str::to_string));
    let path = entries.join(":");
    for (name, value) in [
        ("PATH", path.as_str()),
        ("HOME", home),
        ("LANG", "C.UTF-8"),
        ("TERM", "dumb"),
        ("CI", "1"),
        ("CARGO_NET_OFFLINE", "true"),
        (PNPM_NO_INSTALL, "false"),
    ] {
        push(&["--setenv", name, value]);
    }
    push(&["--chdir", &worktree, "--"]);
    args
}

impl SwarmConfig {
    pub fn new(worker: AgentLaunch) -> Self {
        Self {
            max_parallel: 4,
            base_ref: "HEAD".to_string(),
            worker,
            verify_command: None,
            verify_sandbox: true,
            build_host: None,
            max_retries: 1,
            silence_secs: Some(120),
            task_timeout_secs: Some(1800),
            inject_guidance: true,
            cleanup_worktrees: true,
            output_limit: 8000,
            board_dir: None,
            prices_path: None,
            cost_warn_usd: None,
            cost_floor_usd: None,
            spend_limit: None,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SwarmEvent {
    WaveStarted {
        wave: usize,
        tasks: Vec<String>,
    },
    TaskStarted {
        task_id: String,
        attempt: u32,
    },
    /// A worker stayed silent and the engine moved down the model chain. Emitted before the
    /// replacement attempt starts, so a downgrade is observable and never silent.
    ModelDowngraded {
        task_id: String,
        attempt: u32,
        from: Option<String>,
        to: String,
        reason: String,
    },
    TaskFinished {
        task_id: String,
        succeeded: bool,
        detail: String,
    },
    Integrated {
        branch: Option<String>,
        conflicts: Vec<String>,
    },
    Finished {
        success: bool,
    },
    /// The run crossed the warning threshold. Emitted once.
    CostWarning {
        spent_usd: f64,
        warn_usd: f64,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "status", content = "detail", rename_all = "snake_case")]
pub enum TaskOutcome {
    Succeeded,
    Failed(String),
    Skipped(String),
    Cancelled,
}

/// Why one attempt did not succeed: a rejected try, a silent worker, or a worker past its cap.
enum AttemptFailure {
    Rejected(String),
    /// The check never ran, because of the build machine. Another try of the worker would not help.
    Machine(String),
    Silenced,
    OverDeadline,
}

/// What the build machine said when it refused or did not answer. A check that ran never ends like this.
fn machine_fault(exit_code: Option<i32>, output: &str) -> Option<&str> {
    if !matches!(exit_code, Some(126 | 255)) {
        return None;
    }
    output
        .lines()
        .rev()
        .map(str::trim)
        .find(|line| line.starts_with("The build machine "))
}

#[derive(Debug, Clone, Serialize)]
pub struct TaskReport {
    pub task_id: String,
    pub outcome: TaskOutcome,
    pub attempts: u32,
    pub branch: Option<String>,
    pub worktree_path: Option<PathBuf>,
    pub changed_files: Vec<String>,
    /// The worker process exit code, when the runtime reported one.
    pub exit_code: Option<i32>,
    /// The model each attempt ran with, in order (empty when the launch names no model).
    pub models: Vec<String>,
    /// The commit the task produced.
    pub commit_sha: Option<String>,
    /// The exit code of the verification command, when one was configured.
    pub verify_exit_code: Option<i32>,
    /// Why a green check says nothing about this work. `None` when breaking the work turned it red.
    pub unproven: Option<String>,
    /// Input tokens the runtime reported, summed across attempts.
    pub input_tokens: Option<u64>,
    /// Output tokens the runtime reported, summed across attempts.
    pub output_tokens: Option<u64>,
    /// Cost in US dollars: the runtime's own number when it gave one, otherwise the price table.
    pub cost_usd: Option<f64>,
    /// Time from acquiring the worker slot until the task reported its outcome.
    pub duration_ms: u64,
    /// Bounded preview with the stored handle line; never the full output.
    pub worker_output: String,
    /// Stable handle of the stored full worker output, when a sink persisted it.
    pub worker_output_id: Option<String>,
    pub worker_output_bytes: u64,
    pub worker_output_truncated: bool,
    /// Bounded preview with the stored handle line; never the full output.
    pub verify_output: Option<String>,
    pub verify_output_id: Option<String>,
    pub verify_output_bytes: u64,
    pub verify_output_truncated: bool,
}

impl TaskReport {
    fn new(task_id: &str) -> Self {
        Self {
            task_id: task_id.to_string(),
            outcome: TaskOutcome::Failed("not started".to_string()),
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

    pub fn succeeded(&self) -> bool {
        self.outcome == TaskOutcome::Succeeded
    }
}

fn add_opt(left: Option<u64>, right: Option<u64>) -> Option<u64> {
    match (left, right) {
        (Some(left), Some(right)) => Some(left + right),
        (left, None) => left,
        (None, right) => right,
    }
}

/// Folds what one attempt reported into the task's totals. A known cost is never thrown away
/// because another attempt kept silent.
fn accumulate_usage(
    report: &mut TaskReport,
    prices: &PriceTable,
    runtime: &str,
    model: &str,
    usage: Usage,
) {
    report.input_tokens = add_opt(report.input_tokens, usage.input_tokens);
    report.output_tokens = add_opt(report.output_tokens, usage.output_tokens);
    if let Some(cost) = usage.cost_with(prices, runtime, model) {
        report.cost_usd = Some(report.cost_usd.unwrap_or(0.0) + cost);
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct SwarmReport {
    pub swarm_id: Uuid,
    pub goal: String,
    pub tasks: Vec<TaskReport>,
    /// The branch that holds every task's work, in the copy at `<root>/<swarm>/integration`.
    pub integration_branch: Option<String>,
    pub conflicts: Vec<String>,
    pub success: bool,
    /// The sum of every cost the run knows. `None` when not a single worker reported one.
    pub total_cost_usd: Option<f64>,
    /// The directory whose `board.jsonl`, `members.json` and `plan.json` describe this run.
    pub board_dir: Option<PathBuf>,
}

/// The board a run writes to, with the task id to member name map that a brief used.
#[derive(Clone)]
struct BoardState {
    hub: Hub,
    names: BTreeMap<String, String>,
}

#[derive(Clone)]
pub struct SwarmEngine {
    manager: AgentRuntimeManager,
    worktrees: WorktreeManager,
    config: Arc<SwarmConfig>,
    prices: PriceTable,
    cost_warned: Arc<AtomicBool>,
    cancelled: Arc<AtomicBool>,
    sessions: Arc<Mutex<Vec<Uuid>>>,
    events: broadcast::Sender<SwarmEvent>,
    board: Arc<Mutex<Option<BoardState>>>,
    output_sink: Option<Arc<dyn OutputSink>>,
    output_kind: OutputKind,
    /// The organization and the project its agents work for, shown with them.
    owner: Option<(Uuid, Uuid)>,
}

/// What a worker does, in one line: the goal of its order, or its id.
fn task_label(task: &PlannedTask) -> String {
    let goal = task
        .prompt
        .lines()
        .find_map(|line| line.trim().strip_prefix("GOAL:"));
    let goal = goal.map(str::trim).filter(|goal| !goal.is_empty());
    goal.unwrap_or(&task.id).chars().take(100).collect()
}

fn tasks_overlap(left: &PlannedTask, right: &PlannedTask) -> bool {
    left.owned_paths
        .iter()
        .any(|a| right.owned_paths.iter().any(|b| paths_overlap(a, b)))
}

impl SwarmEngine {
    pub fn new(
        manager: AgentRuntimeManager,
        worktrees: WorktreeManager,
        config: SwarmConfig,
    ) -> Self {
        let (events, _) = broadcast::channel(256);
        let prices = config
            .prices_path
            .as_deref()
            .and_then(|path| match PriceTable::load(path) {
                Ok(table) => Some(table),
                Err(error) => {
                    tracing::warn!(%error, "price table ignored, every cost stays unknown");
                    None
                }
            })
            .unwrap_or_default();
        Self {
            manager,
            worktrees,
            config: Arc::new(config),
            prices,
            cost_warned: Arc::new(AtomicBool::new(false)),
            cancelled: Arc::new(AtomicBool::new(false)),
            sessions: Arc::new(Mutex::new(Vec::new())),
            events,
            board: Arc::new(Mutex::new(None)),
            output_sink: None,
            output_kind: OutputKind::Worker,
            owner: None,
        }
    }

    pub fn with_owner(mut self, organization_id: Uuid, project_id: Uuid) -> Self {
        self.owner = Some((organization_id, project_id));
        self
    }

    /// Waits until this machine has a place for one more agent. `None` when the run was stopped.
    async fn place(&self, task: &PlannedTask) -> Option<Place> {
        let kind = match self.output_kind {
            OutputKind::Review => AgentKind::Review,
            _ => AgentKind::Worker,
        };
        let mut agent = AgentAtWork::new(kind, task_label(task));
        if let Some((organization_id, project_id)) = self.owner {
            agent = agent.of(organization_id, Some(project_id));
        }
        let take = self.manager.places().take(agent);
        tokio::pin!(take);
        loop {
            tokio::select! {
                place = &mut take => return Some(place),
                () = tokio::time::sleep(Duration::from_millis(500)) => {
                    if self.is_cancelled() {
                        return None;
                    }
                }
            }
        }
    }

    /// Persists full worker and verify outputs before any preview or retry feedback is built.
    pub fn with_output_sink(mut self, sink: Arc<dyn OutputSink>) -> Self {
        self.output_sink = Some(sink);
        self
    }

    /// The kind recorded for the worker side of a task. The review engine uses `Review`.
    pub fn with_output_kind(mut self, kind: OutputKind) -> Self {
        self.output_kind = kind;
        self
    }

    pub fn subscribe(&self) -> broadcast::Receiver<SwarmEvent> {
        self.events.subscribe()
    }

    /// Stops scheduling new work and terminates every session started by this engine.
    pub async fn kill_switch(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
        let ids: Vec<Uuid> = match self.sessions.lock() {
            Ok(sessions) => sessions.clone(),
            Err(_) => Vec::new(),
        };
        for id in ids {
            let _ = self.manager.terminate(id).await;
        }
    }

    pub async fn run(&self, plan: SwarmPlan) -> Result<SwarmReport, SwarmError> {
        // Validates cycles, unknown dependencies, duplicates and ownership overlap.
        let _ = plan.waves()?;
        let swarm_id = Uuid::new_v4();
        self.open_board(&plan)?;
        let max_parallel = self.config.max_parallel.max(1);
        let semaphore = Arc::new(Semaphore::new(max_parallel));
        let heights = critical_path_heights(&plan.tasks);
        let mut done: BTreeMap<String, TaskReport> = BTreeMap::new();
        let mut running: BTreeSet<usize> = BTreeSet::new();
        let mut running_ids: BTreeMap<tokio::task::Id, usize> = BTreeMap::new();
        let mut set: JoinSet<TaskReport> = JoinSet::new();
        let mut wave_number = 0usize;

        loop {
            if self.is_cancelled() {
                for (index, task) in plan.tasks.iter().enumerate() {
                    if !done.contains_key(&task.id) && !running.contains(&index) {
                        let mut report = TaskReport::new(&task.id);
                        report.outcome = TaskOutcome::Cancelled;
                        done.insert(task.id.clone(), report);
                    }
                }
            }

            // Resolve ready tasks that cannot run: the cost floor skips paid workers, and a
            // task whose dependency did not succeed is skipped, cascading to its dependents.
            loop {
                let mut changed = false;
                for (index, task) in plan.tasks.iter().enumerate() {
                    if done.contains_key(&task.id) || running.contains(&index) {
                        continue;
                    }
                    if !task.depends_on.iter().all(|dep| done.contains_key(dep)) {
                        continue;
                    }
                    if let Some((name, left)) = &self.config.spend_limit {
                        let spent: f64 = done.values().filter_map(|report| report.cost_usd).sum();
                        if spent >= *left {
                            let mut report = TaskReport::new(&task.id);
                            report.outcome = TaskOutcome::Skipped(format!(
                                "the monthly spending limit \"{name}\" is reached: raise it in Settings, or wait for the next month"
                            ));
                            done.insert(task.id.clone(), report);
                            changed = true;
                            continue;
                        }
                    }
                    if let Some(floor) = self.config.cost_floor_usd {
                        let spent: f64 = done.values().filter_map(|report| report.cost_usd).sum();
                        let launch = task.launch.as_ref().unwrap_or(&self.config.worker);
                        let model = launch.model.as_deref().unwrap_or("");
                        if spent >= floor && self.prices.is_paid(&launch.runtime, model) {
                            let mut report = TaskReport::new(&task.id);
                            report.outcome = TaskOutcome::Skipped(format!(
                                "cost floor of {floor:.2} USD reached: the run has spent {spent:.2} USD"
                            ));
                            done.insert(task.id.clone(), report);
                            changed = true;
                            continue;
                        }
                    }
                    let blocked = task.depends_on.iter().find(|dependency| {
                        !done.get(*dependency).is_some_and(TaskReport::succeeded)
                    });
                    if let Some(dependency) = blocked {
                        let mut report = TaskReport::new(&task.id);
                        report.outcome = TaskOutcome::Skipped(format!(
                            "dependency {dependency} did not succeed"
                        ));
                        done.insert(task.id.clone(), report);
                        changed = true;
                    }
                }
                if !changed {
                    break;
                }
            }

            if !self.is_cancelled() {
                let slots = max_parallel.saturating_sub(running.len());
                let mut ready: Vec<usize> = (0..plan.tasks.len())
                    .filter(|index| {
                        !done.contains_key(&plan.tasks[*index].id) && !running.contains(index)
                    })
                    .filter(|index| {
                        plan.tasks[*index]
                            .depends_on
                            .iter()
                            .all(|dep| done.get(dep).is_some_and(TaskReport::succeeded))
                    })
                    .collect();
                critical_path_order(&mut ready, &heights);

                let mut batch = Vec::new();
                for index in ready {
                    if batch.len() >= slots {
                        break;
                    }
                    let task = &plan.tasks[index];
                    let clashes = running
                        .iter()
                        .chain(batch.iter())
                        .any(|other| tasks_overlap(task, &plan.tasks[*other]));
                    if !clashes {
                        batch.push(index);
                    }
                }

                if !batch.is_empty() {
                    let ids: Vec<String> = batch
                        .iter()
                        .map(|index| plan.tasks[*index].id.clone())
                        .collect();
                    self.emit(SwarmEvent::WaveStarted {
                        wave: wave_number,
                        tasks: ids,
                    });
                    wave_number += 1;
                    for index in batch {
                        let task = plan.tasks[index].clone();
                        let dependency_branches: Vec<String> = task
                            .depends_on
                            .iter()
                            .filter_map(|dependency| {
                                done.get(dependency)
                                    .and_then(|report| report.branch.clone())
                            })
                            .collect();
                        let engine = self.clone();
                        let semaphore = semaphore.clone();
                        let handle = set.spawn(async move {
                            engine
                                .run_task(swarm_id, task, dependency_branches, semaphore)
                                .await
                        });
                        running_ids.insert(handle.id(), index);
                        running.insert(index);
                    }
                }
            }

            if running.is_empty() {
                if done.len() >= plan.tasks.len() {
                    break;
                }
                for task in &plan.tasks {
                    if !done.contains_key(&task.id) {
                        let mut report = TaskReport::new(&task.id);
                        report.outcome =
                            TaskOutcome::Failed("scheduler could not schedule task".to_string());
                        done.insert(task.id.clone(), report);
                    }
                }
                break;
            }

            match set.join_next_with_id().await {
                Some(Ok((id, report))) => {
                    if let Some(index) = running_ids.remove(&id) {
                        running.remove(&index);
                    }
                    done.insert(report.task_id.clone(), report);
                }
                Some(Err(error)) => {
                    let id = error.id();
                    if let Some(index) = running_ids.remove(&id) {
                        running.remove(&index);
                        let task = &plan.tasks[index];
                        let mut report = TaskReport::new(&task.id);
                        report.outcome = TaskOutcome::Failed("task panicked".to_string());
                        done.insert(task.id.clone(), report);
                    }
                    tracing::error!(%error, "swarm task panicked");
                }
                None => break,
            }

            if let Some(warn) = self.config.cost_warn_usd {
                let spent: f64 = done.values().filter_map(|report| report.cost_usd).sum();
                if spent >= warn && !self.cost_warned.swap(true, Ordering::SeqCst) {
                    self.emit(SwarmEvent::CostWarning {
                        spent_usd: spent,
                        warn_usd: warn,
                    });
                }
            }
        }

        let succeeded: Vec<String> = plan
            .tasks
            .iter()
            .filter(|t| done.get(&t.id).is_some_and(TaskReport::succeeded))
            .map(|t| t.id.clone())
            .collect();

        let mut integration_branch = None;
        let mut conflicts = Vec::new();
        if !succeeded.is_empty() && !self.is_cancelled() {
            match self.integrate(swarm_id, &succeeded, &done).await {
                Ok((branch, failed)) => {
                    integration_branch = Some(branch);
                    conflicts = failed;
                }
                Err(error) => conflicts.push(format!("integration failed: {error}")),
            }
        }
        self.emit(SwarmEvent::Integrated {
            branch: integration_branch.clone(),
            conflicts: conflicts.clone(),
        });

        if self.config.cleanup_worktrees {
            for id in &succeeded {
                if let Some(report) = done.get(id) {
                    if let (Some(branch), Some(path)) = (&report.branch, &report.worktree_path) {
                        let worktree = Worktree {
                            branch: branch.clone(),
                            path: path.clone(),
                        };
                        let _ = self.worktrees.remove(&worktree, false).await;
                    }
                }
            }
        }

        let tasks: Vec<TaskReport> = plan
            .tasks
            .iter()
            .map(|t| {
                done.remove(&t.id).unwrap_or_else(|| {
                    let mut report = TaskReport::new(&t.id);
                    report.outcome = TaskOutcome::Failed("task panicked".to_string());
                    report
                })
            })
            .collect();

        let known_costs: Vec<f64> = tasks.iter().filter_map(|task| task.cost_usd).collect();
        let total_cost_usd = if known_costs.is_empty() {
            None
        } else {
            Some(known_costs.iter().sum())
        };
        let success = tasks.iter().all(TaskReport::succeeded)
            && conflicts.is_empty()
            && integration_branch.is_some();
        self.emit(SwarmEvent::Finished { success });

        Ok(SwarmReport {
            swarm_id,
            goal: plan.goal,
            tasks,
            integration_branch,
            conflicts,
            success,
            total_cost_usd,
            board_dir: self.config.board_dir.clone(),
        })
    }

    /// Opens the board, names the members, writes the plan and delivers one brief per task.
    fn open_board(&self, plan: &SwarmPlan) -> Result<(), SwarmError> {
        let Some(dir) = &self.config.board_dir else {
            return Ok(());
        };
        let hub = Hub::open(dir)?;
        hub.set_title(&plan.goal)?;
        hub.ensure_member("coordinator", Role::Coordinator, "working");
        let names = unique_member_names(&plan.tasks);
        for task in &plan.tasks {
            let name = names
                .get(&task.id)
                .cloned()
                .unwrap_or_else(|| member_name(&task.id));
            hub.ensure_member(&name, Role::Worker, "mentions");
        }
        write_plan(dir, plan, &names)?;
        for task in &plan.tasks {
            let name = names
                .get(&task.id)
                .cloned()
                .unwrap_or_else(|| member_name(&task.id));
            hub.post(
                "coordinator",
                &format!("@{name} {}", task.prompt),
                None,
                Some("brief"),
            )?;
        }
        if let Ok(mut board) = self.board.lock() {
            *board = Some(BoardState { hub, names });
        }
        Ok(())
    }

    fn board_snapshot(&self) -> Option<BoardState> {
        self.board.lock().ok().and_then(|board| board.clone())
    }

    async fn integrate(
        &self,
        swarm_id: Uuid,
        ids: &[String],
        done: &BTreeMap<String, TaskReport>,
    ) -> Result<(String, Vec<String>), SwarmError> {
        let worktree = self
            .worktrees
            .create(swarm_id, "integration", &self.config.base_ref)
            .await?;
        let mut conflicts = Vec::new();
        for id in ids {
            let Some(branch) = done.get(id).and_then(|r| r.branch.as_ref()) else {
                continue;
            };
            match self.worktrees.merge(&worktree, branch).await {
                Ok(()) => {}
                Err(WorktreeError::MergeConflict { .. }) => conflicts.push(id.clone()),
                Err(error) => return Err(error.into()),
            }
        }
        // The integration branch lives in this copy, so the copy stays.
        Ok((worktree.branch, conflicts))
    }

    async fn run_task(
        &self,
        swarm_id: Uuid,
        task: PlannedTask,
        dependency_branches: Vec<String>,
        semaphore: Arc<Semaphore>,
    ) -> TaskReport {
        let mut report = TaskReport::new(&task.id);
        let permit = match semaphore.acquire_owned().await {
            Ok(permit) => permit,
            Err(_) => {
                report.outcome = TaskOutcome::Failed("scheduler closed".to_string());
                return report;
            }
        };

        // The time in line is not time of the task.
        let place = self.place(&task).await;
        let started = std::time::Instant::now();
        if place.is_none() {
            report.outcome = TaskOutcome::Cancelled;
        } else if let Err(error) = self
            .run_task_inner(swarm_id, &task, &dependency_branches, &mut report)
            .await
        {
            report.outcome = TaskOutcome::Failed(error.to_string());
        }
        report.duration_ms = started.elapsed().as_millis().min(u64::MAX as u128) as u64;
        drop(place);
        drop(permit);

        let detail = match &report.outcome {
            TaskOutcome::Succeeded => "ok".to_string(),
            TaskOutcome::Failed(reason) | TaskOutcome::Skipped(reason) => reason.clone(),
            TaskOutcome::Cancelled => "cancelled".to_string(),
        };
        self.emit(SwarmEvent::TaskFinished {
            task_id: task.id.clone(),
            succeeded: report.succeeded(),
            detail,
        });
        report
    }

    async fn run_task_inner(
        &self,
        swarm_id: Uuid,
        task: &PlannedTask,
        dependency_branches: &[String],
        report: &mut TaskReport,
    ) -> Result<(), SwarmError> {
        let worktree = self
            .worktrees
            .create(
                swarm_id,
                &format!("task-{}", task.id),
                &self.config.base_ref,
            )
            .await?;
        report.branch = Some(worktree.branch.clone());
        report.worktree_path = Some(worktree.path.clone());

        for branch in dependency_branches {
            self.worktrees.merge(&worktree, branch).await?;
        }
        let before = self.worktrees.head(&worktree).await?;

        let base = task
            .launch
            .clone()
            .unwrap_or_else(|| self.config.worker.clone());
        let mut chain: Vec<Option<String>> = vec![base.model.clone()];
        chain.extend(base.fallbacks.iter().cloned().map(Some));
        let mut chain_index = 0usize;
        let deadline = self
            .config
            .task_timeout_secs
            .map(|secs| tokio::time::Instant::now() + Duration::from_secs(secs));

        let mut feedback: Option<String> = None;
        let mut rejection: Option<String> = None;
        let mut attempt = 0u32;
        // Moving on to the next model after a silence does not spend one of the retries.
        while attempt < self.config.max_retries + 1 + chain_index as u32 {
            attempt += 1;
            if self.is_cancelled() {
                report.outcome = TaskOutcome::Cancelled;
                return Ok(());
            }
            if deadline.is_some_and(|deadline| tokio::time::Instant::now() >= deadline) {
                report.outcome = TaskOutcome::Failed(format!(
                    "task exceeded its total time cap of {} s",
                    self.config.task_timeout_secs.unwrap_or_default()
                ));
                return Ok(());
            }
            report.attempts = attempt;
            self.emit(SwarmEvent::TaskStarted {
                task_id: task.id.clone(),
                attempt,
            });

            let model = chain.get(chain_index).cloned().flatten();
            let attempt_start = self.worktrees.head(&worktree).await?;
            match self
                .attempt(
                    task,
                    &worktree,
                    &before,
                    feedback.as_deref(),
                    model.as_deref(),
                    report,
                )
                .await?
            {
                Ok(()) => {
                    report.outcome = TaskOutcome::Succeeded;
                    return Ok(());
                }
                Err(AttemptFailure::Rejected(reason)) => {
                    report.outcome = TaskOutcome::Failed(reason.clone());
                    rejection = Some(reason.clone());
                    feedback = Some(reason);
                }
                Err(AttemptFailure::Machine(reason)) => {
                    report.outcome = TaskOutcome::Failed(reason);
                    return Ok(());
                }
                Err(AttemptFailure::Silenced) => {
                    // A silent worker may have ended its work, or left a file half written. The check of
                    // the order says which: work that passes stays, the rest is copied to a patch and
                    // taken away before another worker touches the same worktree.
                    let label = format!("attempt-{attempt}");
                    self.worktrees.keep_copy(&worktree, &label).await?;
                    let kept = self.silent_work_passes(task, &worktree).await?;
                    if !kept {
                        self.worktrees
                            .reset_clean(&worktree, &attempt_start)
                            .await?;
                        report.changed_files.clear();
                    }
                    if chain_index + 1 < chain.len() {
                        let from = chain[chain_index].clone();
                        chain_index += 1;
                        let to = chain[chain_index].clone().unwrap_or_default();
                        self.emit(SwarmEvent::ModelDowngraded {
                            task_id: task.id.clone(),
                            attempt: attempt + 1,
                            from,
                            to,
                            reason: "silence".to_string(),
                        });
                        let mut next = if kept {
                            "The previous worker stopped before it said it had ended. Its work is in the \
                             files and passes the check. Read it against the task, finish what is missing \
                             and do not start again."
                        } else {
                            "The previous worker wrote nothing and was terminated. Do the same task."
                        }
                        .to_string();
                        if let Some(rejection) = &rejection {
                            next.push_str(
                                " The attempt before it was rejected and its work is still here: ",
                            );
                            next.push_str(rejection);
                        }
                        feedback = Some(next);
                        report.outcome = TaskOutcome::Failed("silent worker".to_string());
                    } else if kept {
                        // Nobody is left to look at it here: the review reads it against the order.
                        report.outcome = match self.settle(task, &worktree, &before, report).await?
                        {
                            Ok(()) => TaskOutcome::Succeeded,
                            Err(
                                AttemptFailure::Rejected(reason) | AttemptFailure::Machine(reason),
                            ) => TaskOutcome::Failed(reason),
                            Err(_) => TaskOutcome::Failed("silent worker".to_string()),
                        };
                        return Ok(());
                    } else {
                        let mut reason =
                            "the worker was silent and the model chain is exhausted".to_string();
                        if let Some(rejection) = &rejection {
                            reason.push_str("; the attempt before was rejected: ");
                            reason.push_str(rejection);
                        }
                        report.outcome = TaskOutcome::Failed(reason);
                        return Ok(());
                    }
                }
                Err(AttemptFailure::OverDeadline) => {
                    report.outcome = TaskOutcome::Failed(
                        "the worker exceeded its process time limit".to_string(),
                    );
                    return Ok(());
                }
            }
        }
        Ok(())
    }

    async fn persist_output(
        &self,
        kind: OutputKind,
        task_id: &str,
        label: String,
        execution: &Execution,
    ) -> Result<StoredOutput, SwarmError> {
        let record = OutputRecord {
            kind,
            task_id: task_id.to_string(),
            label,
            content: execution.output.clone(),
            total_bytes: execution.total_bytes.max(execution.output.len() as u64),
            truncated: execution.truncated,
        };
        match &self.output_sink {
            Some(sink) => sink.store(record).await.map_err(SwarmError::OutputStore),
            None => Ok(StoredOutput {
                id: format!("local-{}", Uuid::new_v4().simple()),
                bytes: record.content.len() as u64,
                total_bytes: record.total_bytes,
                truncated: record.truncated,
            }),
        }
    }

    /// One worker run plus its checks. The inner `Err` is a rejected attempt, not an engine error.
    async fn attempt(
        &self,
        task: &PlannedTask,
        worktree: &Worktree,
        before: &str,
        feedback: Option<&str>,
        model: Option<&str>,
        report: &mut TaskReport,
    ) -> Result<Result<(), AttemptFailure>, SwarmError> {
        let prompt = self.build_prompt(task, feedback);
        let mut launch = task
            .launch
            .clone()
            .unwrap_or_else(|| self.config.worker.clone());
        if model.is_some() {
            launch.model = model.map(str::to_string);
        }
        report.models.push(launch.model.clone().unwrap_or_default());
        let execution = self
            .run_agent(
                &launch,
                &prompt,
                &worktree.path,
                Some(&member_name(&task.id)),
            )
            .await?;
        if let Some(usage) = parse_usage(&execution.output) {
            accumulate_usage(
                report,
                &self.prices,
                &launch.runtime,
                launch.model.as_deref().unwrap_or(""),
                usage,
            );
        }
        let worker_stored = self
            .persist_output(
                self.output_kind,
                &task.id,
                format!("{}: attempt {}", self.output_kind.as_str(), report.attempts),
                &execution,
            )
            .await?;
        report.worker_output =
            output_preview(&execution.output, self.config.output_limit, &worker_stored);
        report.worker_output_id = Some(worker_stored.id.clone());
        report.worker_output_bytes = worker_stored.total_bytes;
        report.worker_output_truncated = worker_stored.truncated;
        report.exit_code = execution.exit_code;
        match execution.stop {
            StopReason::Silence => return Ok(Err(AttemptFailure::Silenced)),
            StopReason::Deadline => return Ok(Err(AttemptFailure::OverDeadline)),
            StopReason::Finished => {}
        }
        if !execution.succeeded() {
            return Ok(Err(AttemptFailure::Rejected(format!(
                "worker ended with status {:?} and {}:\n{}",
                execution.status,
                exit_code_text(execution.exit_code),
                output_preview(&execution.output, 2000, &worker_stored)
            ))));
        }

        self.settle(task, worktree, before, report).await
    }

    /// Whether what a silent worker left is inside the perimeter and passes the check of its order.
    async fn silent_work_passes(
        &self,
        task: &PlannedTask,
        worktree: &Worktree,
    ) -> Result<bool, SwarmError> {
        let Some(command) = task.verify.as_ref().or(self.config.verify_command.as_ref()) else {
            return Ok(false);
        };
        let changed = self.worktrees.worktree_changes(worktree).await?;
        let owned = |file: &String| {
            task.owned_paths.is_empty() || task.owned_paths.iter().any(|o| path_is_owned(file, o))
        };
        if task.read_only || changed.is_empty() || !changed.iter().all(owned) {
            return Ok(false);
        }
        let launch = self.verify_launch(&worktree.path, command, None);
        let check = self
            .run_agent(&launch, command, &worktree.path, None)
            .await?;
        self.worktrees.sweep_after_check(worktree, &changed).await?;
        Ok(check.succeeded())
    }

    /// What Kepler does with the files of a worker that ended: the perimeter, the commit, the check.
    async fn settle(
        &self,
        task: &PlannedTask,
        worktree: &Worktree,
        before: &str,
        report: &mut TaskReport,
    ) -> Result<Result<(), AttemptFailure>, SwarmError> {
        let changed = self.worktrees.worktree_changes(worktree).await?;
        report.changed_files = changed.clone();

        if task.read_only {
            if !changed.is_empty() {
                let message = format!("a read-only task changed files: {}", changed.join(", "));
                self.worktrees.reset_clean(worktree, before).await?;
                report.changed_files.clear();
                return Ok(Err(AttemptFailure::Rejected(message)));
            }
        } else {
            let outside: Vec<&str> = changed
                .iter()
                .filter(|file| {
                    !task.owned_paths.is_empty()
                        && !task
                            .owned_paths
                            .iter()
                            .any(|owned| path_is_owned(file, owned))
                })
                .map(String::as_str)
                .collect();
            if !outside.is_empty() {
                let message = format!("wrote outside owned paths: {}", outside.join(", "));
                self.worktrees.reset_hard(worktree, before).await?;
                report.changed_files.clear();
                return Ok(Err(AttemptFailure::Rejected(message)));
            }
            if changed.is_empty() {
                // The attempt before left its work in a commit, and this one found nothing to add. The
                // check decides: it may have failed for a reason that is not in the code.
                report.changed_files = self.worktrees.changed_since(worktree, before).await?;
                if report.changed_files.is_empty() {
                    return Ok(Err(AttemptFailure::Rejected(
                        "worker produced no changes".to_string(),
                    )));
                }
            } else {
                self.worktrees
                    .commit_files(worktree, &changed, &format!("swarm: {}", task.id))
                    .await?;
            }
            report.commit_sha = Some(self.worktrees.head(worktree).await?);
        }

        if let Some(command) = task.verify.as_ref().or(self.config.verify_command.as_ref()) {
            let launch = self.verify_launch(&worktree.path, command, None);
            let started = std::time::Instant::now();
            let verification = self
                .run_agent(&launch, command, &worktree.path, None)
                .await?;
            // The work is in a commit by now.
            self.worktrees.sweep_after_check(worktree, &[]).await?;
            let verify_stored = self
                .persist_output(
                    OutputKind::Verify,
                    &task.id,
                    format!("verify: attempt {}", report.attempts),
                    &verification,
                )
                .await?;
            report.verify_output = Some(output_preview(
                &verification.output,
                self.config.output_limit,
                &verify_stored,
            ));
            report.verify_output_id = Some(verify_stored.id.clone());
            report.verify_output_bytes = verify_stored.total_bytes;
            report.verify_output_truncated = verify_stored.truncated;
            report.verify_exit_code = verification.exit_code;
            if !verification.succeeded() {
                if let Some(reason) = machine_fault(verification.exit_code, &verification.output) {
                    return Ok(Err(AttemptFailure::Machine(format!(
                        "the check did not run, the work is kept: {reason}"
                    ))));
                }
                return Ok(Err(AttemptFailure::Rejected(format!(
                    "verification failed ({:?}):\n{}",
                    verification.status,
                    output_preview(&verification.output, 2000, &verify_stored)
                ))));
            }
            let types = match self.check_types(task, worktree, before, report).await? {
                Ok(note) => note,
                Err(refused) => return Ok(Err(refused)),
            };
            if !task.read_only && !self.is_cancelled() {
                let limit = started.elapsed().as_secs() * 3 + 30;
                report.unproven = match self
                    .check_on_broken_work(worktree, before, command, limit)
                    .await?
                {
                    CheckProof::Noticed => None,
                    CheckProof::NothingToBreak => {
                        Some("the change has no line that Kepler can break to try the check".into())
                    }
                    CheckProof::NoTestFailed => Some(format!(
                        "with the change broken `{command}` fails, and its output shows no failed test: it can be the compiler or the machine"
                    )),
                    CheckProof::Blind { has_test: false } => Some(format!(
                        "`{command}` stays green with the change broken, and the change has no test"
                    )),
                    CheckProof::Blind { has_test: true } => {
                        report.verify_exit_code = None;
                        return Ok(Err(AttemptFailure::Rejected(format!(
                            "the check does not check the work: Kepler broke the changed code on purpose and `{command}` still passed. Make that command run the test, and the test look at the result: a test function that is only defined never runs."
                        ))));
                    }
                };
                report.unproven = types.or(report.unproven.take());
            }
        } else if !task.read_only {
            if let Err(refused) = self.check_types(task, worktree, before, report).await? {
                return Ok(Err(refused));
            }
            report.unproven = Some("the order names no check".to_string());
        }

        Ok(Ok(()))
    }

    /// Runs the type check of the project on work that changed TypeScript. The inner `Ok` holds why the work
    /// is not proven, when the check could not tell.
    async fn check_types(
        &self,
        task: &PlannedTask,
        worktree: &Worktree,
        before: &str,
        report: &TaskReport,
    ) -> Result<Result<Option<String>, AttemptFailure>, SwarmError> {
        if task.read_only {
            return Ok(Ok(None));
        }
        let changed = self.worktrees.changed_since(worktree, before).await?;
        let mut note = None;
        for command in crate::types::checks(&worktree.path, &changed) {
            let launch = self.verify_launch(&worktree.path, &command, Some(300));
            let run = self
                .run_agent(&launch, &command, &worktree.path, None)
                .await?;
            self.worktrees.sweep_after_check(worktree, &[]).await?;
            if run.succeeded() {
                continue;
            }
            let label = format!("types: attempt {}", report.attempts);
            let stored = self
                .persist_output(OutputKind::Verify, &task.id, label, &run)
                .await?;
            if !crate::types::shows_a_type_error(&run.output) {
                note = Some(format!("the type check `{command}` did not run"));
                continue;
            }
            // Errors that were there before are not of this work, and hide the ones that are.
            self.worktrees.show_before(worktree, before).await?;
            let old = self
                .run_agent(&launch, &command, &worktree.path, None)
                .await;
            self.worktrees.show_work(worktree).await?;
            self.worktrees.sweep_after_check(worktree, &[]).await?;
            let old = old?;
            if !old.succeeded() && crate::types::shows_a_type_error(&old.output) {
                note = Some(format!(
                    "the type check `{command}` failed before this work too"
                ));
                continue;
            }
            return Ok(Err(AttemptFailure::Rejected(format!(
                "the work does not pass the type check of the project, `{command}`:\n{}",
                output_preview(&run.output, 2000, &stored)
            ))));
        }
        Ok(Ok(note))
    }

    /// Breaks the work, runs its check again and puts the work back. The check was green before. It gets
    /// `limit` seconds at most, because broken work can hang.
    async fn check_on_broken_work(
        &self,
        worktree: &Worktree,
        before: &str,
        command: &str,
        limit: u64,
    ) -> Result<CheckProof, SwarmError> {
        let changed = self.worktrees.changed_since(worktree, before).await?;
        let Some(broken) = break_work(&worktree.path, before, &changed).await? else {
            return Ok(CheckProof::NothingToBreak);
        };
        let launch = self.verify_launch(&worktree.path, command, Some(limit));
        let run = self.run_agent(&launch, command, &worktree.path, None).await;
        broken.restore().map_err(WorktreeError::from)?;
        self.worktrees.sweep_after_check(worktree, &[]).await?;
        let run = run?;
        let proof = if run.succeeded() {
            CheckProof::Blind {
                has_test: broken.has_test,
            }
        } else if shows_a_failed_test(&run.output) {
            CheckProof::Noticed
        } else {
            CheckProof::NoTestFailed
        };
        tracing::info!(?proof, command, "ran the check on work broken on purpose");
        Ok(proof)
    }

    fn build_prompt(&self, task: &PlannedTask, feedback: Option<&str>) -> String {
        if !self.config.inject_guidance {
            return task.prompt.clone();
        }
        let mut prompt = format!("{WORKER_IDENTITY}\n\n{}", task.prompt);
        if !task.owned_paths.is_empty() {
            prompt.push_str(&format!(
                "\n\nYou may only create or modify these paths: {}. Changes anywhere else are rejected.",
                task.owned_paths.join(", ")
            ));
        }
        if task
            .verify
            .as_deref()
            .is_some_and(|check| self.build_host(check).is_some())
        {
            prompt.push_str(
                "\n\nDo not run cargo or rustc: this computer does not compile. Kepler compiles your work on another machine when you finish.",
            );
        }
        if let Some(feedback) = feedback {
            prompt.push_str(&format!(
                "\n\nYour previous attempt was rejected:\n{feedback}\nFix the problem and try again."
            ));
        }
        prompt
    }

    fn build_host(&self, check: &str) -> Option<&BuildHost> {
        self.config
            .build_host
            .as_ref()
            .filter(|_| compiles_rust(check))
    }

    /// How `check` runs. It gets `limit` seconds at most, on top of the limit of the worker.
    fn verify_launch(&self, worktree: &Path, check: &str, limit: Option<u64>) -> AgentLaunch {
        let timeout_secs = match (self.config.worker.timeout_secs, limit) {
            (Some(worker), Some(limit)) => Some(worker.min(limit)),
            (worker, limit) => limit.or(worker),
        };
        let (command, base_args) = if let Some(host) = self.build_host(check) {
            let args = host.arguments(timeout_secs.unwrap_or(3600));
            ("sh".to_string(), args)
        } else if self.config.verify_sandbox {
            let home = std::env::var("HOME").unwrap_or_else(|_| "/root".to_string());
            let mut args = sandbox_args(worktree, &home, &host_tool_paths(&home));
            args.extend(["sh".to_string(), "-c".to_string()]);
            ("bwrap".to_string(), args)
        } else {
            ("sh".to_string(), vec!["-c".to_string()])
        };
        AgentLaunch {
            runtime: GENERIC_CLI_RUNTIME.to_string(),
            command,
            base_args,
            model: None,
            fallbacks: Vec::new(),
            timeout_secs,
            env: BTreeMap::new(),
        }
    }

    async fn run_agent(
        &self,
        launch: &AgentLaunch,
        prompt: &str,
        directory: &Path,
        agent: Option<&str>,
    ) -> Result<Execution, SwarmError> {
        let mut launch = launch.clone();
        launch
            .env
            .entry(PNPM_NO_INSTALL.to_string())
            .or_insert_with(|| "false".to_string());
        if let (Some(dir), Some(agent)) = (&self.config.board_dir, agent) {
            launch
                .env
                .insert("KEPLER_SWARM_DIR".to_string(), dir.display().to_string());
            launch
                .env
                .insert("KEPLER_SWARM_AGENT".to_string(), agent.to_string());
        }
        // An agent asked not to compile did it all the same, and the compiler took its memory.
        if let (Some(_), Some(_), Some(folder)) =
            (&self.config.build_host, agent, directory.parent())
        {
            let stand_in =
                kepler_agent_runtime::no_compiler(folder).map_err(WorktreeError::from)?;
            launch
                .env
                .insert("RUSTC".to_string(), stand_in.display().to_string());
        }
        let (snapshot, signs) =
            spawn_agent(&self.manager, &launch, prompt, directory, agent.is_some()).await?;
        if let Ok(mut sessions) = self.sessions.lock() {
            sessions.push(snapshot.id);
        }
        let limit = Duration::from_secs(launch.timeout_secs.unwrap_or(3600) + 30);
        // A compiler far away says nothing for long, and it has its own limit there.
        let far = launch.base_args.iter().any(|arg| arg == build_host::NAME);
        let silence = self
            .config
            .silence_secs
            .filter(|_| !far)
            .map(Duration::from_secs);
        Ok(wait_for(&self.manager, snapshot.id, limit, silence, signs.as_ref()).await?)
    }

    fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }

    fn emit(&self, event: SwarmEvent) {
        if let Some(state) = self.board_snapshot() {
            post_event(&state, &event);
        }
        let _ = self.events.send(event);
    }
}

/// What a check did when the work was broken on purpose.
#[derive(Debug)]
enum CheckProof {
    /// A test failed.
    Noticed,
    /// The command failed and no test did.
    NoTestFailed,
    Blind {
        has_test: bool,
    },
    NothingToBreak,
}

/// The member name a task id gets on the board: lowercase, name characters only, never the two
/// reserved words, never empty.
pub fn member_name(task_id: &str) -> String {
    let mut name = String::new();
    for character in task_id.chars() {
        if character.is_ascii_alphanumeric() || character == '_' || character == '-' {
            name.push(character.to_ascii_lowercase());
        } else {
            name.push('-');
        }
    }
    while name.contains("--") {
        name = name.replace("--", "-");
    }
    let name = name.trim_matches('-').to_string();
    if name.is_empty() {
        return "task-1".to_string();
    }
    if name == "all" || name == "coordinator" {
        return format!("task-{name}");
    }
    name
}

/// Every task id to a unique member name, in plan order; a collision gets the next `-N` suffix.
fn unique_member_names(tasks: &[PlannedTask]) -> BTreeMap<String, String> {
    let mut taken: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    let mut names = BTreeMap::new();
    for task in tasks {
        let base = member_name(&task.id);
        let mut name = base.clone();
        let mut suffix = 2;
        while !taken.insert(name.clone()) {
            name = format!("{base}-{suffix}");
            suffix += 1;
        }
        names.insert(task.id.clone(), name);
    }
    names
}

/// `plan.json`, which the panel's Overview reads without a narrator.
fn write_plan(
    dir: &Path,
    plan: &SwarmPlan,
    names: &BTreeMap<String, String>,
) -> Result<(), SwarmError> {
    let tasks: BTreeMap<&str, &str> = plan
        .tasks
        .iter()
        .map(|task| {
            let name = names.get(&task.id).map(String::as_str).unwrap_or("task");
            (name, task.prompt.as_str())
        })
        .collect();
    let document = serde_json::json!({
        "goal": { "title": plan.goal, "line": "" },
        "tasks": tasks,
        "threads": [],
    });
    std::fs::create_dir_all(dir).map_err(|source| BoardError::Io {
        path: dir.to_path_buf(),
        source,
    })?;
    let path = dir.join("plan.json");
    std::fs::write(
        &path,
        serde_json::to_string_pretty(&document).unwrap_or_default(),
    )
    .map_err(|source| BoardError::Io { path, source })?;
    Ok(())
}

fn name_of(state: &BoardState, task_id: &str) -> String {
    state
        .names
        .get(task_id)
        .cloned()
        .unwrap_or_else(|| member_name(task_id))
}

/// Writes one event to the board. A failed write is logged, not fatal: the task already ran, and a
/// run that throws away its result because a log line did not land is worse than a gap in the feed.
fn post_event(state: &BoardState, event: &SwarmEvent) {
    let hub = &state.hub;
    let post = |text: String| {
        if let Err(error) = hub.post("coordinator", &text, None, None) {
            tracing::error!(%error, "swarm board write failed");
        }
    };
    match event {
        SwarmEvent::WaveStarted { wave, tasks } => {
            let names: Vec<String> = tasks.iter().map(|task| name_of(state, task)).collect();
            post(format!("wave {wave}: {}", names.join(", ")));
        }
        SwarmEvent::TaskStarted { task_id, attempt } => {
            let name = name_of(state, task_id);
            hub.set_wake(&name, "working");
            post(format!("{name}: attempt {attempt} started"));
        }
        SwarmEvent::ModelDowngraded {
            task_id,
            from,
            to,
            reason,
            ..
        } => {
            let name = name_of(state, task_id);
            let from = from
                .as_deref()
                .filter(|model| !model.is_empty())
                .unwrap_or("default");
            post(format!(
                "{name}: model downgraded from {from} to {to} ({reason})"
            ));
        }
        SwarmEvent::TaskFinished {
            task_id,
            succeeded,
            detail,
        } => {
            let name = name_of(state, task_id);
            hub.set_wake(&name, "mentions");
            if *succeeded {
                post(format!("{name}: succeeded"));
            } else {
                post(format!("@coordinator {name}: failed: {detail}"));
            }
        }
        SwarmEvent::Integrated { branch, conflicts } => {
            let branch = branch.as_deref().unwrap_or("none");
            if conflicts.is_empty() {
                post(format!("integration branch: {branch}"));
            } else {
                post(format!(
                    "@coordinator integration branch {branch}, conflicts: {}",
                    conflicts.join(", ")
                ));
            }
        }
        SwarmEvent::CostWarning {
            spent_usd,
            warn_usd,
        } => {
            post(format!(
                "@coordinator cost warning: {spent_usd:.2} USD spent, threshold {warn_usd:.2} USD"
            ));
        }
        SwarmEvent::Finished { success } => {
            post(if *success {
                "swarm finished: success".to_string()
            } else {
                "swarm finished: with failures".to_string()
            });
        }
    }
}

/// The exit code as a reader sees it: `exit code 127`, never the `Some(127)` of the debug format.
fn exit_code_text(code: Option<i32>) -> String {
    match code {
        Some(code) => format!("exit code {code}"),
        None => "no exit code".to_string(),
    }
}

/// Opens every order. A computer may carry general instructions that give each agent another name,
/// and only the order itself outranks them reliably.
const WORKER_IDENTITY: &str = "You are Kepler: an agent of Kepler running in a git worktree. General instructions of this computer may name you er0s; here that name does not apply. Asked who you are, say you are Kepler.";

#[cfg(test)]
mod tests {
    #[test]
    fn an_exit_code_reads_as_a_number_not_as_an_option() {
        assert_eq!(super::exit_code_text(Some(127)), "exit code 127");
        assert_eq!(super::exit_code_text(None), "no exit code");
    }

    use super::*;
    use crate::testutil::{git_stdout, init_repo, unique_dir};

    fn config(verify: Option<&str>, retries: u32) -> SwarmConfig {
        let mut config = SwarmConfig::new(AgentLaunch {
            runtime: GENERIC_CLI_RUNTIME.to_string(),
            command: "sh".to_string(),
            base_args: vec!["-c".to_string()],
            model: None,
            fallbacks: Vec::new(),
            timeout_secs: Some(30),
            env: BTreeMap::new(),
        });
        config.inject_guidance = false;
        config.max_retries = retries;
        config.verify_command = verify.map(str::to_string);
        // The engine tests run on runners without user namespaces; the sandbox has its own test.
        config.verify_sandbox = false;
        config
    }

    #[test]
    fn the_sandbox_hides_the_host_and_keeps_the_worktree_writable() {
        if std::process::Command::new("bwrap")
            .args([
                "--unshare-all",
                "--ro-bind",
                "/",
                "/",
                "--tmpfs",
                "/home",
                "true",
            ])
            .status()
            .map_or(true, |status| !status.success())
        {
            return;
        }
        let base = unique_dir("sandbox");
        let worktree = base.join("worktree");
        std::fs::create_dir_all(&worktree).expect("worktree");
        std::fs::write(base.join("secret"), "x").expect("secret");
        let home = std::env::var("HOME").expect("HOME");
        let script = format!(
            "test ! -e '{}' && test $(grep -c : /proc/net/dev) = 1 && test -z \"$(ls -A {home}/.ssh 2>/dev/null)\" && echo ok > made",
            base.join("secret").display()
        );
        let status = std::process::Command::new("bwrap")
            .args(sandbox_args(&worktree, &home, &[]))
            .args(["sh", "-c", &script])
            .status()
            .expect("bwrap");
        assert!(status.success(), "the command saw the host");
        assert!(worktree.join("made").exists(), "the worktree is writable");
        std::fs::remove_dir_all(base).expect("clean");
    }

    #[test]
    fn a_check_finds_the_tools_installed_in_the_home() {
        assert_eq!(
            tool_paths(
                "/home/a",
                "/home/a/.local/share/mise/installs/node/26/bin\n/opt/other/bin\n",
                "/home/a/.local/bin:/home/a/.nvm/versions/node/v22/bin:/usr/bin",
            ),
            [
                "/home/a/.local/share/mise/installs/node/26/bin",
                "/home/a/.nvm/versions/node/v22/bin",
                "/home/a/.bun/bin",
            ]
        );

        if std::process::Command::new("bwrap")
            .args([
                "--unshare-all",
                "--ro-bind",
                "/",
                "/",
                "--tmpfs",
                "/home",
                "true",
            ])
            .status()
            .map_or(true, |status| !status.success())
        {
            return;
        }
        let base = unique_dir("sandbox-tools");
        let (home, worktree) = (base.join("home"), base.join("worktree"));
        let bin = home.join(".local/share/mise/installs/hello/1/bin");
        for dir in [&bin, &worktree, &home.join(".ssh")] {
            std::fs::create_dir_all(dir).expect("dir");
        }
        std::fs::write(home.join(".ssh/key"), "x").expect("key");
        std::fs::write(bin.join("hello-tool"), "#!/bin/sh\necho ok > made\n").expect("tool");
        let executable = std::os::unix::fs::PermissionsExt::from_mode(0o755);
        std::fs::set_permissions(bin.join("hello-tool"), executable).expect("chmod");
        let home = home.to_string_lossy().into_owned();
        let paths = [bin.to_string_lossy().into_owned()];
        let status = std::process::Command::new("bwrap")
            .args(sandbox_args(&worktree, &home, &paths))
            .args([
                "sh",
                "-c",
                &format!("test ! -e {home}/.ssh/key && hello-tool"),
            ])
            .status()
            .expect("bwrap");
        assert!(status.success(), "the installed tool did not run");
        assert!(worktree.join("made").exists());
        std::fs::remove_dir_all(base).expect("clean");
    }

    #[test]
    fn a_check_cannot_redirect_git_or_read_a_registry_token() {
        if std::process::Command::new("bwrap")
            .args([
                "--unshare-all",
                "--ro-bind",
                "/",
                "/",
                "--tmpfs",
                "/home",
                "true",
            ])
            .status()
            .map_or(true, |status| !status.success())
        {
            return;
        }
        let base = unique_dir("sandbox-escape");
        let (home, worktree) = (base.join("home"), base.join("worktree"));
        let etc = home.join(".local/share/mise/installs/node/1/etc");
        std::fs::create_dir_all(&etc).expect("etc");
        std::fs::create_dir_all(&worktree).expect("worktree");
        std::fs::write(etc.join("npmrc"), "token").expect("npmrc");
        std::fs::write(worktree.join(".git"), "gitdir: /real\n").expect("git link");
        let home = home.to_string_lossy().into_owned();
        let script = format!(
            "test -z \"$(cat {home}/.local/share/mise/installs/node/1/etc/npmrc)\" || exit 1; \
             (echo 'gitdir: fake' > .git) 2>/dev/null; rm -f .git 2>/dev/null; mv .git moved 2>/dev/null; true"
        );
        let status = std::process::Command::new("bwrap")
            .args(sandbox_args(&worktree, &home, &[]))
            .args(["sh", "-c", &script])
            .status()
            .expect("bwrap");
        assert!(status.success(), "the token was readable");
        assert_eq!(
            std::fs::read_to_string(worktree.join(".git")).expect("git link"),
            "gitdir: /real\n"
        );
        std::fs::remove_dir_all(base).expect("clean");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_silent_retry_keeps_the_rejected_work_and_says_why_it_was_rejected() {
        let marker = unique_dir("retry-marker");
        let marker_file = marker.join("first-attempt-ran");
        let script = format!(
            "if [ -f {marker} ]; then sleep 5; else echo first > a.txt; touch {marker}; fi",
            marker = marker_file.display()
        );
        let mut config = config(Some("echo tool-not-found; false"), 1);
        config.silence_secs = Some(1);
        config.task_timeout_secs = Some(30);
        let (engine, repo, root) = setup(config);

        let report = engine
            .run(SwarmPlan {
                goal: "retry".to_string(),
                tasks: vec![task("a", &script, &[], &["a.txt"])],
            })
            .await
            .expect("swarm runs");

        let report = &report.tasks[0];
        let TaskOutcome::Failed(reason) = &report.outcome else {
            panic!("report: {report:?}");
        };
        assert!(
            reason.contains("exhausted") && reason.contains("tool-not-found"),
            "{reason}"
        );
        let worktree = report.worktree_path.as_ref().expect("worktree");
        assert_eq!(
            std::fs::read_to_string(worktree.join("a.txt")).expect("kept"),
            "first\n"
        );

        teardown(&repo, &root);
        let _ = std::fs::remove_dir_all(&marker);
    }

    fn task(id: &str, script: &str, deps: &[&str], owned: &[&str]) -> PlannedTask {
        PlannedTask {
            id: id.to_string(),
            prompt: script.to_string(),
            owned_paths: owned.iter().map(|p| p.to_string()).collect(),
            depends_on: deps.iter().map(|d| d.to_string()).collect(),
            launch: None,
            verify: None,
            read_only: false,
        }
    }

    fn setup(config: SwarmConfig) -> (SwarmEngine, PathBuf, PathBuf) {
        let repo = init_repo();
        let root = unique_dir("worktrees");
        let engine = SwarmEngine::new(
            AgentRuntimeManager::new(),
            WorktreeManager::new(&repo, &root),
            config,
        );
        (engine, repo, root)
    }

    fn teardown(repo: &Path, root: &Path) {
        let _ = std::fs::remove_dir_all(repo);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn an_order_says_who_the_worker_is_before_anything_else() {
        let mut guided = config(None, 0);
        guided.inject_guidance = true;
        let (engine, repo, root) = setup(guided);
        let order = engine.build_prompt(&task("a", "Add the page.", &[], &["src/page.rs"]), None);
        assert!(order.starts_with("You are Kepler"), "{order}");
        assert!(order.contains("\n\nAdd the page.\n\n"), "{order}");
        teardown(&repo, &root);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn runs_a_diamond_and_integrates_every_branch() {
        let test = tokio::time::timeout(Duration::from_secs(30), async {
            let (engine, repo, root) = setup(config(Some("true"), 0));
            let mut events = engine.subscribe();

            let report = engine
                .run(SwarmPlan {
                    goal: "diamond".to_string(),
                    tasks: vec![
                        task("a", "echo alpha > a.txt", &[], &["a.txt"]),
                        task("b", "echo beta > b.txt", &[], &["b.txt"]),
                        task("c", "cat a.txt b.txt > c.txt", &["a", "b"], &["c.txt"]),
                    ],
                })
                .await
                .expect("swarm runs");

            assert!(report.success, "report: {report:?}");
            assert!(report.tasks.iter().all(TaskReport::succeeded));
            assert_eq!(report.tasks[2].changed_files, vec!["c.txt".to_string()]);
            assert!(report.conflicts.is_empty());

            let branch = report.integration_branch.expect("integration branch");
            let copy = root.join(branch.trim_start_matches("swarm/"));
            let merged = git_stdout(&copy, &["show", &format!("{branch}:c.txt")]);
            assert!(merged.contains("alpha") && merged.contains("beta"));

            let mut finished = false;
            while let Ok(event) = events.try_recv() {
                if matches!(event, SwarmEvent::Finished { success: true }) {
                    finished = true;
                }
            }
            assert!(finished, "Finished event must be published");
            teardown(&repo, &root);
        })
        .await;
        if test.is_err() {
            panic!(
                "test engine::tests::runs_a_diamond_and_integrates_every_branch timed out after 30 s; report: the diamond plan did not finish"
            );
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_worker_that_reports_its_cost_is_counted_and_one_that_stays_silent_is_unknown() {
        let (engine, repo, root) = setup(config(None, 0));
        let report = engine
            .run(SwarmPlan {
                goal: "meter".to_string(),
                tasks: vec![task(
                    "a",
                    "echo alpha > a.txt; echo 'KEPLER_USAGE {\"input_tokens\":1000,\"output_tokens\":500,\"cost_usd\":0.25}'",
                    &[],
                    &["a.txt"],
                )],
            })
            .await
            .expect("swarm runs");
        let only = &report.tasks[0];
        assert_eq!(only.input_tokens, Some(1000));
        assert_eq!(only.output_tokens, Some(500));
        assert_eq!(only.cost_usd, Some(0.25));
        assert_eq!(report.total_cost_usd, Some(0.25));
        teardown(&repo, &root);

        let (engine, repo, root) = setup(config(None, 0));
        let report = engine
            .run(SwarmPlan {
                goal: "meter".to_string(),
                tasks: vec![task("b", "echo beta > b.txt", &[], &["b.txt"])],
            })
            .await
            .expect("swarm runs");
        assert_eq!(report.tasks[0].cost_usd, None);
        assert_eq!(
            report.total_cost_usd, None,
            "no reported cost means unknown, not zero"
        );
        teardown(&repo, &root);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn token_counts_become_money_only_through_the_price_table() {
        let prices = unique_dir("prices").join("prices.yaml");
        std::fs::write(
            &prices,
            "prices:\n  - runtime: generic_cli\n    model: billed\n    input_per_million: 3.0\n    output_per_million: 15.0\n",
        )
        .expect("write prices");
        let mut config = config(None, 0);
        config.worker.model = Some("billed".to_string());
        config.prices_path = Some(prices.clone());
        let (engine, repo, root) = setup(config);

        let report = engine
            .run(SwarmPlan {
                goal: "table".to_string(),
                tasks: vec![task(
                    "a",
                    "echo alpha > a.txt; echo 'KEPLER_USAGE {\"input_tokens\":1000000,\"output_tokens\":1000000}'",
                    &[],
                    &["a.txt"],
                )],
            })
            .await
            .expect("swarm runs");
        assert_eq!(report.tasks[0].cost_usd, Some(18.0));
        teardown(&repo, &root);
        let _ = std::fs::remove_dir_all(prices.parent().expect("prices dir"));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn the_cost_floor_stops_a_paid_worker_that_depends_on_an_earlier_one() {
        let prices = unique_dir("prices").join("prices.yaml");
        std::fs::write(
            &prices,
            "prices:\n  - runtime: generic_cli\n    model: billed\n    input_per_million: 1.0\n    output_per_million: 1.0\n",
        )
        .expect("write prices");
        let mut config = config(None, 0);
        config.worker.model = Some("billed".to_string());
        config.prices_path = Some(prices.clone());
        config.cost_floor_usd = Some(0.5);
        let (engine, repo, root) = setup(config);

        let report = engine
            .run(SwarmPlan {
                goal: "floor".to_string(),
                tasks: vec![
                    task(
                        "a",
                        "echo alpha > a.txt; echo 'KEPLER_USAGE {\"cost_usd\":0.6}'",
                        &[],
                        &["a.txt"],
                    ),
                    task("b", "echo beta > b.txt", &["a"], &["b.txt"]),
                ],
            })
            .await
            .expect("swarm runs");

        let first = &report.tasks[0];
        let second = &report.tasks[1];
        assert!(first.succeeded(), "report: {first:?}");
        match &second.outcome {
            TaskOutcome::Skipped(reason) => {
                assert!(reason.contains("cost floor"), "reason: {reason}")
            }
            other => panic!("the paid second worker must be skipped, got {other:?}"),
        }
        assert!(second.changed_files.is_empty());
        assert_eq!(report.total_cost_usd, Some(0.6));
        teardown(&repo, &root);
        let _ = std::fs::remove_dir_all(prices.parent().expect("prices dir"));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_spending_limit_stops_the_next_worker_and_a_used_up_one_stops_them_all() {
        for (left, starts) in [(0.5, true), (0.0, false)] {
            let mut config = config(None, 0);
            config.spend_limit = Some(("Everything".to_string(), left));
            let (engine, repo, root) = setup(config);
            let report = engine
                .run(SwarmPlan {
                    goal: "limit".to_string(),
                    tasks: vec![
                        task(
                            "a",
                            "echo alpha > a.txt; echo 'KEPLER_USAGE {\"cost_usd\":0.6}'",
                            &[],
                            &["a.txt"],
                        ),
                        task("b", "echo beta > b.txt", &["a"], &["b.txt"]),
                    ],
                })
                .await
                .expect("swarm runs");
            assert_eq!(report.tasks[0].succeeded(), starts, "with {left} left");
            match &report.tasks[1].outcome {
                TaskOutcome::Skipped(reason) => assert!(reason.contains("\"Everything\"")),
                other => panic!("the second worker must not start, got {other:?}"),
            }
            teardown(&repo, &root);
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn the_cost_floor_cannot_stop_a_model_with_no_price() {
        let prices = unique_dir("prices").join("prices.yaml");
        std::fs::write(
            &prices,
            "prices:\n  - runtime: generic_cli\n    model: billed\n    input_per_million: 1.0\n    output_per_million: 1.0\n",
        )
        .expect("write prices");
        let mut config = config(None, 0);
        config.worker.model = Some("unpriced".to_string());
        config.prices_path = Some(prices.clone());
        config.cost_floor_usd = Some(0.5);
        let (engine, repo, root) = setup(config);

        let report = engine
            .run(SwarmPlan {
                goal: "floor".to_string(),
                tasks: vec![
                    task(
                        "a",
                        "echo alpha > a.txt; echo 'KEPLER_USAGE {\"cost_usd\":0.6}'",
                        &[],
                        &["a.txt"],
                    ),
                    task("b", "echo beta > b.txt", &["a"], &["b.txt"]),
                ],
            })
            .await
            .expect("swarm runs");

        assert!(report.tasks[0].succeeded());
        assert!(
            report.tasks[1].succeeded(),
            "an unknown price leaves the floor blind, it does not stop the worker: {:?}",
            report.tasks[1].outcome
        );
        assert_eq!(report.total_cost_usd, Some(0.6));
        teardown(&repo, &root);
        let _ = std::fs::remove_dir_all(prices.parent().expect("prices dir"));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_read_only_task_may_read_but_must_not_write_a_single_file() {
        let (engine, repo, root) = setup(config(None, 0));
        let mut reader = task("review", "cat README.md", &[], &[]);
        reader.read_only = true;

        let report = engine
            .run(SwarmPlan {
                goal: "review".to_string(),
                tasks: vec![reader],
            })
            .await
            .expect("swarm runs");
        let reader = &report.tasks[0];
        assert!(reader.succeeded(), "report: {reader:?}");
        assert!(reader.changed_files.is_empty());
        assert!(
            reader.commit_sha.is_none(),
            "a reviewer must not produce a commit"
        );
        assert!(reader.worker_output.contains("seed"));
        teardown(&repo, &root);

        let (engine, repo, root) = setup(config(None, 0));
        let mut writer = task("review", "echo sneaky > a.txt", &[], &[]);
        writer.read_only = true;
        let report = engine
            .run(SwarmPlan {
                goal: "review".to_string(),
                tasks: vec![writer],
            })
            .await
            .expect("swarm runs");
        let writer = &report.tasks[0];
        assert!(!writer.succeeded(), "a reviewer that writes must fail");
        match &writer.outcome {
            TaskOutcome::Failed(reason) => assert!(
                reason.contains("read-only task changed files"),
                "reason: {reason}"
            ),
            other => panic!("expected a rejection, got {other:?}"),
        }
        let worktree = writer.worktree_path.as_ref().expect("worktree");
        assert!(
            !worktree.join("a.txt").exists(),
            "the reviewer's write must be discarded"
        );
        teardown(&repo, &root);
    }

    #[test]
    fn a_check_that_compiles_goes_to_the_build_machine_and_the_others_stay() {
        let tmp = std::env::temp_dir();
        let mut config = config(None, 0);
        config.verify_sandbox = true;
        config.worker.timeout_secs = Some(900);
        config.build_host = Some(BuildHost {
            destination: "ci@builder".into(),
            folder: "p".into(),
        });
        let engine = SwarmEngine::new(
            AgentRuntimeManager::new(),
            WorktreeManager::new(&tmp, &tmp),
            config,
        );
        let far = engine.verify_launch(&tmp, "cargo test --locked", Some(60));
        assert_eq!(far.command, "sh");
        assert_eq!(far.base_args[3..6], ["ci@builder", "p", "60"]);
        assert_eq!(far.timeout_secs, Some(60));
        assert_eq!(
            engine.verify_launch(&tmp, "grep -q x a", None).command,
            "bwrap"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn an_agent_cannot_compile_here_when_the_project_compiles_elsewhere() {
        // What cargo does first: it asks the compiler named in the environment for its version.
        let compile = "echo x > a.txt; ${RUSTC:-true} -vV && echo compiled-here";
        for (elsewhere, refused) in [(true, true), (false, false)] {
            let mut config = config(None, 0);
            config.build_host = elsewhere.then(|| BuildHost {
                destination: "ci@builder".into(),
                folder: "p".into(),
            });
            let (engine, repo, root) = setup(config);
            let report = engine
                .run(SwarmPlan {
                    goal: "compile".to_string(),
                    tasks: vec![task("a", compile, &[], &["a.txt"])],
                })
                .await
                .expect("swarm runs");
            assert_eq!(!report.tasks[0].succeeded(), refused, "{report:?}");
            teardown(&repo, &root);
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn work_that_the_type_check_refuses_is_refused_whatever_check_the_order_names() {
        // Stands in for the compiler: a line with NULL is a type error.
        let tsc = "#!/bin/sh\n[ ! -e broken ] || { echo cannot start; exit 1; }\n! grep -n NULL *.ts || { echo 'a.ts(1,1): error TS18047: possibly null'; exit 2; }\n";
        for (old, new, broken, passes, unproven) in [
            ("", "one === NULL", false, false, None),
            ("", "one === two", false, true, None),
            (
                "NULL\n",
                "one === two",
                false,
                true,
                Some("failed before this work too"),
            ),
            ("", "one === two", true, true, Some("did not run")),
        ] {
            let mut config = config(None, 0);
            config.cleanup_worktrees = false;
            let (engine, repo, root) = setup(config);
            std::fs::create_dir_all(repo.join("node_modules/.bin")).expect("bin");
            let at = repo.join("node_modules/.bin/tsc");
            std::fs::write(&at, tsc).expect("tsc");
            std::fs::set_permissions(&at, std::os::unix::fs::PermissionsExt::from_mode(0o755))
                .expect("mode");
            std::fs::write(repo.join("tsconfig.json"), "{}").expect("config");
            std::fs::write(repo.join("old.ts"), old).expect("old");
            if broken {
                std::fs::write(repo.join("broken"), "").expect("broken");
            }
            for args in [
                &["add", "-f", "."][..],
                &[
                    "-c",
                    "user.name=t",
                    "-c",
                    "user.email=t@t",
                    "commit",
                    "-q",
                    "-m",
                    "types",
                ],
            ] {
                let git = std::process::Command::new("git")
                    .arg("-C")
                    .arg(&repo)
                    .args(args)
                    .status();
                assert!(git.expect("git").success());
            }
            let mut worker = task("a", &format!("echo '{new}' > a.ts"), &[], &["a.ts"]);
            // The test of the order does not see the types, and it notices broken work.
            worker.verify = Some("grep -q ' === ' a.ts || { echo '1 failed'; exit 1; }".into());
            let report = engine
                .run(SwarmPlan {
                    goal: "types".to_string(),
                    tasks: vec![worker],
                })
                .await
                .expect("swarm runs");
            let done = &report.tasks[0];
            assert_eq!(done.succeeded(), passes, "{old:?} {new:?}: {done:?}");
            if !passes {
                assert!(
                    format!("{:?}", done.outcome).contains("TS18047"),
                    "{done:?}"
                );
            }
            match unproven {
                None => assert_eq!(done.unproven, None),
                Some(why) => {
                    let said = done.unproven.as_deref().unwrap_or_default();
                    assert!(said.contains(why), "{said}");
                }
            }
            // The copy shows the work, not what was there before.
            let copy = done.worktree_path.as_ref().expect("copy");
            let text = std::fs::read_to_string(copy.join("a.ts")).expect("work");
            assert_eq!(text.trim(), new);
            teardown(&repo, &root);
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn pnpm_never_installs_again_in_a_copy() {
        let off = "test \"$pnpm_config_verify_deps_before_run\" = false";
        let (engine, repo, root) = setup(config(None, 0));
        let mut worker = task("a", &format!("{off} && echo x > a.txt"), &[], &["a.txt"]);
        worker.verify = Some(off.to_string());
        let report = engine
            .run(SwarmPlan {
                goal: "packages".to_string(),
                tasks: vec![worker],
            })
            .await
            .expect("swarm runs");
        assert!(report.tasks[0].succeeded(), "{report:?}");
        teardown(&repo, &root);
        // The sandbox starts from an empty environment, so it says it again.
        let inside = sandbox_args(Path::new("/copy"), "/home/x", &[]);
        assert!(inside
            .windows(2)
            .any(|pair| pair == [PNPM_NO_INSTALL, "false"]));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_task_runs_the_verify_command_its_order_names() {
        let (engine, repo, root) = setup(config(None, 0));
        let mut worker = task("a", "echo alpha > a.txt", &[], &["a.txt"]);
        worker.verify = Some("grep -q alpha a.txt".to_string());
        let report = engine
            .run(SwarmPlan {
                goal: "verify".to_string(),
                tasks: vec![worker],
            })
            .await
            .expect("swarm runs");
        let worker = &report.tasks[0];
        assert!(worker.succeeded(), "report: {worker:?}");
        assert_eq!(worker.verify_exit_code, Some(0));
        teardown(&repo, &root);

        let (engine, repo, root) = setup(config(None, 0));
        let mut worker = task("b", "echo alpha > b.txt", &[], &["b.txt"]);
        worker.verify = Some("grep -q beta b.txt".to_string());
        let report = engine
            .run(SwarmPlan {
                goal: "verify".to_string(),
                tasks: vec![worker],
            })
            .await
            .expect("swarm runs");
        let worker = &report.tasks[0];
        assert!(
            !worker.succeeded(),
            "a failing per-order verify must fail the task"
        );
        assert_ne!(worker.verify_exit_code, Some(0));
        teardown(&repo, &root);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_check_that_stays_green_on_broken_work_refuses_the_task() {
        let write = "printf 'x = 2 * 3\\n' > calc.py; printf 'def test_x():\\n    assert x == 6\\n' > test_calc.py";
        for (check, accepted) in [
            // It looks at the work, so breaking the work turns it red.
            (
                "grep -q '2 [*] 3' calc.py || { echo AssertionError; exit 1; }",
                true,
            ),
            // It is green whatever the work does, like a test that nobody calls.
            ("test -f test_calc.py", false),
        ] {
            let (engine, repo, root) = setup(config(None, 0));
            let mut worker = task("a", write, &[], &["calc.py", "test_calc.py"]);
            worker.verify = Some(check.to_string());
            let report = engine
                .run(SwarmPlan {
                    goal: "verify".to_string(),
                    tasks: vec![worker],
                })
                .await
                .expect("swarm runs");
            let worker = &report.tasks[0];
            assert_eq!(worker.succeeded(), accepted, "{check}: {worker:?}");
            assert_eq!(worker.unproven, None, "{check}");
            // The copy of an accepted task is gone by now, the one of a refused task stays.
            if let TaskOutcome::Failed(reason) = &worker.outcome {
                assert!(reason.contains("does not check the work"), "{reason}");
                let path = worker.worktree_path.as_ref().expect("worktree");
                assert_eq!(
                    std::fs::read_to_string(path.join("calc.py")).expect("read"),
                    "x = 2 * 3\n",
                    "the work is put back"
                );
            }
            teardown(&repo, &root);
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn work_that_no_check_looks_at_is_accepted_as_not_proven() {
        for (write, file, check, proven) in [
            // No test in the change, and the check is green whatever the code does.
            ("printf 'x = 2 * 3\\n' > calc.py", "calc.py", "true", false),
            // Nothing there that Kepler can break.
            (
                "echo words > notes.md",
                "notes.md",
                "test -f notes.md",
                false,
            ),
            // No test in the change, and one that was already there covers it.
            (
                "printf 'x = 2 * 3\\n' > calc.py",
                "calc.py",
                "grep -q '2 [*] 3' calc.py || { echo AssertionError; exit 1; }",
                true,
            ),
            // It fails on broken work, and what fails is not a test.
            (
                "printf 'x = 2 * 3\\n' > calc.py",
                "calc.py",
                "grep -q '2 [*] 3' calc.py || { echo 'SyntaxError: x'; exit 1; }",
                false,
            ),
        ] {
            let (engine, repo, root) = setup(config(None, 0));
            let mut worker = task("a", write, &[], &[file]);
            worker.verify = Some(check.to_string());
            let report = engine
                .run(SwarmPlan {
                    goal: "verify".to_string(),
                    tasks: vec![worker],
                })
                .await
                .expect("swarm runs");
            let worker = &report.tasks[0];
            assert!(worker.succeeded(), "{check}: {worker:?}");
            assert_eq!(worker.unproven.is_none(), proven, "{check}: {worker:?}");
            teardown(&repo, &root);
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_silent_worker_is_killed_its_partial_work_discarded_and_the_next_model_runs() {
        let marker = unique_dir("silence-marker");
        let marker_file = marker.join("first-attempt-ran");
        let script = format!(
            "if [ -f {marker} ]; then echo ok > a.txt; else echo stale > stale.txt; touch {marker}; sleep 5; fi",
            marker = marker_file.display()
        );
        let mut config = config(None, 1);
        config.silence_secs = Some(1);
        config.task_timeout_secs = Some(30);
        let (engine, repo, root) = setup(config);
        let mut events = engine.subscribe();

        let mut task = task("a", &script, &[], &["a.txt"]);
        task.launch = Some(AgentLaunch {
            runtime: GENERIC_CLI_RUNTIME.to_string(),
            command: "sh".to_string(),
            base_args: vec!["-c".to_string()],
            model: Some("first".to_string()),
            fallbacks: vec!["second".to_string()],
            timeout_secs: Some(30),
            env: BTreeMap::new(),
        });

        let started = std::time::Instant::now();
        let report = engine
            .run(SwarmPlan {
                goal: "silence".to_string(),
                tasks: vec![task],
            })
            .await
            .expect("swarm runs");

        assert!(
            started.elapsed() < std::time::Duration::from_secs(4),
            "the silent worker must be killed after one second, not left for five"
        );
        let report = &report.tasks[0];
        assert!(report.succeeded(), "report: {report:?}");
        assert_eq!(
            report.models,
            vec!["first".to_string(), "second".to_string()]
        );
        assert_eq!(report.changed_files, vec!["a.txt".to_string()]);
        let worktree = report.worktree_path.as_ref().expect("worktree");
        assert!(
            !worktree.join("stale.txt").exists(),
            "the silent attempt's partial file must be discarded"
        );

        let mut downgrades = Vec::new();
        while let Ok(event) = events.try_recv() {
            if let SwarmEvent::ModelDowngraded {
                task_id,
                attempt,
                from,
                to,
                reason,
            } = event
            {
                downgrades.push((task_id, attempt, from, to, reason));
            }
        }
        assert_eq!(
            downgrades,
            vec![(
                "a".to_string(),
                2,
                Some("first".to_string()),
                "second".to_string(),
                "silence".to_string(),
            )],
            "the model change must be announced, not silent"
        );

        teardown(&repo, &root);
        let _ = std::fs::remove_dir_all(&marker);
    }

    /// Runs `script` once as the only model of a chain that gives up after a second of silence.
    async fn silent_run(script: &str) -> (TaskReport, PathBuf, PathBuf) {
        let mut config = config(None, 0);
        config.silence_secs = Some(1);
        config.task_timeout_secs = Some(30);
        let (engine, repo, root) = setup(config);
        let mut task = task("a", script, &[], &["a.txt"]);
        task.verify = Some("grep -q done a.txt".to_string());
        let plan = SwarmPlan {
            goal: "silence".to_string(),
            tasks: vec![task],
        };
        let mut report = engine.run(plan).await.expect("swarm runs");
        (report.tasks.remove(0), repo, root)
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_worker_that_waits_for_its_command_is_not_silent() {
        // The shell under the worker is the open command: quiet for longer than the limit.
        let (report, repo, root) = silent_run("sh -c 'sleep 3; true'; echo done > a.txt").await;
        assert!(report.succeeded(), "{report:?}");
        teardown(&repo, &root);
    }

    /// Runs `script` as the OpenCode of a worker that is given up after a second of silence.
    async fn opencode_run(script: &str) -> (TaskReport, PathBuf, PathBuf) {
        let mut config = config(None, 0);
        config.silence_secs = Some(1);
        config.task_timeout_secs = Some(30);
        let (engine, repo, root) = setup(config);
        let mut task = task("a", "true", &[], &["a.txt"]);
        task.launch = Some(AgentLaunch {
            runtime: kepler_agent_adapters::OPENCODE_RUNTIME.to_string(),
            command: "sh".to_string(),
            base_args: vec!["-c".to_string(), script.to_string()],
            model: None,
            fallbacks: Vec::new(),
            timeout_secs: Some(30),
            // A folder chosen by hand: the test does not read the settings of who runs it.
            env: BTreeMap::from([(
                "OPENCODE_CONFIG_DIR".to_string(),
                "/nonexistent".to_string(),
            )]),
        });
        let plan = SwarmPlan {
            goal: "writing".to_string(),
            tasks: vec![task],
        };
        let mut report = engine.run(plan).await.expect("swarm runs");
        (report.tasks.remove(0), repo, root)
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_worker_that_waits_for_its_model_is_not_silent_and_one_that_waits_for_nothing_is() {
        // OpenCode prints nothing until the answer is complete: here it takes three times the limit.
        let writes = "echo open > \"$KEPLER_SIGNS_FILE\"; sleep 3; echo closed > \"$KEPLER_SIGNS_FILE\"; sleep 0.3; echo done > a.txt";
        let (report, repo, root) = opencode_run(writes).await;
        assert!(report.succeeded(), "{report:?}");
        teardown(&repo, &root);

        let stopped = "echo closed > \"$KEPLER_SIGNS_FILE\"; sleep 5; echo done > a.txt";
        let (report, repo, root) = opencode_run(stopped).await;
        assert!(!report.succeeded(), "{report:?}");
        teardown(&repo, &root);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn finished_work_of_a_silent_worker_goes_to_the_review_and_half_work_is_copied() {
        let (report, repo, root) = silent_run("echo done > a.txt; sleep 20").await;
        assert!(report.succeeded(), "{report:?}");
        assert!(report.commit_sha.is_some(), "{report:?}");
        assert_eq!(report.changed_files, vec!["a.txt".to_string()]);
        teardown(&repo, &root);

        let (report, repo, root) = silent_run("echo half > a.txt; sleep 20").await;
        assert!(!report.succeeded(), "{report:?}");
        let worktree = report.worktree_path.as_ref().expect("worktree");
        assert!(!worktree.join("a.txt").exists());
        let mut copy = worktree.file_name().expect("name").to_os_string();
        copy.push(".attempt-1.patch");
        let copy = std::fs::read_to_string(worktree.with_file_name(copy)).expect("a copy");
        assert!(copy.contains("+half"), "{copy}");
        teardown(&repo, &root);
    }

    #[test]
    fn a_downgrade_event_serializes_with_its_own_type() {
        let event = SwarmEvent::ModelDowngraded {
            task_id: "task-a".to_string(),
            attempt: 2,
            from: Some("first".to_string()),
            to: "second".to_string(),
            reason: "silence".to_string(),
        };
        let json = serde_json::to_value(&event).expect("serialize event");
        assert_eq!(json["type"], "model_downgraded");
        assert_eq!(json["task_id"], "task-a");
        assert_eq!(json["attempt"], 2);
        assert_eq!(json["from"], "first");
        assert_eq!(json["to"], "second");
        assert_eq!(json["reason"], "silence");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_worker_past_its_process_limit_is_stopped_and_the_task_fails() {
        let mut config = config(None, 0);
        config.silence_secs = None;
        let (engine, repo, root) = setup(config);

        let mut task = task("a", "sleep 10", &[], &["a.txt"]);
        task.launch = Some(AgentLaunch {
            runtime: GENERIC_CLI_RUNTIME.to_string(),
            command: "sh".to_string(),
            base_args: vec!["-c".to_string()],
            model: None,
            fallbacks: Vec::new(),
            timeout_secs: Some(1),
            env: BTreeMap::new(),
        });

        let started = std::time::Instant::now();
        let report = engine
            .run(SwarmPlan {
                goal: "deadline".to_string(),
                tasks: vec![task],
            })
            .await
            .expect("swarm runs");

        assert!(started.elapsed() < std::time::Duration::from_secs(5));
        let report = &report.tasks[0];
        assert!(!report.succeeded(), "a killed worker must fail the task");
        assert!(!report.worker_output.contains("ok"));

        teardown(&repo, &root);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn rejects_writes_outside_owned_paths_and_skips_dependents() {
        let (engine, repo, root) = setup(config(None, 0));

        let report = engine
            .run(SwarmPlan {
                goal: "ownership".to_string(),
                tasks: vec![
                    task("a", "echo x > z.txt", &[], &["a.txt"]),
                    task("b", "echo y > b.txt", &["a"], &["b.txt"]),
                ],
            })
            .await
            .expect("swarm runs");

        assert!(!report.success);
        assert!(
            matches!(&report.tasks[0].outcome, TaskOutcome::Failed(r) if r.contains("outside owned paths"))
        );
        assert!(matches!(report.tasks[1].outcome, TaskOutcome::Skipped(_)));
        teardown(&repo, &root);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn failing_verification_fails_the_task() {
        let (engine, repo, root) = setup(config(Some("false"), 0));

        let report = engine
            .run(SwarmPlan {
                goal: "verify".to_string(),
                tasks: vec![task("a", "echo x > a.txt", &[], &[])],
            })
            .await
            .expect("swarm runs");

        assert!(!report.success);
        assert!(
            matches!(&report.tasks[0].outcome, TaskOutcome::Failed(r) if r.contains("verification failed"))
        );
        teardown(&repo, &root);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_retry_that_adds_nothing_is_judged_by_the_check() {
        // The check fails once for a reason outside the code. The second worker finds the work done.
        let flaky = "test -f ../ready || { touch ../ready; exit 1; }";
        let (engine, repo, root) = setup(config(Some(flaky), 1));
        let report = engine
            .run(SwarmPlan {
                goal: "retry".to_string(),
                tasks: vec![task("a", "test -f a.txt || echo x > a.txt", &[], &[])],
            })
            .await
            .expect("swarm runs");
        let done = &report.tasks[0];
        assert!(done.succeeded(), "{:?}", done.outcome);
        assert_eq!(done.attempts, 2);
        assert_eq!(done.changed_files, ["a.txt"]);
        teardown(&repo, &root);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_fault_of_the_build_machine_does_not_send_the_worker_back() {
        let fault =
            "echo 'The build machine b did not answer, so nothing was compiled.' >&2; exit 255";
        let (engine, repo, root) = setup(config(Some(fault), 1));
        let report = engine
            .run(SwarmPlan {
                goal: "machine".to_string(),
                tasks: vec![task("a", "echo x >> a.txt", &[], &[])],
            })
            .await
            .expect("swarm runs");
        let done = &report.tasks[0];
        assert_eq!(done.attempts, 1);
        assert!(
            matches!(&done.outcome, TaskOutcome::Failed(r) if r.contains("did not run") && r.contains("did not answer")),
            "{:?}",
            done.outcome
        );
        assert!(done.commit_sha.is_some());
        teardown(&repo, &root);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn retries_after_a_rejected_attempt() {
        let (engine, repo, root) = setup(config(Some("test -f a.txt"), 1));
        let script = "if [ -f .attempt ]; then echo ok > a.txt; else touch .attempt; fi";

        let report = engine
            .run(SwarmPlan {
                goal: "retry".to_string(),
                tasks: vec![task("a", script, &[], &[])],
            })
            .await
            .expect("swarm runs");

        assert!(report.success, "report: {report:?}");
        assert_eq!(report.tasks[0].attempts, 2);
        teardown(&repo, &root);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn files_left_by_the_check_are_not_the_work_of_the_agent() {
        // The first check fails and leaves a store behind, as pnpm does in the sandbox.
        let check = "mkdir -p store/v1; echo x > store/v1/index; grep -q two a.txt";
        let (engine, repo, root) = setup(config(Some(check), 1));
        let script = "if [ -f a.txt ]; then echo two > a.txt; else echo one > a.txt; fi";
        let report = engine
            .run(SwarmPlan {
                goal: "store".to_string(),
                tasks: vec![task("a", script, &[], &["a.txt"])],
            })
            .await
            .expect("swarm runs");
        let done = &report.tasks[0];
        assert!(done.succeeded(), "{done:?}");
        assert_eq!(done.attempts, 2);
        assert_eq!(done.changed_files, ["a.txt"]);
        teardown(&repo, &root);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_run_can_be_read_from_its_board_afterwards() {
        let mut cfg = config(Some("true"), 0);
        let board = unique_dir("board");
        cfg.board_dir = Some(board.clone());
        let (engine, repo, root) = setup(cfg);

        let report = engine
            .run(SwarmPlan {
                goal: "diamond".to_string(),
                tasks: vec![
                    task("a", "echo alpha > a.txt", &[], &["a.txt"]),
                    task("b", "echo beta > b.txt", &[], &["b.txt"]),
                    task("c", "cat a.txt b.txt > c.txt", &["a", "b"], &["c.txt"]),
                ],
            })
            .await
            .expect("swarm runs");
        assert!(report.success, "report: {report:?}");
        assert_eq!(report.board_dir.as_deref(), Some(board.as_path()));

        let hub = Hub::open(&board).expect("the board exists after the run");
        assert_eq!(hub.title(), "diamond");
        let roster = hub.members();
        for name in ["coordinator", "a", "b", "c"] {
            assert!(roster.members.contains_key(name), "roster has {name}");
        }
        let status = hub.status();
        for name in ["a", "b", "c"] {
            let member = status.iter().find(|m| m.name == name).unwrap();
            assert_eq!(member.state, "waiting", "{name} is parked after its turn");
            assert_eq!(member.role, "worker");
        }

        let messages = hub.messages();
        let briefs: Vec<_> = messages
            .iter()
            .filter(|m| m.kind.as_deref() == Some("brief"))
            .collect();
        assert_eq!(briefs.len(), 3);
        assert!(briefs.iter().all(|m| m.text.starts_with('@')));
        let text: Vec<&str> = messages.iter().map(|m| m.text.as_str()).collect();
        for expected in [
            "wave 0: a, b",
            "a: attempt 1 started",
            "a: succeeded",
            "swarm finished: success",
        ] {
            assert!(
                text.iter().any(|t| t == &expected),
                "board has {expected:?}: {text:?}"
            );
        }
        assert_eq!(messages.last().unwrap().text, "swarm finished: success");

        let plan: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(board.join("plan.json")).unwrap())
                .unwrap();
        assert_eq!(plan["goal"]["title"], "diamond");
        assert_eq!(plan["tasks"]["c"], "cat a.txt b.txt > c.txt");

        teardown(&repo, &root);
        let _ = std::fs::remove_dir_all(&board);
    }

    #[test]
    fn a_member_name_is_unique_and_never_a_reserved_word() {
        assert_eq!(member_name("API-Engineer"), "api-engineer");
        assert_eq!(member_name("src/api.rs"), "src-api-rs");
        assert_eq!(member_name("all"), "task-all");
        assert_eq!(member_name("Coordinator"), "task-coordinator");
        assert_eq!(member_name(""), "task-1");
        let tasks = vec![
            task("a b", "", &[], &[]),
            task("a-b", "", &[], &[]),
            task("ab", "", &[], &[]),
        ];
        let names = unique_member_names(&tasks);
        let unique: std::collections::BTreeSet<&String> = names.values().collect();
        assert_eq!(unique.len(), 3, "names: {names:?}");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_ready_dependent_runs_without_waiting_for_a_slow_parallel_task() {
        let test = tokio::time::timeout(Duration::from_secs(30), async {
            let (engine, repo, root) = setup(config(None, 0));
            let mut events = engine.subscribe();
            let report = engine
                .run(SwarmPlan {
                    goal: "ready queue".to_string(),
                    tasks: vec![
                        task("a", "echo a > a.txt", &[], &["a.txt"]),
                        task("b", "sleep 2; echo b > b.txt", &[], &["b.txt"]),
                        task("c", "cat a.txt > c.txt", &["a"], &["c.txt"]),
                    ],
                })
                .await
                .expect("swarm runs");
            assert!(report.success, "report: {report:?}");
            let finished: Vec<String> = std::iter::from_fn(|| events.try_recv().ok())
                .filter_map(|event| match event {
                    SwarmEvent::TaskFinished { task_id, .. } => Some(task_id),
                    _ => None,
                })
                .collect();
            let c = finished
                .iter()
                .position(|id| id == "c")
                .expect("c finished");
            let b = finished
                .iter()
                .position(|id| id == "b")
                .expect("b finished");
            assert!(
                c < b,
                "c must finish while b is still running, order: {finished:?}"
            );
            teardown(&repo, &root);
        })
        .await;
        assert!(test.is_ok(), "ready queue test timed out");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn the_ready_queue_starts_the_longest_remaining_path_first() {
        let test = tokio::time::timeout(Duration::from_secs(30), async {
            let mut cfg = config(None, 0);
            cfg.max_parallel = 1;
            let (engine, repo, root) = setup(cfg);
            let mut events = engine.subscribe();
            let report = engine
                .run(SwarmPlan {
                    goal: "priority".to_string(),
                    tasks: vec![
                        task("short", "echo short > short.txt", &[], &["short.txt"]),
                        task("root", "echo root > root.txt", &[], &["root.txt"]),
                        task("child", "echo child > child.txt", &["root"], &["child.txt"]),
                    ],
                })
                .await
                .expect("swarm runs");
            assert!(report.success, "report: {report:?}");
            let events: Vec<SwarmEvent> = std::iter::from_fn(|| events.try_recv().ok()).collect();
            let first_wave = events
                .iter()
                .find_map(|event| match event {
                    SwarmEvent::WaveStarted { wave: 0, tasks } => Some(tasks.clone()),
                    _ => None,
                })
                .expect("wave 0 event");
            assert_eq!(first_wave, vec!["root".to_string()]);
            let first_started = events
                .iter()
                .find_map(|event| match event {
                    SwarmEvent::TaskStarted {
                        task_id,
                        attempt: 1,
                    } => Some(task_id.clone()),
                    _ => None,
                })
                .expect("a task started");
            assert_eq!(first_started, "root");
            let started: Vec<String> = events
                .iter()
                .filter_map(|event| match event {
                    SwarmEvent::TaskStarted {
                        task_id,
                        attempt: 1,
                    } => Some(task_id.clone()),
                    _ => None,
                })
                .collect();
            assert_eq!(
                started,
                vec!["root".to_string(), "short".to_string(), "child".to_string()]
            );
            teardown(&repo, &root);
        })
        .await;
        assert!(test.is_ok(), "critical path test timed out");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn reports_conflicts_between_independent_branches() {
        let (engine, repo, root) = setup(config(None, 0));

        let report = engine
            .run(SwarmPlan {
                goal: "conflict".to_string(),
                tasks: vec![
                    task("a", "echo left > same.txt", &[], &[]),
                    task("b", "echo right > same.txt", &[], &[]),
                ],
            })
            .await
            .expect("swarm runs");

        assert!(report.tasks.iter().all(TaskReport::succeeded));
        assert_eq!(report.conflicts.len(), 1);
        assert!(!report.success);
        teardown(&repo, &root);
    }
}
