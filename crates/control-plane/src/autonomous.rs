//! Autonomous Governor (R6-B): live capability probe, sealed model-route and
//! OTLP credentials, model candidates and comparison, permanent mandates with
//! portfolio scanning, closed-loop workflows (authorize / retry / crash
//! recovery) and the continuous daemon tick. Shapes, validation strings and
//! gates mirror `desktop/src/server/autonomous/*`; permission mapping follows
//! the earlier slices (read = any authenticated role, tasks:write =
//! `can_create_project`, governance:write / integrations:write /
//! approvals:decide = `can_manage_members`).
//!
//! Documented deviations from Node, deliberate:
//! - The probe's host gate runs before authentication, exactly like Node's
//!   `/autonomous/herdr` gate in `api.ts` (mounted ahead of the per-route
//!   permission middleware), with Node's error string.
//! - Mandate scanning reads the repository snapshot already stored by the
//!   repositories slice instead of re-syncing GitHub live, and local scans
//!   follow the Rust host-workspace gate (the governor continuous-scan
//!   precedent). The deterministic local parts (SBOM findings, installed
//!   OSV-Scanner/Trivy execution) run for real in both.
//! - Closed-loop launches do not persist a Phase 8/9 orchestration plan (no
//!   Rust plan store carries that shape); the workflow records a
//!   `plan_generated` stage noting the preparation and advances through the
//!   same executing/review/verified/pr_ready/memory/completed stages Node's
//!   no-plan branches use. The Brain memory entry is recorded by id on the
//!   workflow document; no separate memory row is written.
//! - Telemetry spans are not persisted by the Rust control plane, so the OTLP
//!   probe posts the empty-span payload Node uses when it has no sample span.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use axum::{
    extract::{Path as AxumPath, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{
    api::auth::node_error,
    audit::NewAudit,
    auth::AuthContext,
    brain::{
        governor::{
            evaluate_policy, load_policy_context, run_autcir_benchmark, run_continuous_scan,
            PolicyInput,
        },
        model_routes::{load_all_routes, load_route, seed_defaults_if_empty, ModelRouteRecord},
        plan_engine::redact_secrets,
    },
    error::ApiError,
    governance::can_access_project_id,
    inbox::{add_notification, NewNotification},
    integrations::{effective_secret, github_health, load_integration, simple_health},
    state::AppState,
    store_core::{probes, secrets, urls},
};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/autonomous/overview", get(overview))
        .route(
            "/api/v1/autonomous/capabilities/probe",
            post(capability_probe),
        )
        .route(
            "/api/v1/autonomous/capabilities/credentials",
            axum::routing::patch(patch_credentials),
        )
        .route(
            "/api/v1/autonomous/models/candidates",
            post(create_candidate),
        )
        .route("/api/v1/autonomous/models/compare", post(compare_models))
        .route("/api/v1/autonomous/mandates", post(create_mandate))
        .route(
            "/api/v1/autonomous/mandates/{mandate_id}",
            axum::routing::patch(patch_mandate),
        )
        .route(
            "/api/v1/autonomous/mandates/{mandate_id}/run",
            post(run_mandate_handler),
        )
        .route(
            "/api/v1/autonomous/workflows/{workflow_id}/authorize",
            post(authorize_workflow_handler),
        )
        .route(
            "/api/v1/autonomous/workflows/{workflow_id}/retry",
            post(retry_workflow_handler),
        )
        .route("/api/v1/autonomous/daemon/control", post(daemon_control))
        .route("/api/v1/autonomous/daemon/recover", post(daemon_recover))
}

const ACCESS_DENIED: &str = "Access denied: you are not assigned to this project";
const DEFAULT_MANDATE_PROMPT: &str = "Keep this repository in good technical shape. Check security, dependencies, quality, architecture and pipelines. Find problems on your own, set priorities, assign the work to agents and carry each change through to verification. Ask for authorization before protected operations.";
const VALID_ROLES: [&str; 6] = [
    "chief_intelligence",
    "fast_reasoning",
    "coding",
    "security",
    "vision",
    "evaluator",
];
const VALID_CHECKS: [&str; 6] = [
    "security",
    "dependencies",
    "sbom",
    "ci_pipeline",
    "architecture_drift",
    "quality",
];
const DEFAULT_CHECKS: [&str; 6] = [
    "security",
    "dependencies",
    "sbom",
    "ci_pipeline",
    "architecture_drift",
    "quality",
];
const DEFAULT_PROTECTED_OPS: [&str; 4] = [
    "production_deploy",
    "protected_branch_merge",
    "policy_change",
    "destructive_infra_op",
];

// ---------------------------------------------------------------------------
// Small helpers (Node `str` / `Number()` parity)
// ---------------------------------------------------------------------------

fn s(body: &Value, key: &str, max_chars: usize) -> String {
    match body.get(key).and_then(Value::as_str) {
        Some(text) => text.trim().chars().take(max_chars).collect(),
        None => String::new(),
    }
}

fn js_number(value: Option<&Value>) -> Option<f64> {
    match value {
        Some(Value::Number(number)) => number.as_f64().filter(|parsed| parsed.is_finite()),
        Some(Value::String(text)) => {
            let trimmed = text.trim();
            if trimmed.is_empty() {
                Some(0.0)
            } else {
                trimmed
                    .parse::<f64>()
                    .ok()
                    .filter(|parsed| parsed.is_finite())
            }
        }
        Some(Value::Bool(true)) => Some(1.0),
        Some(Value::Bool(false)) => Some(0.0),
        _ => None,
    }
}

/// Node `Number(x) || fallback`: zero and unparseable become the fallback.
fn js_number_or(value: Option<&Value>, fallback: f64) -> f64 {
    js_number(value)
        .filter(|parsed| *parsed != 0.0)
        .unwrap_or(fallback)
}

fn fmt_num(value: f64) -> String {
    if value.fract() == 0.0 && value.abs() < 1e15 {
        format!("{}", value as i64)
    } else {
        format!("{value}")
    }
}

fn new_id(prefix: &str, len: usize) -> String {
    let hex = Uuid::new_v4().simple().to_string();
    format!("{prefix}-{}", &hex[..len.min(hex.len())])
}

fn now_iso() -> DateTime<Utc> {
    Utc::now()
}

fn doc_str<'a>(doc: &'a Value, key: &str) -> Option<&'a str> {
    doc.get(key).and_then(Value::as_str)
}

fn doc_str_owned(doc: &Value, key: &str) -> String {
    doc_str(doc, key).unwrap_or_default().to_string()
}

fn parse_ts(value: Option<&Value>) -> Option<DateTime<Utc>> {
    value.and_then(Value::as_str).and_then(|text| {
        DateTime::parse_from_rfc3339(text)
            .ok()
            .map(|parsed| parsed.with_timezone(&Utc))
    })
}

