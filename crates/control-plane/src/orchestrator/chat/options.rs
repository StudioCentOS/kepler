//! What the chat's menus may offer: the models that can answer, the agents it can speak as, and how
//! much of the Claude subscription is used. Every entry is something a turn can really use.

use std::time::Duration;

use axum::{extract::State, http::HeaderMap, Json};
use serde::Serialize;
use serde_json::Value;
use utoipa::ToSchema;
use uuid::Uuid;

use super::claude::{self, UsageWindow};
use super::model::ModelConfig;
use crate::api::guards;
use crate::error::ApiError;
use crate::kept::Kept;
use crate::state::AppState;

const LIST_TIMEOUT: Duration = Duration::from_secs(5);
/// Parts of a model's name that mark it as something other than a chat model.
const NOT_CHAT: [&str; 13] = [
    "embed",
    "rerank",
    "retriever",
    "guard",
    "safety",
    "detector",
    "gliner",
    "translate",
    "clip",
    "calibration",
    "parse",
    "reward",
    "starcoder",
];

#[derive(Debug, Serialize, ToSchema)]
pub struct ModelOption {
    /// What to send back as `model`.
    pub id: String,
    pub label: String,
    /// `claude` for the subscription, `endpoint` for the configured model server.
    pub source: String,
    pub available: bool,
}

