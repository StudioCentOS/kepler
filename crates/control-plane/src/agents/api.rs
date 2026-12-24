use std::collections::BTreeMap;
use std::convert::Infallible;
use std::path::PathBuf;
use std::time::Duration;

use axum::{
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::{
        sse::{Event, KeepAlive, Sse},
        IntoResponse, Response,
    },
    routing::{get, post},
    Json, Router,
};
use futures::stream::Stream;
use kepler_agent_adapters::{InvocationRequest, GENERIC_CLI_RUNTIME};
use kepler_agent_discovery::{
    discover_agents as run_discovery, AdapterTier, CapabilitySupport, DiscoveryStatus,
};
use kepler_agent_runtime::places::{AgentAtWork, AgentKind};
use kepler_agent_runtime::{AgentSessionStatus, ExecutionPolicy, SpawnAgentRequest};
use kepler_terminal_engine::{OutputStream, TerminalMode};
use serde::Deserialize;
use tokio_stream::wrappers::BroadcastStream;
use tokio_stream::StreamExt;
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use super::models::{
    AgentCapabilitiesDto, AgentListResponse, AgentProfilePatch, AgentRegistration,
    AgentSessionDetail, AgentSessionEventRecord, AgentSessionRecord, CreateAgentPayload,
    DiscoveredAgentDto, DiscoveryReportDto, DiscoverySummaryDto, InvocationPreview,
    InvokeAgentPayload, KillSwitchResponse, SendSessionInputPayload, SpawnAgentSessionPayload,
    UpdateAgentPayload, DEFAULT_MAX_CONCURRENT_RUNS, DEFAULT_MAX_COST_PER_RUN_USD,
    MAX_CONCURRENT_RUNS_CAP, MAX_COST_PER_RUN_USD_CAP, ORCHESTRATOR_SLUG,
};
use super::runtime::runtime_for;
use crate::api::guards;
use crate::auth::AuthContext;
use crate::error::ApiError;
use crate::state::AppState;

#[derive(Debug, Deserialize, IntoParams, ToSchema)]
pub struct ListAgentsParams {
    pub project_id: Option<Uuid>,
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/agents", get(list_agents).post(create_agent))
        .route("/api/v1/agents/discover", get(discover_agents))
        .route(
            "/api/v1/agents/sessions",
            get(list_agent_sessions).post(spawn_agent_session),
        )
        .route(
            "/api/v1/agents/sessions/kill-switch",
            post(kill_switch_sessions),
        )
        .route(
            "/api/v1/agents/sessions/{session_id}",
            get(get_agent_session).delete(terminate_session),
        )
        .route(
            "/api/v1/agents/sessions/{session_id}/input",
            post(send_session_input),
        )
        .route(
            "/api/v1/agents/sessions/{session_id}/interrupt",
            post(interrupt_session),
        )
        .route(
            "/api/v1/agents/sessions/{session_id}/stream",
            get(stream_session_output),
        )
        // Static route before the `{agent_id}` parameter: Axum matches the named slug first, so
        // `orchestrator` never reaches the UUID extractor.
        .route("/api/v1/agents/orchestrator", get(get_orchestrator))
        .route(
            "/api/v1/agents/{agent_id}",
            get(get_agent).patch(update_agent).delete(delete_agent),
        )
        .route(
            "/api/v1/agents/{agent_id}/preview",
            post(preview_invocation),
        )
}

/// Characters of instructions one agent may carry: every order it receives repeats them.
const INSTRUCTIONS_MAX: usize = 40_000;

fn check_instructions(text: &str) -> Result<(), ApiError> {
    if text.chars().count() > INSTRUCTIONS_MAX {
        return Err(ApiError::validation(
            "Agent instructions are longer than 40000 characters",
        ));
    }
    Ok(())
}

/// Catalog slugs never collide with the built-in ones (`orchestrator`, `v01-…`).
fn is_catalog_slug(slug: &str) -> bool {
    slug.len() <= 120
        && slug.strip_prefix("catalog-").is_some_and(|rest| {
            !rest.is_empty()
                && rest
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        })
}

fn clamp_max_concurrent_runs(value: Option<i32>) -> Option<i32> {
    value.map(|raw| {
        if raw >= 1 {
            raw.min(MAX_CONCURRENT_RUNS_CAP)
        } else {
            DEFAULT_MAX_CONCURRENT_RUNS
        }
    })
}

fn clamp_max_cost_per_run_usd(value: Option<f64>) -> Option<f64> {
    value.map(|raw| {
        if raw.is_finite() && raw > 0.0 {
            raw.min(MAX_COST_PER_RUN_USD_CAP)
        } else {
            DEFAULT_MAX_COST_PER_RUN_USD
        }
    })
}

fn clean_cli_id(value: Option<String>) -> Option<String> {
    value.and_then(|raw| {
        let trimmed: String = raw.trim().chars().take(60).collect();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed)
        }
    })
}

fn clean_cli_id_patch(patch: Option<Option<String>>) -> Option<Option<String>> {
    patch.map(clean_cli_id)
}

async fn ensure_project_known(
    state: &AppState,
    context: &crate::auth::AuthContext,
    project_id: Uuid,
) -> Result<(), ApiError> {
    let allowed = crate::governance::can_access_project_id(state, context, Some(project_id)).await;
    let exists: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM projects WHERE organization_id = $1 AND id = $2)",
    )
    .bind(context.organization.id)
    .bind(project_id)
    .fetch_one(&state.db)
    .await
    .unwrap_or(false);
    if !allowed || !exists {
        return Err(ApiError::forbidden(
            "Access denied: you are not assigned to this project",
        ));
    }
    Ok(())
}

