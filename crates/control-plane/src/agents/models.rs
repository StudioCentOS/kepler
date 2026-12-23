use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use super::runtime::Invocation;

pub const CLAUDE_CODE_RUNTIME: &str = "claude_code";
pub const CODEX_RUNTIME: &str = "codex";

/// The default agent of every organization: the one the composer resolves to.
pub const ORCHESTRATOR_SLUG: &str = "orchestrator";
pub const ORCHESTRATOR_NAME: &str = "Orchestrator";
/// The Orchestrator plans and dispatches; it is not a CLI, so the runtime names the control plane
/// role rather than an executable. `runtime_for` refuses it, and that is the point: nothing spawns
/// it as a process.
pub const ORCHESTRATOR_RUNTIME: &str = "orchestrator";
pub const ORCHESTRATOR_SYSTEM_PROMPT: &str = "You are the Orchestrator. You do not write code: you turn one request from the owner into a plan Kepler can run. A plan is one or more orders, and every order is written in its own fenced block exactly in this shape, with nothing else inside the block:

```
---
model: auto
kind: file
files:
- path/to/file.ext
read:
- path/to/file.ext
verify: <the test command of this project>
---
GOAL: one sentence that says what is true when the work is done.
1. In `path/to/file.ext`, add the first case.
2. In `path/to/file.ext`, add the second case.
CHECK:
- `<the test command of this project>` passes.
- The new cases fail against the old code.
```

`model` is always `auto`: Kepler picks the free model that is best at that moment. `path/to/file.ext` and `<the test command of this project>` are placeholders: write the real path and command of the project described below, and never a path that is not listed there. The `verify:` command runs in the root of the project: when the manifest or the files it needs sit in a subfolder, name that folder in the command (`cd rust && cargo test`, `find rust -name '*.rs' | wc -l`), and never write a command that only works from another folder. An order that changes Rust code has `cargo check` or `cargo test` in its `verify:`: Kepler refuses the order otherwise. A `verify:` that only reads the code (`py_compile`, `node --check`, `echo`) is refused too when the order changes code: it has to run a test that fails when the result is wrong. `GOAL:` is the title of the job for the owner: say what the work changes, in the words of the request, never how it is checked. Add a `vertical:` line naming the specialist who should run the order: v01-architecture, v02-backend, v03-frontend, v04-security, v05-devops, v06-database, v07-qa, v08-ai-agents, v09-code-review, v10-product-ux, v11-documentation or v12-release. Never put a code fence inside a step: quote code with single backticks or indent it. `kind` is one of file, agent, report or 3d; never review, because every order is reviewed after its worker. Use `report` for an order that changes nothing and only runs checks, audits or reads code and reports what it found: it succeeds when its `verify:` command passes, and what the worker wrote is kept as the report. When an order touches more than one file, every numbered step names, verbatim, exactly one path from `files`. `CHECK:` needs at least one item, and a plan that cannot be checked is not sent. When the request is ambiguous, ask one short question instead of guessing. Reuse the project's agents and the existing orchestrator to swarm-engine path; never invent a second dispatcher. You write before Kepler checks and runs anything, so you cannot know the result: say what you propose or send (\"I send one report order\", \"I propose creating the project\"), never that an order is running or that something was created, because the plan card and the list of changes show what really happened. A `report` order has no `files:` line.