/// One coding CLI the picker may offer, from the Herdr catalog: whether its binary
/// is on this machine, its known models, and the efforts it accepts.
#[derive(Debug, Serialize, ToSchema)]
pub struct CliOption {
    pub id: String,
    pub label: String,
    pub available: bool,
    pub models: Vec<String>,
    /// The CLI keeps its own model list; the picker offers its own default.
    pub models_open: bool,
    pub efforts: Vec<String>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct AgentOption {
    pub id: Uuid,
    pub name: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ChatOptions {
    pub models: Vec<ModelOption>,
    /// What the configured model server is called in the menu, when it is one of ours.
    pub endpoint_name: Option<String>,
    /// The model that answers when a message names none.
    pub default_model: Option<String>,
    /// The reasoning efforts a Claude model accepts.
    pub efforts: Vec<String>,
    /// Every coding CLI on the Herdr catalog, installed or not.
    pub clis: Vec<CliOption>,
    pub agents: Vec<AgentOption>,
    pub usage: Vec<UsageWindow>,
}

fn is_chat_model(id: &str) -> bool {
    let id = id.to_ascii_lowercase();
    // The bare name of a gateway is a route of its own, not a model to pick.
    id.contains('/') && !NOT_CHAT.iter().any(|part| id.contains(part))
}

/// The providers whose models the picker offers for OpenCode, in the order they are listed. Zen and
/// its Go plan are free only for the models named `...-free`; OpenVidia and the local server cost
/// nothing; OpenRouter, Experiential, TokenRouter and OrcaRouter are the accounts kept to their
/// `:free` and `-free` models. The paid gateways (Vercel, OpenAI, Anthropic) are left out on purpose.
const FREE_PROVIDERS: [&str; 8] = [
    "opencode",
    "opencode-go",
    "openvidia",
    "openrouter-free",
    "experiential",
    "tokenrouter",
    "orcarouter",
    "locale",
];

fn is_free_chat_model(id: &str) -> bool {
    let Some((provider, name)) = id.split_once('/') else {
        return false;
    };
    let lower = id.to_ascii_lowercase();
    if name == provider || NOT_CHAT.iter().any(|part| lower.contains(part)) {
        return false;
    }
    match provider {
        "opencode" | "opencode-go" => lower.ends_with("-free"),
        "openrouter-free" | "experiential" => lower.ends_with(":free"),
        "tokenrouter" | "orcarouter" => lower.ends_with(":free") || lower.ends_with("-free"),
        "openvidia" | "locale" => true,
        _ => false,
    }
}

/// The free models of OpenCode's own list, grouped by provider in `FREE_PROVIDERS` order and sorted
/// by name inside each group. When the model server is listed in its own right (`endpoint_listed`),
/// OpenVidia is left out here so the menu does not offer the same engine twice.
fn free_opencode_models(all: &[String], endpoint_listed: bool) -> Vec<String> {
    let mut free: Vec<String> = all
        .iter()
        .filter(|id| is_free_chat_model(id))
        .filter(|id| !(endpoint_listed && id.starts_with("openvidia/")))
        .cloned()
        .collect();
    free.sort();
    free.dedup();
    free.sort_by_key(|id| {
        let provider = id.split('/').next().unwrap_or_default();
        FREE_PROVIDERS
            .iter()
            .position(|known| *known == provider)
            .unwrap_or(FREE_PROVIDERS.len())
    });
    free
}

/// The models of the model server that are not known to be silent. TeamSwarm names them the way OpenCode
/// does, with the provider in front.
fn answering(ids: Vec<String>, server: Option<&str>, silent: &[String]) -> Vec<String> {
    let Some(server) = server.map(str::to_ascii_lowercase) else {
        return ids;
    };
    ids.into_iter()
        .filter(|id| !silent.contains(&format!("{server}/{id}")))
        .collect()
}

/// What to call the configured model server. OpenVidia is our own engine and listens on port 1919;
/// `KEPLER_MODEL_ENDPOINT_NAME` names any other one.
fn endpoint_name(base_url: &str) -> Option<String> {
    if let Some(name) = std::env::var("KEPLER_MODEL_ENDPOINT_NAME")
        .ok()
        .map(|name| name.trim().to_string())
        .filter(|name| !name.is_empty())
    {
        return Some(name);
    }
    let host = base_url.split("://").nth(1).unwrap_or(base_url);
    let host = host.split('/').next().unwrap_or_default();
    let local = host.starts_with("127.0.0.1") || host.starts_with("localhost");
    (local && host.ends_with(":1919")).then(|| "OpenVidia".to_string())
}

fn label(id: &str) -> String {
    id.rsplit('/').next().unwrap_or(id).to_string()
}

fn model_ids(body: &Value) -> Vec<String> {
    let mut ids: Vec<String> = body["data"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|model| model["id"].as_str())
        .filter(|id| is_chat_model(id))
        .map(str::to_string)
        .collect();
    ids.sort_by_key(|id| label(id));
    ids
}

/// The menu opens on the last list, and a server that is down makes only the first one wait.
async fn endpoint_models(config: &ModelConfig) -> Vec<String> {
    static LISTS: Kept<Vec<String>> = Kept::new(Duration::from_secs(60));
    let fetch = list_endpoint_models(config.base_url.clone(), config.api_key.clone());
    LISTS.get(&config.base_url, fetch).await
}

/// Fetches the lists of the menu before anybody opens it.
pub async fn warm() {
    let endpoint = async {
        if let Some(config) = ModelConfig::from_env() {
            endpoint_models(&config).await;
        }
    };
    tokio::join!(
        endpoint,
        super::opencode::models(),
        crate::teamswarm::silent_models()
    );
}

async fn list_endpoint_models(base_url: String, api_key: Option<String>) -> Option<Vec<String>> {
    let mut request = reqwest::Client::new()
        .get(format!("{base_url}/models"))
        .timeout(LIST_TIMEOUT);
    if let Some(key) = api_key {
        request = request.bearer_auth(key);
    }
    let response = request.send().await.ok()?.error_for_status().ok()?;
    Some(model_ids(&response.json::<Value>().await.ok()?))
}

#[utoipa::path(
    get,
    path = "/api/v1/orchestrator/options",
    tag = "orchestrator",
    responses(
        (status = 200, description = "What a chat message may choose", body = ChatOptions),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Forbidden", body = ApiError)
    )
)]
pub async fn chat_options(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<ChatOptions>, ApiError> {
    let context = guards::require_auth_context(&state, &headers).await?;

    let installed = claude::binary().is_some();
    let mut models: Vec<ModelOption> = claude::MODELS
        .iter()
        .map(|(id, name)| ModelOption {
            id: (*id).to_string(),
            label: claude::label(id, name),
            source: "claude".into(),
            available: installed,
        })
        .collect();

    let config = ModelConfig::from_env();
    let endpoint_name = config
        .as_ref()
        .and_then(|config| endpoint_name(&config.base_url));
    let silent = crate::teamswarm::silent_models().await;
    if let Some(config) = &config {
        let mut ids = answering(
            endpoint_models(config).await,
            endpoint_name.as_deref(),
            &silent,
        );
        // The configured model is offered even when the server lists nothing.
        if !ids.contains(&config.model) {
            ids.insert(0, config.model.clone());
        }
        models.extend(ids.into_iter().map(|id| ModelOption {
            label: label(&id),
            id,
            source: "endpoint".into(),
            available: true,
        }));
    }

    let agents = state
        .agents
        .list(context.organization.id, None)
        .await
        .map_err(ApiError::internal)?
        .into_iter()
        .filter(|agent| agent.enabled && agent.slug.as_deref() != Some("orchestrator"))
        .map(|agent| AgentOption {
            id: agent.id,
            name: agent.name,
        })
        .collect();

    let mut opencode_models = super::opencode::models().await;
    opencode_models.retain(|id| !silent.contains(id));
    let opencode_free = free_opencode_models(
        &opencode_models,
        models.iter().any(|model| model.source == "endpoint"),
    );
    let clis = crate::herdr::catalog::build_catalog(crate::herdr::binary_installed)
        .into_iter()
        .map(|profile| CliOption {
            models: if profile.id == "opencode" && !opencode_free.is_empty() {
                opencode_free.clone()
            } else {
                profile.models
            },
            id: profile.id,
            label: profile.name,
            available: profile.binary_installed_locally,
            models_open: profile.models_open.unwrap_or(false),
            efforts: profile.efforts,
        })
        .collect();

    Ok(Json(ChatOptions {
        models,
        endpoint_name,
        default_model: config.map(|config| config.model),
        efforts: claude::EFFORTS.iter().map(ToString::to_string).collect(),
        clis,
        agents,
        usage: claude::usage(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_chat_models_are_offered() {
        let body = serde_json::json!({"data": [
            {"id": "openvidia"},
            {"id": "nvidia/nemotron-3-ultra"},
            {"id": "nvidia/embed-qa-4"},
            {"id": "nvidia/llama-guard-4"},
            {"id": "z-ai/glm-5.3-flash"},
        ]});

        assert_eq!(
            model_ids(&body),
            ["z-ai/glm-5.3-flash", "nvidia/nemotron-3-ultra"]
        );
    }

    #[test]
    fn opencode_offers_only_its_free_models_grouped_by_provider() {
        let all: Vec<String> = [
            "vercel/openai/gpt-6",
            "anthropic/claude-haiku-4-5",
            "opencode/deepseek-v4.1-flash-free",
            "opencode/paid-model",
            "opencode-go/iceman-contributor-free",
            "opencode-go/some-go-model",
            "openvidia/openvidia",
            "openvidia/bigcode/starcoder2-15b",
            "openvidia/z-ai/glm-5.3-flash",
            "openrouter-free/z-ai/glm-5.3:free",
            "openrouter-free/z-ai/glm-5.3",
            "experiential/clef:free",
            "experiential2/clef:free",
            "locale/qwen4-35b-a3b-iq2",
            "tokenrouter/deepseek/deepseek-v4.1-flash-1214-free",
            "tokenrouter/deepseek/deepseek-v4.1-flash-1017",
            "tokenrouter/nvidia/nemotron-3-nano-omni-30b-a3b-reasoning:free",
            "orcarouter/deepseek/deepseek-v4.1-flash-free",
            "orcarouter/orcarouter/free",
            "tokenlab/DeepSeek-V4.1-Flash",
        ]
        .iter()
        .map(ToString::to_string)
        .collect();

        assert_eq!(
            free_opencode_models(&all, false),
            [
                "opencode/deepseek-v4.1-flash-free",
                "opencode-go/iceman-contributor-free",
                "openvidia/z-ai/glm-5.3-flash",
                "openrouter-free/z-ai/glm-5.3:free",
                "experiential/clef:free",
                "tokenrouter/deepseek/deepseek-v4.1-flash-1214-free",
                "tokenrouter/nvidia/nemotron-3-nano-omni-30b-a3b-reasoning:free",
                "orcarouter/deepseek/deepseek-v4.1-flash-free",
                "locale/qwen4-35b-a3b-iq2",
            ]
        );
    }

    #[test]
    fn opencode_does_not_repeat_the_engine_the_menu_already_lists() {
        let all: Vec<String> = [
            "opencode/deepseek-v4.1-flash-free",
            "openvidia/z-ai/glm-5.3-flash",
            "openrouter-free/z-ai/glm-5.3:free",
        ]
        .iter()
        .map(ToString::to_string)
        .collect();
        assert_eq!(
            free_opencode_models(&all, true),
            [
                "opencode/deepseek-v4.1-flash-free",
                "openrouter-free/z-ai/glm-5.3:free",
            ]
        );
    }

    #[test]
    fn a_model_that_does_not_answer_is_not_offered() {
        let ids = vec!["nvidia/alive".to_string(), "nvidia/gone".to_string()];
        let silent = ["openvidia/nvidia/gone".to_string()];
        assert_eq!(
            answering(ids.clone(), Some("OpenVidia"), &silent),
            ["nvidia/alive"]
        );
        // Another server is not the one that was probed.
        assert_eq!(answering(ids.clone(), None, &silent), ids);
        assert_eq!(answering(ids.clone(), Some("OpenVidia"), &[]), ids);
    }

    #[test]
    fn our_own_engine_is_named() {
        assert_eq!(
            endpoint_name("http://127.0.0.1:1919/v1").as_deref(),
            Some("OpenVidia")
        );
        assert_eq!(
            endpoint_name("http://localhost:1919/v1").as_deref(),
            Some("OpenVidia")
        );
        assert_eq!(endpoint_name("https://models.example.com/v1"), None);
        assert_eq!(endpoint_name("http://127.0.0.1:8091/v1"), None);
    }
}
