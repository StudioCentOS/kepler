//! IDE Store core (R7a): installed MCP servers, installed plugins and JSON
//! lifecycle hooks, ported from `storeCatalogRouter.ts` (MCP, plugins and
//! hooks sections only; repo study stays in Node for a later slice). The
//! marketplace search, marketplace skill install and desktop tool registry
//! routes live in the `marketplace` submodule (R7b).
//!
//! Seeds are inserted per organization on first use of an empty table, under
//! an advisory lock, exactly as Node seeded its store at creation: the four
//! MCP servers from `createEmptyState`, the fifteen Antigravity default
//! plugins plus the five workspace gate plugins, and the two default hooks.
//! Seeds are inserted in reverse so `ORDER BY seq DESC` reproduces Node's
//! array order (new records have unshifted to the front there).
//!
//! Fidelity divergence (documented, deliberate): Node's state loader also
//! *resurrected* missing defaults into a non-empty list (the Chrome MCP
//! server always, every missing Antigravity plugin, the default hooks when
//! empty). That partial resurrection is not implemented here: seeding happens
//! only when a table is empty, so a default an operator deleted stays
//! deleted. The empty-table reseed on the next list does match Node.
//!
//! The hook firing engine is out of scope: this slice is CRUD only, with the
//! trigger columns ready. Validation order, error strings, permission gates
//! and audit actions mirror Node route by route.

pub mod catalog;
pub mod connected;
pub mod for_agents;
pub mod marketplace;
pub mod probes;
pub mod secrets;
pub mod skill_packs;
pub mod urls;

use axum::{
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, patch, post, put},
    Json, Router,
};
use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::Value;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{
    api::auth::node_error, auth::AuthContext, brain::plan_engine::redact_secrets, error::ApiError,
    state::AppState,
};

use catalog::{
    CuratedMcpCatalogItem, CuratedPluginCatalogItem, ANTIGRAVITY_DEFAULT_INSTALLED_SLUGS,
    CURATED_MCP_CATALOG, CURATED_PLUGIN_CATALOG, WORKSPACE_GATE_PLUGIN_SLUGS,
};
use probes::{is_valid_env_var_name, probe_mcp_server, probe_mcp_stdio_server};
use urls::{allow_private_from_env, validate_external_url};

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/v1/store/mcp",
            get(list_mcp_servers).post(create_mcp_server),
        )
        .route(
            "/api/v1/store/mcp/{id}",
            patch(patch_mcp_server).delete(delete_mcp_server),
        )
        .route(
            "/api/v1/store/mcp/{id}/secret",
            put(put_mcp_secret).delete(delete_mcp_secret),
        )
        .route("/api/v1/store/mcp/{id}/probe", post(probe_mcp))
        .route(
            "/api/v1/store/plugins",
            get(list_plugins).post(create_plugin),
        )
        .route(
            "/api/v1/store/plugins/{id}",
            patch(patch_plugin).delete(delete_plugin),
        )
        .route(
            "/api/v1/store/plugins/{id}/secret",
            put(put_plugin_secret).delete(delete_plugin_secret),
        )
        .route("/api/v1/store/hooks", get(list_hooks).post(create_hook))
        .route(
            "/api/v1/store/hooks/{id}",
            patch(patch_hook).delete(delete_hook),
        )
}

// ---------------------------------------------------------------------------
// Shared helpers (Node routerHelpers ports)
// ---------------------------------------------------------------------------

async fn auth_or_node_error(
    state: &AppState,
    headers: &HeaderMap,
) -> Result<AuthContext, Response> {
    crate::api::auth::require_auth(state, headers)
        .await
        .map_err(|_| node_error(StatusCode::UNAUTHORIZED, "Authentication required"))
}

/// Node `requirePerm('docs:write', ...)` mapped onto the Rust roles.
fn require_docs_write(role: crate::auth::Role) -> Result<(), Response> {
    if role.can_create_project() {
        Ok(())
    } else {
        Err(node_error(
            StatusCode::FORBIDDEN,
            "Insufficient role permissions (docs:write required)",
        ))
    }
}

/// Node `requirePerm('governance:write', ...)` mapped onto owner/admin.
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

/// Node `str(value, maxLen)`: trim, then take at most `maxLen` chars.
fn str_port(value: Option<&Value>, max_chars: usize) -> String {
    match value.and_then(|value| value.as_str()) {
        Some(text) => text.trim().chars().take(max_chars).collect(),
        None => String::new(),
    }
}

/// Node `strArr(value, maxItems, maxLen)`.
fn str_arr(value: Option<&Value>, max_items: usize, max_len: usize) -> Vec<String> {
    match value.and_then(|value| value.as_array()) {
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

fn param_id(raw: &str) -> String {
    raw.trim().chars().take(80).collect()
}

fn opt_nonempty(text: String) -> Option<String> {
    if text.is_empty() {
        None
    } else {
        Some(text)
    }
}

/// Node `slugify`: lowercase, non-alphanumeric runs to `-`, trim dashes,
/// cap at 64 chars.
fn slugify(raw: &str) -> String {
    let lowered = raw.to_lowercase();
    let mut out = String::with_capacity(lowered.len());
    let mut last_was_dash = false;
    for ch in lowered.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch);
            last_was_dash = false;
        } else if !out.is_empty() && !last_was_dash {
            out.push('-');
            last_was_dash = true;
        }
    }
    let trimmed = out.trim_matches('-');
    trimmed.chars().take(64).collect()
}

fn new_prefixed_id(prefix: &str) -> String {
    format!("{prefix}-{}", &Uuid::new_v4().simple().to_string()[..8])
}

fn validate_url(raw: &str, message_prefix: &str) -> Result<(), Response> {
    match validate_external_url(raw, allow_private_from_env()) {
        Ok(_) => Ok(()),
        Err(error) => Err(node_error(
            StatusCode::BAD_REQUEST,
            format!("{message_prefix}: {error}"),
        )),
    }
}

async fn audit_store(
    state: &AppState,
    context: &AuthContext,
    action: &str,
    resource_type: &str,
    resource_id: &str,
    outcome: &'static str,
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
            resource_type: resource_type.to_string(),
            resource_id: Some(resource_id.to_string()),
            outcome,
            details,
        },
    )
    .await;
}

/// Node `mayChooseCommand`: picking a stdio command needs
/// `integrations:write` (owner/admin here); a denial is audited.
async fn check_command_gate(
    state: &AppState,
    context: &AuthContext,
    resource_id: &str,
) -> Result<(), Response> {
    if context.role.can_manage_members() {
        return Ok(());
    }
    audit_store(
        state,
        context,
        "store:mcp_command",
        "mcp_server",
        resource_id,
        "denied",
        format!(
            "Role \"{}\" cannot set the command of an MCP server",
            context.role.as_str()
        ),
    )
    .await;
    Err(node_error(
        StatusCode::FORBIDDEN,
        "Insufficient role permissions (integrations:write required)",
    ))
}

fn secret_from_body(body: &Value) -> String {
    body.get("secret")
        .and_then(Value::as_str)
        .map(|text| text.trim().to_string())
        .unwrap_or_default()
}

