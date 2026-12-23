//! Herdr fabric slices A1+A2/A3: the status, catalog, binding and routing
//! surface of Node's `desktop/src/server/autonomous/herdrRouter.ts`
//! (status, vertical binding, reconcile, register-cli and route-plan), plus
//! the session lifecycle in `sessions` (spawn, send, keys, split,
//! mcp-approval, capture, collect-evidence, diff, commit, apply-preview,
//! apply, open-pr, stop, close-worktree). `route-plan` still only plans:
//! `spawnSessions` is accepted for shape parity and creates nothing.
//!
//! Transport is socket-only, through `kepler-runner`'s Herdr client: the Node
//! CLI fallback (`herdr` binary subprocesses) and its `simulated_fallback`
//! execution mode are not ported. The socket-unreachable shapes are
//! deterministic and documented here:
//!
//! - `GET .../status` always answers 200 once auth and the host gate pass,
//!   with `runtime.socketReachable: false`, `installed: false` and
//!   `transportMode: "not_installed"` (Node's probe shape), the detail naming
//!   the resolved socket path and the runner's connect error.
//! - `POST .../reconcile` answers 409 `{error}` of the form
//!   `Herdr socket is unreachable at <path>: <runner error>` and audits the
//!   attempt with outcome `error` (Node returned a 200 result whose detail
//!   carried the same failure; A1 surfaces it as an error instead).
//! - `POST .../register-cli` still registers the agent, offline, exactly as
//!   Node registers agents for CLIs that are not operational.
//! - `POST .../route-plan` never contacts the socket and never spawns:
//!   `spawnSessions` is accepted for shape parity and currently has no
//!   effect and `createdSessions` is always empty. Single-session spawning
//!   is the `sessions` surface; dispatching a whole plan from route-plan is
//!   not ported. Session routes that cannot run without the socket answer
//!   in the shapes documented on `sessions`.
//!
//! Machine defaults mirror Node's store exactly: there are none
//! (`herdrMachines: []`), so `herdr_machines` starts empty per organization.
//! The twelve default vertical CLI bindings are Node's store seed and are
//! inserted per organization on first use.
//!
//! Gates: every route sits behind the host-workspace gate (Node mounts
//! `/autonomous/herdr` behind `allowHostWorkspace`), `read` is any
//! authenticated role, `runs:manage` maps to `can_create_project`, and
//! `governance:write` maps to `can_manage_members`, with Node's permission
//! strings in the refusal bodies.

pub mod agent_sessions;
pub mod catalog;
pub mod sessions;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Duration;

use axum::{
    extract::State,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, patch, post},
    Json, Router,
};
use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::{json, Value};
use utoipa::ToSchema;
use uuid::Uuid;

use catalog::{build_catalog, find_cli, runtime_for_cli, CliDefinition, HerdrCliProfile};
use kepler_runner::herdr_socket::Herdr;

use crate::{
    api::auth::node_error,
    audit::{audit_best_effort, NewAudit},
    auth::{AuthContext, Role},
    error::ApiError,
    governance::can_access_project_id,
    state::AppState,
};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/autonomous/herdr/status", get(herdr_status))
        .route(
            "/api/v1/autonomous/herdr/vertical-binding",
            patch(patch_vertical_binding),
        )
        .route("/api/v1/autonomous/herdr/reconcile", post(reconcile_herdr))
        .route(
            "/api/v1/autonomous/herdr/register-cli",
            post(register_herdr_cli),
        )
        .route(
            "/api/v1/autonomous/herdr/route-plan",
            post(route_herdr_plan),
        )
        .merge(sessions::router())
        .merge(agent_sessions::router())
}

/// Node's seeded `verticalCliBindings` (store.ts), in seed order.
pub const DEFAULT_BINDINGS: &[(&str, &str)] = &[
    ("v01-architecture", "gemini-cli"),
    ("v02-backend", "claude-code"),
    ("v03-frontend", "codex-cli"),
    ("v04-security", "opencode"),
    ("v05-devops", "github-copilot-cli"),
    ("v06-database", "claude-code"),
    ("v07-qa", "codex-cli"),
    ("v08-ai-agents", "gemini-cli"),
    ("v09-code-review", "opencode"),
    ("v10-product-ux", "cursor-agent"),
    ("v11-documentation", "gemini-cli"),
    ("v12-release", "github-copilot-cli"),
];

const ACCESS_DENIED: &str = "Access denied: you are not assigned to this project";
const PERSISTENCE_SEMANTICS: &str = "Herdr daemon keeps CLI agents alive across UI disconnects and restarts (resets on host reboot); use Reconcile to re-attach live panes or configure remote SSH runners.";
const REMEDIATION_HINT: &str = "Install Herdr from https://github.com/herdrdev/herdr on the workstation/runner host (or export HERDR_SOCKET_PATH) and install desired coding CLIs (claude, codex, opencode, gemini).";

async fn auth_or_node_error(
    state: &AppState,
    headers: &HeaderMap,
) -> Result<AuthContext, Response> {
    crate::api::auth::require_auth(state, headers)
        .await
        .map_err(|_| node_error(StatusCode::UNAUTHORIZED, "Authentication required"))
}

fn require_runs(role: Role) -> Result<(), Response> {
    if role.can_create_project() {
        Ok(())
    } else {
        Err(node_error(
            StatusCode::FORBIDDEN,
            "Insufficient role permissions (runs:manage required)",
        ))
    }
}

fn require_governance(role: Role) -> Result<(), Response> {
    if role.can_manage_members() {
        Ok(())
    } else {
        Err(node_error(
            StatusCode::FORBIDDEN,
            "Insufficient role permissions (governance:write required)",
        ))
    }
}

/// Node's `str(value, maxLen)`: non-strings become empty, strings are trimmed
/// and truncated to `max_chars` characters.
fn str_field(body: &Value, key: &str, max_chars: usize) -> String {
    match body.get(key).and_then(Value::as_str) {
        Some(text) => text.trim().chars().take(max_chars).collect(),
        None => String::new(),
    }
}

fn opt_str_field(body: &Value, key: &str, max_chars: usize) -> Option<String> {
    let text = str_field(body, key, max_chars);
    if text.is_empty() {
        None
    } else {
        Some(text)
    }
}

/// Whether `binary` resolves to a file on the given PATH value. Existence
/// only: socket-only transport never executes the binary (Node probed
/// `--version`; Rust does not run CLIs for the catalog).
fn binary_installed_in(binary: &str, path_var: &str) -> bool {
    if binary.is_empty() || binary.contains('/') {
        return !binary.is_empty() && PathBuf::from(binary).is_file();
    }
    std::env::split_paths(path_var).any(|dir| dir.join(binary).is_file())
}

pub(crate) fn binary_installed(binary: &str) -> bool {
    match std::env::var("PATH") {
        Ok(path_var) => binary_installed_in(binary, &path_var),
        Err(_) => false,
    }
}