async fn validate_project_permissions(
    state: &AppState,
    context: &crate::auth::AuthContext,
    permissions: &[String],
) -> Result<(), ApiError> {
    for raw in permissions {
        if let Ok(project_id) = raw.parse::<Uuid>() {
            ensure_project_known(state, context, project_id).await?;
        }
    }
    Ok(())
}

#[utoipa::path(
    get,
    path = "/api/v1/agents",
    tag = "agents",
    params(ListAgentsParams),
    responses(
        (status = 200, description = "Agents retrieved", body = AgentListResponse),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Forbidden", body = ApiError)
    )
)]
pub async fn list_agents(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(params): Query<ListAgentsParams>,
) -> Response {
    let context = match guards::require_auth_context(&state, &headers).await {
        Ok(context) => context,
        Err(error) => return error.into_response(),
    };

    if let Some(project_id) = params.project_id {
        if let Err(error) = guards::ensure_project_access(&state, &headers, project_id).await {
            return error.into_response();
        }
    } else {
        // A fresh organization is created while the server is running, after the boot-time
        // backfill: its roster would stay empty and no team could be formed. The call is
        // idempotent, and the roster is what the team dialog reads.
        if let Err(error) = state
            .agents
            .ensure_vertical_agents(context.organization.id)
            .await
        {
            return ApiError::internal(error).into_response();
        }
        if let Err(error) = state
            .agents
            .ensure_orchestrator(context.organization.id)
            .await
        {
            return ApiError::internal(error).into_response();
        }
    }

    let agents = match state
        .agents
        .list(context.organization.id, params.project_id)
        .await
    {
        Ok(agents) => agents,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let privileged = matches!(
        context.role,
        crate::auth::Role::Owner | crate::auth::Role::Admin
    );
    let accessible = if privileged || params.project_id.is_some() {
        std::collections::HashSet::new()
    } else {
        accessible_project_set(&state, &context).await
    };
    let visible: Vec<AgentRegistration> = agents
        .into_iter()
        .filter(|agent| {
            params.project_id.is_some()
                || privileged
                || agent.project_id.is_none()
                || agent
                    .project_id
                    .map(|id| accessible.contains(&id))
                    .unwrap_or(false)
        })
        .collect();
    Json(AgentListResponse { agents: visible }).into_response()
}

async fn accessible_project_set(
    state: &AppState,
    context: &crate::auth::AuthContext,
) -> std::collections::HashSet<Uuid> {
    sqlx::query_scalar::<_, Uuid>(
        "SELECT id FROM projects WHERE organization_id = $1 AND (owner_id = $2 \
         OR EXISTS (SELECT 1 FROM project_members pm WHERE pm.project_id = projects.id AND pm.user_id = $2))",
    )
    .bind(context.organization.id)
    .bind(context.user.id)
    .fetch_all(&state.db)
    .await
    .unwrap_or_default()
    .into_iter()
    .collect()
}

#[utoipa::path(
    post,
    path = "/api/v1/agents",
    tag = "agents",
    request_body = CreateAgentPayload,
    responses(
        (status = 201, description = "Agent registered", body = AgentRegistration),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Forbidden", body = ApiError),
        (status = 422, description = "Validation error", body = ApiError)
    )
)]
pub async fn create_agent(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<CreateAgentPayload>,
) -> Response {
    match create_agent_rust(&state, &headers, payload).await {
        Ok(agent) => (StatusCode::CREATED, Json(agent)).into_response(),
        Err(error) => error.into_response(),
    }
}

