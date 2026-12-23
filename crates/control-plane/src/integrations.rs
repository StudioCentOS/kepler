//! Integrations registry (R7): the fixed provider catalog with per-organization
//! configuration, sealed secrets (vault first, env fallback), health checks, and
//! the redacted operator backup export. Health-check HTTP mirrors Node's
//! `integrations/{github,eros,openhands}.ts` semantics.

use std::time::Instant;

use axum::{
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::{json, Value};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{
    api::auth::node_error,
    audit::NewAudit,
    auth::AuthContext,
    brain::plan_engine::redact_secrets,
    error::ApiError,
    state::AppState,
    store_core::{probes, secrets, urls},
};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/integrations", get(list_integrations))
        .route(
            "/api/v1/integrations/{integration_id}",
            axum::routing::put(configure_integration),
        )
        .route(
            "/api/v1/integrations/{integration_id}/test",
            post(test_integration),
        )
        .route(
            "/api/v1/integrations/{integration_id}/disconnect",
            post(disconnect_integration),
        )
        .route("/api/v1/governance/backup", post(export_backup))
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
    // integrations:write / governance:write collapse to Owner/Admin (no devops role).
    if role.can_manage_members() {
        Ok(())
    } else {
        Err(node_error(
            StatusCode::FORBIDDEN,
            format!("Insufficient role permissions ({permission} required)"),
        ))
    }
}

struct IntegrationSeed {
    id: &'static str,
    name: &'static str,
    tier: &'static str,
    description: &'static str,
    capabilities: &'static [&'static str],
}

const INTEGRATION_SEEDS: &[IntegrationSeed] = &[
    IntegrationSeed {
        id: "eros",
        name: "EROS Control Plane",
        tier: "P0",
        description: "Versioned PostgreSQL control plane for canonical projects, tasks, runs, policies, budgets, and approvals.",
        capabilities: &["projects", "tasks", "runs", "approvals", "policies", "budgets", "audit"],
    },
    IntegrationSeed {
        id: "github",
        name: "GitHub REST API",
        tier: "P0",
        description: "Live repository metadata, branches, commits, pull requests, issues, Actions CI/CD workflows, and releases.",
        capabilities: &["repositories", "pull_requests", "commits", "issues", "actions_ci", "releases"],
    },
    IntegrationSeed {
        id: "openhands",
        name: "OpenHands Agent Server",
        tier: "P0",
        description: "External coding & DevOps agent execution server. Kepler supervises and approves without running code locally.",
        capabilities: &["dispatch_run", "stop_run", "event_stream", "health_check"],
    },
    IntegrationSeed {
        id: "herdr",
        name: "Herdr Multi-CLI Execution Fabric",
        tier: "P0",
        description: "Replaceable multi-CLI agent runtime & persistent terminal multiplexer (Claude Code, Codex CLI, OpenCode, Gemini CLI, etc.).",
        capabilities: &["multi_cli_panes", "session_resume", "prompt_dispatch", "terminal_capture", "evidence_extraction"],
    },
    IntegrationSeed {
        id: "mcp",
        name: "MCP Server (Streamable HTTP)",
        tier: "P1",
        description: "Model Context Protocol JSON-RPC 2.0 server discovery and tool catalog.",
        capabilities: &["initialize", "tools_list", "health_check"],
    },
    IntegrationSeed {
        id: "claude_code",
        name: "Claude Code Adapter",
        tier: "P1",
        description: "External Claude Code CLI/runner supervision adapter. Contract prepared; runtime execution bridge not yet implemented.",
        capabilities: &["adapter_contract_only"],
    },
    IntegrationSeed {
        id: "codex",
        name: "Codex Adapter",
        tier: "P1",
        description: "External Codex agent runner adapter. Contract prepared; runtime execution bridge not yet implemented.",
        capabilities: &["adapter_contract_only"],
    },
    IntegrationSeed {
        id: "slack",
        name: "Slack Operations Alerts",
        tier: "P2",
        description: "Slack alert delivery is not available in the Kepler desktop workspace.",
        capabilities: &["incident_alerts", "approval_notifications"],
    },
    IntegrationSeed {
        id: "monitoring",
        name: "Monitoring & Cloud Telemetry",
        tier: "P2",
        description: "Prometheus/Grafana/Cloud telemetry ingestion via EROS Control Plane. Not yet implemented.",
        capabilities: &["adapter_contract_only"],
    },
];