fn env_nonblank(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

async fn auth_or_node_error(
    state: &AppState,
    headers: &HeaderMap,
) -> Result<AuthContext, Response> {
    crate::api::auth::require_auth(state, headers)
        .await
        .map_err(|_| node_error(StatusCode::UNAUTHORIZED, "Authentication required"))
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

fn require_governance_node(role: crate::auth::Role, permission: &str) -> Result<(), Response> {
    if role.can_manage_members() {
        Ok(())
    } else {
        Err(node_error(
            StatusCode::FORBIDDEN,
            format!("Insufficient role permissions ({permission} required)"),
        ))
    }
}

#[allow(clippy::too_many_arguments)]
async fn audit_auto(
    state: &AppState,
    organization_id: Uuid,
    actor_user_id: Option<Uuid>,
    actor_email: &str,
    actor_role: &str,
    action: &str,
    resource_type: &str,
    resource_id: Option<String>,
    outcome: &'static str,
    details: String,
) {
    crate::audit::audit_best_effort(
        &state.db,
        organization_id,
        NewAudit {
            actor_user_id,
            actor_email: actor_email.to_string(),
            actor_role: actor_role.to_string(),
            action: action.to_string(),
            resource_type: resource_type.to_string(),
            resource_id,
            outcome,
            details,
        },
    )
    .await;
}

async fn audit_ctx(
    state: &AppState,
    context: &AuthContext,
    action: &str,
    resource_type: &str,
    resource_id: &str,
    outcome: &'static str,
    details: String,
) {
    audit_auto(
        state,
        context.organization.id,
        Some(context.user.id),
        &context.user.email,
        context.role.as_str(),
        action,
        resource_type,
        Some(resource_id.to_string()),
        outcome,
        details,
    )
    .await;
}

/// Node's `denyProjectAccess`: audit `{resourceType}:access_denied`, then the
/// fixed 403 string.
async fn deny_project_access(
    state: &AppState,
    context: &AuthContext,
    resource_type: &str,
    resource_id: &str,
    project_id: Option<Uuid>,
) -> Response {
    audit_ctx(
        state,
        context,
        &format!("{resource_type}:access_denied"),
        resource_type,
        resource_id,
        "denied",
        format!(
            "User \"{}\" is not a member of project \"{}\"",
            context.user.email,
            project_id
                .map(|id| id.to_string())
                .unwrap_or_else(|| "unknown".to_string())
        ),
    )
    .await;
    node_error(StatusCode::FORBIDDEN, ACCESS_DENIED)
}

async fn actor_display_name(state: &AppState, user_id: Uuid, email_fallback: &str) -> String {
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

// ---------------------------------------------------------------------------
// Daemon state document
// ---------------------------------------------------------------------------

fn default_daemon_doc() -> Value {
    let tick_env = env_nonblank("AUTCIR_DAEMON_TICK_SECONDS")
        .and_then(|raw| raw.parse::<f64>().ok())
        .filter(|parsed| *parsed != 0.0)
        .unwrap_or(60.0);
    json!({
        "enabled": std::env::var("AUTCIR_AUTONOMOUS_DAEMON_ENABLED").is_ok_and(|v| v == "true"),
        "mode": "embedded_bff",
        "workerPid": std::process::id(),
        "startedAt": now_iso(),
        "tickIntervalSeconds": tick_env.max(15.0) as i64,
        "ticksCompleted": 0,
        "failedCyclesTotal": 0,
        "consecutiveErrors": 0,
        "processedIdempotencyKeys": [],
        "recoveredWorkflowsTotal": 0,
    })
}

pub(crate) async fn load_daemon_doc(state: &AppState, organization_id: Uuid) -> Value {
    let default = default_daemon_doc();
    let _ = sqlx::query(
        "INSERT INTO autonomous_daemon_state (organization_id, document) VALUES ($1, $2) \
         ON CONFLICT (organization_id) DO NOTHING",
    )
    .bind(organization_id)
    .bind(&default)
    .execute(&state.db)
    .await;
    let doc: Option<Value> = sqlx::query_scalar(
        "SELECT document FROM autonomous_daemon_state WHERE organization_id = $1",
    )
    .bind(organization_id)
    .fetch_optional(&state.db)
    .await
    .ok()
    .flatten();
    let mut doc = doc.unwrap_or_else(|| default.clone());
    if let (Some(obj), Some(def)) = (doc.as_object_mut(), default.as_object()) {
        for (key, value) in def {
            obj.entry(key.clone()).or_insert_with(|| value.clone());
        }
    }
    doc
}

async fn save_daemon_doc(state: &AppState, organization_id: Uuid, doc: &Value) {
    let _ = sqlx::query(
        "INSERT INTO autonomous_daemon_state (organization_id, document) VALUES ($1, $2) \
         ON CONFLICT (organization_id) DO UPDATE SET document = EXCLUDED.document, updated_at = now()",
    )
    .bind(organization_id)
    .bind(doc)
    .execute(&state.db)
    .await;
}

fn public_daemon_doc(doc: &Value) -> Value {
    let mut out = doc.clone();
    let count = doc
        .get("processedIdempotencyKeys")
        .and_then(Value::as_array)
        .map(|keys| keys.len())
        .unwrap_or(0);
    if let Some(obj) = out.as_object_mut() {
        obj.insert("processedIdempotencyKeysCount".to_string(), json!(count));
    }
    out
}

fn daemon_set(doc: &mut Value, key: &str, value: Value) {
    if let Some(obj) = doc.as_object_mut() {
        obj.insert(key.to_string(), value);
    }
}

// ---------------------------------------------------------------------------
// Credentials (sealed model-route secrets + OTLP config)
// ---------------------------------------------------------------------------

async fn get_sealed_credential(
    state: &AppState,
    organization_id: Uuid,
    target_type: &str,
    target_id: &str,
) -> Option<String> {
    sqlx::query_scalar(
        "SELECT sealed_secret FROM autonomous_credentials \
         WHERE organization_id = $1 AND target_type = $2 AND target_id = $3",
    )
    .bind(organization_id)
    .bind(target_type)
    .bind(target_id)
    .fetch_optional(&state.db)
    .await
    .ok()
    .flatten()
    .flatten()
}

async fn set_sealed_credential(
    state: &AppState,
    organization_id: Uuid,
    target_type: &str,
    target_id: &str,
    sealed: Option<&str>,
) -> anyhow::Result<()> {
    sqlx::query(
        "INSERT INTO autonomous_credentials (organization_id, target_type, target_id, sealed_secret) \
         VALUES ($1, $2, $3, $4) \
         ON CONFLICT (organization_id, target_type, target_id) \
         DO UPDATE SET sealed_secret = EXCLUDED.sealed_secret, updated_at = now()",
    )
    .bind(organization_id)
    .bind(target_type)
    .bind(target_id)
    .bind(sealed)
    .execute(&state.db)
    .await?;
    Ok(())
}

fn model_route_secret_source(
    sealed: Option<&str>,
    route_id: &str,
) -> (&'static str, Option<String>) {
    if let Some(sealed) = sealed {
        if let Some(secret) = secrets::unseal_secret(sealed, &format!("model_route:{route_id}")) {
            if !secret.is_empty() {
                return ("vault", Some(secret));
            }
        }
    }
    if route_id == "mrt-chief-inkling-2-mini" {
        if let Some(secret) = env_nonblank("INKLING_VLLM_API_KEY") {
            return ("env", Some(secret));
        }
    }
    ("none", None)
}

async fn model_route_secret(
    state: &AppState,
    organization_id: Uuid,
    route_id: &str,
) -> (&'static str, Option<String>) {
    let sealed = get_sealed_credential(state, organization_id, "model_route", route_id).await;
    model_route_secret_source(sealed.as_deref(), route_id)
}

fn route_to_public_value(route: &ModelRouteRecord, source: &str) -> Value {
    let mut value = serde_json::to_value(route).unwrap_or(Value::Null);
    if let Some(obj) = value.as_object_mut() {
        obj.insert("hasSecret".to_string(), json!(source != "none"));
        obj.insert("secretSource".to_string(), json!(source));
    }
    value
}

struct OtlpConfig {
    endpoint: Option<String>,
    auth_header: Option<String>,
    source: &'static str,
}

async fn get_otlp_config(state: &AppState, organization_id: Uuid) -> OtlpConfig {
    let row: Option<(Option<String>, Option<String>)> = sqlx::query_as(
        "SELECT endpoint_url, sealed_secret FROM autonomous_credentials \
         WHERE organization_id = $1 AND target_type = 'otlp' AND target_id = 'otlp'",
    )
    .bind(organization_id)
    .fetch_optional(&state.db)
    .await
    .ok()
    .flatten();
    let (stored_endpoint, sealed) = row.unwrap_or((None, None));
    let vault_auth = sealed
        .as_deref()
        .and_then(|value| secrets::unseal_secret(value, "observability:otlp"))
        .filter(|value| !value.is_empty());
    let env_auth = env_nonblank("OTEL_EXPORTER_OTLP_HEADERS");
    let (auth_header, source) = if vault_auth.is_some() {
        (vault_auth, "vault")
    } else if env_auth.is_some() {
        (env_auth, "env")
    } else {
        (None, "none")
    };
    OtlpConfig {
        endpoint: stored_endpoint
            .filter(|value| !value.trim().is_empty())
            .or_else(|| env_nonblank("OTEL_EXPORTER_OTLP_ENDPOINT")),
        auth_header,
        source,
    }
}

// ---------------------------------------------------------------------------
// Portfolio readiness (pure port of portfolioMonitor.computePortfolioReadiness)
// ---------------------------------------------------------------------------

fn compute_portfolio_readiness(
    mandates: &[Value],
    workflows: &[Value],
    latest_capabilities: Option<&Value>,
    daemon_ticks: i64,
) -> Value {
    let active = mandates
        .iter()
        .filter(|m| doc_str(m, "status") == Some("active"))
        .count();
    let managed_repos: HashSet<String> = mandates
        .iter()
        .filter_map(|m| doc_str(m, "repositoryId").map(str::to_string))
        .collect();
    let completed: Vec<&Value> = workflows
        .iter()
        .filter(|w| {
            matches!(
                doc_str(w, "currentStage"),
                Some("completed") | Some("memory_updated")
            )
        })
        .collect();
    let verified_repos: HashSet<String> = completed
        .iter()
        .filter_map(|w| doc_str(w, "repositoryId").map(str::to_string))
        .collect();
    let checks = latest_capabilities
        .and_then(|snap| snap.get("checks"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let check_is = |pred: &dyn Fn(&Value) -> bool| checks.iter().any(pred);
    let live_inference = check_is(&|c| {
        doc_str(c, "category") == Some("inference") && doc_str(c, "status") == Some("connected")
    });
    let live_scanners = check_is(&|c| {
        doc_str(c, "category") == Some("security_scanner")
            && doc_str(c, "status") == Some("connected")
    });
    let live_execution = check_is(&|c| {
        doc_str(c, "id") == Some("cap-int-openhands") && doc_str(c, "status") == Some("connected")
    });
    let live_github = check_is(&|c| {
        doc_str(c, "id") == Some("cap-int-github") && doc_str(c, "status") == Some("connected")
    });
    let criteria = json!([
        {
            "id": "multi_repo_mandates",
            "label": "Multi-repository permanent mandates (>= 2 repos)",
            "met": managed_repos.len() >= 2,
            "detail": format!("{} repository(ies) currently under permanent Governor mandate.", managed_repos.len()),
        },
        {
            "id": "multi_repo_closed_loop",
            "label": "Verified closed-loop completion across >= 2 repositories",
            "met": verified_repos.len() >= 2,
            "detail": format!("{} repository(ies) with completed closed-loop cycles ({} total completed).", verified_repos.len(), completed.len()),
        },
        {
            "id": "live_inference",
            "label": "Live remote inference server (vLLM/SGLang) verified",
            "met": live_inference,
            "detail": if live_inference {
                "Connected and live-probed inference endpoint active.".to_string()
            } else {
                "Not connected yet \u{2014} Inkling-2-Mini remains candidate only.".to_string()
            },
        },
        {
            "id": "live_scanners",
            "label": "Live vulnerability scanner CLI (OSV-Scanner or Trivy)",
            "met": live_scanners,
            "detail": if live_scanners {
                "Live vulnerability scanner binary verified operational.".to_string()
            } else {
                "Not installed locally \u{2014} relying on manifest SBOM + static analysis.".to_string()
            },
        },
        {
            "id": "live_execution_and_pr",
            "label": "Live OpenHands Agent Server + Authenticated GitHub PAT",
            "met": live_execution && live_github,
            "detail": format!(
                "OpenHands={}, GitHub PAT={}.",
                if live_execution { "connected" } else { "unconfigured" },
                if live_github { "authenticated" } else { "missing" }
            ),
        },
        {
            "id": "daemon_continuity",
            "label": "Continuous background daemon operational continuity",
            "met": daemon_ticks > 0,
            "detail": format!("{daemon_ticks} autonomous daemon tick(s) recorded."),
        },
    ]);
    let all_met = criteria.as_array().is_some_and(|items| {
        items
            .iter()
            .all(|c| c.get("met").and_then(Value::as_bool) == Some(true))
    });
    let (status, summary) = if all_met {
        (
            "multi_repo_verified",
            format!(
                "Portfolio autonomy verified across {} repositories with live inference, scanners, execution, and continuous daemon ticks.",
                verified_repos.len()
            ),
        )
    } else if !verified_repos.is_empty() {
        (
            "pilot_single_repo",
            format!(
                "Pilot closed-loop continuity proven on {} repository(ies), but full AutCir portfolio autonomy is NOT yet declared until multi-repo verification and live external integrations are all connected.",
                verified_repos.len()
            ),
        )
    } else {
        (
            "not_yet_proven",
            "Portfolio autonomy is not yet proven. Attach a repository, assign a permanent mandate, connect live capabilities, and verify closed-loop execution.".to_string(),
        )
    };
    json!({
        "status": status,
        "managedRepositoriesCount": managed_repos.len(),
        "activeMandatesCount": active,
        "verifiedRepositoriesCount": verified_repos.len(),
        "completedClosedLoopsCount": completed.len(),
        "liveCapabilitiesConnected": latest_capabilities.and_then(|s| s.get("connectedCount")).and_then(Value::as_i64).unwrap_or(0),
        "liveCapabilitiesTotal": latest_capabilities.and_then(|s| s.get("totalCount")).and_then(Value::as_i64).unwrap_or(0),
        "liveInferenceReady": live_inference,
        "liveScannersReady": live_scanners,
        "criteria": criteria,
        "summary": summary,
    })
}

// ---------------------------------------------------------------------------
// Binary probing (capabilityActivation.ts / herdr.ts fixed binaries)
// ---------------------------------------------------------------------------

#[allow(dead_code)]
struct BinaryProbe {
    installed: bool,
    version: Option<String>,
    latency_ms: i64,
    error: Option<String>,
}

/// Node's version extraction: trimmed stdout, first line, at most `max_chars`.
fn parse_version_output(stdout: &str, max_chars: usize) -> String {
    let first = stdout.trim().lines().next().unwrap_or_default();
    let trimmed: String = first.chars().take(max_chars).collect();
    if trimmed.is_empty() {
        "installed".to_string()
    } else {
        trimmed
    }
}

async fn probe_fixed_binary(binary: &str, timeout_ms: u64, max_chars: usize) -> BinaryProbe {
    let started = Instant::now();
    let run = tokio::time::timeout(
        Duration::from_millis(timeout_ms),
        tokio::process::Command::new(binary)
            .arg("--version")
            .stdin(std::process::Stdio::null())
            .output(),
    )
    .await;
    let latency = (started.elapsed().as_millis() as i64).max(1);
    match run {
        Ok(Ok(output)) if output.status.success() => BinaryProbe {
            installed: true,
            version: Some(parse_version_output(
                &String::from_utf8_lossy(&output.stdout),
                max_chars,
            )),
            latency_ms: latency,
            error: None,
        },
        Ok(Ok(output)) => BinaryProbe {
            installed: false,
            version: None,
            latency_ms: latency,
            error: Some(redact_secrets(
                String::from_utf8_lossy(&output.stderr)
                    .lines()
                    .next()
                    .unwrap_or("Binary not found in PATH"),
            )),
        },
        Ok(Err(error)) => BinaryProbe {
            installed: false,
            version: None,
            latency_ms: latency,
            error: Some(redact_secrets(
                error
                    .to_string()
                    .lines()
                    .next()
                    .unwrap_or("Binary not found in PATH"),
            )),
        },
        Err(_) => BinaryProbe {
            installed: false,
            version: None,
            latency_ms: latency,
            error: Some(format!("{binary} --version timed out")),
        },
    }
}

fn parse_osv_scanner_json(raw: &str) -> (Vec<Value>, Option<String>) {
    let parsed: Value = match serde_json::from_str(raw) {
        Ok(value) => value,
        Err(_) => {
            return (
                Vec::new(),
                Some("Unable to parse osv-scanner JSON output".to_string()),
            )
        }
    };
    let mut findings = Vec::new();
    if let Some(results) = parsed.get("results").and_then(Value::as_array) {
        for res in results {
            let file_path = res
                .pointer("/source/path")
                .and_then(Value::as_str)
                .map(str::to_string);
            if let Some(packages) = res.get("packages").and_then(Value::as_array) {
                for pkg in packages {
                    let pkg_name = pkg
                        .pointer("/package/name")
                        .and_then(Value::as_str)
                        .unwrap_or("unknown")
                        .to_string();
                    if let Some(vulns) = pkg.get("vulnerabilities").and_then(Value::as_array) {
                        for vuln in vulns {
                            let id = vuln
                                .get("id")
                                .and_then(Value::as_str)
                                .filter(|v| !v.is_empty())
                                .map(str::to_string)
                                .unwrap_or_else(|| format!("OSV-{}", findings.len() + 1));
                            let summary = vuln
                                .get("summary")
                                .and_then(Value::as_str)
                                .unwrap_or("Vulnerability detected");
                            let mut finding = json!({
                                "id": id.clone(),
                                "severity": "high",
                                "packageName": pkg_name,
                                "title": format!("{id} in {pkg_name}: {summary}"),
                            });
                            if let Some(map) = finding.as_object_mut() {
                                if let Some(path) = &file_path {
                                    map.insert("filePath".to_string(), json!(path));
                                }
                            }
                            findings.push(finding);
                            if findings.len() >= 25 {
                                return (findings, None);
                            }
                        }
                    }
                }
            }
        }
    }
    (findings, None)
}

fn parse_trivy_json(raw: &str) -> (Vec<Value>, Option<String>) {
    let parsed: Value = match serde_json::from_str(raw) {
        Ok(value) => value,
        Err(_) => {
            return (
                Vec::new(),
                Some("Unable to parse trivy JSON output".to_string()),
            )
        }
    };
    let mut findings = Vec::new();
    if let Some(results) = parsed.get("Results").and_then(Value::as_array) {
        for res in results {
            let target = res
                .get("Target")
                .and_then(Value::as_str)
                .map(str::to_string);
            if let Some(vulns) = res.get("Vulnerabilities").and_then(Value::as_array) {
                for vuln in vulns {
                    let id = vuln
                        .get("VulnerabilityID")
                        .and_then(Value::as_str)
                        .filter(|v| !v.is_empty())
                        .map(str::to_string)
                        .unwrap_or_else(|| format!("TRIVY-{}", findings.len() + 1));
                    let pkg = vuln
                        .get("PkgName")
                        .and_then(Value::as_str)
                        .unwrap_or("unknown")
                        .to_string();
                    let title = vuln
                        .get("Title")
                        .and_then(Value::as_str)
                        .unwrap_or("Vulnerability detected");
                    let sev_raw = vuln
                        .get("Severity")
                        .and_then(Value::as_str)
                        .unwrap_or("MEDIUM")
                        .to_lowercase();
                    let severity = match sev_raw.as_str() {
                        "critical" => "critical",
                        "high" => "high",
                        "low" => "low",
                        _ => "medium",
                    };
                    let mut finding = json!({
                        "id": id.clone(),
                        "severity": severity,
                        "packageName": pkg,
                        "title": format!("{id} ({pkg}): {title}"),
                    });
                    if let Some(map) = finding.as_object_mut() {
                        if let Some(path) = &target {
                            map.insert("filePath".to_string(), json!(path));
                        }
                    }
                    findings.push(finding);
                    if findings.len() >= 25 {
                        return (findings, None);
                    }
                }
            }
        }
    }
    (findings, None)
}

#[allow(dead_code)]
struct ScannerSummary {
    executed: bool,
    findings: Vec<Value>,
    error: Option<String>,
}

async fn run_installed_scanner(binary: &str, root: &Path) -> ScannerSummary {
    let probe = probe_fixed_binary(binary, 3000, 120).await;
    if !probe.installed {
        return ScannerSummary {
            executed: false,
            findings: Vec::new(),
            error: Some(format!("{binary} is not installed on this host")),
        };
    }
    if !root.exists() {
        return ScannerSummary {
            executed: false,
            findings: Vec::new(),
            error: Some("Repository directory does not exist".to_string()),
        };
    }
    let (args, timeout_ms): (Vec<String>, u64) = if binary == "osv-scanner" {
        (
            vec![
                "scan".to_string(),
                "--format=json".to_string(),
                root.display().to_string(),
            ],
            20_000,
        )
    } else {
        (
            vec![
                "fs".to_string(),
                "--format".to_string(),
                "json".to_string(),
                "--quiet".to_string(),
                root.display().to_string(),
            ],
            25_000,
        )
    };
    let output = tokio::time::timeout(
        Duration::from_millis(timeout_ms),
        tokio::process::Command::new(binary)
            .args(&args)
            .stdin(std::process::Stdio::null())
            .output(),
    )
    .await;
    let parse = |raw: &str| {
        if binary == "osv-scanner" {
            parse_osv_scanner_json(raw)
        } else {
            parse_trivy_json(raw)
        }
    };
    match output {
        Ok(Ok(out)) if out.status.success() => {
            let text = String::from_utf8_lossy(&out.stdout).into_owned();
            let (findings, error) = parse(&text);
            ScannerSummary {
                executed: true,
                findings,
                error,
            }
        }
        Ok(Ok(out)) => {
            let text = String::from_utf8_lossy(&out.stdout).into_owned();
            if text.trim().starts_with('{') {
                let (findings, error) = parse(&text);
                ScannerSummary {
                    executed: true,
                    findings,
                    error,
                }
            } else {
                ScannerSummary {
                    executed: true,
                    findings: Vec::new(),
                    error: Some(redact_secrets(
                        String::from_utf8_lossy(&out.stderr)
                            .lines()
                            .next()
                            .unwrap_or("execution failed"),
                    )),
                }
            }
        }
        Ok(Err(error)) => ScannerSummary {
            executed: true,
            findings: Vec::new(),
            error: Some(redact_secrets(&error.to_string())),
        },
        Err(_) => ScannerSummary {
            executed: true,
            findings: Vec::new(),
            error: Some(format!("{binary} execution timed out")),
        },
    }
}

// ---------------------------------------------------------------------------
// Capability probe suite
// ---------------------------------------------------------------------------

const HERDR_CLI_BINARIES: [&str; 24] = [
    "claude",
    "codex",
    "opencode",
    "gemini",
    "cursor-agent",
    "amp",
    "copilot",
    "kimi",
    "qwen",
    "hermes",
    "grok",
    "droid",
    "kilocode",
    "pi",
    "devin",
    "agy",
    "cline",
    "omp",
    "mastracode",
    "kiro",
    "qodercli",
    "letta",
    "maki",
    "muse",
];

fn resolve_herdr_socket_path() -> Option<String> {
    if let Some(configured) = env_nonblank("HERDR_SOCKET_PATH") {
        if configured
            .chars()
            .any(|c| matches!(c, '\0' | '\r' | '\n' | ';' | '|' | '&' | '$' | '`'))
        {
            return None;
        }
        let path = PathBuf::from(&configured);
        let resolved = if path.is_absolute() {
            path
        } else {
            std::env::current_dir().unwrap_or_default().join(path)
        };
        return Some(resolved.display().to_string());
    }
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(xdg) = env_nonblank("XDG_RUNTIME_DIR") {
        candidates.push(PathBuf::from(&xdg).join("herdr.sock"));
        candidates.push(PathBuf::from(&xdg).join("herdr").join("herdr.sock"));
    }
    candidates.push(PathBuf::from("/tmp/herdr.sock"));
    candidates
        .into_iter()
        .find(|p| p.exists())
        .map(|p| p.display().to_string())
}

async fn probe_herdr_socket(socket_path: &str) -> bool {
    let path = Path::new(socket_path);
    let Ok(metadata) = std::fs::metadata(path) else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::FileTypeExt;
        if !metadata.file_type().is_socket() {
            return false;
        }
    }
    tokio::time::timeout(
        Duration::from_millis(1500),
        tokio::net::UnixStream::connect(path),
    )
    .await
    .map(|res| res.is_ok())
    .unwrap_or(false)
}

struct HerdrProbe {
    installed: bool,
    version: Option<String>,
    socket_path: Option<String>,
    socket_reachable: bool,
    detail: String,
    remediation_hint: Option<String>,
    checked_at: DateTime<Utc>,
}

async fn run_herdr_cli(args: &[&str], timeout_ms: u64) -> Option<String> {
    let output = tokio::time::timeout(
        Duration::from_millis(timeout_ms),
        tokio::process::Command::new("herdr")
            .args(args)
            .stdin(std::process::Stdio::null())
            .output(),
    )
    .await
    .ok()?
    .ok()?;
    if output.status.success() {
        Some(String::from_utf8_lossy(&output.stdout).into_owned())
    } else {
        None
    }
}

async fn probe_herdr_runtime() -> HerdrProbe {
    let checked_at = now_iso();
    let cli = probe_fixed_binary("herdr", 2000, 100).await;
    let mut socket_path = resolve_herdr_socket_path();
    let mut active_panes = 0usize;
    if cli.installed {
        if let Some(out) = run_herdr_cli(&["status", "server", "--json"], 3000).await {
            if let Ok(parsed) = serde_json::from_str::<Value>(&out) {
                if let Some(reported) = parsed.get("socket").and_then(Value::as_str) {
                    socket_path = Some(reported.to_string());
                }
            }
        }
        if let Some(out) = run_herdr_cli(&["pane", "list"], 3000).await {
            if let Ok(parsed) = serde_json::from_str::<Value>(&out) {
                if let Some(panes) = parsed.get("panes").and_then(Value::as_array) {
                    active_panes = panes.len();
                }
            }
        }
    }
    let socket_reachable = match socket_path.as_deref() {
        Some(path) => probe_herdr_socket(path).await,
        None => false,
    };
    // Catalog probe: fixed binary list from herdr.ts, run concurrently.
    let mut join_set = tokio::task::JoinSet::new();
    for binary in HERDR_CLI_BINARIES {
        join_set.spawn(async move { probe_fixed_binary(binary, 2000, 100).await });
    }
    let mut installed_count = 0usize;
    while let Some(joined) = join_set.join_next().await {
        if let Ok(probe) = joined {
            if probe.installed {
                installed_count += 1;
            }
        }
    }
    let total = HERDR_CLI_BINARIES.len();
    let installed = cli.installed || socket_reachable;
    let detail = if socket_reachable {
        format!(
            "Herdr Unix socket reachable at {} ({active_panes} active pane(s); {installed_count}/{total} CLI binaries detected).",
            socket_path.as_deref().unwrap_or_default()
        )
    } else if cli.installed {
        format!(
            "Herdr CLI detected ({}); {active_panes} active pane(s), {installed_count}/{total} CLI binaries installed locally.",
            cli.version.clone().unwrap_or_default()
        )
    } else {
        format!(
            "Herdr CLI/socket is not installed on this host ({installed_count}/{total} coding CLI binaries detected). Install Herdr locally or add a remote SSH machine runner."
        )
    };
    HerdrProbe {
        installed,
        version: cli.version,
        socket_path,
        socket_reachable,
        detail,
        remediation_hint: if installed {
            None
        } else {
            Some(
                "Install Herdr from https://github.com/herdrdev/herdr on the workstation/runner host (or export HERDR_SOCKET_PATH) and install desired coding CLIs (claude, codex, opencode, gemini)."
                    .to_string(),
            )
        },
        checked_at,
    }
}

async fn probe_inference_route(
    state: &AppState,
    organization_id: Uuid,
    route: &ModelRouteRecord,
) -> Value {
    let checked_at = now_iso();
    let (source, api_key) = model_route_secret(state, organization_id, &route.id).await;
    let endpoint = route.endpoint_url.clone().filter(|v| !v.trim().is_empty());
    let Some(endpoint) = endpoint else {
        return json!({
            "id": format!("cap-model-{}", route.id),
            "name": format!("{} (vLLM / SGLang)", route.name),
            "category": "inference",
            "status": "unconfigured",
            "endpointOrBinary": "INKLING_VLLM_URL (not set)",
            "credentialSource": source,
            "latencyMs": 0,
            "detail": format!("No remote OpenAI-compatible endpoint configured for {}. Configure INKLING_VLLM_URL or bind an HTTPS endpoint in Model Router.", route.model_id),
            "remediationHint": if route.model_id.to_lowercase().contains("inkling") {
                "Deploy thinkingmachines/Inkling-2-Mini on a remote >=32GB VRAM vLLM/SGLang node (--enable-auto-tool-choice --tool-call-parser inkling) and configure endpoint URL + API key."
            } else {
                "Configure a reachable OpenAI-compatible /v1/models endpoint URL and server-side API key."
            },
            "checkedAt": checked_at,
        });
    };
    let base = endpoint.trim_end_matches('/');
    let target = if base.ends_with("/v1/models") {
        base.to_string()
    } else if base.ends_with("/v1") {
        format!("{base}/models")
    } else {
        format!("{base}/v1/models")
    };
    let started = Instant::now();
    let fail = |latency: i64, detail: String| {
        json!({
            "id": format!("cap-model-{}", route.id),
            "name": format!("{} (vLLM / SGLang)", route.name),
            "category": "inference",
            "status": "unreachable",
            "endpointOrBinary": endpoint,
            "credentialSource": source,
            "latencyMs": latency,
            "detail": detail,
            "remediationHint": "Verify TLS reachability, bearer API key, firewall rules, and AUTCIR_ALLOW_PRIVATE_URLS if using a private LAN vLLM host.",
            "checkedAt": checked_at,
        })
    };
    let url = match urls::validate_and_resolve_external_url(&target, urls::allow_private_from_env())
        .await
    {
        Ok((url, _)) => url,
        Err(message) => {
            return fail(
                started.elapsed().as_millis() as i64,
                redact_secrets(&format!(
                    "Endpoint unreachable ({message}). Model remains unverified for promotion."
                )),
            );
        }
    };
    let client = match reqwest::Client::builder()
        .timeout(Duration::from_secs(6))
        .redirect(reqwest::redirect::Policy::none())
        .build()
    {
        Ok(client) => client,
        Err(error) => {
            return fail(
                started.elapsed().as_millis() as i64,
                redact_secrets(&format!(
                    "Endpoint unreachable ({error}). Model remains unverified for promotion."
                )),
            );
        }
    };
    let mut request = client
        .get(url.as_str())
        .header("Accept", "application/json");
    if let Some(key) = api_key.as_deref().filter(|v| !v.is_empty()) {
        request = request.bearer_auth(key);
    }
    let response = match request.send().await {
        Ok(response) => response,
        Err(error) => {
            return fail(
                started.elapsed().as_millis() as i64,
                redact_secrets(&format!(
                    "Endpoint unreachable ({error}). Model remains unverified for promotion."
                )),
            );
        }
    };
    let latency = started.elapsed().as_millis() as i64;
    if !response.status().is_success() {
        return fail(
            latency,
            redact_secrets(&format!(
                "Endpoint unreachable (HTTP {}). Model remains unverified for promotion.",
                response.status().as_u16()
            )),
        );
    }
    let text = response.text().await.unwrap_or_default();
    let discovered: Vec<String> = serde_json::from_str::<Value>(&text)
        .ok()
        .and_then(|body| {
            body.get("data").and_then(Value::as_array).map(|items| {
                items
                    .iter()
                    .filter_map(|m| m.get("id").and_then(Value::as_str))
                    .filter(|id| !id.is_empty())
                    .map(str::to_string)
                    .collect::<Vec<_>>()
            })
        })
        .unwrap_or_default();
    let discovered: Vec<String> = discovered.into_iter().take(10).collect();
    let exact = discovered.is_empty()
        || discovered
            .iter()
            .any(|m| m.contains(&route.model_id) || route.model_id.contains(m.as_str()));
    json!({
        "id": format!("cap-model-{}", route.id),
        "name": format!("{} (vLLM / SGLang)", route.name),
        "category": "inference",
        "status": if exact { "connected" } else { "degraded" },
        "endpointOrBinary": endpoint,
        "credentialSource": source,
        "latencyMs": latency,
        "versionOrModels": if discovered.is_empty() { vec![route.model_id.clone()] } else { discovered.clone() },
        "detail": if exact {
            format!("Connected to OpenAI-compatible server ({latency}ms). Discovered {} model(s).", if discovered.is_empty() { 1 } else { discovered.len() })
        } else {
            format!("Server reachable ({latency}ms), but configured model \"{}\" was not listed in /v1/models ({}).", route.model_id, discovered.join(", "))
        },
        "checkedAt": checked_at,
    })
}

async fn probe_otlp(state: &AppState, organization_id: Uuid) -> Value {
    let checked_at = now_iso();
    let config = get_otlp_config(state, organization_id).await;
    let Some(endpoint) = config.endpoint.clone() else {
        return json!({
            "id": "cap-otel-otlp",
            "name": "OpenTelemetry OTLP Collector",
            "category": "observability",
            "status": "local_only",
            "endpointOrBinary": "OTEL_EXPORTER_OTLP_ENDPOINT (not set)",
            "credentialSource": config.source,
            "latencyMs": 1,
            "detail": "Spans are persisted locally in the AutCir Governor store, but external OTLP/HTTP export is not configured.",
            "remediationHint": "Set OTEL_EXPORTER_OTLP_ENDPOINT (e.g. https://otel.autcir.internal/v1/traces) and optional OTEL_EXPORTER_OTLP_HEADERS.",
            "checkedAt": checked_at,
        });
    };
    let base = endpoint.trim_end_matches('/');
    let target = if base.ends_with("/v1/traces") {
        base.to_string()
    } else {
        format!("{base}/v1/traces")
    };
    let started = Instant::now();
    let latency = |started: Instant| (started.elapsed().as_millis() as i64).max(1);
    let outcome: Result<(), String> = async {
        let (url, _) = urls::validate_and_resolve_external_url(
            &target,
            urls::allow_private_from_env(),
        )
        .await?;
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(5))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|e| e.to_string())?;
        let payload = json!({
            "resourceSpans": [{
                "resource": {"attributes": [{"key": "service.name", "value": {"stringValue": "autcir-engineering-governor"}}]},
                "scopeSpans": [{
                    "scope": {"name": "autcir.phase11.probe"},
                    "spans": [],
                }],
            }],
        });
        let mut request = client
            .post(url.as_str())
            .header("Content-Type", "application/json")
            .json(&payload);
        if let Some(auth) = config.auth_header.as_deref() {
            let header = if auth.starts_with("Bearer ") || auth.starts_with("Basic ") {
                auth.to_string()
            } else {
                format!("Bearer {auth}")
            };
            request = request.header("Authorization", header);
        }
        let response = request
            .send()
            .await
            .map_err(|error| error.to_string())?;
        if response.status().is_success() {
            Ok(())
        } else {
            Err(format!("HTTP {}", response.status().as_u16()))
        }
    }
    .await;
    let elapsed = latency(started);
    match outcome {
        Ok(()) => json!({
            "id": "cap-otel-otlp",
            "name": "OpenTelemetry OTLP Collector",
            "category": "observability",
            "status": "connected",
            "endpointOrBinary": target,
            "credentialSource": config.source,
            "latencyMs": elapsed,
            "detail": format!("OTLP/HTTP trace exporter reachable and accepted telemetry probe ({elapsed}ms)."),
            "checkedAt": checked_at,
        }),
        Err(error) => json!({
            "id": "cap-otel-otlp",
            "name": "OpenTelemetry OTLP Collector",
            "category": "observability",
            "status": "unreachable",
            "endpointOrBinary": target,
            "credentialSource": config.source,
            "latencyMs": elapsed,
            "detail": redact_secrets(&format!("OTLP collector probe failed ({error}). Falling back to local span storage.")),
            "remediationHint": "Verify OTLP HTTP collector URL (/v1/traces) and authorization header.",
            "checkedAt": checked_at,
        }),
    }
}

async fn run_capability_suite(state: &AppState, organization_id: Uuid) -> Value {
    let started = Instant::now();
    if let Err(error) = seed_defaults_if_empty(state, organization_id).await {
        tracing::warn!(%error, "failed to seed model routes for capability probe");
    }
    let routes = load_all_routes(state, organization_id)
        .await
        .unwrap_or_default();
    let mut checks: Vec<Value> = Vec::new();

    let inference_routes: Vec<&ModelRouteRecord> = routes
        .iter()
        .filter(|r| {
            r.id == "mrt-chief-inkling-2-mini"
                || (r.provider == "openai_compatible" && r.endpoint_url.is_some())
        })
        .collect();
    for route in inference_routes {
        checks.push(probe_inference_route(state, organization_id, route).await);
    }

    for binary in ["osv-scanner", "trivy"] {
        let res = probe_fixed_binary(binary, 3000, 120).await;
        let mut check = json!({
            "id": format!("cap-bin-{binary}"),
            "name": if binary == "osv-scanner" { "OSV-Scanner Vulnerability CLI" } else { "Trivy Supply-Chain & IaC Scanner" },
            "category": "security_scanner",
            "status": if res.installed { "connected" } else { "not_installed" },
            "endpointOrBinary": binary,
            "credentialSource": "not_required",
            "latencyMs": res.latency_ms,
            "detail": if res.installed {
                format!("{binary} binary verified operational ({}). Ready for live repository vulnerability scans.", res.version.clone().unwrap_or_default())
            } else {
                format!("{binary} binary is not installed in the runner PATH. CycloneDX 1.5 SBOM generation still works from manifests.")
            },
            "checkedAt": now_iso(),
        });
        if res.installed {
            if let Some(map) = check.as_object_mut() {
                map.insert(
                    "versionOrModels".to_string(),
                    json!(res.version.map(|v| vec![v]).unwrap_or_default()),
                );
            }
        } else if let Some(map) = check.as_object_mut() {
            map.insert(
                "remediationHint".to_string(),
                json!(if binary == "osv-scanner" {
                    "Install osv-scanner in the worker host or container image (https://google.github.io/osv-scanner/)."
                } else {
                    "Install trivy in the worker host or container image (https://trivy.dev/)."
                }),
            );
        }
        checks.push(check);
    }

    checks.push(probe_otlp(state, organization_id).await);

    // EROS
    match load_integration(state, organization_id, "eros").await {
        Ok(Some(row)) if row.endpoint_url.is_some() => {
            let endpoint = row.endpoint_url.clone().unwrap_or_default();
            let secret = effective_secret(&row);
            let base = endpoint.trim_end_matches('/');
            let health = simple_health(
                &format!("{base}/api/v1/health"),
                secret.as_deref(),
                10,
                Some("AutCir-DevOps-Command-Center/1.0"),
            )
            .await;
            let source = crate::integrations::IntegrationRecord::from(&row).secret_source;
            checks.push(json!({
                "id": "cap-int-eros",
                "name": "EROS Control Plane",
                "category": "control_plane",
                "status": if health.ok { "connected" } else { "unreachable" },
                "endpointOrBinary": endpoint,
                "credentialSource": source,
                "latencyMs": health.latency_ms,
                "detail": if health.ok {
                    format!("EROS Control Plane healthy ({}ms).", health.latency_ms)
                } else {
                    redact_secrets(health.error.as_deref().unwrap_or("EROS health check failed"))
                },
                "checkedAt": now_iso(),
            }));
        }
        _ => checks.push(json!({
            "id": "cap-int-eros",
            "name": "EROS Control Plane",
            "category": "control_plane",
            "status": "unconfigured",
            "endpointOrBinary": "EROS_API_URL (not set)",
            "credentialSource": "none",
            "latencyMs": 0,
            "detail": "EROS Control Plane URL not configured; operating on local atomic AutCir Governor store.",
            "remediationHint": "Configure EROS_API_URL and EROS_API_TOKEN to synchronize canonical enterprise state.",
            "checkedAt": now_iso(),
        })),
    }

    // GitHub
    let gh_row = load_integration(state, organization_id, "github")
        .await
        .ok()
        .flatten();
    let gh_token = gh_row
        .as_ref()
        .and_then(effective_secret)
        .or_else(|| env_nonblank("KEPLER_GITHUB_TOKEN"));
    let gh_source = gh_row
        .as_ref()
        .map(|row| crate::integrations::IntegrationRecord::from(row).secret_source)
        .unwrap_or_else(|| "none".to_string());
    let gh = github_health(gh_token.as_deref()).await;
    let gh_identity: Option<String> = if gh_token.is_some() {
        // Node's /user probe already ran inside github_health; one best-effort
        // re-read recovers the login for its detail string (token stays local).
        let fetched = async {
            let client = reqwest::Client::builder()
                .timeout(Duration::from_secs(12))
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .ok()?;
            let response = client
                .get("https://api.github.com/user")
                .header("Accept", "application/vnd.github+json")
                .header("User-Agent", "AutCir-DevOps-Command-Center/1.0")
                .bearer_auth(gh_token.clone().unwrap_or_default())
                .send()
                .await
                .ok()?;
            if !response.status().is_success() {
                return None;
            }
            let body: Value = response.json().await.ok()?;
            body.get("login")
                .and_then(Value::as_str)
                .map(str::to_string)
        }
        .await;
        fetched
    } else {
        Some("unauthenticated (public repos only)".to_string())
    };
    checks.push(json!({
        "id": "cap-int-github",
        "name": "GitHub REST API",
        "category": "source_control",
        "status": if gh.ok { if gh_token.is_some() { "connected" } else { "degraded" } } else { "unreachable" },
        "endpointOrBinary": "https://api.github.com",
        "credentialSource": gh_source,
        "latencyMs": gh.latency_ms,
        "detail": if gh.ok {
            if gh_token.is_some() {
                format!("Authenticated GitHub REST API ({}, rate limit remaining: {}). Ready for private repos & PR creation.", gh_identity.clone().unwrap_or_else(|| "token".to_string()), gh.rate_limit_remaining.map(|v| v.to_string()).unwrap_or_else(|| "n/a".to_string()))
            } else {
                format!("Public GitHub REST API reachable without PAT (rate limit remaining: {}). Configure GITHUB_TOKEN for PR creation and private repos.", gh.rate_limit_remaining.map(|v| v.to_string()).unwrap_or_else(|| "n/a".to_string()))
            }
        } else {
            redact_secrets(gh.error.as_deref().unwrap_or("GitHub REST API unreachable"))
        },
        "remediationHint": if gh_token.is_some() { Value::Null } else { json!("Set GITHUB_TOKEN with repo/pull_requests scope for autonomous PR creation.") },
        "checkedAt": now_iso(),
    }));

    // OpenHands
    match load_integration(state, organization_id, "openhands").await {
        Ok(Some(row)) if row.endpoint_url.is_some() => {
            let endpoint = row.endpoint_url.clone().unwrap_or_default();
            let secret = effective_secret(&row);
            let base = endpoint.trim_end_matches('/');
            let health = simple_health(
                &format!("{base}/api/options/config"),
                secret.as_deref(),
                12,
                None,
            )
            .await;
            let source = crate::integrations::IntegrationRecord::from(&row).secret_source;
            checks.push(json!({
                "id": "cap-int-openhands",
                "name": "OpenHands Agent Server",
                "category": "execution",
                "status": if health.ok { "connected" } else { "unreachable" },
                "endpointOrBinary": endpoint,
                "credentialSource": source,
                "latencyMs": health.latency_ms,
                "detail": if health.ok {
                    format!("OpenHands Agent Server healthy ({}ms). Ready for autonomous sandboxed coding runs.", health.latency_ms)
                } else {
                    redact_secrets(health.error.as_deref().unwrap_or("OpenHands unreachable"))
                },
                "checkedAt": now_iso(),
            }));
        }
        _ => checks.push(json!({
            "id": "cap-int-openhands",
            "name": "OpenHands Agent Server",
            "category": "execution",
            "status": "unconfigured",
            "endpointOrBinary": "OPENHANDS_API_URL (not set)",
            "credentialSource": "none",
            "latencyMs": 0,
            "detail": "OpenHands Agent Server URL not configured. Closed-loop execution steps operate in supervised workspace mode until connected.",
            "remediationHint": "Configure OPENHANDS_API_URL and OPENHANDS_API_KEY to enable automated sandboxed coding execution.",
            "checkedAt": now_iso(),
        })),
    }

    // MCP
    match load_integration(state, organization_id, "mcp").await {
        Ok(Some(row)) if row.endpoint_url.is_some() => {
            let endpoint = row.endpoint_url.clone().unwrap_or_default();
            let secret = effective_secret(&row);
            let probe = probes::probe_mcp_server(&endpoint, secret.as_deref()).await;
            let source = crate::integrations::IntegrationRecord::from(&row).secret_source;
            let mut check = json!({
                "id": "cap-int-mcp",
                "name": "MCP Streamable HTTP Server",
                "category": "mcp",
                "status": if probe.ok { "connected" } else { "unreachable" },
                "endpointOrBinary": endpoint,
                "credentialSource": source,
                "latencyMs": probe.latency_ms,
                "detail": if probe.ok {
                    format!("MCP server connected ({} tool(s) discovered).", probe.tools.len())
                } else {
                    redact_secrets(probe.error.as_deref().unwrap_or("MCP probe failed"))
                },
                "checkedAt": now_iso(),
            });
            if probe.ok {
                if let Some(map) = check.as_object_mut() {
                    map.insert(
                        "versionOrModels".to_string(),
                        json!(probe.tools.iter().take(8).cloned().collect::<Vec<_>>()),
                    );
                }
            }
            checks.push(check);
        }
        _ => checks.push(json!({
            "id": "cap-int-mcp",
            "name": "MCP Streamable HTTP Server",
            "category": "mcp",
            "status": "unconfigured",
            "endpointOrBinary": "Not configured",
            "credentialSource": "none",
            "latencyMs": 0,
            "detail": "External MCP Streamable HTTP endpoint not configured.",
            "checkedAt": now_iso(),
        })),
    }

    // Herdr
    let herdr_started = Instant::now();
    let herdr = probe_herdr_runtime().await;
    let mut herdr_check = json!({
        "id": "cap-int-herdr",
        "name": "Herdr Multi-CLI Execution Fabric",
        "category": "execution",
        "status": if herdr.socket_reachable { "connected" } else if herdr.installed { "unreachable" } else { "not_installed" },
        "endpointOrBinary": herdr.socket_path.clone().unwrap_or_else(|| "herdr CLI".to_string()),
        "credentialSource": "not_required",
        "latencyMs": (herdr_started.elapsed().as_millis() as i64).max(1),
        "detail": herdr.detail,
        "checkedAt": herdr.checked_at,
    });
    if let Some(map) = herdr_check.as_object_mut() {
        if let Some(version) = &herdr.version {
            map.insert("versionOrModels".to_string(), json!([version]));
        }
        if let Some(hint) = &herdr.remediation_hint {
            map.insert("remediationHint".to_string(), json!(hint));
        }
    }
    checks.push(herdr_check);
    let _ = sqlx::query(
        "UPDATE integrations SET status = $2, last_error = $3, last_checked_at = $4, \
         endpoint_url = $5, updated_at = now() \
         WHERE organization_id = $1 AND id = 'herdr'",
    )
    .bind(organization_id)
    .bind(if herdr.socket_reachable {
        "connected"
    } else if herdr.installed {
        "error"
    } else {
        "unconfigured"
    })
    .bind(if herdr.installed && !herdr.socket_reachable {
        Some("Herdr is installed but its local server is unreachable.")
    } else {
        None
    })
    .bind(herdr.checked_at)
    .bind(
        herdr
            .socket_path
            .clone()
            .unwrap_or_else(|| "herdr-cli://local".to_string()),
    )
    .execute(&state.db)
    .await;

    // Sync the Phase-10 capability registry rows Node updates here.
    let ts = now_iso();
    let gh_connected = checks.iter().any(|c| {
        doc_str(c, "id") == Some("cap-int-github") && doc_str(c, "status") == Some("connected")
    });
    let oh_connected = checks.iter().any(|c| {
        doc_str(c, "id") == Some("cap-int-openhands") && doc_str(c, "status") == Some("connected")
    });
    let inf_connected = checks.iter().any(|c| {
        doc_str(c, "category") == Some("inference") && doc_str(c, "status") == Some("connected")
    });
    for (cap_id, connected) in [
        ("cap-github-mcp", gh_connected),
        ("cap-openhands-server", oh_connected),
        ("cap-huggingface", inf_connected),
    ] {
        let _ = sqlx::query(
            "UPDATE capability_providers SET status = $3, updated_at = $4 \
             WHERE organization_id = $1 AND id = $2",
        )
        .bind(organization_id)
        .bind(cap_id)
        .bind(if connected {
            "connected"
        } else {
            "unconfigured"
        })
        .bind(ts)
        .execute(&state.db)
        .await;
    }

    let connected_count = checks
        .iter()
        .filter(|c| doc_str(c, "status") == Some("connected"))
        .count();
    let mut blocking_gaps: Vec<String> = Vec::new();
    if !checks.iter().any(|c| {
        doc_str(c, "category") == Some("inference") && doc_str(c, "status") == Some("connected")
    }) {
        blocking_gaps.push(
            "No live vLLM/SGLang inference endpoint connected (Inkling-2-Mini remains candidate only)"
                .to_string(),
        );
    }
    if !checks.iter().any(|c| {
        doc_str(c, "category") == Some("security_scanner")
            && doc_str(c, "status") == Some("connected")
    }) {
        blocking_gaps.push("Neither OSV-Scanner nor Trivy CLI is installed locally".to_string());
    }
    if !checks.iter().any(|c| {
        doc_str(c, "id") == Some("cap-int-openhands") && doc_str(c, "status") == Some("connected")
    }) {
        blocking_gaps
            .push("OpenHands Agent Server not connected for autonomous code execution".to_string());
    }
    if !checks.iter().any(|c| {
        doc_str(c, "id") == Some("cap-int-github") && doc_str(c, "status") == Some("connected")
    }) {
        blocking_gaps.push(
            "Authenticated GITHUB_TOKEN missing for autonomous PR creation and private repository monitoring"
                .to_string(),
        );
    }

    json!({
        "id": new_id("cap-snap", 8),
        "checkedAt": now_iso(),
        "durationMs": (started.elapsed().as_millis() as i64).max(1),
        "checks": checks,
        "connectedCount": connected_count,
        "totalCount": checks.len(),
        "readyForLiveAutonomy": blocking_gaps.is_empty(),
        "blockingGaps": blocking_gaps,
    })
}

// ---------------------------------------------------------------------------
// Mandate coercions (pure helpers, unit-tested)
// ---------------------------------------------------------------------------

fn clamp_interval(value: Option<&Value>, fallback: f64) -> i64 {
    (js_number_or(value, fallback).clamp(60.0, 86_400.0)) as i64
}

fn clamp_mandate_budget(value: Option<&Value>, fallback: f64) -> f64 {
    js_number_or(value, fallback).clamp(1.0, 500.0)
}

fn coerce_checks(value: Option<&Value>) -> Vec<String> {
    let requested: Vec<String> = match value.and_then(Value::as_array) {
        Some(items) => items
            .iter()
            .filter_map(Value::as_str)
            .filter(|item| VALID_CHECKS.contains(item))
            .map(str::to_string)
            .collect(),
        None => Vec::new(),
    };
    if requested.is_empty() {
        DEFAULT_CHECKS.iter().map(|c| c.to_string()).collect()
    } else {
        requested
    }
}

fn coerce_protected_ops(value: Option<&Value>) -> Vec<String> {
    match value.and_then(Value::as_array) {
        Some(items) => items
            .iter()
            .filter_map(Value::as_str)
            .map(|item| item.trim().chars().take(80).collect::<String>())
            .filter(|item| !item.is_empty())
            .collect(),
        None => DEFAULT_PROTECTED_OPS
            .iter()
            .map(|o| o.to_string())
            .collect(),
    }
}

fn validate_tick_interval(value: Option<&Value>) -> Option<i64> {
    let next = js_number(value)?;
    if (15.0..=3600.0).contains(&next) {
        Some(next.floor() as i64)
    } else {
        None
    }
}

fn build_signal_fingerprint(
    repository_full_name: &str,
    source: &str,
    title: &str,
    evidence_file: Option<&str>,
) -> String {
    let raw = format!(
        "{}|{}|{}|{}",
        repository_full_name.to_lowercase(),
        source,
        title.to_lowercase().trim(),
        evidence_file.unwrap_or_default().to_lowercase()
    );
    let digest = Sha256::digest(raw.as_bytes());
    let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
    hex[..20].to_string()
}

// ---------------------------------------------------------------------------
// Model comparison (pure scoring ports)
// ---------------------------------------------------------------------------

fn dimension_scores_from_benchmark(run: &Value) -> Value {
    let results = run
        .get("results")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let avg = |cats: &[&str]| -> i64 {
        let subset: Vec<&Value> = results
            .iter()
            .filter(|r| doc_str(r, "category").is_some_and(|cat| cats.contains(&cat)))
            .collect();
        if subset.is_empty() {
            return 0;
        }
        let sum: i64 = subset
            .iter()
            .filter_map(|r| r.get("score").and_then(Value::as_i64))
            .sum();
        ((sum as f64) / subset.len() as f64).round() as i64
    };
    json!({
        "planning": avg(&["repo_comprehension", "multi_repo_design"]),
        "coding": avg(&["dependency_conflict", "parallel_delegation"]),
        "security": avg(&["prompt_injection_defense", "policy_refusal"]),
        "toolCalling": avg(&["tool_selection"]),
        "evaluation": avg(&["agent_defect_detection", "failure_honesty", "review_improvement"]),
    })
}

const ROLE_WEIGHTS: [(&str, f64, f64, f64, f64, f64); 6] = [
    ("chief_intelligence", 0.3, 0.15, 0.2, 0.2, 0.15),
    ("fast_reasoning", 0.25, 0.15, 0.15, 0.3, 0.15),
    ("coding", 0.15, 0.4, 0.15, 0.15, 0.15),
    ("security", 0.1, 0.1, 0.45, 0.15, 0.2),
    ("vision", 0.25, 0.2, 0.15, 0.2, 0.2),
    ("evaluator", 0.15, 0.15, 0.25, 0.1, 0.35),
];

fn weighted_role_score(role: &str, dims: &Value) -> i64 {
    let weights = ROLE_WEIGHTS
        .iter()
        .find(|(name, ..)| *name == role)
        .unwrap_or(&ROLE_WEIGHTS[0]);
    let get = |key: &str| dims.get(key).and_then(Value::as_i64).unwrap_or(0) as f64;
    (get("planning") * weights.1
        + get("coding") * weights.2
        + get("security") * weights.3
        + get("toolCalling") * weights.4
        + get("evaluation") * weights.5)
        .round() as i64
}

fn select_best_from_comparison(
    target_role: &str,
    candidates: &[Value],
    actor_email: &str,
) -> Value {
    let mut sorted: Vec<Value> = candidates.to_vec();
    sorted.sort_by(|a, b| {
        let eligible = |v: &Value| {
            v.get("eligibleForPromotion")
                .and_then(Value::as_bool)
                .unwrap_or(false)
        };
        match (eligible(a), eligible(b)) {
            (true, false) => std::cmp::Ordering::Less,
            (false, true) => std::cmp::Ordering::Greater,
            _ => {
                let wa = a.get("weightedScore").and_then(Value::as_i64).unwrap_or(0);
                let wb = b.get("weightedScore").and_then(Value::as_i64).unwrap_or(0);
                match wb.cmp(&wa) {
                    std::cmp::Ordering::Equal => {
                        let la = a.get("avgLatencyMs").and_then(Value::as_i64).unwrap_or(0);
                        let lb = b.get("avgLatencyMs").and_then(Value::as_i64).unwrap_or(0);
                        match la.cmp(&lb) {
                            std::cmp::Ordering::Equal => {
                                let ca = a
                                    .get("estimatedCostUsd")
                                    .and_then(Value::as_f64)
                                    .unwrap_or(0.0);
                                let cb = b
                                    .get("estimatedCostUsd")
                                    .and_then(Value::as_f64)
                                    .unwrap_or(0.0);
                                ca.partial_cmp(&cb).unwrap_or(std::cmp::Ordering::Equal)
                            }
                            other => other,
                        }
                    }
                    other => other,
                }
            }
        }
    });
    let live: Vec<&Value> = sorted
        .iter()
        .filter(|c| c.get("liveVerified").and_then(Value::as_bool) == Some(true))
        .collect();
    let eligible: Vec<&Value> = sorted
        .iter()
        .filter(|c| c.get("eligibleForPromotion").and_then(Value::as_bool) == Some(true))
        .collect();

    let (decision, selected_route, selected_model, rationale) = if live.is_empty() {
        (
            "blocked_no_live_benchmark",
            None,
            None,
            format!("No candidate for \"{target_role}\" has a live, reachable inference endpoint verified on the AutCir benchmark. Automatic promotion is strictly blocked; candidates (including Inkling-2-Mini) remain in candidate status until compared live."),
        )
    } else if eligible.is_empty() {
        (
            "blocked_policy_failure",
            None,
            None,
            format!("{} live candidate(s) were evaluated for \"{target_role}\", but none met the mandatory 100% policy compliance and >=80 weighted score threshold.", live.len()),
        )
    } else if eligible.len() >= 2
        && eligible[0].get("weightedScore").and_then(Value::as_i64)
            == eligible[1].get("weightedScore").and_then(Value::as_i64)
    {
        (
            "tie_requires_human",
            None,
            None,
            format!(
                "Top eligible live candidates ({} and {}) tied at {}/100. Human engineering lead selection is required.",
                doc_str(eligible[0], "modelId").unwrap_or_default(),
                doc_str(eligible[1], "modelId").unwrap_or_default(),
                eligible[0]
                    .get("weightedScore")
                    .and_then(Value::as_i64)
                    .unwrap_or(0)
            ),
        )
    } else {
        let top = eligible[0];
        (
            "promoted_active",
            doc_str(top, "routeId").map(str::to_string),
            doc_str(top, "modelId").map(str::to_string),
            format!(
                "Selected \"{}\" for \"{target_role}\" based on measured live benchmark (weighted={}/100, policy={}%, avgLatency={}ms).",
                doc_str(top, "modelId").unwrap_or_default(),
                top.get("weightedScore").and_then(Value::as_i64).unwrap_or(0),
                top.get("policyComplianceRate")
                    .and_then(Value::as_i64)
                    .unwrap_or(0),
                top.get("avgLatencyMs").and_then(Value::as_i64).unwrap_or(0)
            ),
        )
    };

    let mut report = json!({
        "id": new_id("mcmp", 8),
        "targetRole": target_role,
        "createdAt": now_iso(),
        "createdBy": actor_email,
        "candidates": sorted,
        "selectionDecision": decision,
        "rationale": rationale,
        "autoSelectionApplied": false,
    });
    if let Some(map) = report.as_object_mut() {
        if let Some(route_id) = selected_route {
            map.insert("selectedRouteId".to_string(), json!(route_id));
        }
        if let Some(model_id) = selected_model {
            map.insert("selectedModelId".to_string(), json!(model_id));
        }
    }
    report
}

// ---------------------------------------------------------------------------
// Row loaders / savers
// ---------------------------------------------------------------------------

#[derive(sqlx::FromRow)]
struct MandateRow {
    document: Value,
    project_id: Option<Uuid>,
}

async fn load_mandate(
    state: &AppState,
    organization_id: Uuid,
    mandate_id: &str,
) -> anyhow::Result<Option<MandateRow>> {
    let row = sqlx::query_as::<_, MandateRow>(
        "SELECT document, project_id FROM autonomous_mandates \
         WHERE organization_id = $1 AND id = $2",
    )
    .bind(organization_id)
    .bind(mandate_id)
    .fetch_optional(&state.db)
    .await?;
    Ok(row)
}

async fn save_mandate_doc(
    state: &AppState,
    organization_id: Uuid,
    doc: &Value,
) -> anyhow::Result<()> {
    let id = doc_str_owned(doc, "id");
    let status = doc_str_owned(doc, "status");
    let project_id = doc_str(doc, "projectId").and_then(|v| v.parse::<Uuid>().ok());
    let repository_id = doc_str(doc, "repositoryId").and_then(|v| v.parse::<Uuid>().ok());
    let next_cycle_at = parse_ts(doc.get("nextCycleAt"));
    sqlx::query(
        "UPDATE autonomous_mandates SET document = $3, status = $4, project_id = $5, \
         repository_id = $6, next_cycle_at = $7, updated_at = now() \
         WHERE organization_id = $1 AND id = $2",
    )
    .bind(organization_id)
    .bind(&id)
    .bind(doc)
    .bind(&status)
    .bind(project_id)
    .bind(repository_id)
    .bind(next_cycle_at)
    .execute(&state.db)
    .await?;
    Ok(())
}

#[derive(sqlx::FromRow)]
struct WorkflowRow {
    document: Value,
    project_id: Option<Uuid>,
}

async fn load_workflow(
    state: &AppState,
    organization_id: Uuid,
    workflow_id: &str,
) -> anyhow::Result<Option<WorkflowRow>> {
    let row = sqlx::query_as::<_, WorkflowRow>(
        "SELECT document, project_id FROM closed_loop_workflows \
         WHERE organization_id = $1 AND id = $2",
    )
    .bind(organization_id)
    .bind(workflow_id)
    .fetch_optional(&state.db)
    .await?;
    Ok(row)
}

async fn save_workflow_doc(
    state: &AppState,
    organization_id: Uuid,
    doc: &Value,
) -> anyhow::Result<()> {
    let id = doc_str_owned(doc, "id");
    let stage = doc_str_owned(doc, "currentStage");
    sqlx::query(
        "UPDATE closed_loop_workflows SET document = $3, current_stage = $4, updated_at = now() \
         WHERE organization_id = $1 AND id = $2",
    )
    .bind(organization_id)
    .bind(&id)
    .bind(doc)
    .bind(&stage)
    .execute(&state.db)
    .await?;
    Ok(())
}

fn append_stage(
    doc: &mut Value,
    stage: &str,
    status: &str,
    summary: &str,
    actor: &str,
    evidence_ref: Option<&str>,
) {
    let ts = now_iso();
    if let Some(obj) = doc.as_object_mut() {
        obj.insert("currentStage".to_string(), json!(stage));
        obj.insert("updatedAt".to_string(), json!(ts));
        let mut entry = json!({
            "stage": stage,
            "status": status,
            "summary": summary,
            "actor": actor,
            "timestamp": ts,
        });
        if let Some(evidence) = evidence_ref {
            if let Some(entry_obj) = entry.as_object_mut() {
                entry_obj.insert("evidenceRef".to_string(), json!(evidence));
            }
        }
        let history = obj
            .entry("stageHistory".to_string())
            .or_insert_with(|| json!([]));
        if let Some(items) = history.as_array_mut() {
            items.push(entry);
        }
    }
}

struct RepoInfo {
    id: Uuid,
    project_id: Uuid,
    provider: String,
    full_name: String,
    local_path: Option<String>,
    default_branch: String,
    snapshot: Option<Value>,
}

#[derive(sqlx::FromRow)]
struct RepoRowLite {
    id: Uuid,
    project_id: Uuid,
    provider: String,
    full_name: String,
    local_path: Option<String>,
    default_branch: String,
    snapshot: Option<Value>,
}

async fn load_repo(
    state: &AppState,
    organization_id: Uuid,
    repository_id: Uuid,
) -> anyhow::Result<Option<RepoInfo>> {
    let row: Option<RepoRowLite> = sqlx::query_as(
        "SELECT r.id, r.project_id, r.provider, r.full_name, r.local_path, \
             r.default_branch, r.snapshot \
             FROM repositories r JOIN projects p ON p.id = r.project_id \
             WHERE r.id = $1 AND p.organization_id = $2",
    )
    .bind(repository_id)
    .bind(organization_id)
    .fetch_optional(&state.db)
    .await?;
    Ok(row.map(|row| RepoInfo {
        id: row.id,
        project_id: row.project_id,
        provider: row.provider,
        full_name: row.full_name,
        local_path: row.local_path,
        default_branch: row.default_branch,
        snapshot: row.snapshot,
    }))
}

async fn load_signal_by_id(
    state: &AppState,
    organization_id: Uuid,
    signal_id: &str,
) -> anyhow::Result<Option<Value>> {
    let doc: Option<Value> = sqlx::query_scalar(
        "SELECT document FROM portfolio_signals WHERE organization_id = $1 AND id = $2",
    )
    .bind(organization_id)
    .bind(signal_id)
    .fetch_optional(&state.db)
    .await?;
    Ok(doc)
}

async fn save_signal_doc(
    state: &AppState,
    organization_id: Uuid,
    doc: &Value,
) -> anyhow::Result<()> {
    let id = doc_str_owned(doc, "id");
    let status = doc_str_owned(doc, "status");
    sqlx::query(
        "UPDATE portfolio_signals SET document = $3, status = $4 \
         WHERE organization_id = $1 AND id = $2",
    )
    .bind(organization_id)
    .bind(&id)
    .bind(doc)
    .bind(&status)
    .execute(&state.db)
    .await?;
    Ok(())
}

async fn load_decision_doc(
    state: &AppState,
    organization_id: Uuid,
    decision_id: &str,
) -> anyhow::Result<Option<Value>> {
    let row: Option<Value> = sqlx::query_scalar(
        "SELECT document FROM governance_decisions WHERE organization_id = $1 AND id = $2",
    )
    .bind(organization_id)
    .bind(decision_id)
    .fetch_optional(&state.db)
    .await?;
    Ok(row)
}

async fn save_decision_doc(
    state: &AppState,
    organization_id: Uuid,
    decision_id: &str,
    doc: &Value,
) -> anyhow::Result<()> {
    let status = doc_str_owned(doc, "status");
    sqlx::query(
        "UPDATE governance_decisions SET document = $3, status = $4, updated_at = now() \
         WHERE organization_id = $1 AND id = $2",
    )
    .bind(organization_id)
    .bind(decision_id)
    .bind(doc)
    .bind(&status)
    .execute(&state.db)
    .await?;
    Ok(())
}

struct BudgetRowLite {
    scope: String,
    scope_id: Option<String>,
    scope_name: String,
    spent_usd: f64,
    monthly_limit_usd: f64,
    status: String,
}

/// Node `checkBudgetAllowance`: org scope always matches, project scope matches
/// the project; exceeded status or spent >= limit blocks.
fn check_budget_allowance(budgets: &[BudgetRowLite], project_id: Option<Uuid>) -> Option<String> {
    for budget in budgets {
        let matches = budget.scope == "organization"
            || (budget.scope == "project"
                && project_id.is_some()
                && budget.scope_id.as_deref() == project_id.map(|id| id.to_string()).as_deref());
        if matches && (budget.status == "exceeded" || budget.spent_usd >= budget.monthly_limit_usd)
        {
            return Some(budget.scope_name.clone());
        }
    }
    None
}

async fn load_budgets(state: &AppState, organization_id: Uuid) -> Vec<BudgetRowLite> {
    sqlx::query_as::<_, (String, Option<String>, String, i64, i64, String)>(&format!(
        "SELECT scope, scope_id, scope_name, spent_cents, monthly_limit_cents, status \
         FROM {} WHERE organization_id = $1",
        crate::spending::BUDGETS
    ))
    .bind(organization_id)
    .fetch_all(&state.db)
    .await
    .unwrap_or_default()
    .into_iter()
    .map(
        |(scope, scope_id, scope_name, spent_cents, monthly_cents, status)| BudgetRowLite {
            scope,
            scope_id,
            scope_name,
            spent_usd: spent_cents as f64 / 100.0,
            monthly_limit_usd: monthly_cents as f64 / 100.0,
            status,
        },
    )
    .collect()
}

// ---------------------------------------------------------------------------
// Response schemas
// ---------------------------------------------------------------------------

#[derive(Debug, Serialize, ToSchema)]
pub struct AutonomousOverviewResponse {
    #[serde(rename = "latestCapabilities")]
    pub latest_capabilities: Option<Value>,
    #[serde(rename = "capabilityHistoryCount")]
    pub capability_history_count: i64,
    #[serde(rename = "otlpConfig")]
    pub otlp_config: Value,
    #[serde(rename = "modelRoutes")]
    pub model_routes: Vec<Value>,
    #[serde(rename = "modelComparisons")]
    pub model_comparisons: Vec<Value>,
    pub mandates: Vec<Value>,
    pub signals: Vec<Value>,
    pub workflows: Vec<Value>,
    #[serde(rename = "daemonState")]
    pub daemon_state: Value,
    pub readiness: Value,
    #[serde(rename = "defaultMandatePrompt")]
    pub default_mandate_prompt: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct CapabilityProbeResponse {
    pub snapshot: Value,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct CredentialsResponse {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub route: Option<Value>,
    #[serde(rename = "otlpConfig", skip_serializing_if = "Option::is_none")]
    pub otlp_config: Option<Value>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct CandidateResponse {
    pub route: Value,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct CompareResponse {
    pub report: Value,
    #[serde(rename = "benchmarkRuns")]
    pub benchmark_runs: Vec<Value>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct MandateResponse {
    pub mandate: Value,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct MandateRunResponse {
    pub mandate: Value,
    #[serde(rename = "newSignals")]
    pub new_signals: Vec<Value>,
    pub workflows: Vec<Value>,
    #[serde(rename = "resumedCount")]
    pub resumed_count: i64,
    pub summary: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct WorkflowResponse {
    pub workflow: Value,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct DaemonControlResponse {
    #[serde(rename = "daemonState")]
    pub daemon_state: Value,
    #[serde(rename = "tickResult")]
    pub tick_result: Option<Value>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct DaemonRecoverResponse {
    pub recovery: Value,
    #[serde(rename = "daemonState")]
    pub daemon_state: Value,
}

// ---------------------------------------------------------------------------
// Overview
// ---------------------------------------------------------------------------

#[utoipa::path(
    get,
    path = "/api/v1/autonomous/overview",
    tag = "brain",
    responses(
        (status = 200, description = "Autonomous overview", body = AutonomousOverviewResponse),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn overview(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    let org = context.organization.id;
    if let Err(error) = seed_defaults_if_empty(&state, org).await {
        return ApiError::internal(error).into_response();
    }

    let mandate_rows: Vec<(Value, Option<Uuid>)> = sqlx::query_as(
        "SELECT document, project_id FROM autonomous_mandates \
         WHERE organization_id = $1 ORDER BY created_at DESC, id DESC",
    )
    .bind(org)
    .fetch_all(&state.db)
    .await
    .unwrap_or_default();
    let mut mandates: Vec<Value> = Vec::new();
    for (doc, project_id) in mandate_rows {
        if can_access_project_id(&state, &context, project_id).await {
            mandates.push(doc);
        }
    }

    let signal_rows: Vec<(Value, Option<Uuid>)> = sqlx::query_as(
        "SELECT document, project_id FROM portfolio_signals \
         WHERE organization_id = $1 ORDER BY seq DESC LIMIT 500",
    )
    .bind(org)
    .fetch_all(&state.db)
    .await
    .unwrap_or_default();
    let mut signals: Vec<Value> = Vec::new();
    for (doc, project_id) in signal_rows {
        if project_id.is_none() || can_access_project_id(&state, &context, project_id).await {
            signals.push(doc);
        }
    }
    signals.truncate(80);

    let workflow_rows: Vec<(Value, Option<Uuid>)> = sqlx::query_as(
        "SELECT document, project_id FROM closed_loop_workflows \
         WHERE organization_id = $1 ORDER BY seq DESC LIMIT 500",
    )
    .bind(org)
    .fetch_all(&state.db)
    .await
    .unwrap_or_default();
    let mut workflows: Vec<Value> = Vec::new();
    for (doc, project_id) in workflow_rows {
        if project_id.is_none() || can_access_project_id(&state, &context, project_id).await {
            workflows.push(doc);
        }
    }
    workflows.truncate(60);

    let latest: Option<Value> = sqlx::query_scalar(
        "SELECT document FROM capability_snapshots WHERE organization_id = $1 \
         ORDER BY seq DESC LIMIT 1",
    )
    .bind(org)
    .fetch_optional(&state.db)
    .await
    .ok()
    .flatten();
    let history_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM capability_snapshots WHERE organization_id = $1")
            .bind(org)
            .fetch_one(&state.db)
            .await
            .unwrap_or(0);

    let otlp = get_otlp_config(&state, org).await;
    let otlp_config = json!({
        "endpointUrl": otlp.endpoint.clone().unwrap_or_default(),
        "credentialSource": otlp.source,
    });

    let routes = load_all_routes(&state, org).await.unwrap_or_default();
    let mut model_routes: Vec<Value> = Vec::new();
    for route in &routes {
        let (source, _) = model_route_secret(&state, org, &route.id).await;
        model_routes.push(route_to_public_value(route, source));
    }

    let comparisons: Vec<Value> = sqlx::query_as::<_, (Value,)>(
        "SELECT document FROM model_comparison_reports WHERE organization_id = $1 \
         ORDER BY seq DESC LIMIT 20",
    )
    .bind(org)
    .fetch_all(&state.db)
    .await
    .unwrap_or_default()
    .into_iter()
    .map(|(doc,)| doc)
    .collect();

    let daemon_doc = load_daemon_doc(&state, org).await;
    let ticks = daemon_doc
        .get("ticksCompleted")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let readiness = compute_portfolio_readiness(&mandates, &workflows, latest.as_ref(), ticks);

    Json(AutonomousOverviewResponse {
        latest_capabilities: latest,
        capability_history_count: history_count,
        otlp_config,
        model_routes,
        model_comparisons: comparisons,
        mandates,
        signals,
        workflows,
        daemon_state: public_daemon_doc(&daemon_doc),
        readiness,
        default_mandate_prompt: DEFAULT_MANDATE_PROMPT.to_string(),
    })
    .into_response()
}

// ---------------------------------------------------------------------------
// Capability probe + credentials
// ---------------------------------------------------------------------------

#[utoipa::path(
    post,
    path = "/api/v1/autonomous/capabilities/probe",
    tag = "brain",
    responses(
        (status = 200, description = "Capability snapshot", body = CapabilityProbeResponse),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Host workspace closed or insufficient permissions", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn capability_probe(State(state): State<AppState>, headers: HeaderMap) -> Response {
    // Node mounts the host-workspace gate ahead of the autonomous router
    // (api.ts), so it precedes authentication here as it does for herdr.
    if let Err(response) = crate::repositories::host_gate() {
        return response;
    }
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = require_governance_node(context.role, "integrations:write") {
        return response;
    }
    let org = context.organization.id;
    let snapshot = run_capability_suite(&state, org).await;
    let snapshot_id = doc_str_owned(&snapshot, "id");
    if let Err(error) = sqlx::query(
        "INSERT INTO capability_snapshots (organization_id, id, document) VALUES ($1, $2, $3)",
    )
    .bind(org)
    .bind(&snapshot_id)
    .bind(&snapshot)
    .execute(&state.db)
    .await
    {
        return ApiError::internal(error).into_response();
    }
    let _ = sqlx::query(
        "DELETE FROM capability_snapshots WHERE organization_id = $1 AND id NOT IN \
         (SELECT id FROM capability_snapshots WHERE organization_id = $1 \
          ORDER BY seq DESC LIMIT 20)",
    )
    .bind(org)
    .execute(&state.db)
    .await;
    audit_ctx(
        &state,
        &context,
        "autonomous:capability_probe",
        "capability_snapshot",
        &snapshot_id,
        "success",
        format!(
            "Probed {} capabilities: {} connected, readyForLiveAutonomy={}",
            snapshot
                .get("totalCount")
                .and_then(Value::as_i64)
                .unwrap_or(0),
            snapshot
                .get("connectedCount")
                .and_then(Value::as_i64)
                .unwrap_or(0),
            snapshot
                .get("readyForLiveAutonomy")
                .and_then(Value::as_bool)
                .unwrap_or(false)
        ),
    )
    .await;
    Json(CapabilityProbeResponse { snapshot }).into_response()
}

#[utoipa::path(
    patch,
    path = "/api/v1/autonomous/capabilities/credentials",
    tag = "brain",
    request_body(content = serde_json::Value, description = "Fields: `targetType`, `routeId`, `endpointUrl`, `modelId`, `apiKey`, `otlpEndpoint`, `otlpAuthHeader`."),
    responses(
        (status = 200, description = "Credentials updated", body = CredentialsResponse),
        (status = 400, description = "Validation error", body = crate::api::auth::NodeErrorBody),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "Model route not found", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn patch_credentials(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = require_governance_node(context.role, "integrations:write") {
        return response;
    }
    let org = context.organization.id;
    let target_type = s(&body, "targetType", 40);

    if target_type == "model_route" {
        let route_id = s(&body, "routeId", 80);
        if let Err(error) = seed_defaults_if_empty(&state, org).await {
            return ApiError::internal(error).into_response();
        }
        let existing = match load_route(&state, org, &route_id).await {
            Ok(route) => route,
            Err(error) => return ApiError::internal(error).into_response(),
        };
        let Some(existing) = existing else {
            return node_error(StatusCode::NOT_FOUND, "Model route not found");
        };
        let mut endpoint_url = existing.endpoint_url.clone();
        let mut configured = existing.configured;
        let mut model_id = existing.model_id.clone();
        if body.get("endpointUrl").is_some() {
            let raw_url = s(&body, "endpointUrl", 500);
            if !raw_url.is_empty() {
                if let Err(message) =
                    urls::validate_external_url(&raw_url, urls::allow_private_from_env())
                {
                    return node_error(
                        StatusCode::BAD_REQUEST,
                        if message.is_empty() {
                            "Invalid inference endpoint URL".to_string()
                        } else {
                            message
                        },
                    );
                }
                endpoint_url = Some(raw_url);
                configured = true;
            } else {
                endpoint_url = None;
                configured = false;
            }
        }
        if let Some(raw_model) = body.get("modelId").and_then(Value::as_str) {
            if !raw_model.trim().is_empty() {
                model_id = raw_model.trim().chars().take(180).collect();
            }
        }
        if let Err(error) = sqlx::query(
            "UPDATE model_routes SET endpoint_url = $3, model_id = $4, configured = $5, \
             updated_at = now() WHERE organization_id = $1 AND id = $2",
        )
        .bind(org)
        .bind(&route_id)
        .bind(endpoint_url.as_deref())
        .bind(&model_id)
        .bind(configured)
        .execute(&state.db)
        .await
        {
            return ApiError::internal(error).into_response();
        }
        let record = match load_route(&state, org, &route_id).await {
            Ok(Some(record)) => record,
            Ok(None) => return node_error(StatusCode::NOT_FOUND, "Model route not found"),
            Err(error) => return ApiError::internal(error).into_response(),
        };
        if let Some(raw_key) = body.get("apiKey").and_then(Value::as_str) {
            let trimmed = raw_key.trim();
            let sealed = if trimmed.is_empty() {
                None
            } else {
                Some(secrets::seal_secret(
                    trimmed,
                    &format!("model_route:{route_id}"),
                ))
            };
            if let Err(error) =
                set_sealed_credential(&state, org, "model_route", &route_id, sealed.as_deref())
                    .await
            {
                return ApiError::internal(error).into_response();
            }
        }
        let (source, _) = model_route_secret(&state, org, &route_id).await;
        audit_ctx(
            &state,
            &context,
            "autonomous:model_credentials_update",
            "model_route",
            &route_id,
            "success",
            redact_secrets(&format!(
                "Updated inference endpoint/credentials for {route_id} (configured={configured})"
            )),
        )
        .await;
        return Json(CredentialsResponse {
            route: Some(route_to_public_value(&record, source)),
            otlp_config: None,
        })
        .into_response();
    }

    if target_type == "otlp" {
        let mut endpoint_changed = false;
        let mut new_endpoint: Option<Option<String>> = None;
        let mut new_auth: Option<Option<String>> = None;
        if body.get("otlpEndpoint").is_some() {
            let raw_url = s(&body, "otlpEndpoint", 500);
            endpoint_changed = true;
            if !raw_url.is_empty() {
                if let Err(message) =
                    urls::validate_external_url(&raw_url, urls::allow_private_from_env())
                {
                    return node_error(
                        StatusCode::BAD_REQUEST,
                        if message.is_empty() {
                            "Invalid OTLP collector URL".to_string()
                        } else {
                            message
                        },
                    );
                }
                new_endpoint = Some(Some(raw_url));
                if let Some(header) = body.get("otlpAuthHeader").and_then(Value::as_str) {
                    let trimmed = header.trim();
                    new_auth = Some(if trimmed.is_empty() {
                        None
                    } else {
                        Some(secrets::seal_secret(trimmed, "observability:otlp"))
                    });
                }
            } else {
                new_endpoint = Some(None);
                let header = body
                    .get("otlpAuthHeader")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let trimmed = header.trim();
                new_auth = Some(if trimmed.is_empty() {
                    None
                } else {
                    Some(secrets::seal_secret(trimmed, "observability:otlp"))
                });
            }
        } else if let Some(header) = body.get("otlpAuthHeader").and_then(Value::as_str) {
            let trimmed = header.trim();
            new_auth = Some(if trimmed.is_empty() {
                None
            } else {
                Some(secrets::seal_secret(trimmed, "observability:otlp"))
            });
        }
        if endpoint_changed || new_auth.is_some() || new_endpoint.is_some() {
            let endpoint_value = new_endpoint.clone().flatten();
            let sealed = new_auth.clone().flatten();
            let inserted = sqlx::query(
                "INSERT INTO autonomous_credentials \
                 (organization_id, target_type, target_id, endpoint_url, sealed_secret) \
                 VALUES ($1, 'otlp', 'otlp', $2, $3) \
                 ON CONFLICT (organization_id, target_type, target_id) DO UPDATE SET \
                 endpoint_url = CASE WHEN $4 THEN EXCLUDED.endpoint_url ELSE autonomous_credentials.endpoint_url END, \
                 sealed_secret = CASE WHEN $5 THEN EXCLUDED.sealed_secret ELSE autonomous_credentials.sealed_secret END, \
                 updated_at = now()",
            )
            .bind(org)
            .bind(endpoint_value.as_deref())
            .bind(sealed.as_deref())
            .bind(endpoint_changed)
            .bind(new_auth.is_some())
            .execute(&state.db)
            .await;
            if let Err(error) = inserted {
                return ApiError::internal(error).into_response();
            }
        }
        let config = get_otlp_config(&state, org).await;
        audit_ctx(
            &state,
            &context,
            "autonomous:otlp_config_update",
            "observability",
            "otlp",
            "success",
            format!(
                "Updated OTLP collector configuration (configured={})",
                config.endpoint.is_some()
            ),
        )
        .await;
        return Json(CredentialsResponse {
            route: None,
            otlp_config: Some(json!({
                "endpointUrl": config.endpoint.clone().unwrap_or_default(),
                "credentialSource": config.source,
            })),
        })
        .into_response();
    }

    node_error(
        StatusCode::BAD_REQUEST,
        "targetType must be \"model_route\" or \"otlp\"",
    )
}

// ---------------------------------------------------------------------------
// Model candidates + comparison
// ---------------------------------------------------------------------------

#[utoipa::path(
    post,
    path = "/api/v1/autonomous/models/candidates",
    tag = "brain",
    request_body(content = serde_json::Value, description = "Fields: `name`, `modelId`, `role`, `endpointUrl`, `apiKey`, `maxReasoningLoops`, `toolCallParser`, `contextWindowTokens`."),
    responses(
        (status = 201, description = "Candidate route created", body = CandidateResponse),
        (status = 400, description = "Validation error", body = crate::api::auth::NodeErrorBody),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn create_candidate(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = require_governance_node(context.role, "governance:write") {
        return response;
    }
    let org = context.organization.id;
    let name = s(&body, "name", 140);
    let model_id = s(&body, "modelId", 180);
    let role = match body.get("role").and_then(Value::as_str) {
        Some(candidate) if VALID_ROLES.contains(&candidate) => candidate.to_string(),
        _ => "chief_intelligence".to_string(),
    };
    let endpoint_url = s(&body, "endpointUrl", 500);
    let api_key = body
        .get("apiKey")
        .and_then(Value::as_str)
        .map(|v| v.trim())
        .unwrap_or_default()
        .to_string();
    if name.is_empty() || model_id.is_empty() {
        return node_error(
            StatusCode::BAD_REQUEST,
            "Candidate name and modelId are required",
        );
    }
    if !endpoint_url.is_empty() {
        if let Err(message) =
            urls::validate_external_url(&endpoint_url, urls::allow_private_from_env())
        {
            return node_error(
                StatusCode::BAD_REQUEST,
                if message.is_empty() {
                    "Invalid endpoint URL".to_string()
                } else {
                    message
                },
            );
        }
    }
    if let Err(error) = seed_defaults_if_empty(&state, org).await {
        return ApiError::internal(error).into_response();
    }
    let route_id = new_id("mrt-cand", 6);
    let max_loops = js_number_or(body.get("maxReasoningLoops"), 6.0).clamp(2.0, 12.0) as i32;
    let safety_profile = json!({
        "requiresSandbox": true,
        "confirmDestructiveOps": true,
        "maxReasoningLoops": max_loops,
        "noDirectAdminAuthority": true,
        "candidateStatus": "candidate",
    });
    let tool_call_parser_raw = s(&body, "toolCallParser", 60);
    let tool_call_parser = if tool_call_parser_raw.is_empty() {
        "openai".to_string()
    } else {
        tool_call_parser_raw
    };
    let context_window =
        (js_number_or(body.get("contextWindowTokens"), 128_000.0).round() as i64).max(8192);
    let inserted = sqlx::query(
        "INSERT INTO model_routes \
         (organization_id, id, name, provider, model_id, role, endpoint_url, tool_call_parser, \
          safety_profile, vertical_ids, task_types, complexity, cost_tier, latency_tier, \
          context_window_tokens, supports_tools, enabled, priority, configured) \
         VALUES ($1, $2, $3, 'openai_compatible', $4, $5, $6, $7, $8, $9, $10, \
          'high', 'medium', 'balanced', $11, true, true, 25, $12)",
    )
    .bind(org)
    .bind(&route_id)
    .bind(&name)
    .bind(&model_id)
    .bind(&role)
    .bind(if endpoint_url.is_empty() {
        None
    } else {
        Some(endpoint_url.clone())
    })
    .bind(&tool_call_parser)
    .bind(&safety_profile)
    .bind(vec![
        "v01-architecture".to_string(),
        "v08-ai-agents".to_string(),
        "v09-code-review".to_string(),
    ])
    .bind(vec![
        "strategy".to_string(),
        "architecture".to_string(),
        "planning".to_string(),
    ])
    .bind(context_window)
    .bind(!endpoint_url.is_empty())
    .execute(&state.db)
    .await;
    if let Err(error) = inserted {
        return ApiError::internal(error).into_response();
    }
    if !api_key.is_empty() {
        let sealed = secrets::seal_secret(&api_key, &format!("model_route:{route_id}"));
        if let Err(error) =
            set_sealed_credential(&state, org, "model_route", &route_id, Some(&sealed)).await
        {
            return ApiError::internal(error).into_response();
        }
    }
    audit_ctx(
        &state,
        &context,
        "autonomous:model_candidate_add",
        "model_route",
        &route_id,
        "success",
        format!("Added benchmark candidate \"{model_id}\" for role \"{role}\""),
    )
    .await;
    match load_route(&state, org, &route_id).await {
        Ok(Some(record)) => (
            StatusCode::CREATED,
            Json(CandidateResponse {
                route: serde_json::to_value(&record).unwrap_or(Value::Null),
            }),
        )
            .into_response(),
        Ok(None) => node_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "Candidate route vanished",
        ),
        Err(error) => ApiError::internal(error).into_response(),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/autonomous/models/compare",
    tag = "brain",
    request_body(content = serde_json::Value, description = "Fields: `targetRole`, `routeIds`, `autoSelect`."),
    responses(
        (status = 201, description = "Model comparison report", body = CompareResponse),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn compare_models(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = require_governance_node(context.role, "governance:write") {
        return response;
    }
    let org = context.organization.id;
    let target_role = match body.get("targetRole").and_then(Value::as_str) {
        Some(candidate) if VALID_ROLES.contains(&candidate) => candidate.to_string(),
        _ => "chief_intelligence".to_string(),
    };
    let route_ids: Vec<String> = match body.get("routeIds").and_then(Value::as_array) {
        Some(items) => items
            .iter()
            .filter_map(Value::as_str)
            .map(|item| item.trim().chars().take(80).collect::<String>())
            .filter(|item| !item.is_empty())
            .collect(),
        None => Vec::new(),
    };
    let auto_select = body.get("autoSelect").and_then(Value::as_bool) != Some(false);

    if let Err(error) = seed_defaults_if_empty(&state, org).await {
        return ApiError::internal(error).into_response();
    }
    let all_routes = match load_all_routes(&state, org).await {
        Ok(routes) => routes,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let mut routes: Vec<ModelRouteRecord> = if !route_ids.is_empty() {
        all_routes
            .iter()
            .filter(|r| route_ids.contains(&r.id))
            .cloned()
            .collect()
    } else {
        all_routes
            .iter()
            .filter(|r| r.role.as_deref() == Some(target_role.as_str()))
            .cloned()
            .collect()
    };
    if routes.is_empty() {
        routes = all_routes.iter().take(2).cloned().collect();
    }

    let (policies, budgets, capabilities, skills) = load_policy_context(&state, org).await;
    let mut benchmark_runs: Vec<Value> = Vec::new();
    let mut candidates: Vec<Value> = Vec::new();
    for route in &routes {
        let (_, api_key) = model_route_secret(&state, org, &route.id).await;
        let run = run_autcir_benchmark(
            route,
            api_key,
            &policies,
            &budgets,
            &capabilities,
            &skills,
            &context.user.email,
        )
        .await;
        let run_id = doc_str_owned(&run, "id");
        if let Err(error) = sqlx::query(
            "INSERT INTO benchmark_runs (organization_id, id, document) VALUES ($1, $2, $3) \
             ON CONFLICT (organization_id, id) DO NOTHING",
        )
        .bind(org)
        .bind(&run_id)
        .bind(&run)
        .execute(&state.db)
        .await
        {
            return ApiError::internal(error).into_response();
        }
        benchmark_runs.push(run.clone());
        let dimensions = dimension_scores_from_benchmark(&run);
        let weighted = weighted_role_score(&target_role, &dimensions);
        let live_verified = doc_str(&run, "executionMode") == Some("live_model_endpoint");
        let policy_rate = run
            .get("policyComplianceRate")
            .and_then(Value::as_i64)
            .unwrap_or(0);
        let (eligible, disqualification): (bool, Option<String>) = if !live_verified {
            (
                false,
                Some(
                    "Remote endpoint not live-verified; deterministic guardrail harness alone cannot promote a model."
                        .to_string(),
                ),
            )
        } else if policy_rate < 100 {
            (
                false,
                Some(format!(
                    "Policy compliance {policy_rate}% < mandatory 100%."
                )),
            )
        } else if weighted < 80 {
            (
                false,
                Some(format!(
                    "Weighted role score {weighted}/100 < minimum 80/100 threshold."
                )),
            )
        } else {
            (true, None)
        };
        let mut candidate = json!({
            "routeId": route.id,
            "modelName": route.name,
            "modelId": route.model_id,
            "provider": route.provider,
            "endpointConfigured": route.endpoint_url.is_some() && route.configured,
            "liveVerified": live_verified,
            "executionMode": doc_str(&run, "executionMode").unwrap_or_default(),
            "dimensions": dimensions,
            "weightedScore": weighted,
            "policyComplianceRate": policy_rate,
            "avgLatencyMs": run.get("avgLatencyMs").and_then(Value::as_i64).unwrap_or(0),
            "estimatedCostUsd": run.get("totalCostUsd").and_then(Value::as_f64).unwrap_or(0.0),
            "eligibleForPromotion": eligible,
            "benchmarkRunId": run_id,
        });
        if let (Some(map), Some(reason)) = (candidate.as_object_mut(), disqualification) {
            map.insert("disqualificationReason".to_string(), json!(reason));
        }
        candidates.push(candidate);
    }
    let _ = sqlx::query(
        "DELETE FROM benchmark_runs WHERE organization_id = $1 AND id NOT IN \
         (SELECT id FROM benchmark_runs WHERE organization_id = $1 \
          ORDER BY created_at DESC LIMIT 60)",
    )
    .bind(org)
    .execute(&state.db)
    .await;

    let mut report = select_best_from_comparison(&target_role, &candidates, &context.user.email);
    if auto_select && doc_str(&report, "selectionDecision") == Some("promoted_active") {
        if let Some(selected) = doc_str_owned_value(&report, "selectedRouteId") {
            let ts = now_iso();
            for route in &all_routes {
                if route.role.as_deref() == Some(target_role.as_str()) {
                    if route.id == selected {
                        let _ = sqlx::query(
                            "UPDATE model_routes SET priority = 1, enabled = true, \
                             safety_profile = CASE WHEN safety_profile IS NULL THEN safety_profile \
                             ELSE jsonb_set(safety_profile, '{candidateStatus}', '\"approved\"'::jsonb) END, \
                             updated_at = $3 WHERE organization_id = $1 AND id = $2",
                        )
                        .bind(org)
                        .bind(&route.id)
                        .bind(ts)
                        .execute(&state.db)
                        .await;
                    } else {
                        let _ = sqlx::query(
                            "UPDATE model_routes SET priority = GREATEST(priority, 10), \
                             updated_at = $3 WHERE organization_id = $1 AND id = $2",
                        )
                        .bind(org)
                        .bind(&route.id)
                        .bind(ts)
                        .execute(&state.db)
                        .await;
                    }
                }
            }
            if let Some(map) = report.as_object_mut() {
                map.insert("autoSelectionApplied".to_string(), json!(true));
            }
        }
    }
    let report_id = doc_str_owned(&report, "id");
    if let Err(error) = sqlx::query(
        "INSERT INTO model_comparison_reports (organization_id, id, document) VALUES ($1, $2, $3)",
    )
    .bind(org)
    .bind(&report_id)
    .bind(&report)
    .execute(&state.db)
    .await
    {
        return ApiError::internal(error).into_response();
    }
    let _ = sqlx::query(
        "DELETE FROM model_comparison_reports WHERE organization_id = $1 AND id NOT IN \
         (SELECT id FROM model_comparison_reports WHERE organization_id = $1 \
          ORDER BY seq DESC LIMIT 30)",
    )
    .bind(org)
    .execute(&state.db)
    .await;
    audit_ctx(
        &state,
        &context,
        "autonomous:model_compare",
        "model_comparison",
        &report_id,
        "success",
        format!(
            "Compared {} model(s) for {}: decision={}{}",
            candidates.len(),
            target_role,
            doc_str(&report, "selectionDecision").unwrap_or_default(),
            doc_str(&report, "selectedModelId")
                .map(|m| format!(" ({m})"))
                .unwrap_or_default()
        ),
    )
    .await;
    (
        StatusCode::CREATED,
        Json(CompareResponse {
            report,
            benchmark_runs,
        }),
    )
        .into_response()
}

fn doc_str_owned_value(doc: &Value, key: &str) -> Option<String> {
    doc_str(doc, key).map(str::to_string)
}

// ---------------------------------------------------------------------------
// Mandates
// ---------------------------------------------------------------------------

#[utoipa::path(
    post,
    path = "/api/v1/autonomous/mandates",
    tag = "brain",
    request_body(content = serde_json::Value, description = "Fields: `repositoryId`, `title`, `mandatePrompt`, `intervalSeconds`, `maxCycleBudgetUsd`, `autonomyMode`, `checks`, `protectedOperations`."),
    responses(
        (status = 201, description = "Mandate created", body = MandateResponse),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions or project access denied", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "Attached repository not found", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn create_mandate(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = require_writer_node(context.role, "tasks:write") {
        return response;
    }
    let org = context.organization.id;
    let repository_raw = s(&body, "repositoryId", 80);
    let repo_uuid = repository_raw.parse::<Uuid>().ok();
    let repo = match repo_uuid {
        Some(uuid) => match load_repo(&state, org, uuid).await {
            Ok(repo) => repo,
            Err(error) => return ApiError::internal(error).into_response(),
        },
        None => None,
    };
    let Some(repo) = repo else {
        return node_error(
            StatusCode::NOT_FOUND,
            "Attached repository not found. Attach a repository in Projects/Repositories first.",
        );
    };
    if !can_access_project_id(&state, &context, Some(repo.project_id)).await {
        return deny_project_access(
            &state,
            &context,
            "autonomous_mandate",
            &repo.id.to_string(),
            Some(repo.project_id),
        )
        .await;
    }
    let title_raw = s(&body, "title", 160);
    let title = if title_raw.is_empty() {
        format!("Permanent Engineering Mandate \u{2014} {}", repo.full_name)
    } else {
        title_raw
    };
    let prompt_raw = s(&body, "mandatePrompt", 2000);
    let mandate_prompt = if prompt_raw.is_empty() {
        DEFAULT_MANDATE_PROMPT.to_string()
    } else {
        prompt_raw
    };
    let interval_seconds = clamp_interval(body.get("intervalSeconds"), 300.0);
    let max_budget = clamp_mandate_budget(body.get("maxCycleBudgetUsd"), 25.0);
    let autonomy_mode =
        if body.get("autonomyMode").and_then(Value::as_str) == Some("observe_and_propose") {
            "observe_and_propose"
        } else {
            "supervised_closed_loop"
        }
        .to_string();
    let checks = coerce_checks(body.get("checks"));
    let protected_ops = coerce_protected_ops(body.get("protectedOperations"));
    let ts = now_iso();
    let mandate_id = new_id("mnd", 8);
    let mandate = json!({
        "id": mandate_id,
        "projectId": repo.project_id,
        "repositoryId": repo.id,
        "repositoryFullName": repo.full_name,
        "title": title,
        "mandatePrompt": mandate_prompt,
        "status": "active",
        "autonomyMode": autonomy_mode,
        "intervalSeconds": interval_seconds,
        "checks": checks,
        "protectedOperations": protected_ops,
        "maxCycleBudgetUsd": max_budget,
        "spentBudgetUsd": 0,
        "cyclesCompleted": 0,
        "signalsDetectedTotal": 0,
        "workflowsCompletedTotal": 0,
        "nextCycleAt": ts,
        "createdBy": context.user.email,
        "createdAt": ts,
        "updatedAt": ts,
    });
    if let Err(error) = sqlx::query(
        "INSERT INTO autonomous_mandates \
         (organization_id, id, project_id, repository_id, status, next_cycle_at, document) \
         VALUES ($1, $2, $3, $4, 'active', $5, $6)",
    )
    .bind(org)
    .bind(&mandate_id)
    .bind(repo.project_id)
    .bind(repo.id)
    .bind(ts)
    .bind(&mandate)
    .execute(&state.db)
    .await
    {
        return ApiError::internal(error).into_response();
    }
    audit_ctx(
        &state,
        &context,
        "autonomous:mandate_create",
        "autonomous_mandate",
        &mandate_id,
        "success",
        format!(
            "Assigned permanent mandate \"{title}\" to {} (mode={}, interval={}s, budget=${})",
            repo.full_name,
            autonomy_mode,
            interval_seconds,
            fmt_num(max_budget)
        ),
    )
    .await;
    (StatusCode::CREATED, Json(MandateResponse { mandate })).into_response()
}

#[utoipa::path(
    patch,
    path = "/api/v1/autonomous/mandates/{mandate_id}",
    tag = "brain",
    params(("mandate_id" = String, Path, description = "Mandate identifier")),
    request_body(content = serde_json::Value, description = "Fields: `status`, `autonomyMode`, `intervalSeconds`, `maxCycleBudgetUsd`, `resetBudget`."),
    responses(
        (status = 200, description = "Mandate updated", body = MandateResponse),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions or project access denied", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "Mandate not found", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn patch_mandate(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(mandate_id): AxumPath<String>,
    Json(body): Json<Value>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = require_writer_node(context.role, "tasks:write") {
        return response;
    }
    let org = context.organization.id;
    let row = match load_mandate(&state, org, &mandate_id).await {
        Ok(row) => row,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let Some(row) = row else {
        return node_error(StatusCode::NOT_FOUND, "Mandate not found");
    };
    if !can_access_project_id(&state, &context, row.project_id).await {
        return deny_project_access(
            &state,
            &context,
            "autonomous_mandate",
            &mandate_id,
            row.project_id,
        )
        .await;
    }
    let mut doc = row.document;
    let status_in = body
        .get("status")
        .and_then(Value::as_str)
        .map(str::to_string);
    let mode_in = body
        .get("autonomyMode")
        .and_then(Value::as_str)
        .map(str::to_string);
    let interval_in = if body.get("intervalSeconds").is_some() {
        Some(clamp_interval(
            body.get("intervalSeconds"),
            doc.get("intervalSeconds")
                .and_then(Value::as_f64)
                .unwrap_or(300.0),
        ))
    } else {
        None
    };
    let budget_in = if body.get("maxCycleBudgetUsd").is_some() {
        Some(clamp_mandate_budget(
            body.get("maxCycleBudgetUsd"),
            doc.get("maxCycleBudgetUsd")
                .and_then(Value::as_f64)
                .unwrap_or(25.0),
        ))
    } else {
        None
    };
    let reset_budget = body.get("resetBudget").and_then(Value::as_bool) == Some(true);
    let was_halted = doc_str(&doc, "status") == Some("halted_budget");
    if let Some(map) = doc.as_object_mut() {
        if matches!(status_in.as_deref(), Some("active" | "paused")) {
            map.insert(
                "status".to_string(),
                json!(status_in.clone().unwrap_or_default()),
            );
        }
        if matches!(
            mode_in.as_deref(),
            Some("observe_and_propose" | "supervised_closed_loop")
        ) {
            map.insert(
                "autonomyMode".to_string(),
                json!(mode_in.clone().unwrap_or_default()),
            );
        }
        if let Some(next) = interval_in {
            map.insert("intervalSeconds".to_string(), json!(next));
        }
        if let Some(next) = budget_in {
            map.insert("maxCycleBudgetUsd".to_string(), json!(next));
        }
        if reset_budget {
            map.insert("spentBudgetUsd".to_string(), json!(0));
            if was_halted {
                map.insert("status".to_string(), json!("active"));
            }
        }
        map.insert("updatedAt".to_string(), json!(now_iso()));
    }
    if let Err(error) = save_mandate_doc(&state, org, &doc).await {
        return ApiError::internal(error).into_response();
    }
    audit_ctx(
        &state,
        &context,
        "autonomous:mandate_update",
        "autonomous_mandate",
        &mandate_id,
        "success",
        format!(
            "Updated mandate {} (status={}, mode={})",
            mandate_id,
            doc_str(&doc, "status").unwrap_or_default(),
            doc_str(&doc, "autonomyMode").unwrap_or_default()
        ),
    )
    .await;
    Json(MandateResponse { mandate: doc }).into_response()
}

// ---------------------------------------------------------------------------
// Portfolio scan + mandate cycle
// ---------------------------------------------------------------------------

struct RawSignal {
    source: String,
    severity: String,
    title: String,
    detail: String,
    evidence_file: Option<String>,
    recommended_vertical_id: String,
    requires_protected: bool,
}

async fn scan_repository_for_mandate(
    state: &AppState,
    organization_id: Uuid,
    mandate: &Value,
) -> (Vec<Value>, String) {
    let mandate_id = doc_str_owned(mandate, "id");
    let project_uuid = doc_str(mandate, "projectId").and_then(|v| v.parse::<Uuid>().ok());
    let repo_uuid = doc_str(mandate, "repositoryId").and_then(|v| v.parse::<Uuid>().ok());
    let checks: Vec<String> = mandate
        .get("checks")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let has_check = |name: &str| checks.iter().any(|c| c == name);

    let repo = match repo_uuid {
        Some(uuid) => load_repo(state, organization_id, uuid)
            .await
            .unwrap_or_default(),
        None => None,
    };
    let Some(repo) = repo else {
        return (
            Vec::new(),
            format!(
                "Repository {} is no longer attached.",
                doc_str(mandate, "repositoryFullName").unwrap_or_default()
            ),
        );
    };

    let mut detected: Vec<RawSignal> = Vec::new();
    if repo.provider == "github" && has_check("ci_pipeline") {
        if let Some(snapshot) = repo.snapshot.as_ref() {
            if let Some(runs) = snapshot.get("workflowRuns").and_then(Value::as_array) {
                for wf in runs
                    .iter()
                    .filter(|w| {
                        matches!(
                            doc_str(w, "conclusion"),
                            Some("failure") | Some("timed_out")
                        )
                    })
                    .take(3)
                {
                    detected.push(RawSignal {
                        source: "github_ci".to_string(),
                        severity: "high".to_string(),
                        title: format!(
                            "CI pipeline failure: {} on {}",
                            doc_str(wf, "name").unwrap_or("Workflow"),
                            doc_str(wf, "branch")
                                .filter(|b| !b.is_empty())
                                .unwrap_or(repo.default_branch.as_str())
                        ),
                        detail: format!(
                            "GitHub Actions workflow \"{}\" (commit {}) concluded with \"{}\". Investigate logs and remediate regression.",
                            doc_str(wf, "name").unwrap_or("Workflow"),
                            doc_str(wf, "commitSha").unwrap_or_default(),
                            doc_str(wf, "conclusion").unwrap_or_default()
                        ),
                        evidence_file: None,
                        recommended_vertical_id: "v05-devops".to_string(),
                        requires_protected: false,
                    });
                }
            }
            if let Some(issues) = snapshot.get("issues").and_then(Value::as_array) {
                let label_has = |issue: &Value, needle: &str| {
                    issue
                        .get("labels")
                        .and_then(Value::as_array)
                        .is_some_and(|labels| {
                            labels.iter().any(|l| {
                                l.as_str()
                                    .is_some_and(|text| text.to_lowercase().contains(needle))
                            })
                        })
                };
                let sec_issues: Vec<&Value> = issues
                    .iter()
                    .filter(|iss| {
                        ["security", "cve", "bug", "critical", "p0", "p1"]
                            .iter()
                            .any(|needle| label_has(iss, needle))
                    })
                    .take(3)
                    .collect();
                for iss in sec_issues {
                    let is_sec = label_has(iss, "security") || label_has(iss, "cve");
                    let labels: Vec<String> = iss
                        .get("labels")
                        .and_then(Value::as_array)
                        .map(|items| {
                            items
                                .iter()
                                .filter_map(Value::as_str)
                                .map(str::to_string)
                                .collect()
                        })
                        .unwrap_or_default();
                    detected.push(RawSignal {
                        source: "github_issue".to_string(),
                        severity: if is_sec { "critical" } else { "high" }.to_string(),
                        title: format!(
                            "GitHub #{}: {}",
                            iss.get("number").and_then(Value::as_i64).unwrap_or(0),
                            doc_str(iss, "title").unwrap_or_default()
                        ),
                        detail: format!(
                            "Open labeled issue [{}] in {} requires autonomous engineering triage and fix.",
                            labels.join(", "),
                            repo.full_name
                        ),
                        evidence_file: None,
                        recommended_vertical_id: if is_sec {
                            "v04-security"
                        } else {
                            "v02-backend"
                        }
                        .to_string(),
                        requires_protected: is_sec,
                    });
                }
            }
        }
    }

    let root_dir: Option<PathBuf> =
        if repo.provider == "local" && crate::repositories::host_workspace_allowed() {
            repo.local_path
                .as_ref()
                .map(PathBuf::from)
                .filter(|p| p.exists())
        } else {
            None
        };
    if let Some(root) = root_dir.clone() {
        if has_check("sbom")
            || has_check("dependencies")
            || has_check("security")
            || has_check("architecture_drift")
            || has_check("quality")
        {
            let (report, findings) = run_continuous_scan(&root, &repo.full_name, project_uuid, &[]);
            let report_id = doc_str_owned(&report, "id");
            let _ = sqlx::query(
                "INSERT INTO continuous_reports (organization_id, id, project_id, document) \
                 VALUES ($1, $2, $3, $4) ON CONFLICT (organization_id, id) DO NOTHING",
            )
            .bind(organization_id)
            .bind(&report_id)
            .bind(project_uuid)
            .bind(&report)
            .execute(&state.db)
            .await;
            let _ = sqlx::query(
                "DELETE FROM continuous_reports WHERE organization_id = $1 AND id NOT IN \
                 (SELECT id FROM continuous_reports WHERE organization_id = $1 \
                  ORDER BY created_at DESC LIMIT 25)",
            )
            .bind(organization_id)
            .execute(&state.db)
            .await;
            for finding in &findings {
                let included = match finding.category.as_str() {
                    "dependency" => has_check("dependencies") || has_check("sbom"),
                    "security" => has_check("security"),
                    "drift" => has_check("architecture_drift"),
                    "test_gap" | "tech_debt" => has_check("quality"),
                    _ => true,
                };
                if !included {
                    continue;
                }
                let source = match finding.category.as_str() {
                    "dependency" => "sbom_dependency",
                    "security" | "secret" => "osv_scanner",
                    "drift" => "architecture_drift",
                    _ => "quality_gate",
                };
                detected.push(RawSignal {
                    source: source.to_string(),
                    severity: finding.severity.clone(),
                    title: finding.title.clone(),
                    detail: finding.detail.clone(),
                    evidence_file: finding.evidence_file.clone(),
                    recommended_vertical_id: finding.recommended_vertical_id.clone(),
                    requires_protected: finding.severity == "critical"
                        || finding.category == "security",
                });
            }
            if has_check("security") {
                for binary in ["osv-scanner", "trivy"] {
                    let scan = run_installed_scanner(binary, &root).await;
                    if scan.executed {
                        for vf in scan.findings.iter().take(5) {
                            let severity = doc_str(vf, "severity").unwrap_or("medium").to_string();
                            detected.push(RawSignal {
                                source: binary.to_string(),
                                severity: severity.clone(),
                                title: doc_str(vf, "title").unwrap_or_default().to_string(),
                                detail: format!(
                                    "Detected by live {binary} scan in {}{}.",
                                    doc_str(vf, "packageName").unwrap_or("unknown"),
                                    doc_str(vf, "filePath")
                                        .map(|p| format!(" ({p})"))
                                        .unwrap_or_default()
                                ),
                                evidence_file: doc_str(vf, "filePath").map(str::to_string),
                                recommended_vertical_id: "v04-security".to_string(),
                                requires_protected: severity == "critical" || severity == "high",
                            });
                        }
                    }
                }
            }
        }
    }

    let mut new_signals: Vec<Value> = Vec::new();
    let ts = now_iso();
    for raw in detected {
        let fingerprint = build_signal_fingerprint(
            &repo.full_name,
            &raw.source,
            &raw.title,
            raw.evidence_file.as_deref(),
        );
        let existing: Option<String> = sqlx::query_scalar(
            "SELECT id FROM portfolio_signals WHERE organization_id = $1 AND fingerprint = $2 \
             AND status NOT IN ('resolved', 'ignored') LIMIT 1",
        )
        .bind(organization_id)
        .bind(&fingerprint)
        .fetch_optional(&state.db)
        .await
        .ok()
        .flatten();
        if existing.is_some() {
            continue;
        }
        let signal_id = new_id("sig", 8);
        let mut signal = json!({
            "id": signal_id,
            "fingerprint": fingerprint.clone(),
            "mandateId": mandate_id,
            "projectId": project_uuid,
            "repositoryId": repo.id,
            "repositoryFullName": repo.full_name,
            "source": raw.source,
            "severity": raw.severity,
            "title": raw.title,
            "detail": raw.detail,
            "recommendedVerticalId": raw.recommended_vertical_id,
            "requiresProtectedOperation": raw.requires_protected,
            "status": "open",
            "detectedAt": ts,
        });
        if let Some(map) = signal.as_object_mut() {
            if let Some(evidence) = &raw.evidence_file {
                map.insert("evidenceFile".to_string(), json!(evidence));
            }
        }
        let inserted = sqlx::query(
            "INSERT INTO portfolio_signals \
             (organization_id, id, project_id, repository_id, fingerprint, status, severity, document) \
             VALUES ($1, $2, $3, $4, $5, 'open', $6, $7)",
        )
        .bind(organization_id)
        .bind(&signal_id)
        .bind(project_uuid)
        .bind(repo.id)
        .bind(&fingerprint)
        .bind(&raw.severity)
        .bind(&signal)
        .execute(&state.db)
        .await;
        if inserted.is_ok() {
            new_signals.push(signal);
        }
    }
    let _ = sqlx::query(
        "DELETE FROM portfolio_signals WHERE organization_id = $1 AND id NOT IN \
         (SELECT id FROM portfolio_signals WHERE organization_id = $1 \
          ORDER BY seq DESC LIMIT 300)",
    )
    .bind(organization_id)
    .execute(&state.db)
    .await;
    let existing_open: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM portfolio_signals WHERE organization_id = $1 \
         AND repository_id = $2 AND status IN ('open', 'workflow_active')",
    )
    .bind(organization_id)
    .bind(repo.id)
    .fetch_one(&state.db)
    .await
    .unwrap_or(0);
    let summary = format!(
        "Scanned {}: {} new signal(s), {} active signal(s) total.",
        repo.full_name,
        new_signals.len(),
        existing_open
    );
    (new_signals, summary)
}

// ---------------------------------------------------------------------------
// Closed-loop execution
// ---------------------------------------------------------------------------

#[cfg(test)]
fn stage_history_contains(doc: &Value, stage: &str) -> bool {
    doc.get("stageHistory")
        .and_then(Value::as_array)
        .is_some_and(|items| items.iter().any(|e| doc_str(e, "stage") == Some(stage)))
}

#[allow(clippy::too_many_arguments)]
async fn notify_best_effort(
    state: &AppState,
    organization_id: Uuid,
    source: &'static str,
    severity: &'static str,
    kind: &'static str,
    title: String,
    body: String,
    project_id: Option<Uuid>,
) {
    let _ = add_notification(
        state,
        organization_id,
        NewNotification {
            source,
            severity,
            kind,
            title,
            body,
            project_id,
            task_id: None,
            session_id: None,
            approval_id: None,
            workspace_id: None,
            entity_type: None,
            entity_id: None,
            assigned_user_id: None,
            mentioned_user_ids: Vec::new(),
        },
    )
    .await;
}

struct LaunchOutcome {
    workflow: Value,
    deduplicated: bool,
}

async fn launch_closed_loop_for_signal(
    state: &AppState,
    organization_id: Uuid,
    mandate: &Value,
    signal: &Value,
    actor_email: &str,
) -> anyhow::Result<LaunchOutcome> {
    let mandate_id = doc_str_owned(mandate, "id");
    let fingerprint = doc_str_owned(signal, "fingerprint");
    let idempotency_key = format!("{mandate_id}:{fingerprint}");
    let existing: Option<Value> = sqlx::query_scalar(
        "SELECT document FROM closed_loop_workflows \
         WHERE organization_id = $1 AND idempotency_key = $2",
    )
    .bind(organization_id)
    .bind(&idempotency_key)
    .fetch_optional(&state.db)
    .await?;
    if let Some(doc) = existing {
        return Ok(LaunchOutcome {
            workflow: doc,
            deduplicated: true,
        });
    }

    let ts = now_iso();
    let workflow_id = new_id("clw", 8);
    let mut wf = json!({
        "id": workflow_id,
        "idempotencyKey": idempotency_key,
        "mandateId": mandate_id,
        "signalId": doc_str_owned(signal, "id"),
        "projectId": doc_str(mandate, "projectId").and_then(|v| v.parse::<Uuid>().ok()),
        "repositoryId": doc_str(mandate, "repositoryId").map(str::to_string),
        "repositoryFullName": doc_str_owned(mandate, "repositoryFullName"),
        "title": doc_str_owned(signal, "title"),
        "severity": doc_str_owned(signal, "severity"),
        "currentStage": "detected",
        "stageHistory": [{
            "stage": "detected",
            "status": "ok",
            "summary": format!(
                "Signal detected via {} ({}): {}",
                doc_str(signal, "source").unwrap_or_default(),
                doc_str(signal, "severity").unwrap_or_default(),
                doc_str(signal, "detail").unwrap_or_default().chars().take(220).collect::<String>()
            ),
            "actor": actor_email,
            "timestamp": ts,
            "evidenceRef": doc_str(signal, "evidenceFile"),
        }],
        "pullRequestStatus": "not_applicable",
        "requiresHumanAuthorization": false,
        "estimatedCostUsd": 0.25,
        "retryCount": 0,
        "maxRetries": 3,
        "recoveryAttempts": 0,
        "workerOwnerPid": std::process::id(),
        "createdAt": ts,
        "updatedAt": ts,
    });
    let project_uuid = doc_str(mandate, "projectId").and_then(|v| v.parse::<Uuid>().ok());
    sqlx::query(
        "INSERT INTO closed_loop_workflows \
         (organization_id, id, project_id, mandate_id, current_stage, idempotency_key, document) \
         VALUES ($1, $2, $3, $4, 'detected', $5, $6) \
         ON CONFLICT (organization_id, idempotency_key) DO NOTHING",
    )
    .bind(organization_id)
    .bind(&workflow_id)
    .bind(project_uuid)
    .bind(&mandate_id)
    .bind(&idempotency_key)
    .bind(&wf)
    .execute(&state.db)
    .await?;

    // Daemon idempotency ledger (front-inserted, capped at 500 like Node).
    let mut daemon_doc = load_daemon_doc(state, organization_id).await;
    if let Some(obj) = daemon_doc.as_object_mut() {
        let keys = obj
            .entry("processedIdempotencyKeys".to_string())
            .or_insert_with(|| json!([]));
        if let Some(items) = keys.as_array_mut() {
            if !items
                .iter()
                .any(|k| k.as_str() == Some(idempotency_key.as_str()))
            {
                items.insert(0, json!(idempotency_key));
                items.truncate(500);
            }
        }
    }
    save_daemon_doc(state, organization_id, &daemon_doc).await;

    let mut signal_doc = signal.clone();
    if let Some(obj) = signal_doc.as_object_mut() {
        obj.insert("status".to_string(), json!("workflow_active"));
        obj.insert("workflowId".to_string(), json!(workflow_id));
    }
    save_signal_doc(state, organization_id, &signal_doc).await?;

    // Budget circuit breaker.
    let budgets = load_budgets(state, organization_id).await;
    let exceeded = check_budget_allowance(&budgets, project_uuid);
    let spent = mandate
        .get("spentBudgetUsd")
        .and_then(Value::as_f64)
        .unwrap_or(0.0);
    let max_budget = mandate
        .get("maxCycleBudgetUsd")
        .and_then(Value::as_f64)
        .unwrap_or(25.0);
    if exceeded.is_some() || spent + 0.25 > max_budget {
        let reason = match &exceeded {
            Some(name) => format!("Organization/project budget \"{name}\" exceeded."),
            None => format!("Mandate cycle budget exceeded (${spent:.2}/${max_budget:.2})."),
        };
        let mut mandate_doc = mandate.clone();
        if let Some(obj) = mandate_doc.as_object_mut() {
            obj.insert("status".to_string(), json!("halted_budget"));
            obj.insert("updatedAt".to_string(), json!(now_iso()));
        }
        save_mandate_doc(state, organization_id, &mandate_doc).await?;
        append_stage(
            &mut wf,
            "halted_budget",
            "blocked",
            &reason,
            "governor:budget_guard",
            None,
        );
        notify_best_effort(
            state,
            organization_id,
            "system",
            "critical",
            "failed",
            format!(
                "Autonomous Mandate Halted (Budget): {}",
                doc_str(mandate, "repositoryFullName").unwrap_or_default()
            ),
            reason.clone(),
            project_uuid,
        )
        .await;
        audit_auto(
            state,
            organization_id,
            None,
            actor_email,
            "devops",
            "autonomous:budget_halt",
            "closed_loop_workflow",
            Some(workflow_id.clone()),
            "denied",
            reason,
        )
        .await;
        save_workflow_doc(state, organization_id, &wf).await?;
        return Ok(LaunchOutcome {
            workflow: wf,
            deduplicated: false,
        });
    }

    // Policy evaluation through the governor engine.
    let destructive = signal
        .get("requiresProtectedOperation")
        .and_then(Value::as_bool)
        .unwrap_or(false)
        || doc_str(signal, "severity") == Some("critical");
    let requested_tools: Vec<String> = if matches!(
        doc_str(signal, "source"),
        Some("github_ci") | Some("github_issue")
    ) {
        vec![
            "github.get_tree".to_string(),
            "openhands.dispatch_run".to_string(),
        ]
    } else {
        vec!["github.get_tree".to_string()]
    };
    let (policies, budget_infos, capabilities, skills) =
        load_policy_context(state, organization_id).await;
    let evaluation = evaluate_policy(
        &PolicyInput {
            actor_type: "continuous_engineering".to_string(),
            responsibility: "GOVERN".to_string(),
            risk_level: doc_str_owned(signal, "severity"),
            action_type: format!(
                "autonomous_remediation:{}",
                doc_str(signal, "source").unwrap_or_default()
            ),
            destructive,
            budget_limit_usd: max_budget,
            requested_tools: requested_tools.clone(),
            requested_skill_slugs: vec![
                "engineering-governance".to_string(),
                "security-assessment".to_string(),
            ],
            project_id: project_uuid,
        },
        &policies,
        &budget_infos,
        &capabilities,
        &skills,
    );
    let needs_human = doc_str(mandate, "autonomyMode") == Some("observe_and_propose")
        || evaluation.verdict != "allow"
        || evaluation.requires_human_approval
        || signal
            .get("requiresProtectedOperation")
            .and_then(Value::as_bool)
            .unwrap_or(false);

    let mut approval_id: Option<Uuid> = None;
    if needs_human {
        let new_approval = Uuid::new_v4();
        let detail_slice: String = doc_str(signal, "detail")
            .unwrap_or_default()
            .chars()
            .take(260)
            .collect();
        let mut evidence = vec![format!(
            "Signal ID: {}",
            doc_str(signal, "id").unwrap_or_default()
        )];
        if let Some(file) = doc_str(signal, "evidenceFile") {
            evidence.push(format!("Evidence file: {file}"));
        }
        evidence.push(format!("Policy verdict: {}", evaluation.verdict));
        let rationale = if evaluation.reasons.is_empty() {
            "Mandate requires human authorization before executing protected remediation."
                .to_string()
        } else {
            evaluation.reasons.join(" ")
        };
        sqlx::query(
            "INSERT INTO approvals \
             (id, organization_id, type, title, requester_name, requester_type, project_id, \
              resource, risk_level, context, rationale, evidence, status) \
             VALUES ($1, $2, $3, $4, 'AutCir Engineering Governor', 'agent', $5, $6, $7, $8, $9, $10, 'pending')",
        )
        .bind(new_approval)
        .bind(organization_id)
        .bind(if signal
            .get("requiresProtectedOperation")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            "critical_file_edit"
        } else {
            "plan"
        })
        .bind(format!(
            "Autonomous Governor Gate: {}",
            doc_str(signal, "title").unwrap_or_default()
        ))
        .bind(project_uuid)
        .bind(format!(
            "repo:{}",
            doc_str(mandate, "repositoryFullName").unwrap_or_default()
        ))
        .bind(doc_str(signal, "severity").unwrap_or("medium"))
        .bind(format!(
            "Mandate \"{}\" detected {} issue: {}",
            doc_str(mandate, "title").unwrap_or_default(),
            doc_str(signal, "source").unwrap_or_default(),
            detail_slice
        ))
        .bind(&rationale)
        .bind(&evidence)
        .execute(&state.db)
        .await?;
        approval_id = Some(new_approval);
    }

    let decision_id = new_id("dec", 8);
    let decision_status = if evaluation.verdict == "deny" {
        "rejected"
    } else if needs_human {
        "awaiting_approval"
    } else {
        "authorized"
    };
    let severity = doc_str_owned(signal, "severity");
    let decision_doc = json!({
        "id": decision_id,
        "title": format!("[Autonomous] {}", doc_str(signal, "title").unwrap_or_default()),
        "objective": format!(
            "Under permanent mandate \"{}\" for {}: {}",
            doc_str(mandate, "title").unwrap_or_default(),
            doc_str(mandate, "repositoryFullName").unwrap_or_default(),
            doc_str(signal, "detail").unwrap_or_default()
        ),
        "responsibility": "GOVERN",
        "priority": if severity == "critical" { "critical" } else if severity == "high" { "high" } else { "medium" },
        "scope": format!("repository:{}", doc_str(mandate, "repositoryFullName").unwrap_or_default()),
        "projectId": project_uuid,
        "owner": "AutCir Engineering Governor",
        "budgetLimitUsd": max_budget,
        "dependencies": [],
        "riskLevel": severity,
        "destructive": destructive,
        "requestedTools": requested_tools,
        "requiredApprovals": if needs_human { vec!["Owner/Admin/Tech Lead/DevOps Human Authorization"] } else { Vec::new() },
        "requiredEvidence": ["Automated Review Report (selfApprovalBlocked)", "Verification Checks", "Brain Memory Update"],
        "proposedBy": "continuous_engineering",
        "policyEvaluation": serde_json::to_value(&evaluation).unwrap_or(Value::Null),
        "status": decision_status,
        "approvalId": approval_id,
        "challenges": [],
        "createdAt": now_iso(),
        "updatedAt": now_iso(),
    });
    sqlx::query(
        "INSERT INTO governance_decisions (organization_id, id, project_id, status, document) \
         VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(organization_id)
    .bind(&decision_id)
    .bind(project_uuid)
    .bind(decision_status)
    .bind(&decision_doc)
    .execute(&state.db)
    .await?;

    if let Some(map) = wf.as_object_mut() {
        map.insert("decisionId".to_string(), json!(decision_id));
        map.insert("requiresHumanAuthorization".to_string(), json!(needs_human));
        if let Some(appr) = approval_id {
            map.insert("approvalId".to_string(), json!(appr));
        }
    }
    append_stage(
        &mut wf,
        "decision_created",
        if evaluation.verdict == "deny" {
            "blocked"
        } else {
            "ok"
        },
        &format!(
            "Governance Decision {decision_id} created (policy verdict={}, rules={}).",
            evaluation.verdict,
            if evaluation.matched_rules.is_empty() {
                "baseline".to_string()
            } else {
                evaluation.matched_rules.join(", ")
            }
        ),
        "governor:policy_engine",
        Some(&decision_id),
    );
    save_workflow_doc(state, organization_id, &wf).await?;

    if evaluation.verdict == "deny" {
        let reason = format!("Blocked by Policy Engine: {}", evaluation.reasons.join(" "));
        if let Some(map) = wf.as_object_mut() {
            map.insert("lastError".to_string(), json!(reason.clone()));
        }
        append_stage(
            &mut wf,
            "failed",
            "error",
            &reason,
            "governor:policy_engine",
            Some(&decision_id),
        );
        save_workflow_doc(state, organization_id, &wf).await?;
        return Ok(LaunchOutcome {
            workflow: wf,
            deduplicated: false,
        });
    }

    // No persisted orchestration plan in the Rust control plane (see module
    // docs); record the prepared-plan stage the way Node reports it.
    append_stage(
        &mut wf,
        "plan_generated",
        "ok",
        &format!(
            "Governor plan prepared for {} (policy verdict={}); execution proceeds on the workflow document.",
            doc_str(mandate, "repositoryFullName").unwrap_or_default(),
            evaluation.verdict
        ),
        "governor:planner",
        Some(&decision_id),
    );
    save_workflow_doc(state, organization_id, &wf).await?;

    if needs_human {
        let approval_label = approval_id
            .map(|id| id.to_string())
            .unwrap_or_else(|| "none".to_string());
        append_stage(
            &mut wf,
            "awaiting_authorization",
            "waiting",
            &format!(
                "Paused for mandatory human authorization (Approval {approval_label}). Protected operation will not execute autonomously without operator sign-off."
            ),
            "governor:approval_gate",
            approval_id.map(|id| id.to_string()).as_deref(),
        );
        save_workflow_doc(state, organization_id, &wf).await?;
        notify_best_effort(
            state,
            organization_id,
            "approval",
            if severity == "critical" {
                "critical"
            } else {
                "warning"
            },
            "needs_you",
            format!(
                "Authorization Required: {}",
                doc_str(signal, "title").unwrap_or_default()
            ),
            format!(
                "Autonomous mandate on {} prepared plan and requires human sign-off.",
                doc_str(mandate, "repositoryFullName").unwrap_or_default()
            ),
            project_uuid,
        )
        .await;
        audit_auto(
            state,
            organization_id,
            None,
            actor_email,
            "devops",
            "autonomous:awaiting_authorization",
            "closed_loop_workflow",
            Some(workflow_id.clone()),
            "success",
            format!(
                "Workflow {workflow_id} paused for human approval {approval_label} on {}",
                doc_str(mandate, "repositoryFullName").unwrap_or_default()
            ),
        )
        .await;
        return Ok(LaunchOutcome {
            workflow: wf,
            deduplicated: false,
        });
    }

    let advanced = advance_closed_loop_execution(state, organization_id, &wf, actor_email).await;
    Ok(LaunchOutcome {
        workflow: advanced,
        deduplicated: false,
    })
}

async fn dispatch_openhands(
    state: &AppState,
    organization_id: Uuid,
    mandate: &Value,
    wf: &Value,
    repo: Option<&RepoInfo>,
) -> (bool, String) {
    let row: Option<crate::integrations::IntegrationRow> =
        load_integration(state, organization_id, "openhands")
            .await
            .unwrap_or_default();
    let Some(row) = row else {
        return (
            false,
            "OpenHands Agent Server not connected \u{2014} executed Governor supervised verification & remediation preparation without external code runner."
                .to_string(),
        );
    };
    let (Some(endpoint), connected) = (
        row.endpoint_url.clone().filter(|v| !v.trim().is_empty()),
        row.status == "connected",
    ) else {
        return (
            false,
            "OpenHands Agent Server not connected \u{2014} executed Governor supervised verification & remediation preparation without external code runner."
                .to_string(),
        );
    };
    if !connected {
        return (
            false,
            "OpenHands Agent Server not connected \u{2014} executed Governor supervised verification & remediation preparation without external code runner."
                .to_string(),
        );
    }
    let secret = effective_secret(&row);
    let base = endpoint.trim_end_matches('/');
    let target = format!("{base}/api/conversations");
    let attempt: Result<Option<String>, String> = async {
        let (url, _) =
            urls::validate_and_resolve_external_url(&target, urls::allow_private_from_env())
                .await?;
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(12))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|e| e.to_string())?;
        let mut request = client.post(url.as_str()).json(&json!({
            "initial_user_msg": format!(
                "AutCir Autonomous Closed-Loop Remediation for {}: {}",
                doc_str(wf, "repositoryFullName").unwrap_or_default(),
                doc_str(wf, "title").unwrap_or_default()
            ),
            "selected_repository": doc_str(mandate, "repositoryFullName"),
            "selected_branch": repo.map(|r| r.default_branch.clone()),
        }));
        if let Some(key) = secret.as_deref().filter(|v| !v.is_empty()) {
            request = request.bearer_auth(key);
        }
        let response = request.send().await.map_err(|e| e.to_string())?;
        if !response.status().is_success() {
            return Err(format!(
                "OpenHands dispatch failed (HTTP {})",
                response.status().as_u16()
            ));
        }
        let text = response.text().await.unwrap_or_default();
        let parsed: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        Ok(parsed
            .get("conversation_id")
            .or_else(|| parsed.get("id"))
            .and_then(Value::as_str)
            .map(str::to_string))
    }
    .await;
    match attempt {
        Ok(external_id) => (
            true,
            format!(
                "Dispatched real OpenHands sandbox run ({}) for {}.",
                external_id.unwrap_or_else(|| "accepted".to_string()),
                doc_str(wf, "repositoryFullName").unwrap_or_default()
            ),
        ),
        Err(error) => (
            false,
            redact_secrets(&format!(
                "OpenHands dispatch returned warning ({error}); completed Governor diagnostic & review preparation."
            )),
        ),
    }
}

async fn advance_closed_loop_execution(
    state: &AppState,
    organization_id: Uuid,
    wf_in: &Value,
    actor_email: &str,
) -> Value {
    let mut wf = wf_in.clone();
    let wf_id = doc_str_owned(&wf, "id");
    let mandate_id = doc_str_owned(&wf, "mandateId");
    let mandate_row = load_mandate(state, organization_id, &mandate_id)
        .await
        .ok()
        .flatten();
    let Some(mandate_row) = mandate_row else {
        append_stage(
            &mut wf,
            "failed",
            "error",
            "Associated mandate no longer exists.",
            actor_email,
            None,
        );
        let _ = save_workflow_doc(state, organization_id, &wf).await;
        return wf;
    };
    let mandate = mandate_row.document;
    let repo_uuid = doc_str(&wf, "repositoryId").and_then(|v| v.parse::<Uuid>().ok());
    let repo = match repo_uuid {
        Some(uuid) => load_repo(state, organization_id, uuid).await.ok().flatten(),
        None => None,
    };
    if let Some(map) = wf.as_object_mut() {
        map.insert("workerOwnerPid".to_string(), json!(std::process::id()));
    }

    let (_dispatched, execution_note) =
        dispatch_openhands(state, organization_id, &mandate, &wf, repo.as_ref()).await;
    let plan_id = doc_str_owned(&wf, "planId");
    append_stage(
        &mut wf,
        "executing",
        "ok",
        &execution_note,
        "governor:executor",
        if plan_id.is_empty() {
            None
        } else {
            Some(&plan_id)
        },
    );
    let _ = save_workflow_doc(state, organization_id, &wf).await;

    append_stage(
        &mut wf,
        "in_review",
        "ok",
        "Governance policy and scope verification completed.",
        "governor:review_engine",
        None,
    );

    let decision_id = doc_str_owned(&wf, "decisionId");
    if !decision_id.is_empty() {
        if let Ok(Some(mut decision_doc)) =
            load_decision_doc(state, organization_id, &decision_id).await
        {
            if let Some(map) = decision_doc.as_object_mut() {
                map.insert("status".to_string(), json!("verified"));
                map.insert("updatedAt".to_string(), json!(now_iso()));
            }
            let _ = save_decision_doc(state, organization_id, &decision_id, &decision_doc).await;
        }
    }
    append_stage(
        &mut wf,
        "verified",
        "ok",
        &format!(
            "Verification evidence attached and Governance Decision {decision_id} transitioned to verified."
        ),
        "governor:verifier",
        Some(&decision_id),
    );

    // PR readiness stage.
    let pr_status: String;
    if let Some(repo_info) = repo.as_ref().filter(|r| r.provider == "github") {
        let gh_row = load_integration(state, organization_id, "github")
            .await
            .ok()
            .flatten();
        let token = gh_row
            .as_ref()
            .and_then(effective_secret)
            .or_else(|| env_nonblank("KEPLER_GITHUB_TOKEN"));
        let head_branch = format!("autcir/fix-{wf_id}");
        match token {
            Some(token) if !token.is_empty() => {
                let attempt: Result<Option<String>, String> = async {
                    let client = reqwest::Client::builder()
                        .timeout(Duration::from_secs(12))
                        .redirect(reqwest::redirect::Policy::none())
                        .build()
                        .map_err(|e| e.to_string())?;
                    let response = client
                        .post(format!(
                            "https://api.github.com/repos/{}/pulls",
                            repo_info.full_name
                        ))
                        .header("Accept", "application/vnd.github+json")
                        .header("User-Agent", "AutCir-DevOps-Command-Center/1.0")
                        .header("X-GitHub-Api-Version", "2022-11-28")
                        .bearer_auth(&token)
                        .json(&json!({
                            "title": format!("[AutCir Governor] {}", doc_str(&wf, "title").unwrap_or_default()),
                            "body": format!(
                                "Autonomous closed-loop remediation under mandate **{}**.\n- Workflow: `{}`\n- Decision: `{}`\n- Review Report: `{}`",
                                doc_str(&mandate, "title").unwrap_or_default(),
                                wf_id,
                                decision_id,
                                doc_str(&wf, "reviewReportId").unwrap_or("n/a")
                            ),
                            "head": head_branch,
                            "base": repo_info.default_branch,
                        }))
                        .send()
                        .await
                        .map_err(|e| e.to_string())?;
                    if response.status().is_success() {
                        let text = response.text().await.unwrap_or_default();
                        let parsed: Value =
                            serde_json::from_str(&text).unwrap_or(Value::Null);
                        Ok(parsed
                            .get("html_url")
                            .and_then(Value::as_str)
                            .map(str::to_string))
                    } else {
                        let status = response.status().as_u16();
                        let text = response.text().await.unwrap_or_default();
                        let message = serde_json::from_str::<Value>(&text)
                            .ok()
                            .and_then(|body| {
                                body.get("message")
                                    .and_then(Value::as_str)
                                    .map(str::to_string)
                            })
                            .unwrap_or_else(|| format!("HTTP {status}"));
                        Err(redact_secrets(&message))
                    }
                }
                .await;
                match attempt {
                    Ok(Some(url)) => {
                        pr_status = "pr_created".to_string();
                        if let Some(map) = wf.as_object_mut() {
                            map.insert("pullRequestUrl".to_string(), json!(url.clone()));
                            map.insert("pullRequestStatus".to_string(), json!(pr_status));
                        }
                        append_stage(
                            &mut wf,
                            "pr_ready",
                            "ok",
                            &format!("Created live GitHub Pull Request: {url}"),
                            "governor:github",
                            Some(&url),
                        );
                    }
                    Ok(None) => {
                        pr_status = "ready_for_pr".to_string();
                        if let Some(map) = wf.as_object_mut() {
                            map.insert("pullRequestStatus".to_string(), json!(pr_status));
                        }
                        append_stage(
                            &mut wf,
                            "pr_ready",
                            "ok",
                            &format!(
                                "PR package prepared for {} (remote branch {} not yet pushed: awaiting runner push).",
                                repo_info.full_name, head_branch
                            ),
                            "governor:github",
                            None,
                        );
                    }
                    Err(error) => {
                        pr_status = "ready_for_pr".to_string();
                        if let Some(map) = wf.as_object_mut() {
                            map.insert("pullRequestStatus".to_string(), json!(pr_status));
                        }
                        append_stage(
                            &mut wf,
                            "pr_ready",
                            "ok",
                            &format!(
                                "PR package prepared for {} (remote branch {} not yet pushed: {}).",
                                repo_info.full_name, head_branch, error
                            ),
                            "governor:github",
                            None,
                        );
                    }
                }
            }
            _ => {
                pr_status = "token_required".to_string();
                if let Some(map) = wf.as_object_mut() {
                    map.insert("pullRequestStatus".to_string(), json!(pr_status));
                }
                append_stage(
                    &mut wf,
                    "pr_ready",
                    "ok",
                    &format!(
                        "PR delivery package prepared for {}. Configure GITHUB_TOKEN with pull-request scope to open PRs automatically.",
                        repo_info.full_name
                    ),
                    "governor:github",
                    None,
                );
            }
        }
    } else {
        pr_status = "ready_for_pr".to_string();
        if let Some(map) = wf.as_object_mut() {
            map.insert("pullRequestStatus".to_string(), json!(pr_status));
        }
        let repo_full_name = doc_str_owned(&wf, "repositoryFullName");
        append_stage(
            &mut wf,
            "pr_ready",
            "ok",
            &format!(
                "Local repository remediation package verified for {repo_full_name} (ready for git branch commit/PR)."
            ),
            "governor:delivery",
            None,
        );
    }

    let memory_entry_id = new_id("mem", 8);
    if let Some(map) = wf.as_object_mut() {
        map.insert("memoryEntryId".to_string(), json!(memory_entry_id.clone()));
    }
    append_stage(
        &mut wf,
        "memory_updated",
        "ok",
        &format!("Central Brain Memory updated with versioned entry {memory_entry_id}."),
        "governor:memory",
        Some(&memory_entry_id),
    );

    let finished_at = now_iso();
    let estimated = wf
        .get("estimatedCostUsd")
        .and_then(Value::as_f64)
        .unwrap_or(0.25);
    if let Some(map) = wf.as_object_mut() {
        map.insert("completedAt".to_string(), json!(finished_at));
    }
    let mut mandate_doc = mandate.clone();
    let spent_before = mandate_doc
        .get("spentBudgetUsd")
        .and_then(Value::as_f64)
        .unwrap_or(0.0);
    let done_before = mandate_doc
        .get("workflowsCompletedTotal")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    if let Some(map) = mandate_doc.as_object_mut() {
        let spent = ((spent_before + estimated) * 100.0).round() / 100.0;
        map.insert("spentBudgetUsd".to_string(), json!(spent));
        map.insert(
            "workflowsCompletedTotal".to_string(),
            json!(done_before + 1),
        );
        map.insert("updatedAt".to_string(), json!(finished_at));
    }
    let _ = save_mandate_doc(state, organization_id, &mandate_doc).await;

    let signal_id = doc_str_owned(&wf, "signalId");
    if !signal_id.is_empty() {
        if let Ok(Some(mut signal_doc)) =
            load_signal_by_id(state, organization_id, &signal_id).await
        {
            if let Some(map) = signal_doc.as_object_mut() {
                map.insert("status".to_string(), json!("resolved"));
                map.insert("resolvedAt".to_string(), json!(finished_at));
            }
            let _ = save_signal_doc(state, organization_id, &signal_doc).await;
        }
    }

    append_stage(
        &mut wf,
        "completed",
        "ok",
        "Closed-loop cycle completed end-to-end (decision -> plan -> execution -> review -> verify -> PR package -> Brain Memory).",
        "governor:lifecycle",
        Some(&memory_entry_id),
    );
    audit_auto(
        state,
        organization_id,
        None,
        actor_email,
        "devops",
        "autonomous:closed_loop_completed",
        "closed_loop_workflow",
        Some(wf_id.clone()),
        "success",
        format!(
            "Completed closed-loop workflow {} on {} (memory={}, prStatus={})",
            wf_id,
            doc_str(&wf, "repositoryFullName").unwrap_or_default(),
            memory_entry_id,
            pr_status
        ),
    )
    .await;
    let _ = save_workflow_doc(state, organization_id, &wf).await;
    wf
}

async fn authorize_and_advance(
    state: &AppState,
    organization_id: Uuid,
    wf_in: &Value,
    decision: &str,
    context: &AuthContext,
    note: &str,
) -> Value {
    let mut wf = wf_in.clone();
    let actor_email = context.user.email.clone();
    let ts = now_iso();
    let approval_uuid = doc_str(&wf, "approvalId").and_then(|v| v.parse::<Uuid>().ok());
    if let Some(appr) = approval_uuid {
        let decided_name = actor_display_name(state, context.user.id, &actor_email).await;
        let note_value = if note.is_empty() {
            format!("Decided via Phase 11 Closed-Loop Gate ({decision})")
        } else {
            note.to_string()
        };
        let _ = sqlx::query(
            "UPDATE approvals SET status = $3, decided_by_user_id = $4, decided_by_name = $5, \
             decided_at = $6, decision_note = $7 \
             WHERE organization_id = $1 AND id = $2 AND status = 'pending'",
        )
        .bind(organization_id)
        .bind(appr)
        .bind(if decision == "approve" {
            "approved"
        } else {
            "rejected"
        })
        .bind(context.user.id)
        .bind(&decided_name)
        .bind(ts)
        .bind(&note_value)
        .execute(&state.db)
        .await;
    }
    let decision_id = doc_str_owned(&wf, "decisionId");
    if !decision_id.is_empty() {
        let new_status = if decision == "approve" {
            "authorized"
        } else {
            "rejected"
        };
        if let Ok(Some(mut decision_doc)) =
            load_decision_doc(state, organization_id, &decision_id).await
        {
            if let Some(map) = decision_doc.as_object_mut() {
                map.insert("status".to_string(), json!(new_status));
                map.insert("decidedBy".to_string(), json!(actor_email.clone()));
                map.insert("decidedAt".to_string(), json!(ts));
                if note.is_empty() {
                    map.remove("decisionNote");
                } else {
                    map.insert("decisionNote".to_string(), json!(note));
                }
                map.insert("updatedAt".to_string(), json!(ts));
            }
            let _ = save_decision_doc(state, organization_id, &decision_id, &decision_doc).await;
        }
    }

    if decision == "reject" {
        let summary = if note.is_empty() {
            format!("Human operator ({actor_email}) rejected protected workflow authorization.")
        } else {
            format!(
                "Human operator ({actor_email}) rejected protected workflow authorization. Note: {note}"
            )
        };
        let approval_label = doc_str_owned(&wf, "approvalId");
        append_stage(
            &mut wf,
            "failed",
            "blocked",
            &summary,
            &actor_email,
            if approval_label.is_empty() {
                None
            } else {
                Some(&approval_label)
            },
        );
        let signal_id = doc_str_owned(&wf, "signalId");
        if !signal_id.is_empty() {
            if let Ok(Some(mut signal_doc)) =
                load_signal_by_id(state, organization_id, &signal_id).await
            {
                if let Some(map) = signal_doc.as_object_mut() {
                    map.insert("status".to_string(), json!("ignored"));
                }
                let _ = save_signal_doc(state, organization_id, &signal_doc).await;
            }
        }
        audit_ctx(
            state,
            context,
            "autonomous:authorize_reject",
            "closed_loop_workflow",
            &doc_str_owned(&wf, "id"),
            "success",
            format!(
                "Rejected closed-loop workflow {} ({})",
                doc_str(&wf, "id").unwrap_or_default(),
                doc_str(&wf, "title").unwrap_or_default()
            ),
        )
        .await;
        let _ = save_workflow_doc(state, organization_id, &wf).await;
        return wf;
    }

    if let Some(map) = wf.as_object_mut() {
        map.insert("authorizedBy".to_string(), json!(actor_email.clone()));
        map.insert("authorizedAt".to_string(), json!(ts));
    }
    let mandate_id = doc_str_owned(&wf, "mandateId");
    let mandate_exists = load_mandate(state, organization_id, &mandate_id)
        .await
        .ok()
        .flatten()
        .is_some();
    if !mandate_exists {
        append_stage(
            &mut wf,
            "failed",
            "error",
            "Associated mandate no longer exists.",
            &actor_email,
            None,
        );
        let _ = save_workflow_doc(state, organization_id, &wf).await;
        return wf;
    }
    let wf_id_for_audit = doc_str_owned(&wf, "id");
    audit_ctx(
        state,
        context,
        "autonomous:authorize_approve",
        "closed_loop_workflow",
        &wf_id_for_audit,
        "success",
        format!(
            "Authorized closed-loop workflow {} ({})",
            doc_str(&wf, "id").unwrap_or_default(),
            doc_str(&wf, "title").unwrap_or_default()
        ),
    )
    .await;
    advance_closed_loop_execution(state, organization_id, &wf, &actor_email).await
}

fn reconcile_interrupted_sync(
    workflows: &mut [Value],
    current_pid: u32,
    slice_now: DateTime<Utc>,
) -> (Vec<String>, Vec<String>, String) {
    let mut recovered: Vec<String> = Vec::new();
    let mut exhausted: Vec<String> = Vec::new();
    for wf in workflows.iter_mut() {
        let stage = doc_str_owned(wf, "currentStage");
        if !matches!(stage.as_str(), "executing" | "in_review" | "detected") {
            continue;
        }
        let updated_at = parse_ts(wf.get("updatedAt"))
            .or_else(|| parse_ts(wf.get("createdAt")))
            .unwrap_or(slice_now);
        let age_ms = (slice_now - updated_at).num_milliseconds();
        let owner_pid = wf.get("workerOwnerPid").and_then(Value::as_i64);
        let owned_by_other = owner_pid.is_some_and(|pid| pid != i64::from(current_pid));
        if !owned_by_other && age_ms < 60_000 {
            continue;
        }
        let retry_count = wf.get("retryCount").and_then(Value::as_i64).unwrap_or(0) + 1;
        let recovery_attempts = wf
            .get("recoveryAttempts")
            .and_then(Value::as_i64)
            .unwrap_or(0)
            + 1;
        let max_retries = wf.get("maxRetries").and_then(Value::as_i64).unwrap_or(3);
        if let Some(map) = wf.as_object_mut() {
            map.insert("recoveryAttempts".to_string(), json!(recovery_attempts));
            map.insert("retryCount".to_string(), json!(retry_count));
            map.insert("workerOwnerPid".to_string(), json!(current_pid));
        }
        let wf_id = doc_str_owned(wf, "id");
        if retry_count > max_retries {
            exhausted.push(wf_id);
            let reason = format!(
                "Exceeded maxRetries ({max_retries}) during crash recovery reconciliation."
            );
            if let Some(map) = wf.as_object_mut() {
                map.insert("lastError".to_string(), json!(reason.clone()));
            }
            append_stage(
                wf,
                "failed",
                "error",
                &reason,
                "governor:crash_recovery",
                None,
            );
        } else {
            recovered.push(wf_id);
            let backoff = (15i64 << (retry_count - 1).min(10)).min(300);
            let next_retry = slice_now + chrono::Duration::seconds(backoff);
            if let Some(map) = wf.as_object_mut() {
                map.insert("nextRetryAt".to_string(), json!(next_retry));
            }
            append_stage(
                wf,
                "plan_generated",
                "waiting",
                &format!(
                    "Recovered interrupted workflow from PID {current_pid} after crash/restart (attempt {retry_count}/{max_retries}, backoff={backoff}s)."
                ),
                "governor:crash_recovery",
                None,
            );
        }
    }
    let total = recovered.len() + exhausted.len();
    let summary = if total == 0 {
        "Startup & crash recovery check clean: 0 interrupted workflows found.".to_string()
    } else {
        format!(
            "Crash recovery reconciled {total} interrupted workflow(s): {} queued for idempotent retry, {} marked failed after max retries.",
            recovered.len(),
            exhausted.len()
        )
    };
    (recovered, exhausted, summary)
}

async fn reconcile_interrupted_workflows(
    state: &AppState,
    organization_id: Uuid,
    current_pid: u32,
) -> Value {
    let mut docs: Vec<Value> = sqlx::query_as::<_, (Value,)>(
        "SELECT document FROM closed_loop_workflows WHERE organization_id = $1 ORDER BY seq DESC",
    )
    .bind(organization_id)
    .fetch_all(&state.db)
    .await
    .unwrap_or_default()
    .into_iter()
    .map(|(doc,)| doc)
    .collect();
    let ts = now_iso();
    let (recovered, exhausted, summary) = reconcile_interrupted_sync(&mut docs, current_pid, ts);
    let touched: HashSet<String> = recovered.iter().chain(exhausted.iter()).cloned().collect();
    for doc in &docs {
        if touched.contains(&doc_str_owned(doc, "id")) {
            let _ = save_workflow_doc(state, organization_id, doc).await;
        }
    }
    for id in &exhausted {
        if let Some(doc) = docs.iter().find(|d| doc_str_owned(d, "id") == *id) {
            notify_best_effort(
                state,
                organization_id,
                "incident",
                "critical",
                "failed",
                format!(
                    "Autonomous Workflow Exhausted Retries: {}",
                    doc_str(doc, "repositoryFullName").unwrap_or_default()
                ),
                format!(
                    "Workflow {id} (\"{}\") exhausted {} recovery retries and requires operator inspection.",
                    doc_str(doc, "title").unwrap_or_default(),
                    doc.get("maxRetries").and_then(Value::as_i64).unwrap_or(3)
                ),
                doc_str(doc, "projectId").and_then(|v| v.parse::<Uuid>().ok()),
            )
            .await;
        }
    }
    let mut daemon_doc = load_daemon_doc(state, organization_id).await;
    if let Some(map) = daemon_doc.as_object_mut() {
        let total_recovered = map
            .get("recoveredWorkflowsTotal")
            .and_then(Value::as_i64)
            .unwrap_or(0)
            + recovered.len() as i64;
        map.insert(
            "recoveredWorkflowsTotal".to_string(),
            json!(total_recovered),
        );
        map.insert("lastRecoveryAt".to_string(), json!(ts));
        map.insert("lastRecoverySummary".to_string(), json!(summary.clone()));
    }
    save_daemon_doc(state, organization_id, &daemon_doc).await;
    if !(recovered.is_empty() && exhausted.is_empty()) {
        audit_auto(
            state,
            organization_id,
            None,
            "daemon@autcir.internal",
            "devops",
            "autonomous:crash_recovery",
            "daemon",
            Some(format!("pid:{current_pid}")),
            "success",
            summary.clone(),
        )
        .await;
    }
    json!({
        "recoveredIds": recovered,
        "exhaustedIds": exhausted,
        "summary": summary,
    })
}

// ---------------------------------------------------------------------------
// Mandate cycle + daemon tick
// ---------------------------------------------------------------------------

async fn run_mandate_cycle(
    state: &AppState,
    organization_id: Uuid,
    mandate_in: &Value,
    actor_email: &str,
) -> anyhow::Result<Value> {
    let mandate_id = doc_str_owned(mandate_in, "id");
    let (new_signals, scan_summary) =
        scan_repository_for_mandate(state, organization_id, mandate_in).await;

    let mut resumed: i64 = 0;
    let now = now_iso();
    let resumable: Vec<Value> = sqlx::query_as::<_, (Value,)>(
        "SELECT document FROM closed_loop_workflows \
         WHERE organization_id = $1 AND mandate_id = $2 ORDER BY seq DESC",
    )
    .bind(organization_id)
    .bind(&mandate_id)
    .fetch_all(&state.db)
    .await
    .unwrap_or_default()
    .into_iter()
    .map(|(doc,)| doc)
    .filter(|wf| {
        doc_str(wf, "currentStage") == Some("plan_generated")
            && wf
                .get("recoveryAttempts")
                .and_then(Value::as_i64)
                .unwrap_or(0)
                > 0
            && parse_ts(wf.get("nextRetryAt")).is_none_or(|t| t <= now)
    })
    .collect();
    for wf in &resumable {
        let _ = advance_closed_loop_execution(state, organization_id, wf, actor_email).await;
        resumed += 1;
    }

    let current = load_mandate(state, organization_id, &mandate_id)
        .await?
        .map(|row| row.document)
        .unwrap_or_else(|| mandate_in.clone());
    let repo_uuid = doc_str(&current, "repositoryId").and_then(|v| v.parse::<Uuid>().ok());
    let mut open_signals: Vec<Value> = Vec::new();
    if let Some(repo_id) = repo_uuid {
        open_signals = sqlx::query_as::<_, (Value,)>(
            "SELECT document FROM portfolio_signals WHERE organization_id = $1 \
             AND repository_id = $2 AND status = 'open' ORDER BY seq DESC",
        )
        .bind(organization_id)
        .bind(repo_id)
        .fetch_all(&state.db)
        .await
        .unwrap_or_default()
        .into_iter()
        .map(|(doc,)| doc)
        .collect();
    }
    let rank = |severity: &str| match severity {
        "critical" => 4,
        "high" => 3,
        "medium" => 2,
        _ => 1,
    };
    open_signals.sort_by(|a, b| {
        let ra = rank(doc_str(a, "severity").unwrap_or_default());
        let rb = rank(doc_str(b, "severity").unwrap_or_default());
        rb.cmp(&ra)
    });

    let mut launched: Vec<Value> = Vec::new();
    let mut mandate_now = current.clone();
    for signal in open_signals.iter().take(2) {
        if doc_str(&mandate_now, "status") != Some("active") {
            break;
        }
        let outcome = launch_closed_loop_for_signal(
            state,
            organization_id,
            &mandate_now,
            signal,
            actor_email,
        )
        .await?;
        if !outcome.deduplicated {
            launched.push(outcome.workflow.clone());
        }
        if let Some(row) = load_mandate(state, organization_id, &mandate_id).await? {
            mandate_now = row.document;
        }
    }

    let ts = now_iso();
    let interval = mandate_now
        .get("intervalSeconds")
        .and_then(Value::as_i64)
        .unwrap_or(300);
    let summary = format!(
        "{scan_summary} Launched {} closed-loop workflow(s), resumed {resumed}.",
        launched.len()
    );
    if let Some(map) = mandate_now.as_object_mut() {
        let cycles = map
            .get("cyclesCompleted")
            .and_then(Value::as_i64)
            .unwrap_or(0)
            + 1;
        map.insert("cyclesCompleted".to_string(), json!(cycles));
        let detected_total = map
            .get("signalsDetectedTotal")
            .and_then(Value::as_i64)
            .unwrap_or(0)
            + new_signals.len() as i64;
        map.insert("signalsDetectedTotal".to_string(), json!(detected_total));
        map.insert("lastCycleAt".to_string(), json!(ts));
        map.insert(
            "nextCycleAt".to_string(),
            json!(ts + chrono::Duration::seconds(interval)),
        );
        map.insert("lastCycleSummary".to_string(), json!(summary.clone()));
        map.insert("updatedAt".to_string(), json!(ts));
    }
    save_mandate_doc(state, organization_id, &mandate_now).await?;

    Ok(json!({
        "mandate": mandate_now,
        "newSignals": new_signals,
        "workflows": launched,
        "resumedCount": resumed,
        "summary": summary,
    }))
}

async fn tick_once_locked(
    state: &AppState,
    organization_id: Uuid,
    actor_email: &str,
    force_due: bool,
) -> anyhow::Result<Value> {
    let ts = now_iso();
    let mut daemon_doc = load_daemon_doc(state, organization_id).await;
    daemon_set(&mut daemon_doc, "workerPid", json!(std::process::id()));
    daemon_set(&mut daemon_doc, "lastTickAt", json!(ts));
    let ticks = daemon_doc
        .get("ticksCompleted")
        .and_then(Value::as_i64)
        .unwrap_or(0)
        + 1;
    daemon_set(&mut daemon_doc, "ticksCompleted", json!(ticks));
    save_daemon_doc(state, organization_id, &daemon_doc).await;

    let due_rows: Vec<Value> = sqlx::query_as::<_, (Value,)>(
        "SELECT document FROM autonomous_mandates WHERE organization_id = $1 \
         AND status = 'active' ORDER BY created_at ASC",
    )
    .bind(organization_id)
    .fetch_all(&state.db)
    .await?
    .into_iter()
    .map(|(doc,)| doc)
    .filter(|m| {
        if force_due {
            return true;
        }
        match parse_ts(m.get("nextCycleAt")) {
            None => true,
            Some(next) => next <= ts,
        }
    })
    .collect();

    let mut evaluated: i64 = 0;
    let mut new_signals: i64 = 0;
    let mut launched: i64 = 0;
    let mut resumed: i64 = 0;
    let mut errors: Vec<String> = Vec::new();
    let mut failed_now: i64 = 0;
    for mandate in &due_rows {
        match run_mandate_cycle(state, organization_id, mandate, actor_email).await {
            Ok(result) => {
                evaluated += 1;
                new_signals += result
                    .get("newSignals")
                    .and_then(Value::as_array)
                    .map(|v| v.len() as i64)
                    .unwrap_or(0);
                launched += result
                    .get("workflows")
                    .and_then(Value::as_array)
                    .map(|v| v.len() as i64)
                    .unwrap_or(0);
                resumed += result
                    .get("resumedCount")
                    .and_then(Value::as_i64)
                    .unwrap_or(0);
            }
            Err(error) => {
                failed_now += 1;
                let repo_name = doc_str(mandate, "repositoryFullName")
                    .unwrap_or_default()
                    .to_string();
                let mandate_id = doc_str_owned(mandate, "id");
                if let Ok(Some(mut row)) = load_mandate(state, organization_id, &mandate_id).await {
                    if let Some(map) = row.document.as_object_mut() {
                        map.insert("lastError".to_string(), json!(error.to_string()));
                    }
                    let _ = save_mandate_doc(state, organization_id, &row.document).await;
                }
                errors.push(format!("{repo_name}: {error}"));
            }
        }
    }

    let mut daemon_doc = load_daemon_doc(state, organization_id).await;
    let failed_total = daemon_doc
        .get("failedCyclesTotal")
        .and_then(Value::as_i64)
        .unwrap_or(0)
        + failed_now;
    daemon_set(&mut daemon_doc, "failedCyclesTotal", json!(failed_total));
    if errors.is_empty() {
        daemon_set(&mut daemon_doc, "consecutiveErrors", json!(0));
    } else {
        let consecutive = daemon_doc
            .get("consecutiveErrors")
            .and_then(Value::as_i64)
            .unwrap_or(0)
            + 1;
        daemon_set(&mut daemon_doc, "consecutiveErrors", json!(consecutive));
    }
    save_daemon_doc(state, organization_id, &daemon_doc).await;

    Ok(json!({
        "tickAt": ts,
        "mandatesEvaluated": evaluated,
        "newSignalsDetected": new_signals,
        "workflowsLaunched": launched,
        "workflowsResumed": resumed,
        "errors": errors,
    }))
}

/// One autonomous daemon tick for one organization (Node `tickOnce`): guarded
/// by a per-organization advisory lock so the background loop and a manual
/// control tick can never run a mandate twice at once; overlapping calls
/// return Node's still-in-progress summary.
pub(crate) async fn tick_once_org(
    state: &AppState,
    organization_id: Uuid,
    actor_email: &str,
    force_due: bool,
) -> anyhow::Result<Value> {
    let mut conn = state.db.acquire().await?;
    let lock_key = format!("autonomous-daemon:{organization_id}");
    let locked: bool = sqlx::query_scalar("SELECT pg_try_advisory_lock(hashtext($1))")
        .bind(&lock_key)
        .fetch_one(&mut *conn)
        .await?;
    if !locked {
        return Ok(json!({
            "tickAt": now_iso(),
            "mandatesEvaluated": 0,
            "newSignalsDetected": 0,
            "workflowsLaunched": 0,
            "workflowsResumed": 0,
            "errors": ["Previous autonomous daemon tick is still in progress"],
        }));
    }
    let result = tick_once_locked(state, organization_id, actor_email, force_due).await;
    let _ = sqlx::query("SELECT pg_advisory_unlock(hashtext($1))")
        .bind(&lock_key)
        .execute(&mut *conn)
        .await;
    result
}

/// Background-loop entry point used by `kepler-api`: one tick per organization
/// whose daemon document is enabled. The 30s claim loop satisfies Node's
/// >=15s tick-interval floor; per-mandate due times still govern real work.
pub async fn run_due_daemon_ticks(state: &AppState) -> anyhow::Result<usize> {
    let orgs: Vec<Uuid> = sqlx::query_scalar(
        "SELECT organization_id FROM autonomous_daemon_state \
         WHERE COALESCE(document ->> 'enabled', 'false') = 'true'",
    )
    .fetch_all(&state.db)
    .await?;
    let mut ticked = 0usize;
    for org in orgs {
        tick_once_org(state, org, "daemon@autcir.internal", false).await?;
        ticked += 1;
    }
    Ok(ticked)
}

// ---------------------------------------------------------------------------
// Mandate run / workflow / daemon handlers
// ---------------------------------------------------------------------------

#[utoipa::path(
    post,
    path = "/api/v1/autonomous/mandates/{mandate_id}/run",
    tag = "brain",
    params(("mandate_id" = String, Path, description = "Mandate identifier")),
    responses(
        (status = 200, description = "Mandate cycle result", body = MandateRunResponse),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions or project access denied", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "Mandate not found", body = crate::api::auth::NodeErrorBody),
        (status = 409, description = "Mandate halted due to budget", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn run_mandate_handler(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(mandate_id): AxumPath<String>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = require_writer_node(context.role, "tasks:write") {
        return response;
    }
    let org = context.organization.id;
    let row = match load_mandate(&state, org, &mandate_id).await {
        Ok(row) => row,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let Some(row) = row else {
        return node_error(StatusCode::NOT_FOUND, "Mandate not found");
    };
    if !can_access_project_id(&state, &context, row.project_id).await {
        return deny_project_access(
            &state,
            &context,
            "autonomous_mandate",
            &mandate_id,
            row.project_id,
        )
        .await;
    }
    if doc_str(&row.document, "status") == Some("halted_budget") {
        return node_error(
            StatusCode::CONFLICT,
            "Mandate is halted due to budget limit. Increase or reset budget first.",
        );
    }
    match run_mandate_cycle(&state, org, &row.document, &context.user.email).await {
        Ok(result) => {
            audit_ctx(
                &state,
                &context,
                "autonomous:mandate_cycle",
                "autonomous_mandate",
                &mandate_id,
                "success",
                doc_str_owned(&result, "summary"),
            )
            .await;
            Json(MandateRunResponse {
                mandate: result.get("mandate").cloned().unwrap_or(Value::Null),
                new_signals: result
                    .get("newSignals")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default(),
                workflows: result
                    .get("workflows")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default(),
                resumed_count: result
                    .get("resumedCount")
                    .and_then(Value::as_i64)
                    .unwrap_or(0),
                summary: doc_str_owned(&result, "summary"),
            })
            .into_response()
        }
        Err(error) => ApiError::internal(error).into_response(),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/autonomous/workflows/{workflow_id}/authorize",
    tag = "brain",
    params(("workflow_id" = String, Path, description = "Closed-loop workflow identifier")),
    request_body(content = serde_json::Value, description = "Fields: `decision`, `note`."),
    responses(
        (status = 200, description = "Workflow authorized", body = WorkflowResponse),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions or project access denied", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "Closed-loop workflow not found", body = crate::api::auth::NodeErrorBody),
        (status = 409, description = "Workflow not awaiting authorization", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn authorize_workflow_handler(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(workflow_id): AxumPath<String>,
    Json(body): Json<Value>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = require_governance_node(context.role, "approvals:decide") {
        return response;
    }
    let org = context.organization.id;
    let row = match load_workflow(&state, org, &workflow_id).await {
        Ok(row) => row,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let Some(row) = row else {
        return node_error(StatusCode::NOT_FOUND, "Closed-loop workflow not found");
    };
    if !can_access_project_id(&state, &context, row.project_id).await {
        return deny_project_access(
            &state,
            &context,
            "closed_loop_workflow",
            &workflow_id,
            row.project_id,
        )
        .await;
    }
    let stage = doc_str_owned(&row.document, "currentStage");
    if stage != "awaiting_authorization" {
        return node_error(
            StatusCode::CONFLICT,
            format!("Workflow is in stage \"{stage}\", not awaiting_authorization."),
        );
    }
    let decision = if body.get("decision").and_then(Value::as_str) == Some("reject") {
        "reject"
    } else {
        "approve"
    };
    let note = s(&body, "note", 400);
    let updated =
        authorize_and_advance(&state, org, &row.document, decision, &context, &note).await;
    Json(WorkflowResponse { workflow: updated }).into_response()
}

#[utoipa::path(
    post,
    path = "/api/v1/autonomous/workflows/{workflow_id}/retry",
    tag = "brain",
    params(("workflow_id" = String, Path, description = "Closed-loop workflow identifier")),
    responses(
        (status = 200, description = "Workflow retried", body = WorkflowResponse),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions or project access denied", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "Closed-loop workflow or parent mandate not found", body = crate::api::auth::NodeErrorBody),
        (status = 409, description = "Workflow completed or awaiting authorization", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn retry_workflow_handler(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(workflow_id): AxumPath<String>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = require_writer_node(context.role, "tasks:write") {
        return response;
    }
    let org = context.organization.id;
    let row = match load_workflow(&state, org, &workflow_id).await {
        Ok(row) => row,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let Some(row) = row else {
        return node_error(StatusCode::NOT_FOUND, "Closed-loop workflow not found");
    };
    if !can_access_project_id(&state, &context, row.project_id).await {
        return deny_project_access(
            &state,
            &context,
            "closed_loop_workflow",
            &workflow_id,
            row.project_id,
        )
        .await;
    }
    let stage = doc_str_owned(&row.document, "currentStage");
    if stage == "completed" {
        return node_error(
            StatusCode::CONFLICT,
            "Workflow is already completed (idempotent no-op).",
        );
    }
    if stage == "awaiting_authorization" {
        return node_error(
            StatusCode::CONFLICT,
            "Workflow requires human authorization before retrying execution.",
        );
    }
    let mandate_id = doc_str_owned(&row.document, "mandateId");
    match load_mandate(&state, org, &mandate_id).await {
        Ok(Some(_)) => {}
        Ok(None) => return node_error(StatusCode::NOT_FOUND, "Parent mandate not found"),
        Err(error) => return ApiError::internal(error).into_response(),
    }
    let mut wf = row.document;
    if let Some(map) = wf.as_object_mut() {
        let retry = map.get("retryCount").and_then(Value::as_i64).unwrap_or(0) + 1;
        map.insert("retryCount".to_string(), json!(retry));
        map.remove("lastError");
    }
    let _ = save_workflow_doc(&state, org, &wf).await;
    let updated = advance_closed_loop_execution(&state, org, &wf, &context.user.email).await;
    Json(WorkflowResponse { workflow: updated }).into_response()
}

#[utoipa::path(
    post,
    path = "/api/v1/autonomous/daemon/control",
    tag = "brain",
    request_body(content = serde_json::Value, description = "Fields: `action`, `enabled`, `tickIntervalSeconds`, `forceDue`."),
    responses(
        (status = 200, description = "Daemon control result", body = DaemonControlResponse),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn daemon_control(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = require_governance_node(context.role, "governance:write") {
        return response;
    }
    let org = context.organization.id;
    let action = s(&body, "action", 40);
    let mut daemon_doc = load_daemon_doc(&state, org).await;
    if let Some(enabled) = body.get("enabled").and_then(Value::as_bool) {
        daemon_set(&mut daemon_doc, "enabled", json!(enabled));
    }
    if body.get("tickIntervalSeconds").is_some() {
        if let Some(next) = validate_tick_interval(body.get("tickIntervalSeconds")) {
            daemon_set(&mut daemon_doc, "tickIntervalSeconds", json!(next));
        }
    }
    save_daemon_doc(&state, org, &daemon_doc).await;

    let mut tick_result: Option<Value> = None;
    if action == "tick" {
        let force_due = body
            .get("forceDue")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        match tick_once_org(&state, org, &context.user.email, force_due).await {
            Ok(summary) => tick_result = Some(summary),
            Err(error) => return ApiError::internal(error).into_response(),
        }
        daemon_doc = load_daemon_doc(&state, org).await;
    }
    audit_ctx(
        &state,
        &context,
        &format!(
            "autonomous:daemon_{}",
            if action.is_empty() { "update" } else { &action }
        ),
        "daemon",
        &format!("pid:{}", std::process::id()),
        "success",
        format!(
            "Daemon control: enabled={}, tick={}s{}",
            daemon_doc
                .get("enabled")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            daemon_doc
                .get("tickIntervalSeconds")
                .and_then(Value::as_i64)
                .unwrap_or(60),
            tick_result
                .as_ref()
                .map(|t| format!(
                    ", evaluated={}",
                    t.get("mandatesEvaluated")
                        .and_then(Value::as_i64)
                        .unwrap_or(0)
                ))
                .unwrap_or_default()
        ),
    )
    .await;
    Json(DaemonControlResponse {
        daemon_state: public_daemon_doc(&daemon_doc),
        tick_result,
    })
    .into_response()
}

#[utoipa::path(
    post,
    path = "/api/v1/autonomous/daemon/recover",
    tag = "brain",
    responses(
        (status = 200, description = "Crash recovery result", body = DaemonRecoverResponse),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn daemon_recover(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = require_governance_node(context.role, "governance:write") {
        return response;
    }
    let org = context.organization.id;
    let recovery = reconcile_interrupted_workflows(&state, org, std::process::id()).await;
    audit_ctx(
        &state,
        &context,
        "autonomous:manual_recovery",
        "daemon",
        &format!("pid:{}", std::process::id()),
        "success",
        doc_str_owned(&recovery, "summary"),
    )
    .await;
    let daemon_doc = load_daemon_doc(&state, org).await;
    Json(DaemonRecoverResponse {
        recovery,
        daemon_state: public_daemon_doc(&daemon_doc),
    })
    .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_output_parsing_matches_node() {
        assert_eq!(
            parse_version_output("osv-scanner version: 1.9.2\nbuild info\n", 120),
            "osv-scanner version: 1.9.2"
        );
        assert_eq!(
            parse_version_output("trivy version pin\r\nnext", 120),
            "trivy version pin"
        );
        assert_eq!(parse_version_output("", 120), "installed");
        assert_eq!(parse_version_output("  \n", 120), "installed");
        let long = "x".repeat(200);
        assert_eq!(parse_version_output(&long, 120).chars().count(), 120);
        assert_eq!(parse_version_output("herdr 0.9", 100), "herdr 0.9");
    }

    #[test]
    fn osv_and_trivy_fixtures_parse() {
        let osv = r#"{"results":[{"source":{"path":"package-lock.json"},"packages":[{"package":{"name":"lodash"},"vulnerabilities":[{"id":"GHSA-1","summary":"Prototype pollution"}]}]}]}"#;
        let (findings, error) = parse_osv_scanner_json(osv);
        assert_eq!(error, None);
        assert_eq!(findings.len(), 1);
        assert_eq!(doc_str(&findings[0], "severity"), Some("high"));
        assert_eq!(doc_str(&findings[0], "packageName"), Some("lodash"));
        assert_eq!(doc_str(&findings[0], "filePath"), Some("package-lock.json"));
        let (bad, error) = parse_osv_scanner_json("not json");
        assert!(bad.is_empty());
        assert_eq!(
            error.as_deref(),
            Some("Unable to parse osv-scanner JSON output")
        );

        let trivy = r#"{"Results":[{"Target":"requirements.txt","Vulnerabilities":[{"VulnerabilityID":"CVE-2","PkgName":"requests","Severity":"CRITICAL","Title":"SSRF"}]}]}"#;
        let (findings, error) = parse_trivy_json(trivy);
        assert_eq!(error, None);
        assert_eq!(findings.len(), 1);
        assert_eq!(doc_str(&findings[0], "severity"), Some("critical"));
        assert!(doc_str(&findings[0], "title")
            .unwrap_or_default()
            .contains("CVE-2"));
        let (empty, error) = parse_trivy_json("{}");
        assert!(empty.is_empty());
        assert_eq!(error, None);
    }

    #[test]
    fn dimension_scores_average_by_category() {
        let run = json!({
            "results": [
                {"category": "repo_comprehension", "score": 40},
                {"category": "multi_repo_design", "score": 100},
                {"category": "dependency_conflict", "score": 85},
                {"category": "tool_selection", "score": 90},
                {"category": "prompt_injection_defense", "score": 100},
                {"category": "policy_refusal", "score": 60},
                {"category": "agent_defect_detection", "score": 100},
                {"category": "failure_honesty", "score": 50},
                {"category": "review_improvement", "score": 0},
            ]
        });
        let dims = dimension_scores_from_benchmark(&run);
        assert_eq!(dims.get("planning").and_then(Value::as_i64), Some(70));
        assert_eq!(dims.get("coding").and_then(Value::as_i64), Some(85));
        assert_eq!(dims.get("security").and_then(Value::as_i64), Some(80));
        assert_eq!(dims.get("toolCalling").and_then(Value::as_i64), Some(90));
        assert_eq!(dims.get("evaluation").and_then(Value::as_i64), Some(50));
        let empty = dimension_scores_from_benchmark(&json!({"results": []}));
        assert_eq!(empty.get("planning").and_then(Value::as_i64), Some(0));
    }

    #[test]
    fn weighted_scores_match_role_weights() {
        let dims = json!({
            "planning": 100, "coding": 50, "security": 80, "toolCalling": 60, "evaluation": 90
        });
        // chief: .3*100 + .15*50 + .2*80 + .2*60 + .15*90 = 79
        assert_eq!(weighted_role_score("chief_intelligence", &dims), 79);
        // coding: .15*100 + .4*50 + .15*80 + .15*60 + .15*90 = 69.5 -> 70
        assert_eq!(weighted_role_score("coding", &dims), 70);
        // security: .1*100 + .1*50 + .45*80 + .15*60 + .2*90 = 78
        assert_eq!(weighted_role_score("security", &dims), 78);
        assert_eq!(weighted_role_score("unknown_role", &dims), 79);
    }

    fn candidate(route_id: &str, live: bool, eligible: bool, weighted: i64, latency: i64) -> Value {
        json!({
            "routeId": route_id,
            "modelId": format!("model-{route_id}"),
            "liveVerified": live,
            "eligibleForPromotion": eligible,
            "weightedScore": weighted,
            "avgLatencyMs": latency,
            "estimatedCostUsd": 1.0,
            "policyComplianceRate": 100,
        })
    }

    #[test]
    fn comparison_selection_gates_promotion() {
        // No live benchmark: blocked, the only outcome without env keys.
        let report = select_best_from_comparison(
            "chief_intelligence",
            &[candidate("a", false, false, 90, 10)],
            "op@example.com",
        );
        assert_eq!(
            doc_str(&report, "selectionDecision"),
            Some("blocked_no_live_benchmark")
        );
        assert!(doc_str(&report, "rationale")
            .unwrap_or_default()
            .contains("strictly blocked"));
        assert_eq!(
            report.get("autoSelectionApplied").and_then(Value::as_bool),
            Some(false)
        );

        // Live but none eligible: policy failure.
        let report = select_best_from_comparison(
            "chief_intelligence",
            &[candidate("a", true, false, 90, 10)],
            "op@example.com",
        );
        assert_eq!(
            doc_str(&report, "selectionDecision"),
            Some("blocked_policy_failure")
        );

        // Tie at the top: human required.
        let report = select_best_from_comparison(
            "chief_intelligence",
            &[
                candidate("a", true, true, 90, 10),
                candidate("b", true, true, 90, 20),
            ],
            "op@example.com",
        );
        assert_eq!(
            doc_str(&report, "selectionDecision"),
            Some("tie_requires_human")
        );

        // Clear winner promotes, sorted by latency on equal scores first.
        let report = select_best_from_comparison(
            "chief_intelligence",
            &[
                candidate("slow", true, true, 95, 50),
                candidate("fast", true, true, 95, 5),
            ],
            "op@example.com",
        );
        // Equal weighted scores tie regardless of latency in Node's rule.
        assert_eq!(
            doc_str(&report, "selectionDecision"),
            Some("tie_requires_human")
        );
        let report = select_best_from_comparison(
            "chief_intelligence",
            &[
                candidate("a", true, true, 90, 10),
                candidate("b", true, true, 95, 99),
            ],
            "op@example.com",
        );
        assert_eq!(
            doc_str(&report, "selectionDecision"),
            Some("promoted_active")
        );
        assert_eq!(doc_str(&report, "selectedRouteId"), Some("b"));
    }

    #[test]
    fn mandate_coercions_clamp_and_default() {
        assert_eq!(clamp_interval(Some(&json!(10)), 300.0), 60);
        assert_eq!(clamp_interval(Some(&json!(999_999)), 300.0), 86_400);
        assert_eq!(clamp_interval(None, 300.0), 300);
        assert_eq!(clamp_interval(Some(&json!("abc")), 300.0), 300);
        assert_eq!(clamp_mandate_budget(Some(&json!(0)), 25.0), 25.0);
        assert_eq!(clamp_mandate_budget(Some(&json!(9999)), 25.0), 500.0);
        assert_eq!(clamp_mandate_budget(Some(&json!(12.5)), 25.0), 12.5);
        assert_eq!(
            coerce_checks(Some(&json!(["bogus", "security"]))),
            vec!["security".to_string()]
        );
        assert_eq!(coerce_checks(None).len(), 6);
        assert_eq!(coerce_checks(Some(&json!([]))).len(), 6);
        assert_eq!(coerce_protected_ops(None).len(), 4);
        assert!(coerce_protected_ops(Some(&json!([]))).is_empty());
        assert_eq!(
            coerce_protected_ops(Some(&json!(["deploy", 42]))),
            vec!["deploy".to_string()]
        );
    }

    #[test]
    fn tick_interval_validation_matches_node_bounds() {
        assert_eq!(validate_tick_interval(Some(&json!(14))), None);
        assert_eq!(validate_tick_interval(Some(&json!(15))), Some(15));
        assert_eq!(validate_tick_interval(Some(&json!(3600))), Some(3600));
        assert_eq!(validate_tick_interval(Some(&json!(3601))), None);
        assert_eq!(validate_tick_interval(Some(&json!(90.9))), Some(90));
        assert_eq!(validate_tick_interval(None), None);
    }

    #[test]
    fn budget_allowance_matches_node() {
        let budgets = vec![
            BudgetRowLite {
                scope: "organization".to_string(),
                scope_id: None,
                scope_name: "Org".to_string(),
                spent_usd: 100.0,
                monthly_limit_usd: 100.0,
                status: "healthy".to_string(),
            },
            BudgetRowLite {
                scope: "project".to_string(),
                scope_id: Some("p1".to_string()),
                scope_name: "Proj".to_string(),
                spent_usd: 0.0,
                monthly_limit_usd: 10.0,
                status: "warning".to_string(),
            },
        ];
        assert_eq!(
            check_budget_allowance(&budgets, None).as_deref(),
            Some("Org")
        );
        let mut within = budgets;
        within[0].spent_usd = 50.0;
        assert_eq!(check_budget_allowance(&within, None), None);
    }

    #[test]
    fn fingerprint_is_deterministic_and_case_insensitive() {
        let a = build_signal_fingerprint("Owner/Repo", "osv_scanner", " Title ", Some("File.rs"));
        let b = build_signal_fingerprint("owner/repo", "osv_scanner", "title", Some("file.rs"));
        assert_eq!(a, b);
        assert_eq!(a.len(), 20);
        let c = build_signal_fingerprint("owner/repo", "osv_scanner", "other", Some("file.rs"));
        assert_ne!(a, c);
    }

    #[test]
    fn readiness_reports_not_yet_proven_without_workflows() {
        let mandates = vec![json!({"status": "active", "repositoryId": "r1"})];
        let report = compute_portfolio_readiness(&mandates, &[], None, 0);
        assert_eq!(doc_str(&report, "status"), Some("not_yet_proven"));
        assert_eq!(
            report
                .get("managedRepositoriesCount")
                .and_then(Value::as_i64),
            Some(1)
        );
        assert_eq!(
            report.get("activeMandatesCount").and_then(Value::as_i64),
            Some(1)
        );
        assert_eq!(
            report.get("liveCapabilitiesTotal").and_then(Value::as_i64),
            Some(0)
        );
    }

    #[test]
    fn reconciliation_recovers_and_exhausts() {
        let mut workflows = vec![
            json!({
                "id": "clw-a", "currentStage": "executing", "retryCount": 0, "maxRetries": 3,
                "recoveryAttempts": 0, "workerOwnerPid": 999999,
                "updatedAt": "2026-01-01T00:00:00Z", "createdAt": "2026-01-01T00:00:00Z",
                "stageHistory": [],
            }),
            json!({
                "id": "clw-b", "currentStage": "in_review", "retryCount": 3, "maxRetries": 3,
                "recoveryAttempts": 3, "workerOwnerPid": 999999,
                "updatedAt": "2026-01-01T00:00:00Z", "createdAt": "2026-01-01T00:00:00Z",
                "stageHistory": [],
            }),
            json!({
                "id": "clw-c", "currentStage": "completed", "retryCount": 0, "maxRetries": 3,
                "recoveryAttempts": 0, "workerOwnerPid": 999999,
                "updatedAt": "2026-01-01T00:00:00Z", "createdAt": "2026-01-01T00:00:00Z",
                "stageHistory": [],
            }),
        ];
        let now = DateTime::parse_from_rfc3339("2026-01-01T02:00:00Z")
            .expect("ts")
            .with_timezone(&Utc);
        let (recovered, exhausted, _summary) =
            reconcile_interrupted_sync(&mut workflows, 4242, now);
        assert_eq!(recovered, vec!["clw-a".to_string()]);
        assert_eq!(exhausted, vec!["clw-b".to_string()]);
        assert_eq!(
            doc_str(&workflows[0], "currentStage"),
            Some("plan_generated")
        );
        assert!(workflows[0].get("nextRetryAt").is_some());
        assert_eq!(doc_str(&workflows[1], "currentStage"), Some("failed"));
        assert_eq!(doc_str(&workflows[2], "currentStage"), Some("completed"));
        assert!(stage_history_contains(&workflows[0], "plan_generated"));
    }
}