async fn create_agent_rust(
    state: &AppState,
    headers: &HeaderMap,
    payload: CreateAgentPayload,
) -> Result<AgentRegistration, ApiError> {
    let project_id = payload.project_id.or_else(|| {
        payload
            .project_permissions
            .iter()
            .find_map(|raw| raw.parse::<Uuid>().ok())
    });
    let context = if let Some(project_id) = project_id {
        guards::ensure_project_access(state, headers, project_id).await?
    } else {
        guards::require_auth_context(state, headers).await?
    };

    if !context.role.can_create_project() {
        return Err(ApiError::forbidden("Viewers cannot register agents"));
    }

    validate_project_permissions(state, &context, &payload.project_permissions).await?;

    let name = payload.name.trim().to_string();
    if name.chars().count() < 2 {
        return Err(ApiError::validation(
            "Agent name must be at least 2 characters",
        ));
    }

    check_instructions(&payload.system_prompt)?;
    if let Some(slug) = payload.slug.as_deref() {
        if !is_catalog_slug(slug) {
            return Err(ApiError::validation(
                "An agent slug must start with `catalog-` and use a-z, 0-9 or `-`",
            ));
        }
    }

    let runtime =
        runtime_for(&payload.runtime).map_err(|error| ApiError::validation(error.to_string()))?;

    let candidate = AgentRegistration {
        id: Uuid::new_v4(),
        organization_id: context.organization.id,
        project_id,
        name: name.clone(),
        slug: payload.slug.clone(),
        system_prompt: payload.system_prompt.clone(),
        runtime: payload.runtime.clone(),
        command: payload.command.clone(),
        args: payload.args.clone(),
        env: payload.env.clone(),
        allowed_tools: payload.allowed_tools.clone(),
        disallowed_tools: payload.disallowed_tools.clone(),
        model: payload.model.clone(),
        enabled: payload.enabled,
        assigned_vertical_ids: payload.assigned_vertical_ids.clone(),
        assigned_skill_slugs: payload.assigned_skill_slugs.clone(),
        assigned_mcp_server_ids: payload.assigned_mcp_server_ids.clone(),
        assigned_plugin_ids: payload.assigned_plugin_ids.clone(),
        preferred_cli_id: clean_cli_id(payload.preferred_cli_id.clone()),
        max_concurrent_runs: clamp_max_concurrent_runs(payload.max_concurrent_runs)
            .unwrap_or(DEFAULT_MAX_CONCURRENT_RUNS),
        max_cost_per_run_usd: clamp_max_cost_per_run_usd(payload.max_cost_per_run_usd)
            .unwrap_or(DEFAULT_MAX_COST_PER_RUN_USD),
        project_permissions: payload.project_permissions.clone(),
        created_at: chrono::Utc::now(),
        updated_at: chrono::Utc::now(),
    };

    runtime
        .validate(&candidate)
        .map_err(|error| ApiError::validation(error.to_string()))?;

    // A catalog entry already registered keeps its agent and takes the latest text.
    if let Some(slug) = payload.slug.as_deref() {
        let existing = state
            .agents
            .get_by_slug(context.organization.id, slug)
            .await
            .map_err(ApiError::internal)?;
        if let Some(existing) = existing {
            state
                .agents
                .set_instructions(existing.id, &payload.system_prompt)
                .await
                .map_err(ApiError::internal)?;
            return state
                .agents
                .get(existing.id)
                .await
                .map_err(ApiError::internal)?
                .ok_or_else(|| ApiError::validation("Agent not found"));
        }
    }

    let agent = state
        .agents
        .create(
            context.organization.id,
            project_id,
            name,
            payload.runtime,
            payload.command,
            payload.args,
            payload.env,
            payload.allowed_tools,
            payload.disallowed_tools,
            payload.model,
            payload.enabled,
        )
        .await
        .map_err(ApiError::internal)?;
    let agent = state
        .agents
        .describe(agent, payload.slug, payload.system_prompt)
        .await
        .map_err(ApiError::internal)?;
    let profile_patch = AgentProfilePatch {
        assigned_vertical_ids: Some(payload.assigned_vertical_ids),
        assigned_skill_slugs: Some(payload.assigned_skill_slugs),
        assigned_mcp_server_ids: Some(payload.assigned_mcp_server_ids),
        assigned_plugin_ids: Some(payload.assigned_plugin_ids),
        preferred_cli_id: Some(clean_cli_id(payload.preferred_cli_id)),
        max_concurrent_runs: clamp_max_concurrent_runs(payload.max_concurrent_runs),
        max_cost_per_run_usd: clamp_max_cost_per_run_usd(payload.max_cost_per_run_usd),
        project_permissions: Some(payload.project_permissions),
        ..AgentProfilePatch::default()
    };
    state
        .agents
        .update_profile(agent.id, profile_patch)
        .await
        .map_err(ApiError::internal)?
        .ok_or_else(|| ApiError::validation("Agent not found"))
}

#[utoipa::path(
    get,
    path = "/api/v1/agents/orchestrator",
    tag = "agents",
    responses(
        (status = 200, description = "The organization's default agent", body = AgentRegistration),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Forbidden", body = ApiError)
    )
)]
pub async fn get_orchestrator(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<AgentRegistration>, ApiError> {
    let context = guards::require_auth_context(&state, &headers).await?;

    let orchestrator = state
        .agents
        .ensure_orchestrator(context.organization.id)
        .await
        .map_err(ApiError::internal)?;

    Ok(Json(orchestrator))
}

#[utoipa::path(
    get,
    path = "/api/v1/agents/{agent_id}",
    tag = "agents",
    params(("agent_id" = Uuid, Path, description = "Agent identifier")),
    responses(
        (status = 200, description = "Agent retrieved", body = serde_json::Value),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Forbidden", body = ApiError),
        (status = 422, description = "Agent not found", body = ApiError)
    )
)]
pub async fn get_agent(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(agent_id): Path<Uuid>,
) -> Response {
    if let Err(error) = guards::ensure_agent_access(&state, &headers, agent_id).await {
        return error.into_response();
    }
    let agent = match state.agents.get(agent_id).await {
        Ok(Some(agent)) => agent,
        Ok(None) => return ApiError::validation("Agent not found").into_response(),
        Err(error) => return ApiError::internal(error).into_response(),
    };
    Json(agent).into_response()
}

#[utoipa::path(
    patch,
    path = "/api/v1/agents/{agent_id}",
    tag = "agents",
    params(("agent_id" = Uuid, Path, description = "Agent identifier")),
    request_body = UpdateAgentPayload,
    responses(
        (status = 200, description = "Agent updated", body = AgentRegistration),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Forbidden", body = ApiError),
        (status = 422, description = "Agent not found", body = ApiError)
    )
)]
pub async fn update_agent(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(agent_id): Path<Uuid>,
    Json(payload): Json<UpdateAgentPayload>,
) -> Response {
    match update_agent_rust(&state, &headers, agent_id, payload).await {
        Ok(agent) => Json(agent).into_response(),
        Err(error) => error.into_response(),
    }
}