fn check_secret_input(
    secret: &str,
    env_var_raw: &str,
    env_var_message: &str,
) -> Result<(), Response> {
    if !env_var_raw.is_empty() && !is_valid_env_var_name(env_var_raw) {
        return Err(node_error(
            StatusCode::BAD_REQUEST,
            env_var_message.to_string(),
        ));
    }
    let length = secret.chars().count();
    if secret.is_empty() || !(4..=4096).contains(&length) {
        return Err(node_error(
            StatusCode::BAD_REQUEST,
            "A valid secret token (4\u{2013}4096 chars) is required.",
        ));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// MCP servers
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct McpServerRecord {
    pub id: String,
    pub slug: String,
    pub name: String,
    pub description: String,
    pub transport: String,
    #[serde(rename = "endpointUrl", skip_serializing_if = "Option::is_none")]
    pub endpoint_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    pub category: String,
    pub tools: Vec<String>,
    pub enabled: bool,
    pub status: String,
    pub source: String,
    #[serde(rename = "secretEnvVar", skip_serializing_if = "Option::is_none")]
    pub secret_env_var: Option<String>,
    #[serde(rename = "hasSecret")]
    pub has_secret: bool,
    #[serde(rename = "mcpAppSpec", skip_serializing_if = "Option::is_none")]
    pub mcp_app_spec: Option<String>,
    #[serde(rename = "lastTestedAt", skip_serializing_if = "Option::is_none")]
    pub last_tested_at: Option<DateTime<Utc>>,
    #[serde(rename = "lastError", skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
    #[serde(rename = "installedAt")]
    pub installed_at: DateTime<Utc>,
    #[serde(rename = "updatedAt")]
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, sqlx::FromRow)]
struct McpRow {
    id: String,
    slug: String,
    name: String,
    description: String,
    transport: String,
    endpoint_url: Option<String>,
    command: Option<String>,
    category: String,
    tools: Vec<String>,
    enabled: bool,
    status: String,
    source: String,
    secret_env_var: Option<String>,
    mcp_app_spec: Option<String>,
    last_tested_at: Option<DateTime<Utc>>,
    last_error: Option<String>,
    sealed_secret: Option<String>,
    installed_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

const MCP_COLUMNS: &str = "id, slug, name, description, transport, endpoint_url, command, \
    category, tools, enabled, status, source, secret_env_var, mcp_app_spec, \
    last_tested_at, last_error, sealed_secret, installed_at, updated_at";

/// Node `hasMcpServerSecret`: vault only, and only when the sealed value
/// actually opens under this record's AAD.
fn mcp_has_secret(row: &McpRow) -> bool {
    row.sealed_secret
        .as_deref()
        .and_then(|sealed| secrets::unseal_secret(sealed, &format!("mcp_server:{}", row.id)))
        .is_some_and(|plain| !plain.is_empty())
}

fn mcp_secret(row: &McpRow) -> Option<String> {
    row.sealed_secret
        .as_deref()
        .and_then(|sealed| secrets::unseal_secret(sealed, &format!("mcp_server:{}", row.id)))
        .filter(|plain| !plain.is_empty())
}

fn public_mcp(row: McpRow) -> McpServerRecord {
    let has_secret = mcp_has_secret(&row);
    McpServerRecord {
        has_secret,
        id: row.id,
        slug: row.slug,
        name: row.name,
        description: row.description,
        transport: row.transport,
        endpoint_url: row.endpoint_url,
        command: row.command,
        category: row.category,
        tools: row.tools,
        enabled: row.enabled,
        status: row.status,
        source: row.source,
        secret_env_var: row.secret_env_var,
        mcp_app_spec: row.mcp_app_spec,
        last_tested_at: row.last_tested_at,
        last_error: row.last_error,
        installed_at: row.installed_at,
        updated_at: row.updated_at,
    }
}

async fn load_mcp_rows(state: &AppState, organization_id: Uuid) -> anyhow::Result<Vec<McpRow>> {
    sqlx::query_as::<_, McpRow>(&format!(
        "SELECT {MCP_COLUMNS} FROM store_mcp_servers \
         WHERE organization_id = $1 ORDER BY seq DESC"
    ))
    .bind(organization_id)
    .fetch_all(&state.db)
    .await
    .map_err(anyhow::Error::from)
}

async fn load_mcp_row(
    state: &AppState,
    organization_id: Uuid,
    id: &str,
) -> anyhow::Result<Option<McpRow>> {
    sqlx::query_as::<_, McpRow>(&format!(
        "SELECT {MCP_COLUMNS} FROM store_mcp_servers \
         WHERE organization_id = $1 AND id = $2"
    ))
    .bind(organization_id)
    .bind(id)
    .fetch_optional(&state.db)
    .await
    .map_err(anyhow::Error::from)
}

async fn load_mcp_by_slug(
    state: &AppState,
    organization_id: Uuid,
    slug: &str,
) -> anyhow::Result<Option<McpRow>> {
    sqlx::query_as::<_, McpRow>(&format!(
        "SELECT {MCP_COLUMNS} FROM store_mcp_servers \
         WHERE organization_id = $1 AND slug = $2"
    ))
    .bind(organization_id)
    .bind(slug)
    .fetch_optional(&state.db)
    .await
    .map_err(anyhow::Error::from)
}

#[derive(Debug, Serialize, ToSchema)]
pub struct StdioPoolEntry {
    pub command: String,
    #[serde(rename = "callCount")]
    pub call_count: i64,
    #[serde(rename = "cachedToolCount")]
    pub cached_tool_count: i64,
    #[serde(rename = "lastUsedAt")]
    pub last_used_at: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct StdioPoolStats {
    #[serde(rename = "activeConnections")]
    pub active_connections: i64,
    #[serde(rename = "maxConnections")]
    pub max_connections: i64,
    pub entries: Vec<StdioPoolEntry>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct McpListResponse {
    pub servers: Vec<McpServerRecord>,
    #[serde(rename = "curatedCatalog")]
    pub curated_catalog: &'static [CuratedMcpCatalogItem],
    #[serde(rename = "stdioPool")]
    pub stdio_pool: StdioPoolStats,
}

#[utoipa::path(
    get,
    path = "/api/v1/store/mcp",
    tag = "store",
    responses(
        (status = 200, description = "Installed MCP servers and the curated catalog", body = McpListResponse),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn list_mcp_servers(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(error) = ensure_store_seeded(&state, context.organization.id).await {
        return ApiError::internal(error).into_response();
    }
    match load_mcp_rows(&state, context.organization.id).await {
        Ok(rows) => Json(McpListResponse {
            servers: rows.into_iter().map(public_mcp).collect(),
            curated_catalog: CURATED_MCP_CATALOG,
            // Spawn-per-probe replaces Node's stdio pool (see probes.rs).
            stdio_pool: StdioPoolStats {
                active_connections: 0,
                max_connections: 8,
                entries: Vec::new(),
            },
        })
        .into_response(),
        Err(error) => ApiError::internal(error).into_response(),
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct McpInstallResponse {
    pub server: McpServerRecord,
    #[serde(rename = "alreadyInstalled", skip_serializing_if = "Option::is_none")]
    pub already_installed: Option<bool>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct McpServerResponse {
    pub server: McpServerRecord,
}

#[utoipa::path(
    post,
    path = "/api/v1/store/mcp",
    tag = "store",
    request_body(content = serde_json::Value, description = "Fields: `curatedSlug`, `name`, `slug`, `description`, `endpointUrl`, `transport`, `command`, `category`, `tools`, `source`."),
    responses(
        (status = 201, description = "MCP server installed", body = McpInstallResponse),
        (status = 200, description = "MCP server already installed", body = McpInstallResponse),
        (status = 400, description = "Validation error", body = crate::api::auth::NodeErrorBody),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn create_mcp_server(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = require_docs_write(context.role) {
        return response;
    }
    let curated_slug = str_port(body.get("curatedSlug"), 80);
    let curated = CURATED_MCP_CATALOG
        .iter()
        .find(|item| item.slug == curated_slug);
    let name_input = str_port(body.get("name"), 120);
    let name = if !name_input.is_empty() {
        name_input
    } else {
        curated
            .map(|item| item.name.to_string())
            .unwrap_or_default()
    };
    let slug_input = str_port(body.get("slug"), 80);
    let slug_source = if !slug_input.is_empty() {
        slug_input
    } else {
        curated
            .map(|item| item.slug.to_string())
            .unwrap_or_else(|| name.clone())
    };
    let slug = slugify(&slug_source);
    let description_input = str_port(body.get("description"), 600);
    let description = if !description_input.is_empty() {
        description_input
    } else {
        curated
            .map(|item| item.description.to_string())
            .unwrap_or_else(|| "Model Context Protocol tool server".to_string())
    };
    let endpoint_input = str_port(body.get("endpointUrl"), 320);
    let transport = match body.get("transport").and_then(Value::as_str) {
        Some("stdio") => "stdio".to_string(),
        Some("http") => "http".to_string(),
        _ => curated
            .map(|item| item.transport.to_string())
            .unwrap_or_else(|| {
                if !endpoint_input.is_empty() {
                    "http".to_string()
                } else {
                    "stdio".to_string()
                }
            }),
    };
    let endpoint_url = opt_nonempty(endpoint_input).or_else(|| {
        curated
            .and_then(|item| item.default_endpoint_url)
            .map(str::to_string)
    });
    let command_input = str_port(body.get("command"), 320);
    let command = opt_nonempty(command_input).or_else(|| {
        curated
            .and_then(|item| item.default_command)
            .map(str::to_string)
    });
    // The command gate runs before name/URL validation, as in Node.
    let curated_command = curated
        .and_then(|item| item.default_command)
        .map(str::to_string);
    if command != curated_command {
        if let Err(response) = check_command_gate(&state, &context, "*").await {
            return response;
        }
    }
    let category_raw = {
        let raw = str_port(body.get("category"), 32);
        if !raw.is_empty() {
            raw
        } else {
            curated
                .map(|item| item.category.to_string())
                .unwrap_or_else(|| "code".to_string())
        }
    };
    let category = match category_raw.as_str() {
        "code" | "data" | "browser" | "ops" | "docs" | "memory" => category_raw,
        _ => "code".to_string(),
    };
    let tools_input = str_arr(body.get("tools"), 30, 80);
    let final_tools = if !tools_input.is_empty() {
        tools_input
    } else {
        curated
            .map(|item| item.tools.iter().map(|tool| tool.to_string()).collect())
            .unwrap_or_default()
    };

    let org = context.organization.id;
    if let Err(error) = ensure_store_seeded(&state, org).await {
        return ApiError::internal(error).into_response();
    }
    if name.chars().count() < 2 || slug.is_empty() {
        return node_error(StatusCode::BAD_REQUEST, "MCP server name is required");
    }
    if transport == "http" {
        if let Some(endpoint) = &endpoint_url {
            if let Err(response) = validate_url(endpoint, "Invalid MCP endpoint URL") {
                return response;
            }
        }
    }
    let existing = match load_mcp_by_slug(&state, org, &slug).await {
        Ok(existing) => existing,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    if let Some(existing) = existing {
        let merged_endpoint = endpoint_url
            .clone()
            .or_else(|| existing.endpoint_url.clone());
        let merged_command = command.clone().or_else(|| existing.command.clone());
        let merged_tools = if final_tools.is_empty() {
            existing.tools.clone()
        } else {
            final_tools.clone()
        };
        let updated = sqlx::query_as::<_, McpRow>(&format!(
            "UPDATE store_mcp_servers SET enabled = true, endpoint_url = $3, command = $4, \
                tools = $5, updated_at = now() \
             WHERE organization_id = $1 AND id = $2 RETURNING {MCP_COLUMNS}"
        ))
        .bind(org)
        .bind(&existing.id)
        .bind(merged_endpoint)
        .bind(merged_command)
        .bind(merged_tools)
        .fetch_one(&state.db)
        .await;
        return match updated {
            Ok(row) => Json(McpInstallResponse {
                server: public_mcp(row),
                already_installed: Some(true),
            })
            .into_response(),
            Err(error) => ApiError::internal(error).into_response(),
        };
    }

    let source = if curated.is_some() {
        "curated"
    } else if body.get("source").and_then(Value::as_str) == Some("registry") {
        "registry"
    } else {
        "custom"
    };
    let status = if transport == "stdio" {
        "connected"
    } else {
        "installed"
    };
    let id = new_prefixed_id("mcp");
    let inserted = sqlx::query_as::<_, McpRow>(&format!(
        "INSERT INTO store_mcp_servers \
            (organization_id, id, slug, name, description, transport, endpoint_url, command, \
             category, tools, enabled, status, source) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, true, $11, $12) \
         RETURNING {MCP_COLUMNS}"
    ))
    .bind(org)
    .bind(&id)
    .bind(&slug)
    .bind(&name)
    .bind(&description)
    .bind(&transport)
    .bind(&endpoint_url)
    .bind(&command)
    .bind(&category)
    .bind(&final_tools)
    .bind(status)
    .bind(source)
    .fetch_one(&state.db)
    .await;
    match inserted {
        Ok(row) => {
            let record = public_mcp(row);
            audit_store(
                &state,
                &context,
                "store:mcp_install",
                "mcp_server",
                &record.id,
                "success",
                format!(
                    "Installed MCP server \"{}\" ({})",
                    record.name, record.transport
                ),
            )
            .await;
            (
                StatusCode::CREATED,
                Json(McpInstallResponse {
                    server: record,
                    already_installed: None,
                }),
            )
                .into_response()
        }
        Err(error) => ApiError::internal(error).into_response(),
    }
}

#[utoipa::path(
    patch,
    path = "/api/v1/store/mcp/{id}",
    tag = "store",
    params(("id" = String, Path, description = "MCP server identifier")),
    request_body(content = serde_json::Value, description = "Fields: `command`, `enabled`, `endpointUrl`, `tools`."),
    responses(
        (status = 200, description = "MCP server updated", body = McpServerResponse),
        (status = 400, description = "Validation error", body = crate::api::auth::NodeErrorBody),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "MCP server not found", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn patch_mcp_server(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(raw_id): Path<String>,
    Json(body): Json<Value>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = require_docs_write(context.role) {
        return response;
    }
    let org = context.organization.id;
    if let Err(error) = ensure_store_seeded(&state, org).await {
        return ApiError::internal(error).into_response();
    }
    let id = param_id(&raw_id);
    let existing = match load_mcp_row(&state, org, &id).await {
        Ok(row) => row,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let Some(existing) = existing else {
        return node_error(StatusCode::NOT_FOUND, "MCP server not found");
    };
    let next_command = match body.get("command") {
        Some(Value::String(_)) => opt_nonempty(str_port(body.get("command"), 320)),
        _ => existing.command.clone(),
    };
    if next_command != existing.command {
        if let Err(response) = check_command_gate(&state, &context, &id).await {
            return response;
        }
    }
    let enabled = body
        .get("enabled")
        .and_then(Value::as_bool)
        .unwrap_or(existing.enabled);
    let next_endpoint = match body.get("endpointUrl") {
        Some(Value::String(_)) => {
            let candidate = str_port(body.get("endpointUrl"), 320);
            if candidate.is_empty() {
                None
            } else {
                if let Err(response) = validate_url(&candidate, "Invalid MCP endpoint URL") {
                    return response;
                }
                Some(candidate)
            }
        }
        _ => existing.endpoint_url.clone(),
    };
    let tools = if body.get("tools").is_some_and(Value::is_array) {
        str_arr(body.get("tools"), 30, 80)
    } else {
        existing.tools.clone()
    };
    // Node mutated fields before validating the URL; the DB port validates
    // first and applies atomically, so a rejected patch changes nothing.
    let updated = sqlx::query_as::<_, McpRow>(&format!(
        "UPDATE store_mcp_servers SET enabled = $3, endpoint_url = $4, command = $5, \
            tools = $6, updated_at = now() \
         WHERE organization_id = $1 AND id = $2 RETURNING {MCP_COLUMNS}"
    ))
    .bind(org)
    .bind(&id)
    .bind(enabled)
    .bind(&next_endpoint)
    .bind(&next_command)
    .bind(&tools)
    .fetch_one(&state.db)
    .await;
    match updated {
        Ok(row) => {
            let record = public_mcp(row);
            audit_store(
                &state,
                &context,
                "store:mcp_update",
                "mcp_server",
                &record.id,
                "success",
                format!(
                    "Updated MCP server \"{}\" (enabled={})",
                    record.name, record.enabled
                ),
            )
            .await;
            Json(McpServerResponse { server: record }).into_response()
        }
        Err(error) => ApiError::internal(error).into_response(),
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct McpSecretResponse {
    pub ok: bool,
    pub server: McpServerRecord,
}

#[utoipa::path(
    put,
    path = "/api/v1/store/mcp/{id}/secret",
    tag = "store",
    params(("id" = String, Path, description = "MCP server identifier")),
    request_body(content = serde_json::Value, description = "Fields: `secretEnvVar`, `secret`."),
    responses(
        (status = 200, description = "Secret stored", body = McpSecretResponse),
        (status = 400, description = "Validation error", body = crate::api::auth::NodeErrorBody),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "MCP server not found", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn put_mcp_secret(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(raw_id): Path<String>,
    Json(body): Json<Value>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = require_docs_write(context.role) {
        return response;
    }
    let org = context.organization.id;
    if let Err(error) = ensure_store_seeded(&state, org).await {
        return ApiError::internal(error).into_response();
    }
    let id = param_id(&raw_id);
    let existing = match load_mcp_row(&state, org, &id).await {
        Ok(row) => row,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let Some(existing) = existing else {
        return node_error(StatusCode::NOT_FOUND, "MCP server not found");
    };
    let secret = secret_from_body(&body);
    let env_var_raw = str_port(body.get("secretEnvVar"), 64);
    if let Err(response) = check_secret_input(
        &secret,
        &env_var_raw,
        "secretEnvVar must be an uppercase environment variable name (e.g. GITHUB_TOKEN).",
    ) {
        return response;
    }
    let sealed = secrets::seal_secret(&secret, &format!("mcp_server:{id}"));
    let next_env_var = if env_var_raw.is_empty() {
        existing.secret_env_var.clone()
    } else {
        Some(env_var_raw)
    };
    let updated = sqlx::query_as::<_, McpRow>(&format!(
        "UPDATE store_mcp_servers SET sealed_secret = $3, secret_env_var = $4, \
            updated_at = now() \
         WHERE organization_id = $1 AND id = $2 RETURNING {MCP_COLUMNS}"
    ))
    .bind(org)
    .bind(&id)
    .bind(&sealed)
    .bind(&next_env_var)
    .fetch_one(&state.db)
    .await;
    match updated {
        Ok(row) => {
            let record = public_mcp(row);
            let env_suffix = record
                .secret_env_var
                .as_deref()
                .map(|name| format!(" (env={name})"))
                .unwrap_or_default();
            audit_store(
                &state,
                &context,
                "store:mcp_secret_set",
                "mcp_server",
                &record.id,
                "success",
                format!(
                    "Stored encrypted vault credential for MCP server \"{}\"{}",
                    record.name, env_suffix
                ),
            )
            .await;
            Json(McpSecretResponse {
                ok: true,
                server: record,
            })
            .into_response()
        }
        Err(error) => ApiError::internal(error).into_response(),
    }
}

#[utoipa::path(
    delete,
    path = "/api/v1/store/mcp/{id}/secret",
    tag = "store",
    params(("id" = String, Path, description = "MCP server identifier")),
    responses(
        (status = 200, description = "Secret cleared", body = McpSecretResponse),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "MCP server not found", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn delete_mcp_secret(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(raw_id): Path<String>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = require_docs_write(context.role) {
        return response;
    }
    let org = context.organization.id;
    if let Err(error) = ensure_store_seeded(&state, org).await {
        return ApiError::internal(error).into_response();
    }
    let id = param_id(&raw_id);
    let existing = match load_mcp_row(&state, org, &id).await {
        Ok(row) => row,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let Some(existing) = existing else {
        return node_error(StatusCode::NOT_FOUND, "MCP server not found");
    };
    let name = existing.name.clone();
    let updated = sqlx::query_as::<_, McpRow>(&format!(
        "UPDATE store_mcp_servers SET sealed_secret = NULL, updated_at = now() \
         WHERE organization_id = $1 AND id = $2 RETURNING {MCP_COLUMNS}"
    ))
    .bind(org)
    .bind(&id)
    .fetch_one(&state.db)
    .await;
    match updated {
        Ok(row) => {
            let record = public_mcp(row);
            audit_store(
                &state,
                &context,
                "store:mcp_secret_clear",
                "mcp_server",
                &record.id,
                "success",
                format!("Cleared encrypted vault credential for MCP server \"{name}\""),
            )
            .await;
            Json(McpSecretResponse {
                ok: true,
                server: record,
            })
            .into_response()
        }
        Err(error) => ApiError::internal(error).into_response(),
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct McpProbeResponse {
    pub ok: bool,
    pub server: McpServerRecord,
    #[serde(rename = "latencyMs", skip_serializing_if = "Option::is_none")]
    pub latency_ms: Option<i64>,
}

#[utoipa::path(
    post,
    path = "/api/v1/store/mcp/{id}/probe",
    tag = "store",
    params(("id" = String, Path, description = "MCP server identifier")),
    responses(
        (status = 200, description = "Probe outcome", body = McpProbeResponse),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "MCP server not found", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn probe_mcp(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(raw_id): Path<String>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = require_docs_write(context.role) {
        return response;
    }
    let org = context.organization.id;
    if let Err(error) = ensure_store_seeded(&state, org).await {
        return ApiError::internal(error).into_response();
    }
    let id = param_id(&raw_id);
    let existing = match load_mcp_row(&state, org, &id).await {
        Ok(row) => row,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let Some(existing) = existing else {
        return node_error(StatusCode::NOT_FOUND, "MCP server not found");
    };
    let tested_at = Utc::now();
    let secret = mcp_secret(&existing);
    let (ok, latency_ms, status, last_error, tools) =
        if existing.transport == "http" && existing.endpoint_url.is_some() {
            let endpoint = existing.endpoint_url.clone().expect("checked");
            let probe = tokio::time::timeout(
                std::time::Duration::from_secs(30),
                probe_mcp_server(&endpoint, secret.as_deref()),
            )
            .await;
            let (probe_ok, probe_latency, probe_tools, probe_error) = match probe {
                Ok(outcome) => (outcome.ok, outcome.latency_ms, outcome.tools, outcome.error),
                Err(_) => (
                    false,
                    30_000,
                    Vec::new(),
                    Some("MCP probe timed out after 30s".to_string()),
                ),
            };
            if probe_ok {
                let kept = if probe_tools.is_empty() {
                    existing.tools.clone()
                } else {
                    probe_tools.into_iter().take(30).collect()
                };
                (
                    true,
                    Some(probe_latency),
                    "connected".to_string(),
                    None,
                    kept,
                )
            } else {
                (
                    false,
                    Some(probe_latency),
                    "error".to_string(),
                    Some(redact_secrets(
                        probe_error
                            .as_deref()
                            .unwrap_or("MCP endpoint probe failed"),
                    )),
                    existing.tools.clone(),
                )
            }
        } else if existing.transport == "stdio" && existing.command.is_some() {
            let command = existing.command.clone().expect("checked");
            let probe = tokio::time::timeout(
                probes::STDIO_PROBE_LIMIT,
                probe_mcp_stdio_server(
                    &command,
                    secret.as_deref(),
                    existing.secret_env_var.as_deref(),
                    8_000,
                ),
            )
            .await;
            let (probe_ok, probe_latency, probe_tools, probe_error) = match probe {
                Ok(outcome) => (outcome.ok, outcome.latency_ms, outcome.tools, outcome.error),
                Err(_) => (
                    false,
                    probes::STDIO_PROBE_LIMIT.as_millis() as i64,
                    Vec::new(),
                    Some("The server did not start in 100 seconds".to_string()),
                ),
            };
            if probe_ok {
                let kept = if probe_tools.is_empty() {
                    existing.tools.clone()
                } else {
                    probe_tools.into_iter().take(30).collect()
                };
                (
                    true,
                    Some(probe_latency),
                    "connected".to_string(),
                    None,
                    kept,
                )
            } else {
                (
                    false,
                    Some(probe_latency),
                    "error".to_string(),
                    Some(redact_secrets(
                        probe_error.as_deref().unwrap_or("MCP stdio probe failed"),
                    )),
                    existing.tools.clone(),
                )
            }
        } else {
            (
                false,
                None,
                "error".to_string(),
                Some("No MCP endpoint URL or stdio command configured".to_string()),
                existing.tools.clone(),
            )
        };
    let updated = sqlx::query_as::<_, McpRow>(&format!(
        "UPDATE store_mcp_servers SET status = $3, last_error = $4, tools = $5, \
            last_tested_at = $6, updated_at = $6 \
         WHERE organization_id = $1 AND id = $2 RETURNING {MCP_COLUMNS}"
    ))
    .bind(org)
    .bind(&id)
    .bind(&status)
    .bind(&last_error)
    .bind(&tools)
    .bind(tested_at)
    .fetch_one(&state.db)
    .await;
    match updated {
        Ok(row) => Json(McpProbeResponse {
            ok,
            server: public_mcp(row),
            latency_ms,
        })
        .into_response(),
        Err(error) => ApiError::internal(error).into_response(),
    }
}

#[utoipa::path(
    delete,
    path = "/api/v1/store/mcp/{id}",
    tag = "store",
    params(("id" = String, Path, description = "MCP server identifier")),
    responses(
        (status = 200, description = "MCP server removed", body = crate::api::auth::OkResponse),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "MCP server not found", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn delete_mcp_server(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(raw_id): Path<String>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = require_docs_write(context.role) {
        return response;
    }
    let org = context.organization.id;
    if let Err(error) = ensure_store_seeded(&state, org).await {
        return ApiError::internal(error).into_response();
    }
    let id = param_id(&raw_id);
    let existing = match load_mcp_row(&state, org, &id).await {
        Ok(row) => row,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let Some(existing) = existing else {
        return node_error(StatusCode::NOT_FOUND, "MCP server not found");
    };
    match sqlx::query("DELETE FROM store_mcp_servers WHERE organization_id = $1 AND id = $2")
        .bind(org)
        .bind(&id)
        .execute(&state.db)
        .await
    {
        Ok(_) => {
            audit_store(
                &state,
                &context,
                "store:mcp_uninstall",
                "mcp_server",
                &id,
                "success",
                format!("Removed MCP server \"{}\"", existing.name),
            )
            .await;
            Json(crate::api::auth::OkResponse { ok: true }).into_response()
        }
        Err(error) => ApiError::internal(error).into_response(),
    }
}

// ---------------------------------------------------------------------------
// Plugins
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct PluginRecord {
    pub id: String,
    pub slug: String,
    pub name: String,
    pub publisher: String,
    pub version: String,
    pub description: String,
    pub category: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ecosystem: Option<String>,
    #[serde(rename = "builtIn", skip_serializing_if = "Option::is_none")]
    pub built_in: Option<bool>,
    #[serde(rename = "setupRequired", skip_serializing_if = "Option::is_none")]
    pub setup_required: Option<bool>,
    #[serde(rename = "companionMcpSlug", skip_serializing_if = "Option::is_none")]
    pub companion_mcp_slug: Option<String>,
    #[serde(rename = "secretEnvVar", skip_serializing_if = "Option::is_none")]
    pub secret_env_var: Option<String>,
    #[serde(rename = "setupHint", skip_serializing_if = "Option::is_none")]
    pub setup_hint: Option<String>,
    #[serde(rename = "docsUrl", skip_serializing_if = "Option::is_none")]
    pub docs_url: Option<String>,
    #[serde(rename = "endpointUrl", skip_serializing_if = "Option::is_none")]
    pub endpoint_url: Option<String>,
    pub configured: bool,
    #[serde(rename = "hasSecret")]
    pub has_secret: bool,
    pub capabilities: Vec<String>,
    /// Present when the plugin gives nothing to the agents: what is missing.
    #[serde(rename = "notConnected", skip_serializing_if = "Option::is_none")]
    pub not_connected: Option<String>,
    pub enabled: bool,
    pub source: String,
    #[serde(rename = "installedAt")]
    pub installed_at: DateTime<Utc>,
    #[serde(rename = "updatedAt")]
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, sqlx::FromRow)]
struct PluginRow {
    id: String,
    slug: String,
    name: String,
    publisher: String,
    version: String,
    description: String,
    category: String,
    ecosystem: Option<String>,
    built_in: Option<bool>,
    setup_required: Option<bool>,
    companion_mcp_slug: Option<String>,
    secret_env_var: Option<String>,
    setup_hint: Option<String>,
    docs_url: Option<String>,
    endpoint_url: Option<String>,
    capabilities: Vec<String>,
    enabled: bool,
    source: String,
    sealed_secret: Option<String>,
    installed_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

const PLUGIN_COLUMNS: &str = "id, slug, name, publisher, version, description, category, \
    ecosystem, built_in, setup_required, companion_mcp_slug, secret_env_var, setup_hint, \
    docs_url, endpoint_url, capabilities, enabled, source, sealed_secret, \
    installed_at, updated_at";

/// Node `getPluginSecret`: the vault value wins; a plugin secretEnvVar may
/// also be satisfied from the process environment.
fn plugin_secret(row: &PluginRow) -> Option<String> {
    if let Some(sealed) = row.sealed_secret.as_deref() {
        if let Some(plain) = secrets::unseal_secret(sealed, &format!("plugin:{}", row.id))
            .filter(|value| !value.is_empty())
        {
            return Some(plain);
        }
    }
    if let Some(var) = row.secret_env_var.as_deref() {
        if let Ok(value) = std::env::var(var) {
            let trimmed = value.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }
    None
}

fn plugin_has_secret(row: &PluginRow) -> bool {
    plugin_secret(row).is_some()
}

/// Node `toPublicPlugin` computed fields: `hasSecret` includes the env
/// fallback; `configured` follows `setupRequired`.
fn public_plugin(row: PluginRow) -> PluginRecord {
    let has_secret = plugin_has_secret(&row);
    let configured = if row.setup_required == Some(true) {
        has_secret || row.endpoint_url.is_some()
    } else {
        true
    };
    let companion = connected::companion(&row.slug, row.companion_mcp_slug.as_deref());
    let companion = companion.map(str::to_string);
    let missing = connected::what_is_missing(&row.slug, companion.as_deref(), &row.source);
    // The words saved when it was added grow old: one of the catalogue says what the catalogue says.
    let known = (!matches!(row.source.as_str(), "custom" | "open_vsx"))
        .then(|| {
            catalog::CURATED_PLUGIN_CATALOG
                .iter()
                .find(|item| item.slug == row.slug)
        })
        .flatten();
    let description = known.map_or(row.description, |item| item.description.to_string());
    PluginRecord {
        not_connected: missing,
        configured,
        has_secret,
        id: row.id,
        slug: row.slug,
        name: row.name,
        publisher: row.publisher,
        version: row.version,
        description,
        category: row.category,
        ecosystem: row.ecosystem,
        built_in: row.built_in,
        setup_required: row.setup_required,
        companion_mcp_slug: companion,
        secret_env_var: row.secret_env_var,
        setup_hint: row.setup_hint,
        docs_url: row.docs_url,
        endpoint_url: row.endpoint_url,
        capabilities: row.capabilities,
        enabled: row.enabled,
        source: row.source,
        installed_at: row.installed_at,
        updated_at: row.updated_at,
    }
}

async fn load_plugin_rows(
    state: &AppState,
    organization_id: Uuid,
) -> anyhow::Result<Vec<PluginRow>> {
    sqlx::query_as::<_, PluginRow>(&format!(
        "SELECT {PLUGIN_COLUMNS} FROM store_plugins \
         WHERE organization_id = $1 ORDER BY seq DESC"
    ))
    .bind(organization_id)
    .fetch_all(&state.db)
    .await
    .map_err(anyhow::Error::from)
}

/// The plugins an agent can be given today: switched on, and connected when they need it.
pub async fn ready_plugins(
    state: &AppState,
    organization_id: Uuid,
) -> anyhow::Result<Vec<PluginRecord>> {
    let rows = load_plugin_rows(state, organization_id).await?;
    let ready = |plugin: &PluginRecord| plugin.enabled && plugin.not_connected.is_none();
    Ok(rows.into_iter().map(public_plugin).filter(ready).collect())
}

async fn load_plugin_row(
    state: &AppState,
    organization_id: Uuid,
    id: &str,
) -> anyhow::Result<Option<PluginRow>> {
    sqlx::query_as::<_, PluginRow>(&format!(
        "SELECT {PLUGIN_COLUMNS} FROM store_plugins \
         WHERE organization_id = $1 AND id = $2"
    ))
    .bind(organization_id)
    .bind(id)
    .fetch_optional(&state.db)
    .await
    .map_err(anyhow::Error::from)
}

async fn load_plugin_by_slug(
    state: &AppState,
    organization_id: Uuid,
    slug: &str,
) -> anyhow::Result<Option<PluginRow>> {
    sqlx::query_as::<_, PluginRow>(&format!(
        "SELECT {PLUGIN_COLUMNS} FROM store_plugins \
         WHERE organization_id = $1 AND slug = $2"
    ))
    .bind(organization_id)
    .bind(slug)
    .fetch_optional(&state.db)
    .await
    .map_err(anyhow::Error::from)
}

#[derive(Debug, Serialize, ToSchema)]
pub struct PluginListResponse {
    pub plugins: Vec<PluginRecord>,
    #[serde(rename = "curatedCatalog")]
    pub curated_catalog: &'static [CuratedPluginCatalogItem],
}

#[utoipa::path(
    get,
    path = "/api/v1/store/plugins",
    tag = "store",
    responses(
        (status = 200, description = "Installed plugins and the curated catalog", body = PluginListResponse),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn list_plugins(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(error) = ensure_store_seeded(&state, context.organization.id).await {
        return ApiError::internal(error).into_response();
    }
    match load_plugin_rows(&state, context.organization.id).await {
        Ok(rows) => Json(PluginListResponse {
            plugins: rows.into_iter().map(public_plugin).collect(),
            curated_catalog: CURATED_PLUGIN_CATALOG,
        })
        .into_response(),
        Err(error) => ApiError::internal(error).into_response(),
    }
}

const VALID_PLUGIN_CATEGORIES: [&str; 13] = [
    "language",
    "lint",
    "testing",
    "git",
    "security",
    "database",
    "api",
    "devops",
    "orchestration",
    "cloud",
    "design",
    "ai",
    "docs",
];

#[derive(Debug, Serialize, ToSchema)]
pub struct PluginInstallResponse {
    pub plugin: PluginRecord,
    #[serde(rename = "alreadyInstalled", skip_serializing_if = "Option::is_none")]
    pub already_installed: Option<bool>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct PluginResponse {
    pub plugin: PluginRecord,
}

#[utoipa::path(
    post,
    path = "/api/v1/store/plugins",
    tag = "store",
    request_body(content = serde_json::Value, description = "Fields: `curatedSlug`, `name`, `slug`, `publisher`, `version`, `description`, `category`, `capabilities`, `source`, `docsUrl`."),
    responses(
        (status = 201, description = "Plugin installed", body = PluginInstallResponse),
        (status = 200, description = "Plugin already installed", body = PluginInstallResponse),
        (status = 400, description = "Validation error", body = crate::api::auth::NodeErrorBody),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions", body = crate::api::auth::NodeErrorBody),
        (status = 409, description = "Nothing is behind the plugin yet", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn create_plugin(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = require_docs_write(context.role) {
        return response;
    }
    let curated_slug = str_port(body.get("curatedSlug"), 80);
    let curated = CURATED_PLUGIN_CATALOG
        .iter()
        .find(|item| item.slug == curated_slug);
    let name_input = str_port(body.get("name"), 120);
    let name = if !name_input.is_empty() {
        name_input
    } else {
        curated
            .map(|item| item.name.to_string())
            .unwrap_or_default()
    };
    let slug_input = str_port(body.get("slug"), 80);
    let slug_source = if !slug_input.is_empty() {
        slug_input
    } else {
        curated
            .map(|item| item.slug.to_string())
            .unwrap_or_else(|| name.clone())
    };
    let slug = slugify(&slug_source);
    let publisher_input = str_port(body.get("publisher"), 80);
    let publisher = if !publisher_input.is_empty() {
        publisher_input
    } else {
        curated
            .map(|item| item.publisher.to_string())
            .unwrap_or_else(|| "community".to_string())
    };
    let version_input = str_port(body.get("version"), 32);
    let version = if !version_input.is_empty() {
        version_input
    } else {
        curated
            .map(|item| item.version.to_string())
            .unwrap_or_else(|| "1.0.0".to_string())
    };
    let description_input = str_port(body.get("description"), 600);
    let description = if !description_input.is_empty() {
        description_input
    } else {
        curated
            .map(|item| item.description.to_string())
            .unwrap_or_else(|| "Developer IDE extension plugin".to_string())
    };
    let category_input = str_port(body.get("category"), 32);
    let category_raw = if !category_input.is_empty() {
        category_input
    } else {
        curated
            .map(|item| item.category.to_string())
            .unwrap_or_else(|| "language".to_string())
    };
    let category = if VALID_PLUGIN_CATEGORIES.contains(&category_raw.as_str()) {
        category_raw
    } else {
        "language".to_string()
    };
    let caps_input = str_arr(body.get("capabilities"), 20, 64);
    let final_caps = if !caps_input.is_empty() {
        caps_input
    } else {
        curated
            .map(|item| {
                item.capabilities
                    .iter()
                    .map(|cap| cap.to_string())
                    .collect::<Vec<String>>()
            })
            .unwrap_or_else(|| vec!["workspace_assist".to_string()])
    };

    let org = context.organization.id;
    if let Err(error) = ensure_store_seeded(&state, org).await {
        return ApiError::internal(error).into_response();
    }
    if name.chars().count() < 2 || slug.is_empty() {
        return node_error(StatusCode::BAD_REQUEST, "Plugin name is required");
    }
    let existing = match load_plugin_by_slug(&state, org, &slug).await {
        Ok(existing) => existing,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    if let Some(existing) = existing {
        let updated = sqlx::query_as::<_, PluginRow>(&format!(
            "UPDATE store_plugins SET enabled = true, version = $3, updated_at = now() \
             WHERE organization_id = $1 AND id = $2 RETURNING {PLUGIN_COLUMNS}"
        ))
        .bind(org)
        .bind(&existing.id)
        .bind(&version)
        .fetch_one(&state.db)
        .await;
        return match updated {
            Ok(row) => Json(PluginInstallResponse {
                plugin: public_plugin(row),
                already_installed: Some(true),
            })
            .into_response(),
            Err(error) => ApiError::internal(error).into_response(),
        };
    }

    let raw_source = str_port(body.get("source"), 32);
    // A card without anything behind it is not a feature. One that the owner writes by hand is theirs.
    let missing = match (raw_source.as_str(), curated) {
        ("open_vsx", _) => Some(connected::OPEN_VSX.to_string()),
        (_, Some(item)) => connected::missing_in(item),
        _ => None,
    };
    if let Some(reason) = missing {
        let refusal = format!("{name} is not connected yet. {reason}");
        return node_error(StatusCode::CONFLICT, &refusal);
    }
    if let Some(pack) = skill_packs::pack_of(&slug) {
        if let Err(error) = skill_packs::install(&state, org, pack).await {
            return error.into_response();
        }
    }
    let source: &str = match raw_source.as_str() {
        _ if crate::plugins::is_own(&slug) => "curated",
        "open_vsx" | "antigravity" | "anthropic" | "openai" | "google" | "mcp_market" => {
            match raw_source.as_str() {
                "open_vsx" => "open_vsx",
                "anthropic" => "anthropic",
                "openai" => "openai",
                "google" => "google",
                "mcp_market" => "mcp_market",
                _ => "antigravity",
            }
        }
        _ => match curated {
            Some(item) => match item.ecosystem {
                Some("anthropic") => "anthropic",
                Some("openai") => "openai",
                Some("google_cloud") => "google",
                Some("mcp_market") => "mcp_market",
                _ => "antigravity",
            },
            None => "custom",
        },
    };
    let docs_url = {
        let input = str_port(body.get("docsUrl"), 320);
        if !input.is_empty() {
            Some(input)
        } else {
            curated.and_then(|item| item.docs_url).map(str::to_string)
        }
    };
    let id = new_prefixed_id("plg");
    let installed_at = Utc::now();
    let inserted = sqlx::query_as::<_, PluginRow>(&format!(
        "INSERT INTO store_plugins \
            (organization_id, id, slug, name, publisher, version, description, category, \
             ecosystem, built_in, setup_required, companion_mcp_slug, secret_env_var, \
             setup_hint, docs_url, capabilities, enabled, source, installed_at, updated_at) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, true, $17, $18, $18) \
         RETURNING {PLUGIN_COLUMNS}"
    ))
    .bind(org)
    .bind(&id)
    .bind(&slug)
    .bind(&name)
    .bind(&publisher)
    .bind(&version)
    .bind(&description)
    .bind(&category)
    .bind(curated.and_then(|item| item.ecosystem))
    .bind(curated.and_then(|item| item.built_in))
    .bind(curated.and_then(|item| item.setup_required))
    .bind(curated.and_then(|item| item.companion_mcp_slug))
    .bind(curated.and_then(|item| item.secret_env_var))
    .bind(curated.and_then(|item| item.setup_hint))
    .bind(&docs_url)
    .bind(&final_caps)
    .bind(source)
    .bind(installed_at)
    .fetch_one(&state.db)
    .await;
    let row = match inserted {
        Ok(row) => row,
        Err(error) => return ApiError::internal(error).into_response(),
    };

    // Auto-install the companion MCP server declared by the catalog entry.
    if let Some(companion_slug) = row.companion_mcp_slug.clone() {
        if let Some(def) = CURATED_MCP_CATALOG
            .iter()
            .find(|item| item.slug == companion_slug)
        {
            let present = match load_mcp_by_slug(&state, org, def.slug).await {
                Ok(found) => found.is_some(),
                Err(error) => return ApiError::internal(error).into_response(),
            };
            if !present {
                let companion_id = new_prefixed_id("mcp");
                let companion_tools: Vec<String> =
                    def.tools.iter().map(|tool| tool.to_string()).collect();
                if let Err(error) = sqlx::query(
                    "INSERT INTO store_mcp_servers \
                        (organization_id, id, slug, name, description, transport, endpoint_url, \
                         command, category, tools, enabled, status, source, secret_env_var, \
                         mcp_app_spec, installed_at, updated_at) \
                     VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, true, 'installed', 'curated', $11, $12, $13, $13)",
                )
                .bind(org)
                .bind(&companion_id)
                .bind(def.slug)
                .bind(def.name)
                .bind(def.description)
                .bind(def.transport)
                .bind(def.default_endpoint_url)
                .bind(def.default_command)
                .bind(def.category)
                .bind(&companion_tools)
                .bind(def.secret_env_var)
                .bind(def.mcp_app_spec)
                .bind(installed_at)
                .execute(&state.db)
                .await
                {
                    return ApiError::internal(error).into_response();
                }
            }
        }
    }

    let record = public_plugin(row);
    audit_store(
        &state,
        &context,
        "store:plugin_install",
        "plugin",
        &record.id,
        "success",
        format!(
            "Installed IDE plugin \"{}\" ({}@{})",
            record.name, record.publisher, record.version
        ),
    )
    .await;
    (
        StatusCode::CREATED,
        Json(PluginInstallResponse {
            plugin: record,
            already_installed: None,
        }),
    )
        .into_response()
}

#[utoipa::path(
    patch,
    path = "/api/v1/store/plugins/{id}",
    tag = "store",
    params(("id" = String, Path, description = "Plugin identifier")),
    request_body(content = serde_json::Value, description = "Fields: `enabled`, `endpointUrl`."),
    responses(
        (status = 200, description = "Plugin updated", body = PluginResponse),
        (status = 400, description = "Validation error", body = crate::api::auth::NodeErrorBody),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "Plugin not found", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn patch_plugin(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(raw_id): Path<String>,
    Json(body): Json<Value>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = require_docs_write(context.role) {
        return response;
    }
    let org = context.organization.id;
    if let Err(error) = ensure_store_seeded(&state, org).await {
        return ApiError::internal(error).into_response();
    }
    let id = param_id(&raw_id);
    let existing = match load_plugin_row(&state, org, &id).await {
        Ok(row) => row,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let Some(existing) = existing else {
        return node_error(StatusCode::NOT_FOUND, "Plugin not found");
    };
    let enabled = body
        .get("enabled")
        .and_then(Value::as_bool)
        .unwrap_or(existing.enabled);
    let endpoint_is_string = matches!(body.get("endpointUrl"), Some(Value::String(_)));
    let next_endpoint = if endpoint_is_string {
        let candidate = str_port(body.get("endpointUrl"), 320);
        if candidate.is_empty() {
            None
        } else {
            if let Err(response) = validate_url(&candidate, "Invalid plugin endpoint URL") {
                return response;
            }
            Some(candidate)
        }
    } else {
        existing.endpoint_url.clone()
    };
    let updated = sqlx::query_as::<_, PluginRow>(&format!(
        "UPDATE store_plugins SET enabled = $3, endpoint_url = $4, updated_at = now() \
         WHERE organization_id = $1 AND id = $2 RETURNING {PLUGIN_COLUMNS}"
    ))
    .bind(org)
    .bind(&id)
    .bind(enabled)
    .bind(&next_endpoint)
    .fetch_one(&state.db)
    .await;
    let row = match updated {
        Ok(row) => row,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    // Endpoint mirror: an HTTP companion follows the plugin endpoint.
    if endpoint_is_string {
        if let Some(companion_slug) = row.companion_mcp_slug.clone() {
            if let Ok(Some(companion)) = load_mcp_by_slug(&state, org, &companion_slug).await {
                if companion.transport == "http" {
                    if let Err(error) = sqlx::query(
                        "UPDATE store_mcp_servers SET endpoint_url = $3, updated_at = now() \
                         WHERE organization_id = $1 AND id = $2",
                    )
                    .bind(org)
                    .bind(&companion.id)
                    .bind(&next_endpoint)
                    .execute(&state.db)
                    .await
                    {
                        return ApiError::internal(error).into_response();
                    }
                }
            }
        }
    }
    let record = public_plugin(row);
    audit_store(
        &state,
        &context,
        "store:plugin_update",
        "plugin",
        &record.id,
        "success",
        format!(
            "Updated IDE plugin \"{}\" (enabled={})",
            record.name, record.enabled
        ),
    )
    .await;
    Json(PluginResponse { plugin: record }).into_response()
}

#[derive(Debug, Serialize, ToSchema)]
pub struct PluginSecretResponse {
    pub ok: bool,
    pub plugin: PluginRecord,
}

/// Node `setPluginSecret` companion mirror: the same plaintext is sealed
/// under the companion MCP server's AAD (or cleared with it).
async fn mirror_plugin_secret_to_companion(
    state: &AppState,
    org: Uuid,
    plugin: &PluginRow,
    secret: Option<&str>,
) -> anyhow::Result<()> {
    let Some(slug) = plugin.companion_mcp_slug.clone() else {
        return Ok(());
    };
    let Some(companion) = load_mcp_by_slug(state, org, &slug).await? else {
        return Ok(());
    };
    let sealed =
        secret.map(|value| secrets::seal_secret(value, &format!("mcp_server:{}", companion.id)));
    sqlx::query(
        "UPDATE store_mcp_servers SET sealed_secret = $3, updated_at = now() \
         WHERE organization_id = $1 AND id = $2",
    )
    .bind(org)
    .bind(&companion.id)
    .bind(sealed)
    .execute(&state.db)
    .await?;
    Ok(())
}

#[utoipa::path(
    put,
    path = "/api/v1/store/plugins/{id}/secret",
    tag = "store",
    params(("id" = String, Path, description = "Plugin identifier")),
    request_body(content = serde_json::Value, description = "Fields: `secretEnvVar`, `secret`."),
    responses(
        (status = 200, description = "Secret stored", body = PluginSecretResponse),
        (status = 400, description = "Validation error", body = crate::api::auth::NodeErrorBody),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "Plugin not found", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn put_plugin_secret(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(raw_id): Path<String>,
    Json(body): Json<Value>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = require_docs_write(context.role) {
        return response;
    }
    let org = context.organization.id;
    if let Err(error) = ensure_store_seeded(&state, org).await {
        return ApiError::internal(error).into_response();
    }
    let id = param_id(&raw_id);
    let existing = match load_plugin_row(&state, org, &id).await {
        Ok(row) => row,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let Some(existing) = existing else {
        return node_error(StatusCode::NOT_FOUND, "Plugin not found");
    };
    let secret = secret_from_body(&body);
    let env_var_raw = str_port(body.get("secretEnvVar"), 64);
    if let Err(response) = check_secret_input(
        &secret,
        &env_var_raw,
        "secretEnvVar must be an uppercase environment variable name.",
    ) {
        return response;
    }
    let sealed = secrets::seal_secret(&secret, &format!("plugin:{id}"));
    let next_env_var = if env_var_raw.is_empty() {
        existing.secret_env_var.clone()
    } else {
        Some(env_var_raw)
    };
    let updated = sqlx::query_as::<_, PluginRow>(&format!(
        "UPDATE store_plugins SET sealed_secret = $3, secret_env_var = $4, \
            updated_at = now() \
         WHERE organization_id = $1 AND id = $2 RETURNING {PLUGIN_COLUMNS}"
    ))
    .bind(org)
    .bind(&id)
    .bind(&sealed)
    .bind(&next_env_var)
    .fetch_one(&state.db)
    .await;
    let row = match updated {
        Ok(row) => row,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    if let Err(error) = mirror_plugin_secret_to_companion(&state, org, &row, Some(&secret)).await {
        return ApiError::internal(error).into_response();
    }
    let record = public_plugin(row);
    audit_store(
        &state,
        &context,
        "store:plugin_secret_set",
        "plugin",
        &record.id,
        "success",
        format!(
            "Stored encrypted AES-256-GCM credential for plugin \"{}\"",
            record.name
        ),
    )
    .await;
    Json(PluginSecretResponse {
        ok: true,
        plugin: record,
    })
    .into_response()
}

#[utoipa::path(
    delete,
    path = "/api/v1/store/plugins/{id}/secret",
    tag = "store",
    params(("id" = String, Path, description = "Plugin identifier")),
    responses(
        (status = 200, description = "Secret cleared", body = PluginSecretResponse),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "Plugin not found", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn delete_plugin_secret(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(raw_id): Path<String>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = require_docs_write(context.role) {
        return response;
    }
    let org = context.organization.id;
    if let Err(error) = ensure_store_seeded(&state, org).await {
        return ApiError::internal(error).into_response();
    }
    let id = param_id(&raw_id);
    let existing = match load_plugin_row(&state, org, &id).await {
        Ok(row) => row,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let Some(_existing) = existing else {
        return node_error(StatusCode::NOT_FOUND, "Plugin not found");
    };
    let updated = sqlx::query_as::<_, PluginRow>(&format!(
        "UPDATE store_plugins SET sealed_secret = NULL, updated_at = now() \
         WHERE organization_id = $1 AND id = $2 RETURNING {PLUGIN_COLUMNS}"
    ))
    .bind(org)
    .bind(&id)
    .fetch_one(&state.db)
    .await;
    let row = match updated {
        Ok(row) => row,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    if let Err(error) = mirror_plugin_secret_to_companion(&state, org, &row, None).await {
        return ApiError::internal(error).into_response();
    }
    let record = public_plugin(row);
    audit_store(
        &state,
        &context,
        "store:plugin_secret_clear",
        "plugin",
        &record.id,
        "success",
        format!(
            "Cleared encrypted credential for plugin \"{}\"",
            record.name
        ),
    )
    .await;
    Json(PluginSecretResponse {
        ok: true,
        plugin: record,
    })
    .into_response()
}

#[utoipa::path(
    delete,
    path = "/api/v1/store/plugins/{id}",
    tag = "store",
    params(("id" = String, Path, description = "Plugin identifier")),
    responses(
        (status = 200, description = "Plugin removed", body = crate::api::auth::OkResponse),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "Plugin not found", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn delete_plugin(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(raw_id): Path<String>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = require_docs_write(context.role) {
        return response;
    }
    let org = context.organization.id;
    if let Err(error) = ensure_store_seeded(&state, org).await {
        return ApiError::internal(error).into_response();
    }
    let id = param_id(&raw_id);
    let existing = match load_plugin_row(&state, org, &id).await {
        Ok(row) => row,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let Some(existing) = existing else {
        return node_error(StatusCode::NOT_FOUND, "Plugin not found");
    };
    match sqlx::query("DELETE FROM store_plugins WHERE organization_id = $1 AND id = $2")
        .bind(org)
        .bind(&id)
        .execute(&state.db)
        .await
    {
        Ok(_) => {
            audit_store(
                &state,
                &context,
                "store:plugin_uninstall",
                "plugin",
                &id,
                "success",
                format!("Removed IDE plugin \"{}\"", existing.name),
            )
            .await;
            Json(crate::api::auth::OkResponse { ok: true }).into_response()
        }
        Err(error) => ApiError::internal(error).into_response(),
    }
}

// ---------------------------------------------------------------------------
// JSON hooks (CRUD only; the firing engine is a later slice)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct HookRecord {
    pub id: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub event: String,
    pub matcher: String,
    #[serde(rename = "actionType")]
    pub action_type: String,
    #[serde(rename = "targetUrl", skip_serializing_if = "Option::is_none")]
    pub target_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    pub enabled: bool,
    #[serde(rename = "lastTriggeredAt", skip_serializing_if = "Option::is_none")]
    pub last_triggered_at: Option<DateTime<Utc>>,
    #[serde(rename = "triggerCount")]
    pub trigger_count: i64,
    #[serde(rename = "createdAt")]
    pub created_at: DateTime<Utc>,
    #[serde(rename = "updatedAt")]
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, sqlx::FromRow)]
struct HookRow {
    id: String,
    name: String,
    description: Option<String>,
    event: String,
    matcher: String,
    action_type: String,
    target_url: Option<String>,
    note: Option<String>,
    enabled: bool,
    last_triggered_at: Option<DateTime<Utc>>,
    trigger_count: i64,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

const HOOK_COLUMNS: &str = "id, name, description, event, matcher, action_type, target_url, \
    note, enabled, last_triggered_at, trigger_count, created_at, updated_at";

impl From<HookRow> for HookRecord {
    fn from(row: HookRow) -> Self {
        HookRecord {
            id: row.id,
            name: row.name,
            description: row.description,
            event: row.event,
            matcher: row.matcher,
            action_type: row.action_type,
            target_url: row.target_url,
            note: row.note,
            enabled: row.enabled,
            last_triggered_at: row.last_triggered_at,
            trigger_count: row.trigger_count,
            created_at: row.created_at,
            updated_at: row.updated_at,
        }
    }
}

async fn load_hook_rows(state: &AppState, organization_id: Uuid) -> anyhow::Result<Vec<HookRow>> {
    sqlx::query_as::<_, HookRow>(&format!(
        "SELECT {HOOK_COLUMNS} FROM store_hooks \
         WHERE organization_id = $1 ORDER BY seq DESC"
    ))
    .bind(organization_id)
    .fetch_all(&state.db)
    .await
    .map_err(anyhow::Error::from)
}

async fn load_hook_row(
    state: &AppState,
    organization_id: Uuid,
    id: &str,
) -> anyhow::Result<Option<HookRow>> {
    sqlx::query_as::<_, HookRow>(&format!(
        "SELECT {HOOK_COLUMNS} FROM store_hooks \
         WHERE organization_id = $1 AND id = $2"
    ))
    .bind(organization_id)
    .bind(id)
    .fetch_optional(&state.db)
    .await
    .map_err(anyhow::Error::from)
}

/// Node hook event coercion: unknown values become `post_tool_use`.
fn coerce_hook_event(raw: &str) -> &'static str {
    match raw {
        "pre_tool_use" => "pre_tool_use",
        "on_swarm_complete" => "on_swarm_complete",
        "on_browser_verify" => "on_browser_verify",
        _ => "post_tool_use",
    }
}

/// Node hook action coercion: unknown values become `append_audit`.
fn coerce_hook_action(raw: &str) -> &'static str {
    match raw {
        "webhook_post" => "webhook_post",
        "inject_note" => "inject_note",
        _ => "append_audit",
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct HookListResponse {
    pub hooks: Vec<HookRecord>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct HookResponse {
    pub hook: HookRecord,
}

#[utoipa::path(
    get,
    path = "/api/v1/store/hooks",
    tag = "store",
    responses(
        (status = 200, description = "JSON hooks", body = HookListResponse),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn list_hooks(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(error) = ensure_store_seeded(&state, context.organization.id).await {
        return ApiError::internal(error).into_response();
    }
    match load_hook_rows(&state, context.organization.id).await {
        Ok(rows) => Json(HookListResponse {
            hooks: rows.into_iter().map(HookRecord::from).collect(),
        })
        .into_response(),
        Err(error) => ApiError::internal(error).into_response(),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/store/hooks",
    tag = "store",
    request_body(content = serde_json::Value, description = "Fields: `name`, `description`, `event`, `matcher`, `actionType`, `targetUrl`, `note`, `enabled`."),
    responses(
        (status = 201, description = "Hook created", body = HookResponse),
        (status = 400, description = "Validation error", body = crate::api::auth::NodeErrorBody),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn create_hook(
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
    let org = context.organization.id;
    if let Err(error) = ensure_store_seeded(&state, org).await {
        return ApiError::internal(error).into_response();
    }
    let name = str_port(body.get("name"), 120);
    let description = opt_nonempty(str_port(body.get("description"), 400));
    let event = coerce_hook_event(&str_port(body.get("event"), 40)).to_string();
    let matcher_input = str_port(body.get("matcher"), 160);
    let matcher = if matcher_input.is_empty() {
        "*".to_string()
    } else {
        matcher_input
    };
    let action_type = coerce_hook_action(&str_port(body.get("actionType"), 32)).to_string();
    let target_url_input = opt_nonempty(str_port(body.get("targetUrl"), 320));
    let note = opt_nonempty(str_port(body.get("note"), 400));

    if name.chars().count() < 2 {
        return node_error(
            StatusCode::BAD_REQUEST,
            "Hook name is required (at least 2 characters).",
        );
    }
    if action_type == "webhook_post" {
        let Some(target) = &target_url_input else {
            return node_error(
                StatusCode::BAD_REQUEST,
                "Webhook targetUrl is required for webhook_post hooks.",
            );
        };
        if let Err(response) = validate_url(target, "Invalid webhook URL") {
            return response;
        }
    }
    let enabled = body.get("enabled") != Some(&Value::Bool(false));
    let target_url = if action_type == "webhook_post" {
        target_url_input
    } else {
        None
    };
    let id = new_prefixed_id("hook");
    let inserted = sqlx::query_as::<_, HookRow>(&format!(
        "INSERT INTO store_hooks \
            (organization_id, id, name, description, event, matcher, action_type, \
             target_url, note, enabled, trigger_count) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, 0) \
         RETURNING {HOOK_COLUMNS}"
    ))
    .bind(org)
    .bind(&id)
    .bind(&name)
    .bind(description)
    .bind(&event)
    .bind(&matcher)
    .bind(&action_type)
    .bind(&target_url)
    .bind(&note)
    .bind(enabled)
    .fetch_one(&state.db)
    .await;
    match inserted {
        Ok(row) => {
            let record: HookRecord = row.into();
            audit_store(
                &state,
                &context,
                "store:hook_create",
                "json_hook",
                &record.id,
                "success",
                format!(
                    "Created JSON hook \"{}\" ({} -> {})",
                    record.name, record.event, record.action_type
                ),
            )
            .await;
            (StatusCode::CREATED, Json(HookResponse { hook: record })).into_response()
        }
        Err(error) => ApiError::internal(error).into_response(),
    }
}

#[utoipa::path(
    patch,
    path = "/api/v1/store/hooks/{id}",
    tag = "store",
    params(("id" = String, Path, description = "Hook identifier")),
    request_body(content = serde_json::Value, description = "Fields: `enabled`, `matcher`, `note`, `targetUrl`."),
    responses(
        (status = 200, description = "Hook updated", body = HookResponse),
        (status = 400, description = "Validation error", body = crate::api::auth::NodeErrorBody),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "JSON hook not found", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn patch_hook(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(raw_id): Path<String>,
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
    if let Err(error) = ensure_store_seeded(&state, org).await {
        return ApiError::internal(error).into_response();
    }
    let id = param_id(&raw_id);
    let existing = match load_hook_row(&state, org, &id).await {
        Ok(row) => row,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let Some(existing) = existing else {
        return node_error(StatusCode::NOT_FOUND, "JSON hook not found");
    };
    let enabled = body
        .get("enabled")
        .and_then(Value::as_bool)
        .unwrap_or(existing.enabled);
    let matcher = match body.get("matcher") {
        Some(Value::String(_)) if !str_port(body.get("matcher"), 160).is_empty() => {
            str_port(body.get("matcher"), 160)
        }
        _ => existing.matcher.clone(),
    };
    let note = match body.get("note") {
        Some(Value::String(_)) => opt_nonempty(str_port(body.get("note"), 400)),
        _ => existing.note.clone(),
    };
    let target_url = match body.get("targetUrl") {
        Some(Value::String(_)) => {
            let candidate = str_port(body.get("targetUrl"), 320);
            if candidate.is_empty() {
                None
            } else {
                if let Err(response) = validate_url(&candidate, "Invalid webhook URL") {
                    return response;
                }
                Some(candidate)
            }
        }
        _ => existing.target_url.clone(),
    };
    let updated = sqlx::query_as::<_, HookRow>(&format!(
        "UPDATE store_hooks SET enabled = $3, matcher = $4, note = $5, target_url = $6, \
            updated_at = now() \
         WHERE organization_id = $1 AND id = $2 RETURNING {HOOK_COLUMNS}"
    ))
    .bind(org)
    .bind(&id)
    .bind(enabled)
    .bind(&matcher)
    .bind(&note)
    .bind(&target_url)
    .fetch_one(&state.db)
    .await;
    match updated {
        Ok(row) => {
            let record: HookRecord = row.into();
            audit_store(
                &state,
                &context,
                "store:hook_update",
                "json_hook",
                &record.id,
                "success",
                format!(
                    "Updated JSON hook \"{}\" (enabled={})",
                    record.name, record.enabled
                ),
            )
            .await;
            Json(HookResponse { hook: record }).into_response()
        }
        Err(error) => ApiError::internal(error).into_response(),
    }
}

#[utoipa::path(
    delete,
    path = "/api/v1/store/hooks/{id}",
    tag = "store",
    params(("id" = String, Path, description = "Hook identifier")),
    responses(
        (status = 200, description = "Hook removed", body = crate::api::auth::OkResponse),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "JSON hook not found", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn delete_hook(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(raw_id): Path<String>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = require_governance(context.role) {
        return response;
    }
    let org = context.organization.id;
    if let Err(error) = ensure_store_seeded(&state, org).await {
        return ApiError::internal(error).into_response();
    }
    let id = param_id(&raw_id);
    let existing = match load_hook_row(&state, org, &id).await {
        Ok(row) => row,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let Some(existing) = existing else {
        return node_error(StatusCode::NOT_FOUND, "JSON hook not found");
    };
    match sqlx::query("DELETE FROM store_hooks WHERE organization_id = $1 AND id = $2")
        .bind(org)
        .bind(&id)
        .execute(&state.db)
        .await
    {
        Ok(_) => {
            audit_store(
                &state,
                &context,
                "store:hook_delete",
                "json_hook",
                &id,
                "success",
                format!("Deleted JSON hook \"{}\"", existing.name),
            )
            .await;
            Json(crate::api::auth::OkResponse { ok: true }).into_response()
        }
        Err(error) => ApiError::internal(error).into_response(),
    }
}

// ---------------------------------------------------------------------------
// Seeds (first use of an empty table, per organization)
// ---------------------------------------------------------------------------

struct McpSeed {
    id: &'static str,
    slug: &'static str,
    name: &'static str,
    description: &'static str,
    transport: &'static str,
    endpoint_url: Option<&'static str>,
    command: Option<&'static str>,
    category: &'static str,
    tools: &'static [&'static str],
    status: &'static str,
    mcp_app_spec: Option<&'static str>,
}

/// The four MCP seeds from Node's `createEmptyState`, verbatim.
fn mcp_seeds() -> Vec<McpSeed> {
    vec![
        McpSeed {
            id: "mcp-chrome-devtools-mcp",
            slug: "chrome-devtools-mcp",
            name: "Chrome DevTools MCP",
            description: "Official Chrome DevTools MCP server driving local Chrome (v144+) for /browser DOM inspection, console/network traces, and screenshots.",
            transport: "stdio",
            endpoint_url: None,
            command: Some("npx -y chrome-devtools-mcp@latest"),
            category: "browser",
            tools: &["navigate_page", "take_snapshot", "take_screenshot", "list_console_messages", "list_network_requests"],
            status: "installed",
            mcp_app_spec: Some("SEP-1865"),
        },
        McpSeed {
            id: "mcp-filesystem-workspace",
            slug: "filesystem-workspace",
            name: "Workspace Filesystem MCP",
            description: "Sandboxed file tree traversal, multi-file AST grep, and atomic patch application inside attached repositories.",
            transport: "stdio",
            endpoint_url: None,
            command: Some("npx -y @modelcontextprotocol/server-filesystem ."),
            category: "code",
            tools: &["read_file", "write_file", "search_files", "directory_tree"],
            status: "connected",
            mcp_app_spec: None,
        },
        McpSeed {
            id: "mcp-memory-knowledge-graph",
            slug: "memory-knowledge-graph",
            name: "Persistent Memory Graph",
            description: "Entity-relation memory store for cross-session architectural invariants, team conventions, and lessons.",
            transport: "stdio",
            endpoint_url: None,
            command: Some("npx -y @modelcontextprotocol/server-memory"),
            category: "memory",
            tools: &["create_entities", "create_relations", "search_nodes", "open_nodes"],
            status: "connected",
            mcp_app_spec: None,
        },
        McpSeed {
            id: "mcp-context7-docs-mcp",
            slug: "context7-docs-mcp",
            name: "Context7 Library Docs MCP",
            description: "Up-to-date framework and SDK reference docs injected directly into agent prompts.",
            transport: "http",
            endpoint_url: Some("https://mcp.context7.com/mcp"),
            command: None,
            category: "docs",
            tools: &["resolve-library-id", "query-docs"],
            status: "installed",
            mcp_app_spec: None,
        },
    ]
}

async fn seed_mcp_if_empty(state: &AppState, organization_id: Uuid) -> anyhow::Result<()> {
    let count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM store_mcp_servers WHERE organization_id = $1")
            .bind(organization_id)
            .fetch_one(&state.db)
            .await?;
    if count > 0 {
        return Ok(());
    }
    let mut tx = state.db.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtext($1))")
        .bind(format!("store-mcp:{organization_id}"))
        .execute(&mut *tx)
        .await?;
    let ts = Utc::now();
    // Reverse insertion: seq DESC then reproduces Node's array order.
    for seed in mcp_seeds().into_iter().rev() {
        let tools: Vec<String> = seed.tools.iter().map(|tool| tool.to_string()).collect();
        sqlx::query(
            "INSERT INTO store_mcp_servers \
                (organization_id, id, slug, name, description, transport, endpoint_url, \
                 command, category, tools, enabled, status, source, mcp_app_spec, \
                 installed_at, updated_at) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, true, $11, 'curated', $12, $13, $13) \
             ON CONFLICT DO NOTHING",
        )
        .bind(organization_id)
        .bind(seed.id)
        .bind(seed.slug)
        .bind(seed.name)
        .bind(seed.description)
        .bind(seed.transport)
        .bind(seed.endpoint_url)
        .bind(seed.command)
        .bind(seed.category)
        .bind(&tools)
        .bind(seed.status)
        .bind(seed.mcp_app_spec)
        .bind(ts)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(())
}

/// Display order for plugin seeds: the Antigravity defaults in Node's list
/// order, followed by the five workspace gate plugins.
fn plugin_seed_items() -> Vec<&'static CuratedPluginCatalogItem> {
    let mut items: Vec<&CuratedPluginCatalogItem> = Vec::new();
    for slug in ANTIGRAVITY_DEFAULT_INSTALLED_SLUGS
        .iter()
        .chain(WORKSPACE_GATE_PLUGIN_SLUGS.iter())
    {
        if let Some(item) = CURATED_PLUGIN_CATALOG
            .iter()
            .find(|item| item.slug == *slug)
        {
            items.push(item);
        }
    }
    items
}

fn plugin_seed_source(item: &CuratedPluginCatalogItem) -> &'static str {
    if item.ecosystem == Some("google_cloud") {
        "google"
    } else {
        "antigravity"
    }
}

pub(crate) async fn ensure_plugins_seeded(
    state: &AppState,
    organization_id: Uuid,
) -> anyhow::Result<()> {
    seed_plugins_if_empty(state, organization_id).await
}

async fn seed_plugins_if_empty(state: &AppState, organization_id: Uuid) -> anyhow::Result<()> {
    let count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM store_plugins WHERE organization_id = $1")
            .bind(organization_id)
            .fetch_one(&state.db)
            .await?;
    if count > 0 {
        return Ok(());
    }
    let mut tx = state.db.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtext($1))")
        .bind(format!("store-plugins:{organization_id}"))
        .execute(&mut *tx)
        .await?;
    let ts = Utc::now();
    for item in plugin_seed_items().into_iter().rev() {
        let capabilities: Vec<String> = item
            .capabilities
            .iter()
            .map(|cap| cap.to_string())
            .collect();
        sqlx::query(
            "INSERT INTO store_plugins \
                (organization_id, id, slug, name, publisher, version, description, category, \
                 ecosystem, built_in, setup_required, companion_mcp_slug, secret_env_var, \
                 setup_hint, docs_url, capabilities, enabled, source, installed_at, updated_at) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17, $18, $19, $19) \
             ON CONFLICT DO NOTHING",
        )
        .bind(organization_id)
        .bind(format!("plg-{}", item.slug))
        .bind(item.slug)
        .bind(item.name)
        .bind(item.publisher)
        .bind(item.version)
        .bind(item.description)
        .bind(item.category)
        .bind(item.ecosystem)
        .bind(item.built_in)
        .bind(item.setup_required)
        .bind(item.companion_mcp_slug)
        .bind(item.secret_env_var)
        .bind(item.setup_hint)
        .bind(item.docs_url)
        .bind(&capabilities)
        .bind(item.default_disabled != Some(true))
        .bind(plugin_seed_source(item))
        .bind(ts)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(())
}

struct HookSeed {
    id: &'static str,
    name: &'static str,
    description: &'static str,
    event: &'static str,
    matcher: &'static str,
    action_type: &'static str,
    note: &'static str,
}

/// The two hook seeds from Node's `buildDefaultJsonHooks`, verbatim.
fn hook_seeds() -> Vec<HookSeed> {
    vec![
        HookSeed {
            id: "hook-swarm-audit",
            name: "Swarm Completion Audit",
            description: "Appends an immutable audit entry whenever a /swarm coordinator completes a parallel verification run.",
            event: "on_swarm_complete",
            matcher: "*",
            action_type: "append_audit",
            note: "Record swarm specialist consensus verdict in hash-chained workspace audit log.",
        },
        HookSeed {
            id: "hook-browser-verify-guard",
            name: "Browser Verification Guard",
            description: "Logs live /browser production audit runs and surfaces SEO/image hygiene alerts into the mission trace.",
            event: "on_browser_verify",
            matcher: "https://*",
            action_type: "inject_note",
            note: "Verify HTTP 200, non-empty meta description, robots.txt policy, and zero placeholder images.",
        },
    ]
}

async fn seed_hooks_if_empty(state: &AppState, organization_id: Uuid) -> anyhow::Result<()> {
    let count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM store_hooks WHERE organization_id = $1")
            .bind(organization_id)
            .fetch_one(&state.db)
            .await?;
    if count > 0 {
        return Ok(());
    }
    let mut tx = state.db.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtext($1))")
        .bind(format!("store-hooks:{organization_id}"))
        .execute(&mut *tx)
        .await?;
    let ts = Utc::now();
    for seed in hook_seeds().into_iter().rev() {
        sqlx::query(
            "INSERT INTO store_hooks \
                (organization_id, id, name, description, event, matcher, action_type, \
                 note, enabled, trigger_count, created_at, updated_at) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, true, 0, $9, $9) \
             ON CONFLICT DO NOTHING",
        )
        .bind(organization_id)
        .bind(seed.id)
        .bind(seed.name)
        .bind(seed.description)
        .bind(seed.event)
        .bind(seed.matcher)
        .bind(seed.action_type)
        .bind(seed.note)
        .bind(ts)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(())
}

/// Seeds every empty store table for the organization. Called at the top of
/// every store handler (after the permission gate), so a fresh organization
/// behaves like Node's always-seeded store without a boot-time sweep.
pub(crate) async fn ensure_store_seeded(
    state: &AppState,
    organization_id: Uuid,
) -> anyhow::Result<()> {
    seed_mcp_if_empty(state, organization_id).await?;
    seed_plugins_if_empty(state, organization_id).await?;
    seed_hooks_if_empty(state, organization_id).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugify_table() {
        assert_eq!(slugify("Chrome DevTools MCP"), "chrome-devtools-mcp");
        assert_eq!(slugify("  Hello__World!! "), "hello-world");
        assert_eq!(slugify("---a---b---"), "a-b");
        assert_eq!(slugify(""), "");
        assert_eq!(slugify("!!!"), "");
        assert_eq!(slugify("Caf\u{e9} MCP"), "caf-mcp");
        assert_eq!(slugify("UPPER_case-123"), "upper-case-123");
        let long = "a".repeat(70);
        assert_eq!(slugify(&long), "a".repeat(64));
        // The 64-char cap applies after trimming, so a dash can remain last.
        let boundary = format!("{}-bcdef", "a".repeat(63));
        let slug = slugify(&boundary);
        assert_eq!(slug.chars().count(), 64);
        assert!(slug.ends_with('-'), "{slug}");
    }

    #[test]
    fn hook_coercions_match_node() {
        assert_eq!(coerce_hook_event("pre_tool_use"), "pre_tool_use");
        assert_eq!(coerce_hook_event("post_tool_use"), "post_tool_use");
        assert_eq!(coerce_hook_event("on_swarm_complete"), "on_swarm_complete");
        assert_eq!(coerce_hook_event("on_browser_verify"), "on_browser_verify");
        assert_eq!(coerce_hook_event("bogus"), "post_tool_use");
        assert_eq!(coerce_hook_event(""), "post_tool_use");
        assert_eq!(coerce_hook_action("webhook_post"), "webhook_post");
        assert_eq!(coerce_hook_action("inject_note"), "inject_note");
        assert_eq!(coerce_hook_action("append_audit"), "append_audit");
        assert_eq!(coerce_hook_action("bogus"), "append_audit");
        assert_eq!(coerce_hook_action(""), "append_audit");
    }

    #[test]
    fn catalog_integrity_counts_and_companions() {
        assert_eq!(CURATED_MCP_CATALOG.len(), 21);
        assert_eq!(CURATED_PLUGIN_CATALOG.len(), 39);
        let mut mcp_slugs: Vec<&str> = CURATED_MCP_CATALOG.iter().map(|item| item.slug).collect();
        let total = mcp_slugs.len();
        mcp_slugs.sort_unstable();
        mcp_slugs.dedup();
        assert_eq!(mcp_slugs.len(), total, "MCP catalog slugs must be unique");
        let mut plugin_slugs: Vec<&str> = CURATED_PLUGIN_CATALOG
            .iter()
            .map(|item| item.slug)
            .collect();
        let total = plugin_slugs.len();
        plugin_slugs.sort_unstable();
        plugin_slugs.dedup();
        assert_eq!(
            plugin_slugs.len(),
            total,
            "plugin catalog slugs must be unique"
        );
        // Every companion reference resolves inside the MCP catalog.
        for plugin in CURATED_PLUGIN_CATALOG.iter() {
            if let Some(companion) = plugin.companion_mcp_slug {
                assert!(
                    CURATED_MCP_CATALOG
                        .iter()
                        .any(|item| item.slug == companion),
                    "plugin {} companion {companion} missing from MCP catalog",
                    plugin.slug
                );
            }
        }
        // Every seeded slug resolves inside the plugin catalog.
        for slug in ANTIGRAVITY_DEFAULT_INSTALLED_SLUGS
            .iter()
            .chain(WORKSPACE_GATE_PLUGIN_SLUGS.iter())
        {
            assert!(
                CURATED_PLUGIN_CATALOG.iter().any(|item| item.slug == *slug),
                "seed slug {slug} missing from plugin catalog"
            );
        }
        assert_eq!(plugin_seed_items().len(), 20);
    }
}