/// The socket path the runner client will use. Mirrors Node's
/// `resolveHerdrSocketPath` sanitizing for `HERDR_SOCKET_PATH` (the same env
/// var both sides read), then the Rust client's own default
/// (`~/.config/herdr/herdr.sock`, else `/tmp/herdr.sock`): the Rust default
/// wins over Node's XDG candidates because the Rust client is the transport.
fn resolve_socket_path() -> PathBuf {
    if let Ok(configured) = std::env::var("HERDR_SOCKET_PATH") {
        let configured = configured.trim();
        let rejected = configured
            .chars()
            .any(|ch| matches!(ch, '\0' | '\r' | '\n' | ';' | '|' | '&' | '$' | '`'));
        if !configured.is_empty() && !rejected {
            let path = PathBuf::from(configured);
            return std::path::absolute(&path).unwrap_or(path);
        }
    }
    std::env::var("HOME")
        .map(|home| PathBuf::from(home).join(".config/herdr/herdr.sock"))
        .unwrap_or_else(|_| PathBuf::from("/tmp/herdr.sock"))
}

struct SocketProbe {
    socket_path: PathBuf,
    reachable: bool,
    active_panes: usize,
    error: Option<String>,
}

async fn probe_socket(timeout: Duration) -> SocketProbe {
    let socket_path = resolve_socket_path();
    let client = Herdr::with_socket_path(socket_path.clone()).with_timeout(timeout);
    match client.pane_list().await {
        Ok(panes) => SocketProbe {
            socket_path,
            reachable: true,
            active_panes: panes.len(),
            error: None,
        },
        Err(error) => SocketProbe {
            socket_path,
            reachable: false,
            active_panes: 0,
            error: Some(error.to_string()),
        },
    }
}

async fn audit_herdr(
    state: &AppState,
    context: &AuthContext,
    action: &str,
    resource_type: &str,
    resource_id: &str,
    outcome: &'static str,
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
            resource_id: Some(resource_id.to_string()),
            outcome,
            details,
        },
    )
    .await;
}

/// Whether a raw project id from the body passes Node's project access rule:
/// privileged roles always pass, an unparseable id never passes for others.
async fn project_body_allowed(state: &AppState, context: &AuthContext, raw: Option<&str>) -> bool {
    match raw {
        None => true,
        Some(text) => match text.parse::<Uuid>() {
            Ok(uuid) => can_access_project_id(state, context, Some(uuid)).await,
            Err(_) => matches!(context.role, Role::Owner | Role::Admin),
        },
    }
}

async fn deny_project(
    state: &AppState,
    context: &AuthContext,
    resource_type: &str,
    resource_id: &str,
    project_text: &str,
) -> Response {
    audit_herdr(
        state,
        context,
        &format!("{resource_type}:access_denied"),
        resource_type,
        resource_id,
        "denied",
        format!(
            "User \"{}\" is not a member of project \"{}\"",
            context.user.email, project_text
        ),
    )
    .await;
    node_error(StatusCode::FORBIDDEN, ACCESS_DENIED)
}

// ---------------------------------------------------------------------------
// Wire shapes (Node DTOs from shared/commandCenter.ts and apiClient.ts)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct HerdrRuntimeStatus {
    pub provider: String,
    pub installed: bool,
    #[serde(rename = "socketReachable")]
    pub socket_reachable: bool,
    #[serde(rename = "socketPath", skip_serializing_if = "Option::is_none")]
    pub socket_path: Option<String>,
    #[serde(rename = "transportMode")]
    pub transport_mode: String,
    #[serde(rename = "persistenceSemantics")]
    pub persistence_semantics: String,
    #[serde(rename = "activePanesDiscovered")]
    pub active_panes_discovered: usize,
    #[serde(rename = "installedCliCount")]
    pub installed_cli_count: usize,
    #[serde(rename = "totalCatalogClis")]
    pub total_catalog_clis: usize,
    #[serde(rename = "machinesCount")]
    pub machines_count: usize,
    #[serde(rename = "checkedAt")]
    pub checked_at: DateTime<Utc>,
    pub detail: String,
    #[serde(rename = "remediationHint", skip_serializing_if = "Option::is_none")]
    pub remediation_hint: Option<String>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct HerdrMachineRecord {
    pub id: String,
    pub label: String,
    #[serde(rename = "sshHost")]
    pub ssh_host: String,
    #[serde(rename = "sshUser", skip_serializing_if = "Option::is_none")]
    pub ssh_user: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub port: Option<i32>,
    #[serde(rename = "socketPath", skip_serializing_if = "Option::is_none")]
    pub socket_path: Option<String>,
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    #[serde(rename = "installedClis", skip_serializing_if = "Option::is_none")]
    pub installed_clis: Option<Vec<String>>,
    /// Mirror of `installedClis`: the persisted capabilities of the machine.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub capabilities: Option<Vec<String>>,
    #[serde(rename = "lastCheckedAt", skip_serializing_if = "Option::is_none")]
    pub last_checked_at: Option<DateTime<Utc>>,
    #[serde(rename = "lastError", skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
    #[serde(rename = "createdAt")]
    pub created_at: DateTime<Utc>,
    #[serde(rename = "updatedAt")]
    pub updated_at: DateTime<Utc>,
}