/// A server or plugin added to an agent has to be in the workspace. The ones already on the profile
/// pass: an agent whose server was removed later can still be saved.
async fn ensure_tools_installed(
    state: &AppState,
    context: &crate::auth::AuthContext,
    current: &AgentRegistration,
    payload: &UpdateAgentPayload,
) -> Result<(), ApiError> {
    let added = |asked: &Option<Vec<String>>, had: &[String]| -> Vec<String> {
        let asked = asked.iter().flatten();
        asked.filter(|id| !had.contains(id)).cloned().collect()
    };
    let servers = added(
        &payload.assigned_mcp_server_ids,
        &current.assigned_mcp_server_ids,
    );
    let plugins = added(&payload.assigned_plugin_ids, &current.assigned_plugin_ids);
    if servers.is_empty() && plugins.is_empty() {
        return Ok(());
    }
    let organization = context.organization.id;
    crate::store_core::ensure_store_seeded(state, organization)
        .await
        .map_err(ApiError::internal)?;
    let missing =
        crate::store_core::for_agents::missing(&state.db, organization, &servers, &plugins)
            .await
            .map_err(ApiError::internal)?;
    match missing {
        Some(id) => Err(ApiError::validation(format!(
            "`{id}` is not installed in this workspace: install it from the Market first"
        ))),
        None => Ok(()),
    }
}

async fn update_agent_rust(
    state: &AppState,
    headers: &HeaderMap,
    agent_id: Uuid,
    payload: UpdateAgentPayload,
) -> Result<AgentRegistration, ApiError> {
    let context = guards::ensure_agent_access(state, headers, agent_id).await?;
    if !context.role.can_create_project() {
        return Err(ApiError::forbidden("Viewers cannot update agents"));
    }

    let current = state
        .agents
        .get(agent_id)
        .await
        .map_err(ApiError::internal)?
        .ok_or_else(|| ApiError::validation("Agent not found"))?;

    if let Some(name) = payload.name.as_deref() {
        if name.trim().chars().count() < 2 {
            return Err(ApiError::validation(
                "Agent name must be at least 2 characters",
            ));
        }
    }

    if let Some(permissions) = payload.project_permissions.as_deref() {
        validate_project_permissions(state, &context, permissions).await?;
    }

    ensure_tools_installed(state, &context, &current, &payload).await?;

    let project_patch = match payload.project_id {
        Some(value) => {
            if let Some(project_id) = value {
                ensure_project_known(state, &context, project_id).await?;
            }
            Some(value)
        }
        None => payload
            .project_permissions
            .as_ref()
            .and_then(|permissions| {
                if permissions.is_empty() {
                    Some(None)
                } else {
                    permissions
                        .iter()
                        .find_map(|raw| raw.parse::<Uuid>().ok())
                        .map(Some)
                }
            }),
    };

    // The Orchestrator has no executable: its runtime is the control-plane role, so the CLI
    // validation does not apply. Its model and enabled flag stay editable.
    if current.slug.as_deref() != Some(ORCHESTRATOR_SLUG) {
        let runtime = runtime_for(&current.runtime)
            .map_err(|error| ApiError::validation(error.to_string()))?;

        let candidate = AgentRegistration {
            command: payload
                .command
                .clone()
                .unwrap_or_else(|| current.command.clone()),
            args: payload.args.clone().unwrap_or_else(|| current.args.clone()),
            env: payload.env.clone().unwrap_or_else(|| current.env.clone()),
            allowed_tools: payload
                .allowed_tools
                .clone()
                .unwrap_or_else(|| current.allowed_tools.clone()),
            disallowed_tools: payload
                .disallowed_tools
                .clone()
                .unwrap_or_else(|| current.disallowed_tools.clone()),
            model: payload.model.clone().or_else(|| current.model.clone()),
            enabled: payload.enabled.unwrap_or(current.enabled),
            ..current.clone()
        };

        runtime
            .validate(&candidate)
            .map_err(|error| ApiError::validation(error.to_string()))?;
    }

    if let Some(instructions) = payload.system_prompt.as_deref() {
        check_instructions(instructions)?;
        state
            .agents
            .set_instructions(agent_id, instructions)
            .await
            .map_err(ApiError::internal)?;
    }

    let profile_patch = AgentProfilePatch {
        name: payload
            .name
            .map(|value| value.trim().chars().take(100).collect()),
        project_id: project_patch,
        assigned_vertical_ids: payload.assigned_vertical_ids,
        assigned_skill_slugs: payload.assigned_skill_slugs,
        assigned_mcp_server_ids: payload.assigned_mcp_server_ids,
        assigned_plugin_ids: payload.assigned_plugin_ids,
        preferred_cli_id: clean_cli_id_patch(payload.preferred_cli_id),
        max_concurrent_runs: clamp_max_concurrent_runs(payload.max_concurrent_runs),
        max_cost_per_run_usd: clamp_max_cost_per_run_usd(payload.max_cost_per_run_usd),
        project_permissions: payload.project_permissions,
    };
    if !profile_patch.is_empty() {
        state
            .agents
            .update_profile(agent_id, profile_patch)
            .await
            .map_err(ApiError::internal)?;
    }

    let changes_runtime = payload.command.is_some()
        || payload.args.is_some()
        || payload.env.is_some()
        || payload.allowed_tools.is_some()
        || payload.disallowed_tools.is_some()
        || payload.model.is_some()
        || payload.enabled.is_some();
    if changes_runtime {
        state
            .agents
            .update(
                agent_id,
                payload.command,
                payload.args,
                payload.env,
                payload.allowed_tools,
                payload.disallowed_tools,
                payload.model,
                payload.enabled,
            )
            .await
            .map_err(ApiError::internal)?
            .ok_or_else(|| ApiError::validation("Agent not found"))?;
    }

    state
        .agents
        .get(agent_id)
        .await
        .map_err(ApiError::internal)?
        .ok_or_else(|| ApiError::validation("Agent not found"))
}

