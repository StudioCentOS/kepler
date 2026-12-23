//! Herdr session lifecycle (slices A2/A3): spawn, send, keys, split,
//! mcp-approval, capture, collect-evidence, diff, commit, apply-preview,
//! apply, open-pr, stop and close-worktree, ported from Node's
//! `desktop/src/server/autonomous/herdrRouter.ts` session handlers and the
//! pane operations in `desktop/src/server/integrations/herdr.ts`.
//!
//! Transport is socket-only through `kepler-runner`'s Herdr client. The Node
//! CLI fallback (`herdr` binary subprocesses), its `simulated_fallback`
//! execution mode, remote SSH machine dispatch, the mission-context
//! materializer (`.kepler/MISSION_BRIEF.md`, MCP config files) and the
//! dynamic skill/MCP/plugin stack resolution are not ported: spawned
//! sessions carry empty active stacks and a plain-text initial prompt built
//! from the task and the mission constraints. Remote (`machineId`) sessions
//! skip the local worktree and still talk to the local socket.
//!
//! Socket-unreachable shapes (A1 precedent): spawn is the only route that
//! cannot be recorded without a socket, so every socket failure while
//! spawning surfaces as 409 `Herdr socket is unreachable at <path>: <runner
//! error>`, cleans up the fresh mission worktree and persists no session
//! (Node recorded a `runtime_unavailable`/`failed` session instead). A
//! checkout with no committed HEAD answers 409 `A mission requires a
//! readable Git checkout with a committed HEAD.` for the same reason. The
//! pane routes answer in Node's per-route result shapes with the runner
//! error as the detail: send still returns 200 with `dispatch.ok: false`,
//! keys/split/stop return 409, capture returns `captureOk: false` (never
//! `notInstalled`: socket-only transport has no binary probe), and
//! mcp-approval returns its prompt-changed 409.
//!
//! Live-monitor boundary: Node's background `HerdrLiveMonitor` loop (polling,
//! kill-switches, stall warnings, step auto-advance) is not ported. What
//! lands here is the on-demand surfacing the routes themselves need:
//! capture maps the native agent status and parses usage telemetry,
//! collect-evidence reads the stored terminal buffer plus live git state,
//! and reconcile (in `super`) re-attaches or orphan-stops persisted
//! sessions against `pane.list`. Pane adoption of externally created panes
//! is not ported (it needs an `agent.list` the runner client does not
//! expose). The stream-timeline mirroring and realtime publishes Node does
//! on these routes have no Rust counterpart yet and are skipped; audit
//! events keep Node's actions and detail strings.
//!
//! Gates mirror Node behind the host-workspace gate (mounted first, after
//! auth, as in A1): mutating routes need `runs:manage`
//! (`can_create_project`), reads (`capture`, `diff`) allow any authenticated
//! role, and refusals carry Node's permission strings. Session lookups are
//! organization-scoped, so a foreign session is a plain 404; a same-org
//! session outside the caller's projects is the Node project-access 403.
//! Mission worktrees are created with the workspace surface's isolated
//! worktree machinery under `<repo>/.kepler-worktrees/` (Node used
//! `~/.vdo/worktrees/mission-*/repo`); close-worktree confines to that same
//! container. `open-pr` pushes with git and opens the PR with the `gh` CLI
//! (Node used the GitHub REST API); with no `gh` on PATH it answers 409
//! `{error: "Failed to open GitHub PR."}`, Node's generic PR failure shape.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