fn env_trimmed(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

fn seed_endpoint(id: &str) -> Option<String> {
    match id {
        "eros" => env_trimmed("EROS_API_URL"),
        "github" => Some("https://api.github.com".to_string()),
        "openhands" => env_trimmed("OPENHANDS_API_URL"),
        "herdr" => env_trimmed("HERDR_SOCKET_PATH"),
        _ => None,
    }
}

fn seed_status(id: &str, endpoint: &Option<String>) -> &'static str {
    match id {
        "claude_code" | "codex" | "slack" | "monitoring" => "not_implemented",
        "github" => "unverified",
        "eros" | "openhands" if endpoint.is_some() => "unverified",
        _ => "unconfigured",
    }
}

pub(crate) async fn seed_defaults_if_empty(
    state: &AppState,
    organization_id: Uuid,
) -> anyhow::Result<()> {
    let count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM integrations WHERE organization_id = $1")
            .bind(organization_id)
            .fetch_one(&state.db)
            .await?;
    if count > 0 {
        return Ok(());
    }
    let mut tx = state.db.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtext($1))")
        .bind(format!("integrations:{organization_id}"))
        .execute(&mut *tx)
        .await?;
    // Insert in reverse so seq ASC reproduces Node's array order.
    for seed in INTEGRATION_SEEDS.iter().rev() {
        let endpoint = seed_endpoint(seed.id);
        sqlx::query(
            "INSERT INTO integrations \
                (organization_id, id, name, tier, description, status, endpoint_url, capabilities) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8) \
             ON CONFLICT (organization_id, id) DO NOTHING",
        )
        .bind(organization_id)
        .bind(seed.id)
        .bind(seed.name)
        .bind(seed.tier)
        .bind(seed.description)
        .bind(seed_status(seed.id, &endpoint))
        .bind(endpoint)
        .bind(seed.capabilities)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(())
}

#[derive(sqlx::FromRow)]
pub(crate) struct IntegrationRow {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) tier: String,
    pub(crate) description: String,
    pub(crate) status: String,
    pub(crate) endpoint_url: Option<String>,
    pub(crate) sealed_secret: Option<String>,
    pub(crate) discovered_tools: Option<Value>,
    pub(crate) last_checked_at: Option<DateTime<Utc>>,
    pub(crate) last_latency_ms: Option<i64>,
    pub(crate) last_error: Option<String>,
    pub(crate) rate_limit_remaining: Option<i64>,
    pub(crate) capabilities: Vec<String>,
}

const INTEGRATION_COLUMNS: &str = "id, name, tier, description, status, endpoint_url, \
    sealed_secret, discovered_tools, last_checked_at, last_latency_ms, last_error, \
    rate_limit_remaining, capabilities";

pub(crate) fn env_secret_for(id: &str) -> Option<String> {
    match id {
        "eros" => env_trimmed("EROS_API_TOKEN"),
        "github" => env_trimmed("GITHUB_TOKEN"),
        "openhands" => env_trimmed("OPENHANDS_API_KEY"),
        "slack" => env_trimmed("SLACK_BOT_TOKEN").or_else(|| env_trimmed("SLACK_WEBHOOK_URL")),
        _ => None,
    }
}

pub(crate) fn vault_secret(row: &IntegrationRow) -> Option<String> {
    row.sealed_secret
        .as_deref()
        .and_then(|sealed| secrets::unseal_secret(sealed, &format!("integration:{}", row.id)))
        .filter(|secret| !secret.is_empty())
}