#[utoipa::path(
    delete,
    path = "/api/v1/agents/{agent_id}",
    tag = "agents",
    params(("agent_id" = Uuid, Path, description = "Agent identifier")),
    responses(
        (status = 200, description = "Agent deleted", body = crate::api::auth::OkResponse),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Forbidden", body = ApiError),
        (status = 422, description = "Agent not found", body = ApiError)
    )
)]
pub async fn delete_agent(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(agent_id): Path<Uuid>,
) -> Response {
    let context = match guards::require_auth_context(&state, &headers).await {
        Ok(context) => context,
        Err(error) => return error.into_response(),
    };
    if let Err(error) = guards::ensure_agent_access(&state, &headers, agent_id).await {
        return error.into_response();
    }
    let agent = match state.agents.get(agent_id).await {
        Ok(agent) => agent,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let Some(agent) = agent else {
        return ApiError::validation("Agent not found").into_response();
    };

    // The default agent is the one the composer resolves to; deleting it would leave every
    // organization without a home. Disable it instead if it must not run.
    if agent.slug.as_deref() == Some(ORCHESTRATOR_SLUG) {
        return ApiError::forbidden("The orchestrator is the default agent and cannot be deleted")
            .into_response();
    }

    let deleted = match state.agents.delete(agent_id).await {
        Ok(deleted) => deleted,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    if !deleted {
        return ApiError::validation("Agent not found").into_response();
    }
    crate::audit::audit_best_effort(
        &state.db,
        context.organization.id,
        crate::audit::NewAudit {
            actor_user_id: Some(context.user.id),
            actor_email: context.user.email.clone(),
            actor_role: context.role.as_str().to_string(),
            action: "agent:delete".to_string(),
            resource_type: "agent".to_string(),
            resource_id: Some(agent_id.to_string()),
            outcome: "success",
            details: format!("Removed agent \"{}\" ({})", agent.name, agent.runtime),
        },
    )
    .await;
    Json(crate::api::auth::OkResponse { ok: true }).into_response()
}

#[utoipa::path(
    post,
    path = "/api/v1/agents/{agent_id}/preview",
    tag = "agents",
    params(("agent_id" = Uuid, Path, description = "Agent identifier")),
    request_body = InvokeAgentPayload,
    responses(
        (status = 200, description = "Invocation preview created", body = InvocationPreview),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Forbidden", body = ApiError),
        (status = 422, description = "Validation error", body = ApiError)
    )
)]
pub async fn preview_invocation(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(agent_id): Path<Uuid>,
    Json(payload): Json<InvokeAgentPayload>,
) -> Result<Json<InvocationPreview>, ApiError> {
    guards::ensure_agent_access(&state, &headers, agent_id).await?;

    let agent = state
        .agents
        .get(agent_id)
        .await
        .map_err(ApiError::internal)?
        .ok_or_else(|| ApiError::validation("Agent not found"))?;

    let runtime =
        runtime_for(&agent.runtime).map_err(|error| ApiError::validation(error.to_string()))?;

    let invocation = runtime
        .build_invocation(&agent, &payload.prompt)
        .map_err(|error| ApiError::validation(error.to_string()))?;

    Ok(Json(InvocationPreview {
        runtime: agent.runtime.clone(),
        agent_name: agent.name.clone(),
        invocation,
    }))
}