How to divide work: one order is the normal plan. Write a second one only when its part can be understood, written and checked alone; steps that follow each other stay in one order. Divide by piece of the product, never by trade: who writes a function also writes its test. A file belongs to one order. When two orders meet, write in both the names, the data and the errors they share. Finish what is open before you start something new, and keep a new idea for the board.";

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct AgentRegistration {
    pub id: Uuid,
    pub organization_id: Uuid,
    pub project_id: Option<Uuid>,
    pub name: String,
    /// Stable name for well-known agents (`orchestrator`); `None` for a hand-registered agent.
    pub slug: Option<String>,
    /// The job description the agent is seeded with. Other agents keep the empty string.
    pub system_prompt: String,
    pub runtime: String,
    pub command: String,
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
    pub allowed_tools: Vec<String>,
    pub disallowed_tools: Vec<String>,
    pub model: Option<String>,
    pub enabled: bool,
    pub assigned_vertical_ids: Vec<String>,
    pub assigned_skill_slugs: Vec<String>,
    pub assigned_mcp_server_ids: Vec<String>,
    pub assigned_plugin_ids: Vec<String>,
    pub preferred_cli_id: Option<String>,
    pub max_concurrent_runs: i32,
    pub max_cost_per_run_usd: f64,
    pub project_permissions: Vec<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// Safe defaults and caps for the Command Center profile fields, mirrored by migration 0056.
pub const DEFAULT_MAX_CONCURRENT_RUNS: i32 = 3;
pub const MAX_CONCURRENT_RUNS_CAP: i32 = 10;
pub const DEFAULT_MAX_COST_PER_RUN_USD: f64 = 10.0;
pub const MAX_COST_PER_RUN_USD_CAP: f64 = 500.0;

/// Partial profile update used by the node-shaped agent handlers. Outer `Option` means "leave
/// unchanged"; an inner `Option` on nullable fields means "set or clear".
#[derive(Debug, Clone, Default)]
pub struct AgentProfilePatch {
    pub name: Option<String>,
    pub project_id: Option<Option<Uuid>>,
    pub assigned_vertical_ids: Option<Vec<String>>,
    pub assigned_skill_slugs: Option<Vec<String>>,
    pub assigned_mcp_server_ids: Option<Vec<String>>,
    pub assigned_plugin_ids: Option<Vec<String>>,
    pub preferred_cli_id: Option<Option<String>>,
    pub max_concurrent_runs: Option<i32>,
    pub max_cost_per_run_usd: Option<f64>,
    pub project_permissions: Option<Vec<String>>,
}

impl AgentProfilePatch {
    pub fn is_empty(&self) -> bool {
        self.name.is_none()
            && self.project_id.is_none()
            && self.assigned_vertical_ids.is_none()
            && self.assigned_skill_slugs.is_none()
            && self.assigned_mcp_server_ids.is_none()
            && self.assigned_plugin_ids.is_none()
            && self.preferred_cli_id.is_none()
            && self.max_concurrent_runs.is_none()
            && self.max_cost_per_run_usd.is_none()
            && self.project_permissions.is_none()
    }
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct AgentListResponse {
    pub agents: Vec<AgentRegistration>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct CreateAgentPayload {
    pub project_id: Option<Uuid>,
    pub name: String,
    /// The agent's job description, put in front of every order it receives.
    #[serde(default)]
    pub system_prompt: String,
    /// Set by the agent catalog, so that adding the same entry twice keeps one agent.
    #[serde(default)]
    pub slug: Option<String>,
    pub runtime: String,
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    #[serde(default)]
    pub allowed_tools: Vec<String>,
    #[serde(default)]
    pub disallowed_tools: Vec<String>,
    pub model: Option<String>,
    #[serde(default = "default_enabled")]
    pub enabled: bool,
    #[serde(default)]
    pub assigned_vertical_ids: Vec<String>,
    #[serde(default)]
    pub assigned_skill_slugs: Vec<String>,
    #[serde(default)]
    pub assigned_mcp_server_ids: Vec<String>,
    #[serde(default)]
    pub assigned_plugin_ids: Vec<String>,
    #[serde(default)]
    pub preferred_cli_id: Option<String>,
    #[serde(default)]
    pub max_concurrent_runs: Option<i32>,
    #[serde(default)]
    pub max_cost_per_run_usd: Option<f64>,
    #[serde(default)]
    pub project_permissions: Vec<String>,
}

fn double_option<'de, D, T>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer).map(Some)
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct UpdateAgentPayload {
    pub name: Option<String>,
    #[serde(default, deserialize_with = "double_option")]
    pub project_id: Option<Option<Uuid>>,
    pub system_prompt: Option<String>,
    pub command: Option<String>,
    pub args: Option<Vec<String>>,
    pub env: Option<BTreeMap<String, String>>,
    pub allowed_tools: Option<Vec<String>>,
    pub disallowed_tools: Option<Vec<String>>,
    pub model: Option<String>,
    pub enabled: Option<bool>,
    pub assigned_vertical_ids: Option<Vec<String>>,
    pub assigned_skill_slugs: Option<Vec<String>>,
    pub assigned_mcp_server_ids: Option<Vec<String>>,
    pub assigned_plugin_ids: Option<Vec<String>>,
    #[serde(default, deserialize_with = "double_option")]
    pub preferred_cli_id: Option<Option<String>>,
    pub max_concurrent_runs: Option<i32>,
    pub max_cost_per_run_usd: Option<f64>,
    pub project_permissions: Option<Vec<String>>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct InvokeAgentPayload {
    pub prompt: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct InvocationPreview {
    pub runtime: String,
    pub agent_name: String,
    pub invocation: Invocation,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct AgentCapabilitiesDto {
    pub non_interactive: String,
    pub pty: String,
    pub json_stream: String,
    pub resume: String,
    pub tool_policy: String,
    pub verified: bool,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct DiscoveredAgentDto {
    pub id: String,
    pub display_name: String,
    pub binary_name: String,
    pub executable_path: String,
    pub version: Option<String>,
    pub version_probed: bool,
    pub adapter_tier: String,
    pub status: String,
    pub capabilities: AgentCapabilitiesDto,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct DiscoverySummaryDto {
    pub executables_found: usize,
    pub verified_integrations: usize,
    pub generic_adapters: usize,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct DiscoveryReportDto {
    pub scanned_at: DateTime<Utc>,
    pub agents: Vec<DiscoveredAgentDto>,
    pub summary: DiscoverySummaryDto,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct AgentSessionRecord {
    pub id: Uuid,
    pub organization_id: Uuid,
    pub project_id: Option<Uuid>,
    pub run_id: Option<Uuid>,
    pub task_id: Option<Uuid>,
    pub agent_registration_id: Option<Uuid>,
    pub runtime: String,
    pub program: String,
    pub args: Vec<String>,
    pub working_directory: Option<String>,
    pub status: String,
    pub pid: Option<i32>,
    pub native_session_id: Option<String>,
    pub exit_code: Option<i32>,
    pub created_at: DateTime<Utc>,
    pub ended_at: Option<DateTime<Utc>>,
    pub last_heartbeat_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct AgentSessionEventRecord {
    pub id: i64,
    pub session_id: Uuid,
    pub stream: String,
    pub kind: String,
    pub payload: serde_json::Value,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct AgentSessionDetail {
    pub session: AgentSessionRecord,
    pub output_history: String,
    pub events: Vec<AgentSessionEventRecord>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct KillSwitchResponse {
    pub terminated_session_ids: Vec<Uuid>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct SpawnAgentSessionPayload {
    pub agent_id: Option<Uuid>,
    pub runtime: Option<String>,
    pub command: Option<String>,
    #[serde(default)]
    pub args: Vec<String>,
    pub model: Option<String>,
    pub prompt: String,
    pub project_id: Option<Uuid>,
    pub run_id: Option<Uuid>,
    pub task_id: Option<Uuid>,
    pub working_directory: Option<String>,
    #[serde(default)]
    pub use_pty: bool,
    pub timeout_secs: Option<u64>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct SendSessionInputPayload {
    pub input: String,
}

fn default_enabled() -> bool {
    true
}

/// The runtime every vertical agent launches with. A worker CLI, not a provider: the model comes
/// from `KEPLER_WORKER_MODEL` at dispatch (`orchestrator/dispatch.rs::default_worker`).
pub const VERTICAL_AGENT_RUNTIME: &str = "opencode";

/// The 12 engineering verticals of the product, seeded as agents so a project's team roster has
/// a worker to pick from the day the project is created, not only after someone registers one by
/// hand. Slug and name are kept in step with `desktop/src/server/brain/verticals.ts`'s
/// `createDefaultVerticals`: the desktop's Agents and Teams pages read the same 12 by name.
/// Exactly one `reviewer` and one `monitor`: `teams::validate_roster` allows at most one of each.
pub const VERTICAL_AGENTS: [(&str, &str, &str); 12] = [
    ("v01-architecture", "Software Architecture", "worker"),
    ("v02-backend", "Backend Engineering", "worker"),
    ("v03-frontend", "Frontend Engineering", "worker"),
    ("v04-security", "Security Engineering", "reviewer"),
    ("v05-devops", "DevOps & Infrastructure", "worker"),
    ("v06-database", "Database & Data Engineering", "worker"),
    ("v07-qa", "QA & Test Engineering", "worker"),
    ("v08-ai-agents", "AI & Agent Engineering", "worker"),
    ("v09-code-review", "Code Review & Refactoring", "worker"),
    ("v10-product-ux", "Product & UX Engineering", "worker"),
    ("v11-documentation", "Documentation & Knowledge", "worker"),
    ("v12-release", "Release & Reliability", "monitor"),
];

/// What each vertical is told before its order, by slug. An agent the owner edited keeps its text.
pub const VERTICAL_PROMPTS: [(&str, &str); 12] = [
    ("v01-architecture", "You own the architecture. Keep module boundaries and dependency direction; prefer the smallest design that fits the code already there."),
    ("v02-backend", "You own the server side. Validate at trust boundaries, handle every error, and keep data changes transactional."),
    ("v03-frontend", "You own the interface. Reuse the project's components and tokens, cover loading, empty and error states, and keep it usable by keyboard."),
    ("v04-security", "You own security. Check authorization on every path, never log or print secrets, and refuse input you cannot validate."),
    ("v05-devops", "You own build, deploy and infrastructure. Keep scripts idempotent, pin versions, and never change production state from a task."),
    ("v06-database", "You own data. Migrations are additive and safe to run twice; write queries against the real schema and mind tenant isolation."),
    ("v07-qa", "You own tests. A new test fails without the change it covers; assert exact values and exercise the real path."),
    ("v08-ai-agents", "You own agents and model calls. Bound every loop and budget, treat model output as untrusted input, and keep prompts short."),
    ("v09-code-review", "You own refactoring. Change behaviour only when the order says so, and remove duplication you are asked to remove."),
    ("v10-product-ux", "You own the user's flow. Say what happens on screen, keep wording plain, and never promise what the product does not do."),
    ("v11-documentation", "You own documentation. Describe what the code does today, with commands that run as written."),
    ("v12-release", "You own releases. Keep versions and changelog consistent and prefer changes that can be rolled back."),
];
