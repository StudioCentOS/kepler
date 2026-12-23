//! Model routes registry (R6/R7): the organization-scoped catalog Node kept
//! in its store, seeded per organization from `createDefaultModelRoleRoutes`
//! on first list (Node resurrection parity: an emptied table reseeds on the
//! next GET, exactly like the verticals registry).
//!
//! Fidelity notes against Node (`brain/router.ts`, `brain/engine.ts`):
//! - POST validation, whitelists, clamps and defaults mirror Node exactly,
//!   with two documented deviations: non-finite numbers fall back to the
//!   default instead of propagating NaN, and the `configured` flag comes
//!   only from an explicit boolean in the body (there is no integrations
//!   table in Rust yet, so Node's "provider integration is connected"
//!   inference does not exist here).
//! - Seeds mirror Node's env behaviour: the chief route is configured when
//!   `INKLING_VLLM_URL` is set (and carries it as `endpointUrl`), the coding
//!   route when `OPENHANDS_API_URL` is set; every other seed is unconfigured.
//! - `priority` and `contextWindowTokens` are rounded to integers; Node kept
//!   floats, but the DTO semantics are integral.

use std::collections::HashSet;

use axum::{
    extract::{Path, State},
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

use crate::{api::auth::node_error, auth::AuthContext, error::ApiError, state::AppState};

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/v1/model-routes",
            get(list_model_routes).post(create_model_route),
        )
        .route("/api/v1/model-routes/resolve", post(resolve_model_route))
        .route(
            "/api/v1/model-routes/{route_id}",
            axum::routing::patch(patch_model_route).delete(delete_model_route),
        )
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ModelRouteSafetyProfile {
    #[serde(rename = "requiresSandbox")]
    pub requires_sandbox: bool,
    #[serde(rename = "confirmDestructiveOps")]
    pub confirm_destructive_ops: bool,
    #[serde(rename = "maxReasoningLoops")]
    pub max_reasoning_loops: i32,
    #[serde(rename = "noDirectAdminAuthority")]
    pub no_direct_admin_authority: bool,
    #[serde(
        rename = "vramRequirementGb",
        skip_serializing_if = "Option::is_none",
        default
    )]
    pub vram_requirement_gb: Option<f64>,
    #[serde(rename = "candidateStatus")]
    pub candidate_status: String,
    #[serde(
        rename = "deploymentHint",
        skip_serializing_if = "Option::is_none",
        default
    )]
    pub deployment_hint: Option<String>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct ModelRouteRecord {
    pub id: String,
    pub name: String,
    pub provider: String,
    #[serde(rename = "modelId")]
    pub model_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    #[serde(rename = "endpointUrl", skip_serializing_if = "Option::is_none")]
    pub endpoint_url: Option<String>,
    #[serde(rename = "fallbackRouteId", skip_serializing_if = "Option::is_none")]
    pub fallback_route_id: Option<String>,
    #[serde(rename = "toolCallParser", skip_serializing_if = "Option::is_none")]
    pub tool_call_parser: Option<String>,
    #[serde(rename = "safetyProfile", skip_serializing_if = "Option::is_none")]
    pub safety_profile: Option<ModelRouteSafetyProfile>,
    #[serde(rename = "verticalIds")]
    pub vertical_ids: Vec<String>,
    #[serde(rename = "taskTypes")]
    pub task_types: Vec<String>,
    pub complexity: String,
    #[serde(rename = "costTier")]
    pub cost_tier: String,
    #[serde(rename = "latencyTier")]
    pub latency_tier: String,
    #[serde(rename = "contextWindowTokens")]
    pub context_window_tokens: i64,
    #[serde(rename = "supportsTools")]
    pub supports_tools: bool,
    pub enabled: bool,
    pub priority: i32,
    pub configured: bool,
    #[serde(rename = "totalRequests")]
    pub total_requests: i64,
    #[serde(rename = "totalTokens")]
    pub total_tokens: i64,
    #[serde(rename = "totalCostUsd")]
    pub total_cost_usd: f64,
    #[serde(rename = "lastError", skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
    #[serde(rename = "updatedAt")]
    pub updated_at: DateTime<Utc>,
}

#[derive(sqlx::FromRow)]
struct ModelRouteRow {
    id: String,
    name: String,
    provider: String,
    model_id: String,
    role: Option<String>,
    endpoint_url: Option<String>,
    fallback_route_id: Option<String>,
    tool_call_parser: Option<String>,
    safety_profile: Option<Value>,
    vertical_ids: Vec<String>,
    task_types: Vec<String>,
    complexity: String,
    cost_tier: String,
    latency_tier: String,
    context_window_tokens: i64,
    supports_tools: bool,
    enabled: bool,
    priority: i32,
    configured: bool,
    total_requests: i64,
    total_tokens: i64,
    total_cost_usd: f64,
    last_error: Option<String>,
    updated_at: DateTime<Utc>,
}