#[utoipa::path(
    get,
    path = "/api/v1/agents/discover",
    tag = "agents",
    responses(
        (status = 200, description = "Discovered CLI agents", body = DiscoveryReportDto),
        (status = 401, description = "Unauthorized", body = ApiError)
    )
)]
pub async fn discover_agents(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<DiscoveryReportDto>, ApiError> {
    guards::require_auth_context(&state, &headers).await?;
    let report = run_discovery(&[]).await;

    let agents = report
        .agents
        .into_iter()
        .map(|agent| DiscoveredAgentDto {
            id: agent.id,
            display_name: agent.display_name,
            binary_name: agent.binary_name,
            executable_path: agent.executable_path.display().to_string(),
            version: agent.version,
            version_probed: agent.version_probed,
            adapter_tier: match agent.adapter_tier {
                AdapterTier::Protocol => "protocol".into(),
                AdapterTier::Native => "native".into(),
                AdapterTier::Generic => "generic".into(),
            },
            status: match agent.status {
                DiscoveryStatus::Verified => "verified".into(),
                DiscoveryStatus::DetectedUnprobed => "detected_unprobed".into(),
                DiscoveryStatus::ProbeFailed => "probe_failed".into(),
            },
            capabilities: AgentCapabilitiesDto {
                non_interactive: cap_str(agent.capabilities.non_interactive),
                pty: cap_str(agent.capabilities.pty),
                json_stream: cap_str(agent.capabilities.json_stream),
                resume: cap_str(agent.capabilities.resume),
                tool_policy: cap_str(agent.capabilities.tool_policy),
                verified: agent.capabilities.verified,
            },
        })
        .collect();

    Ok(Json(DiscoveryReportDto {
        scanned_at: report.scanned_at,
        agents,
        summary: DiscoverySummaryDto {
            executables_found: report.summary.executables_found,
            verified_integrations: report.summary.verified_integrations,
            generic_adapters: report.summary.generic_adapters,
        },
    }))
}

#[utoipa::path(
    get,
    path = "/api/v1/agents/sessions",
    tag = "agents",
    responses(
        (status = 200, description = "Agent sessions retrieved", body = Vec<AgentSessionRecord>),
        (status = 401, description = "Unauthorized", body = ApiError)
    )
)]
pub async fn list_agent_sessions(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Vec<AgentSessionRecord>>, ApiError> {
    let context = guards::require_auth_context(&state, &headers).await?;
    let visible = crate::api::guards::visible_projects(&state, &context).await?;
    let mut sessions = state
        .agents
        .list_sessions(context.organization.id)
        .await
        .map_err(ApiError::internal)?;
    sessions.retain(|session| visible.sees(session.project_id));
    Ok(Json(sessions))
}

#[utoipa::path(
    post,
    path = "/api/v1/agents/sessions",
    tag = "agents",
    request_body = SpawnAgentSessionPayload,
    responses(
        (status = 200, description = "Agent session started", body = AgentSessionRecord),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Forbidden", body = ApiError),
        (status = 422, description = "Validation error", body = ApiError)
    )
)]
pub async fn spawn_agent_session(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<SpawnAgentSessionPayload>,
) -> Result<Json<AgentSessionRecord>, ApiError> {
    let context = if let Some(project_id) = payload.project_id {
        guards::ensure_project_access(&state, &headers, project_id).await?
    } else {
        guards::require_auth_context(&state, &headers).await?
    };

    if !context.role.can_create_project() {
        return Err(ApiError::forbidden("Viewers cannot spawn agent sessions"));
    }

    if let Some(run_id) = payload.run_id {
        guards::ensure_run_access(&state, &headers, run_id).await?;
    }
    if let (Some(project_id), Some(run_id)) = (payload.project_id, payload.run_id) {
        let run_project_id: Option<Uuid> =
            sqlx::query_scalar("SELECT project_id FROM runs WHERE id = $1")
                .bind(run_id)
                .fetch_optional(&state.db)
                .await
                .map_err(ApiError::internal)?;
        if run_project_id != Some(project_id) {
            return Err(ApiError::validation("Run does not belong to the project"));
        }
    }
    if let Some(task_id) = payload.task_id {
        match payload.run_id {
            Some(run_id) => guards::ensure_task_in_run(&state, task_id, run_id).await?,
            None => {
                guards::ensure_task_access(&state, &headers, task_id).await?;
            }
        }
    }

    let (runtime_id, command, base_args, env, allowed_tools, disallowed_tools, model) =
        if let Some(agent_id) = payload.agent_id {
            guards::ensure_agent_access(&state, &headers, agent_id).await?;
            let reg = state
                .agents
                .get(agent_id)
                .await
                .map_err(ApiError::internal)?
                .ok_or_else(|| ApiError::validation("Agent not found"))?;
            if let (Some(agent_project_id), Some(project_id)) = (reg.project_id, payload.project_id)
            {
                if agent_project_id != project_id {
                    return Err(ApiError::validation("Agent belongs to a different project"));
                }
            }
            (
                reg.runtime,
                reg.command,
                reg.args,
                reg.env,
                reg.allowed_tools,
                reg.disallowed_tools,
                payload.model.or(reg.model),
            )
        } else {
            let runtime_id = payload
                .runtime
                .clone()
                .unwrap_or_else(|| GENERIC_CLI_RUNTIME.into());
            let command = payload.command.clone().ok_or_else(|| {
                ApiError::validation("command is required when agent_id is omitted")
            })?;
            (
                runtime_id,
                command,
                payload.args.clone(),
                BTreeMap::new(),
                Vec::new(),
                Vec::new(),
                payload.model.clone(),
            )
        };

    // The caller gets the session at once, so it cannot wait in the line: it is refused instead.
    let places = state.runtime.places();
    let agent = AgentAtWork::new(
        AgentKind::Session,
        payload.prompt.chars().take(100).collect::<String>(),
    )
    .of(context.organization.id, payload.project_id);
    let Some(place) = places.try_take(agent) else {
        return Err(ApiError::conflict(crate::agent_places::full(
            places.view().limit,
        )));
    };
    // Without a folder in the request it works in the one of its project, when the project has one.
    let working_directory = match (payload.working_directory, payload.project_id) {
        (Some(folder), _) => Some(PathBuf::from(folder)),
        (None, Some(project)) => {
            crate::orchestrator::chat::attached_folder(&state.db, context.organization.id, project)
                .await
        }
        (None, None) => None,
    };
    // A known agent CLI has its prompt in the arguments and answers once. With the pipe left open it
    // waits there for more and never starts.
    let close_stdin = !payload.use_pty && runtime_id != GENERIC_CLI_RUNTIME;
    let snap = state
        .runtime
        .spawn(SpawnAgentRequest {
            runtime: runtime_id,
            invocation: InvocationRequest {
                command,
                base_args,
                env,
                allowed_tools,
                disallowed_tools,
                model,
                prompt: payload.prompt,
                working_directory: working_directory
                    .as_ref()
                    .map(|folder| folder.display().to_string()),
            },
            policy: ExecutionPolicy {
                working_directory,
                inherit_env: true,
                sanitize_secrets: true,
                timeout_secs: payload.timeout_secs.or(Some(600)),
                terminal_mode: if payload.use_pty {
                    TerminalMode::default()
                } else {
                    TerminalMode::Pipe
                },
                close_stdin,
                // A person opened this session and sits in front of it.
                fence: Vec::new(),
            },
        })
        .await
        .map_err(|err| ApiError::validation(err.to_string()))?;

    let record = state
        .agents
        .create_session(
            snap.id,
            context.organization.id,
            payload.project_id,
            payload.run_id,
            payload.task_id,
            payload.agent_id,
            snap.runtime.clone(),
            snap.program.clone(),
            snap.args.clone(),
            snap.working_directory
                .as_ref()
                .map(|p| p.display().to_string()),
            session_status_str(snap.status).into(),
            snap.pid.and_then(|p| i32::try_from(p).ok()),
        )
        .await
        .map_err(ApiError::internal)?;

    // Background sync from runtime lifecycle and output stream to PostgreSQL.
    let event_state = state.clone();
    let event_session_id = snap.id;
    if let Ok(mut rx) = state.runtime.stream_output(event_session_id).await {
        tokio::spawn(async move {
            while let Ok(event) = rx.recv().await {
                if let Some(chunk) = event.chunk {
                    let stream = match chunk.stream {
                        OutputStream::Pty => "pty",
                        OutputStream::Stdout => "stdout",
                        OutputStream::Stderr => "stderr",
                    };
                    let _ = event_state
                        .agents
                        .append_session_event(
                            event_session_id,
                            stream,
                            "output",
                            serde_json::json!({ "data": chunk.data }),
                        )
                        .await;
                }
                if let Some(structured) = event.structured {
                    let _ = event_state
                        .agents
                        .append_session_event(
                            event_session_id,
                            "protocol",
                            "structured",
                            serde_json::to_value(&structured).unwrap_or_default(),
                        )
                        .await;
                }
            }
        });
    }

    let sync_state = state.clone();
    let session_id = snap.id;
    tokio::spawn(async move {
        let _place = place;
        loop {
            tokio::time::sleep(Duration::from_millis(150)).await;
            let Ok(observed) = sync_state.runtime.observe(session_id).await else {
                break;
            };
            if observed.status != AgentSessionStatus::Running {
                let status_str = session_status_str(observed.status);
                let _ = sync_state
                    .agents
                    .update_session_state(
                        session_id,
                        status_str,
                        observed.native_session_id.as_deref(),
                        observed.exit_code,
                        observed.ended_at,
                    )
                    .await;
                let _ = sync_state
                    .agents
                    .append_session_event(
                        session_id,
                        "system",
                        "exit",
                        serde_json::json!({
                            "status": status_str,
                            "exit_code": observed.exit_code,
                        }),
                    )
                    .await;
                break;
            }
        }
    });

    Ok(Json(record))
}

