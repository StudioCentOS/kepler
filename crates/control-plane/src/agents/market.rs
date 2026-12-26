//! Agent market surface (R6): the on-disk agent catalog and kepler.yaml import/export.
//! The catalog scan is a port of Node's `agentCatalog.ts` (symlinks skipped,
//! front-matter header required, first source wins on id collisions).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use axum::{
    extract::{Path as AxumPath, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use serde::Serialize;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{api::auth::node_error, auth::AuthContext, error::ApiError, state::AppState};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/agent-catalog", get(list_catalog))
        .route("/api/v1/agent-catalog/{agent_id}", get(get_catalog_agent))
        .route(
            "/api/v1/agents/{agent_id}/export-yaml",
            get(export_agent_yaml),
        )
        .route("/api/v1/agents/import-yaml", post(import_agent_yaml))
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

fn host_gate() -> Result<(), Response> {
    if crate::repositories::host_workspace_allowed() {
        Ok(())
    } else {
        Err(node_error(
            StatusCode::FORBIDDEN,
            "Host workspace access disabled.",
        ))
    }
}

const MAX_CHARS: usize = 40_000;
const SKIPPED_DIRS: &[&str] = &[
    "node_modules",
    "scripts",
    "examples",
    "integrations",
    "research",
    "strategy",
];

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct CatalogEntryRecord {
    pub id: String,
    pub name: String,
    pub description: String,
    pub source: String,
    pub division: String,
    pub size: usize,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct CatalogAgentRecord {
    pub id: String,
    pub name: String,
    pub description: String,
    pub source: String,
    pub division: String,
    pub size: usize,
    pub instructions: String,
}

struct CatalogSource {
    label: String,
    dir: PathBuf,
}

fn catalog_sources() -> Vec<CatalogSource> {
    if let Ok(env) = std::env::var("KEPLER_AGENT_SOURCES") {
        if !env.trim().is_empty() {
            return env
                .split(':')
                .flat_map(|item| {
                    let (label, dir) = match item.split_once('=') {
                        Some((label, dir)) => (label.to_string(), dir.to_string()),
                        None => {
                            let base = Path::new(item)
                                .file_name()
                                .map(|name| name.to_string_lossy().into_owned())
                                .unwrap_or_default();
                            (base, item.to_string())
                        }
                    };
                    if dir.is_empty() {
                        None
                    } else {
                        Some(CatalogSource {
                            label,
                            dir: PathBuf::from(dir),
                        })
                    }
                })
                .collect();
        }
    }
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    let downloaded = home.join(".kepler/agent-sources");
    let mut sources = vec![CatalogSource {
        label: "Yours".to_string(),
        dir: home.join(".agents/agents"),
    }];
    if let Ok(entries) = std::fs::read_dir(&downloaded) {
        let mut names: Vec<String> = entries
            .flatten()
            .filter(|entry| entry.path().is_dir())
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        for name in names {
            sources.push(CatalogSource {
                dir: downloaded.join(&name),
                label: name,
            });
        }
    }
    sources
}

fn slug_part(text: &str) -> String {
    let mapped: String = text
        .to_lowercase()
        .chars()
        .map(|ch| if ch.is_ascii_alphanumeric() { ch } else { '-' })
        .collect();
    mapped.trim_matches('-').to_string()
}

fn parse_header(text: &str) -> Option<(String, String, String)> {
    let rest = text
        .strip_prefix("---\n")
        .or_else(|| text.strip_prefix("---\r\n"))?;
    let end = rest.find("\n---")?;
    let header_block = &rest[..end];
    let after = &rest[end + 4..];
    let body_start = after.strip_prefix("\r\n").unwrap_or(after);
    let lines: Vec<&str> = header_block.lines().collect();
    let value = |key: &str| -> String {
        let Some(at) = lines
            .iter()
            .position(|line| line.starts_with(&format!("{key}:")))
        else {
            return String::new();
        };
        let mut raw = lines[at][key.len() + 1..].trim().to_string();
        if raw.is_empty() || matches!(raw.as_str(), ">" | "|" | ">-" | ">+" | "|-" | "|+") {
            let mut block: Vec<&str> = Vec::new();
            for line in &lines[at + 1..] {
                if !line.starts_with(char::is_whitespace) {
                    break;
                }
                block.push(line.trim());
            }
            raw = block.join(" ").trim().to_string();
        }
        raw.trim_matches(|ch| ch == '"' || ch == '\'')
            .trim()
            .to_string()
    };
    let name = value("name");
    let description = value("description");
    if description.is_empty() {
        return None;
    }
    Some((name, description, body_start.trim().to_string()))
}

fn collect_files(dir: &Path, depth: usize, folder: &str, out: &mut Vec<(PathBuf, String)>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = entries.flatten().collect();
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let file_type = match entry.file_type() {
            Ok(kind) => kind,
            Err(_) => continue,
        };
        if file_type.is_symlink() {
            continue;
        }
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if file_type.is_dir() {
            if depth > 0 && !name.starts_with('.') && !SKIPPED_DIRS.contains(&name.as_str()) {
                let child_folder = if folder.is_empty() {
                    name.clone()
                } else {
                    folder.to_string()
                };
                collect_files(&path, depth - 1, &child_folder, out);
            }
        } else if file_type.is_file() && name.ends_with(".md") {
            out.push((path, folder.to_string()));
        }
    }
}

fn scan_catalog() -> Vec<CatalogAgentRecord> {
    let mut out: Vec<CatalogAgentRecord> = Vec::new();
    for source in catalog_sources() {
        let mut files: Vec<(PathBuf, String)> = Vec::new();
        collect_files(&source.dir, 2, "", &mut files);
        for (path, folder) in files {
            let Ok(metadata) = std::fs::metadata(&path) else {
                continue;
            };
            if metadata.len() > (MAX_CHARS * 4) as u64 {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(&path) else {
                continue;
            };
            let Some((name, description, body)) = parse_header(&text) else {
                continue;
            };
            if body.is_empty() || body.chars().count() > MAX_CHARS {
                continue;
            }
            let base = path
                .file_stem()
                .map(|stem| stem.to_string_lossy().into_owned())
                .unwrap_or_default();
            let id: String = format!("catalog-{}-{}", slug_part(&source.label), slug_part(&base))
                .chars()
                .take(120)
                .collect();
            if out.iter().any(|agent| agent.id == id) {
                continue;
            }
            out.push(CatalogAgentRecord {
                id,
                name: if name.is_empty() { base } else { name },
                description,
                source: source.label.clone(),
                division: if folder.is_empty() {
                    "general".to_string()
                } else {
                    folder
                },
                size: body.chars().count(),
                instructions: body,
            });
        }
    }
    out
}

#[derive(Debug, Serialize, ToSchema)]
pub struct CatalogListResponse {
    pub agents: Vec<CatalogEntryRecord>,
}

#[utoipa::path(
    get,
    path = "/api/v1/agent-catalog",
    tag = "agents",
    responses(
        (status = 200, description = "Catalog agents", body = CatalogListResponse),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Host workspace access disabled", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn list_catalog(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if let Err(response) = auth_or_node_error(&state, &headers).await {
        return response;
    }
    if let Err(response) = host_gate() {
        return response;
    }
    let agents = scan_catalog()
        .into_iter()
        .map(|agent| CatalogEntryRecord {
            id: agent.id,
            name: agent.name,
            description: agent.description,
            source: agent.source,
            division: agent.division,
            size: agent.size,
        })
        .collect();
    Json(CatalogListResponse { agents }).into_response()
}

#[derive(Debug, Serialize, ToSchema)]
pub struct CatalogAgentResponse {
    pub agent: CatalogAgentRecord,
}

#[utoipa::path(
    get,
    path = "/api/v1/agent-catalog/{agent_id}",
    tag = "agents",
    params(("agent_id" = String, Path, description = "Catalog agent identifier")),
    responses(
        (status = 200, description = "Catalog agent", body = CatalogAgentResponse),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Host workspace access disabled", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "Agent not found", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn get_catalog_agent(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(agent_id): AxumPath<String>,
) -> Response {
    if let Err(response) = auth_or_node_error(&state, &headers).await {
        return response;
    }
    if let Err(response) = host_gate() {
        return response;
    }
    match scan_catalog()
        .into_iter()
        .find(|agent| agent.id == agent_id)
    {
        Some(agent) => Json(CatalogAgentResponse { agent }).into_response(),
        None => node_error(StatusCode::NOT_FOUND, "Agent not found"),
    }
}

// --- kepler.yaml personas (port of shared/agentYaml.ts semantics) ---

fn quote_yaml_scalar(value: &str) -> String {
    let clean = value.replace('\r', "");
    if clean.is_empty() {
        return "\"\"".to_string();
    }
    let needs_quote = clean.contains([
        ':', '#', '[', ']', '{', '}', '&', '*', '!', '|', '>', '\'', '"', '%', '@', '`', ',',
    ]) || clean.starts_with(char::is_whitespace)
        || clean.ends_with(char::is_whitespace);
    if needs_quote {
        serde_json::to_string(&clean).unwrap_or_else(|_| clean.clone())
    } else {
        clean
    }
}

fn unquote_yaml_scalar(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.len() >= 2 && trimmed.starts_with('"') && trimmed.ends_with('"') {
        if let Ok(parsed) = serde_json::from_str::<String>(trimmed) {
            return parsed;
        }
        return trimmed[1..trimmed.len() - 1].to_string();
    }
    if trimmed.len() >= 2 && trimmed.starts_with('\'') && trimmed.ends_with('\'') {
        return trimmed[1..trimmed.len() - 1].replace("''", "'");
    }
    trimmed.to_string()
}

fn format_list_block(key: &str, items: &[String]) -> Vec<String> {
    if items.is_empty() {
        return vec![format!("{key}: []")];
    }
    let mut lines = vec![format!("{key}:")];
    for item in items {
        lines.push(format!("  - {}", quote_yaml_scalar(item)));
    }
    lines
}

fn serialize_agent_yaml(agent: &crate::agents::models::AgentRegistration) -> String {
    let agent_type = if agent.slug.as_deref() == Some("orchestrator") {
        "orchestrator"
    } else if agent.runtime.to_lowercase().contains("mcp") {
        "mcp"
    } else {
        "coding"
    };
    let mut lines: Vec<String> = vec![
        "apiVersion: kepler.dev/v1".to_string(),
        "kind: AgentPersona".to_string(),
        format!("name: {}", quote_yaml_scalar(&agent.name)),
        format!("type: {agent_type}"),
        format!(
            "model: {}",
            quote_yaml_scalar(agent.model.as_deref().unwrap_or("gemini-4-hydrogen"))
        ),
    ];
    lines.extend(format_list_block("verticals", &[]));
    lines.extend(format_list_block("skills", &[]));
    lines.extend(format_list_block("mcpServers", &[]));
    lines.extend(format_list_block("capabilities", &agent.allowed_tools));
    lines.extend(format_list_block("tools", &agent.allowed_tools));
    let prompt = agent.system_prompt.replace('\r', "");
    let prompt = prompt.trim();
    if prompt.is_empty() {
        lines.push("systemPrompt: \"\"".to_string());
    } else {
        lines.push("systemPrompt: |".to_string());
        for line in prompt.lines() {
            lines.push(format!("  {line}"));
        }
    }
    format!("{}\n", lines.join("\n"))
}

#[derive(Debug, Clone)]
pub struct ParsedAgentYaml {
    pub name: String,
    pub agent_type: String,
    pub model: String,
    pub system_prompt: String,
    pub capabilities: Vec<String>,
    pub supported_tools: Vec<String>,
    pub assigned_skill_slugs: Vec<String>,
    pub assigned_mcp_server_ids: Vec<String>,
    pub assigned_vertical_codes: Vec<String>,
}

pub fn parse_agent_yaml(yaml_text: &str) -> Result<ParsedAgentYaml, String> {
    if yaml_text.trim().is_empty() {
        return Err("YAML content is empty.".to_string());
    }
    if yaml_text.chars().count() > 32_000 {
        return Err("YAML file exceeds maximum size (32 KB).".to_string());
    }
    let cleaned = yaml_text.replace('\r', "");
    let mut scalars: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    let mut lists: std::collections::HashMap<String, Vec<String>> =
        std::collections::HashMap::new();
    let mut current_list_key: Option<String> = None;
    let mut block_key: Option<String> = None;
    let mut block_indent: usize = 0;
    let mut block_lines: Vec<String> = Vec::new();

    let flush_block = |scalars: &mut std::collections::HashMap<String, String>,
                       block_key: &mut Option<String>,
                       block_indent: &mut usize,
                       block_lines: &mut Vec<String>| {
        if let Some(key) = block_key.take() {
            scalars.insert(key, block_lines.join("\n").trim_end().to_string());
        }
        *block_indent = 0;
        block_lines.clear();
    };

    for raw_line in cleaned.lines() {
        if block_key.is_some() {
            if raw_line.trim().is_empty() {
                block_lines.push(String::new());
                continue;
            }
            let indent = raw_line.len() - raw_line.trim_start().len();
            if indent > 0 && (block_indent == 0 || indent >= block_indent) {
                if block_indent == 0 {
                    block_indent = indent;
                }
                block_lines.push(raw_line[block_indent..].to_string());
                continue;
            }
            flush_block(
                &mut scalars,
                &mut block_key,
                &mut block_indent,
                &mut block_lines,
            );
        }
        let trimmed = raw_line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some(list_key) = &current_list_key {
            let item_marker = raw_line.trim_start().strip_prefix("- ");
            if let Some(item_text) = item_marker {
                let value = unquote_yaml_scalar(item_text);
                if !value.is_empty() {
                    lists.entry(list_key.clone()).or_default().push(value);
                }
                continue;
            }
        }
        current_list_key = None;
        let Some(colon) = trimmed.find(':') else {
            continue;
        };
        let key = trimmed[..colon].to_string();
        if key.is_empty()
            || !key
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '-')
        {
            continue;
        }
        let rest = trimmed[colon + 1..].trim();
        if rest == "|" || rest == "|-" {
            block_key = Some(key);
            block_indent = 0;
            block_lines = Vec::new();
            continue;
        }
        if rest.is_empty() {
            current_list_key = Some(key.clone());
            lists.entry(key).or_default();
            continue;
        }
        if rest == "[]" {
            lists.insert(key, Vec::new());
            continue;
        }
        if rest.starts_with('[') && rest.ends_with(']') {
            let inner = &rest[1..rest.len() - 1];
            let items: Vec<String> = inner
                .split(',')
                .map(unquote_yaml_scalar)
                .filter(|item| !item.is_empty())
                .collect();
            lists.insert(key, items);
            continue;
        }
        scalars.insert(key, unquote_yaml_scalar(rest));
    }
    flush_block(
        &mut scalars,
        &mut block_key,
        &mut block_indent,
        &mut block_lines,
    );

    let name: String = scalars
        .get("name")
        .cloned()
        .unwrap_or_default()
        .trim()
        .chars()
        .take(100)
        .collect();
    if name.chars().count() < 2 {
        return Err("Missing required \"name\" field (minimum 2 characters).".to_string());
    }
    let raw_type = scalars
        .get("type")
        .cloned()
        .unwrap_or_else(|| "coding".to_string())
        .trim()
        .to_lowercase();
    let agent_type = match raw_type.as_str() {
        "coding" | "devops" | "review" | "mcp" | "orchestrator" => raw_type.clone(),
        "coder" | "code" | "engineer" => "coding".to_string(),
        "planner" | "architect" => "orchestrator".to_string(),
        "ops" | "sre" => "devops".to_string(),
        "reviewer" | "qa" | "security" | "docs" => "review".to_string(),
        _ => "coding".to_string(),
    };
    let model: String = scalars
        .get("model")
        .cloned()
        .unwrap_or_else(|| "gemini-4-hydrogen".to_string())
        .trim()
        .chars()
        .take(120)
        .collect();
    let supported_tools = lists
        .get("tools")
        .or_else(|| lists.get("supportedTools"))
        .cloned()
        .unwrap_or_else(|| {
            vec![
                "git".to_string(),
                "terminal".to_string(),
                "files".to_string(),
            ]
        });
    Ok(ParsedAgentYaml {
        name,
        agent_type,
        model: if model.is_empty() {
            "gemini-4-hydrogen".to_string()
        } else {
            model
        },
        system_prompt: scalars
            .get("systemPrompt")
            .cloned()
            .unwrap_or_default()
            .chars()
            .take(4000)
            .collect(),
        capabilities: lists
            .get("capabilities")
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .take(20)
            .collect(),
        supported_tools: supported_tools.into_iter().take(30).collect(),
        assigned_skill_slugs: lists
            .get("skills")
            .or_else(|| lists.get("assignedSkillSlugs"))
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .take(40)
            .collect(),
        assigned_mcp_server_ids: lists
            .get("mcpServers")
            .or_else(|| lists.get("assignedMcpServerIds"))
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .take(20)
            .collect(),
        assigned_vertical_codes: lists
            .get("verticals")
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .take(20)
            .collect(),
    })
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ExportYamlResponse {
    pub filename: String,
    pub yaml: String,
}

#[utoipa::path(
    get,
    path = "/api/v1/agents/{agent_id}/export-yaml",
    tag = "agents",
    params(("agent_id" = Uuid, Path, description = "Agent identifier")),
    responses(
        (status = 200, description = "Agent YAML exported", body = ExportYamlResponse),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "Agent not found", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn export_agent_yaml(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(agent_id): AxumPath<Uuid>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    let agent = match state.agents.get(agent_id).await {
        Ok(agent) => agent,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let Some(agent) = agent.filter(|agent| agent.organization_id == context.organization.id) else {
        return node_error(StatusCode::NOT_FOUND, "Agent not found.");
    };
    if !crate::governance::can_access_project_id(&state, &context, agent.project_id).await {
        return node_error(StatusCode::NOT_FOUND, "Agent not found.");
    }
    let slug_name = slug_part(&agent.name);
    let filename = format!(
        "{}.kepler.yaml",
        if slug_name.is_empty() {
            "agent".to_string()
        } else {
            slug_name
        }
    );
    Json(ExportYamlResponse {
        filename,
        yaml: serialize_agent_yaml(&agent),
    })
    .into_response()
}

#[derive(Debug, serde::Deserialize, ToSchema)]
pub struct ImportYamlPayload {
    #[serde(default)]
    pub yaml: Option<String>,
}

#[utoipa::path(
    post,
    path = "/api/v1/agents/import-yaml",
    tag = "agents",
    request_body = ImportYamlPayload,
    responses(
        (status = 201, description = "Agent imported", body = crate::agents::models::AgentRegistration),
        (status = 400, description = "Validation error", body = crate::api::auth::NodeErrorBody),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn import_agent_yaml(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<ImportYamlPayload>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = require_writer_node(context.role, "runs:manage") {
        return response;
    }
    let parsed = match parse_agent_yaml(body.yaml.as_deref().unwrap_or("")) {
        Ok(parsed) => parsed,
        Err(message) => return node_error(StatusCode::BAD_REQUEST, message),
    };
    let created = state
        .agents
        .create(
            context.organization.id,
            None,
            parsed.name.clone(),
            // Node imported personas as herdr-provider agents; the Rust runtime
            // check has no 'herdr' value, so generic_cli is the closest supported.
            "generic_cli".to_string(),
            String::new(),
            Vec::new(),
            BTreeMap::new(),
            parsed.capabilities.clone(),
            Vec::new(),
            Some(parsed.model.clone()),
            true,
        )
        .await;
    let created = match created {
        Ok(agent) => agent,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let described = state
        .agents
        .describe(created.clone(), None, parsed.system_prompt.clone())
        .await;
    match described {
        Ok(agent) => (StatusCode::CREATED, Json(agent)).into_response(),
        Err(error) => ApiError::internal(error).into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn yaml_round_trip_matches_node_shape() {
        let text = [
            "apiVersion: kepler.dev/v1",
            "kind: AgentPersona",
            "name: Review Bot",
            "type: reviewer",
            "model: sonnet",
            "verticals: [V04]",
            "skills:",
            "  - rust",
            "capabilities:",
            "  - code review",
            "tools: []",
            "systemPrompt: |",
            "  You review diffs.",
            "  Be terse.",
            "",
        ]
        .join("\n");
        let parsed = parse_agent_yaml(&text).expect("parse");
        assert_eq!(parsed.name, "Review Bot");
        assert_eq!(parsed.agent_type, "review");
        assert_eq!(parsed.assigned_vertical_codes, vec!["V04"]);
        assert_eq!(parsed.assigned_skill_slugs, vec!["rust"]);
        assert_eq!(parsed.system_prompt, "You review diffs.\nBe terse.");
        assert_eq!(parsed.supported_tools, Vec::<String>::new());
    }

    #[test]
    fn yaml_parse_errors_match_node_strings() {
        assert_eq!(
            parse_agent_yaml("").expect_err("empty"),
            "YAML content is empty."
        );
        assert_eq!(
            parse_agent_yaml("type: coding").expect_err("name"),
            "Missing required \"name\" field (minimum 2 characters)."
        );
    }

    #[test]
    fn header_parse_handles_folded_block() {
        let text = "---\nname: Bot\ndescription: >\n  folded one\n  folded two\n---\nBody text\n";
        let (name, description, body) = parse_header(text).expect("header");
        assert_eq!(name, "Bot");
        assert_eq!(description, "folded one folded two");
        assert_eq!(body, "Body text");
    }
}