const ROUTE_COLUMNS: &str = "id, name, provider, model_id, role, endpoint_url, \
    fallback_route_id, tool_call_parser, safety_profile, vertical_ids, task_types, \
    complexity, cost_tier, latency_tier, context_window_tokens, supports_tools, enabled, \
    priority, configured, total_requests, total_tokens, total_cost_usd, last_error, updated_at";

impl From<ModelRouteRow> for ModelRouteRecord {
    fn from(row: ModelRouteRow) -> Self {
        ModelRouteRecord {
            id: row.id,
            name: row.name,
            provider: row.provider,
            model_id: row.model_id,
            role: row.role,
            endpoint_url: row.endpoint_url,
            fallback_route_id: row.fallback_route_id,
            tool_call_parser: row.tool_call_parser,
            safety_profile: row
                .safety_profile
                .and_then(|value| serde_json::from_value(value).ok()),
            vertical_ids: row.vertical_ids,
            task_types: row.task_types,
            complexity: row.complexity,
            cost_tier: row.cost_tier,
            latency_tier: row.latency_tier,
            context_window_tokens: row.context_window_tokens,
            supports_tools: row.supports_tools,
            enabled: row.enabled,
            priority: row.priority,
            configured: row.configured,
            total_requests: row.total_requests,
            total_tokens: row.total_tokens,
            total_cost_usd: row.total_cost_usd,
            last_error: row.last_error,
            updated_at: row.updated_at,
        }
    }
}

/// Node's `VALID_ROUTE_PROVIDERS` whitelist for route creation.
const VALID_ROUTE_PROVIDERS: [&str; 6] = [
    "openhands",
    "eros",
    "mcp",
    "openai_compatible",
    "anthropic_compatible",
    "gemini_compatible",
];

async fn auth_or_node_error(
    state: &AppState,
    headers: &HeaderMap,
) -> Result<AuthContext, Response> {
    crate::api::auth::require_auth(state, headers)
        .await
        .map_err(|_| node_error(StatusCode::UNAUTHORIZED, "Authentication required"))
}

fn require_governance(role: crate::auth::Role) -> Result<(), Response> {
    if role.can_manage_members() {
        Ok(())
    } else {
        Err(node_error(
            StatusCode::FORBIDDEN,
            "Insufficient role permissions (governance:write required)",
        ))
    }
}

/// Node's `str(value, maxLen)`: trim, then take at most `maxLen` chars.
fn str_port(value: Option<&Value>, max_chars: usize) -> String {
    match value.and_then(|v| v.as_str()) {
        Some(text) => text.trim().chars().take(max_chars).collect(),
        None => String::new(),
    }
}