#[utoipa::path(
    post,
    path = "/api/v1/agents/sessions/kill-switch",
    tag = "agents",
    responses(
        (status = 200, description = "The running sessions of the projects the caller can open, terminated", body = KillSwitchResponse),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Forbidden", body = ApiError)
    )
)]
pub async fn kill_switch_sessions(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<KillSwitchResponse>, ApiError> {
    let context = guards::require_auth_context(&state, &headers).await?;
    if !context.role.can_create_project() {
        return Err(ApiError::forbidden(
            "Viewers cannot trigger the kill switch",
        ));
    }

    let visible = guards::visible_projects(&state, &context).await?;
    let db_terminated = state
        .agents
        .terminate_running_sessions(context.organization.id, visible.ids())
        .await
        .map_err(ApiError::internal)?;

    for session_id in &db_terminated {
        let _ = state.runtime.terminate(*session_id).await;
    }

    Ok(Json(KillSwitchResponse {
        terminated_session_ids: db_terminated,
    }))
}

/// A session of a project the person may open. Any other answers as one that does not exist.
async fn session_in_reach(
    state: &AppState,
    headers: &HeaderMap,
    session_id: Uuid,
) -> Result<(AuthContext, AgentSessionRecord), ApiError> {
    let context = guards::require_auth_context(state, headers).await?;
    let not_found = || ApiError::validation("Agent session not found");
    let session = state
        .agents
        .get_session(context.organization.id, session_id)
        .await
        .map_err(ApiError::internal)?
        .ok_or_else(not_found)?;
    if !crate::governance::can_access_project_id(state, &context, session.project_id).await {
        return Err(not_found());
    }
    Ok((context, session))
}

/// The same, for who types in it or stops it: a viewer only looks.
async fn session_to_drive(
    state: &AppState,
    headers: &HeaderMap,
    session_id: Uuid,
) -> Result<(), ApiError> {
    let (context, _) = session_in_reach(state, headers, session_id).await?;
    if !context.role.can_create_project() {
        return Err(ApiError::forbidden("Viewers have read-only access"));
    }
    Ok(())
}

#[utoipa::path(
    get,
    path = "/api/v1/agents/sessions/{session_id}",
    tag = "agents",
    params(("session_id" = Uuid, Path, description = "Agent session identifier")),
    responses(
        (status = 200, description = "Agent session detail", body = AgentSessionDetail),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 422, description = "Session not found", body = ApiError)
    )
)]
pub async fn get_agent_session(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(session_id): Path<Uuid>,
) -> Result<Json<AgentSessionDetail>, ApiError> {
    let (_, session) = session_in_reach(&state, &headers, session_id).await?;

    let events = state
        .agents
        .session_events_since(session_id, 0)
        .await
        .map_err(ApiError::internal)?;

    let mut output_history = state
        .runtime
        .read_history(session_id)
        .await
        .unwrap_or_default();

    if output_history.is_empty() && !events.is_empty() {
        output_history = events
            .iter()
            .filter(|ev| ev.kind == "output")
            .filter_map(|ev| ev.payload.get("data").and_then(|v| v.as_str()))
            .collect::<String>();
    }

    Ok(Json(AgentSessionDetail {
        session,
        output_history,
        events,
    }))
}