use axum::{
    extract::{Path as AxumPath, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sqlx::Row as _;
use utoipa::ToSchema;
use uuid::Uuid;

use kepler_runner::herdr_socket::Herdr;

use crate::{
    api::auth::node_error,
    auth::AuthContext,
    error::ApiError,
    governance::can_access_project_id,
    herdr::catalog::{find_cli, CliDefinition},
    state::AppState,
    workspace::{
        confined_worktree, git_merge_no_ff, git_output, remove_isolated_worktree, run_command,
        sanitize_output, sanitized_env,
    },
};

use super::{
    audit_herdr, auth_or_node_error, deny_project, load_bindings, load_machine, opt_str_field,
    project_body_allowed, require_runs, resolve_socket_path, seed_bindings_if_empty, str_field,
};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/autonomous/herdr/sessions", post(spawn_session))
        .route(
            "/api/v1/autonomous/herdr/sessions/{id}/send",
            post(send_session_prompt),
        )
        .route(
            "/api/v1/autonomous/herdr/sessions/{id}/keys",
            post(send_session_keys),
        )
        .route(
            "/api/v1/autonomous/herdr/sessions/{id}/split",
            post(split_session),
        )
        .route(
            "/api/v1/autonomous/herdr/sessions/{id}/mcp-approval",
            post(mcp_approval),
        )
        .route(
            "/api/v1/autonomous/herdr/sessions/{id}/capture",
            get(capture_session).post(capture_session_post),
        )
        .route(
            "/api/v1/autonomous/herdr/sessions/{id}/collect-evidence",
            post(collect_evidence),
        )
        .route(
            "/api/v1/autonomous/herdr/sessions/{id}/diff",
            get(session_diff),
        )
        .route(
            "/api/v1/autonomous/herdr/sessions/{id}/commit",
            post(commit_session),
        )
        .route(
            "/api/v1/autonomous/herdr/sessions/{id}/apply-preview",
            post(apply_preview),
        )
        .route(
            "/api/v1/autonomous/herdr/sessions/{id}/apply",
            post(apply_session),
        )
        .route(
            "/api/v1/autonomous/herdr/sessions/{id}/open-pr",
            post(open_pr),
        )
        .route(
            "/api/v1/autonomous/herdr/sessions/{id}/stop",
            post(stop_session),
        )
        .route(
            "/api/v1/autonomous/herdr/sessions/{id}/close-worktree",
            post(close_worktree),
        )
}

// ---------------------------------------------------------------------------
// Wire shapes (Node DTOs from shared/commandCenter.ts)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct HerdrTerminalLine {
    pub timestamp: DateTime<Utc>,
    pub stream: String,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct HerdrUsageTelemetry {
    #[serde(rename = "inputTokens")]
    pub input_tokens: i64,
    #[serde(rename = "outputTokens")]
    pub output_tokens: i64,
    #[serde(rename = "totalTokens")]
    pub total_tokens: i64,
    #[serde(rename = "estimatedCostUsd")]
    pub estimated_cost_usd: f64,
    #[serde(rename = "costUsd", skip_serializing_if = "Option::is_none")]
    pub cost_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(rename = "durationMs", skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<i64>,
    #[serde(rename = "lastParsedAt", skip_serializing_if = "Option::is_none")]
    pub last_parsed_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct HerdrGitEvidence {
    #[serde(rename = "currentCommitSha")]
    pub current_commit_sha: String,
    #[serde(rename = "trackedDiff")]
    pub tracked_diff: String,
    pub status: String,
    #[serde(rename = "untrackedFiles", skip_serializing_if = "Option::is_none")]
    pub untracked_files: Option<Vec<String>>,
    #[serde(rename = "branchName", skip_serializing_if = "Option::is_none")]
    pub branch_name: Option<String>,
    #[serde(rename = "diffCheckExitCode")]
    pub diff_check_exit_code: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct HerdrStructuredEvidence {
    #[serde(rename = "extractedAt", skip_serializing_if = "Option::is_none")]
    pub extracted_at: Option<DateTime<Utc>>,
    pub summary: String,
    #[serde(rename = "detectedFiles")]
    pub detected_files: Vec<String>,
    #[serde(rename = "detectedCommands")]
    pub detected_commands: Vec<String>,
    #[serde(rename = "testsMentioned", skip_serializing_if = "Option::is_none")]
    pub tests_mentioned: Option<bool>,
    #[serde(rename = "errorsDetected")]
    pub errors_detected: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub git: Option<HerdrGitEvidence>,
    #[serde(rename = "attachedToPlanId", skip_serializing_if = "Option::is_none")]
    pub attached_to_plan_id: Option<String>,
    #[serde(rename = "attachedEvidenceId", skip_serializing_if = "Option::is_none")]
    pub attached_evidence_id: Option<String>,
    #[serde(rename = "filesModified", skip_serializing_if = "Option::is_none")]
    pub files_modified: Option<Vec<String>>,
    #[serde(rename = "testsRun", skip_serializing_if = "Option::is_none")]
    pub tests_run: Option<Vec<String>>,
    #[serde(rename = "commandsExecuted", skip_serializing_if = "Option::is_none")]
    pub commands_executed: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warnings: Option<Vec<String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct HerdrDiffFileSummary {
    pub path: String,
    pub status: String,
    pub additions: i64,
    pub deletions: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct HerdrDiffSummary {
    #[serde(rename = "sessionId", skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(rename = "branchName", skip_serializing_if = "Option::is_none")]
    pub branch_name: Option<String>,
    #[serde(rename = "baseCommitSha", skip_serializing_if = "Option::is_none")]
    pub base_commit_sha: Option<String>,
    #[serde(rename = "currentCommitSha", skip_serializing_if = "Option::is_none")]
    pub current_commit_sha: Option<String>,
    pub clean: bool,
    pub files: Vec<HerdrDiffFileSummary>,
    #[serde(rename = "diffText")]
    pub diff_text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct HerdrFileChange {
    pub path: String,
    pub status: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct HerdrApplyPreview {
    pub changes: Vec<HerdrFileChange>,
    pub removed: Vec<String>,
    pub hash: String,
    pub summary: String,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct HerdrSessionRecord {
    pub id: String,
    #[serde(rename = "paneId")]
    pub pane_id: String,
    #[serde(rename = "nativePaneId", skip_serializing_if = "Option::is_none")]
    pub native_pane_id: Option<String>,
    #[serde(rename = "cliId")]
    pub cli_id: String,
    #[serde(rename = "cliName")]
    pub cli_name: String,
    #[serde(rename = "supportTier", skip_serializing_if = "Option::is_none")]
    pub support_tier: Option<String>,
    #[serde(rename = "cliBinary", skip_serializing_if = "Option::is_none")]
    pub cli_binary: Option<String>,
    pub title: String,
    #[serde(rename = "projectId", skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    #[serde(rename = "repositoryId", skip_serializing_if = "Option::is_none")]
    pub repository_id: Option<String>,
    #[serde(rename = "repositoryFullName", skip_serializing_if = "Option::is_none")]
    pub repository_full_name: Option<String>,
    #[serde(rename = "verticalId", skip_serializing_if = "Option::is_none")]
    pub vertical_id: Option<String>,
    #[serde(rename = "agentId", skip_serializing_if = "Option::is_none")]
    pub agent_id: Option<String>,
    #[serde(rename = "brainSessionId", skip_serializing_if = "Option::is_none")]
    pub brain_session_id: Option<String>,
    #[serde(rename = "streamSessionId", skip_serializing_if = "Option::is_none")]
    pub stream_session_id: Option<String>,
    #[serde(rename = "planId", skip_serializing_if = "Option::is_none")]
    pub plan_id: Option<String>,
    #[serde(rename = "stepId", skip_serializing_if = "Option::is_none")]
    pub step_id: Option<String>,
    #[serde(rename = "workflowId", skip_serializing_if = "Option::is_none")]
    pub workflow_id: Option<String>,
    #[serde(rename = "machineId", skip_serializing_if = "Option::is_none")]
    pub machine_id: Option<String>,
    #[serde(rename = "machineLabel", skip_serializing_if = "Option::is_none")]
    pub machine_label: Option<String>,
    #[serde(rename = "workingDirectory")]
    pub working_directory: String,
    #[serde(rename = "worktreePath", skip_serializing_if = "Option::is_none")]
    pub worktree_path: Option<String>,
    #[serde(rename = "baseCommitSha", skip_serializing_if = "Option::is_none")]
    pub base_commit_sha: Option<String>,
    #[serde(rename = "baseBranch", skip_serializing_if = "Option::is_none")]
    pub base_branch: Option<String>,
    #[serde(rename = "branchName", skip_serializing_if = "Option::is_none")]
    pub branch_name: Option<String>,
    #[serde(rename = "briefPath", skip_serializing_if = "Option::is_none")]
    pub brief_path: Option<String>,
    #[serde(rename = "worktreeClosedAt", skip_serializing_if = "Option::is_none")]
    pub worktree_closed_at: Option<DateTime<Utc>>,
    pub state: String,
    #[serde(rename = "executionMode")]
    pub execution_mode: String,
    #[serde(rename = "resumeSessionId", skip_serializing_if = "Option::is_none")]
    pub resume_session_id: Option<String>,
    #[serde(rename = "lastPrompt", skip_serializing_if = "Option::is_none")]
    pub last_prompt: Option<String>,
    #[serde(rename = "lastActivityAt", skip_serializing_if = "Option::is_none")]
    pub last_activity_at: Option<DateTime<Utc>>,
    #[serde(rename = "lastHeartbeatAt", skip_serializing_if = "Option::is_none")]
    pub last_heartbeat_at: Option<DateTime<Utc>>,
    #[serde(rename = "agentState")]
    pub agent_state: String,
    #[serde(
        rename = "agentRegistrationId",
        skip_serializing_if = "Option::is_none"
    )]
    pub agent_registration_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(rename = "stoppedAt", skip_serializing_if = "Option::is_none")]
    pub stopped_at: Option<DateTime<Utc>>,
    #[serde(rename = "terminalBuffer")]
    pub terminal_buffer: Vec<HerdrTerminalLine>,
    #[serde(rename = "activeSkillSlugs")]
    pub active_skill_slugs: Vec<String>,
    #[serde(rename = "activeMcpServerIds")]
    pub active_mcp_server_ids: Vec<String>,
    #[serde(rename = "activePluginIds")]
    pub active_plugin_ids: Vec<String>,
    #[serde(rename = "missionMcpTools", skip_serializing_if = "Option::is_none")]
    pub mission_mcp_tools: Option<Vec<String>>,
    #[serde(rename = "splitPaneIds", skip_serializing_if = "Vec::is_empty")]
    pub split_pane_ids: Vec<String>,
    #[serde(rename = "budgetLimitUsd", skip_serializing_if = "Option::is_none")]
    pub budget_limit_usd: Option<f64>,
    #[serde(rename = "idleTimeoutMinutes", skip_serializing_if = "Option::is_none")]
    pub idle_timeout_minutes: Option<i32>,
    #[serde(rename = "costUsd", skip_serializing_if = "Option::is_none")]
    pub cost_usd: Option<f64>,
    #[serde(rename = "structuredEvidence", skip_serializing_if = "Option::is_none")]
    pub structured_evidence: Option<HerdrStructuredEvidence>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub usage: Option<HerdrUsageTelemetry>,
    #[serde(rename = "prNumber", skip_serializing_if = "Option::is_none")]
    pub pr_number: Option<i32>,
    #[serde(rename = "prUrl", skip_serializing_if = "Option::is_none")]
    pub pr_url: Option<String>,
    #[serde(rename = "prMerged", skip_serializing_if = "Option::is_none")]
    pub pr_merged: Option<bool>,
    #[serde(rename = "expectedLaunch", skip_serializing_if = "Option::is_none")]
    pub expected_launch: Option<Value>,
    #[serde(rename = "modelVerifiedAt", skip_serializing_if = "Option::is_none")]
    pub model_verified_at: Option<DateTime<Utc>>,
    #[serde(rename = "modelMismatch", skip_serializing_if = "Option::is_none")]
    pub model_mismatch: Option<String>,
    #[serde(rename = "remoteProofLabel", skip_serializing_if = "Option::is_none")]
    pub remote_proof_label: Option<String>,
    #[serde(rename = "createdBy")]
    pub created_by: String,
    #[serde(rename = "createdAt")]
    pub created_at: DateTime<Utc>,
    #[serde(rename = "updatedAt")]
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct HerdrSpawnResponse {
    pub session: HerdrSessionRecord,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct HerdrDispatch {
    pub ok: bool,
    #[serde(rename = "notInstalled", skip_serializing_if = "Option::is_none")]
    pub not_installed: Option<bool>,
    pub detail: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct HerdrSendResponse {
    pub session: HerdrSessionRecord,
    pub dispatch: HerdrDispatch,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct HerdrKeysResponse {
    pub ok: bool,
    pub session: HerdrSessionRecord,
    pub detail: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct HerdrSplitResponse {
    pub ok: bool,
    #[serde(rename = "newPaneId", skip_serializing_if = "Option::is_none")]
    pub new_pane_id: Option<String>,
    pub session: HerdrSessionRecord,
    pub detail: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct HerdrMcpApprovalResponse {
    pub ok: bool,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct HerdrCaptureResponse {
    pub session: HerdrSessionRecord,
    #[serde(rename = "captureOk")]
    pub capture_ok: bool,
    #[serde(rename = "notInstalled")]
    pub not_installed: bool,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct HerdrCollectEvidenceResponse {
    pub session: HerdrSessionRecord,
    pub evidence: HerdrStructuredEvidence,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct HerdrDiffResponse {
    pub diff: HerdrDiffSummary,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct HerdrCommitResponse {
    pub ok: bool,
    #[serde(rename = "commitSha", skip_serializing_if = "Option::is_none")]
    pub commit_sha: Option<String>,
    pub detail: String,
    pub session: HerdrSessionRecord,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct HerdrApplyPreviewResponse {
    pub ok: bool,
    pub preview: HerdrApplyPreview,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct HerdrApplyResponse {
    pub ok: bool,
    #[serde(rename = "commitSha", skip_serializing_if = "Option::is_none")]
    pub commit_sha: Option<String>,
    pub detail: String,
    pub session: HerdrSessionRecord,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct HerdrOpenPrResponse {
    pub ok: bool,
    #[serde(rename = "prUrl")]
    pub pr_url: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub number: Option<i32>,
    pub session: HerdrSessionRecord,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct HerdrStopResponse {
    pub session: HerdrSessionRecord,
}

// ---------------------------------------------------------------------------
// Persistence
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, sqlx::FromRow)]
pub(crate) struct SessionRow {
    pub organization_id: Uuid,
    pub id: String,
    pub pane_id: String,
    pub native_pane_id: Option<String>,
    pub cli_id: String,
    pub cli_name: String,
    pub support_tier: Option<String>,
    pub cli_binary: Option<String>,
    pub title: String,
    pub project_id: Option<Uuid>,
    pub repository_id: Option<Uuid>,
    pub repository_full_name: Option<String>,
    pub vertical_id: Option<String>,
    pub agent_id: Option<String>,
    pub brain_session_id: Option<Uuid>,
    pub stream_session_id: Option<String>,
    pub plan_id: Option<Uuid>,
    pub step_id: Option<String>,
    pub workflow_id: Option<String>,
    pub machine_id: Option<String>,
    pub machine_label: Option<String>,
    pub working_directory: String,
    pub worktree_path: Option<String>,
    pub base_commit_sha: Option<String>,
    pub base_branch: Option<String>,
    pub branch_name: Option<String>,
    pub brief_path: Option<String>,
    pub worktree_closed_at: Option<DateTime<Utc>>,
    pub state: String,
    pub execution_mode: String,
    pub resume_session_id: Option<String>,
    pub last_prompt: Option<String>,
    pub last_activity_at: Option<DateTime<Utc>>,
    pub last_heartbeat_at: Option<DateTime<Utc>>,
    pub agent_registration_id: Option<Uuid>,
    pub model: Option<String>,
    pub stopped_at: Option<DateTime<Utc>>,
    pub terminal_buffer: Value,
    pub active_skill_slugs: Vec<String>,
    pub active_mcp_server_ids: Vec<String>,
    pub active_plugin_ids: Vec<String>,
    pub mission_mcp_tools: Option<Vec<String>>,
    pub split_pane_ids: Vec<String>,
    pub budget_limit_usd: Option<f64>,
    pub idle_timeout_minutes: Option<i32>,
    pub cost_usd: Option<f64>,
    pub structured_evidence: Option<Value>,
    pub usage: Option<Value>,
    pub pr_number: Option<i32>,
    pub pr_url: Option<String>,
    pub pr_merged: Option<bool>,
    pub expected_launch: Option<Value>,
    pub model_verified_at: Option<DateTime<Utc>>,
    pub model_mismatch: Option<String>,
    pub remote_proof_label: Option<String>,
    pub created_by: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

const SESSION_COLUMNS: &str = "organization_id, id, pane_id, native_pane_id, cli_id, cli_name, \
    support_tier, cli_binary, title, project_id, repository_id, repository_full_name, \
    vertical_id, agent_id, brain_session_id, stream_session_id, plan_id, step_id, workflow_id, \
    machine_id, machine_label, working_directory, worktree_path, base_commit_sha, base_branch, \
    branch_name, brief_path, worktree_closed_at, state, execution_mode, resume_session_id, \
    last_prompt, last_activity_at, last_heartbeat_at, agent_registration_id, model, stopped_at, \
    terminal_buffer, active_skill_slugs, active_mcp_server_ids, active_plugin_ids, \
    mission_mcp_tools, split_pane_ids, budget_limit_usd, idle_timeout_minutes, cost_usd, \
    structured_evidence, usage, pr_number, pr_url, pr_merged, expected_launch, model_verified_at, \
    model_mismatch, remote_proof_label, created_by, created_at, updated_at";

fn buffer_lines(row: &SessionRow) -> Vec<HerdrTerminalLine> {
    serde_json::from_value(row.terminal_buffer.clone()).unwrap_or_default()
}

/// Node's `appendHerdrTerminalLines`: secrets redacted, buffer capped at the
/// last 200 lines.
fn append_lines(row: &mut SessionRow, lines: Vec<(String, String)>, ts: DateTime<Utc>) {
    if lines.is_empty() {
        return;
    }
    let mut buffer = buffer_lines(row);
    for (stream, text) in lines {
        buffer.push(HerdrTerminalLine {
            timestamp: ts,
            stream,
            text: sanitize_output(&text),
        });
    }
    if buffer.len() > 200 {
        buffer = buffer.split_off(buffer.len() - 200);
    }
    row.terminal_buffer = serde_json::to_value(&buffer).unwrap_or_else(|_| json!([]));
}

/// The five states the hub contract exposes, mapped from the Herdr lifecycle and heartbeat age.
/// A session that has not sent a heartbeat for 60 seconds (two 30 s beats) is offline while its
/// last heartbeat and history stay in the row.
pub(crate) fn effective_agent_state(
    state: &str,
    last_heartbeat_at: Option<DateTime<Utc>>,
) -> &'static str {
    let stale = last_heartbeat_at
        .is_some_and(|heartbeat| Utc::now().signed_duration_since(heartbeat).num_seconds() > 60);
    match state {
        "running" => {
            if stale {
                "offline"
            } else {
                "working"
            }
        }
        "idle" => {
            if stale {
                "offline"
            } else {
                "idle"
            }
        }
        "awaiting_input" => {
            if stale {
                "offline"
            } else {
                "blocked"
            }
        }
        "completed" => "done",
        "stopped" | "disconnected" => "offline",
        "failed" | "runtime_unavailable" => "offline",
        _ => "offline",
    }
}

impl From<&SessionRow> for HerdrSessionRecord {
    fn from(row: &SessionRow) -> Self {
        HerdrSessionRecord {
            id: row.id.clone(),
            pane_id: row.pane_id.clone(),
            native_pane_id: row.native_pane_id.clone(),
            cli_id: row.cli_id.clone(),
            cli_name: row.cli_name.clone(),
            support_tier: row.support_tier.clone(),
            cli_binary: row.cli_binary.clone(),
            title: row.title.clone(),
            project_id: row.project_id.map(|id| id.to_string()),
            repository_id: row.repository_id.map(|id| id.to_string()),
            repository_full_name: row.repository_full_name.clone(),
            vertical_id: row.vertical_id.clone(),
            agent_id: row.agent_id.clone(),
            brain_session_id: row.brain_session_id.map(|id| id.to_string()),
            stream_session_id: row.stream_session_id.clone(),
            plan_id: row.plan_id.map(|id| id.to_string()),
            step_id: row.step_id.clone(),
            workflow_id: row.workflow_id.clone(),
            machine_id: row.machine_id.clone(),
            machine_label: row.machine_label.clone(),
            working_directory: row.working_directory.clone(),
            worktree_path: row.worktree_path.clone(),
            base_commit_sha: row.base_commit_sha.clone(),
            base_branch: row.base_branch.clone(),
            branch_name: row.branch_name.clone(),
            brief_path: row.brief_path.clone(),
            worktree_closed_at: row.worktree_closed_at,
            state: row.state.clone(),
            execution_mode: row.execution_mode.clone(),
            resume_session_id: row.resume_session_id.clone(),
            last_prompt: row.last_prompt.clone(),
            last_activity_at: row.last_activity_at,
            last_heartbeat_at: row.last_heartbeat_at,
            agent_state: effective_agent_state(&row.state, row.last_heartbeat_at).to_string(),
            agent_registration_id: row.agent_registration_id.map(|id| id.to_string()),
            model: row.model.clone(),
            stopped_at: row.stopped_at,
            terminal_buffer: buffer_lines(row),
            active_skill_slugs: row.active_skill_slugs.clone(),
            active_mcp_server_ids: row.active_mcp_server_ids.clone(),
            active_plugin_ids: row.active_plugin_ids.clone(),
            mission_mcp_tools: row.mission_mcp_tools.clone(),
            split_pane_ids: row.split_pane_ids.clone(),
            budget_limit_usd: row.budget_limit_usd,
            idle_timeout_minutes: row.idle_timeout_minutes,
            cost_usd: row.cost_usd,
            structured_evidence: row
                .structured_evidence
                .as_ref()
                .and_then(|value| serde_json::from_value(value.clone()).ok()),
            usage: row
                .usage
                .as_ref()
                .and_then(|value| serde_json::from_value(value.clone()).ok()),
            pr_number: row.pr_number,
            pr_url: row.pr_url.clone(),
            pr_merged: row.pr_merged,
            expected_launch: row.expected_launch.clone(),
            model_verified_at: row.model_verified_at,
            model_mismatch: row.model_mismatch.clone(),
            remote_proof_label: row.remote_proof_label.clone(),
            created_by: row.created_by.clone(),
            created_at: row.created_at,
            updated_at: row.updated_at,
        }
    }
}

pub(crate) async fn load_session(
    state: &AppState,
    organization_id: Uuid,
    session_id: &str,
) -> anyhow::Result<Option<SessionRow>> {
    let row = sqlx::query_as::<_, SessionRow>(&format!(
        "SELECT {SESSION_COLUMNS} FROM herdr_sessions \
         WHERE organization_id = $1 AND id = $2"
    ))
    .bind(organization_id)
    .bind(session_id)
    .fetch_optional(&state.db)
    .await?;
    Ok(row)
}

pub(crate) async fn load_session_rows(
    state: &AppState,
    organization_id: Uuid,
) -> anyhow::Result<Vec<SessionRow>> {
    let rows = sqlx::query_as::<_, SessionRow>(&format!(
        "SELECT {SESSION_COLUMNS} FROM herdr_sessions \
         WHERE organization_id = $1 ORDER BY created_at DESC, id DESC"
    ))
    .bind(organization_id)
    .fetch_all(&state.db)
    .await?;
    Ok(rows)
}

/// Sessions visible to the caller (Node's `canAccessProjectId` filter over the
/// stored list), newest first, for the status and reconcile surfaces.
pub(crate) async fn load_visible_sessions(
    state: &AppState,
    context: &AuthContext,
) -> anyhow::Result<Vec<HerdrSessionRecord>> {
    let rows = load_session_rows(state, context.organization.id).await?;
    let mut visible = Vec::new();
    for row in &rows {
        let allowed = match row.project_id {
            Some(project_id) => can_access_project_id(state, context, Some(project_id)).await,
            None => true,
        };
        if allowed {
            let mut record = HerdrSessionRecord::from(row);
            if record.terminal_buffer.len() > 200 {
                record.terminal_buffer = record
                    .terminal_buffer
                    .split_off(record.terminal_buffer.len() - 200);
            }
            visible.push(record);
        }
    }
    Ok(visible)
}

async fn insert_session(state: &AppState, row: &SessionRow) -> anyhow::Result<()> {
    sqlx::query(
        "INSERT INTO herdr_sessions (organization_id, id, pane_id, native_pane_id, cli_id, \
         cli_name, support_tier, cli_binary, title, project_id, repository_id, \
         repository_full_name, vertical_id, agent_id, brain_session_id, stream_session_id, \
         plan_id, step_id, workflow_id, machine_id, machine_label, working_directory, \
         worktree_path, base_commit_sha, base_branch, branch_name, brief_path, \
         worktree_closed_at, state, execution_mode, resume_session_id, last_prompt, \
         last_activity_at, last_heartbeat_at, agent_registration_id, model, stopped_at, \
         terminal_buffer, active_skill_slugs, active_mcp_server_ids, active_plugin_ids, \
         mission_mcp_tools, split_pane_ids, budget_limit_usd, idle_timeout_minutes, cost_usd, \
         structured_evidence, usage, pr_number, pr_url, pr_merged, expected_launch, \
         model_verified_at, model_mismatch, remote_proof_label, created_by, created_at, \
         updated_at) \
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$17,$18,$19,$20,$21,$22,$23,$24,$25,$26,$27,$28,$29,$30,$31,$32,$33,$34,$35,$36,$37,$38,$39,$40,$41,$42,$43,$44,$45,$46,$47,$48,$49,$50,$51,$52,$53,$54,$55,$56,$57,$58)",
    )
    .bind(row.organization_id)
    .bind(&row.id)
    .bind(&row.pane_id)
    .bind(&row.native_pane_id)
    .bind(&row.cli_id)
    .bind(&row.cli_name)
    .bind(&row.support_tier)
    .bind(&row.cli_binary)
    .bind(&row.title)
    .bind(row.project_id)
    .bind(row.repository_id)
    .bind(&row.repository_full_name)
    .bind(&row.vertical_id)
    .bind(&row.agent_id)
    .bind(row.brain_session_id)
    .bind(&row.stream_session_id)
    .bind(row.plan_id)
    .bind(&row.step_id)
    .bind(&row.workflow_id)
    .bind(&row.machine_id)
    .bind(&row.machine_label)
    .bind(&row.working_directory)
    .bind(&row.worktree_path)
    .bind(&row.base_commit_sha)
    .bind(&row.base_branch)
    .bind(&row.branch_name)
    .bind(&row.brief_path)
    .bind(row.worktree_closed_at)
    .bind(&row.state)
    .bind(&row.execution_mode)
    .bind(&row.resume_session_id)
    .bind(&row.last_prompt)
    .bind(row.last_activity_at)
    .bind(row.last_heartbeat_at)
    .bind(row.agent_registration_id)
    .bind(&row.model)
    .bind(row.stopped_at)
    .bind(&row.terminal_buffer)
    .bind(&row.active_skill_slugs)
    .bind(&row.active_mcp_server_ids)
    .bind(&row.active_plugin_ids)
    .bind(&row.mission_mcp_tools)
    .bind(&row.split_pane_ids)
    .bind(row.budget_limit_usd)
    .bind(row.idle_timeout_minutes)
    .bind(row.cost_usd)
    .bind(&row.structured_evidence)
    .bind(&row.usage)
    .bind(row.pr_number)
    .bind(&row.pr_url)
    .bind(row.pr_merged)
    .bind(&row.expected_launch)
    .bind(row.model_verified_at)
    .bind(&row.model_mismatch)
    .bind(&row.remote_proof_label)
    .bind(&row.created_by)
    .bind(row.created_at)
    .bind(row.updated_at)
    .execute(&state.db)
    .await?;
    Ok(())
}

async fn persist_session(state: &AppState, row: &SessionRow) -> anyhow::Result<()> {
    sqlx::query(
        "UPDATE herdr_sessions SET pane_id = $3, native_pane_id = $4, cli_id = $5, \
         cli_name = $6, support_tier = $7, cli_binary = $8, title = $9, project_id = $10, \
         repository_id = $11, repository_full_name = $12, vertical_id = $13, agent_id = $14, \
         brain_session_id = $15, stream_session_id = $16, plan_id = $17, step_id = $18, \
         workflow_id = $19, machine_id = $20, machine_label = $21, working_directory = $22, \
         worktree_path = $23, base_commit_sha = $24, base_branch = $25, branch_name = $26, \
         brief_path = $27, worktree_closed_at = $28, state = $29, execution_mode = $30, \
         resume_session_id = $31, last_prompt = $32, last_activity_at = $33, \
         last_heartbeat_at = $34, agent_registration_id = $35, model = $36, stopped_at = $37, \
         terminal_buffer = $38, active_skill_slugs = $39, active_mcp_server_ids = $40, \
         active_plugin_ids = $41, mission_mcp_tools = $42, split_pane_ids = $43, \
         budget_limit_usd = $44, idle_timeout_minutes = $45, cost_usd = $46, \
         structured_evidence = $47, usage = $48, pr_number = $49, pr_url = $50, pr_merged = $51, \
         expected_launch = $52, model_verified_at = $53, model_mismatch = $54, \
         remote_proof_label = $55, updated_at = now() \
         WHERE organization_id = $1 AND id = $2",
    )
    .bind(row.organization_id)
    .bind(&row.id)
    .bind(&row.pane_id)
    .bind(&row.native_pane_id)
    .bind(&row.cli_id)
    .bind(&row.cli_name)
    .bind(&row.support_tier)
    .bind(&row.cli_binary)
    .bind(&row.title)
    .bind(row.project_id)
    .bind(row.repository_id)
    .bind(&row.repository_full_name)
    .bind(&row.vertical_id)
    .bind(&row.agent_id)
    .bind(row.brain_session_id)
    .bind(&row.stream_session_id)
    .bind(row.plan_id)
    .bind(&row.step_id)
    .bind(&row.workflow_id)
    .bind(&row.machine_id)
    .bind(&row.machine_label)
    .bind(&row.working_directory)
    .bind(&row.worktree_path)
    .bind(&row.base_commit_sha)
    .bind(&row.base_branch)
    .bind(&row.branch_name)
    .bind(&row.brief_path)
    .bind(row.worktree_closed_at)
    .bind(&row.state)
    .bind(&row.execution_mode)
    .bind(&row.resume_session_id)
    .bind(&row.last_prompt)
    .bind(row.last_activity_at)
    .bind(row.last_heartbeat_at)
    .bind(row.agent_registration_id)
    .bind(&row.model)
    .bind(row.stopped_at)
    .bind(&row.terminal_buffer)
    .bind(&row.active_skill_slugs)
    .bind(&row.active_mcp_server_ids)
    .bind(&row.active_plugin_ids)
    .bind(&row.mission_mcp_tools)
    .bind(&row.split_pane_ids)
    .bind(row.budget_limit_usd)
    .bind(row.idle_timeout_minutes)
    .bind(row.cost_usd)
    .bind(&row.structured_evidence)
    .bind(&row.usage)
    .bind(row.pr_number)
    .bind(&row.pr_url)
    .bind(row.pr_merged)
    .bind(&row.expected_launch)
    .bind(row.model_verified_at)
    .bind(&row.model_mismatch)
    .bind(&row.remote_proof_label)
    .execute(&state.db)
    .await?;
    Ok(())
}

/// Load a session with Node's per-route 404 wording (`period` selects the
/// trailing-dot variant) and project-access denial.
async fn load_guarded_session(
    state: &AppState,
    context: &AuthContext,
    session_id: &str,
    period: bool,
) -> Result<SessionRow, Response> {
    let row = match load_session(state, context.organization.id, session_id).await {
        Ok(row) => row,
        Err(error) => return Err(ApiError::internal(error).into_response()),
    };
    let Some(row) = row else {
        let message = if period {
            "Herdr session not found."
        } else {
            "Herdr session not found"
        };
        return Err(node_error(StatusCode::NOT_FOUND, message));
    };
    if let Some(project_id) = row.project_id {
        if !can_access_project_id(state, context, Some(project_id)).await {
            return Err(deny_project(
                state,
                context,
                "herdr_session",
                &row.id,
                &project_id.to_string(),
            )
            .await);
        }
    }
    Ok(row)
}

fn socket_unreachable(error: &str) -> String {
    format!(
        "Herdr socket is unreachable at {}: {}",
        resolve_socket_path().display(),
        error
    )
}

fn herdr_client(timeout: Duration) -> Herdr {
    Herdr::with_socket_path(resolve_socket_path()).with_timeout(timeout)
}

/// Node's `sendPromptToHerdrPane` over the socket transport (the Rust
/// sessions slice precedent): an invalid pane id fails with Node's
/// `Invalid paneId` detail, the prompt is capped at 4000 characters and a
/// leading `-` is space-prefixed so it never reads as a CLI flag. Node's
/// `--machine <label>` CLI routing has no socket counterpart and is not
/// applied. Errors carry the runner's message for the caller's Node-shaped
/// refusal bodies.
pub(crate) async fn dispatch_pane_prompt(pane_id: &str, prompt: &str) -> Result<(), String> {
    if !valid_pane_id(pane_id) {
        return Err("Invalid paneId".to_string());
    }
    let truncated: String = prompt.chars().take(4000).collect();
    let safe_prompt = if truncated.starts_with('-') {
        format!(" {truncated}")
    } else {
        truncated
    };
    let client = herdr_client(Duration::from_secs(12));
    client
        .agent_prompt(pane_id, &safe_prompt)
        .await
        .map_err(|error| error.to_string())
}

fn new_session_id() -> String {
    format!("hs-{}", &Uuid::new_v4().simple().to_string()[..8])
}

async fn user_display_name(state: &AppState, context: &AuthContext) -> String {
    let name: Option<String> = sqlx::query_scalar("SELECT name FROM users WHERE id = $1")
        .bind(context.user.id)
        .fetch_optional(&state.db)
        .await
        .ok()
        .flatten();
    name.filter(|text| !text.trim().is_empty())
        .unwrap_or_else(|| context.user.email.clone())
}

// ---------------------------------------------------------------------------
// Pure helpers (Node pane rules from integrations/herdr.ts)
// ---------------------------------------------------------------------------

pub(crate) const ALLOWED_CONTROL_KEYS: &[&str] = &[
    "enter", "esc", "ctrl+c", "y", "n", "tab", "up", "down", "space",
];

/// Node's `HERDR_PANE_ID_REGEX` (`^w[A-Za-z0-9]+:p[0-9]+$`), checked by hand.
fn valid_pane_id(pane_id: &str) -> bool {
    let Some((workspace, pane)) = pane_id.split_once(':') else {
        return false;
    };
    let Some(workspace_tail) = workspace.strip_prefix('w') else {
        return false;
    };
    if workspace_tail.is_empty() || !workspace_tail.chars().all(|ch| ch.is_ascii_alphanumeric()) {
        return false;
    }
    let Some(pane_tail) = pane.strip_prefix('p') else {
        return false;
    };
    !pane_tail.is_empty() && pane_tail.chars().all(|ch| ch.is_ascii_digit())
}

/// Node's `NATIVE_AGENT_KINDS`: catalog binary to Herdr agent kind.
fn native_agent_kind(binary: &str) -> Option<&'static str> {
    Some(match binary {
        "pi" => "pi",
        "devin" => "devin",
        "agy" => "agy",
        "cline" => "cline",
        "omp" => "omp",
        "mastracode" => "mastracode",
        "kiro" => "kiro",
        "qodercli" => "qodercli",
        "letta" => "letta",
        "maki" => "maki",
        "muse" => "muse",
        "copilot" => "copilot",
        "claude" => "claude",
        "codex" => "codex",
        "opencode" => "opencode",
        "gemini" => "gemini",
        "cursor-agent" => "cursor",
        "amp" => "amp",
        "kimi" => "kimi",
        "qwen" => "qwen",
        "hermes" => "hermes",
        "grok" => "grok",
        "droid" => "droid",
        "kilocode" => "kilo",
        _ => return None,
    })
}

/// Node's `herdrAcceptsModel` for a catalog profile.
fn accepts_model(profile: &CliDefinition, model: &str) -> bool {
    if profile.model_flag.is_none() {
        return false;
    }
    let value = model.trim();
    if value.is_empty() || value.chars().count() > 121 {
        return false;
    }
    let mut chars = value.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !first.is_ascii_alphanumeric() {
        return false;
    }
    if !chars
        .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | ':' | '/' | '#' | '-'))
    {
        return false;
    }
    if !profile.models.is_empty() {
        return profile.models.contains(&value);
    }
    profile.models_open
}

/// Node's `herdrModelArgs` for a catalog profile.
fn model_args(profile_id: &str, model: &str) -> Vec<String> {
    let Some(profile) = find_cli(profile_id) else {
        return Vec::new();
    };
    let Some((flag, style)) = profile.model_flag else {
        return Vec::new();
    };
    if !accepts_model(profile, model) {
        return Vec::new();
    }
    let value = model.trim();
    if style == "equals" {
        vec![format!("{flag}={value}")]
    } else {
        vec![flag.to_string(), value.to_string()]
    }
}

/// Node's `mapNativeAgentStatus`.
fn map_native_agent_status(agent_status: &str) -> Option<&'static str> {
    match agent_status.to_lowercase().as_str() {
        "working" | "running" => Some("running"),
        "blocked" | "awaiting_input" => Some("awaiting_input"),
        "done" | "completed" => Some("completed"),
        "idle" => Some("idle"),
        "failed" | "error" => Some("failed"),
        _ => None,
    }
}

fn parse_token_number(raw: &str) -> i64 {
    let cleaned = raw.replace(',', "").trim().to_lowercase();
    if let Some(prefix) = cleaned.strip_suffix('k') {
        return (prefix.parse::<f64>().unwrap_or(0.0) * 1000.0).round() as i64;
    }
    if let Some(prefix) = cleaned.strip_suffix('m') {
        return (prefix.parse::<f64>().unwrap_or(0.0) * 1_000_000.0).round() as i64;
    }
    cleaned
        .parse::<f64>()
        .map(|value| value.round() as i64)
        .unwrap_or(0)
}

/// Whether the lowercased text right before a number ends with one of the
/// keyword phrases (Node's `keyword\s*[:=]?\s*number` forms).
fn keyword_before(before: &str, phrases: &[&str]) -> bool {
    let trimmed = before.trim_end().trim_end_matches([':', '=']).trim_end();
    phrases.iter().any(|phrase| trimmed.ends_with(phrase))
}

fn keyword_after(after: &str, phrases: &[&str]) -> bool {
    let trimmed = after.trim_start();
    phrases.iter().any(|phrase| trimmed.starts_with(phrase))
}

/// Node's `extractTelemetryFromHerdrOutput`, hand-scanned (no regex
/// dependency): numbers classified by the token/cost keywords around them,
/// last match per class wins, Node's fallback cost estimate when only token
/// counts are printed.
fn extract_telemetry(lines: &[String]) -> Option<HerdrUsageTelemetry> {
    let joined = lines.join("\n");
    if joined.trim().is_empty() {
        return None;
    }
    let lower = joined.to_lowercase();
    let bytes = lower.as_bytes();
    let mut input_tokens: i64 = 0;
    let mut output_tokens: i64 = 0;
    let mut total_tokens: i64 = 0;
    let mut estimated_cost_usd: f64 = 0.0;
    let mut index = 0;
    while index < bytes.len() {
        if !bytes[index].is_ascii_digit() {
            index += 1;
            continue;
        }
        let start = index;
        while index < bytes.len()
            && (bytes[index].is_ascii_digit() || bytes[index] == b',' || bytes[index] == b'.')
        {
            index += 1;
        }
        let mut end = index;
        if index < bytes.len() && (bytes[index] == b'k' || bytes[index] == b'm') {
            let after_ok = bytes
                .get(index + 1)
                .is_none_or(|next| !next.is_ascii_alphabetic());
            if after_ok {
                end = index + 1;
                index += 1;
            }
        }
        let raw = &lower[start..end];
        let before = &lower[lower[..start]
            .char_indices()
            .rev()
            .take_while(|(pos, _)| start - *pos <= 40)
            .last()
            .map(|(pos, _)| pos)
            .unwrap_or(0)..start];
        let mut after_end = (end + 40).min(lower.len());
        // A screen is full of box drawing characters: never cut inside one.
        while !lower.is_char_boundary(after_end) {
            after_end -= 1;
        }
        let after = &lower[end..after_end];
        if keyword_before(before, &["total tokens", "total token", "tokens used"]) {
            total_tokens = parse_token_number(raw);
        } else if keyword_before(
            before,
            &[
                "input tokens",
                "input token",
                "prompt tokens",
                "prompt token",
            ],
        ) || keyword_after(
            after,
            &[
                "input tokens",
                "input token",
                "prompt tokens",
                "prompt token",
            ],
        ) {
            input_tokens = parse_token_number(raw);
        } else if keyword_before(
            before,
            &[
                "output tokens",
                "output token",
                "completion tokens",
                "completion token",
            ],
        ) || keyword_after(
            after,
            &[
                "output tokens",
                "output token",
                "completion tokens",
                "completion token",
            ],
        ) {
            output_tokens = parse_token_number(raw);
        }
        let dollar_before = before.trim_end().ends_with('$');
        if dollar_before && before.contains("cost") {
            if let Ok(value) = raw.trim_end_matches(['k', 'm']).parse::<f64>() {
                if value.is_finite() && (0.0..10_000.0).contains(&value) {
                    estimated_cost_usd = (value * 10_000.0).round() / 10_000.0;
                }
            }
        }
    }
    if total_tokens == 0 && (input_tokens > 0 || output_tokens > 0) {
        total_tokens = input_tokens + output_tokens;
    }
    if total_tokens == 0 && estimated_cost_usd == 0.0 {
        return None;
    }
    if estimated_cost_usd == 0.0 && total_tokens > 0 {
        let estimated = input_tokens as f64 * 0.000003
            + output_tokens as f64 * 0.000015
            + if input_tokens == 0 && output_tokens == 0 {
                total_tokens as f64 * 0.000006
            } else {
                0.0
            };
        estimated_cost_usd = (estimated * 10_000.0).round() / 10_000.0;
    }
    Some(HerdrUsageTelemetry {
        input_tokens,
        output_tokens,
        total_tokens,
        estimated_cost_usd,
        cost_usd: None,
        model: None,
        duration_ms: None,
        last_parsed_at: Some(Utc::now()),
    })
}

const EVIDENCE_DIRS: &[&str] = &["src/", "convex/", "scripts/", "tests/", "app/", "packages/"];

fn path_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-' | '/')
}

/// Node's detected-file pattern from `extractStructuredEvidenceFromTerminal`.
fn detected_files(text: &str, out: &mut Vec<String>) {
    for dir in EVIDENCE_DIRS {
        let mut search_from = 0;
        while let Some(found) = text[search_from..].find(dir) {
            let start = search_from + found;
            search_from = start + dir.len().max(1);
            let boundary_ok = text[..start].chars().last().is_none_or(|ch| !path_char(ch));
            if !boundary_ok {
                continue;
            }
            let mut end = start;
            for (offset, ch) in text[start..].char_indices() {
                if !path_char(ch) {
                    end = start + offset;
                    break;
                }
                end = start + offset + ch.len_utf8();
            }
            let candidate = &text[start..end];
            let Some((stem, ext)) = candidate.rsplit_once('.') else {
                continue;
            };
            if stem.is_empty()
                || ext.is_empty()
                || ext.len() > 8
                || !ext.chars().all(|ch| ch.is_ascii_alphanumeric())
                || !candidate.contains('/')
            {
                continue;
            }
            if !out.iter().any(|existing| existing == candidate) {
                out.push(candidate.to_string());
                if out.len() >= 20 {
                    return;
                }
            }
        }
    }
}

/// Node's `extractStructuredEvidenceFromTerminal` over the stored buffer.
fn extract_evidence(buffer: &[HerdrTerminalLine]) -> HerdrStructuredEvidence {
    let joined = buffer
        .iter()
        .map(|line| sanitize_output(&line.text))
        .collect::<Vec<_>>()
        .join("\n");
    let mut files: Vec<String> = Vec::new();
    detected_files(&joined, &mut files);

    let command_prefixes = [
        "$", "npm ", "pnpm ", "bun ", "npx ", "pytest ", "cargo ", "git ",
    ];
    let mut commands: Vec<String> = Vec::new();
    for line in buffer {
        let trimmed = line.text.trim_start();
        if line.stream == "prompt"
            || command_prefixes
                .iter()
                .any(|prefix| trimmed.starts_with(prefix))
        {
            let command: String = sanitize_output(&line.text).chars().take(140).collect();
            if !commands.contains(&command) {
                commands.push(command);
                if commands.len() >= 15 {
                    break;
                }
            }
        }
    }

    let lower = joined.to_lowercase();
    let tests_mentioned = [
        "vitest",
        "jest",
        "pytest",
        "cargo test",
        "tests passed",
        "test passed",
        "0 failed",
        "passing",
    ]
    .iter()
    .any(|needle| lower.contains(needle));
    let errors: Vec<String> = buffer
        .iter()
        .filter(|line| {
            line.stream == "stderr"
                || ["error:", "failed", "exception", "traceback", "fatal"]
                    .iter()
                    .any(|needle| line.text.to_lowercase().contains(needle))
        })
        .map(|line| sanitize_output(&line.text).chars().take(180).collect())
        .take(10)
        .collect();
    let summary = format!(
        "Collected {} terminal line(s): {} file ref(s), {} command/prompt(s), testsMentioned={}, errors={}.",
        buffer.len(),
        files.len(),
        commands.len(),
        tests_mentioned,
        errors.len()
    );
    HerdrStructuredEvidence {
        extracted_at: Some(Utc::now()),
        summary,
        detected_files: files,
        detected_commands: commands,
        tests_mentioned: Some(tests_mentioned),
        errors_detected: errors,
        git: None,
        attached_to_plan_id: None,
        attached_evidence_id: None,
        files_modified: None,
        tests_run: None,
        commands_executed: None,
        warnings: None,
    }
}

/// Node's `parseNameStatus` (`git diff --name-status` output).
fn parse_name_status(text: &str) -> Vec<HerdrFileChange> {
    let mut changes: Vec<HerdrFileChange> = text
        .lines()
        .filter_map(|line| {
            let parts: Vec<&str> = line.split('\t').collect();
            if parts.len() < 2 || !parts[0].starts_with(['A', 'M', 'D', 'R', 'T', 'C']) {
                return None;
            }
            Some(HerdrFileChange {
                status: parts[0].chars().next().unwrap_or('M').to_string(),
                path: parts[parts.len() - 1].to_string(),
            })
        })
        .collect();
    changes.sort_by(|a, b| a.path.cmp(&b.path));
    changes
}

/// Node's `changesHash`: first 16 hex of sha256 over `S path` lines.
fn changes_hash(changes: &[HerdrFileChange]) -> String {
    let joined = changes
        .iter()
        .map(|change| format!("{} {}", change.status, change.path))
        .collect::<Vec<_>>()
        .join("\n");
    let digest = Sha256::digest(joined.as_bytes());
    digest
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>()[..16]
        .to_string()
}

/// Node's `previewApply`.
fn preview_apply(changes: Vec<HerdrFileChange>) -> HerdrApplyPreview {
    let removed: Vec<String> = changes
        .iter()
        .filter(|change| change.status == "D")
        .map(|change| change.path.clone())
        .collect();
    let count = |status: &str| {
        changes
            .iter()
            .filter(|change| change.status == status)
            .count()
    };
    let (added, modified, deleted) = (count("A"), count("M"), count("D"));
    let other = changes.len() - added - modified - deleted;
    let summary = format!(
        "{} files change: {} added, {} modified, {} removed{}",
        changes.len(),
        added,
        modified,
        deleted,
        if other > 0 {
            format!(", {other} other")
        } else {
            String::new()
        }
    );
    HerdrApplyPreview {
        hash: changes_hash(&changes),
        changes,
        removed,
        summary,
    }
}

/// Node's `confirmApply`: Ok(()) or the refusal reason.
fn confirm_apply(preview: &HerdrApplyPreview, confirmed_hash: Option<&str>) -> Result<(), String> {
    if preview.changes.is_empty() {
        return Ok(());
    }
    match confirmed_hash {
        None => Err(format!(
            "compare first: {}. Confirm the list to apply.",
            preview.summary
        )),
        Some(hash) if hash != preview.hash => Err(
            "the branch changed since you looked at the comparison: look again before applying"
                .to_string(),
        ),
        Some(_) => Ok(()),
    }
}

/// Node's branch-name gate for preview/apply/push.
fn valid_branch_name(name: &str) -> bool {
    !name.is_empty()
        && name.chars().count() <= 120
        && name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '/' | '-'))
}

/// Node's `respondToMissionMcpPrompt` screen check.
fn mcp_prompt_present(text: &str, tool: &str) -> bool {
    let prompt_line = format!("Allow the vdo_mission MCP server to run tool \"{tool}\"?");
    let mut saw_prompt = false;
    let mut saw_allow = false;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed == prompt_line {
            saw_prompt = true;
        }
        // Node pattern: ^›\s*1\. Allow\s+Run the tool and continue$
        if let Some(rest) = trimmed.strip_prefix('›') {
            let rest = rest.trim_start();
            if let Some(after_number) = rest.strip_prefix("1.") {
                let after_allow = after_number.trim_start().strip_prefix("Allow");
                if let Some(tail) = after_allow {
                    if tail.trim_start() == "Run the tool and continue"
                        && !tail.starts_with("Allow")
                    {
                        saw_allow = true;
                    }
                }
            }
        }
    }
    saw_prompt && saw_allow
}

fn valid_mcp_tool_name(tool: &str) -> bool {
    !tool.is_empty()
        && tool.chars().count() <= 160
        && tool
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '.' | '-'))
}

/// Node's spawn budget clamp.
fn clamp_budget(raw: Option<f64>, fallback: f64) -> f64 {
    match raw {
        Some(value) if value.is_finite() && value > 0.0 && value <= 500.0 => value,
        _ => fallback,
    }
}

/// Node's spawn idle-timeout clamp.
fn clamp_idle(raw: Option<f64>) -> i32 {
    match raw {
        Some(value) if value.is_finite() && (5.0..=240.0).contains(&value) => value as i32,
        _ => 30,
    }
}

/// Node's diff file merge (`getMissionFullDiff`): numstat rows first, then
/// porcelain status letters overlaid.
fn diff_files(status_out: &str, numstat_out: &str) -> Vec<HerdrDiffFileSummary> {
    let mut files: Vec<HerdrDiffFileSummary> = Vec::new();
    for line in numstat_out.lines() {
        let parts: Vec<&str> = line.split('\t').collect();
        if parts.len() < 3 {
            continue;
        }
        let additions = if parts[0] == "-" {
            0
        } else {
            parts[0].parse::<i64>().unwrap_or(0)
        };
        let deletions = if parts[1] == "-" {
            0
        } else {
            parts[1].parse::<i64>().unwrap_or(0)
        };
        let path = parts[2..].join("\t").trim().to_string();
        if path.is_empty() {
            continue;
        }
        files.push(HerdrDiffFileSummary {
            path,
            status: "M".to_string(),
            additions,
            deletions,
        });
    }
    for line in status_out.lines() {
        if line.chars().count() < 4 {
            continue;
        }
        let status_raw: String = line.chars().take(2).collect();
        let status = status_raw.trim();
        let status = if status.is_empty() { "M" } else { status };
        let path: String = line.chars().skip(3).collect::<String>().trim().to_string();
        if path.is_empty() {
            continue;
        }
        match files.iter_mut().find(|file| file.path == path) {
            Some(existing) => existing.status = status.to_string(),
            None => files.push(HerdrDiffFileSummary {
                path,
                status: status.to_string(),
                additions: 0,
                deletions: 0,
            }),
        }
    }
    files.truncate(120);
    files
}

// ---------------------------------------------------------------------------
// Git helpers (workspace sanitized spawns)
// ---------------------------------------------------------------------------

fn git_err_text(error: &str) -> String {
    sanitize_output(error).chars().take(500).collect()
}

async fn git_trimmed(dir: &Path, args: &[&str], timeout_secs: u64) -> Result<String, String> {
    git_output(dir, args, timeout_secs)
        .await
        .map(|text| text.trim().to_string())
        .map_err(|error| git_err_text(&error))
}

struct GitInspect {
    current_commit_sha: String,
    status: String,
    tracked_diff: String,
    diff_check_exit_code: Value,
}

async fn inspect_mission_diff(workdir: &Path, base_commit_sha: &str) -> Result<GitInspect, String> {
    let current_commit_sha = git_trimmed(workdir, &["rev-parse", "HEAD"], 10).await?;
    let status = git_trimmed(
        workdir,
        &["status", "--porcelain=v1", "--untracked-files=normal"],
        10,
    )
    .await?;
    let tracked_diff = git_trimmed(
        workdir,
        &[
            "--no-pager",
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            "--stat",
            base_commit_sha,
            "--",
        ],
        10,
    )
    .await?;
    let check = run_command(
        "git",
        &[
            "-c",
            "core.fsmonitor=false",
            "-c",
            "core.hooksPath=/dev/null",
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            "--check",
            base_commit_sha,
            "--",
        ],
        workdir,
        10,
    )
    .await;
    let diff_check_exit_code = if check.timed_out {
        Value::Null
    } else {
        json!(check.code)
    };
    Ok(GitInspect {
        current_commit_sha,
        status,
        tracked_diff,
        diff_check_exit_code,
    })
}

/// The main checkout root behind a linked worktree (`--git-common-dir`
/// parent), resolved against the worktree when relative.
async fn repo_root_of(workdir: &Path) -> Option<PathBuf> {
    let common = git_output(workdir, &["rev-parse", "--git-common-dir"], 5)
        .await
        .ok()?;
    let common = common.trim();
    if common.is_empty() {
        return None;
    }
    let common_path = if Path::new(common).is_absolute() {
        PathBuf::from(common)
    } else {
        workdir.join(common)
    };
    let canonical = std::fs::canonicalize(&common_path).unwrap_or(common_path);
    canonical.parent().map(Path::to_path_buf)
}

fn valid_commit_sha(sha: &str) -> bool {
    (40..=64).contains(&sha.len())
        && sha.chars().all(|ch| ch.is_ascii_hexdigit())
        && sha.to_lowercase() == sha
}

// ---------------------------------------------------------------------------
// Spawn support loaders
// ---------------------------------------------------------------------------

struct CustomAgentLite {
    id_text: String,
    preferred_cli_id: Option<String>,
    assigned_vertical_ids: Vec<String>,
    max_cost_per_run_usd: Option<f64>,
    max_concurrent_runs: i32,
}

#[derive(sqlx::FromRow)]
struct AgentRowLite {
    id: Uuid,
    slug: Option<String>,
    model: Option<String>,
    command: String,
    runtime: String,
}

fn cli_for_agent_row(row: &AgentRowLite) -> Option<&'static CliDefinition> {
    if let Some(slug) = row.slug.as_deref() {
        if let Some(cli_id) = slug.strip_prefix("herdr-") {
            if let Some(profile) = find_cli(cli_id) {
                return Some(profile);
            }
        }
    }
    if let Some(model) = row.model.as_deref() {
        if let Some(profile) = find_cli(model) {
            return Some(profile);
        }
    }
    if let Some(profile) = crate::herdr::catalog::CLI_DEFINITIONS
        .iter()
        .find(|definition| definition.binary == row.command)
    {
        return Some(profile);
    }
    let cli_id = match row.runtime.as_str() {
        "claude_code" => "claude-code",
        "codex" => "codex-cli",
        "gemini_cli" => "gemini-cli",
        "opencode" => "opencode",
        "cursor" => "cursor-agent",
        "antigravity" => "agy",
        "qwen_code" => "qwen-code",
        _ => return None,
    };
    find_cli(cli_id)
}

async fn load_custom_agent(
    state: &AppState,
    organization_id: Uuid,
    agent_id: &str,
) -> anyhow::Result<Option<CustomAgentLite>> {
    let mut row: Option<AgentRowLite> = None;
    if let Ok(uuid) = agent_id.parse::<Uuid>() {
        row = sqlx::query_as::<_, AgentRowLite>(
            "SELECT id, slug, model, command, runtime FROM agent_registrations \
             WHERE organization_id = $1 AND id = $2",
        )
        .bind(organization_id)
        .bind(uuid)
        .fetch_optional(&state.db)
        .await?;
    }
    if row.is_none() {
        let slug = agent_id
            .strip_prefix("agt-herdr-")
            .map(|cli_id| format!("herdr-{cli_id}"))
            .unwrap_or_else(|| agent_id.to_string());
        row = sqlx::query_as::<_, AgentRowLite>(
            "SELECT id, slug, model, command, runtime FROM agent_registrations \
             WHERE organization_id = $1 AND slug = $2",
        )
        .bind(organization_id)
        .bind(&slug)
        .fetch_optional(&state.db)
        .await?;
    }
    let Some(row) = row else {
        return Ok(None);
    };
    let profile = cli_for_agent_row(&row);
    let is_herdr = row
        .slug
        .as_deref()
        .is_some_and(|slug| slug.starts_with("herdr-"));
    Ok(Some(CustomAgentLite {
        id_text: match profile {
            Some(profile) if is_herdr => format!("agt-herdr-{}", profile.id),
            _ => row.id.to_string(),
        },
        preferred_cli_id: profile.map(|profile| profile.id.to_string()),
        assigned_vertical_ids: profile
            .filter(|_| is_herdr)
            .map(|profile| {
                profile
                    .recommended_vertical_ids
                    .iter()
                    .map(|id| id.to_string())
                    .collect()
            })
            .unwrap_or_default(),
        max_cost_per_run_usd: if is_herdr { Some(10.0) } else { None },
        max_concurrent_runs: if is_herdr { 2 } else { 4 },
    }))
}

#[derive(sqlx::FromRow)]
struct VerticalLite {
    code: String,
    status: String,
    accessible_repository_ids: Vec<String>,
    max_concurrent_runs: i32,
    max_cost_per_run_usd: f64,
}

async fn load_vertical_lite(
    state: &AppState,
    organization_id: Uuid,
    vertical_id: &str,
) -> anyhow::Result<Option<VerticalLite>> {
    let row = sqlx::query_as::<_, VerticalLite>(
        "SELECT code, status, accessible_repository_ids, max_concurrent_runs, \
         max_cost_per_run_usd FROM engineering_verticals \
         WHERE organization_id = $1 AND id = $2",
    )
    .bind(organization_id)
    .bind(vertical_id)
    .fetch_optional(&state.db)
    .await?;
    Ok(row)
}

/// Node's `verticalLaunchError` over the lite rows.
fn vertical_launch_error(
    vertical: Option<&VerticalLite>,
    agent: Option<&CustomAgentLite>,
    repository_id: Option<&str>,
    running: usize,
) -> Option<String> {
    if vertical.is_none() && agent.is_none() {
        return Some("Select an active vertical or custom agent profile.".to_string());
    }
    if let Some(vertical) = vertical {
        if vertical.status != "active" {
            return Some("Select an active agent profile.".to_string());
        }
        if !vertical.accessible_repository_ids.is_empty()
            && !repository_id.is_some_and(|id| {
                vertical
                    .accessible_repository_ids
                    .iter()
                    .any(|allowed| allowed == id)
            })
        {
            return Some(
                "This repository is outside the agent profile’s configured scope.".to_string(),
            );
        }
    }
    let max_concurrent = agent
        .map(|agent| agent.max_concurrent_runs)
        .or_else(|| vertical.map(|vertical| vertical.max_concurrent_runs))
        .unwrap_or(4);
    if max_concurrent > 0 && running >= max_concurrent as usize {
        return Some("This agent profile has reached its concurrent mission limit.".to_string());
    }
    None
}

#[derive(sqlx::FromRow)]
struct RepoLite {
    id: Uuid,
    project_id: Uuid,
    full_name: String,
    local_path: Option<String>,
}

const REPO_LITE_COLUMNS: &str = "id, project_id, full_name, local_path";

async fn load_repo_lite(
    state: &AppState,
    organization_id: Uuid,
    repository_id: Uuid,
) -> anyhow::Result<Option<RepoLite>> {
    let row = sqlx::query_as::<_, RepoLite>(&format!(
        "SELECT {REPO_LITE_COLUMNS} FROM repositories \
         WHERE organization_id = $1 AND id = $2"
    ))
    .bind(organization_id)
    .bind(repository_id)
    .fetch_optional(&state.db)
    .await?;
    Ok(row)
}

async fn attached_repo_for_project(
    state: &AppState,
    organization_id: Uuid,
    project_id: Uuid,
) -> anyhow::Result<Option<RepoLite>> {
    let rows = sqlx::query_as::<_, RepoLite>(&format!(
        "SELECT {REPO_LITE_COLUMNS} FROM repositories \
         WHERE organization_id = $1 AND project_id = $2 AND local_path IS NOT NULL \
         ORDER BY created_at DESC"
    ))
    .bind(organization_id)
    .bind(project_id)
    .fetch_all(&state.db)
    .await?;
    Ok(if rows.len() == 1 {
        rows.into_iter().next()
    } else {
        None
    })
}

#[derive(sqlx::FromRow)]
struct PlanLite {
    id: Uuid,
    project_id: Option<Uuid>,
    session_id: Uuid,
    steps: Value,
    security_gate: Value,
    review_comments: Value,
    evidence: Value,
    created_at: DateTime<Utc>,
}

async fn load_plan_lite(
    state: &AppState,
    organization_id: Uuid,
    plan_id: Uuid,
) -> anyhow::Result<Option<PlanLite>> {
    let row = sqlx::query_as::<_, PlanLite>(
        "SELECT id, project_id, session_id, steps, security_gate, review_comments, \
         evidence, created_at FROM brain_plans \
         WHERE organization_id = $1 AND id = $2",
    )
    .bind(organization_id)
    .bind(plan_id)
    .fetch_optional(&state.db)
    .await?;
    Ok(row)
}

/// Node's `needsPlanApproval`.
async fn needs_plan_approval(state: &AppState, organization_id: Uuid, plan: &PlanLite) -> bool {
    let required = plan
        .security_gate
        .get("required")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if !required {
        return false;
    }
    let approval_uuid = plan
        .security_gate
        .get("approvalId")
        .and_then(Value::as_str)
        .and_then(|raw| raw.parse::<Uuid>().ok());
    let Some(approval_uuid) = approval_uuid else {
        return true;
    };
    let status: Option<String> =
        sqlx::query_scalar("SELECT status FROM approvals WHERE organization_id = $1 AND id = $2")
            .bind(organization_id)
            .bind(approval_uuid)
            .fetch_optional(&state.db)
            .await
            .ok()
            .flatten();
    status.as_deref() != Some("approved")
}

#[derive(Debug, Clone)]
struct StepLite {
    id: String,
    vertical_id: String,
    status: String,
    depends_on: Vec<String>,
}

fn steps_from_value(steps: &Value) -> Vec<StepLite> {
    let Some(items) = steps.as_array() else {
        return Vec::new();
    };
    items
        .iter()
        .map(|item| StepLite {
            id: item
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            vertical_id: item
                .get("verticalId")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            status: item
                .get("status")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            depends_on: item
                .get("dependsOnStepIds")
                .and_then(Value::as_array)
                .map(|deps| {
                    deps.iter()
                        .filter_map(Value::as_str)
                        .map(ToString::to_string)
                        .collect()
                })
                .unwrap_or_default(),
        })
        .collect()
}

fn resolve_local_path(raw: &str) -> PathBuf {
    let path = PathBuf::from(raw);
    if path.is_absolute() {
        path
    } else {
        std::env::current_dir().unwrap_or_default().join(path)
    }
}

async fn running_session_count(
    state: &AppState,
    organization_id: Uuid,
    agent_id: Option<&str>,
    vertical_id: &str,
) -> anyhow::Result<i64> {
    let count: i64 = if let Some(agent_id) = agent_id {
        sqlx::query_scalar(
            "SELECT COUNT(*) FROM herdr_sessions \
             WHERE organization_id = $1 AND agent_id = $2 \
             AND state IN ('idle', 'running', 'awaiting_input')",
        )
        .bind(organization_id)
        .bind(agent_id)
        .fetch_one(&state.db)
        .await?
    } else {
        sqlx::query_scalar(
            "SELECT COUNT(*) FROM herdr_sessions \
             WHERE organization_id = $1 AND vertical_id = $2 \
             AND state IN ('idle', 'running', 'awaiting_input')",
        )
        .bind(organization_id)
        .bind(vertical_id)
        .fetch_one(&state.db)
        .await?
    };
    Ok(count)
}

fn body_or_empty(body: Option<Json<Value>>) -> Value {
    match body {
        Some(Json(value)) => value,
        None => json!({}),
    }
}

// ---------------------------------------------------------------------------
// Handlers
// ---------------------------------------------------------------------------

#[utoipa::path(
    post,
    path = "/api/v1/autonomous/herdr/sessions",
    tag = "runs",
    request_body(content = serde_json::Value, description = "Fields: `agentId`, `verticalId`, `cliId`, `model`, `machineId`, `projectId`, `repositoryId`, `planId`, `stepId`, `title`, `initialPrompt`, `streamSessionId`, `budgetLimitUsd`, `idleTimeoutMinutes`, `mcp`, `remoteCwd`."),
    responses(
        (status = 201, description = "Herdr session spawned", body = HerdrSpawnResponse),
        (status = 400, description = "Unsupported CLI or repository mismatch", body = crate::api::auth::NodeErrorBody),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions, project access denied or host workspace closed", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "Agent, machine, repository or plan not found", body = crate::api::auth::NodeErrorBody),
        (status = 409, description = "Launch refused", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn spawn_session(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Option<Json<Value>>,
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
    let body = body_or_empty(body);
    let org = context.organization.id;

    let agent_id_text = opt_str_field(&body, "agentId", 80);
    let custom_agent = match &agent_id_text {
        Some(agent_id) => match load_custom_agent(&state, org, agent_id).await {
            Ok(agent) => agent,
            Err(error) => return ApiError::internal(error).into_response(),
        },
        None => None,
    };
    if agent_id_text.is_some() && custom_agent.is_none() {
        return node_error(StatusCode::NOT_FOUND, "Selected agent profile not found.");
    }

    let vertical_hint = opt_str_field(&body, "verticalId", 60).or_else(|| {
        custom_agent
            .as_ref()
            .and_then(|agent| agent.assigned_vertical_ids.first().cloned())
    });
    let requested_cli = str_field(&body, "cliId", 60);
    let mut resolved_cli_id = if !requested_cli.is_empty() {
        requested_cli.clone()
    } else {
        custom_agent
            .as_ref()
            .and_then(|agent| agent.preferred_cli_id.clone())
            .unwrap_or_default()
    };
    if resolved_cli_id.is_empty() {
        if let Some(vertical_id) = vertical_hint.as_deref() {
            if let Err(error) = seed_bindings_if_empty(&state, org).await {
                return ApiError::internal(error).into_response();
            }
            match load_bindings(&state, org).await {
                Ok(bindings) => {
                    if let Some(bound) = bindings.get(vertical_id) {
                        resolved_cli_id = bound.clone();
                    }
                }
                Err(error) => return ApiError::internal(error).into_response(),
            }
        }
    }
    let Some(profile) = find_cli(&resolved_cli_id) else {
        let shown = if !requested_cli.is_empty() {
            requested_cli
        } else {
            resolved_cli_id
        };
        return node_error(
            StatusCode::BAD_REQUEST,
            format!("Unsupported Herdr CLI \"{shown}\""),
        );
    };
    let requested_model_raw = str_field(&body, "model", 120);
    let requested_model = if accepts_model(profile, &requested_model_raw) {
        requested_model_raw.trim().to_string()
    } else {
        String::new()
    };

    let machine_id = opt_str_field(&body, "machineId", 80);
    let machine = match &machine_id {
        Some(id) => match load_machine(&state, org, id).await {
            Ok(machine) => machine,
            Err(error) => return ApiError::internal(error).into_response(),
        },
        None => None,
    };
    if machine_id.is_some() && machine.is_none() {
        return node_error(
            StatusCode::NOT_FOUND,
            "Selected remote Herdr machine not found.",
        );
    }

    let requested_project_text = opt_str_field(&body, "projectId", 80);
    let requested_project_uuid = requested_project_text
        .as_deref()
        .and_then(|text| text.parse::<Uuid>().ok());
    if requested_project_text.is_some()
        && requested_project_uuid.is_none()
        && !project_body_allowed(&state, &context, requested_project_text.as_deref()).await
    {
        let text = requested_project_text.clone().unwrap_or_default();
        return deny_project(&state, &context, "herdr_session", &text, &text).await;
    }
    let repository_id_text = opt_str_field(&body, "repositoryId", 80);
    let mut repo: Option<RepoLite> = None;
    if let Some(repo_text) = repository_id_text.as_deref() {
        let repo_uuid = repo_text.parse::<Uuid>().ok();
        repo = match repo_uuid {
            Some(uuid) => match load_repo_lite(&state, org, uuid).await {
                Ok(repo) => repo,
                Err(error) => return ApiError::internal(error).into_response(),
            },
            None => None,
        };
        if repo.is_none() {
            return node_error(StatusCode::NOT_FOUND, "Repository not found");
        }
    } else if let Some(project_uuid) = requested_project_uuid {
        repo = match attached_repo_for_project(&state, org, project_uuid).await {
            Ok(repo) => repo,
            Err(error) => return ApiError::internal(error).into_response(),
        };
    }
    let project_id = repo
        .as_ref()
        .map(|repo| repo.project_id)
        .or(requested_project_uuid);
    if let Some(project_uuid) = project_id {
        if !can_access_project_id(&state, &context, Some(project_uuid)).await {
            let text = project_uuid.to_string();
            return deny_project(&state, &context, "herdr_session", &text, &text).await;
        }
    }
    if let (Some(repo), Some(requested)) = (repo.as_ref(), requested_project_uuid) {
        if requested != repo.project_id {
            return node_error(
                StatusCode::BAD_REQUEST,
                "Repository belongs to a different project",
            );
        }
    }
    if machine.is_none() {
        if let Some(repo) = repo.as_ref() {
            let clone_ok = repo
                .local_path
                .as_deref()
                .is_some_and(|path| resolve_local_path(path).exists());
            if !clone_ok {
                return node_error(
                    StatusCode::CONFLICT,
                    "Attach a local clone of the selected repository before starting the mission",
                );
            }
        }
        if project_id.is_some() && repo.is_none() {
            return node_error(
                StatusCode::CONFLICT,
                "Select an attached local checkout for this project mission.",
            );
        }
    }

    let vertical_id = opt_str_field(&body, "verticalId", 60)
        .or_else(|| {
            custom_agent
                .as_ref()
                .and_then(|agent| agent.assigned_vertical_ids.first().cloned())
        })
        .unwrap_or_else(|| {
            profile
                .recommended_vertical_ids
                .first()
                .map(|id| id.to_string())
                .unwrap_or_default()
        });
    let plan_id_text = opt_str_field(&body, "planId", 80);
    let plan: Option<PlanLite> = match &plan_id_text {
        Some(text) => {
            let plan_uuid = text.parse::<Uuid>().ok();
            match plan_uuid {
                Some(uuid) => match load_plan_lite(&state, org, uuid).await {
                    Ok(plan) => plan,
                    Err(error) => return ApiError::internal(error).into_response(),
                },
                None => None,
            }
        }
        None => None,
    };
    if plan_id_text.is_some()
        && (plan.is_none()
            || plan
                .as_ref()
                .is_some_and(|plan| plan.project_id != project_id))
    {
        return node_error(
            StatusCode::NOT_FOUND,
            "Plan is unavailable in this project.",
        );
    }
    if let Some(plan) = plan.as_ref() {
        if needs_plan_approval(&state, org, plan).await {
            return node_error(
                StatusCode::CONFLICT,
                "Approve the plan before dispatching its agents.",
            );
        }
    }
    let step_id_text = str_field(&body, "stepId", 80);
    let steps = plan
        .as_ref()
        .map(|plan| steps_from_value(&plan.steps))
        .unwrap_or_default();
    let step = if step_id_text.is_empty() {
        None
    } else {
        steps
            .iter()
            .find(|step| step.id == step_id_text && step.vertical_id == vertical_id)
            .cloned()
    };
    if !step_id_text.is_empty() {
        let unavailable = match step.as_ref() {
            None => true,
            Some(step) => {
                !matches!(step.status.as_str(), "pending" | "ready")
                    || step.depends_on.iter().any(|dependency| {
                        !steps
                            .iter()
                            .find(|candidate| &candidate.id == dependency)
                            .is_some_and(|candidate| candidate.status == "completed")
                    })
            }
        };
        if unavailable {
            return node_error(
                StatusCode::CONFLICT,
                "This step is unavailable or still waiting for its dependencies.",
            );
        }
    }

    if let Err(error) = crate::brain::verticals::seed_defaults_if_empty(&state, org).await {
        return ApiError::internal(error).into_response();
    }
    let vertical = if vertical_id.is_empty() {
        None
    } else {
        match load_vertical_lite(&state, org, &vertical_id).await {
            Ok(vertical) => vertical,
            Err(error) => return ApiError::internal(error).into_response(),
        }
    };
    let running = match running_session_count(
        &state,
        org,
        custom_agent.as_ref().map(|agent| agent.id_text.as_str()),
        &vertical_id,
    )
    .await
    {
        Ok(count) => count.max(0) as usize,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    if let Some(message) = crate::agent_places::refusal(state.runtime.places()) {
        return node_error(StatusCode::CONFLICT, message);
    }
    if let Some(message) = vertical_launch_error(
        vertical.as_ref(),
        custom_agent.as_ref(),
        repo.as_ref().map(|repo| repo.id.to_string()).as_deref(),
        running,
    ) {
        return node_error(StatusCode::CONFLICT, message);
    }

    let title = {
        let given = str_field(&body, "title", 160);
        if !given.is_empty() {
            given
        } else {
            let label = custom_agent
                .as_ref()
                .map(|_| requested_cli.clone())
                .unwrap_or_default();
            let _ = label;
            format!(
                "{} Session ({})",
                profile.name,
                vertical
                    .as_ref()
                    .map(|vertical| vertical.code.clone())
                    .filter(|code| !code.is_empty())
                    .unwrap_or_else(|| vertical_id.clone())
            )
        }
    };
    let initial_prompt_text = opt_str_field(&body, "initialPrompt", 3000);
    let stream_session_id = opt_str_field(&body, "streamSessionId", 80);
    let budget_fallback = custom_agent
        .as_ref()
        .and_then(|agent| agent.max_cost_per_run_usd)
        .or_else(|| {
            vertical
                .as_ref()
                .map(|vertical| vertical.max_cost_per_run_usd)
        })
        .unwrap_or(10.0);
    let budget_limit_usd = clamp_budget(
        body.get("budgetLimitUsd").and_then(Value::as_f64),
        budget_fallback,
    );
    let idle_timeout_minutes = clamp_idle(body.get("idleTimeoutMinutes").and_then(Value::as_f64));

    // Verified mission MCP grant (Node shape checks; the DNS/HTTPS
    // revalidation of the endpoint is not ported).
    let mut mission_mcp_tools: Option<Vec<String>> = None;
    if let Some(mcp_value) = body.get("mcp") {
        let bearer = mcp_value.get("bearerTokenEnv");
        let bearer_text: Option<String> = match bearer {
            Some(Value::String(text)) => Some(text.clone()),
            Some(Value::Null) | None => None,
            Some(_) => {
                return node_error(
                    StatusCode::BAD_REQUEST,
                    "Use a dedicated VDO_MCP_ environment variable for the agent credential.",
                )
            }
        };
        if let Some(bearer_text) = bearer_text.as_deref() {
            let valid_bearer = bearer_text.strip_prefix("VDO_MCP_").is_some_and(|tail| {
                !tail.is_empty()
                    && tail.chars().count() <= 48
                    && tail
                        .chars()
                        .all(|ch| ch.is_ascii_uppercase() || ch.is_ascii_digit() || ch == '_')
            });
            if !valid_bearer {
                return node_error(
                    StatusCode::BAD_REQUEST,
                    "Use a dedicated VDO_MCP_ environment variable for the agent credential.",
                );
            }
        }
        let integration: Option<(Option<String>, String, Option<Value>, bool)> =
            sqlx::query_as::<_, (Option<String>, String, Option<Value>, bool)>(
                "SELECT endpoint_url, status, discovered_tools, sealed_secret IS NOT NULL \
                 FROM integrations WHERE organization_id = $1 AND id = 'mcp'",
            )
            .bind(org)
            .fetch_optional(&state.db)
            .await
            .unwrap_or(None);
        let tools_value = mcp_value.get("tools");
        let discovered: Vec<String> = integration
            .as_ref()
            .and_then(|(_, _, discovered, _)| discovered.clone())
            .and_then(|value| serde_json::from_value(value).ok())
            .unwrap_or_default();
        let tools_ok = match tools_value.and_then(Value::as_array) {
            Some(tools) if (1..=10).contains(&tools.len()) => tools.iter().all(|tool| {
                tool.as_str().is_some_and(|text| {
                    valid_mcp_tool_name(text) && discovered.iter().any(|d| d == text)
                })
            }),
            _ => false,
        };
        let endpoint_matches = integration
            .as_ref()
            .is_some_and(|(endpoint, status, _, _)| {
                status == "connected"
                    && endpoint.is_some()
                    && mcp_value.get("endpoint").and_then(Value::as_str) == endpoint.as_deref()
            });
        let secret_ok = integration
            .as_ref()
            .map(|(_, _, _, has_secret)| !has_secret || bearer_text.is_some())
            .unwrap_or(false);
        let has_local_clone = repo
            .as_ref()
            .and_then(|repo| repo.local_path.as_deref())
            .is_some_and(|path| resolve_local_path(path).exists());
        if !has_local_clone || !endpoint_matches || !secret_ok || !tools_ok {
            return node_error(
                StatusCode::BAD_REQUEST,
                "Select verified tools for a direct MCP mission. Authenticated endpoints require a dedicated environment variable.",
            );
        }
        let running_now = match running_session_count(
            &state,
            org,
            custom_agent.as_ref().map(|agent| agent.id_text.as_str()),
            &vertical_id,
        )
        .await
        {
            Ok(count) => count.max(0) as usize,
            Err(error) => return ApiError::internal(error).into_response(),
        };
        let current_error = vertical_launch_error(
            vertical.as_ref(),
            custom_agent.as_ref(),
            repo.as_ref().map(|repo| repo.id.to_string()).as_deref(),
            running_now,
        );
        let plan_blocked = match plan.as_ref() {
            Some(plan) => needs_plan_approval(&state, org, plan).await,
            None => false,
        };
        if current_error.is_some() || plan_blocked {
            return node_error(
                StatusCode::CONFLICT,
                current_error.unwrap_or_else(|| {
                    "Approve the plan before dispatching its agents.".to_string()
                }),
            );
        }
        let mut tools: Vec<String> = tools_value
            .and_then(Value::as_array)
            .map(|tools| {
                tools
                    .iter()
                    .filter_map(Value::as_str)
                    .map(ToString::to_string)
                    .collect()
            })
            .unwrap_or_default();
        tools.dedup();
        mission_mcp_tools = Some(tools);
    }

    let machine_label = machine.as_ref().map(|machine| machine.label.clone());
    let remote_cwd = match (
        &machine_label,
        body.get("remoteCwd").and_then(Value::as_str),
    ) {
        (Some(_), Some(text)) if !text.trim().is_empty() => {
            Some(text.trim().chars().take(240).collect::<String>())
        }
        _ => None,
    };
    let repo_path = repo
        .as_ref()
        .and_then(|repo| repo.local_path.as_deref())
        .map(resolve_local_path)
        .filter(|path| path.exists());
    let input_cwd = remote_cwd
        .clone()
        .map(PathBuf::from)
        .or_else(|| repo_path.clone())
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));

    let pane_generated: String = format!(
        "herdr-{}-{}",
        &profile.id[..profile.id.len().min(10)],
        &Uuid::new_v4().simple().to_string()[..6]
    )
    .chars()
    .map(|ch| {
        if ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-') {
            ch
        } else {
            '-'
        }
    })
    .collect();
    let Some(agent_kind) = native_agent_kind(profile.binary) else {
        audit_herdr(
            &state,
            &context,
            "herdr:session_spawn",
            "herdr_session",
            &pane_generated,
            "error",
            "This CLI has no verified Herdr agent-start mapping.".to_string(),
        )
        .await;
        return node_error(
            StatusCode::CONFLICT,
            "This CLI has no verified Herdr agent-start mapping.",
        );
    };

    // The agent works in its own copy of the project on the working branch (the one
    // chosen for it, else `dev` or the default branch), made once per agent and reused. The project's checkout gets no branch and no worktree.
    let mut working_directory = input_cwd.clone();
    let mut base_commit_sha: Option<String> = None;
    let mut base_branch: Option<String> = None;
    let branch_name: Option<String> = None;
    if machine_label.is_none() {
        let root = repo_path.clone().unwrap_or_else(|| input_cwd.clone());
        let root = std::fs::canonicalize(&root).unwrap_or(root);
        let chosen = match project_id {
            Some(project) => crate::work_branch::chosen(&state.db, project).await,
            None => Ok(None),
        };
        let copy = match chosen {
            Ok(branch) => crate::agent_copy::agent_copy(&root, profile.id, branch.as_deref()).await,
            Err(error) => Err(error),
        };
        let copy = match copy {
            Ok(copy) => copy,
            Err(error) => {
                audit_herdr(
                    &state,
                    &context,
                    "herdr:session_spawn",
                    "herdr_session",
                    &pane_generated,
                    "error",
                    git_err_text(&error),
                )
                .await;
                return node_error(StatusCode::CONFLICT, git_err_text(&error));
            }
        };
        let head = git_trimmed(&copy.path, &["rev-parse", "--verify", "HEAD^{commit}"], 5).await;
        let Some(head) = head.ok().filter(|sha| valid_commit_sha(sha)) else {
            audit_herdr(
                &state,
                &context,
                "herdr:session_spawn",
                "herdr_session",
                &pane_generated,
                "error",
                "A mission requires a readable Git checkout with a committed HEAD.".to_string(),
            )
            .await;
            return node_error(
                StatusCode::CONFLICT,
                "A mission requires a readable Git checkout with a committed HEAD.",
            );
        };
        base_commit_sha = Some(head);
        base_branch = Some(copy.branch.clone());
        working_directory = copy.path;
    }

    let conversation_uuid = Uuid::new_v4();
    let planned_brain_session: Option<Uuid> = match (&plan, project_id) {
        (Some(plan), _) => Some(plan.session_id),
        (None, Some(_)) => Some(conversation_uuid),
        (None, None) => None,
    };

    let task_text = initial_prompt_text.clone().unwrap_or_else(|| {
        "Study the mission checkout, summarize the relevant repository structure, and wait for the operator before making changes.".to_string()
    });
    let mut constraints: Vec<String> = Vec::new();
    if let Some(sha) = base_commit_sha.as_deref() {
        let mut line = format!(
            "Repository {} at commit {} (your own copy, on the working branch {}: commit only your files, `git pull --rebase` and push to it; never make a branch",
            repo.as_ref()
                .map(|repo| repo.full_name.as_str())
                .unwrap_or("local checkout"),
            sha,
            base_branch.as_deref().unwrap_or("HEAD")
        );
        if let Some(branch) = branch_name.as_deref() {
            line.push_str(&format!(", mission branch {branch}"));
        }
        line.push(')');
        line.push('.');
        constraints.push(line);
    } else if let Some(label) = machine_label.as_deref() {
        constraints.push(format!(
            "Remote runner machine \"{label}\" working directory: {}.",
            working_directory.display()
        ));
    }
    constraints.push(
        "Work in this mission checkout. Read AGENTS.md where present, then the README, lockfile, CI and relevant tests.".to_string(),
    );
    constraints.push(
        "Report files changed, commands with exit codes, and observed results. Leave publishing, merging and deployment to the reviewer.".to_string(),
    );
    if let Some(project_uuid) = project_id {
        if let Ok(Some(project_row)) = sqlx::query(
            "SELECT key, name, environment FROM projects WHERE id = $1 AND organization_id = $2",
        )
        .bind(project_uuid)
        .bind(org)
        .fetch_optional(&state.db)
        .await
        {
            let key: String = project_row.try_get("key").unwrap_or_default();
            let name: String = project_row.try_get("name").unwrap_or_default();
            let environment: String = project_row.try_get("environment").unwrap_or_default();
            if !name.is_empty() {
                constraints.push(format!("Project {key}: {name} ({environment})."));
            }
        }
    }
    if let Some(brain_id) = planned_brain_session {
        let mut line = format!("Shared Brain conversation {brain_id}");
        if let Some(plan) = plan.as_ref() {
            line.push_str(&format!(", plan {}", plan.id));
        }
        line.push_str(". Deliver findings and handoffs using mission evidence.");
        constraints.push(line);
    }
    let initial_prompt_full: String =
        sanitize_output(&format!("Task: {task_text}\n\n{}", constraints.join("\n")))
            .chars()
            .take(3990)
            .collect();

    let spawn_client = herdr_client(Duration::from_secs(35));
    let opened = match spawn_client
        .workspace_open(&pane_generated, &working_directory.display().to_string())
        .await
    {
        Ok(opened) => opened,
        Err(error) => {
            let message = socket_unreachable(&error.to_string());
            audit_herdr(
                &state,
                &context,
                "herdr:session_spawn",
                "herdr_session",
                &pane_generated,
                "error",
                message.clone(),
            )
            .await;
            return node_error(StatusCode::CONFLICT, message);
        }
    };
    let native_pane_id = opened.pane_id.clone();

    let mut engine_args: Vec<String> = Vec::new();
    if agent_kind == "codex" {
        engine_args.push("--sandbox".to_string());
        engine_args.push("workspace-write".to_string());
    }
    engine_args.extend(model_args(profile.id, &requested_model));
    let started = spawn_client
        .agent_start(&pane_generated, agent_kind, &native_pane_id, &engine_args)
        .await;
    if let Err(error) = started {
        let _ = spawn_client.pane_close(&native_pane_id).await;
        let message = socket_unreachable(&error.to_string());
        audit_herdr(
            &state,
            &context,
            "herdr:session_spawn",
            "herdr_session",
            &pane_generated,
            "error",
            message.clone(),
        )
        .await;
        return node_error(StatusCode::CONFLICT, message);
    }

    let ts = Utc::now();
    let dispatch = spawn_client
        .agent_prompt(&native_pane_id, &initial_prompt_full)
        .await;
    let (spawn_ok, session_state, output_text) = match &dispatch {
        Ok(()) => (
            true,
            "running".to_string(),
            format!(
                "Herdr agent ready in pane {native_pane_id}{}",
                machine_label
                    .as_ref()
                    .map(|label| format!(" (machine={label})"))
                    .unwrap_or_default()
            ),
        ),
        Err(error) => (false, "failed".to_string(), error.to_string()),
    };

    let brain_session_id = if plan.is_some() || project_id.is_some() {
        planned_brain_session
    } else {
        None
    };
    if plan.is_none() {
        if let Some(project_uuid) = project_id {
            let display_name = user_display_name(&state, &context).await;
            let _ = sqlx::query(
                "INSERT INTO brain_sessions (id, organization_id, project_id, title, created_by, created_by_name) \
                 VALUES ($1, $2, $3, $4, $5, $6)",
            )
            .bind(conversation_uuid)
            .bind(org)
            .bind(project_uuid)
            .bind(&title)
            .bind(context.user.id)
            .bind(display_name)
            .execute(&state.db)
            .await;
        }
    }

    let session_id = new_session_id();
    let mut row = SessionRow {
        organization_id: org,
        id: session_id.clone(),
        pane_id: native_pane_id.clone(),
        native_pane_id: Some(native_pane_id.clone()),
        cli_id: profile.id.to_string(),
        cli_name: profile.name.to_string(),
        support_tier: Some(profile.support_tier.to_string()),
        cli_binary: Some(profile.binary.to_string()),
        title: title.clone(),
        project_id,
        repository_id: repo.as_ref().map(|repo| repo.id),
        repository_full_name: repo.as_ref().map(|repo| repo.full_name.clone()),
        vertical_id: Some(vertical_id.clone()).filter(|text| !text.is_empty()),
        agent_id: custom_agent.as_ref().map(|agent| agent.id_text.clone()),
        brain_session_id,
        stream_session_id: stream_session_id.clone(),
        plan_id: plan.as_ref().map(|plan| plan.id),
        step_id: step.as_ref().map(|step| step.id.clone()),
        workflow_id: None,
        machine_id: machine.as_ref().map(|machine| machine.id.clone()),
        machine_label: machine_label.clone(),
        working_directory: working_directory.display().to_string(),
        worktree_path: branch_name
            .as_ref()
            .map(|_| working_directory.display().to_string()),
        base_commit_sha: base_commit_sha.clone(),
        base_branch: base_branch.clone(),
        branch_name: branch_name.clone(),
        brief_path: None,
        worktree_closed_at: None,
        state: session_state.clone(),
        execution_mode: "live_herdr_cli".to_string(),
        resume_session_id: None,
        last_prompt: initial_prompt_text.as_deref().map(sanitize_output),
        last_activity_at: Some(ts),
        last_heartbeat_at: Some(ts),
        agent_registration_id: None,
        model: None,
        stopped_at: None,
        terminal_buffer: json!([]),
        active_skill_slugs: Vec::new(),
        active_mcp_server_ids: Vec::new(),
        active_plugin_ids: Vec::new(),
        mission_mcp_tools,
        split_pane_ids: Vec::new(),
        budget_limit_usd: Some(budget_limit_usd),
        idle_timeout_minutes: Some(idle_timeout_minutes),
        cost_usd: Some(0.0),
        structured_evidence: None,
        usage: None,
        pr_number: None,
        pr_url: None,
        pr_merged: None,
        expected_launch: None,
        model_verified_at: None,
        model_mismatch: None,
        remote_proof_label: None,
        created_by: context.user.email.clone(),
        created_at: ts,
        updated_at: ts,
    };
    let mut header = format!(
        "[Herdr Fabric] Session {native_pane_id} · CLI={}{} · stack=0 skills / 0 MCP / 0 plugins",
        profile.name,
        machine_label
            .as_ref()
            .map(|label| format!(" @ {label}"))
            .unwrap_or_default()
    );
    if header.is_empty() {
        header.push(' ');
    }
    let mut first_lines: Vec<(String, String)> = vec![("system".to_string(), header)];
    if let Some(prompt) = initial_prompt_text.as_deref() {
        first_lines.push(("prompt".to_string(), prompt.to_string()));
    }
    first_lines.push((
        if spawn_ok { "stdout" } else { "system" }.to_string(),
        output_text.clone(),
    ));
    append_lines(&mut row, first_lines, ts);
    if let Err(error) = insert_session(&state, &row).await {
        return ApiError::internal(error).into_response();
    }
    audit_herdr(
        &state,
        &context,
        "herdr:session_spawn",
        "herdr_session",
        &session_id,
        if spawn_ok { "success" } else { "error" },
        format!(
            "Created Herdr session {native_pane_id} ({}, mode=live_herdr_cli, state={}, skills=0, mcps=0)",
            profile.name, session_state
        ),
    )
    .await;
    (
        StatusCode::CREATED,
        Json(HerdrSpawnResponse {
            session: HerdrSessionRecord::from(&row),
        }),
    )
        .into_response()
}

#[utoipa::path(
    post,
    path = "/api/v1/autonomous/herdr/sessions/{id}/send",
    tag = "runs",
    params(("id" = String, Path, description = "Herdr session id")),
    request_body(content = serde_json::Value, description = "Fields: `reviewCommentId`, `prompt`."),
    responses(
        (status = 200, description = "Prompt dispatched (dispatch.ok carries the outcome)", body = HerdrSendResponse),
        (status = 400, description = "Prompt text is required", body = crate::api::auth::NodeErrorBody),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions, project access denied or host workspace closed", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "Session or review comment not found", body = crate::api::auth::NodeErrorBody),
        (status = 409, description = "Session closed or feedback already delivered elsewhere", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn send_session_prompt(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
    body: Option<Json<Value>>,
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
    let body = body_or_empty(body);
    let mut row = match load_guarded_session(&state, &context, &id, false).await {
        Ok(row) => row,
        Err(response) => return response,
    };
    let org = context.organization.id;

    let comment_id = str_field(&body, "reviewCommentId", 64);
    let mut comment_delivery: Option<Value> = None;
    let mut comment_prompt: Option<String> = None;
    if !comment_id.is_empty() {
        let plan_uuid = row.plan_id;
        let plan = match plan_uuid {
            Some(uuid) => match load_plan_lite(&state, org, uuid).await {
                Ok(plan) => plan,
                Err(error) => return ApiError::internal(error).into_response(),
            },
            None => None,
        };
        let comment = plan.as_ref().and_then(|plan| {
            plan.review_comments
                .as_array()
                .and_then(|items| {
                    items.iter().find(|item| {
                        item.get("id").and_then(Value::as_str) == Some(comment_id.as_str())
                    })
                })
                .cloned()
        });
        let unavailable = match (&plan, &comment) {
            (Some(plan), Some(comment)) => {
                let revision_ok = comment
                    .get("planRevision")
                    .and_then(Value::as_str)
                    .is_some_and(|revision| {
                        revision
                            == plan
                                .created_at
                                .to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
                    });
                plan.project_id != row.project_id
                    || !revision_ok
                    || !can_access_project_id(&state, &context, plan.project_id).await
            }
            _ => true,
        };
        if unavailable {
            return node_error(
                StatusCode::NOT_FOUND,
                "Review comment is unavailable for this mission.",
            );
        }
        let comment = comment.expect("checked above");
        if let Some(delivery) = comment.get("delivery").filter(|value| !value.is_null()) {
            let delivered_session = delivery.get("sessionId").and_then(Value::as_str);
            if delivered_session != Some(row.id.as_str()) {
                return node_error(
                    StatusCode::CONFLICT,
                    "Feedback was already delivered to another session.",
                );
            }
            return Json(HerdrSendResponse {
                session: HerdrSessionRecord::from(&row),
                dispatch: HerdrDispatch {
                    ok: true,
                    not_installed: None,
                    detail: "Feedback already acknowledged.".to_string(),
                },
            })
            .into_response();
        }
        let target_label = comment
            .get("targetLabel")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let comment_body = comment
            .get("body")
            .and_then(Value::as_str)
            .unwrap_or_default();
        comment_prompt = Some(format!(
            "[Plan {} review: {}] {}",
            row.plan_id.map(|id| id.to_string()).unwrap_or_default(),
            target_label,
            comment_body
        ));
        comment_delivery = Some(json!({
            "sessionId": row.id,
            "paneId": row.pane_id,
            "acknowledgedAt": Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        }));
    }

    if row.state == "stopped" || row.worktree_closed_at.is_some() {
        return node_error(StatusCode::CONFLICT, "This mission session has closed.");
    }
    let prompt = comment_prompt.unwrap_or_else(|| str_field(&body, "prompt", 4000));
    if prompt.is_empty() {
        return node_error(StatusCode::BAD_REQUEST, "Prompt text is required");
    }

    let dispatch = if !valid_pane_id(&row.pane_id) {
        HerdrDispatch {
            ok: false,
            not_installed: None,
            detail: "Invalid paneId".to_string(),
        }
    } else {
        let safe_prompt: String = prompt.chars().take(4000).collect();
        let safe_prompt = if safe_prompt.starts_with('-') {
            format!(" {safe_prompt}")
        } else {
            safe_prompt
        };
        let client = herdr_client(Duration::from_secs(12));
        match client.agent_prompt(&row.pane_id, &safe_prompt).await {
            Ok(()) => HerdrDispatch {
                ok: true,
                not_installed: None,
                detail: format!("Dispatched prompt to Herdr pane {}", row.pane_id),
            },
            Err(error) => HerdrDispatch {
                ok: false,
                not_installed: None,
                detail: error.to_string(),
            },
        }
    };

    let ts = Utc::now();
    row.last_prompt = Some(sanitize_output(&prompt));
    row.last_activity_at = Some(ts);
    append_lines(
        &mut row,
        vec![
            ("prompt".to_string(), prompt.clone()),
            (
                if dispatch.ok { "stdout" } else { "system" }.to_string(),
                dispatch.detail.clone(),
            ),
        ],
        ts,
    );
    if dispatch.ok {
        row.state = "running".to_string();
        if let (Some(delivery), Some(plan_id)) = (comment_delivery.as_ref(), row.plan_id) {
            if let Ok(Some(plan)) = load_plan_lite(&state, org, plan_id).await {
                let mut comments = plan.review_comments.clone();
                if let Some(items) = comments.as_array_mut() {
                    // Replace the acknowledgedAt placeholder with this send's ts.
                    let mut delivery = delivery.clone();
                    if let Some(map) = delivery.as_object_mut() {
                        map.insert(
                            "acknowledgedAt".to_string(),
                            json!(ts.to_rfc3339_opts(chrono::SecondsFormat::Millis, true)),
                        );
                    }
                    for item in items.iter_mut() {
                        if item.get("id").and_then(Value::as_str) == Some(comment_id.as_str()) {
                            if let Some(map) = item.as_object_mut() {
                                map.insert("delivery".to_string(), delivery.clone());
                            }
                        }
                    }
                }
                let _ = sqlx::query(
                    "UPDATE brain_plans SET review_comments = $2, updated_at = now() \
                     WHERE organization_id = $1 AND id = $3",
                )
                .bind(org)
                .bind(&comments)
                .bind(plan_id)
                .execute(&state.db)
                .await;
            }
        }
    }
    row.updated_at = ts;
    if let Err(error) = persist_session(&state, &row).await {
        return ApiError::internal(error).into_response();
    }
    Json(HerdrSendResponse {
        session: HerdrSessionRecord::from(&row),
        dispatch,
    })
    .into_response()
}

#[utoipa::path(
    post,
    path = "/api/v1/autonomous/herdr/sessions/{id}/keys",
    tag = "runs",
    params(("id" = String, Path, description = "Herdr session id")),
    request_body(content = serde_json::Value, description = "Fields: `key`."),
    responses(
        (status = 200, description = "Key sent", body = HerdrKeysResponse),
        (status = 400, description = "Unsupported key", body = crate::api::auth::NodeErrorBody),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions, project access denied or host workspace closed", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "Session not found", body = crate::api::auth::NodeErrorBody),
        (status = 409, description = "Key could not be sent", body = HerdrKeysResponse)
    )
)]
pub async fn send_session_keys(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
    body: Option<Json<Value>>,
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
    let body = body_or_empty(body);
    let mut row = match load_guarded_session(&state, &context, &id, true).await {
        Ok(row) => row,
        Err(response) => return response,
    };
    let key = str_field(&body, "key", 16);
    if !ALLOWED_CONTROL_KEYS.contains(&key.as_str()) {
        return node_error(
            StatusCode::BAD_REQUEST,
            format!(
                "Unsupported key \"{key}\". Allowed keys: {}",
                ALLOWED_CONTROL_KEYS.join(", ")
            ),
        );
    }
    let (ok, detail) = if !valid_pane_id(&row.pane_id) {
        (false, "Invalid paneId".to_string())
    } else {
        let client = herdr_client(Duration::from_secs(5));
        match client.pane_send_keys(&row.pane_id, &key).await {
            Ok(()) => (
                true,
                format!("Sent key \"{key}\" to Herdr pane {}", row.pane_id),
            ),
            Err(error) => (false, error.to_string()),
        }
    };
    let ts = Utc::now();
    row.last_activity_at = Some(ts);
    row.updated_at = ts;
    append_lines(
        &mut row,
        vec![(
            "system".to_string(),
            format!("[Control Key] Sent \"{key}\" -> {detail}"),
        )],
        ts,
    );
    if let Err(error) = persist_session(&state, &row).await {
        return ApiError::internal(error).into_response();
    }
    audit_herdr(
        &state,
        &context,
        "herdr:send_keys",
        "herdr_session",
        &row.id.clone(),
        if ok { "success" } else { "error" },
        format!(
            "Sent control key \"{key}\" to pane {}: {detail}",
            row.pane_id
        ),
    )
    .await;
    let status = if ok {
        StatusCode::OK
    } else {
        StatusCode::CONFLICT
    };
    (
        status,
        Json(HerdrKeysResponse {
            ok,
            session: HerdrSessionRecord::from(&row),
            detail,
        }),
    )
        .into_response()
}

#[utoipa::path(
    post,
    path = "/api/v1/autonomous/herdr/sessions/{id}/split",
    tag = "runs",
    params(("id" = String, Path, description = "Herdr session id")),
    request_body(content = serde_json::Value, description = "Fields: `direction`."),
    responses(
        (status = 200, description = "Pane split", body = HerdrSplitResponse),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions, project access denied or host workspace closed", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "Session not found", body = crate::api::auth::NodeErrorBody),
        (status = 409, description = "Pane could not be split", body = HerdrSplitResponse)
    )
)]
pub async fn split_session(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
    body: Option<Json<Value>>,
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
    let body = body_or_empty(body);
    let mut row = match load_guarded_session(&state, &context, &id, true).await {
        Ok(row) => row,
        Err(response) => return response,
    };
    let direction = if body.get("direction").and_then(Value::as_str) == Some("down") {
        "down"
    } else {
        "right"
    };
    let (ok, new_pane_id, detail) = if !valid_pane_id(&row.pane_id) {
        (false, None, "Invalid paneId".to_string())
    } else {
        let client = herdr_client(Duration::from_secs(8));
        match client.pane_split(&row.pane_id, direction).await {
            Ok(result) => {
                let new_pane_id = result.new_pane_id.filter(|pane_id| valid_pane_id(pane_id));
                let detail = match new_pane_id.as_deref() {
                    Some(new_id) => format!("Split pane {} -> created {new_id}", row.pane_id),
                    None => format!("Split pane {} ({direction})", row.pane_id),
                };
                (true, new_pane_id, detail)
            }
            Err(error) => (false, None, error.to_string()),
        }
    };
    let ts = Utc::now();
    if ok {
        if let Some(new_id) = new_pane_id.clone() {
            row.split_pane_ids.push(new_id);
        }
    }
    row.updated_at = ts;
    append_lines(
        &mut row,
        vec![("system".to_string(), format!("[Pane Split] {detail}"))],
        ts,
    );
    if let Err(error) = persist_session(&state, &row).await {
        return ApiError::internal(error).into_response();
    }
    audit_herdr(
        &state,
        &context,
        "herdr:pane_split",
        "herdr_session",
        &row.id.clone(),
        if ok { "success" } else { "error" },
        detail.clone(),
    )
    .await;
    let status = if ok {
        StatusCode::OK
    } else {
        StatusCode::CONFLICT
    };
    (
        status,
        Json(HerdrSplitResponse {
            ok,
            new_pane_id: new_pane_id.filter(|_| ok),
            session: HerdrSessionRecord::from(&row),
            detail,
        }),
    )
        .into_response()
}

#[utoipa::path(
    post,
    path = "/api/v1/autonomous/herdr/sessions/{id}/mcp-approval",
    tag = "runs",
    params(("id" = String, Path, description = "Herdr session id")),
    request_body(content = serde_json::Value, description = "Fields: `tool`, `decision`."),
    responses(
        (status = 200, description = "Approval answered", body = HerdrMcpApprovalResponse),
        (status = 400, description = "Invalid mission tool approval", body = crate::api::auth::NodeErrorBody),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions, project access denied or host workspace closed", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "Session not found", body = crate::api::auth::NodeErrorBody),
        (status = 409, description = "Approval prompt changed", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn mcp_approval(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
    body: Option<Json<Value>>,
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
    let body = body_or_empty(body);
    let row = match load_guarded_session(&state, &context, &id, true).await {
        Ok(row) => row,
        Err(response) => return response,
    };
    let tool = body.get("tool").and_then(Value::as_str);
    let decision = body.get("decision").and_then(Value::as_str);
    let tool_allowed = tool.is_some_and(|tool| {
        row.mission_mcp_tools
            .as_ref()
            .is_some_and(|tools| tools.iter().any(|candidate| candidate == tool))
    });
    if row.state == "stopped"
        || tool.is_none()
        || !tool_allowed
        || !matches!(decision, Some("allow") | Some("deny"))
    {
        return node_error(StatusCode::BAD_REQUEST, "Invalid mission tool approval.");
    }
    let tool = tool.expect("checked above");
    let decision = decision.expect("checked above");
    let answered = if !valid_pane_id(&row.pane_id) || !valid_mcp_tool_name(tool) {
        false
    } else {
        let client = herdr_client(Duration::from_secs(5));
        match client.pane_read_visible(&row.pane_id).await {
            Ok(screen) if mcp_prompt_present(&screen.text, tool) => {
                let key = if decision == "allow" { "enter" } else { "esc" };
                client.pane_send_keys(&row.pane_id, key).await.is_ok()
            }
            _ => false,
        }
    };
    if !answered {
        return node_error(
            StatusCode::CONFLICT,
            "The approval prompt changed. Capture the terminal again.",
        );
    }
    audit_herdr(
        &state,
        &context,
        "herdr:mcp_approval",
        "herdr_session",
        &row.id,
        "success",
        format!("{decision} once for vdo_mission.{tool}"),
    )
    .await;
    Json(HerdrMcpApprovalResponse { ok: true }).into_response()
}

async fn capture_inner(state: &AppState, headers: &HeaderMap, id: &str) -> Response {
    let context = match auth_or_node_error(state, headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = crate::repositories::host_gate() {
        return response;
    }
    let mut row = match load_guarded_session(state, &context, id, false).await {
        Ok(row) => row,
        Err(response) => return response,
    };
    let (capture_ok, lines, state_hint, error_text) = if !valid_pane_id(&row.pane_id) {
        (false, Vec::new(), None, Some("Invalid paneId".to_string()))
    } else {
        let client = herdr_client(Duration::from_secs(8));
        match client.pane_read(&row.pane_id, Some(200)).await {
            Ok(result) => {
                let mut captured: Vec<String> = result
                    .text
                    .split('\n')
                    .map(|line| line.strip_suffix('\r').unwrap_or(line).to_string())
                    .filter(|line| !line.is_empty())
                    .collect();
                if captured.len() > 200 {
                    captured = captured.split_off(captured.len() - 200);
                }
                let hint = client
                    .pane_get(&row.pane_id)
                    .await
                    .ok()
                    .and_then(|pane| pane.agent_status().and_then(map_native_agent_status));
                (true, captured, hint, None)
            }
            Err(error) => (false, Vec::new(), None, Some(error.to_string())),
        }
    };
    let ts = Utc::now();
    if capture_ok {
        let new_lines: Vec<(String, String)> = lines
            .iter()
            .cloned()
            .map(|text| ("stdout".to_string(), text))
            .collect();
        append_lines(&mut row, new_lines, ts);
        if let Some(hint) = state_hint {
            row.state = hint.to_string();
        }
        if let Some(telemetry) = extract_telemetry(&lines) {
            let estimated = telemetry.estimated_cost_usd;
            row.usage = serde_json::to_value(&telemetry).ok();
            row.cost_usd = Some(row.cost_usd.unwrap_or(0.0).max(estimated));
        }
        row.last_activity_at = Some(ts);
    } else if let Some(error_text) = error_text.as_deref() {
        append_lines(
            &mut row,
            vec![("system".to_string(), error_text.to_string())],
            ts,
        );
    }
    row.updated_at = ts;
    if let Err(error) = persist_session(state, &row).await {
        return ApiError::internal(error).into_response();
    }
    let mut session = HerdrSessionRecord::from(&row);
    if session.terminal_buffer.len() > 250 {
        session.terminal_buffer = session
            .terminal_buffer
            .split_off(session.terminal_buffer.len() - 250);
    }
    Json(HerdrCaptureResponse {
        session,
        capture_ok,
        not_installed: false,
    })
    .into_response()
}

#[utoipa::path(
    get,
    path = "/api/v1/autonomous/herdr/sessions/{id}/capture",
    tag = "runs",
    params(("id" = String, Path, description = "Herdr session id")),
    responses(
        (status = 200, description = "Pane captured", body = HerdrCaptureResponse),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Project access denied or host workspace closed", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "Session not found", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn capture_session(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
) -> Response {
    capture_inner(&state, &headers, &id).await
}

#[utoipa::path(
    post,
    path = "/api/v1/autonomous/herdr/sessions/{id}/capture",
    tag = "runs",
    params(("id" = String, Path, description = "Herdr session id")),
    request_body(content = serde_json::Value, description = "No fields: an empty object."),
    responses(
        (status = 200, description = "Pane captured", body = HerdrCaptureResponse),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Project access denied or host workspace closed", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "Session not found", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn capture_session_post(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
    _body: Option<Json<Value>>,
) -> Response {
    capture_inner(&state, &headers, &id).await
}

#[utoipa::path(
    post,
    path = "/api/v1/autonomous/herdr/sessions/{id}/collect-evidence",
    tag = "runs",
    params(("id" = String, Path, description = "Herdr session id")),
    request_body(content = serde_json::Value, description = "Fields: `planId`."),
    responses(
        (status = 200, description = "Evidence collected", body = HerdrCollectEvidenceResponse),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions, project access denied or host workspace closed", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "Session not found", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn collect_evidence(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
    body: Option<Json<Value>>,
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
    let body = body_or_empty(body);
    let mut row = match load_guarded_session(&state, &context, &id, false).await {
        Ok(row) => row,
        Err(response) => return response,
    };
    let org = context.organization.id;
    let buffer = buffer_lines(&row);
    let mut evidence = extract_evidence(&buffer);
    let mut git_inspect: Option<GitInspect> = None;
    if let Some(base) = row
        .base_commit_sha
        .as_deref()
        .filter(|base| !base.is_empty())
    {
        match inspect_mission_diff(Path::new(&row.working_directory), base).await {
            Ok(inspect) => {
                let base_short: String = base.chars().take(12).collect();
                let head_short: String = inspect.current_commit_sha.chars().take(12).collect();
                evidence
                    .summary
                    .push_str(&format!(" · Git base {base_short} → HEAD {head_short}"));
                evidence.git = Some(HerdrGitEvidence {
                    current_commit_sha: inspect.current_commit_sha.clone(),
                    tracked_diff: inspect.tracked_diff.clone(),
                    status: inspect.status.clone(),
                    untracked_files: None,
                    branch_name: None,
                    diff_check_exit_code: inspect.diff_check_exit_code.clone(),
                });
                git_inspect = Some(inspect);
            }
            Err(_) => evidence.summary.push_str(" · Git evidence unavailable"),
        }
    }

    let target_plan_text =
        opt_str_field(&body, "planId", 80).or_else(|| row.plan_id.map(|id| id.to_string()));
    if let (Some(target), Some(inspect)) = (target_plan_text.as_deref(), git_inspect.as_ref()) {
        if let Ok(plan_uuid) = target.parse::<Uuid>() {
            if let Ok(Some(mut plan)) = load_plan_lite(&state, org, plan_uuid).await {
                let plan_matches = plan.project_id == row.project_id
                    && (row.plan_id.is_none() || plan.id == row.plan_id.unwrap_or(plan.id))
                    && can_access_project_id(&state, &context, plan.project_id).await;
                if plan_matches {
                    let evidence_id = format!("ev-{}", &Uuid::new_v4().simple().to_string()[..6]);
                    let summary = [
                        format!(
                            "Base {} → HEAD {}",
                            row.base_commit_sha.as_deref().unwrap_or_default(),
                            inspect.current_commit_sha
                        ),
                        inspect.tracked_diff.clone(),
                        inspect.status.clone(),
                    ]
                    .into_iter()
                    .filter(|part| !part.is_empty())
                    .collect::<Vec<_>>()
                    .join(" · ");
                    let entry = json!({
                        "id": evidence_id,
                        "kind": "audit_log",
                        "title": format!("Observed Git state ({} / {})", row.cli_name, row.pane_id),
                        "summary": sanitize_output(&summary),
                        "verifiedBy": context.user.email,
                        "verifiedAt": Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
                    });
                    let mut evidence_items = plan.evidence.clone();
                    if let Some(items) = evidence_items.as_array_mut() {
                        items.push(entry);
                    } else {
                        evidence_items = json!([entry]);
                    }
                    let _ = sqlx::query(
                        "UPDATE brain_plans SET evidence = $2, updated_at = now() \
                         WHERE organization_id = $1 AND id = $3",
                    )
                    .bind(org)
                    .bind(&evidence_items)
                    .bind(plan.id)
                    .execute(&state.db)
                    .await;
                    evidence.attached_to_plan_id = Some(plan.id.to_string());
                    evidence.attached_evidence_id = Some(evidence_id);
                    plan.evidence = evidence_items;
                }
            }
        }
    }

    if let (Some(brain_id), Some(_inspect)) = (row.brain_session_id, git_inspect.as_ref()) {
        let conversation: Option<(Value, Option<Uuid>)> =
            sqlx::query_as::<_, (Value, Option<Uuid>)>(
                "SELECT messages, project_id FROM brain_sessions \
             WHERE organization_id = $1 AND id = $2",
            )
            .bind(org)
            .bind(brain_id)
            .fetch_optional(&state.db)
            .await
            .ok()
            .flatten();
        if let Some((mut messages, conversation_project)) = conversation {
            if conversation_project == row.project_id {
                let recorded_at = Utc::now();
                let message = json!({
                    "id": format!("msg-{}", Uuid::new_v4()),
                    "role": "brain",
                    "authorName": "Herdr evidence",
                    "createdAt": recorded_at.to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
                    "planId": evidence.attached_to_plan_id,
                    "content": sanitize_output(&format!(
                        "Observed mission evidence from {} ({}).\n{}",
                        row.cli_name, row.pane_id, evidence.summary
                    )),
                });
                let items = messages.as_array_mut();
                match items {
                    Some(items) => items.push(message),
                    None => messages = json!([message]),
                }
                let _ = sqlx::query(
                    "UPDATE brain_sessions SET messages = $2, updated_at = now() \
                     WHERE organization_id = $1 AND id = $3",
                )
                .bind(org)
                .bind(&messages)
                .bind(brain_id)
                .execute(&state.db)
                .await;
            }
        }
    }

    let ts = Utc::now();
    row.structured_evidence = serde_json::to_value(&evidence).ok();
    row.updated_at = ts;
    if let Err(error) = persist_session(&state, &row).await {
        return ApiError::internal(error).into_response();
    }
    let mut details = evidence.summary.clone();
    if let Some(plan_id) = evidence.attached_to_plan_id.as_deref() {
        details.push_str(&format!(" (attached to plan {plan_id})"));
    }
    audit_herdr(
        &state,
        &context,
        "herdr:collect_evidence",
        "herdr_session",
        &row.id.clone(),
        "success",
        details,
    )
    .await;
    Json(HerdrCollectEvidenceResponse {
        session: HerdrSessionRecord::from(&row),
        evidence,
    })
    .into_response()
}

#[utoipa::path(
    get,
    path = "/api/v1/autonomous/herdr/sessions/{id}/diff",
    tag = "runs",
    params(("id" = String, Path, description = "Herdr session id")),
    responses(
        (status = 200, description = "Mission worktree diff", body = HerdrDiffResponse),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Project access denied or host workspace closed", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "Session not found", body = crate::api::auth::NodeErrorBody),
        (status = 409, description = "Worktree directory unavailable", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn session_diff(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = crate::repositories::host_gate() {
        return response;
    }
    let row = match load_guarded_session(&state, &context, &id, true).await {
        Ok(row) => row,
        Err(response) => return response,
    };
    let workdir = Path::new(&row.working_directory);
    if !workdir.exists() {
        return node_error(
            StatusCode::CONFLICT,
            "Mission worktree directory is no longer available on disk.",
        );
    }
    let current = git_trimmed(workdir, &["rev-parse", "HEAD"], 10)
        .await
        .ok()
        .filter(|sha| !sha.is_empty());
    let reference = row.base_commit_sha.as_deref().unwrap_or("HEAD");
    let status_out = git_output(
        workdir,
        &["status", "--porcelain=v1", "--untracked-files=normal"],
        10,
    )
    .await
    .unwrap_or_default();
    let numstat_out = git_output(
        workdir,
        &["--no-pager", "diff", "--numstat", reference, "--"],
        10,
    )
    .await
    .unwrap_or_default();
    let diff_out = git_output(
        workdir,
        &[
            "--no-pager",
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            reference,
            "--",
        ],
        10,
    )
    .await
    .unwrap_or_default();
    let files = diff_files(&status_out, &numstat_out);
    let diff_text: String = sanitize_output(&diff_out).chars().take(60_000).collect();
    let clean = files.is_empty()
        && (row.base_commit_sha.is_none() || current.as_deref() == row.base_commit_sha.as_deref());
    Json(HerdrDiffResponse {
        diff: HerdrDiffSummary {
            session_id: Some(row.id.clone()),
            branch_name: row.branch_name.clone(),
            base_commit_sha: row.base_commit_sha.clone(),
            current_commit_sha: current,
            clean,
            files,
            diff_text,
        },
    })
    .into_response()
}

#[utoipa::path(
    post,
    path = "/api/v1/autonomous/herdr/sessions/{id}/commit",
    tag = "runs",
    params(("id" = String, Path, description = "Herdr session id")),
    request_body(content = serde_json::Value, description = "Fields: `message`."),
    responses(
        (status = 200, description = "Worktree committed", body = HerdrCommitResponse),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions, project access denied or host workspace closed", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "Session not found", body = crate::api::auth::NodeErrorBody),
        (status = 409, description = "Nothing to commit or commit failed", body = HerdrCommitResponse)
    )
)]
pub async fn commit_session(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
    body: Option<Json<Value>>,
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
    let body = body_or_empty(body);
    let mut row = match load_guarded_session(&state, &context, &id, true).await {
        Ok(row) => row,
        Err(response) => return response,
    };
    let given_message = str_field(&body, "message", 300);
    let message = if given_message.is_empty() {
        format!("feat(mission): {}", row.title)
    } else {
        given_message
    };
    let safe_message: String = message.trim().replace('\0', "").chars().take(300).collect();
    let workdir = PathBuf::from(&row.working_directory);
    let (ok, commit_sha, detail) = if safe_message.len() < 3 {
        (
            false,
            None,
            "Commit message must be at least 3 characters.".to_string(),
        )
    } else {
        match commit_worktree(&workdir, &safe_message, &state, &context).await {
            Ok(sha) => {
                let short: String = sha.chars().take(8).collect();
                (
                    true,
                    Some(sha),
                    format!("Committed mission changes at {short}."),
                )
            }
            Err(detail) => (false, None, detail),
        }
    };
    let ts = Utc::now();
    append_lines(
        &mut row,
        vec![("system".to_string(), format!("[Git Delivery] {detail}"))],
        ts,
    );
    row.updated_at = ts;
    if let Err(error) = persist_session(&state, &row).await {
        return ApiError::internal(error).into_response();
    }
    audit_herdr(
        &state,
        &context,
        "herdr:worktree_commit",
        "herdr_session",
        &row.id.clone(),
        if ok { "success" } else { "error" },
        detail.clone(),
    )
    .await;
    let status = if ok {
        StatusCode::OK
    } else {
        StatusCode::CONFLICT
    };
    (
        status,
        Json(HerdrCommitResponse {
            ok,
            commit_sha,
            detail,
            session: HerdrSessionRecord::from(&row),
        }),
    )
        .into_response()
}

async fn commit_worktree(
    workdir: &Path,
    message: &str,
    state: &AppState,
    context: &AuthContext,
) -> Result<String, String> {
    git_output(workdir, &["add", "-A"], 20)
        .await
        .map_err(|error| git_err_text(&error))?;
    let staged = git_output(workdir, &["diff", "--cached", "--name-only"], 20)
        .await
        .map_err(|error| git_err_text(&error))?;
    if staged.trim().is_empty() {
        return Err("No modified or untracked files to commit in mission worktree.".to_string());
    }
    let author_name: String = user_display_name(state, context)
        .await
        .chars()
        .take(80)
        .collect();
    let author_email: String = context.user.email.chars().take(120).collect();
    git_output(
        workdir,
        &[
            "-c",
            &format!("user.name={author_name}"),
            "-c",
            &format!("user.email={author_email}"),
            "commit",
            "-m",
            message,
        ],
        20,
    )
    .await
    .map_err(|error| git_err_text(&error))?;
    git_trimmed(workdir, &["rev-parse", "HEAD"], 10).await
}

async fn preview_mission_apply(
    workdir: &Path,
    branch_name: &str,
    base_branch: &str,
) -> Result<HerdrApplyPreview, String> {
    if !valid_branch_name(branch_name) || !valid_branch_name(base_branch) {
        return Err("Invalid branch name.".to_string());
    }
    let reference = format!("{base_branch}...{branch_name}");
    let out = git_output(
        workdir,
        &[
            "--no-pager",
            "diff",
            "--name-status",
            "--no-renames",
            &reference,
            "--",
        ],
        20,
    )
    .await
    .map_err(|error| git_err_text(&error))?;
    Ok(preview_apply(parse_name_status(&out)))
}

#[utoipa::path(
    post,
    path = "/api/v1/autonomous/herdr/sessions/{id}/apply-preview",
    tag = "runs",
    params(("id" = String, Path, description = "Herdr session id")),
    request_body(content = serde_json::Value, description = "No fields: an empty object."),
    responses(
        (status = 200, description = "Apply preview", body = HerdrApplyPreviewResponse),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions, project access denied or host workspace closed", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "Session not found", body = crate::api::auth::NodeErrorBody),
        (status = 409, description = "No tracked branch or comparison failed", body = serde_json::Value)
    )
)]
pub async fn apply_preview(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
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
    let row = match load_guarded_session(&state, &context, &id, true).await {
        Ok(row) => row,
        Err(response) => return response,
    };
    let (Some(branch), Some(base)) = (
        row.branch_name.as_deref().filter(|text| !text.is_empty()),
        row.base_branch.as_deref().filter(|text| !text.is_empty()),
    ) else {
        return node_error(
            StatusCode::CONFLICT,
            "Session does not have a tracked mission branch to compare.",
        );
    };
    match preview_mission_apply(Path::new(&row.working_directory), branch, base).await {
        Ok(preview) => Json(HerdrApplyPreviewResponse { ok: true, preview }).into_response(),
        Err(detail) => (
            StatusCode::CONFLICT,
            Json(json!({ "ok": false, "error": detail })),
        )
            .into_response(),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/autonomous/herdr/sessions/{id}/apply",
    tag = "runs",
    params(("id" = String, Path, description = "Herdr session id")),
    request_body(content = serde_json::Value, description = "Fields: `confirmChanges`."),
    responses(
        (status = 200, description = "Branch applied", body = HerdrApplyResponse),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions, project access denied or host workspace closed", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "Session not found", body = crate::api::auth::NodeErrorBody),
        (status = 409, description = "Confirmation needed or merge failed", body = serde_json::Value)
    )
)]
pub async fn apply_session(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
    body: Option<Json<Value>>,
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
    let body = body_or_empty(body);
    let mut row = match load_guarded_session(&state, &context, &id, true).await {
        Ok(row) => row,
        Err(response) => return response,
    };
    let (Some(branch), Some(base)) = (
        row.branch_name.as_deref().filter(|text| !text.is_empty()),
        row.base_branch.as_deref().filter(|text| !text.is_empty()),
    ) else {
        return node_error(
            StatusCode::CONFLICT,
            "Session does not have a tracked mission branch to merge.",
        );
    };
    let branch = branch.to_string();
    let base = base.to_string();
    let workdir = PathBuf::from(&row.working_directory);
    let preview = match preview_mission_apply(&workdir, &branch, &base).await {
        Ok(preview) => preview,
        Err(detail) => {
            return (
                StatusCode::CONFLICT,
                Json(json!({ "ok": false, "error": detail })),
            )
                .into_response()
        }
    };
    let confirmed = body.get("confirmChanges").and_then(Value::as_str);
    if let Err(reason) = confirm_apply(&preview, confirmed) {
        return (
            StatusCode::CONFLICT,
            Json(json!({
                "ok": false,
                "needsConfirmation": true,
                "error": reason,
                "preview": preview,
            })),
        )
            .into_response();
    }
    let (ok, commit_sha, detail) = match apply_mission_branch(&workdir, &branch, &base).await {
        Ok(sha) => {
            let short: String = sha.chars().take(8).collect();
            (
                true,
                Some(sha),
                format!("Merged \"{branch}\" into \"{base}\" ({short})."),
            )
        }
        Err(detail) => (false, None, detail),
    };
    let ts = Utc::now();
    append_lines(
        &mut row,
        vec![("system".to_string(), format!("[Git Apply] {detail}"))],
        ts,
    );
    row.updated_at = ts;
    if let Err(error) = persist_session(&state, &row).await {
        return ApiError::internal(error).into_response();
    }
    audit_herdr(
        &state,
        &context,
        "herdr:worktree_apply",
        "herdr_session",
        &row.id.clone(),
        if ok { "success" } else { "error" },
        detail.clone(),
    )
    .await;
    let status = if ok {
        StatusCode::OK
    } else {
        StatusCode::CONFLICT
    };
    (
        status,
        Json(HerdrApplyResponse {
            ok,
            commit_sha,
            detail,
            session: HerdrSessionRecord::from(&row),
        }),
    )
        .into_response()
}

/// Merge the mission branch into its base in the main checkout. Unlike Node,
/// a failed merge is aborted so the checkout is never left mid-merge (the
/// workspace merge surface's hardening, applied here too).
async fn apply_mission_branch(
    workdir: &Path,
    branch_name: &str,
    base_branch: &str,
) -> Result<String, String> {
    if !valid_branch_name(branch_name) || !valid_branch_name(base_branch) {
        return Err("Invalid branch name.".to_string());
    }
    let repo_root = repo_root_of(workdir)
        .await
        .unwrap_or_else(|| workdir.to_path_buf());
    let current = git_trimmed(&repo_root, &["rev-parse", "--abbrev-ref", "HEAD"], 10).await?;
    if current != base_branch {
        git_output(&repo_root, &["checkout", base_branch], 20)
            .await
            .map_err(|error| git_err_text(&error))?;
    }
    let merge_message = format!("Merge mission branch {branch_name}");
    match git_merge_no_ff(&repo_root, branch_name, &merge_message, 20).await {
        Ok(_) => git_trimmed(&repo_root, &["rev-parse", "HEAD"], 10).await,
        Err(error) => {
            let _ = git_output(&repo_root, &["merge", "--abort"], 10).await;
            let detail = git_err_text(&error);
            Err(if detail.is_empty() {
                "Merge failed — resolve conflicts manually in the worktree.".to_string()
            } else {
                detail
            })
        }
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/autonomous/herdr/sessions/{id}/open-pr",
    tag = "runs",
    params(("id" = String, Path, description = "Herdr session id")),
    request_body(content = serde_json::Value, description = "Fields: `title`, `body`."),
    responses(
        (status = 200, description = "Pull request opened", body = HerdrOpenPrResponse),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions, project access denied or host workspace closed", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "Session not found", body = crate::api::auth::NodeErrorBody),
        (status = 409, description = "Push or PR creation failed", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn open_pr(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
    body: Option<Json<Value>>,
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
    let body = body_or_empty(body);
    let mut row = match load_guarded_session(&state, &context, &id, true).await {
        Ok(row) => row,
        Err(response) => return response,
    };
    let (Some(branch), Some(repository_full_name)) = (
        row.branch_name.as_deref().filter(|text| !text.is_empty()),
        row.repository_full_name
            .as_deref()
            .filter(|text| !text.is_empty()),
    ) else {
        return node_error(
            StatusCode::CONFLICT,
            "A linked GitHub repository and mission branch are required to open a PR.",
        );
    };
    let _ = repository_full_name;
    let branch = branch.to_string();
    let workdir = PathBuf::from(&row.working_directory);
    if !valid_branch_name(&branch) {
        return node_error(StatusCode::CONFLICT, "Invalid branch name.");
    }
    if let Err(error) = git_output(&workdir, &["push", "-u", "origin", &branch], 30).await {
        return node_error(StatusCode::CONFLICT, git_err_text(&error));
    }
    if !super::binary_installed("gh") {
        return node_error(StatusCode::CONFLICT, "Failed to open GitHub PR.");
    }
    let pr_title = {
        let given = str_field(&body, "title", 180);
        if given.is_empty() {
            row.title.clone()
        } else {
            given
        }
    };
    let evidence_summary = row
        .structured_evidence
        .as_ref()
        .and_then(|value| value.get("summary"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    let pr_body = {
        let given = str_field(&body, "body", 4000);
        if given.is_empty() {
            format!(
                "Automated mission PR generated from Herdr session `{}` ({}).\n\n{}",
                row.pane_id, row.cli_name, evidence_summary
            )
        } else {
            given
        }
    };
    let base = row
        .base_branch
        .clone()
        .unwrap_or_else(|| "main".to_string());
    let pr_url = match gh_create_pr(&workdir, &pr_title, &pr_body, &branch, &base).await {
        Ok(url) => url,
        Err(detail) => return node_error(StatusCode::CONFLICT, detail),
    };
    let pr_number = pr_url
        .rsplit("/pull/")
        .next()
        .and_then(|tail| {
            let digits: String = tail.chars().take_while(|ch| ch.is_ascii_digit()).collect();
            digits.parse::<i32>().ok()
        })
        .filter(|_| pr_url.contains("/pull/"));
    let ts = Utc::now();
    row.pr_url = Some(pr_url.clone());
    row.pr_number = pr_number;
    row.updated_at = ts;
    append_lines(
        &mut row,
        vec![("system".to_string(), format!("[GitHub PR] Opened {pr_url}"))],
        ts,
    );
    if let Err(error) = persist_session(&state, &row).await {
        return ApiError::internal(error).into_response();
    }
    audit_herdr(
        &state,
        &context,
        "herdr:open_pr",
        "herdr_session",
        &row.id.clone(),
        "success",
        format!("Opened GitHub PR {pr_url} for branch {branch}"),
    )
    .await;
    Json(HerdrOpenPrResponse {
        ok: true,
        pr_url,
        number: pr_number,
        session: HerdrSessionRecord::from(&row),
    })
    .into_response()
}

/// `gh pr create` under the workspace sanitized environment, carrying the
/// configured GitHub token as `GH_TOKEN` when one is set.
async fn gh_create_pr(
    workdir: &Path,
    title: &str,
    body_text: &str,
    head: &str,
    base: &str,
) -> Result<String, String> {
    let mut command = tokio::process::Command::new("gh");
    command
        .args([
            "pr", "create", "--title", title, "--body", body_text, "--head", head, "--base", base,
        ])
        .current_dir(workdir)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    sanitized_env(&mut command);
    if let Some(token) = crate::repositories::github_token() {
        command.env("GH_TOKEN", token);
    }
    let output = match tokio::time::timeout(Duration::from_secs(30), command.output()).await {
        Ok(Ok(output)) => output,
        Ok(Err(_)) | Err(_) => return Err("Failed to open GitHub PR.".to_string()),
    };
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    if output.status.success() {
        let trimmed_lines: Vec<&str> = stdout.lines().map(str::trim).collect();
        let url = trimmed_lines
            .iter()
            .rev()
            .find(|line| line.starts_with("http"))
            .or_else(|| trimmed_lines.iter().rev().find(|line| !line.is_empty()))
            .map(|line| (*line).to_string());
        return url.ok_or_else(|| "Failed to open GitHub PR.".to_string());
    }
    let detail = stderr
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(git_err_text)
        .filter(|line| !line.is_empty());
    Err(detail.unwrap_or_else(|| "Failed to open GitHub PR.".to_string()))
}

#[utoipa::path(
    post,
    path = "/api/v1/autonomous/herdr/sessions/{id}/stop",
    tag = "runs",
    params(("id" = String, Path, description = "Herdr session id")),
    request_body(content = serde_json::Value, description = "No fields: an empty object."),
    responses(
        (status = 200, description = "Session stopped", body = HerdrStopResponse),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions, project access denied or host workspace closed", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "Session not found", body = crate::api::auth::NodeErrorBody),
        (status = 409, description = "Pane could not be stopped", body = serde_json::Value)
    )
)]
pub async fn stop_session(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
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
    let mut row = match load_guarded_session(&state, &context, &id, false).await {
        Ok(row) => row,
        Err(response) => return response,
    };
    let (ok, detail) = if !valid_pane_id(&row.pane_id) {
        (false, "Invalid paneId".to_string())
    } else {
        let client = herdr_client(Duration::from_secs(6));
        match client.pane_close(&row.pane_id).await {
            Ok(()) => (true, format!("Stopped Herdr pane {}", row.pane_id)),
            Err(error) => (false, error.to_string()),
        }
    };
    let ts = Utc::now();
    if ok {
        row.state = "stopped".to_string();
        row.stopped_at = Some(ts);
    }
    row.updated_at = ts;
    append_lines(&mut row, vec![("system".to_string(), detail.clone())], ts);
    if let Err(error) = persist_session(&state, &row).await {
        return ApiError::internal(error).into_response();
    }
    audit_herdr(
        &state,
        &context,
        "herdr:session_stop",
        "herdr_session",
        &row.id.clone(),
        if ok { "success" } else { "error" },
        sanitize_output(&detail),
    )
    .await;
    if !ok {
        return (
            StatusCode::CONFLICT,
            Json(json!({
                "error": sanitize_output(&detail),
                "session": HerdrSessionRecord::from(&row),
            })),
        )
            .into_response();
    }
    Json(HerdrStopResponse {
        session: HerdrSessionRecord::from(&row),
    })
    .into_response()
}

#[utoipa::path(
    post,
    path = "/api/v1/autonomous/herdr/sessions/{id}/close-worktree",
    tag = "runs",
    params(("id" = String, Path, description = "Herdr session id")),
    request_body(content = serde_json::Value, description = "No fields: an empty object."),
    responses(
        (status = 200, description = "Worktree closed", body = HerdrStopResponse),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions, project access denied or host workspace closed", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "Session not found", body = crate::api::auth::NodeErrorBody),
        (status = 409, description = "Session not stopped or worktree not clean", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn close_worktree(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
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
    let mut row = match load_guarded_session(&state, &context, &id, true).await {
        Ok(row) => row,
        Err(response) => return response,
    };
    let base = row.base_commit_sha.clone().filter(|text| !text.is_empty());
    if row.state != "stopped" || base.is_none() || row.worktree_closed_at.is_some() {
        return node_error(
            StatusCode::CONFLICT,
            "Stop the session before closing its active worktree.",
        );
    }
    let base = base.expect("checked above");
    let workdir = PathBuf::from(&row.working_directory);
    // An agent's copy is reused by its next session: closing only ends this session's hold on it.
    if crate::agent_copy::is_agent_copy(&workdir) {
        let ts = Utc::now();
        row.worktree_closed_at = Some(ts);
        row.updated_at = ts;
        if let Err(error) = persist_session(&state, &row).await {
            return ApiError::internal(error).into_response();
        }
        return Json(HerdrStopResponse {
            session: HerdrSessionRecord::from(&row),
        })
        .into_response();
    }
    let Some(repo_root) = repo_root_of(&workdir).await else {
        return node_error(
            StatusCode::CONFLICT,
            "This directory is outside Kepler mission worktrees.",
        );
    };
    let Some(confined) = confined_worktree(&repo_root, &row.working_directory) else {
        return node_error(
            StatusCode::CONFLICT,
            "This directory is outside Kepler mission worktrees.",
        );
    };
    let inspect = match inspect_mission_diff(&workdir, &base).await {
        Ok(inspect) => inspect,
        Err(error) => return node_error(StatusCode::CONFLICT, sanitize_output(&error)),
    };
    if inspect.current_commit_sha != base || !inspect.status.trim().is_empty() {
        return node_error(
            StatusCode::CONFLICT,
            "The worktree has local files or commits. Keep it until they are reviewed.",
        );
    }
    if let Err(error) = remove_isolated_worktree(&repo_root, &confined.display().to_string()).await
    {
        return node_error(StatusCode::CONFLICT, sanitize_output(&error));
    }
    let ts = Utc::now();
    row.worktree_closed_at = Some(ts);
    row.updated_at = ts;
    if let Err(error) = persist_session(&state, &row).await {
        return ApiError::internal(error).into_response();
    }
    Json(HerdrStopResponse {
        session: HerdrSessionRecord::from(&row),
    })
    .into_response()
}

// ---------------------------------------------------------------------------
// Reconcile support (used by the A1 reconcile route): re-attach live panes
// and orphan-stop persisted sessions whose pane is gone. Adoption is not
// ported (see the module boundary note).
// ---------------------------------------------------------------------------

pub(crate) struct ReconcileOutcome {
    pub discovered_panes: usize,
    pub reattached_count: usize,
    pub stopped_orphan_count: usize,
    pub stopped_session_ids: Vec<String>,
    pub detail: String,
}

pub(crate) async fn reconcile_persisted_sessions(
    state: &AppState,
    organization_id: Uuid,
    machine_label: Option<&str>,
    live_pane_ids: &BTreeSet<String>,
    checked_at: DateTime<Utc>,
) -> anyhow::Result<ReconcileOutcome> {
    let client = herdr_client(Duration::from_secs(3));
    let mut reattached = 0usize;
    let mut stopped = 0usize;
    let mut stopped_ids: Vec<String> = Vec::new();
    for mut row in load_session_rows(state, organization_id).await? {
        let belongs = match machine_label {
            Some(label) => row.machine_label.as_deref() == Some(label),
            None => row.machine_label.is_none(),
        };
        if !belongs {
            continue;
        }
        if live_pane_ids.contains(&row.pane_id) {
            let hint = client
                .pane_get(&row.pane_id)
                .await
                .ok()
                .and_then(|pane| pane.agent_status().and_then(map_native_agent_status));
            if let Some(hint) = hint {
                if hint != row.state {
                    row.state = hint.to_string();
                }
            } else if row.state == "disconnected" || row.state == "stopped" {
                row.state = "idle".to_string();
            }
            row.updated_at = checked_at;
            row.last_activity_at = Some(checked_at);
            persist_session(state, &row).await?;
            reattached += 1;
        } else if matches!(row.state.as_str(), "running" | "idle" | "awaiting_input") {
            row.state = "stopped".to_string();
            row.stopped_at = Some(checked_at);
            row.updated_at = checked_at;
            append_lines(
                &mut row,
                vec![(
                    "system".to_string(),
                    "[Herdr Reconciler] Pane no longer exists on Herdr server — marked session stopped.".to_string(),
                )],
                checked_at,
            );
            persist_session(state, &row).await?;
            stopped += 1;
            stopped_ids.push(row.id.clone());
        }
    }
    let discovered = live_pane_ids.len();
    Ok(ReconcileOutcome {
        discovered_panes: discovered,
        reattached_count: reattached,
        stopped_orphan_count: stopped,
        stopped_session_ids: stopped_ids,
        detail: format!(
            "Reconciled {discovered} live pane(s): {reattached} re-attached, 0 adopted, {stopped} orphan(s) closed."
        ),
    })
}

#[cfg(test)]
mod tests {

    #[test]
    fn a_screen_with_box_drawing_next_to_a_token_count_is_read_without_panicking() {
        let lines = vec![format!("total tokens 42k {}", "│ ".repeat(30))];
        let _ = extract_telemetry(&lines);
        let near_the_cut = vec![format!("tokens 7k{}│", "x".repeat(38))];
        let _ = extract_telemetry(&near_the_cut);
    }
    use super::*;

    fn profile(cli_id: &str) -> &'static CliDefinition {
        find_cli(cli_id).expect("catalog cli")
    }

    #[test]
    fn pane_id_shape_matches_node_regex() {
        assert!(valid_pane_id("w1:p1"));
        assert!(valid_pane_id("wAbC123:p42"));
        assert!(!valid_pane_id("herdr-claude-1"));
        assert!(!valid_pane_id("w1:p"));
        assert!(!valid_pane_id("x1:p1"));
        assert!(!valid_pane_id("w-1:p1"));
        assert!(!valid_pane_id("w1:q1"));
        assert!(!valid_pane_id("w1:p1x"));
        assert!(!valid_pane_id(""));
    }

    #[test]
    fn native_kinds_cover_the_catalog() {
        for definition in crate::herdr::catalog::CLI_DEFINITIONS {
            assert!(
                native_agent_kind(definition.binary).is_some(),
                "{} ({})",
                definition.id,
                definition.binary
            );
        }
        assert_eq!(native_agent_kind("cursor-agent"), Some("cursor"));
        assert_eq!(native_agent_kind("copilot"), Some("copilot"));
        assert_eq!(native_agent_kind("kilocode"), Some("kilo"));
        assert_eq!(native_agent_kind("unknown"), None);
    }

    #[test]
    fn model_acceptance_and_args_follow_the_profile() {
        let claude = profile("claude-code");
        assert!(accepts_model(claude, "sonnet"));
        assert!(accepts_model(claude, " opus "));
        assert!(!accepts_model(claude, "gpt-5"));
        assert!(!accepts_model(claude, ""));
        assert!(!accepts_model(claude, "son net"));
        assert_eq!(
            model_args("claude-code", "opus"),
            vec!["--model".to_string(), "opus".to_string()]
        );
        assert!(model_args("claude-code", "gpt-5").is_empty());

        let opencode = profile("opencode");
        assert!(accepts_model(opencode, "provider/model-1"));
        assert!(!accepts_model(opencode, "bad model"));
        assert!(!accepts_model(opencode, "-leading"));
        assert_eq!(
            model_args("opencode", "provider/model-1"),
            vec!["-m".to_string(), "provider/model-1".to_string()]
        );

        let copilot = profile("github-copilot-cli");
        assert!(!accepts_model(copilot, "anything"));
        assert!(model_args("github-copilot-cli", "anything").is_empty());
        assert!(model_args("nope", "x").is_empty());
    }

    #[test]
    fn native_status_mapping_matches_node() {
        assert_eq!(map_native_agent_status("working"), Some("running"));
        assert_eq!(map_native_agent_status("Running"), Some("running"));
        assert_eq!(map_native_agent_status("blocked"), Some("awaiting_input"));
        assert_eq!(
            map_native_agent_status("awaiting_input"),
            Some("awaiting_input")
        );
        assert_eq!(map_native_agent_status("done"), Some("completed"));
        assert_eq!(map_native_agent_status("completed"), Some("completed"));
        assert_eq!(map_native_agent_status("idle"), Some("idle"));
        assert_eq!(map_native_agent_status("error"), Some("failed"));
        assert_eq!(map_native_agent_status("starting"), None);
        assert_eq!(map_native_agent_status(""), None);
    }

    #[test]
    fn telemetry_parses_node_forms_and_fallback_cost() {
        let lines = vec![
            "input tokens: 1,200".to_string(),
            "output tokens: 300".to_string(),
            "total cost: $0.0123".to_string(),
        ];
        let telemetry = extract_telemetry(&lines).expect("telemetry");
        assert_eq!(telemetry.input_tokens, 1200);
        assert_eq!(telemetry.output_tokens, 300);
        assert_eq!(telemetry.total_tokens, 1500);
        assert!((telemetry.estimated_cost_usd - 0.0123).abs() < 0.00005);

        let suffix =
            extract_telemetry(&["used 12k input tokens and 1.5k output tokens".to_string()])
                .expect("suffix forms");
        assert_eq!(suffix.input_tokens, 12_000);
        assert_eq!(suffix.output_tokens, 1500);
        assert_eq!(suffix.total_tokens, 13_500);
        // Fallback estimate: 12000*3e-6 + 1500*15e-6 = 0.0585.
        assert!((suffix.estimated_cost_usd - 0.0585).abs() < 0.00005);

        let total_only = extract_telemetry(&["tokens used: 500".to_string()]).expect("total only");
        assert_eq!(total_only.total_tokens, 500);
        assert!(extract_telemetry(&["no numbers here".to_string()]).is_none());
        assert!(extract_telemetry(&[String::new()]).is_none());
    }

    fn line(stream: &str, text: &str) -> HerdrTerminalLine {
        HerdrTerminalLine {
            timestamp: Utc::now(),
            stream: stream.to_string(),
            text: text.to_string(),
        }
    }

    #[test]
    fn evidence_extraction_matches_node_shape() {
        let buffer = vec![
            line("prompt", "$ cargo test --workspace"),
            line("stdout", "edited src/herdr/mod.rs and tests/guards.rs"),
            line("stdout", "edited src/herdr/mod.rs again, tests passed"),
            line("stderr", "error: something broke"),
            line("stdout", "path docs/readme.md is not counted"),
        ];
        let evidence = extract_evidence(&buffer);
        assert_eq!(
            evidence.summary,
            "Collected 5 terminal line(s): 2 file ref(s), 1 command/prompt(s), testsMentioned=true, errors=1."
        );
        assert_eq!(
            evidence.detected_files,
            vec![
                "src/herdr/mod.rs".to_string(),
                "tests/guards.rs".to_string()
            ]
        );
        assert_eq!(
            evidence.detected_commands,
            vec!["$ cargo test --workspace".to_string()]
        );
        assert_eq!(evidence.tests_mentioned, Some(true));
        assert_eq!(evidence.errors_detected.len(), 1);
    }

    #[test]
    fn apply_preview_hashes_and_confirms_like_node() {
        let changes = parse_name_status("M\tsrc/b.rs\nA\tsrc/a.rs\nD\told.txt\n");
        assert_eq!(changes.len(), 3);
        assert_eq!(changes[0].path, "old.txt");
        let preview = preview_apply(changes);
        assert_eq!(preview.removed, vec!["old.txt".to_string()]);
        assert_eq!(
            preview.summary,
            "3 files change: 1 added, 1 modified, 1 removed"
        );
        assert_eq!(preview.hash.len(), 16);
        assert!(confirm_apply(&preview, Some(&preview.hash)).is_ok());
        assert_eq!(
            confirm_apply(&preview, None).unwrap_err(),
            format!(
                "compare first: {}. Confirm the list to apply.",
                preview.summary
            )
        );
        assert_eq!(
            confirm_apply(&preview, Some("stale")).unwrap_err(),
            "the branch changed since you looked at the comparison: look again before applying"
        );
        let empty = preview_apply(Vec::new());
        assert!(confirm_apply(&empty, None).is_ok());
        assert_eq!(
            empty.summary,
            "0 files change: 0 added, 0 modified, 0 removed"
        );
    }

    #[test]
    fn diff_files_merge_numstat_and_status() {
        let files = diff_files(
            " M src/a.rs\n?? new.txt\n",
            "3\t1\tsrc/a.rs\n-\t-\tbin.dat\n",
        );
        assert_eq!(files.len(), 3);
        let a = files
            .iter()
            .find(|file| file.path == "src/a.rs")
            .expect("a");
        assert_eq!((a.additions, a.deletions, a.status.as_str()), (3, 1, "M"));
        let bin = files
            .iter()
            .find(|file| file.path == "bin.dat")
            .expect("bin");
        assert_eq!((bin.additions, bin.deletions), (0, 0));
        let fresh = files
            .iter()
            .find(|file| file.path == "new.txt")
            .expect("new");
        assert_eq!(fresh.status, "??");
    }

    #[test]
    fn mcp_prompt_screen_check_matches_node_lines() {
        let screen = "Allow the vdo_mission MCP server to run tool \"deploy\"?\n› 1. Allow     Run the tool and continue\n  2. Deny";
        assert!(mcp_prompt_present(screen, "deploy"));
        assert!(!mcp_prompt_present(screen, "other"));
        assert!(!mcp_prompt_present("nothing here", "deploy"));
        assert!(valid_mcp_tool_name("run.deploy-now_1"));
        assert!(!valid_mcp_tool_name("has space"));
        assert!(!valid_mcp_tool_name(""));
    }

    #[test]
    fn clamps_match_node_spawn_rules() {
        assert_eq!(clamp_budget(Some(0.0), 10.0), 10.0);
        assert_eq!(clamp_budget(Some(500.0), 10.0), 500.0);
        assert_eq!(clamp_budget(Some(501.0), 10.0), 10.0);
        assert_eq!(clamp_budget(None, 7.5), 7.5);
        assert_eq!(clamp_idle(Some(4.0)), 30);
        assert_eq!(clamp_idle(Some(240.0)), 240);
        assert_eq!(clamp_idle(Some(241.0)), 30);
        assert_eq!(clamp_idle(None), 30);
    }

    #[test]
    fn vertical_launch_error_strings_match_node() {
        let vertical = VerticalLite {
            code: "V02".to_string(),
            status: "active".to_string(),
            accessible_repository_ids: vec!["repo-1".to_string()],
            max_concurrent_runs: 4,
            max_cost_per_run_usd: 8.0,
        };
        assert_eq!(
            vertical_launch_error(None, None, Some("repo-1"), 0).unwrap(),
            "Select an active vertical or custom agent profile."
        );
        assert_eq!(
            vertical_launch_error(Some(&vertical), None, Some("repo-2"), 0).unwrap(),
            "This repository is outside the agent profile’s configured scope."
        );
        assert_eq!(
            vertical_launch_error(Some(&vertical), None, None, 0).unwrap(),
            "This repository is outside the agent profile’s configured scope."
        );
        assert!(vertical_launch_error(Some(&vertical), None, Some("repo-1"), 3).is_none());
        assert_eq!(
            vertical_launch_error(Some(&vertical), None, Some("repo-1"), 4).unwrap(),
            "This agent profile has reached its concurrent mission limit."
        );
        let paused = VerticalLite {
            status: "paused".to_string(),
            ..VerticalLite {
                code: "V02".to_string(),
                status: "active".to_string(),
                accessible_repository_ids: Vec::new(),
                max_concurrent_runs: 4,
                max_cost_per_run_usd: 8.0,
            }
        };
        assert_eq!(
            vertical_launch_error(Some(&paused), None, None, 0).unwrap(),
            "Select an active agent profile."
        );
    }

    #[test]
    fn session_ids_and_branch_names_follow_node_shapes() {
        let id = new_session_id();
        assert!(id.starts_with("hs-"));
        assert_eq!(id.len(), 11);
        assert!(valid_branch_name("kepler/mission-ab12cd34"));
        assert!(valid_branch_name("main"));
        assert!(!valid_branch_name("has space"));
        assert!(!valid_branch_name(""));
        assert!(!valid_branch_name(&"a".repeat(121)));
    }
}