/// Node's `strArr(value, maxItems, maxLen)`.
fn str_arr(value: Option<&Value>, max_items: usize, max_len: usize) -> Vec<String> {
    match value.and_then(|v| v.as_array()) {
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

/// JS `Number(value)` for the shapes a JSON body can carry. Non-finite
/// results and unparseable inputs become `None` (the caller applies its
/// default instead of propagating NaN the way Node did).
fn js_number(value: &Value) -> Option<f64> {
    match value {
        Value::Number(number) => number.as_f64().filter(|parsed| parsed.is_finite()),
        Value::String(text) => {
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
        Value::Bool(true) => Some(1.0),
        Value::Bool(false) => Some(0.0),
        _ => None,
    }
}

/// JS `Boolean(value)` truthiness, used by the resolve criteria.
fn js_truthy(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => false,
        Some(Value::Bool(flag)) => *flag,
        Some(Value::Number(number)) => number.as_f64().is_some_and(|parsed| parsed != 0.0),
        Some(Value::String(text)) => !text.is_empty(),
        Some(_) => true,
    }
}

fn clamp_context_window(value: Option<&Value>) -> i64 {
    let parsed = value.and_then(js_number).unwrap_or(128_000.0);
    parsed.round().clamp(4096.0, 2_000_000.0) as i64
}

fn clamp_priority_create(value: Option<&Value>) -> i32 {
    let parsed = value.and_then(js_number).unwrap_or(10.0);
    parsed.round().clamp(1.0, 100.0) as i32
}

/// PATCH applies Node's `Number(priority) || 10` before clamping: a zero,
/// absent-from-number or unparseable value becomes 10.
fn clamp_priority_patch(value: &Value) -> i32 {
    let parsed = js_number(value).filter(|parsed| *parsed != 0.0);
    let parsed = parsed.unwrap_or(10.0);
    parsed.round().clamp(1.0, 100.0) as i32
}

async fn audit_route(
    state: &AppState,
    context: &AuthContext,
    action: &str,
    route_id: &str,
    details: String,
) {
    crate::audit::audit_best_effort(
        &state.db,
        context.organization.id,
        crate::audit::NewAudit {
            actor_user_id: Some(context.user.id),
            actor_email: context.user.email.clone(),
            actor_role: context.role.as_str().to_string(),
            action: action.to_string(),
            resource_type: "model_route".to_string(),
            resource_id: Some(route_id.to_string()),
            outcome: "success",
            details,
        },
    )
    .await;
}

fn env_nonblank(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

struct SeedRoute {
    id: &'static str,
    name: &'static str,
    provider: &'static str,
    model_id: &'static str,
    role: Option<&'static str>,
    endpoint_url: Option<String>,
    tool_call_parser: Option<&'static str>,
    safety_profile: Option<Value>,
    vertical_ids: &'static [&'static str],
    task_types: &'static [&'static str],
    complexity: &'static str,
    cost_tier: &'static str,
    latency_tier: &'static str,
    context_window_tokens: i64,
    supports_tools: bool,
    priority: i32,
    configured: bool,
}

/// The six default role routes from Node's `createDefaultModelRoleRoutes`.
/// Only the chief's endpoint and the chief/coding `configured` flags depend
/// on the environment, exactly as in Node.
fn seed_routes() -> Vec<SeedRoute> {
    let chief_endpoint = env_nonblank("INKLING_VLLM_URL");
    let coding_configured = env_nonblank("OPENHANDS_API_URL").is_some();
    let safety = |loops: i32, status: &str| {
        json!({
            "requiresSandbox": true,
            "confirmDestructiveOps": true,
            "maxReasoningLoops": loops,
            "noDirectAdminAuthority": true,
            "candidateStatus": status,
        })
    };
    vec![
        SeedRoute {
            id: "mrt-chief-inkling-2-mini",
            name: "Inkling-2-Mini (Chief Intelligence Candidate)",
            provider: "openai_compatible",
            model_id: "thinkingmachines/Inkling-2-Mini",
            role: Some("chief_intelligence"),
            endpoint_url: chief_endpoint.clone(),
            tool_call_parser: Some("inkling"),
            safety_profile: Some(json!({
                "requiresSandbox": true,
                "confirmDestructiveOps": true,
                "maxReasoningLoops": 6,
                "noDirectAdminAuthority": true,
                "vramRequirementGb": 32,
                "candidateStatus": "candidate",
                "deploymentHint": "Remote vLLM / SGLang OpenAI-compatible server (>=32GB VRAM / DGX Spark / Apple Silicon 32GB+). Not viable locally on 8GB RTX 5060.",
            })),
            vertical_ids: &["v01-architecture", "v08-ai-agents", "v09-code-review"],
            task_types: &[
                "strategy",
                "architecture",
                "planning",
                "multi_repo_coordination",
            ],
            complexity: "high",
            cost_tier: "medium",
            latency_tier: "deep",
            context_window_tokens: 1_000_000,
            supports_tools: true,
            priority: 10,
            configured: chief_endpoint.is_some(),
        },
        SeedRoute {
            id: "mrt-fast-reasoning",
            name: "Fast Reasoning & Triage Route",
            provider: "openai_compatible",
            model_id: "unconfigured-fast-reasoning",
            role: Some("fast_reasoning"),
            endpoint_url: None,
            tool_call_parser: None,
            safety_profile: Some(safety(3, "candidate")),
            vertical_ids: &["v11-docs", "v12-release"],
            task_types: &["classification", "routing", "triage"],
            complexity: "low",
            cost_tier: "low",
            latency_tier: "fast",
            context_window_tokens: 128_000,
            supports_tools: true,
            priority: 20,
            configured: false,
        },
        SeedRoute {
            id: "mrt-coding-specialist",
            name: "Coding Specialist Route (OpenHands)",
            provider: "openhands",
            model_id: "openhands-configured-coding-model",
            role: Some("coding"),
            endpoint_url: None,
            tool_call_parser: None,
            safety_profile: Some(safety(8, "approved")),
            vertical_ids: &["v02-backend", "v03-frontend", "v06-database", "v07-qa"],
            task_types: &["implementation", "refactoring", "testing"],
            complexity: "high",
            cost_tier: "medium",
            latency_tier: "balanced",
            context_window_tokens: 200_000,
            supports_tools: true,
            priority: 15,
            configured: coding_configured,
        },
        SeedRoute {
            id: "mrt-security-reviewer",
            name: "Independent Security Review Model",
            provider: "openai_compatible",
            model_id: "unconfigured-security-model",
            role: Some("security"),
            endpoint_url: None,
            tool_call_parser: None,
            safety_profile: Some(safety(5, "candidate")),
            vertical_ids: &["v04-security"],
            task_types: &["threat_modeling", "security_audit", "injection_review"],
            complexity: "high",
            cost_tier: "high",
            latency_tier: "deep",
            context_window_tokens: 200_000,
            supports_tools: true,
            priority: 12,
            configured: false,
        },
        SeedRoute {
            id: "mrt-vision-ui",
            name: "Vision & UI Diagram Model",
            provider: "openai_compatible",
            model_id: "unconfigured-vision-model",
            role: Some("vision"),
            endpoint_url: None,
            tool_call_parser: None,
            safety_profile: Some(safety(4, "candidate")),
            vertical_ids: &["v03-frontend", "v01-architecture"],
            task_types: &["ui_screenshot", "diagram_analysis", "visual_qa"],
            complexity: "medium",
            cost_tier: "medium",
            latency_tier: "balanced",
            context_window_tokens: 128_000,
            supports_tools: false,
            priority: 25,
            configured: false,
        },
        SeedRoute {
            id: "mrt-evaluator-verifier",
            name: "Independent Evaluator & Gate Model",
            provider: "openai_compatible",
            model_id: "unconfigured-evaluator-model",
            role: Some("evaluator"),
            endpoint_url: None,
            tool_call_parser: None,
            safety_profile: Some(safety(4, "candidate")),
            vertical_ids: &["v07-qa", "v09-code-review", "v12-release"],
            task_types: &["verification", "evidence_audit", "benchmark_eval"],
            complexity: "high",
            cost_tier: "medium",
            latency_tier: "balanced",
            context_window_tokens: 200_000,
            supports_tools: true,
            priority: 18,
            configured: false,
        },
    ]
}

pub(crate) async fn seed_defaults_if_empty(
    state: &AppState,
    organization_id: Uuid,
) -> anyhow::Result<()> {
    let count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM model_routes WHERE organization_id = $1")
            .bind(organization_id)
            .fetch_one(&state.db)
            .await?;
    if count > 0 {
        return Ok(());
    }
    let mut tx = state.db.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtext($1))")
        .bind(format!("model-routes:{organization_id}"))
        .execute(&mut *tx)
        .await?;
    for seed in seed_routes() {
        sqlx::query(
            "INSERT INTO model_routes \
                (organization_id, id, name, provider, model_id, role, endpoint_url, \
                 tool_call_parser, safety_profile, vertical_ids, task_types, complexity, \
                 cost_tier, latency_tier, context_window_tokens, supports_tools, enabled, \
                 priority, configured) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, true, $17, $18) \
             ON CONFLICT (organization_id, id) DO NOTHING",
        )
        .bind(organization_id)
        .bind(seed.id)
        .bind(seed.name)
        .bind(seed.provider)
        .bind(seed.model_id)
        .bind(seed.role)
        .bind(seed.endpoint_url)
        .bind(seed.tool_call_parser)
        .bind(seed.safety_profile)
        .bind(seed.vertical_ids.to_vec())
        .bind(seed.task_types.to_vec())
        .bind(seed.complexity)
        .bind(seed.cost_tier)
        .bind(seed.latency_tier)
        .bind(seed.context_window_tokens)
        .bind(seed.supports_tools)
        .bind(seed.priority)
        .bind(seed.configured)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(())
}

pub(crate) async fn load_route(
    state: &AppState,
    organization_id: Uuid,
    route_id: &str,
) -> anyhow::Result<Option<ModelRouteRecord>> {
    let row = sqlx::query_as::<_, ModelRouteRow>(&format!(
        "SELECT {ROUTE_COLUMNS} FROM model_routes \
         WHERE organization_id = $1 AND id = $2"
    ))
    .bind(organization_id)
    .bind(route_id)
    .fetch_optional(&state.db)
    .await?;
    Ok(row.map(ModelRouteRecord::from))
}

pub(crate) async fn load_routes_for_pool(
    pool: &sqlx::PgPool,
    organization_id: Uuid,
) -> anyhow::Result<Vec<ModelRouteRecord>> {
    let rows = sqlx::query_as::<_, ModelRouteRow>(&format!(
        "SELECT {ROUTE_COLUMNS} FROM model_routes \
         WHERE organization_id = $1 ORDER BY seq ASC"
    ))
    .bind(organization_id)
    .fetch_all(pool)
    .await?;
    Ok(rows.into_iter().map(ModelRouteRecord::from).collect())
}

pub(crate) async fn load_all_routes(
    state: &AppState,
    organization_id: Uuid,
) -> anyhow::Result<Vec<ModelRouteRecord>> {
    load_routes_for_pool(&state.db, organization_id).await
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ModelRouteListResponse {
    pub routes: Vec<ModelRouteRecord>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ModelRouteResponse {
    pub route: ModelRouteRecord,
}

#[utoipa::path(
    get,
    path = "/api/v1/model-routes",
    tag = "brain",
    responses(
        (status = 200, description = "Model routes", body = ModelRouteListResponse),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn list_model_routes(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(error) = seed_defaults_if_empty(&state, context.organization.id).await {
        return ApiError::internal(error).into_response();
    }
    match load_all_routes(&state, context.organization.id).await {
        Ok(routes) => Json(ModelRouteListResponse { routes }).into_response(),
        Err(error) => ApiError::internal(error).into_response(),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/model-routes",
    tag = "brain",
    request_body(content = serde_json::Value, description = "Fields: `name`, `modelId`, `provider`, `complexity`, `costTier`, `latencyTier`, `configured`, `fallbackRouteId`, `verticalIds`, `taskTypes`, `contextWindowTokens`, `supportsTools`, `enabled`, `priority`."),
    responses(
        (status = 201, description = "Model route created", body = ModelRouteResponse),
        (status = 400, description = "Validation error", body = crate::api::auth::NodeErrorBody),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn create_model_route(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = require_governance(context.role) {
        return response;
    }
    let name = str_port(body.get("name"), 100);
    let model_id = str_port(body.get("modelId"), 120);
    if name.chars().count() < 2 || model_id.chars().count() < 2 {
        return node_error(
            StatusCode::BAD_REQUEST,
            "Route name and model identifier are required",
        );
    }
    let provider = match body.get("provider").and_then(Value::as_str) {
        Some(candidate) if VALID_ROUTE_PROVIDERS.contains(&candidate) => candidate.to_string(),
        _ => "openhands".to_string(),
    };
    let complexity = match body.get("complexity").and_then(Value::as_str) {
        Some("low" | "medium" | "high") => body
            .get("complexity")
            .and_then(Value::as_str)
            .expect("checked")
            .to_string(),
        _ => "any".to_string(),
    };
    let cost_tier = match body.get("costTier").and_then(Value::as_str) {
        Some("low" | "high") => body
            .get("costTier")
            .and_then(Value::as_str)
            .expect("checked")
            .to_string(),
        _ => "medium".to_string(),
    };
    let latency_tier = match body.get("latencyTier").and_then(Value::as_str) {
        Some("fast" | "deep") => body
            .get("latencyTier")
            .and_then(Value::as_str)
            .expect("checked")
            .to_string(),
        _ => "balanced".to_string(),
    };
    // No integrations table in Rust yet: an explicit boolean wins, anything
    // else means unconfigured (Node inferred it from a connected integration).
    let configured = body
        .get("configured")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let fallback_route_id = {
        let candidate = str_port(body.get("fallbackRouteId"), 64);
        if candidate.is_empty() {
            None
        } else {
            Some(candidate)
        }
    };
    let route_id = format!("mrt-{}", &Uuid::new_v4().simple().to_string()[..8]);
    let org = context.organization.id;
    if let Err(error) = seed_defaults_if_empty(&state, org).await {
        return ApiError::internal(error).into_response();
    }
    let inserted = sqlx::query_as::<_, ModelRouteRow>(&format!(
        "INSERT INTO model_routes \
            (organization_id, id, name, provider, model_id, fallback_route_id, vertical_ids, \
             task_types, complexity, cost_tier, latency_tier, context_window_tokens, \
             supports_tools, enabled, priority, configured) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16) \
         RETURNING {ROUTE_COLUMNS}"
    ))
    .bind(org)
    .bind(&route_id)
    .bind(&name)
    .bind(&provider)
    .bind(&model_id)
    .bind(fallback_route_id)
    .bind(str_arr(body.get("verticalIds"), 20, 64))
    .bind(str_arr(body.get("taskTypes"), 20, 40))
    .bind(&complexity)
    .bind(&cost_tier)
    .bind(&latency_tier)
    .bind(clamp_context_window(body.get("contextWindowTokens")))
    .bind(body.get("supportsTools").and_then(Value::as_bool) != Some(false))
    .bind(body.get("enabled").and_then(Value::as_bool) != Some(false))
    .bind(clamp_priority_create(body.get("priority")))
    .bind(configured)
    .fetch_one(&state.db)
    .await;
    match inserted {
        Ok(row) => {
            let record: ModelRouteRecord = row.into();
            audit_route(
                &state,
                &context,
                "model_route:create",
                &record.id,
                format!(
                    "Created model route \"{}\" ({}/{}, configured={})",
                    record.name, record.provider, record.model_id, record.configured
                ),
            )
            .await;
            (
                StatusCode::CREATED,
                Json(ModelRouteResponse { route: record }),
            )
                .into_response()
        }
        Err(error) => ApiError::internal(error).into_response(),
    }
}

#[utoipa::path(
    patch,
    path = "/api/v1/model-routes/{route_id}",
    tag = "brain",
    params(("route_id" = String, Path, description = "Model route identifier")),
    request_body(content = serde_json::Value, description = "Fields: `name`, `modelId`, `enabled`, `configured`, `supportsTools`, `verticalIds`, `taskTypes`, `fallbackRouteId`, `priority`."),
    responses(
        (status = 200, description = "Model route updated", body = ModelRouteResponse),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "Model route not found", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn patch_model_route(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(route_id): Path<String>,
    Json(body): Json<Value>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = require_governance(context.role) {
        return response;
    }
    let org = context.organization.id;
    let existing = match load_route(&state, org, &route_id).await {
        Ok(route) => route,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let Some(existing) = existing else {
        return node_error(StatusCode::NOT_FOUND, "Model route not found");
    };
    let name = match body.get("name").and_then(Value::as_str) {
        Some(raw) if raw.trim().chars().count() >= 2 => str_port(body.get("name"), 100),
        _ => existing.name.clone(),
    };
    let model_id = match body.get("modelId").and_then(Value::as_str) {
        Some(raw) if raw.trim().chars().count() >= 2 => str_port(body.get("modelId"), 120),
        _ => existing.model_id.clone(),
    };
    let enabled = body
        .get("enabled")
        .and_then(Value::as_bool)
        .unwrap_or(existing.enabled);
    let configured = body
        .get("configured")
        .and_then(Value::as_bool)
        .unwrap_or(existing.configured);
    let supports_tools = body
        .get("supportsTools")
        .and_then(Value::as_bool)
        .unwrap_or(existing.supports_tools);
    let vertical_ids = if body.get("verticalIds").is_some_and(Value::is_array) {
        str_arr(body.get("verticalIds"), 20, 64)
    } else {
        existing.vertical_ids.clone()
    };
    let task_types = if body.get("taskTypes").is_some_and(Value::is_array) {
        str_arr(body.get("taskTypes"), 20, 40)
    } else {
        existing.task_types.clone()
    };
    // Present-key semantics: an explicit empty value clears the fallback.
    let fallback_route_id = if body.get("fallbackRouteId").is_some() {
        let candidate = str_port(body.get("fallbackRouteId"), 64);
        if candidate.is_empty() {
            None
        } else {
            Some(candidate)
        }
    } else {
        existing.fallback_route_id.clone()
    };
    let priority = match body.get("priority") {
        Some(value) => clamp_priority_patch(value),
        None => existing.priority,
    };

    let updated = sqlx::query_as::<_, ModelRouteRow>(&format!(
        "UPDATE model_routes SET name = $3, model_id = $4, enabled = $5, configured = $6, \
            supports_tools = $7, vertical_ids = $8, task_types = $9, fallback_route_id = $10, \
            priority = $11, updated_at = now() \
         WHERE organization_id = $1 AND id = $2 RETURNING {ROUTE_COLUMNS}"
    ))
    .bind(org)
    .bind(&route_id)
    .bind(&name)
    .bind(&model_id)
    .bind(enabled)
    .bind(configured)
    .bind(supports_tools)
    .bind(&vertical_ids)
    .bind(&task_types)
    .bind(fallback_route_id)
    .bind(priority)
    .fetch_one(&state.db)
    .await;
    match updated {
        Ok(row) => {
            let record: ModelRouteRecord = row.into();
            audit_route(
                &state,
                &context,
                "model_route:update",
                &record.id,
                format!(
                    "Updated model route \"{}\" (enabled={}, configured={})",
                    record.name, record.enabled, record.configured
                ),
            )
            .await;
            Json(ModelRouteResponse { route: record }).into_response()
        }
        Err(error) => ApiError::internal(error).into_response(),
    }
}

#[utoipa::path(
    delete,
    path = "/api/v1/model-routes/{route_id}",
    tag = "brain",
    params(("route_id" = String, Path, description = "Model route identifier")),
    responses(
        (status = 200, description = "Model route deleted", body = crate::api::auth::OkResponse),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "Model route not found", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn delete_model_route(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(route_id): Path<String>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = require_governance(context.role) {
        return response;
    }
    let org = context.organization.id;
    let existing = match load_route(&state, org, &route_id).await {
        Ok(route) => route,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let Some(existing) = existing else {
        return node_error(StatusCode::NOT_FOUND, "Model route not found");
    };
    match sqlx::query("DELETE FROM model_routes WHERE organization_id = $1 AND id = $2")
        .bind(org)
        .bind(&route_id)
        .execute(&state.db)
        .await
    {
        Ok(_) => {
            audit_route(
                &state,
                &context,
                "model_route:delete",
                &existing.id,
                format!("Deleted model route \"{}\"", existing.name),
            )
            .await;
            Json(crate::api::auth::OkResponse { ok: true }).into_response()
        }
        Err(error) => ApiError::internal(error).into_response(),
    }
}

#[derive(Debug, Clone, Default)]
pub struct ModelRouteCriteria {
    pub vertical_ids: Vec<String>,
    pub task_types: Vec<String>,
    pub complexity: Option<String>,
    pub require_tools: bool,
    pub prefer_low_cost: bool,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct ModelRouteResolution {
    pub selected: Option<ModelRouteRecord>,
    #[serde(rename = "fallbackChain")]
    pub fallback_chain: Vec<ModelRouteRecord>,
    pub reason: String,
}

/// Faithful port of Node's `selectModelRoute`: score configured and enabled
/// routes, then walk the winner's fallback chain (each step must itself be
/// configured and enabled, cycles stop the walk).
pub fn select_model_route(
    routes: &[ModelRouteRecord],
    criteria: &ModelRouteCriteria,
) -> ModelRouteResolution {
    let configured_enabled: Vec<&ModelRouteRecord> = routes
        .iter()
        .filter(|route| route.enabled && route.configured)
        .collect();
    if configured_enabled.is_empty() {
        return ModelRouteResolution {
            selected: None,
            fallback_chain: Vec::new(),
            reason: "No configured & enabled model routes in Governance -> Model Router. \
                     Register and configure a real provider route first."
                .to_string(),
        };
    }

    let mut scored: Vec<(&ModelRouteRecord, i64)> = configured_enabled
        .iter()
        .filter(|route| !criteria.require_tools || route.supports_tools)
        .map(|route| {
            let mut score = (100 - route.priority).max(0) as i64;
            if !criteria.vertical_ids.is_empty() {
                let matches_vertical = route
                    .vertical_ids
                    .iter()
                    .any(|id| criteria.vertical_ids.contains(id));
                if matches_vertical {
                    score += 40;
                } else if route.vertical_ids.is_empty() {
                    score += 10; // wildcard route
                }
            }
            if !criteria.task_types.is_empty() {
                let matches_task = route
                    .task_types
                    .iter()
                    .any(|task| criteria.task_types.contains(task));
                if matches_task {
                    score += 25;
                }
            }
            if let Some(complexity) = &criteria.complexity {
                if &route.complexity == complexity {
                    score += 20;
                } else if route.complexity == "any" {
                    score += 8;
                }
            }
            if criteria.prefer_low_cost {
                if route.cost_tier == "low" {
                    score += 15;
                } else if route.cost_tier == "medium" {
                    score += 5;
                }
            }
            (*route, score)
        })
        .collect();
    scored.sort_by_key(|entry| std::cmp::Reverse(entry.1));

    if scored.is_empty() {
        return ModelRouteResolution {
            selected: None,
            fallback_chain: Vec::new(),
            reason: "No configured model route satisfies the required tool support constraints."
                .to_string(),
        };
    }

    let primary = scored[0].0;
    let mut fallback_chain: Vec<ModelRouteRecord> = Vec::new();
    let mut visited: HashSet<String> = HashSet::from([primary.id.clone()]);
    let mut next_id = primary.fallback_route_id.clone();
    while let Some(id) = next_id {
        if visited.contains(&id) {
            break;
        }
        let Some(candidate) = configured_enabled.iter().find(|route| route.id == id) else {
            break;
        };
        fallback_chain.push((*candidate).clone());
        visited.insert(candidate.id.clone());
        next_id = candidate.fallback_route_id.clone();
    }

    ModelRouteResolution {
        selected: Some(primary.clone()),
        fallback_chain,
        reason: format!(
            "Selected configured route \"{}\" ({}/{}) matching complexity={}.",
            primary.name,
            primary.provider,
            primary.model_id,
            criteria.complexity.as_deref().unwrap_or("any"),
        ),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/model-routes/resolve",
    tag = "brain",
    request_body(content = serde_json::Value, description = "Fields: `verticalIds`, `taskTypes`, `complexity`, `requireTools`, `preferLowCost`."),
    responses(
        (status = 200, description = "Model route resolution", body = ModelRouteResolution),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn resolve_model_route(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    let routes = match load_all_routes(&state, context.organization.id).await {
        Ok(routes) => routes,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let criteria = ModelRouteCriteria {
        vertical_ids: str_arr(body.get("verticalIds"), 10, 64),
        task_types: str_arr(body.get("taskTypes"), 10, 40),
        complexity: match body.get("complexity").and_then(Value::as_str) {
            Some("low" | "medium" | "high") => body
                .get("complexity")
                .and_then(Value::as_str)
                .map(str::to_string),
            _ => None,
        },
        require_tools: js_truthy(body.get("requireTools")),
        prefer_low_cost: js_truthy(body.get("preferLowCost")),
    };
    Json(select_model_route(&routes, &criteria)).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn route(id: &str) -> ModelRouteRecord {
        ModelRouteRecord {
            id: id.to_string(),
            name: format!("Route {id}"),
            provider: "openhands".to_string(),
            model_id: format!("model-{id}"),
            role: None,
            endpoint_url: None,
            fallback_route_id: None,
            tool_call_parser: None,
            safety_profile: None,
            vertical_ids: Vec::new(),
            task_types: Vec::new(),
            complexity: "any".to_string(),
            cost_tier: "medium".to_string(),
            latency_tier: "balanced".to_string(),
            context_window_tokens: 128_000,
            supports_tools: true,
            enabled: true,
            priority: 10,
            configured: true,
            total_requests: 0,
            total_tokens: 0,
            total_cost_usd: 0.0,
            last_error: None,
            updated_at: DateTime::parse_from_rfc3339("2026-01-01T00:00:00Z")
                .expect("timestamp")
                .with_timezone(&Utc),
        }
    }

    #[test]
    fn empty_registry_reports_the_governance_reason() {
        let resolution = select_model_route(&[], &ModelRouteCriteria::default());
        assert!(resolution.selected.is_none());
        assert!(resolution.fallback_chain.is_empty());
        assert_eq!(
            resolution.reason,
            "No configured & enabled model routes in Governance -> Model Router. \
             Register and configure a real provider route first."
        );

        // Routes that exist but are unconfigured or disabled count as empty.
        let mut unconfigured = route("a");
        unconfigured.configured = false;
        let mut disabled = route("b");
        disabled.enabled = false;
        let resolution =
            select_model_route(&[unconfigured, disabled], &ModelRouteCriteria::default());
        assert!(resolution.selected.is_none());
        assert_eq!(
            resolution.reason,
            "No configured & enabled model routes in Governance -> Model Router. \
             Register and configure a real provider route first."
        );
    }

    #[test]
    fn tool_constraint_failure_has_its_own_reason() {
        let mut vision = route("vision");
        vision.supports_tools = false;
        let resolution = select_model_route(
            &[vision],
            &ModelRouteCriteria {
                require_tools: true,
                ..ModelRouteCriteria::default()
            },
        );
        assert!(resolution.selected.is_none());
        assert_eq!(
            resolution.reason,
            "No configured model route satisfies the required tool support constraints."
        );
    }

    #[test]
    fn scoring_rewards_vertical_task_complexity_and_low_cost() {
        let mut best = route("best");
        best.priority = 5;
        best.vertical_ids = vec!["v04-security".to_string()];
        best.task_types = vec!["security_audit".to_string()];
        best.complexity = "high".to_string();
        best.cost_tier = "low".to_string();

        let mut wildcard = route("wildcard");
        wildcard.priority = 1;

        let mut any_complexity = route("any-complexity");
        any_complexity.priority = 1;
        any_complexity.complexity = "any".to_string();
        any_complexity.cost_tier = "medium".to_string();

        let resolution = select_model_route(
            &[wildcard, any_complexity, best],
            &ModelRouteCriteria {
                vertical_ids: vec!["v04-security".to_string()],
                task_types: vec!["security_audit".to_string()],
                complexity: Some("high".to_string()),
                require_tools: true,
                prefer_low_cost: true,
            },
        );
        let selected = resolution.selected.expect("selected");
        assert_eq!(selected.id, "best");
        assert_eq!(
            resolution.reason,
            "Selected configured route \"Route best\" (openhands/model-best) matching complexity=high."
        );
    }

    #[test]
    fn fallback_chain_walks_and_stops_at_cycles_and_unconfigured_routes() {
        let mut primary = route("primary");
        primary.fallback_route_id = Some("fallback".to_string());
        let mut fallback = route("fallback");
        fallback.fallback_route_id = Some("primary".to_string());
        let mut unconfigured = route("unconfigured");
        unconfigured.configured = false;

        let resolution = select_model_route(
            &[primary, fallback, unconfigured],
            &ModelRouteCriteria::default(),
        );
        let selected = resolution.selected.expect("selected");
        assert_eq!(selected.id, "primary");
        let chain_ids: Vec<&str> = resolution
            .fallback_chain
            .iter()
            .map(|route| route.id.as_str())
            .collect();
        assert_eq!(chain_ids, vec!["fallback"]);

        // A fallback pointing at an unconfigured route ends the chain.
        let mut primary = route("primary");
        primary.fallback_route_id = Some("unconfigured".to_string());
        let mut unconfigured = route("unconfigured");
        unconfigured.configured = false;
        let resolution =
            select_model_route(&[primary, unconfigured], &ModelRouteCriteria::default());
        assert!(resolution.fallback_chain.is_empty());
    }

    #[test]
    fn number_helpers_mirror_the_create_clamps() {
        assert_eq!(clamp_context_window(None), 128_000);
        assert_eq!(clamp_context_window(Some(&json!(10))), 4096);
        assert_eq!(clamp_context_window(Some(&json!(9_000_000))), 2_000_000);
        assert_eq!(clamp_context_window(Some(&json!("abc"))), 128_000);
        assert_eq!(clamp_priority_create(Some(&json!(0))), 1);
        assert_eq!(clamp_priority_create(None), 10);
        assert_eq!(clamp_priority_patch(&json!(0)), 10);
        assert_eq!(clamp_priority_patch(&json!("abc")), 10);
        assert_eq!(clamp_priority_patch(&json!(-5)), 1);
        assert_eq!(clamp_priority_patch(&json!(250)), 100);
    }
}