#[derive(sqlx::FromRow)]
struct MachineRow {
    id: String,
    label: String,
    ssh_host: String,
    ssh_user: Option<String>,
    host: Option<String>,
    port: Option<i32>,
    socket_path: Option<String>,
    status: String,
    notes: Option<String>,
    installed_clis: Vec<String>,
    last_checked_at: Option<DateTime<Utc>>,
    last_error: Option<String>,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

const MACHINE_COLUMNS: &str = "id, label, ssh_host, ssh_user, host, port, socket_path, \
    status, notes, installed_clis, last_checked_at, last_error, created_at, updated_at";

impl From<MachineRow> for HerdrMachineRecord {
    fn from(row: MachineRow) -> Self {
        let capabilities = if row.installed_clis.is_empty() {
            None
        } else {
            Some(row.installed_clis.clone())
        };
        HerdrMachineRecord {
            id: row.id,
            label: row.label,
            ssh_host: row.ssh_host,
            ssh_user: row.ssh_user,
            host: row.host,
            port: row.port,
            socket_path: row.socket_path,
            status: row.status,
            notes: row.notes,
            installed_clis: Some(row.installed_clis),
            capabilities,
            last_checked_at: row.last_checked_at,
            last_error: row.last_error,
            created_at: row.created_at,
            updated_at: row.updated_at,
        }
    }
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct HerdrAgentUsage {
    #[serde(rename = "totalTokens")]
    pub total_tokens: i64,
    #[serde(rename = "totalInputTokens")]
    pub total_input_tokens: i64,
    #[serde(rename = "totalOutputTokens")]
    pub total_output_tokens: i64,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct HerdrAgentRecord {
    pub id: String,
    pub name: String,
    #[serde(rename = "type")]
    pub agent_type: String,
    pub provider: String,
    #[serde(rename = "preferredCliId")]
    pub preferred_cli_id: String,
    #[serde(rename = "maxConcurrentRuns")]
    pub max_concurrent_runs: i64,
    #[serde(rename = "maxCostPerRunUsd")]
    pub max_cost_per_run_usd: f64,
    pub status: String,
    #[serde(rename = "adapterStatus")]
    pub adapter_status: String,
    pub availability: String,
    pub model: String,
    pub capabilities: Vec<String>,
    #[serde(rename = "supportedTools")]
    pub supported_tools: Vec<String>,
    #[serde(rename = "assignedVerticalIds")]
    pub assigned_vertical_ids: Vec<String>,
    #[serde(rename = "projectPermissions")]
    pub project_permissions: Vec<String>,
    #[serde(rename = "repositoryPermissions")]
    pub repository_permissions: Vec<String>,
    pub usage: HerdrAgentUsage,
    #[serde(rename = "totalCostUsd")]
    pub total_cost_usd: f64,
    #[serde(rename = "totalRuns")]
    pub total_runs: i64,
    #[serde(rename = "createdAt")]
    pub created_at: DateTime<Utc>,
    #[serde(rename = "updatedAt")]
    pub updated_at: DateTime<Utc>,
}

#[derive(sqlx::FromRow)]
struct HerdrAgentRow {
    slug: Option<String>,
    name: String,
    model: Option<String>,
    allowed_tools: Value,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

fn agent_type_for(profile: &CliDefinition) -> &'static str {
    if profile.recommended_vertical_ids.contains(&"v04-security")
        || profile
            .recommended_vertical_ids
            .contains(&"v09-code-review")
    {
        "review"
    } else if profile.recommended_vertical_ids.contains(&"v05-devops") {
        "devops"
    } else {
        "coding"
    }
}

/// Node's registered-agent DTO for one catalog profile. `operational` is the
/// socket-reachable-and-binary-present verdict at call time (Node froze it at
/// registration; A1 recomputes it from the live probe so the status surface
/// never claims a CLI is connected to a dead socket).
fn herdr_agent_dto(
    profile: &CliDefinition,
    capabilities: Vec<String>,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
    operational: bool,
) -> HerdrAgentRecord {
    HerdrAgentRecord {
        id: format!("agt-herdr-{}", profile.id),
        name: format!("{} (Herdr)", profile.name),
        agent_type: agent_type_for(profile).to_string(),
        provider: "herdr".to_string(),
        preferred_cli_id: profile.id.to_string(),
        max_concurrent_runs: 2,
        max_cost_per_run_usd: 10.0,
        status: if operational { "idle" } else { "offline" }.to_string(),
        adapter_status: if operational {
            "connected"
        } else {
            "unconfigured"
        }
        .to_string(),
        availability: if operational { "available" } else { "offline" }.to_string(),
        model: profile.id.to_string(),
        capabilities,
        supported_tools: [
            "herdr.spawn_pane",
            "herdr.send_prompt",
            "herdr.capture_output",
            "herdr.send_keys",
            "git.diff",
        ]
        .iter()
        .map(|tool| tool.to_string())
        .collect(),
        assigned_vertical_ids: profile
            .recommended_vertical_ids
            .iter()
            .map(|id| id.to_string())
            .collect(),
        project_permissions: Vec::new(),
        repository_permissions: Vec::new(),
        usage: HerdrAgentUsage {
            total_tokens: 0,
            total_input_tokens: 0,
            total_output_tokens: 0,
        },
        total_cost_usd: 0.0,
        total_runs: 0,
        created_at,
        updated_at,
    }
}

fn agent_row_to_dto(row: HerdrAgentRow, operational: bool) -> Option<HerdrAgentRecord> {
    let cli_id = row.slug.as_deref()?.strip_prefix("herdr-")?;
    let profile = find_cli(cli_id)?;
    let capabilities = row
        .allowed_tools
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(ToString::to_string)
                .collect()
        })
        .unwrap_or_default();
    let mut dto = herdr_agent_dto(
        profile,
        capabilities,
        row.created_at,
        row.updated_at,
        operational,
    );
    if !row.name.is_empty() {
        dto.name = row.name;
    }
    if let Some(model) = row.model.filter(|model| !model.is_empty()) {
        dto.model = model;
    }
    Some(dto)
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct HerdrFabricEntry {
    pub id: String,
    pub name: String,
    pub role: String,
    pub replaceable: bool,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct HerdrArchitecture {
    pub brain: String,
    #[serde(rename = "controlPlane")]
    pub control_plane: String,
    #[serde(rename = "executionFabric")]
    pub execution_fabric: Vec<HerdrFabricEntry>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct HerdrStatusResponse {
    pub runtime: HerdrRuntimeStatus,
    pub catalog: Vec<HerdrCliProfile>,
    pub sessions: Vec<sessions::HerdrSessionRecord>,
    pub machines: Vec<HerdrMachineRecord>,
    #[serde(rename = "registeredAgents")]
    pub registered_agents: Vec<HerdrAgentRecord>,
    #[serde(rename = "verticalCliBindings")]
    pub vertical_cli_bindings: BTreeMap<String, String>,
    pub architecture: HerdrArchitecture,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct VerticalBindingResponse {
    #[serde(rename = "verticalId")]
    pub vertical_id: String,
    #[serde(rename = "cliId")]
    pub cli_id: String,
    #[serde(rename = "verticalCliBindings")]
    pub vertical_cli_bindings: BTreeMap<String, String>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct HerdrReconcileResult {
    #[serde(rename = "checkedAt")]
    pub checked_at: DateTime<Utc>,
    #[serde(rename = "discoveredPanes")]
    pub discovered_panes: usize,
    #[serde(rename = "reattachedCount")]
    pub reattached_count: usize,
    #[serde(rename = "adoptedCount")]
    pub adopted_count: usize,
    #[serde(rename = "stoppedOrphanCount")]
    pub stopped_orphan_count: usize,
    #[serde(rename = "adoptedSessionIds")]
    pub adopted_session_ids: Vec<String>,
    #[serde(rename = "stoppedSessionIds")]
    pub stopped_session_ids: Vec<String>,
    pub detail: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct HerdrReconcileResponse {
    pub result: HerdrReconcileResult,
    pub sessions: Vec<sessions::HerdrSessionRecord>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct RegisterCliResponse {
    pub agent: HerdrAgentRecord,
    #[serde(rename = "alreadyRegistered")]
    pub already_registered: bool,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct HerdrRoutingRecommendation {
    #[serde(rename = "stepId")]
    pub step_id: String,
    #[serde(rename = "stepTitle")]
    pub step_title: String,
    #[serde(rename = "verticalId")]
    pub vertical_id: String,
    #[serde(rename = "recommendedCliId")]
    pub recommended_cli_id: String,
    #[serde(rename = "recommendedCliName")]
    pub recommended_cli_name: String,
    #[serde(rename = "supportTier")]
    pub support_tier: String,
    pub rationale: String,
    #[serde(rename = "machineId", skip_serializing_if = "Option::is_none")]
    pub machine_id: Option<String>,
    #[serde(rename = "machineLabel", skip_serializing_if = "Option::is_none")]
    pub machine_label: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct RoutePlanResponse {
    #[serde(rename = "planId")]
    pub plan_id: Uuid,
    pub recommendations: Vec<HerdrRoutingRecommendation>,
    #[serde(rename = "createdSessions")]
    pub created_sessions: Vec<sessions::HerdrSessionRecord>,
}

// ---------------------------------------------------------------------------
// Persistence
// ---------------------------------------------------------------------------

async fn seed_bindings_if_empty(state: &AppState, organization_id: Uuid) -> anyhow::Result<()> {
    let count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM vertical_cli_bindings WHERE organization_id = $1")
            .bind(organization_id)
            .fetch_one(&state.db)
            .await?;
    if count > 0 {
        return Ok(());
    }
    let mut tx = state.db.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtext($1))")
        .bind(format!("herdr-vertical-bindings:{organization_id}"))
        .execute(&mut *tx)
        .await?;
    for (vertical_id, cli_id) in DEFAULT_BINDINGS {
        sqlx::query(
            "INSERT INTO vertical_cli_bindings (organization_id, vertical_id, cli_id) \
             VALUES ($1, $2, $3) ON CONFLICT (organization_id, vertical_id) DO NOTHING",
        )
        .bind(organization_id)
        .bind(vertical_id)
        .bind(cli_id)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(())
}

async fn load_bindings(
    state: &AppState,
    organization_id: Uuid,
) -> anyhow::Result<BTreeMap<String, String>> {
    let rows: Vec<(String, String)> = sqlx::query_as(
        "SELECT vertical_id, cli_id FROM vertical_cli_bindings WHERE organization_id = $1",
    )
    .bind(organization_id)
    .fetch_all(&state.db)
    .await?;
    Ok(rows.into_iter().collect())
}

async fn load_machines(
    state: &AppState,
    organization_id: Uuid,
) -> anyhow::Result<Vec<HerdrMachineRecord>> {
    let rows = sqlx::query_as::<_, MachineRow>(&format!(
        "SELECT {MACHINE_COLUMNS} FROM herdr_machines \
         WHERE organization_id = $1 ORDER BY created_at ASC, id ASC"
    ))
    .bind(organization_id)
    .fetch_all(&state.db)
    .await?;
    Ok(rows.into_iter().map(HerdrMachineRecord::from).collect())
}

async fn load_machine(
    state: &AppState,
    organization_id: Uuid,
    machine_id: &str,
) -> anyhow::Result<Option<HerdrMachineRecord>> {
    let row = sqlx::query_as::<_, MachineRow>(&format!(
        "SELECT {MACHINE_COLUMNS} FROM herdr_machines \
         WHERE organization_id = $1 AND id = $2"
    ))
    .bind(organization_id)
    .bind(machine_id)
    .fetch_optional(&state.db)
    .await?;
    Ok(row.map(HerdrMachineRecord::from))
}

const HERDR_AGENT_COLUMNS: &str = "slug, name, model, allowed_tools, created_at, updated_at";

async fn load_herdr_agent_row(
    state: &AppState,
    organization_id: Uuid,
    cli_id: &str,
) -> anyhow::Result<Option<HerdrAgentRow>> {
    let row = sqlx::query_as::<_, HerdrAgentRow>(&format!(
        "SELECT {HERDR_AGENT_COLUMNS} FROM agent_registrations \
         WHERE organization_id = $1 AND slug = $2"
    ))
    .bind(organization_id)
    .bind(format!("herdr-{cli_id}"))
    .fetch_optional(&state.db)
    .await?;
    Ok(row)
}

async fn load_registered_agents(
    state: &AppState,
    organization_id: Uuid,
    probe: &SocketProbe,
) -> anyhow::Result<Vec<HerdrAgentRecord>> {
    let rows = sqlx::query_as::<_, HerdrAgentRow>(&format!(
        "SELECT {HERDR_AGENT_COLUMNS} FROM agent_registrations \
         WHERE organization_id = $1 AND slug LIKE 'herdr-%' \
         ORDER BY created_at ASC, slug ASC"
    ))
    .bind(organization_id)
    .fetch_all(&state.db)
    .await?;
    let mut agents = Vec::new();
    for row in rows {
        let cli_id = row
            .slug
            .as_deref()
            .and_then(|slug| slug.strip_prefix("herdr-"))
            .unwrap_or_default()
            .to_string();
        let operational = probe.reachable
            && find_cli(&cli_id).is_some_and(|profile| binary_installed(profile.binary));
        if let Some(dto) = agent_row_to_dto(row, operational) {
            agents.push(dto);
        }
    }
    Ok(agents)
}

// ---------------------------------------------------------------------------
// Pure routing (Node's buildHerdrPlanRouting + binding override)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RouteStepInput {
    pub id: String,
    pub title: String,
    pub vertical_id: String,
}

/// The machine a recommendation is allocated to, when one was resolved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MachineRef {
    pub id: String,
    pub label: String,
}

fn default_cli_for_vertical(vertical_id: &str) -> (&'static CliDefinition, &'static str) {
    let pick = |cli_id: &str, rationale: &'static str| {
        (
            find_cli(cli_id).expect("routing defaults are catalog ids"),
            rationale,
        )
    };
    match vertical_id {
        "v02-backend" | "v06-database" => pick(
            "claude-code",
            "Backend & data layer engineering routed to Claude Code (full session resume + multi-file edits).",
        ),
        "v03-frontend" | "v10-product-ux" => pick(
            "codex-cli",
            "Frontend & UI implementation routed to Codex CLI (full session resume + fast component iteration).",
        ),
        "v04-security" | "v09-code-review" => pick(
            "opencode",
            "Independent Security & Code Review routed to OpenCode (model separation from coding agent).",
        ),
        "v01-architecture" | "v11-documentation" | "v08-ai-agents" => pick(
            "gemini-cli",
            "Architecture & cross-repo documentation routed to Gemini CLI (long-context comprehension).",
        ),
        "v05-devops" | "v12-release" => pick(
            "github-copilot-cli",
            "DevOps & GitHub CI/CD release operations routed to GitHub Copilot CLI (terminal-state tracked).",
        ),
        _ => pick(
            "amp",
            "QA & general verification routed to Amp CLI (full session resume).",
        ),
    }
}

fn build_recommendations(
    steps: &[RouteStepInput],
    bindings: &BTreeMap<String, String>,
    machine: Option<&MachineRef>,
) -> Vec<HerdrRoutingRecommendation> {
    steps
        .iter()
        .map(|step| {
            let bound = bindings
                .get(&step.vertical_id)
                .and_then(|cli_id| find_cli(cli_id));
            let (profile, rationale) = match bound {
                Some(profile) => (profile, "Uses the configured CLI for this agent profile."),
                None => default_cli_for_vertical(&step.vertical_id),
            };
            HerdrRoutingRecommendation {
                step_id: step.id.clone(),
                step_title: step.title.clone(),
                vertical_id: step.vertical_id.clone(),
                recommended_cli_id: profile.id.to_string(),
                recommended_cli_name: profile.name.to_string(),
                support_tier: profile.support_tier.to_string(),
                rationale: rationale.to_string(),
                machine_id: machine.map(|machine| machine.id.clone()),
                machine_label: machine.map(|machine| machine.label.clone()),
            }
        })
        .collect()
}

fn steps_from_plan_value(steps: &Value) -> Vec<RouteStepInput> {
    let Some(items) = steps.as_array() else {
        return Vec::new();
    };
    items
        .iter()
        .map(|item| RouteStepInput {
            id: item
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            title: item
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            vertical_id: item
                .get("verticalId")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Handlers
// ---------------------------------------------------------------------------

#[utoipa::path(
    get,
    path = "/api/v1/autonomous/herdr/status",
    tag = "runs",
    responses(
        (status = 200, description = "Herdr runtime status, catalog, machines, registered agents and vertical bindings", body = HerdrStatusResponse),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Host workspace closed", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn herdr_status(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = crate::repositories::host_gate() {
        return response;
    }
    let org = context.organization.id;
    if let Err(error) = seed_bindings_if_empty(&state, org).await {
        return ApiError::internal(error).into_response();
    }
    let bindings = match load_bindings(&state, org).await {
        Ok(bindings) => bindings,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let machines = match load_machines(&state, org).await {
        Ok(machines) => machines,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let probe = probe_socket(Duration::from_millis(1500)).await;
    let catalog = build_catalog(binary_installed);
    let installed_cli_count = catalog
        .iter()
        .filter(|profile| profile.binary_installed_locally)
        .count();
    let registered_agents = match load_registered_agents(&state, org, &probe).await {
        Ok(agents) => agents,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let visible_sessions = match sessions::load_visible_sessions(&state, &context).await {
        Ok(sessions) => sessions,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let socket_path_text = probe.socket_path.display().to_string();
    let (detail, remediation_hint) = if probe.reachable {
        (
            format!(
                "Herdr Unix socket reachable at {socket_path_text} ({} active pane(s); {installed_cli_count}/{} CLI binaries detected).",
                probe.active_panes,
                catalog.len()
            ),
            None,
        )
    } else {
        (
            format!(
                "Herdr Unix socket is not reachable at {socket_path_text} ({}). Install Herdr locally or add a remote SSH machine runner.",
                probe.error.as_deref().unwrap_or("unknown error")
            ),
            Some(REMEDIATION_HINT.to_string()),
        )
    };
    let runtime = HerdrRuntimeStatus {
        provider: "herdr".to_string(),
        installed: probe.reachable,
        socket_reachable: probe.reachable,
        socket_path: Some(socket_path_text),
        transport_mode: if probe.reachable {
            "socket_api".to_string()
        } else {
            "not_installed".to_string()
        },
        persistence_semantics: PERSISTENCE_SEMANTICS.to_string(),
        active_panes_discovered: probe.active_panes,
        installed_cli_count,
        total_catalog_clis: catalog.len(),
        machines_count: machines.len(),
        checked_at: Utc::now(),
        detail,
        remediation_hint,
    };
    Json(HerdrStatusResponse {
        runtime,
        catalog,
        sessions: visible_sessions,
        machines,
        registered_agents,
        vertical_cli_bindings: bindings,
        architecture: HerdrArchitecture {
            brain: "Central Brain + Engineering Governor (decides, plans, assigns, verifies)"
                .to_string(),
            control_plane:
                "EROS Control Plane + Policy Engine (policy, approvals, budgets, tasks, evidence)"
                    .to_string(),
            execution_fabric: vec![
                HerdrFabricEntry {
                    id: "herdr".to_string(),
                    name: "Herdr Multi-CLI Runtime".to_string(),
                    role: "Persistent CLI panes, remote SSH runners & live streaming".to_string(),
                    replaceable: true,
                },
                HerdrFabricEntry {
                    id: "openhands".to_string(),
                    name: "OpenHands Agent Server".to_string(),
                    role: "Sandboxed remote coding agent SDK".to_string(),
                    replaceable: true,
                },
                HerdrFabricEntry {
                    id: "mcp".to_string(),
                    name: "Unified Store MCP (HTTP + Stdio)".to_string(),
                    role: "Governed external & local tool protocol".to_string(),
                    replaceable: true,
                },
                HerdrFabricEntry {
                    id: "github".to_string(),
                    name: "GitHub REST & Actions".to_string(),
                    role: "Repositories, PRs & CI/CD pipelines".to_string(),
                    replaceable: true,
                },
            ],
        },
    })
    .into_response()
}

#[utoipa::path(
    patch,
    path = "/api/v1/autonomous/herdr/vertical-binding",
    tag = "runs",
    request_body(content = serde_json::Value, description = "Fields: `verticalId`, `cliId`."),
    responses(
        (status = 200, description = "Vertical bound to a Herdr CLI", body = VerticalBindingResponse),
        (status = 400, description = "Unknown Herdr CLI", body = crate::api::auth::NodeErrorBody),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions or host workspace closed", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "Vertical not found", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn patch_vertical_binding(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = crate::repositories::host_gate() {
        return response;
    }
    if let Err(response) = require_governance(context.role) {
        return response;
    }
    let vertical_id = str_field(&body, "verticalId", 60);
    let cli_id = str_field(&body, "cliId", 60);
    let org = context.organization.id;
    if let Err(error) = crate::brain::verticals::seed_defaults_if_empty(&state, org).await {
        return ApiError::internal(error).into_response();
    }
    let vertical: Option<(String, String, String)> = match sqlx::query_as(
        "SELECT id, code, name FROM engineering_verticals \
         WHERE organization_id = $1 AND id = $2",
    )
    .bind(org)
    .bind(&vertical_id)
    .fetch_optional(&state.db)
    .await
    {
        Ok(row) => row,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let Some((_id, code, name)) = vertical else {
        return node_error(
            StatusCode::NOT_FOUND,
            format!("Vertical agent \"{vertical_id}\" not found"),
        );
    };
    let Some(profile) = find_cli(&cli_id) else {
        return node_error(
            StatusCode::BAD_REQUEST,
            format!("Unknown Herdr CLI \"{cli_id}\""),
        );
    };
    if let Err(error) = seed_bindings_if_empty(&state, org).await {
        return ApiError::internal(error).into_response();
    }
    if let Err(error) = sqlx::query(
        "INSERT INTO vertical_cli_bindings (organization_id, vertical_id, cli_id) \
         VALUES ($1, $2, $3) \
         ON CONFLICT (organization_id, vertical_id) \
         DO UPDATE SET cli_id = EXCLUDED.cli_id, updated_at = now()",
    )
    .bind(org)
    .bind(&vertical_id)
    .bind(&cli_id)
    .execute(&state.db)
    .await
    {
        return ApiError::internal(error).into_response();
    }
    audit_herdr(
        &state,
        &context,
        "herdr:bind_vertical_cli",
        "vertical",
        &vertical_id,
        "success",
        format!(
            "Bound vertical agent {code} ({name}) -> Herdr CLI {} ({})",
            profile.name, profile.support_tier
        ),
    )
    .await;
    let bindings = match load_bindings(&state, org).await {
        Ok(bindings) => bindings,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    Json(VerticalBindingResponse {
        vertical_id,
        cli_id,
        vertical_cli_bindings: bindings,
    })
    .into_response()
}

#[utoipa::path(
    post,
    path = "/api/v1/autonomous/herdr/reconcile",
    tag = "runs",
    request_body(content = serde_json::Value, description = "Fields: `machineId`, `projectId`."),
    responses(
        (status = 200, description = "Herdr panes reconciled", body = HerdrReconcileResponse),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions, project access denied or host workspace closed", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "Herdr machine not found", body = crate::api::auth::NodeErrorBody),
        (status = 409, description = "Herdr socket unreachable", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn reconcile_herdr(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = crate::repositories::host_gate() {
        return response;
    }
    if let Err(response) = require_runs(context.role) {
        return response;
    }
    let org = context.organization.id;
    let machine_id = opt_str_field(&body, "machineId", 80);
    let project_id = opt_str_field(&body, "projectId", 80);
    let machine = match &machine_id {
        Some(id) => match load_machine(&state, org, id).await {
            Ok(machine) => machine,
            Err(error) => return ApiError::internal(error).into_response(),
        },
        None => None,
    };
    if machine_id.is_some() && machine.is_none() {
        return node_error(StatusCode::NOT_FOUND, "Selected Herdr machine not found.");
    }
    if let Some(project_text) = project_id.as_deref() {
        if !project_body_allowed(&state, &context, Some(project_text)).await {
            return deny_project(&state, &context, "herdr_fabric", project_text, project_text)
                .await;
        }
    }
    let resource_id = machine
        .as_ref()
        .map(|machine| machine.id.clone())
        .unwrap_or_else(|| "local".to_string());
    let probe = probe_socket(Duration::from_millis(2500)).await;
    if !probe.reachable {
        let message = format!(
            "Herdr socket is unreachable at {}: {}",
            probe.socket_path.display(),
            probe.error.as_deref().unwrap_or("unknown error")
        );
        audit_herdr(
            &state,
            &context,
            "herdr:reconcile",
            "herdr_fabric",
            &resource_id,
            "error",
            message.clone(),
        )
        .await;
        return node_error(StatusCode::CONFLICT, message);
    }
    let checked_at = Utc::now();
    let live_panes = Herdr::with_socket_path(probe.socket_path.clone())
        .with_timeout(Duration::from_millis(2500))
        .pane_list()
        .await
        .unwrap_or_default();
    let live_ids: std::collections::BTreeSet<String> =
        live_panes.iter().map(|pane| pane.pane_id.clone()).collect();
    let outcome = match sessions::reconcile_persisted_sessions(
        &state,
        org,
        machine.as_ref().map(|machine| machine.label.as_str()),
        &live_ids,
        checked_at,
    )
    .await
    {
        Ok(outcome) => outcome,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let visible = match sessions::load_visible_sessions(&state, &context).await {
        Ok(sessions) => sessions,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let detail = outcome.detail.clone();
    audit_herdr(
        &state,
        &context,
        "herdr:reconcile",
        "herdr_fabric",
        &resource_id,
        "success",
        detail.clone(),
    )
    .await;
    Json(HerdrReconcileResponse {
        result: HerdrReconcileResult {
            checked_at,
            discovered_panes: outcome.discovered_panes,
            reattached_count: outcome.reattached_count,
            adopted_count: 0,
            stopped_orphan_count: outcome.stopped_orphan_count,
            adopted_session_ids: Vec::new(),
            stopped_session_ids: outcome.stopped_session_ids,
            detail,
        },
        sessions: visible,
    })
    .into_response()
}

#[utoipa::path(
    post,
    path = "/api/v1/autonomous/herdr/register-cli",
    tag = "runs",
    request_body(content = serde_json::Value, description = "Fields: `cliId`."),
    responses(
        (status = 201, description = "Herdr CLI registered as an agent", body = RegisterCliResponse),
        (status = 200, description = "Herdr CLI already registered", body = RegisterCliResponse),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions or host workspace closed", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "Unknown Herdr CLI profile", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn register_herdr_cli(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = crate::repositories::host_gate() {
        return response;
    }
    if let Err(response) = require_runs(context.role) {
        return response;
    }
    let cli_id = str_field(&body, "cliId", 60);
    let Some(profile) = find_cli(&cli_id) else {
        return node_error(
            StatusCode::NOT_FOUND,
            format!("Unknown Herdr CLI profile \"{cli_id}\""),
        );
    };
    let org = context.organization.id;
    let probe = probe_socket(Duration::from_millis(1500)).await;
    let operational = probe.reachable && binary_installed(profile.binary);
    if let Ok(Some(existing)) = load_herdr_agent_row(&state, org, profile.id).await {
        if let Some(dto) = agent_row_to_dto(existing, operational) {
            return Json(RegisterCliResponse {
                agent: dto,
                already_registered: true,
            })
            .into_response();
        }
    }
    let mut capabilities: Vec<String> = profile
        .default_capabilities
        .iter()
        .map(|capability| capability.to_string())
        .collect();
    capabilities.push(format!("herdr:{}", profile.support_tier));
    let inserted = sqlx::query_as::<_, HerdrAgentRow>(&format!(
        "INSERT INTO agent_registrations \
             (id, organization_id, project_id, name, runtime, command, args, env, \
              allowed_tools, disallowed_tools, model, enabled, slug, system_prompt) \
         VALUES ($1, $2, NULL, $3, $4, $5, $6, $7, $8, $9, $10, true, $11, '') \
         RETURNING {HERDR_AGENT_COLUMNS}"
    ))
    .bind(Uuid::new_v4())
    .bind(org)
    .bind(format!("{} (Herdr)", profile.name))
    .bind(runtime_for_cli(profile.id))
    .bind(profile.binary)
    .bind(json!([]))
    .bind(json!({}))
    .bind(json!(capabilities))
    .bind(json!([]))
    .bind(profile.id)
    .bind(format!("herdr-{}", profile.id))
    .fetch_one(&state.db)
    .await;
    let row = match inserted {
        Ok(row) => row,
        Err(error) => {
            // A concurrent registration won the slug; report it as Node's
            // already-registered answer instead of an insert failure.
            if let Ok(Some(existing)) = load_herdr_agent_row(&state, org, profile.id).await {
                if let Some(dto) = agent_row_to_dto(existing, operational) {
                    return Json(RegisterCliResponse {
                        agent: dto,
                        already_registered: true,
                    })
                    .into_response();
                }
            }
            return ApiError::internal(error).into_response();
        }
    };
    let Some(dto) = agent_row_to_dto(row, operational) else {
        return node_error(
            StatusCode::NOT_FOUND,
            format!("Unknown Herdr CLI profile \"{cli_id}\""),
        );
    };
    audit_herdr(
        &state,
        &context,
        "herdr:register_cli_agent",
        "agent",
        &dto.id,
        "success",
        format!(
            "Registered {} in Unified Agent Registry via Herdr Execution Fabric (tier={}, operational={})",
            profile.name, profile.support_tier, operational
        ),
    )
    .await;
    (
        StatusCode::CREATED,
        Json(RegisterCliResponse {
            agent: dto,
            already_registered: false,
        }),
    )
        .into_response()
}

#[utoipa::path(
    post,
    path = "/api/v1/autonomous/herdr/route-plan",
    tag = "runs",
    request_body(content = serde_json::Value, description = "Fields: `planId`, `machineId`."),
    responses(
        (status = 200, description = "Plan routing recommendations", body = RoutePlanResponse),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions, project access denied or host workspace closed", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "Orchestration plan not found", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn route_herdr_plan(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = crate::repositories::host_gate() {
        return response;
    }
    if let Err(response) = require_runs(context.role) {
        return response;
    }
    let org = context.organization.id;
    let plan_id_text = str_field(&body, "planId", 80);
    let machine_id = opt_str_field(&body, "machineId", 80);
    // `spawnSessions` stays planning-only: accepted for parity, no panes
    // are spawned and nothing is audited (Node audits only its spawn branch).
    let plan_uuid = plan_id_text.parse::<Uuid>().ok();
    let plan: Option<(Option<Uuid>, Value)> = match plan_uuid {
        Some(uuid) => {
            match sqlx::query_as::<_, (Option<Uuid>, Value)>(
                "SELECT project_id, steps FROM brain_plans \
                 WHERE organization_id = $1 AND id = $2",
            )
            .bind(org)
            .bind(uuid)
            .fetch_optional(&state.db)
            .await
            {
                Ok(row) => row,
                Err(error) => return ApiError::internal(error).into_response(),
            }
        }
        None => None,
    };
    let Some((project_id, steps_value)) = plan else {
        return node_error(StatusCode::NOT_FOUND, "Orchestration plan not found");
    };
    let plan_id = plan_uuid.expect("a loaded plan has a parsed id");
    if let Some(project_uuid) = project_id {
        if !can_access_project_id(&state, &context, Some(project_uuid)).await {
            return deny_project(
                &state,
                &context,
                "herdr_fabric",
                &plan_id.to_string(),
                &project_uuid.to_string(),
            )
            .await;
        }
    }
    if let Err(error) = seed_bindings_if_empty(&state, org).await {
        return ApiError::internal(error).into_response();
    }
    let bindings = match load_bindings(&state, org).await {
        Ok(bindings) => bindings,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    // Node parity: an explicit machine id that does not resolve is treated
    // as local here (reconcile is the route that 404s on an unknown machine).
    let machine_ref = match &machine_id {
        Some(id) => match load_machine(&state, org, id).await {
            Ok(Some(machine)) => Some(MachineRef {
                id: machine.id,
                label: machine.label,
            }),
            Ok(None) => None,
            Err(error) => return ApiError::internal(error).into_response(),
        },
        None => None,
    };
    let steps = steps_from_plan_value(&steps_value);
    let recommendations = build_recommendations(&steps, &bindings, machine_ref.as_ref());
    Json(RoutePlanResponse {
        plan_id,
        recommendations,
        created_sessions: Vec::new(),
    })
    .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bindings(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(vertical, cli)| (vertical.to_string(), cli.to_string()))
            .collect()
    }

    fn step(id: &str, title: &str, vertical_id: &str) -> RouteStepInput {
        RouteStepInput {
            id: id.to_string(),
            title: title.to_string(),
            vertical_id: vertical_id.to_string(),
        }
    }

    #[test]
    fn catalog_transcribes_the_node_definitions() {
        assert_eq!(catalog::CLI_DEFINITIONS.len(), 24);
        let mut ids: Vec<&str> = catalog::CLI_DEFINITIONS
            .iter()
            .map(|definition| definition.id)
            .collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), 24, "catalog ids are unique");
        let claude = find_cli("claude-code").expect("claude-code present");
        assert_eq!(claude.binary, "claude");
        assert_eq!(claude.support_tier, "full_session_resume");
        assert_eq!(claude.model_flag, Some(("--model", "space")));
        assert_eq!(claude.models, &["sonnet", "opus", "haiku"]);
        let copilot = find_cli("github-copilot-cli").expect("copilot present");
        assert_eq!(copilot.support_tier, "terminal_state_only");
        assert!(!copilot.supports_session_resume);
        assert!(find_cli("nope").is_none());
        let profiles = build_catalog(|_| false);
        assert_eq!(profiles.len(), 24);
        assert!(profiles
            .iter()
            .all(|profile| !profile.binary_installed_locally));
    }

    #[test]
    fn default_bindings_match_the_node_store_seed() {
        assert_eq!(DEFAULT_BINDINGS.len(), 12);
        let map: BTreeMap<String, String> = DEFAULT_BINDINGS
            .iter()
            .map(|(vertical, cli)| (vertical.to_string(), cli.to_string()))
            .collect();
        assert_eq!(map["v01-architecture"], "gemini-cli");
        assert_eq!(map["v02-backend"], "claude-code");
        assert_eq!(map["v03-frontend"], "codex-cli");
        assert_eq!(map["v04-security"], "opencode");
        assert_eq!(map["v05-devops"], "github-copilot-cli");
        assert_eq!(map["v06-database"], "claude-code");
        assert_eq!(map["v07-qa"], "codex-cli");
        assert_eq!(map["v08-ai-agents"], "gemini-cli");
        assert_eq!(map["v09-code-review"], "opencode");
        assert_eq!(map["v10-product-ux"], "cursor-agent");
        assert_eq!(map["v11-documentation"], "gemini-cli");
        assert_eq!(map["v12-release"], "github-copilot-cli");
    }

    #[test]
    fn machine_seed_shape_serializes_node_fields_plus_socket_and_capabilities() {
        // Node seeds no machines (`herdrMachines: []`); the wire shape still
        // carries every Node HerdrMachine field, options omitted when absent.
        let machine = HerdrMachineRecord {
            id: "m1".to_string(),
            label: "runner-1".to_string(),
            ssh_host: "runner.example.invalid".to_string(),
            ssh_user: None,
            host: None,
            port: None,
            socket_path: Some("/tmp/herdr.sock".to_string()),
            status: "connected".to_string(),
            notes: None,
            installed_clis: Some(vec!["claude".to_string()]),
            capabilities: Some(vec!["claude".to_string()]),
            last_checked_at: None,
            last_error: None,
            created_at: Utc::now(),
            updated_at: Utc::now(),
        };
        let value = serde_json::to_value(&machine).expect("machine json");
        assert_eq!(value["id"], "m1");
        assert_eq!(value["sshHost"], "runner.example.invalid");
        assert_eq!(value["socketPath"], "/tmp/herdr.sock");
        assert_eq!(value["capabilities"], json!(["claude"]));
        assert_eq!(value["installedClis"], json!(["claude"]));
        assert!(value.get("sshUser").is_none());
        assert!(value.get("lastError").is_none());
    }

    #[test]
    fn routing_defaults_follow_the_node_switch() {
        let cases = [
            ("v02-backend", "claude-code"),
            ("v06-database", "claude-code"),
            ("v03-frontend", "codex-cli"),
            ("v10-product-ux", "codex-cli"),
            ("v04-security", "opencode"),
            ("v09-code-review", "opencode"),
            ("v01-architecture", "gemini-cli"),
            ("v11-documentation", "gemini-cli"),
            ("v08-ai-agents", "gemini-cli"),
            ("v05-devops", "github-copilot-cli"),
            ("v12-release", "github-copilot-cli"),
            ("v07-qa", "amp"),
            ("v99-unknown", "amp"),
        ];
        for (vertical_id, expected_cli) in cases {
            let (profile, _rationale) = default_cli_for_vertical(vertical_id);
            assert_eq!(profile.id, expected_cli, "{vertical_id}");
        }
        let (_amp, rationale) = default_cli_for_vertical("v07-qa");
        assert_eq!(
            rationale,
            "QA & general verification routed to Amp CLI (full session resume)."
        );
    }

    #[test]
    fn binding_override_wins_and_unknown_binding_falls_back() {
        let steps = vec![
            step("s1", "Backend", "v02-backend"),
            step("s2", "Security", "v04-security"),
            step("s3", "Custom", "v99-custom"),
        ];
        let machine = MachineRef {
            id: "m1".to_string(),
            label: "runner-1".to_string(),
        };
        let recs = build_recommendations(
            &steps,
            &bindings(&[("v02-backend", "opencode"), ("v04-security", "not-a-cli")]),
            Some(&machine),
        );
        assert_eq!(recs.len(), 3);
        assert_eq!(recs[0].recommended_cli_id, "opencode");
        assert_eq!(recs[0].recommended_cli_name, "OpenCode");
        assert_eq!(recs[0].support_tier, "full_session_resume");
        assert_eq!(
            recs[0].rationale,
            "Uses the configured CLI for this agent profile."
        );
        // Unknown bound CLI: Node keeps the switch recommendation.
        assert_eq!(recs[1].recommended_cli_id, "opencode");
        assert!(recs[1].rationale.contains("Security & Code Review"));
        assert_eq!(recs[2].recommended_cli_id, "amp");
        for rec in &recs {
            assert_eq!(rec.machine_id.as_deref(), Some("m1"));
            assert_eq!(rec.machine_label.as_deref(), Some("runner-1"));
        }
        let local = build_recommendations(&steps, &BTreeMap::new(), None);
        assert!(local.iter().all(|rec| rec.machine_id.is_none()));
        assert_eq!(local[0].recommended_cli_id, "claude-code");
    }

    #[test]
    fn plan_steps_parse_id_title_and_vertical() {
        let value = json!([
            {"id": "a", "title": "First", "verticalId": "v02-backend", "status": "pending"},
            {"id": "b", "title": "Second", "verticalId": "v04-security"},
            "garbage",
            42
        ]);
        let steps = steps_from_plan_value(&value);
        assert_eq!(steps.len(), 4);
        assert_eq!(steps[0].vertical_id, "v02-backend");
        assert_eq!(steps[1].title, "Second");
        assert_eq!(steps[2].id, "");
        assert!(steps_from_plan_value(&json!({"nope": true})).is_empty());
    }

    #[test]
    fn binary_probe_uses_path_existence_only() {
        let dir = std::env::temp_dir().join(format!("kepler-herdr-path-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        std::fs::write(dir.join("faketool"), b"#!/bin/sh\n").expect("fake tool");
        let path_var = dir.display().to_string();
        assert!(binary_installed_in("faketool", &path_var));
        assert!(!binary_installed_in("missing-tool", &path_var));
        assert!(!binary_installed_in("", &path_var));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn socket_path_env_is_sanitized_like_node() {
        let previous = std::env::var("HERDR_SOCKET_PATH").ok();
        std::env::set_var("HERDR_SOCKET_PATH", "  /tmp/kepler-test-herdr.sock  ");
        let resolved = resolve_socket_path();
        assert_eq!(resolved, PathBuf::from("/tmp/kepler-test-herdr.sock"));
        std::env::set_var("HERDR_SOCKET_PATH", "/tmp/bad.sock; rm -rf /");
        let fallback = resolve_socket_path();
        assert_ne!(fallback, PathBuf::from("/tmp/bad.sock; rm -rf /"));
        assert!(
            fallback.ends_with(".config/herdr/herdr.sock") || fallback.ends_with("herdr.sock"),
            "{fallback:?}"
        );
        match previous {
            Some(value) => std::env::set_var("HERDR_SOCKET_PATH", value),
            None => std::env::remove_var("HERDR_SOCKET_PATH"),
        }
    }

    #[tokio::test]
    async fn permission_refusals_carry_the_node_strings() {
        let runs = require_runs(Role::Viewer).expect_err("viewer refused");
        assert_eq!(runs.status(), StatusCode::FORBIDDEN);
        let body = axum::body::to_bytes(runs.into_body(), usize::MAX)
            .await
            .expect("body");
        let value: Value = serde_json::from_slice(&body).expect("json body");
        assert_eq!(
            value["error"],
            "Insufficient role permissions (runs:manage required)"
        );
        assert!(require_runs(Role::Member).is_ok());

        let governance = require_governance(Role::Member).expect_err("member refused");
        let body = axum::body::to_bytes(governance.into_body(), usize::MAX)
            .await
            .expect("body");
        let value: Value = serde_json::from_slice(&body).expect("json body");
        assert_eq!(
            value["error"],
            "Insufficient role permissions (governance:write required)"
        );
        assert!(require_governance(Role::Admin).is_ok());
    }

    #[tokio::test]
    async fn host_gate_refuses_with_the_node_403_when_closed() {
        let previous_allow = std::env::var("KEPLER_ALLOW_HOST_WORKSPACE").ok();
        let previous_host = std::env::var("KEPLER_HOST").ok();
        std::env::set_var("KEPLER_ALLOW_HOST_WORKSPACE", "false");
        std::env::set_var("KEPLER_HOST", "0.0.0.0");
        let refused = crate::repositories::host_gate().expect_err("host gate closed");
        assert_eq!(refused.status(), StatusCode::FORBIDDEN);
        let body = axum::body::to_bytes(refused.into_body(), usize::MAX)
            .await
            .expect("body");
        let value: Value = serde_json::from_slice(&body).expect("json body");
        assert_eq!(
            value["error"],
            "Host workspace controls are available on the local Kepler server."
        );
        std::env::set_var("KEPLER_ALLOW_HOST_WORKSPACE", "true");
        assert!(crate::repositories::host_gate().is_ok());
        match previous_allow {
            Some(value) => std::env::set_var("KEPLER_ALLOW_HOST_WORKSPACE", value),
            None => std::env::remove_var("KEPLER_ALLOW_HOST_WORKSPACE"),
        }
        match previous_host {
            Some(value) => std::env::set_var("KEPLER_HOST", value),
            None => std::env::remove_var("KEPLER_HOST"),
        }
    }

    #[test]
    fn herdr_agent_dto_matches_node_registration_shape() {
        let profile = find_cli("opencode").expect("opencode present");
        let mut capabilities: Vec<String> = profile
            .default_capabilities
            .iter()
            .map(|cap| cap.to_string())
            .collect();
        capabilities.push(format!("herdr:{}", profile.support_tier));
        let dto = herdr_agent_dto(profile, capabilities, Utc::now(), Utc::now(), false);
        assert_eq!(dto.id, "agt-herdr-opencode");
        assert_eq!(dto.name, "OpenCode (Herdr)");
        // v04-security wins the type: review, before the devops arm.
        assert_eq!(dto.agent_type, "review");
        assert_eq!(dto.provider, "herdr");
        assert_eq!(dto.model, "opencode");
        assert_eq!(dto.preferred_cli_id, "opencode");
        assert_eq!(dto.status, "offline");
        assert_eq!(dto.adapter_status, "unconfigured");
        assert_eq!(dto.availability, "offline");
        assert!(dto
            .capabilities
            .contains(&"herdr:full_session_resume".to_string()));
        assert!(dto
            .supported_tools
            .contains(&"herdr.spawn_pane".to_string()));
        assert_eq!(dto.max_concurrent_runs, 2);
        assert_eq!(dto.assigned_vertical_ids.len(), 3);
    }
}