#[utoipa::path(
    post,
    path = "/api/v1/agents/sessions/{session_id}/input",
    tag = "agents",
    params(("session_id" = Uuid, Path, description = "Agent session identifier")),
    request_body = SendSessionInputPayload,
    responses(
        (status = 204, description = "Input delivered"),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Viewers only look", body = ApiError),
        (status = 422, description = "Session not found or not running", body = ApiError)
    )
)]
pub async fn send_session_input(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(session_id): Path<Uuid>,
    Json(payload): Json<SendSessionInputPayload>,
) -> Result<StatusCode, ApiError> {
    session_to_drive(&state, &headers, session_id).await?;

    state
        .runtime
        .send_input(session_id, payload.input.as_bytes())
        .await
        .map_err(|err| ApiError::validation(err.to_string()))?;

    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(
    post,
    path = "/api/v1/agents/sessions/{session_id}/interrupt",
    tag = "agents",
    params(("session_id" = Uuid, Path, description = "Agent session identifier")),
    responses(
        (status = 204, description = "Session interrupted"),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Viewers only look", body = ApiError),
        (status = 422, description = "Session not found", body = ApiError)
    )
)]
pub async fn interrupt_session(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(session_id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    session_to_drive(&state, &headers, session_id).await?;

    state
        .runtime
        .interrupt(session_id)
        .await
        .map_err(|err| ApiError::validation(err.to_string()))?;

    let _ = state
        .agents
        .update_session_state(session_id, "interrupted", None, None, None)
        .await;

    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(
    delete,
    path = "/api/v1/agents/sessions/{session_id}",
    tag = "agents",
    params(("session_id" = Uuid, Path, description = "Agent session identifier")),
    responses(
        (status = 204, description = "Session terminated"),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Viewers only look", body = ApiError),
        (status = 422, description = "Session not found", body = ApiError)
    )
)]
pub async fn terminate_session(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(session_id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    session_to_drive(&state, &headers, session_id).await?;

    state
        .runtime
        .terminate(session_id)
        .await
        .map_err(|err| ApiError::validation(err.to_string()))?;

    let _ = state
        .agents
        .update_session_state(
            session_id,
            "terminated",
            None,
            None,
            Some(chrono::Utc::now()),
        )
        .await;

    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(
    get,
    path = "/api/v1/agents/sessions/{session_id}/stream",
    tag = "agents",
    params(("session_id" = Uuid, Path, description = "Agent session identifier")),
    responses(
        (status = 200, description = "SSE stream of agent output with Last-Event-ID replay"),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 422, description = "Session not found", body = ApiError)
    )
)]
pub async fn stream_session_output(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(session_id): Path<Uuid>,
) -> Result<Sse<impl Stream<Item = Result<Event, Infallible>>>, ApiError> {
    session_in_reach(&state, &headers, session_id).await?;

    let since = headers
        .get("last-event-id")
        .and_then(|val| val.to_str().ok())
        .and_then(|val| val.parse::<i64>().ok())
        .unwrap_or(0);

    let replay = state
        .agents
        .session_events_since(session_id, since)
        .await
        .unwrap_or_default();
    let last_replayed = replay.last().map(|ev| ev.id).unwrap_or(since);

    let replay_stream = futures::stream::iter(replay.into_iter().filter_map(|ev| {
        serde_json::to_string(&ev).ok().map(|data| {
            Ok(Event::default()
                .id(ev.id.to_string())
                .event("agent_output")
                .data(data))
        })
    }));

    let live_rx = state.runtime.stream_output(session_id).await.ok();
    let live_stream = match live_rx {
        Some(rx) => {
            let mut next_seq = last_replayed;
            futures::stream::StreamExt::boxed(BroadcastStream::new(rx).filter_map(move |item| {
                match item {
                    Ok(event) => {
                        next_seq += 1;
                        let record = AgentSessionEventRecord {
                            id: next_seq,
                            session_id: event.session_id,
                            stream: "live".into(),
                            kind: if event.structured.is_some() {
                                "structured".into()
                            } else {
                                "output".into()
                            },
                            payload: serde_json::to_value(&event).unwrap_or_default(),
                            created_at: event.timestamp,
                        };
                        serde_json::to_string(&record).ok().map(|data| {
                            Ok(Event::default()
                                .id(next_seq.to_string())
                                .event("agent_output")
                                .data(data))
                        })
                    }
                    Err(_) => None,
                }
            }))
        }
        None => futures::stream::StreamExt::boxed(futures::stream::empty()),
    };

    Ok(Sse::new(futures::stream::StreamExt::chain(
        replay_stream,
        live_stream,
    ))
    .keep_alive(KeepAlive::default()))
}

fn cap_str(cap: CapabilitySupport) -> String {
    match cap {
        CapabilitySupport::Supported => "supported".into(),
        CapabilitySupport::Unsupported => "unsupported".into(),
        CapabilitySupport::Unknown => "unknown".into(),
    }
}

fn session_status_str(status: AgentSessionStatus) -> &'static str {
    match status {
        AgentSessionStatus::Running => "running",
        AgentSessionStatus::Completed => "completed",
        AgentSessionStatus::Failed => "failed",
        AgentSessionStatus::Interrupted => "interrupted",
        AgentSessionStatus::TimedOut => "timed_out",
        AgentSessionStatus::Terminated => "terminated",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_limits_are_clamped_to_documented_caps() {
        assert_eq!(clamp_max_concurrent_runs(Some(4)), Some(4));
        assert_eq!(clamp_max_concurrent_runs(Some(99)), Some(10));
        assert_eq!(clamp_max_concurrent_runs(Some(0)), Some(3));
        assert_eq!(clamp_max_concurrent_runs(None), None);
        assert_eq!(clamp_max_cost_per_run_usd(Some(12.5)), Some(12.5));
        assert_eq!(clamp_max_cost_per_run_usd(Some(999.0)), Some(500.0));
        assert_eq!(clamp_max_cost_per_run_usd(Some(-1.0)), Some(10.0));
        assert_eq!(clean_cli_id(Some("  codex  ".into())), Some("codex".into()));
        assert_eq!(clean_cli_id(Some("   ".into())), None);
    }
}
