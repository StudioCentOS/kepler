//! Engineering verticals registry (R6): the 12 core verticals plus custom ones,
//! seeded per organization from Node's defaults on first list (Node resurrection
//! parity: an emptied table reseeds on the next GET).

use axum::{
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::get,
    Json, Router,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{
    api::auth::node_error,
    auth::AuthContext,
    brain::vertical_seeds::{VerticalSeed, VERTICAL_SEEDS},
    error::ApiError,
    state::AppState,
};

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/v1/verticals",
            get(list_verticals).post(create_vertical),
        )
        .route(
            "/api/v1/verticals/{vertical_id}",
            axum::routing::patch(patch_vertical).delete(delete_vertical),
        )
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct VerticalCapabilityRecord {
    pub id: String,
    pub name: String,
    pub description: String,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct OperationalLimitsRecord {
    #[serde(rename = "maxConcurrentRuns")]
    pub max_concurrent_runs: i32,
    #[serde(rename = "maxCostPerRunUsd")]
    pub max_cost_per_run_usd: f64,
    #[serde(rename = "requireReviewOnDiff")]
    pub require_review_on_diff: bool,
    #[serde(rename = "allowProductionMutation")]
    pub allow_production_mutation: bool,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct VerticalRecord {
    pub id: String,
    pub code: String,
    pub name: String,
    pub mission: String,
    pub status: String,
    #[serde(rename = "isCore")]
    pub is_core: bool,
    #[serde(rename = "canBlockHighRisk")]
    pub can_block_high_risk: bool,
    pub capabilities: Vec<VerticalCapabilityRecord>,
    #[serde(rename = "operatingInstructions")]
    pub operating_instructions: String,
    #[serde(rename = "authorizedTools")]
    pub authorized_tools: Vec<String>,
    #[serde(rename = "accessibleRepositoryIds")]
    pub accessible_repository_ids: Vec<String>,
    #[serde(rename = "configuredModelRouteIds")]
    pub configured_model_route_ids: Vec<String>,
    #[serde(rename = "assignedSkillSlugs", skip_serializing_if = "Vec::is_empty")]
    pub assigned_skill_slugs: Vec<String>,
    #[serde(rename = "assignedMcpServerIds", skip_serializing_if = "Vec::is_empty")]
    pub assigned_mcp_server_ids: Vec<String>,
    #[serde(rename = "assignedPluginIds", skip_serializing_if = "Vec::is_empty")]
    pub assigned_plugin_ids: Vec<String>,
    #[serde(rename = "operationalLimits")]
    pub operational_limits: OperationalLimitsRecord,
    #[serde(rename = "completionCriteria")]
    pub completion_criteria: Vec<String>,
    #[serde(rename = "escalationRules")]
    pub escalation_rules: Vec<String>,
    #[serde(rename = "routingKeywords")]
    pub routing_keywords: Vec<String>,
    #[serde(rename = "createdAt")]
    pub created_at: DateTime<Utc>,
    #[serde(rename = "updatedAt")]
    pub updated_at: DateTime<Utc>,
}

#[derive(sqlx::FromRow)]
struct VerticalRow {
    id: String,
    code: String,
    name: String,
    mission: String,
    status: String,
    is_core: bool,
    can_block_high_risk: bool,
    capabilities: Value,
    operating_instructions: String,
    authorized_tools: Vec<String>,
    accessible_repository_ids: Vec<String>,
    configured_model_route_ids: Vec<String>,
    assigned_skill_slugs: Vec<String>,
    assigned_mcp_server_ids: Vec<String>,
    assigned_plugin_ids: Vec<String>,
    max_concurrent_runs: i32,
    max_cost_per_run_usd: f64,
    require_review_on_diff: bool,
    allow_production_mutation: bool,
    completion_criteria: Vec<String>,
    escalation_rules: Vec<String>,
    routing_keywords: Vec<String>,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

const VERTICAL_COLUMNS: &str = "id, code, name, mission, status, is_core, can_block_high_risk, \
    capabilities, operating_instructions, authorized_tools, accessible_repository_ids, \
    configured_model_route_ids, assigned_skill_slugs, assigned_mcp_server_ids, \
    assigned_plugin_ids, max_concurrent_runs, max_cost_per_run_usd, require_review_on_diff, \
    allow_production_mutation, completion_criteria, escalation_rules, routing_keywords, \
    created_at, updated_at";

impl From<VerticalRow> for VerticalRecord {
    fn from(row: VerticalRow) -> Self {
        VerticalRecord {
            id: row.id,
            code: row.code,
            name: row.name,
            mission: row.mission,
            status: row.status,
            is_core: row.is_core,
            can_block_high_risk: row.can_block_high_risk,
            capabilities: serde_json::from_value(row.capabilities).unwrap_or_default(),
            operating_instructions: row.operating_instructions,
            authorized_tools: row.authorized_tools,
            accessible_repository_ids: row.accessible_repository_ids,
            configured_model_route_ids: row.configured_model_route_ids,
            assigned_skill_slugs: row.assigned_skill_slugs,
            assigned_mcp_server_ids: row.assigned_mcp_server_ids,
            assigned_plugin_ids: row.assigned_plugin_ids,
            operational_limits: OperationalLimitsRecord {
                max_concurrent_runs: row.max_concurrent_runs,
                max_cost_per_run_usd: row.max_cost_per_run_usd,
                require_review_on_diff: row.require_review_on_diff,
                allow_production_mutation: row.allow_production_mutation,
            },
            completion_criteria: row.completion_criteria,
            escalation_rules: row.escalation_rules,
            routing_keywords: row.routing_keywords,
            created_at: row.created_at,
            updated_at: row.updated_at,
        }
    }
}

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

fn str_port(value: Option<&Value>, max_chars: usize) -> String {
    match value.and_then(|v| v.as_str()) {
        Some(text) => text.trim().chars().take(max_chars).collect(),
        None => String::new(),
    }
}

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

async fn audit_vertical(
    state: &AppState,
    context: &AuthContext,
    action: &str,
    vertical_id: &str,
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
            resource_type: "vertical".to_string(),
            resource_id: Some(vertical_id.to_string()),
            outcome: "success",
            details,
        },
    )
    .await;
}

fn short_id() -> String {
    Uuid::new_v4().simple().to_string()[..6].to_string()
}

pub(crate) async fn seed_defaults_if_empty(
    state: &AppState,
    organization_id: Uuid,
) -> anyhow::Result<()> {
    let count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM engineering_verticals WHERE organization_id = $1")
            .bind(organization_id)
            .fetch_one(&state.db)
            .await?;
    if count > 0 {
        return Ok(());
    }
    let mut tx = state.db.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtext($1))")
        .bind(organization_id.to_string())
        .execute(&mut *tx)
        .await?;
    for seed in VERTICAL_SEEDS {
        let VerticalSeed {
            id,
            code,
            name,
            mission,
            can_block_high_risk,
            capabilities,
            operating_instructions,
            authorized_tools,
            max_concurrent_runs,
            max_cost_per_run_usd,
            require_review_on_diff,
            allow_production_mutation,
            completion_criteria,
            escalation_rules,
            routing_keywords,
        } = seed;
        let caps: Vec<Value> = capabilities
            .iter()
            .map(|(cap_id, cap_name, cap_description)| {
                json!({ "id": cap_id, "name": cap_name, "description": cap_description })
            })
            .collect();
        sqlx::query(
            "INSERT INTO engineering_verticals \
                (organization_id, id, code, name, mission, is_core, can_block_high_risk, \
                 capabilities, operating_instructions, authorized_tools, max_concurrent_runs, \
                 max_cost_per_run_usd, require_review_on_diff, allow_production_mutation, \
                 completion_criteria, escalation_rules, routing_keywords) \
             VALUES ($1, $2, $3, $4, $5, true, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16) \
             ON CONFLICT (organization_id, id) DO NOTHING",
        )
        .bind(organization_id)
        .bind(id)
        .bind(code)
        .bind(name)
        .bind(mission)
        .bind(can_block_high_risk)
        .bind(json!(caps))
        .bind(operating_instructions)
        .bind(authorized_tools)
        .bind(max_concurrent_runs)
        .bind(max_cost_per_run_usd)
        .bind(require_review_on_diff)
        .bind(allow_production_mutation)
        .bind(completion_criteria)
        .bind(escalation_rules)
        .bind(routing_keywords)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(())
}

async fn load_vertical(
    state: &AppState,
    organization_id: Uuid,
    vertical_id: &str,
) -> anyhow::Result<Option<VerticalRecord>> {
    let row = sqlx::query_as::<_, VerticalRow>(&format!(
        "SELECT {VERTICAL_COLUMNS} FROM engineering_verticals \
         WHERE organization_id = $1 AND id = $2"
    ))
    .bind(organization_id)
    .bind(vertical_id)
    .fetch_optional(&state.db)
    .await?;
    Ok(row.map(VerticalRecord::from))
}

#[derive(Debug, Serialize, ToSchema)]
pub struct VerticalListResponse {
    pub verticals: Vec<VerticalRecord>,
}

#[utoipa::path(
    get,
    path = "/api/v1/verticals",
    tag = "brain",
    responses(
        (status = 200, description = "Engineering verticals", body = VerticalListResponse),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn list_verticals(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(error) = seed_defaults_if_empty(&state, context.organization.id).await {
        return ApiError::internal(error).into_response();
    }
    let rows = sqlx::query_as::<_, VerticalRow>(&format!(
        "SELECT {VERTICAL_COLUMNS} FROM engineering_verticals \
         WHERE organization_id = $1 ORDER BY code ASC, id ASC"
    ))
    .bind(context.organization.id)
    .fetch_all(&state.db)
    .await;
    match rows {
        Ok(rows) => Json(VerticalListResponse {
            verticals: rows.into_iter().map(VerticalRecord::from).collect(),
        })
        .into_response(),
        Err(error) => ApiError::internal(error).into_response(),
    }
}

fn clamp_runs(value: Option<&Value>) -> i32 {
    let parsed = value
        .and_then(|v| v.as_f64())
        .filter(|v| v.is_finite())
        .unwrap_or(2.0);
    parsed.round().clamp(1.0, 20.0) as i32
}

fn clamp_cost(value: Option<&Value>) -> f64 {
    value
        .and_then(|v| v.as_f64())
        .filter(|v| v.is_finite())
        .unwrap_or(5.0)
        .clamp(1.0, 500.0)
}

#[derive(Debug, Serialize, ToSchema)]
pub struct VerticalResponse {
    pub vertical: VerticalRecord,
}

#[utoipa::path(
    post,
    path = "/api/v1/verticals",
    tag = "brain",
    request_body(content = serde_json::Value, description = "Fields: `name`, `mission`, `code`, `capabilities`, `operationalLimits`, `operatingInstructions`, `status`, `canBlockHighRisk`, `authorizedTools`, `accessibleRepositoryIds`, `configuredModelRouteIds`, `completionCriteria`, `escalationRules`, `routingKeywords`."),
    responses(
        (status = 201, description = "Vertical created", body = VerticalResponse),
        (status = 400, description = "Validation error", body = crate::api::auth::NodeErrorBody),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn create_vertical(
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
    let mission = str_port(body.get("mission"), 800);
    if name.chars().count() < 2 || mission.chars().count() < 10 {
        return node_error(
            StatusCode::BAD_REQUEST,
            "Vertical name (>=2 chars) and mission (>=10 chars) are required",
        );
    }
    let org = context.organization.id;
    if let Err(error) = seed_defaults_if_empty(&state, org).await {
        return ApiError::internal(error).into_response();
    }
    let count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM engineering_verticals WHERE organization_id = $1")
            .bind(org)
            .fetch_one(&state.db)
            .await
            .unwrap_or(0);
    let code_raw = str_port(body.get("code"), 10).to_uppercase();
    let code = if code_raw.is_empty() {
        format!("V{:02}", count + 1)
    } else {
        code_raw
    };
    let slug_source: String = name
        .to_lowercase()
        .chars()
        .map(|ch| if ch.is_ascii_alphanumeric() { ch } else { '-' })
        .collect();
    let slug_trimmed = slug_source.trim_matches('-');
    let slug: String = slug_trimmed.chars().take(30).collect();
    let slug = if slug.is_empty() {
        "custom".to_string()
    } else {
        slug
    };
    let vertical_id = format!(
        "{}-{}-{}",
        code.to_lowercase(),
        slug,
        &Uuid::new_v4().simple().to_string()[..4]
    );

    let capabilities: Vec<Value> = body
        .get("capabilities")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter(|item| item.get("name").and_then(Value::as_str).is_some())
                .take(12)
                .map(|item| {
                    json!({
                        "id": format!("cap-{}", short_id()),
                        "name": str_port(item.get("name"), 100),
                        "description": str_port(item.get("description"), 300),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let capabilities = if capabilities.is_empty() {
        vec![json!({
            "id": format!("cap-{}", short_id()),
            "name": "Domain Execution",
            "description": mission.chars().take(160).collect::<String>(),
        })]
    } else {
        capabilities
    };
    let limits = body.get("operationalLimits");
    let max_runs = clamp_runs(limits.and_then(|v| v.get("maxConcurrentRuns")));
    let max_cost = clamp_cost(limits.and_then(|v| v.get("maxCostPerRunUsd")));
    let require_review = limits
        .and_then(|v| v.get("requireReviewOnDiff"))
        .and_then(Value::as_bool)
        != Some(false);
    let allow_prod = limits
        .and_then(|v| v.get("allowProductionMutation"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let operating = str_port(body.get("operatingInstructions"), 2000);
    let operating = if operating.is_empty() {
        "Follow workspace RBAC, evidence, and approval policies.".to_string()
    } else {
        operating
    };
    let status = if body.get("status").and_then(Value::as_str) == Some("paused") {
        "paused"
    } else {
        "active"
    };
    let inserted = sqlx::query_as::<_, VerticalRow>(&format!(
        "INSERT INTO engineering_verticals \
            (organization_id, id, code, name, mission, status, can_block_high_risk, capabilities, \
             operating_instructions, authorized_tools, accessible_repository_ids, configured_model_route_ids, \
             max_concurrent_runs, max_cost_per_run_usd, require_review_on_diff, allow_production_mutation, \
             completion_criteria, escalation_rules, routing_keywords) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17, $18, $19) \
         RETURNING {VERTICAL_COLUMNS}"
    ))
    .bind(org)
    .bind(&vertical_id)
    .bind(&code)
    .bind(&name)
    .bind(&mission)
    .bind(status)
    .bind(body.get("canBlockHighRisk").and_then(Value::as_bool).unwrap_or(false))
    .bind(json!(capabilities))
    .bind(&operating)
    .bind(str_arr(body.get("authorizedTools"), 20, 80))
    .bind(str_arr(body.get("accessibleRepositoryIds"), 50, 64))
    .bind(str_arr(body.get("configuredModelRouteIds"), 10, 64))
    .bind(max_runs)
    .bind(max_cost)
    .bind(require_review)
    .bind(allow_prod)
    .bind(str_arr(body.get("completionCriteria"), 10, 240))
    .bind(str_arr(body.get("escalationRules"), 10, 240))
    .bind(str_arr(body.get("routingKeywords"), 30, 60))
    .fetch_one(&state.db)
    .await;
    match inserted {
        Ok(row) => {
            let record: VerticalRecord = row.into();
            audit_vertical(
                &state,
                &context,
                "vertical:create",
                &record.id,
                format!(
                    "Registered custom engineering vertical {} ({})",
                    record.code, record.name
                ),
            )
            .await;
            (
                StatusCode::CREATED,
                Json(VerticalResponse { vertical: record }),
            )
                .into_response()
        }
        Err(error) => ApiError::internal(error).into_response(),
    }
}

#[utoipa::path(
    patch,
    path = "/api/v1/verticals/{vertical_id}",
    tag = "brain",
    params(("vertical_id" = String, Path, description = "Vertical identifier")),
    request_body(content = serde_json::Value, description = "Fields: `name`, `mission`, `status`, `operatingInstructions`, `authorizedTools`, `assignedSkillSlugs`, `assignedMcpServerIds`, `accessibleRepositoryIds`, `configuredModelRouteIds`, `completionCriteria`, `escalationRules`, `routingKeywords`, `operationalLimits`."),
    responses(
        (status = 200, description = "Vertical updated", body = VerticalResponse),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "Vertical not found", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn patch_vertical(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(vertical_id): Path<String>,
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
    let existing = match load_vertical(&state, org, &vertical_id).await {
        Ok(row) => row,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let Some(existing) = existing else {
        return node_error(StatusCode::NOT_FOUND, "Engineering vertical not found");
    };
    let name = match body.get("name").and_then(Value::as_str) {
        Some(raw) if raw.trim().chars().count() >= 2 => str_port(body.get("name"), 100),
        _ => existing.name.clone(),
    };
    let mission = match body.get("mission").and_then(Value::as_str) {
        Some(raw) if raw.trim().chars().count() >= 5 => str_port(body.get("mission"), 800),
        _ => existing.mission.clone(),
    };
    let status = match body.get("status").and_then(Value::as_str) {
        Some("active") | Some("paused") => body
            .get("status")
            .and_then(Value::as_str)
            .expect("checked")
            .to_string(),
        _ => existing.status.clone(),
    };
    let operating = if body
        .get("operatingInstructions")
        .is_some_and(Value::is_string)
    {
        str_port(body.get("operatingInstructions"), 2000)
    } else {
        existing.operating_instructions.clone()
    };
    let pick_arr = |key: &str, current: &Vec<String>, max_items: usize, max_len: usize| {
        if body.get(key).is_some_and(Value::is_array) {
            str_arr(body.get(key), max_items, max_len)
        } else {
            current.clone()
        }
    };
    let authorized_tools = pick_arr("authorizedTools", &existing.authorized_tools, 25, 80);
    let assigned_skill_slugs =
        pick_arr("assignedSkillSlugs", &existing.assigned_skill_slugs, 40, 80);
    let assigned_mcp = pick_arr(
        "assignedMcpServerIds",
        &existing.assigned_mcp_server_ids,
        20,
        80,
    );
    let accessible_repos = pick_arr(
        "accessibleRepositoryIds",
        &existing.accessible_repository_ids,
        50,
        64,
    );
    let configured_routes = pick_arr(
        "configuredModelRouteIds",
        &existing.configured_model_route_ids,
        10,
        64,
    );
    let completion = pick_arr("completionCriteria", &existing.completion_criteria, 12, 240);
    let escalation = pick_arr("escalationRules", &existing.escalation_rules, 12, 240);
    let keywords = pick_arr("routingKeywords", &existing.routing_keywords, 40, 60);

    let limits = body.get("operationalLimits");
    let max_runs = match limits.and_then(|v| v.get("maxConcurrentRuns")) {
        Some(value) if !value.is_null() => clamp_runs(Some(value)),
        _ => existing.operational_limits.max_concurrent_runs,
    };
    let max_cost = match limits.and_then(|v| v.get("maxCostPerRunUsd")) {
        Some(value) if !value.is_null() => clamp_cost(Some(value)),
        _ => existing.operational_limits.max_cost_per_run_usd,
    };
    let require_review = limits
        .and_then(|v| v.get("requireReviewOnDiff"))
        .and_then(Value::as_bool)
        .unwrap_or(existing.operational_limits.require_review_on_diff);
    let allow_prod = limits
        .and_then(|v| v.get("allowProductionMutation"))
        .and_then(Value::as_bool)
        .unwrap_or(existing.operational_limits.allow_production_mutation);

    let updated = sqlx::query_as::<_, VerticalRow>(&format!(
        "UPDATE engineering_verticals SET name = $3, mission = $4, status = $5, \
            operating_instructions = $6, authorized_tools = $7, assigned_skill_slugs = $8, \
            assigned_mcp_server_ids = $9, accessible_repository_ids = $10, \
            configured_model_route_ids = $11, completion_criteria = $12, escalation_rules = $13, \
            routing_keywords = $14, max_concurrent_runs = $15, max_cost_per_run_usd = $16, \
            require_review_on_diff = $17, allow_production_mutation = $18, updated_at = now() \
         WHERE organization_id = $1 AND id = $2 RETURNING {VERTICAL_COLUMNS}"
    ))
    .bind(org)
    .bind(&vertical_id)
    .bind(&name)
    .bind(&mission)
    .bind(&status)
    .bind(&operating)
    .bind(&authorized_tools)
    .bind(&assigned_skill_slugs)
    .bind(&assigned_mcp)
    .bind(&accessible_repos)
    .bind(&configured_routes)
    .bind(&completion)
    .bind(&escalation)
    .bind(&keywords)
    .bind(max_runs)
    .bind(max_cost)
    .bind(require_review)
    .bind(allow_prod)
    .fetch_one(&state.db)
    .await;
    match updated {
        Ok(row) => {
            let record: VerticalRecord = row.into();
            audit_vertical(
                &state,
                &context,
                "vertical:update",
                &record.id,
                format!(
                    "Updated engineering vertical {} ({})",
                    record.code, record.name
                ),
            )
            .await;
            Json(VerticalResponse { vertical: record }).into_response()
        }
        Err(error) => ApiError::internal(error).into_response(),
    }
}

#[utoipa::path(
    delete,
    path = "/api/v1/verticals/{vertical_id}",
    tag = "brain",
    params(("vertical_id" = String, Path, description = "Vertical identifier")),
    responses(
        (status = 200, description = "Vertical deleted", body = crate::api::auth::OkResponse),
        (status = 400, description = "Core vertical cannot be deleted", body = crate::api::auth::NodeErrorBody),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "Vertical not found", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn delete_vertical(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(vertical_id): Path<String>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = require_governance(context.role) {
        return response;
    }
    let org = context.organization.id;
    let existing = match load_vertical(&state, org, &vertical_id).await {
        Ok(row) => row,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let Some(existing) = existing else {
        return node_error(StatusCode::NOT_FOUND, "Engineering vertical not found");
    };
    if existing.is_core {
        return node_error(
            StatusCode::BAD_REQUEST,
            "Core engineering verticals (V01–V12) cannot be deleted; pause or edit them instead.",
        );
    }
    match sqlx::query("DELETE FROM engineering_verticals WHERE organization_id = $1 AND id = $2")
        .bind(org)
        .bind(&vertical_id)
        .execute(&state.db)
        .await
    {
        Ok(_) => {
            audit_vertical(
                &state,
                &context,
                "vertical:delete",
                &existing.id,
                format!(
                    "Deleted custom engineering vertical {} ({})",
                    existing.code, existing.name
                ),
            )
            .await;
            Json(crate::api::auth::OkResponse { ok: true }).into_response()
        }
        Err(error) => ApiError::internal(error).into_response(),
    }
}