pub(crate) fn effective_secret(row: &IntegrationRow) -> Option<String> {
    vault_secret(row).or_else(|| env_secret_for(&row.id))
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct IntegrationRecord {
    pub id: String,
    pub name: String,
    pub tier: String,
    pub description: String,
    pub status: String,
    #[serde(rename = "endpointUrl", skip_serializing_if = "Option::is_none")]
    pub endpoint_url: Option<String>,
    #[serde(rename = "hasSecret")]
    pub has_secret: bool,
    #[serde(rename = "secretSource")]
    pub secret_source: String,
    #[serde(rename = "lastCheckedAt", skip_serializing_if = "Option::is_none")]
    pub last_checked_at: Option<DateTime<Utc>>,
    #[serde(rename = "lastLatencyMs", skip_serializing_if = "Option::is_none")]
    pub last_latency_ms: Option<i64>,
    #[serde(rename = "lastError", skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
    pub capabilities: Vec<String>,
    #[serde(rename = "discoveredTools", skip_serializing_if = "Option::is_none")]
    pub discovered_tools: Option<Value>,
    #[serde(rename = "rateLimitRemaining", skip_serializing_if = "Option::is_none")]
    pub rate_limit_remaining: Option<i64>,
}

impl From<&IntegrationRow> for IntegrationRecord {
    fn from(row: &IntegrationRow) -> Self {
        let has_vault = vault_secret(row).is_some();
        let has_env = env_secret_for(&row.id).is_some();
        IntegrationRecord {
            id: row.id.clone(),
            name: row.name.clone(),
            tier: row.tier.clone(),
            description: row.description.clone(),
            status: row.status.clone(),
            endpoint_url: row.endpoint_url.clone(),
            has_secret: has_vault || has_env,
            secret_source: if has_vault {
                "vault".to_string()
            } else if has_env {
                "env".to_string()
            } else {
                "none".to_string()
            },
            last_checked_at: row.last_checked_at,
            last_latency_ms: row.last_latency_ms,
            last_error: row.last_error.clone(),
            capabilities: row.capabilities.clone(),
            discovered_tools: row.discovered_tools.clone(),
            rate_limit_remaining: row.rate_limit_remaining,
        }
    }
}

pub(crate) async fn load_integration(
    state: &AppState,
    organization_id: Uuid,
    integration_id: &str,
) -> anyhow::Result<Option<IntegrationRow>> {
    if let Err(error) = seed_defaults_if_empty(state, organization_id).await {
        tracing::warn!(%error, "failed to seed integrations");
    }
    let row = sqlx::query_as::<_, IntegrationRow>(&format!(
        "SELECT {INTEGRATION_COLUMNS} FROM integrations \
         WHERE organization_id = $1 AND id = $2"
    ))
    .bind(organization_id)
    .bind(integration_id)
    .fetch_optional(&state.db)
    .await?;
    Ok(row)
}

async fn load_all_integrations(
    state: &AppState,
    organization_id: Uuid,
) -> anyhow::Result<Vec<IntegrationRow>> {
    seed_defaults_if_empty(state, organization_id).await?;
    let rows = sqlx::query_as::<_, IntegrationRow>(&format!(
        "SELECT {INTEGRATION_COLUMNS} FROM integrations \
         WHERE organization_id = $1 ORDER BY seq ASC"
    ))
    .bind(organization_id)
    .fetch_all(&state.db)
    .await?;
    Ok(rows)
}

async fn audit_integration(
    state: &AppState,
    context: &AuthContext,
    action: &str,
    integration_id: &str,
    outcome: &'static str,
    details: String,
) {
    crate::audit::audit_best_effort(
        &state.db,
        context.organization.id,
        NewAudit {
            actor_user_id: Some(context.user.id),
            actor_email: context.user.email.clone(),
            actor_role: context.role.as_str().to_string(),
            action: action.to_string(),
            resource_type: "integration".to_string(),
            resource_id: Some(integration_id.to_string()),
            outcome,
            details,
        },
    )
    .await;
}

#[derive(Debug, Serialize, ToSchema)]
pub struct IntegrationListResponse {
    pub integrations: Vec<IntegrationRecord>,
}

#[utoipa::path(
    get,
    path = "/api/v1/integrations",
    tag = "brain",
    responses(
        (status = 200, description = "Integrations", body = IntegrationListResponse),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn list_integrations(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    match load_all_integrations(&state, context.organization.id).await {
        Ok(rows) => Json(IntegrationListResponse {
            integrations: rows.iter().map(IntegrationRecord::from).collect(),
        })
        .into_response(),
        Err(error) => ApiError::internal(error).into_response(),
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct IntegrationResponse {
    pub integration: IntegrationRecord,
}

#[utoipa::path(
    put,
    path = "/api/v1/integrations/{integration_id}",
    tag = "brain",
    params(("integration_id" = String, Path, description = "Integration identifier")),
    request_body(content = serde_json::Value, description = "Fields: `endpointUrl`, `secret`."),
    responses(
        (status = 200, description = "Integration configured", body = IntegrationResponse),
        (status = 400, description = "Validation error", body = crate::api::auth::NodeErrorBody),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "Integration not found", body = crate::api::auth::NodeErrorBody),
        (status = 501, description = "Not implemented", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn configure_integration(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(integration_id): Path<String>,
    Json(body): Json<Value>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = require_writer_node(context.role, "integrations:write") {
        return response;
    }
    let org = context.organization.id;
    let row = match load_integration(&state, org, &integration_id).await {
        Ok(row) => row,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let Some(row) = row else {
        return node_error(StatusCode::NOT_FOUND, "Integration not found");
    };
    if row.status == "not_implemented" {
        return node_error(
            StatusCode::NOT_IMPLEMENTED,
            format!("{} is NOT IMPLEMENTED yet.", row.name),
        );
    }
    let previous_endpoint = row.endpoint_url.clone();
    let mut endpoint_url = row.endpoint_url.clone();
    if let Some(raw_endpoint) = body.get("endpointUrl").and_then(Value::as_str) {
        let endpoint = raw_endpoint.trim();
        if !endpoint.is_empty() {
            let checked =
                match urls::validate_external_url(endpoint, urls::allow_private_from_env()) {
                    Ok(url) => url,
                    Err(message) => return node_error(StatusCode::BAD_REQUEST, message),
                };
            if integration_id == "mcp" && checked.scheme() != "https" {
                return node_error(
                    StatusCode::BAD_REQUEST,
                    "Remote MCP connections require HTTPS.",
                );
            }
            endpoint_url = Some(checked.to_string().trim_end_matches('/').to_string());
        } else if integration_id != "github" {
            endpoint_url = None;
        }
    }
    let mut sealed_secret = row.sealed_secret.clone();
    let secret_submitted = body
        .get("secret")
        .and_then(Value::as_str)
        .map(|secret| !secret.trim().is_empty())
        .unwrap_or(false);
    if secret_submitted {
        let secret = body
            .get("secret")
            .and_then(Value::as_str)
            .expect("checked above");
        sealed_secret = Some(secrets::seal_secret(
            secret.trim(),
            &format!("integration:{integration_id}"),
        ));
    } else if integration_id == "mcp" && endpoint_url != previous_endpoint {
        sealed_secret = None;
    }
    let effective = sealed_secret
        .as_deref()
        .and_then(|sealed| secrets::unseal_secret(sealed, &format!("integration:{integration_id}")))
        .filter(|secret| !secret.is_empty())
        .or_else(|| env_secret_for(&integration_id));
    let status = if integration_id == "github" || endpoint_url.is_some() || effective.is_some() {
        "unverified"
    } else {
        "unconfigured"
    };
    let updated = sqlx::query_as::<_, IntegrationRow>(&format!(
        "UPDATE integrations SET endpoint_url = $3, sealed_secret = $4, status = $5, \
            last_checked_at = NULL, last_latency_ms = NULL, last_error = NULL, \
            discovered_tools = NULL, rate_limit_remaining = NULL, updated_at = now() \
         WHERE organization_id = $1 AND id = $2 RETURNING {INTEGRATION_COLUMNS}"
    ))
    .bind(org)
    .bind(&integration_id)
    .bind(endpoint_url.as_deref())
    .bind(sealed_secret.as_deref())
    .bind(status)
    .fetch_one(&state.db)
    .await;
    match updated {
        Ok(row) => {
            let record = IntegrationRecord::from(&row);
            audit_integration(
                &state,
                &context,
                "integration:configure",
                &integration_id,
                "success",
                format!(
                    "Updated configuration for {} (endpoint={}, secretUpdated={})",
                    record.name,
                    record.endpoint_url.as_deref().unwrap_or("default"),
                    secret_submitted
                ),
            )
            .await;
            Json(IntegrationResponse {
                integration: record,
            })
            .into_response()
        }
        Err(error) => ApiError::internal(error).into_response(),
    }
}

pub(crate) struct HealthOutcome {
    pub(crate) ok: bool,
    pub(crate) latency_ms: i64,
    pub(crate) error: Option<String>,
    pub(crate) rate_limit_remaining: Option<i64>,
    pub(crate) discovered_tools: Option<Value>,
}

pub(crate) async fn github_health(token: Option<&str>) -> HealthOutcome {
    let started = Instant::now();
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(12))
        .redirect(reqwest::redirect::Policy::none())
        .build();
    let client = match client {
        Ok(client) => client,
        Err(error) => {
            return HealthOutcome {
                ok: false,
                latency_ms: started.elapsed().as_millis() as i64,
                error: Some(redact_secrets(&error.to_string())),
                rate_limit_remaining: None,
                discovered_tools: None,
            };
        }
    };
    let (path, identity) = if token.is_some() {
        ("/user", None)
    } else {
        ("/rate_limit", Some("unauthenticated (public repos only)"))
    };
    let mut request = client
        .get(format!("https://api.github.com{path}"))
        .header("Accept", "application/vnd.github+json")
        .header("User-Agent", "AutCir-DevOps-Command-Center/1.0")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .timeout(std::time::Duration::from_secs(12));
    if let Some(token) = token {
        request = request.bearer_auth(token);
    }
    let latency_ms = started.elapsed().as_millis() as i64;
    match request.send().await {
        Ok(response) => {
            let status = response.status().as_u16();
            let rate_limit_remaining = response
                .headers()
                .get("x-ratelimit-remaining")
                .and_then(|value| value.to_str().ok())
                .and_then(|value| value.parse::<i64>().ok());
            let text = response.text().await.unwrap_or_default();
            if !(200..300).contains(&status) {
                let mut message = format!("GitHub API error ({status})");
                if let Ok(parsed) = serde_json::from_str::<Value>(&text) {
                    if let Some(body_message) = parsed.get("message").and_then(Value::as_str) {
                        message = format!("{message}: {body_message}");
                    }
                }
                return HealthOutcome {
                    ok: false,
                    latency_ms,
                    error: Some(redact_secrets(&message)),
                    rate_limit_remaining,
                    discovered_tools: None,
                };
            }
            let remaining = if path == "/rate_limit" {
                serde_json::from_str::<Value>(&text)
                    .ok()
                    .and_then(|parsed| {
                        parsed
                            .get("resources")
                            .and_then(|resources| resources.get("core"))
                            .and_then(|core| core.get("remaining"))
                            .and_then(Value::as_i64)
                    })
                    .or(rate_limit_remaining)
            } else {
                rate_limit_remaining
            };
            let _ = identity;
            HealthOutcome {
                ok: true,
                latency_ms,
                error: None,
                rate_limit_remaining: remaining,
                discovered_tools: None,
            }
        }
        Err(error) => HealthOutcome {
            ok: false,
            latency_ms,
            error: Some(redact_secrets(&error.to_string())),
            rate_limit_remaining: None,
            discovered_tools: None,
        },
    }
}

pub(crate) async fn simple_health(
    url: &str,
    token: Option<&str>,
    timeout_secs: u64,
    user_agent: Option<&str>,
) -> HealthOutcome {
    let started = Instant::now();
    let client = match reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(timeout_secs))
        .redirect(reqwest::redirect::Policy::none())
        .build()
    {
        Ok(client) => client,
        Err(error) => {
            return HealthOutcome {
                ok: false,
                latency_ms: 0,
                error: Some(redact_secrets(&error.to_string())),
                rate_limit_remaining: None,
                discovered_tools: None,
            };
        }
    };
    let mut request = client
        .get(url)
        .header("Accept", "application/json")
        .timeout(std::time::Duration::from_secs(timeout_secs));
    if let Some(agent) = user_agent {
        request = request.header("User-Agent", agent);
    }
    if let Some(token) = token {
        request = request.bearer_auth(token);
    }
    let latency_ms = started.elapsed().as_millis() as i64;
    match request.send().await {
        Ok(response) => {
            let status = response.status().as_u16();
            let ok = (200..300).contains(&status);
            HealthOutcome {
                ok,
                latency_ms,
                error: if ok {
                    None
                } else {
                    Some(format!("HTTP {status}"))
                },
                rate_limit_remaining: None,
                discovered_tools: None,
            }
        }
        Err(error) => HealthOutcome {
            ok: false,
            latency_ms,
            error: Some(redact_secrets(&error.to_string())),
            rate_limit_remaining: None,
            discovered_tools: None,
        },
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct IntegrationTestResponse {
    pub ok: bool,
    pub integration: IntegrationRecord,
}

#[utoipa::path(
    post,
    path = "/api/v1/integrations/{integration_id}/test",
    tag = "brain",
    params(("integration_id" = String, Path, description = "Integration identifier")),
    responses(
        (status = 200, description = "Health check result", body = IntegrationTestResponse),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "Integration not found", body = crate::api::auth::NodeErrorBody),
        (status = 501, description = "Not implemented", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn test_integration(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(integration_id): Path<String>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = require_writer_node(context.role, "integrations:write") {
        return response;
    }
    let org = context.organization.id;
    let row = match load_integration(&state, org, &integration_id).await {
        Ok(row) => row,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let Some(row) = row else {
        return node_error(StatusCode::NOT_FOUND, "Integration not found");
    };
    if row.status == "not_implemented" {
        return node_error(
            StatusCode::NOT_IMPLEMENTED,
            format!("{} is NOT IMPLEMENTED yet.", row.name),
        );
    }
    let secret = effective_secret(&row);
    let outcome: HealthOutcome = match integration_id.as_str() {
        "github" => github_health(secret.as_deref()).await,
        "eros" => match row.endpoint_url.as_deref() {
            None => HealthOutcome {
                ok: false,
                latency_ms: 0,
                error: Some("EROS Control Plane endpoint URL is not configured".to_string()),
                rate_limit_remaining: None,
                discovered_tools: None,
            },
            Some(endpoint) => {
                let base = endpoint.trim_end_matches('/');
                let mut health = simple_health(
                    &format!("{base}/api/v1/health"),
                    secret.as_deref(),
                    10,
                    Some("AutCir-DevOps-Command-Center/1.0"),
                )
                .await;
                if !health.ok {
                    if let Some(error) = &health.error {
                        if error.starts_with("HTTP ") {
                            health.error = Some(format!("EROS health probe returned {error}"));
                        }
                    }
                }
                health
            }
        },
        "openhands" => match row.endpoint_url.as_deref() {
            None => HealthOutcome {
                ok: false,
                latency_ms: 0,
                error: Some("OpenHands Agent Server URL is not configured".to_string()),
                rate_limit_remaining: None,
                discovered_tools: None,
            },
            Some(endpoint) => {
                let base = endpoint.trim_end_matches('/');
                let mut health = simple_health(
                    &format!("{base}/api/options/config"),
                    secret.as_deref(),
                    12,
                    None,
                )
                .await;
                if !health.ok {
                    if let Some(error) = &health.error {
                        if error.starts_with("HTTP ") {
                            health.error = Some(format!("OpenHands server responded {error}"));
                        }
                    }
                }
                health
            }
        },
        "mcp" => {
            let endpoint_snapshot = row.endpoint_url.clone();
            let sealed_snapshot = row.sealed_secret.clone();
            let probe = match row.endpoint_url.as_deref() {
                Some(endpoint) => probes::probe_mcp_server(endpoint, secret.as_deref()).await,
                None => probes::probe_mcp_server("", secret.as_deref()).await,
            };
            let current = match load_integration(&state, org, &integration_id).await {
                Ok(current) => current,
                Err(error) => return ApiError::internal(error).into_response(),
            };
            let changed = current
                .as_ref()
                .map(|current| {
                    current.endpoint_url != endpoint_snapshot
                        || current.sealed_secret != sealed_snapshot
                })
                .unwrap_or(true);
            if changed {
                return node_error(
                    StatusCode::CONFLICT,
                    "The MCP connection changed during verification.",
                );
            }
            HealthOutcome {
                ok: probe.ok,
                latency_ms: probe.latency_ms,
                error: probe.error,
                rate_limit_remaining: None,
                discovered_tools: if probe.ok {
                    Some(json!(probe.tools))
                } else {
                    None
                },
            }
        }
        _ => {
            return node_error(
                StatusCode::NOT_IMPLEMENTED,
                format!("Connection test is unavailable for {}.", row.name),
            );
        }
    };

    let safe_error = outcome.error.as_deref().map(redact_secrets);
    let new_status = if outcome.ok {
        "connected"
    } else if row.endpoint_url.is_some() || secret.is_some() || integration_id == "github" {
        "error"
    } else {
        "unconfigured"
    };
    let updated = sqlx::query_as::<_, IntegrationRow>(&format!(
        "UPDATE integrations SET status = $3, last_checked_at = $4, last_latency_ms = $5, \
            last_error = $6, rate_limit_remaining = COALESCE($7, rate_limit_remaining), \
            discovered_tools = COALESCE($8, discovered_tools), updated_at = now() \
         WHERE organization_id = $1 AND id = $2 RETURNING {INTEGRATION_COLUMNS}"
    ))
    .bind(org)
    .bind(&integration_id)
    .bind(new_status)
    .bind(Utc::now())
    .bind(outcome.latency_ms)
    .bind(safe_error.as_deref())
    .bind(outcome.rate_limit_remaining)
    .bind(outcome.discovered_tools.clone())
    .fetch_one(&state.db)
    .await;
    match updated {
        Ok(row) => {
            let record = IntegrationRecord::from(&row);
            audit_integration(
                &state,
                &context,
                "integration:healthcheck",
                &integration_id,
                if outcome.ok { "success" } else { "error" },
                if outcome.ok {
                    format!("{} healthy ({}ms)", record.name, outcome.latency_ms)
                } else {
                    format!(
                        "{} check failed: {}",
                        record.name,
                        safe_error.as_deref().unwrap_or("probe failed")
                    )
                },
            )
            .await;
            Json(IntegrationTestResponse {
                ok: outcome.ok,
                integration: record,
            })
            .into_response()
        }
        Err(error) => ApiError::internal(error).into_response(),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/integrations/{integration_id}/disconnect",
    tag = "brain",
    params(("integration_id" = String, Path, description = "Integration identifier")),
    responses(
        (status = 200, description = "Integration disconnected", body = IntegrationResponse),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "Integration not found", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn disconnect_integration(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(integration_id): Path<String>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = require_writer_node(context.role, "integrations:write") {
        return response;
    }
    let org = context.organization.id;
    let row = match load_integration(&state, org, &integration_id).await {
        Ok(row) => row,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let Some(row) = row else {
        return node_error(StatusCode::NOT_FOUND, "Integration not found");
    };
    let new_status = if row.status == "not_implemented" {
        "not_implemented"
    } else if integration_id == "github" {
        "unverified"
    } else {
        "unconfigured"
    };
    let keep_endpoint = integration_id == "github";
    let updated = sqlx::query_as::<_, IntegrationRow>(&format!(
        "UPDATE integrations SET sealed_secret = NULL, \
            endpoint_url = CASE WHEN $3 THEN endpoint_url ELSE NULL END, \
            discovered_tools = NULL, last_error = NULL, status = $4, \
            last_checked_at = NULL, last_latency_ms = NULL, rate_limit_remaining = NULL, \
            updated_at = now() \
         WHERE organization_id = $1 AND id = $2 RETURNING {INTEGRATION_COLUMNS}"
    ))
    .bind(org)
    .bind(&integration_id)
    .bind(keep_endpoint)
    .bind(new_status)
    .fetch_one(&state.db)
    .await;
    match updated {
        Ok(row) => {
            let record = IntegrationRecord::from(&row);
            audit_integration(
                &state,
                &context,
                "integration:disconnect",
                &integration_id,
                "success",
                format!("Disconnected {} and purged vault secret", record.name),
            )
            .await;
            Json(IntegrationResponse {
                integration: record,
            })
            .into_response()
        }
        Err(error) => ApiError::internal(error).into_response(),
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct BackupResponse {
    pub timestamp: DateTime<Utc>,
    #[serde(rename = "exportedAt")]
    pub exported_at: DateTime<Utc>,
    #[serde(rename = "schemaVersion")]
    pub schema_version: i32,
    #[serde(rename = "redactedSecrets")]
    pub redacted_secrets: bool,
    pub engine: String,
    pub bytes: i64,
    pub snapshot: Value,
}

#[utoipa::path(
    post,
    path = "/api/v1/governance/backup",
    tag = "brain",
    responses(
        (status = 200, description = "Redacted backup snapshot", body = BackupResponse),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn export_backup(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = require_writer_node(context.role, "governance:write") {
        return response;
    }
    let org = &context.organization;
    let users: Vec<Value> = match state.auth.list_public_users(org.id).await {
        Ok(users) => users
            .into_iter()
            .map(|user| serde_json::to_value(user).unwrap_or(Value::Null))
            .collect(),
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let projects: Value = sqlx::query_scalar::<_, Value>(
        "SELECT COALESCE(jsonb_agg(to_jsonb(p.*)), '[]'::jsonb) FROM projects p \
         WHERE p.organization_id = $1",
    )
    .bind(org.id)
    .fetch_one(&state.db)
    .await
    .unwrap_or(json!([]));
    let integration_rows = match load_all_integrations(&state, org.id).await {
        Ok(rows) => rows,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let integrations: Vec<Value> = integration_rows
        .iter()
        .map(|row| serde_json::to_value(IntegrationRecord::from(row)).unwrap_or(Value::Null))
        .collect();
    let policies: Value = sqlx::query_scalar::<_, Value>(
        "SELECT COALESCE(jsonb_agg(to_jsonb(gp.*)), '[]'::jsonb) FROM governance_policies gp \
         WHERE gp.organization_id = $1",
    )
    .bind(org.id)
    .fetch_one(&state.db)
    .await
    .unwrap_or(json!([]));
    let budgets: Value = sqlx::query_scalar::<_, Value>(&format!(
        "SELECT COALESCE(jsonb_agg(to_jsonb(budget_limits.*)), '[]'::jsonb) FROM {} \
         WHERE organization_id = $1",
        crate::spending::BUDGETS
    ))
    .bind(org.id)
    .fetch_one(&state.db)
    .await
    .unwrap_or(json!([]));
    let audit_logs: Value = sqlx::query_scalar::<_, Value>(
        "SELECT COALESCE(jsonb_agg(to_jsonb(a.*)), '[]'::jsonb) FROM ( \
            SELECT * FROM audit_events WHERE organization_id = $1 ORDER BY seq DESC LIMIT 2000 \
         ) a",
    )
    .bind(org.id)
    .fetch_one(&state.db)
    .await
    .unwrap_or(json!([]));
    let snapshot = json!({
        "organization": {
            "id": org.id,
            "name": org.name,
            "createdAt": org.created_at,
        },
        "users": users,
        "projects": projects,
        "integrations": integrations,
        "policies": policies,
        "budgets": budgets,
        "auditLogs": audit_logs,
        "sealedModelSecrets": {},
        "sealedMcpSecrets": {},
        "sealedPluginSecrets": {},
        "otlpConfig": {},
        "teamInvites": [],
    });
    let serialized = serde_json::to_string_pretty(&snapshot).unwrap_or_default();
    let exported_at = Utc::now();
    let backup = BackupResponse {
        timestamp: exported_at,
        exported_at,
        schema_version: 1,
        redacted_secrets: true,
        engine: "postgres".to_string(),
        bytes: serialized.len() as i64,
        snapshot,
    };
    crate::audit::audit_best_effort(
        &state.db,
        org.id,
        NewAudit {
            actor_user_id: Some(context.user.id),
            actor_email: context.user.email.clone(),
            actor_role: context.role.as_str().to_string(),
            action: "governance:backup_export".to_string(),
            resource_type: "storage".to_string(),
            resource_id: Some(backup.engine.clone()),
            outcome: "success",
            details: format!(
                "Exported redacted workspace backup ({} bytes, engine={})",
                backup.bytes, backup.engine
            ),
        },
    )
    .await;
    Json(backup).into_response()
}
