//! Unified official marketplaces (R7b): marketplace search, marketplace
//! SKILL.md install into the Rust skills registry, and the two Electron
//! desktop tool registry proxies, ported from `storeCatalogRouter.ts`
//! (marketplace search and install-skill routes, desktop tools routes) and
//! `integrations/marketplaceRegistries.ts`.
//!
//! Fidelity notes against Node:
//! - Source whitelist coercion, query caps, `live !== 'false'`, task
//!   selection per source, curated-first dedupe by `kind:slug`, the
//!   `matchesSource` table, the 120 item cap, registry URL shapes, limits
//!   clamps, mapping fallbacks and timeouts (5500 ms registries, 4500 ms
//!   GitHub contents, 5000 ms raw markdown) mirror Node function by
//!   function. When live fetches fail or return empty, Node still answers
//!   200 with the curated items and `liveRegistryReachable: false`; so
//!   does this port.
//! - The 5 minute in-memory registry cache is not ported: every live
//!   request fetches upstream. Results are identical, only upstream load
//!   differs.
//! - Outbound fetches additionally go through the store SSRF policy
//!   (`store_core::urls` DNS-aware validation with
//!   `AUTCIR_ALLOW_PRIVATE_URLS`, no redirects, a 5 MiB body cap), which
//!   Node's marketplace fetches did not apply beyond the fixed endpoints
//!   and the trusted raw URL prefixes. Validation or fetch failures
//!   degrade to the same empty result Node produced on fetch failure.
//!   Truncation is by chars where Node slices UTF-16 units (the store
//!   core precedent).
//! - Install returns the Rust `SkillDto`. Node's `AgentSkill` fields with
//!   no Rust column (owner, category, tags, sources, sourceType,
//!   allowedTools, verificationCriteria, injectionScan, markdownBody,
//!   updatedAt) are not returned; `trustStatus: 'approved'` maps to
//!   `review_status: 'reviewed'` with `enabled: true`, and Node's
//!   compatibility list is stored verbatim as `compatible_clis`.
//!   Provenance (not exposed in the DTO) carries the publisher as author,
//!   license `unknown`, and the raw or docs URL as source repo. A
//!   reinstall preserves name, version and compatibility like Node and
//!   only refreshes body, description and approval, and is not audited,
//!   exactly as in Node (only a fresh install appends
//!   `store:skill_install`).

use std::collections::HashSet;
use std::future::Future;
use std::pin::Pin;
use std::time::Duration;

use axum::{
    extract::{Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use chrono::Utc;
use kepler_skills_engine::{ReviewStatus, SkillPermissions, SkillProvenance, SkillRecord};
use reqwest::header::{ACCEPT, USER_AGENT};
use reqwest::{Client, Url};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use super::{auth_or_node_error, require_docs_write, slugify, str_arr, str_port};
use crate::{api::auth::node_error, error::ApiError, skills::SkillDto, state::AppState};

use super::catalog::{
    CuratedOfficialSkillItem, CURATED_MCP_CATALOG, CURATED_OFFICIAL_SKILLS_CATALOG,
    CURATED_PLUGIN_CATALOG,
};
use super::urls::{allow_private_from_env, validate_and_resolve_external_url};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/store/marketplace/search", get(search_marketplace))
        .route(
            "/api/v1/store/marketplace/install-skill",
            post(install_marketplace_skill),
        )
        .route(
            "/api/v1/desktop/tools/mcp-registry",
            get(desktop_mcp_registry),
        )
        .route("/api/v1/desktop/tools/open-vsx", get(desktop_open_vsx))
}

// ---------------------------------------------------------------------------
// DTOs (Node `LiveMarketplaceItem` and the route response shapes)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct LiveMarketplaceItem {
    pub id: String,
    pub kind: String,
    pub slug: String,
    pub name: String,
    pub publisher: String,
    pub version: String,
    pub description: String,
    pub source: String,
    pub category: String,
    #[serde(rename = "liveFromRegistry")]
    pub live_from_registry: bool,
    #[serde(rename = "builtIn", skip_serializing_if = "Option::is_none")]
    pub built_in: Option<bool>,
    #[serde(rename = "setupRequired", skip_serializing_if = "Option::is_none")]
    pub setup_required: Option<bool>,
    #[serde(rename = "secretEnvVar", skip_serializing_if = "Option::is_none")]
    pub secret_env_var: Option<String>,
    #[serde(rename = "companionMcpSlug", skip_serializing_if = "Option::is_none")]
    pub companion_mcp_slug: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub transport: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(rename = "endpointUrl", skip_serializing_if = "Option::is_none")]
    pub endpoint_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tools: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub capabilities: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tags: Option<Vec<String>>,
    #[serde(rename = "rawSkillUrl", skip_serializing_if = "Option::is_none")]
    pub raw_skill_url: Option<String>,
    #[serde(rename = "markdownBody", skip_serializing_if = "Option::is_none")]
    pub markdown_body: Option<String>,
    #[serde(rename = "docsUrl", skip_serializing_if = "Option::is_none")]
    pub docs_url: Option<String>,
    #[serde(rename = "mcpAppSpec", skip_serializing_if = "Option::is_none")]
    pub mcp_app_spec: Option<String>,
    /// Present when nothing is behind the card: what is missing. Such an item cannot be installed.
    #[serde(rename = "notConnected", skip_serializing_if = "Option::is_none")]
    pub not_connected: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct MarketplaceSearchResponse {
    pub source: String,
    pub query: String,
    #[serde(rename = "liveRegistryReachable")]
    pub live_registry_reachable: bool,
    pub items: Vec<LiveMarketplaceItem>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct MarketplaceInstallResponse {
    pub skill: SkillDto,
    #[serde(rename = "fetchedLive")]
    pub fetched_live: bool,
    #[serde(rename = "alreadyInstalled", skip_serializing_if = "Option::is_none")]
    pub already_installed: Option<bool>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct DesktopMcpRegistryItem {
    pub name: String,
    pub version: String,
    pub description: String,
    /// The page of its code, when it is a plain https address.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// Where it answers, when it needs nothing installed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remote: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct DesktopMcpRegistryResponse {
    pub entries: Vec<DesktopMcpRegistryItem>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct DesktopOpenVsxItem {
    pub namespace: String,
    pub name: String,
    pub version: String,
    pub title: String,
    pub description: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct DesktopOpenVsxResponse {
    pub entries: Vec<DesktopOpenVsxItem>,
}

// ---------------------------------------------------------------------------
// Pure helpers (Node ports)
// ---------------------------------------------------------------------------

const VALID_MARKET_SOURCES: [&str; 8] = [
    "all",
    "antigravity",
    "mcp_market",
    "anthropic",
    "openai",
    "google",
    "skills_market",
    "open_vsx",
];

/// Node search route: an unknown source coerces to `'all'`.
fn coerce_market_source(raw: &str) -> &'static str {
    VALID_MARKET_SOURCES
        .iter()
        .find(|source| **source == raw)
        .copied()
        .unwrap_or("all")
}

/// Node search route: `live` is false only for the exact string `'false'`.
fn coerce_live(raw: Option<&str>) -> bool {
    raw != Some("false")
}

/// Node `str(value, maxLen)` for query parameters: trim, then cap chars.
fn query_str(value: Option<String>, max_chars: usize) -> String {
    value
        .map(|text| text.trim().chars().take(max_chars).collect())
        .unwrap_or_default()
}

const TRUSTED_RAW_SKILL_PREFIXES: [&str; 5] = [
    "https://raw.githubusercontent.com/anthropics/skills/",
    "https://raw.githubusercontent.com/openai/skills/",
    "https://raw.githubusercontent.com/google-gemini/",
    "https://raw.githubusercontent.com/GoogleChrome/modern-web-guidance/",
    "https://raw.githubusercontent.com/modelcontextprotocol/",
];

/// Node `isTrustedRawSkillUrl`, byte for byte: https only, no `..` and no
/// `@` anywhere, one of the four official repository prefixes.
pub fn is_trusted_raw_skill_url(url: &str) -> bool {
    let trimmed = url.trim();
    if !trimmed.starts_with("https://") {
        return false;
    }
    if trimmed.contains("..") || trimmed.contains('@') {
        return false;
    }
    TRUSTED_RAW_SKILL_PREFIXES
        .iter()
        .any(|prefix| trimmed.starts_with(prefix))
}

/// Node `sanitizeSlug`: lowercase, runs of characters outside
/// `[a-z0-9._-]` collapse to one `-`, dashes trimmed, 64 char cap,
/// `'item'` when nothing survives.
fn sanitize_slug(raw: &str) -> String {
    let lowered = raw.to_lowercase();
    let mut out = String::with_capacity(lowered.len());
    let mut in_run = false;
    for ch in lowered.chars() {
        if ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '.' || ch == '_' || ch == '-' {
            out.push(ch);
            in_run = false;
        } else if !in_run {
            out.push('-');
            in_run = true;
        }
    }
    let trimmed = out.trim_matches('-');
    let capped: String = trimmed.chars().take(64).collect();
    if capped.is_empty() {
        "item".to_string()
    } else {
        capped
    }
}

/// Node `encodeURIComponent`: everything except
/// `A-Za-z0-9 - _ . ! ~ * ' ( )` becomes uppercase percent escapes.
fn encode_uri_component(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for byte in raw.bytes() {
        let ch = byte as char;
        if ch.is_ascii_alphanumeric()
            || matches!(ch, '-' | '_' | '.' | '!' | '~' | '*' | '\'' | '(' | ')')
        {
            out.push(ch);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

fn payload_str<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str)
}

/// Node `srv.version || '1.0.0'` and friends: an absent or empty string
/// falls back, any other string (even whitespace) is kept verbatim.
fn non_empty(value: Option<&str>, fallback: &str) -> String {
    value
        .filter(|text| !text.is_empty())
        .unwrap_or(fallback)
        .to_string()
}

/// Node `text?.trim() || fallback`.
fn trimmed_or(value: Option<&str>, fallback: &str) -> String {
    match value.map(str::trim) {
        Some(text) if !text.is_empty() => text.to_string(),
        _ => fallback.to_string(),
    }
}

fn map_plugin_ecosystem_to_source(ecosystem: Option<&str>) -> &'static str {
    match ecosystem {
        Some("kepler") => "kepler",
        Some("anthropic") => "anthropic",
        Some("openai") => "openai",
        Some("google_cloud") => "google",
        Some("mcp_market") => "mcp_market",
        _ => "antigravity",
    }
}

/// Node `buildCuratedMarketplaceItems`: plugins, then MCP servers, then
/// skills, each mapped field by field as in Node.
fn build_curated_marketplace_items() -> Vec<LiveMarketplaceItem> {
    let mut items: Vec<LiveMarketplaceItem> = Vec::new();
    for plugin in CURATED_PLUGIN_CATALOG {
        items.push(LiveMarketplaceItem {
            id: format!("curated-plg-{}", plugin.slug),
            kind: "plugin".to_string(),
            slug: plugin.slug.to_string(),
            name: plugin.name.to_string(),
            publisher: plugin.publisher.to_string(),
            version: plugin.version.to_string(),
            description: plugin.description.to_string(),
            source: map_plugin_ecosystem_to_source(plugin.ecosystem).to_string(),
            category: plugin.category.to_string(),
            live_from_registry: false,
            built_in: plugin.built_in,
            setup_required: plugin.setup_required,
            secret_env_var: plugin.secret_env_var.map(str::to_string),
            companion_mcp_slug: plugin.companion_mcp_slug.map(str::to_string),
            transport: None,
            command: None,
            endpoint_url: None,
            tools: None,
            capabilities: Some(
                plugin
                    .capabilities
                    .iter()
                    .map(|cap| cap.to_string())
                    .collect(),
            ),
            tags: None,
            raw_skill_url: None,
            markdown_body: None,
            docs_url: plugin.docs_url.map(str::to_string),
            mcp_app_spec: None,
            not_connected: super::connected::missing_in(plugin),
        });
    }
    for mcp in CURATED_MCP_CATALOG {
        let google = mcp.slug.contains("firebase")
            || mcp.slug.contains("gcp")
            || mcp.slug.contains("chrome");
        items.push(LiveMarketplaceItem {
            id: format!("curated-mcp-{}", mcp.slug),
            kind: "mcp".to_string(),
            slug: mcp.slug.to_string(),
            name: mcp.name.to_string(),
            publisher: if google {
                "google".to_string()
            } else {
                "modelcontextprotocol".to_string()
            },
            version: "MCP".to_string(),
            description: mcp.description.to_string(),
            source: if google {
                "google".to_string()
            } else {
                "mcp_market".to_string()
            },
            category: mcp.category.to_string(),
            live_from_registry: false,
            built_in: None,
            setup_required: None,
            secret_env_var: mcp.secret_env_var.map(str::to_string),
            companion_mcp_slug: None,
            transport: Some(mcp.transport.to_string()),
            command: mcp.default_command.map(str::to_string),
            endpoint_url: mcp.default_endpoint_url.map(str::to_string),
            tools: Some(mcp.tools.iter().map(|tool| tool.to_string()).collect()),
            capabilities: None,
            tags: None,
            raw_skill_url: None,
            markdown_body: None,
            docs_url: None,
            mcp_app_spec: mcp.mcp_app_spec.map(str::to_string),
            not_connected: None,
        });
    }
    for skill in CURATED_OFFICIAL_SKILLS_CATALOG {
        items.push(item_from_curated_skill(skill));
    }
    items
}

fn item_from_curated_skill(skill: &CuratedOfficialSkillItem) -> LiveMarketplaceItem {
    LiveMarketplaceItem {
        id: format!("curated-skill-{}", skill.slug),
        kind: "skill".to_string(),
        slug: skill.slug.to_string(),
        name: skill.name.to_string(),
        publisher: skill.publisher.to_string(),
        version: "SKILL.md".to_string(),
        description: skill.description.to_string(),
        source: "skills_market".to_string(),
        category: skill.source.to_string(),
        live_from_registry: false,
        built_in: None,
        setup_required: None,
        secret_env_var: None,
        companion_mcp_slug: None,
        transport: None,
        command: None,
        endpoint_url: None,
        tools: None,
        capabilities: None,
        tags: Some(skill.tags.iter().map(|tag| tag.to_string()).collect()),
        raw_skill_url: skill.raw_url.map(str::to_string),
        markdown_body: Some(skill.markdown_body.to_string()),
        docs_url: skill.docs_url.map(str::to_string),
        mcp_app_spec: None,
        not_connected: None,
    }
}

/// Node `matchesSource`, branch by branch.
fn matches_source(item: &LiveMarketplaceItem, source: &str) -> bool {
    match source {
        "all" => true,
        "skills_market" => item.kind == "skill",
        "mcp_market" => item.kind == "mcp" || item.source == "mcp_market",
        "anthropic" => {
            item.source == "anthropic" || (item.kind == "skill" && item.category == "anthropic")
        }
        "openai" => item.source == "openai" || (item.kind == "skill" && item.category == "openai"),
        "google" => {
            item.source == "google"
                || item.publisher == "google"
                || (item.kind == "skill" && item.category == "google")
        }
        "antigravity" => {
            item.source == "antigravity"
                || item.publisher == "antigravity"
                || (item.kind == "skill" && item.category == "antigravity")
        }
        "open_vsx" => item.source == "open_vsx",
        _ => true,
    }
}

/// The empty-body fallback template of the install route.
fn fallback_skill_markdown(name: &str, description: &str) -> String {
    format!("# {name}\n\n{description}\n")
}

// ---------------------------------------------------------------------------
// Registry response mapping (pure)
// ---------------------------------------------------------------------------

fn map_mcp_registry_payload(payload: &Value) -> Vec<LiveMarketplaceItem> {
    let Some(servers) = payload.get("servers").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut seen: HashSet<String> = HashSet::new();
    let mut items = Vec::new();
    for row in servers {
        let srv = row
            .get("server")
            .filter(|value| !value.is_null())
            .unwrap_or(row);
        let raw_name = payload_str(srv, "name").unwrap_or("").trim();
        if raw_name.is_empty() {
            continue;
        }
        let slug = sanitize_slug(&raw_name.replace('/', "-"));
        if !seen.insert(slug.clone()) {
            continue;
        }
        let npm_pkg = srv
            .get("packages")
            .and_then(Value::as_array)
            .and_then(|packages| {
                packages.iter().find(|pkg| {
                    payload_str(pkg, "registryType") == Some("npm")
                        && payload_str(pkg, "identifier")
                            .is_some_and(|identifier| !identifier.is_empty())
                })
            });
        let remote = srv
            .get("remotes")
            .and_then(Value::as_array)
            .and_then(|remotes| {
                remotes.iter().find(|entry| {
                    payload_str(entry, "url").is_some_and(|url| url.starts_with("https://"))
                })
            });
        let transport = if remote.is_some() { "http" } else { "stdio" };
        let command = npm_pkg
            .and_then(|pkg| payload_str(pkg, "identifier"))
            .map(|identifier| format!("npx -y {identifier}"));
        let endpoint_url = remote
            .and_then(|entry| payload_str(entry, "url"))
            .map(str::to_string);
        let parts: Vec<&str> = raw_name.split('/').collect();
        let (publisher, display_name) = if parts.len() > 1 {
            (parts[0].to_string(), parts[1..].join("/"))
        } else {
            ("mcp-registry".to_string(), raw_name.to_string())
        };
        items.push(LiveMarketplaceItem {
            id: format!("live-mcp-{slug}"),
            kind: "mcp".to_string(),
            slug,
            name: display_name,
            publisher,
            version: non_empty(payload_str(srv, "version"), "1.0.0"),
            description: trimmed_or(
                payload_str(srv, "description"),
                "Official Model Context Protocol server from registry.modelcontextprotocol.io.",
            ),
            source: "mcp_market".to_string(),
            category: "mcp".to_string(),
            live_from_registry: true,
            built_in: None,
            setup_required: None,
            secret_env_var: None,
            companion_mcp_slug: None,
            transport: Some(transport.to_string()),
            command,
            endpoint_url,
            tools: Some(Vec::new()),
            capabilities: None,
            tags: None,
            raw_skill_url: None,
            markdown_body: None,
            docs_url: Some(non_empty(
                srv.get("repository")
                    .and_then(|repo| payload_str(repo, "url")),
                "https://registry.modelcontextprotocol.io",
            )),
            mcp_app_spec: None,
            not_connected: None,
        });
    }
    items
}

fn map_open_vsx_payload(payload: &Value) -> Vec<LiveMarketplaceItem> {
    let Some(extensions) = payload.get("extensions").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut items = Vec::new();
    for ext in extensions {
        let ns = payload_str(ext, "namespace").unwrap_or("").trim();
        let name = payload_str(ext, "name").unwrap_or("").trim();
        if ns.is_empty() || name.is_empty() {
            continue;
        }
        let slug = sanitize_slug(&format!("{ns}-{name}"));
        // Node: `(ext.displayName || name).trim()`.
        let display = payload_str(ext, "displayName")
            .filter(|text| !text.is_empty())
            .map(|text| text.trim().to_string())
            .unwrap_or_else(|| name.to_string());
        items.push(LiveMarketplaceItem {
            id: format!("live-vsx-{slug}"),
            kind: "plugin".to_string(),
            slug,
            name: display,
            publisher: ns.to_string(),
            version: non_empty(payload_str(ext, "version"), "1.0.0"),
            description: trimmed_or(
                payload_str(ext, "description"),
                &format!("OpenVSX extension {ns}.{name}"),
            ),
            source: "open_vsx".to_string(),
            category: "language".to_string(),
            live_from_registry: true,
            built_in: None,
            setup_required: None,
            secret_env_var: None,
            companion_mcp_slug: None,
            transport: None,
            command: None,
            endpoint_url: None,
            tools: None,
            capabilities: Some(vec!["open_vsx_extension".to_string()]),
            tags: None,
            raw_skill_url: None,
            markdown_body: None,
            docs_url: Some(non_empty(
                payload_str(ext, "url"),
                &format!(
                    "https://open-vsx.org/extension/{}/{}",
                    encode_uri_component(ns),
                    encode_uri_component(name)
                ),
            )),
            mcp_app_spec: None,
            not_connected: Some(super::connected::OPEN_VSX.to_string()),
        });
    }
    items
}

/// A folder of a public repository where every directory is one skill.
struct SkillShelf {
    repo: &'static str,
    folder: &'static str,
    source: &'static str,
    maker: &'static str,
}

const SKILL_SHELVES: &[SkillShelf] = &[
    SkillShelf {
        repo: "anthropics/skills",
        folder: "skills",
        source: "anthropic",
        maker: "Anthropic",
    },
    // The ones OpenAI offers are one level down; the level above holds no skill at all.
    SkillShelf {
        repo: "openai/skills",
        folder: "skills/.curated",
        source: "openai",
        maker: "OpenAI",
    },
    SkillShelf {
        repo: "google-gemini/gemini-skills",
        folder: "skills",
        source: "google",
        maker: "Google",
    },
    SkillShelf {
        repo: "GoogleChrome/modern-web-guidance",
        folder: "skills",
        source: "google",
        maker: "Google",
    },
];

fn map_github_skills_payload(payload: &Value, from: &SkillShelf) -> Vec<LiveMarketplaceItem> {
    let Some(entries) = payload.as_array() else {
        return Vec::new();
    };
    let SkillShelf {
        repo,
        folder,
        source,
        maker,
    } = *from;
    let mut items = Vec::new();
    for entry in entries
        .iter()
        .filter(|entry| {
            payload_str(entry, "type") == Some("dir")
                && payload_str(entry, "name")
                    .is_some_and(|name| !name.is_empty() && !name.starts_with('.'))
        })
        .take(60)
    {
        let dir_name = payload_str(entry, "name").expect("filtered above");
        let slug = sanitize_slug(&format!("{source}-{dir_name}"));
        let pretty_name = dir_name
            .split(['-', '_'])
            .filter(|part| !part.is_empty())
            .map(|part| {
                let mut chars = part.chars();
                let first = chars.next().expect("non-empty part");
                let mut pretty: String = first.to_uppercase().collect();
                pretty.push_str(chars.as_str());
                pretty
            })
            .collect::<Vec<String>>()
            .join(" ");
        items.push(LiveMarketplaceItem {
            id: format!("live-skill-{slug}"),
            kind: "skill".to_string(),
            slug,
            name: format!("{pretty_name} ({})", maker),
            publisher: source.to_string(),
            version: "SKILL.md".to_string(),
            description: format!(
                "Official SKILL.md module from github.com/{repo}/tree/main/{folder}/{dir_name}."
            ),
            source: "skills_market".to_string(),
            category: source.to_string(),
            live_from_registry: true,
            built_in: None,
            setup_required: None,
            secret_env_var: None,
            companion_mcp_slug: None,
            transport: None,
            command: None,
            endpoint_url: None,
            tools: None,
            capabilities: None,
            tags: Some(vec![
                source.to_string(),
                "skill.md".to_string(),
                dir_name.to_string(),
            ]),
            raw_skill_url: Some(format!(
                "https://raw.githubusercontent.com/{repo}/main/{folder}/{}/SKILL.md",
                encode_uri_component(dir_name)
            )),
            markdown_body: None,
            docs_url: Some(non_empty(
                payload_str(entry, "html_url"),
                &format!(
                    "https://github.com/{repo}/tree/main/{folder}/{}",
                    encode_uri_component(dir_name)
                ),
            )),
            mcp_app_spec: None,
            not_connected: None,
        });
    }
    items
}

// ---------------------------------------------------------------------------
// Outbound fetches (SSRF-validated, Node timeouts and headers)
// ---------------------------------------------------------------------------

const MAX_BODY_BYTES: usize = 5 * 1024 * 1024;
const JSON_TIMEOUT_MS: u64 = 5500;
const GITHUB_TIMEOUT_MS: u64 = 4500;
const RAW_SKILL_TIMEOUT_MS: u64 = 5000;

pub(super) fn http_client() -> Option<Client> {
    Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .ok()
}

async fn fetch_text_inner(
    client: &Client,
    url: &str,
    accept: &str,
    timeout_ms: u64,
) -> Option<String> {
    let (checked_url, _resolved) = validate_and_resolve_external_url(url, allow_private_from_env())
        .await
        .ok()?;
    let accept_value = reqwest::header::HeaderValue::from_str(accept).ok()?;
    let mut response = client
        .get(checked_url.as_str())
        .header(ACCEPT, accept_value)
        .header(USER_AGENT, "Kepler-Agent-Workspace/1.0")
        .timeout(Duration::from_millis(timeout_ms))
        .send()
        .await
        .ok()?;
    if !response.status().is_success() {
        return None;
    }
    let mut bytes: Vec<u8> = Vec::new();
    loop {
        match response.chunk().await {
            Ok(Some(chunk)) => {
                if bytes.len() + chunk.len() > MAX_BODY_BYTES {
                    return None;
                }
                bytes.extend_from_slice(&chunk);
            }
            Ok(None) => break,
            Err(_) => return None,
        }
    }
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// Node fetch with an abort timeout, plus the store SSRF policy. Every
/// failure (DNS, validation, HTTP status, body cap, timeout, invalid
/// UTF-8 JSON) collapses to `None`, exactly Node's `null`.
async fn fetch_text(
    client: Option<&Client>,
    url: &str,
    accept: &str,
    timeout_ms: u64,
) -> Option<String> {
    let client = client?;
    tokio::time::timeout(
        Duration::from_millis(timeout_ms),
        fetch_text_inner(client, url, accept, timeout_ms),
    )
    .await
    .ok()
    .flatten()
}

async fn fetch_json(client: Option<&Client>, url: &str, timeout_ms: u64) -> Option<Value> {
    let text = fetch_text(client, url, "application/json", timeout_ms).await?;
    serde_json::from_str(&text).ok()
}

/// Node `fetchTrustedRawSkillMarkdown`: trusted gate again, 5000 ms,
/// blank bodies rejected, text capped at 24000 chars.
pub(super) async fn fetch_trusted_raw_skill_markdown(
    client: Option<&Client>,
    raw_url: &str,
) -> Option<String> {
    if !is_trusted_raw_skill_url(raw_url) {
        return None;
    }
    let text = fetch_text(
        client,
        raw_url.trim(),
        "text/plain, text/markdown",
        RAW_SKILL_TIMEOUT_MS,
    )
    .await?;
    if text.trim().is_empty() {
        return None;
    }
    Some(text.chars().take(24000).collect())
}

fn mcp_registry_url(query: &str, limit: usize) -> String {
    let mut url = Url::parse("https://registry.modelcontextprotocol.io/v0.1/servers")
        .expect("static registry URL parses");
    let q = query.trim();
    {
        let mut pairs = url.query_pairs_mut();
        pairs.append_pair("limit", &limit.clamp(6, 40).to_string());
        if !q.is_empty() {
            pairs.append_pair("search", q);
        }
    }
    url.to_string()
}

fn open_vsx_url(query: &str, limit: usize) -> String {
    let mut url =
        Url::parse("https://open-vsx.org/api/-/search").expect("static registry URL parses");
    let q = query.trim();
    let q = if q.is_empty() { "typescript" } else { q };
    {
        let mut pairs = url.query_pairs_mut();
        pairs.append_pair("query", q);
        pairs.append_pair("size", &limit.clamp(6, 30).to_string());
    }
    url.to_string()
}

async fn fetch_official_mcp_registry(
    client: Option<&Client>,
    query: &str,
    limit: usize,
) -> Vec<LiveMarketplaceItem> {
    let url = mcp_registry_url(query, limit);
    match fetch_json(client, &url, JSON_TIMEOUT_MS).await {
        Some(payload) => map_mcp_registry_payload(&payload),
        None => Vec::new(),
    }
}

async fn fetch_open_vsx_registry(
    client: Option<&Client>,
    query: &str,
    limit: usize,
) -> Vec<LiveMarketplaceItem> {
    let url = open_vsx_url(query, limit);
    match fetch_json(client, &url, JSON_TIMEOUT_MS).await {
        Some(payload) => map_open_vsx_payload(&payload),
        None => Vec::new(),
    }
}

async fn fetch_official_github_skills(
    client: Option<&Client>,
    from: &'static SkillShelf,
) -> Vec<LiveMarketplaceItem> {
    let SkillShelf { repo, folder, .. } = from;
    let url = format!("https://api.github.com/repos/{repo}/contents/{folder}");
    match fetch_json(client, &url, GITHUB_TIMEOUT_MS).await {
        Some(payload) => map_github_skills_payload(&payload, from),
        None => Vec::new(),
    }
}

/// Node `searchUnifiedOfficialMarketplace` after the route coercions.
async fn search_unified_official_marketplace(
    client: Option<&Client>,
    source: &str,
    query: &str,
    live: bool,
) -> MarketplaceSearchResponse {
    let query = query.trim();
    let curated = build_curated_marketplace_items();
    let mut live_buckets: Vec<LiveMarketplaceItem> = Vec::new();
    let mut live_registry_reachable = false;

    if live {
        type ItemsFuture = Pin<Box<dyn Future<Output = Vec<LiveMarketplaceItem>> + Send>>;
        let mut tasks: Vec<ItemsFuture> = Vec::new();
        if source == "all" || source == "mcp_market" {
            let owned_client = client.cloned();
            let owned_query = query.to_string();
            tasks.push(Box::pin(async move {
                fetch_official_mcp_registry(owned_client.as_ref(), &owned_query, 20).await
            }));
        }
        if source == "open_vsx" || (source == "all" && query.chars().count() >= 2) {
            let owned_client = client.cloned();
            let owned_query = if query.is_empty() {
                "typescript".to_string()
            } else {
                query.to_string()
            };
            tasks.push(Box::pin(async move {
                fetch_open_vsx_registry(owned_client.as_ref(), &owned_query, 14).await
            }));
        }
        for shelf in SKILL_SHELVES {
            if source == "skills_market" || source == shelf.source {
                let owned_client = client.cloned();
                tasks.push(Box::pin(async move {
                    fetch_official_github_skills(owned_client.as_ref(), shelf).await
                }));
            }
        }
        for bucket in futures::future::join_all(tasks).await {
            if !bucket.is_empty() {
                live_registry_reachable = true;
                live_buckets.extend(bucket);
            }
        }
    }

    let mut seen: HashSet<String> = HashSet::new();
    let q_lower = query.to_lowercase();
    let mut items: Vec<LiveMarketplaceItem> = Vec::new();
    for item in curated.into_iter().chain(live_buckets) {
        if !seen.insert(format!("{}:{}", item.kind, item.slug)) {
            continue;
        }
        if !matches_source(&item, source) {
            continue;
        }
        if !q_lower.is_empty() {
            let mut haystack = format!(
                "{} {} {} {} {}",
                item.name, item.slug, item.publisher, item.description, item.category
            );
            for extra in item
                .tags
                .iter()
                .flatten()
                .chain(item.tools.iter().flatten())
                .chain(item.capabilities.iter().flatten())
            {
                haystack.push(' ');
                haystack.push_str(extra);
            }
            // Word by word: "code review" must find `code-review` and "reviews the code".
            let haystack = haystack.to_lowercase();
            if !q_lower
                .split_whitespace()
                .all(|word| haystack.contains(word))
            {
                continue;
            }
        }
        items.push(item);
        if items.len() >= 120 {
            break;
        }
    }

    MarketplaceSearchResponse {
        source: source.to_string(),
        query: query.to_string(),
        live_registry_reachable,
        items,
    }
}

// ---------------------------------------------------------------------------
// Handlers
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize, IntoParams)]
pub struct MarketplaceSearchParams {
    pub source: Option<String>,
    pub q: Option<String>,
    pub live: Option<String>,
}

#[utoipa::path(
    get,
    path = "/api/v1/store/marketplace/search",
    tag = "store",
    params(MarketplaceSearchParams),
    responses(
        (status = 200, description = "Unified marketplace search over curated and live registries", body = MarketplaceSearchResponse),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn search_marketplace(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(params): Query<MarketplaceSearchParams>,
) -> Response {
    let _context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    let source = coerce_market_source(&query_str(params.source, 32));
    let query = query_str(params.q.clone(), 120);
    let live = coerce_live(params.live.as_deref());
    let client = http_client();
    let result = search_unified_official_marketplace(client.as_ref(), source, &query, live).await;
    Json(result).into_response()
}

pub(super) fn content_sha256_hex(text: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(text.as_bytes());
    format!("{:x}", hasher.finalize())
}

#[utoipa::path(
    post,
    path = "/api/v1/store/marketplace/install-skill",
    tag = "store",
    request_body(content = serde_json::Value, description = "Fields: `slug`, `rawSkillUrl`, `name`, `description`, `tags`, `markdownBody`, `publisher`."),
    responses(
        (status = 201, description = "Marketplace skill installed", body = MarketplaceInstallResponse),
        (status = 200, description = "Marketplace skill already installed", body = MarketplaceInstallResponse),
        (status = 400, description = "Validation error", body = crate::api::auth::NodeErrorBody),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn install_marketplace_skill(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    // Node `requirePerm('docs:write', 'store')`.
    if let Err(response) = require_docs_write(context.role) {
        return response;
    }
    let organization_id = context.organization.id;

    let raw_slug = str_port(body.get("slug"), 80);
    let curated = if raw_slug.is_empty() {
        None
    } else {
        CURATED_OFFICIAL_SKILLS_CATALOG
            .iter()
            .find(|item| item.slug == raw_slug)
    };
    let raw_skill_url_input = str_port(body.get("rawSkillUrl"), 360);
    let raw_skill_url = if !raw_skill_url_input.is_empty() {
        raw_skill_url_input
    } else {
        curated
            .and_then(|item| item.raw_url)
            .unwrap_or_default()
            .to_string()
    };
    let name_input = str_port(body.get("name"), 140);
    let name = if !name_input.is_empty() {
        name_input
    } else {
        curated
            .map(|item| item.name.to_string())
            .unwrap_or_default()
    };
    let slug_source = if !raw_slug.is_empty() {
        raw_slug.clone()
    } else if let Some(item) = curated {
        item.slug.to_string()
    } else {
        name.clone()
    };
    let slug = slugify(&slug_source);
    let description_input = str_port(body.get("description"), 600);
    let description = if !description_input.is_empty() {
        description_input
    } else {
        curated
            .map(|item| item.description.to_string())
            .unwrap_or_else(|| "Official marketplace SKILL.md module".to_string())
    };
    // Node's finalTags only feed the AgentSkill category, which has no
    // Rust column; the tags themselves are dropped with it.
    let _final_tags = {
        let tags = str_arr(body.get("tags"), 12, 32);
        if tags.is_empty() {
            curated
                .map(|item| item.tags.iter().map(|tag| tag.to_string()).collect())
                .unwrap_or_else(|| vec!["marketplace".to_string()])
        } else {
            tags
        }
    };

    if name.chars().count() < 2 || slug.is_empty() {
        return node_error(StatusCode::BAD_REQUEST, "Skill name and slug are required");
    }

    let markdown_input = str_port(body.get("markdownBody"), 24000);
    let mut markdown_body = if !markdown_input.is_empty() {
        markdown_input
    } else {
        curated
            .map(|item| item.markdown_body.to_string())
            .unwrap_or_default()
    };
    let mut fetched_live = false;
    if !raw_skill_url.is_empty() {
        if !is_trusted_raw_skill_url(&raw_skill_url) {
            return node_error(
                StatusCode::BAD_REQUEST,
                "Untrusted SKILL.md origin. Only official Anthropic, OpenAI, Google, and MCP GitHub repositories are permitted.",
            );
        }
        let client = http_client();
        if let Some(live_md) =
            fetch_trusted_raw_skill_markdown(client.as_ref(), &raw_skill_url).await
        {
            markdown_body = live_md;
            fetched_live = true;
        }
    }
    if markdown_body.trim().is_empty() {
        markdown_body = fallback_skill_markdown(&name, &description);
    }

    let publisher_input = str_port(body.get("publisher"), 80);
    let owner = if !publisher_input.is_empty() {
        publisher_input
    } else {
        curated
            .map(|item| item.publisher.to_string())
            .unwrap_or_else(|| context.user.email.clone())
    };

    let existing = match state.skills.find_by_slug(organization_id, &slug).await {
        Ok(existing) => existing,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let already_installed = existing.is_some();
    // Node's reinstall path keeps the existing name, version and
    // compatibility; only body, description and approval change.
    let (record_name, record_version, compatible_clis, model_invocable, record_id, created_at) =
        match &existing {
            Some(record) => (
                record.name.clone(),
                record.version.clone(),
                record.compatible_clis.clone(),
                record.model_invocable,
                record.id,
                record.created_at,
            ),
            None => (
                name.clone(),
                "1.0.0".to_string(),
                ["kepler", "antigravity", "claude-code", "codex"]
                    .iter()
                    .map(|cli| cli.to_string())
                    .collect(),
                true,
                Uuid::new_v4(),
                Utc::now(),
            ),
        };
    let source_repo = if !raw_skill_url.is_empty() {
        Some(raw_skill_url.clone())
    } else {
        curated.and_then(|item| item.docs_url).map(str::to_string)
    };
    let record = SkillRecord {
        id: record_id,
        slug: slug.clone(),
        name: record_name,
        description: description.clone(),
        version: record_version,
        content_sha256: content_sha256_hex(&markdown_body),
        body: markdown_body,
        compatible_clis,
        provenance: SkillProvenance {
            author: owner,
            license: "unknown".to_string(),
            source_repo,
            source_commit: None,
        },
        permissions: SkillPermissions::default(),
        // Node `trustStatus: 'approved'`.
        review_status: ReviewStatus::Reviewed,
        enabled: true,
        model_invocable,
        created_at,
    };
    let dto = match state.skills.upsert_skill(organization_id, &record).await {
        Ok(dto) => dto,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    // The conflict update in `upsert_skill` does not touch review status
    // or enabled, so approval is applied explicitly (also covers a
    // reinstall of a previously imported skill, as Node approves it).
    match state
        .skills
        .review_skill(organization_id, record_id, true, true, false)
        .await
    {
        Ok(true) => {}
        Ok(false) => {
            return ApiError::internal(anyhow::anyhow!("skill disappeared during install"))
                .into_response();
        }
        Err(error) => return ApiError::internal(error).into_response(),
    }

    if already_installed {
        return Json(MarketplaceInstallResponse {
            skill: dto,
            fetched_live,
            already_installed: Some(true),
        })
        .into_response();
    }
    crate::audit::audit_best_effort(
        &state.db,
        organization_id,
        crate::audit::NewAudit {
            actor_user_id: Some(context.user.id),
            actor_email: context.user.email.clone(),
            actor_role: context.role.as_str().to_string(),
            action: "store:skill_install".to_string(),
            resource_type: "agent_skill".to_string(),
            resource_id: Some(dto.id.to_string()),
            outcome: "success",
            details: format!(
                "Installed marketplace SKILL.md \"{}\" (liveFetch={})",
                record.name, fetched_live
            ),
        },
    )
    .await;
    (
        StatusCode::CREATED,
        Json(MarketplaceInstallResponse {
            skill: dto,
            fetched_live,
            already_installed: None,
        }),
    )
        .into_response()
}

#[derive(Debug, Deserialize, IntoParams)]
pub struct DesktopToolsParams {
    pub search: Option<String>,
}

/// A plain https address: no password inside, no `{placeholder}` to fill.
fn plain_https(value: Option<&str>) -> Option<String> {
    let text = value.filter(|text| text.len() <= 2048 && !text.contains('{'))?;
    let url = Url::parse(text).ok()?;
    let plain = url.scheme() == "https" && url.username().is_empty() && url.password().is_none();
    plain.then(|| url.to_string())
}

fn cut(text: &str, max_chars: usize) -> String {
    text.chars().take(max_chars).collect()
}

/// The active servers of the official registry, under the name the registry gives them.
fn registry_entries(payload: &Value) -> Vec<DesktopMcpRegistryItem> {
    let rows = payload["servers"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    rows.iter()
        .filter(|row| {
            row["_meta"]["io.modelcontextprotocol.registry/official"]["status"] == "active"
        })
        .filter_map(|row| {
            let server = &row["server"];
            let remote = server["remotes"].as_array().and_then(|remotes| {
                remotes
                    .iter()
                    .filter(|remote| remote["type"] == "streamable-http")
                    .find_map(|remote| plain_https(remote["url"].as_str()))
            });
            Some(DesktopMcpRegistryItem {
                name: cut(server["name"].as_str()?, 256),
                version: cut(server["version"].as_str()?, 80),
                description: cut(server["description"].as_str()?, 600),
                source: plain_https(server["repository"]["url"].as_str()),
                remote,
            })
        })
        .collect()
}

/// The extensions under their own name: it is what installing one asks for.
fn extension_entries(payload: &Value) -> Vec<DesktopOpenVsxItem> {
    let plain = |text: &str| {
        text.len() <= 100
            && text.starts_with(|c: char| c.is_ascii_alphanumeric())
            && text.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
    };
    let rows = payload["extensions"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    rows.iter()
        .filter_map(|row| {
            let (namespace, name) = (row["namespace"].as_str()?, row["name"].as_str()?);
            let version = row["version"].as_str().filter(|text| text.len() <= 80)?;
            (plain(namespace) && plain(name)).then(|| DesktopOpenVsxItem {
                namespace: namespace.to_string(),
                name: name.to_string(),
                version: version.to_string(),
                title: cut(row["displayName"].as_str().unwrap_or(name), 160),
                description: cut(row["description"].as_str().unwrap_or_default(), 500),
            })
        })
        .collect()
}

#[utoipa::path(
    get,
    path = "/api/v1/desktop/tools/mcp-registry",
    tag = "store",
    params(DesktopToolsParams),
    responses(
        (status = 200, description = "Official MCP registry servers for the desktop tools view", body = DesktopMcpRegistryResponse),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 502, description = "The registry did not answer", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn desktop_mcp_registry(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(params): Query<DesktopToolsParams>,
) -> Response {
    if let Err(response) = auth_or_node_error(&state, &headers).await {
        return response;
    }
    let mut url = Url::parse(&mcp_registry_url(&query_str(params.search, 120), 20))
        .expect("static registry URL parses");
    url.query_pairs_mut().append_pair("version", "latest");
    let client = http_client();
    match fetch_json(client.as_ref(), url.as_str(), JSON_TIMEOUT_MS).await {
        Some(payload) => Json(DesktopMcpRegistryResponse {
            entries: registry_entries(&payload),
        })
        .into_response(),
        None => node_error(
            StatusCode::BAD_GATEWAY,
            "The MCP Registry did not answer. Try again in a moment.",
        ),
    }
}

#[utoipa::path(
    get,
    path = "/api/v1/desktop/tools/open-vsx",
    tag = "store",
    params(DesktopToolsParams),
    responses(
        (status = 200, description = "Open VSX extensions for the desktop tools view", body = DesktopOpenVsxResponse),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 502, description = "The catalogue did not answer", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn desktop_open_vsx(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(params): Query<DesktopToolsParams>,
) -> Response {
    if let Err(response) = auth_or_node_error(&state, &headers).await {
        return response;
    }
    let url = open_vsx_url(&query_str(params.search, 100), 20);
    let client = http_client();
    match fetch_json(client.as_ref(), &url, JSON_TIMEOUT_MS).await {
        Some(payload) => Json(DesktopOpenVsxResponse {
            entries: extension_entries(&payload),
        })
        .into_response(),
        None => node_error(
            StatusCode::BAD_GATEWAY,
            "Open VSX did not answer. Try again in a moment.",
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store_core::catalog::WORKSPACE_GATE_PLUGIN_SLUGS;
    use serde_json::json;

    fn plain_item(
        kind: &str,
        source: &str,
        category: &str,
        publisher: &str,
    ) -> LiveMarketplaceItem {
        LiveMarketplaceItem {
            id: "x".to_string(),
            kind: kind.to_string(),
            slug: "x".to_string(),
            name: "X".to_string(),
            publisher: publisher.to_string(),
            version: "1".to_string(),
            description: "d".to_string(),
            source: source.to_string(),
            category: category.to_string(),
            live_from_registry: false,
            built_in: None,
            setup_required: None,
            secret_env_var: None,
            companion_mcp_slug: None,
            transport: None,
            command: None,
            endpoint_url: None,
            tools: None,
            capabilities: None,
            tags: None,
            raw_skill_url: None,
            markdown_body: None,
            docs_url: None,
            mcp_app_spec: None,
            not_connected: None,
        }
    }

    #[test]
    fn what_can_be_installed_has_something_behind_it() {
        let mut items = build_curated_marketplace_items();
        items.extend(map_open_vsx_payload(&json!({
            "extensions": [{ "namespace": "acme", "name": "colours" }]
        })));
        let offered =
            |item: &&LiveMarketplaceItem| item.kind == "plugin" && item.not_connected.is_none();
        for item in items.iter().filter(offered) {
            let server = item.companion_mcp_slug.as_deref().is_some_and(|slug| {
                items
                    .iter()
                    .any(|other| other.kind == "mcp" && other.slug == slug)
            });
            let check = WORKSPACE_GATE_PLUGIN_SLUGS.contains(&item.slug.as_str());
            let ours = crate::plugins::is_own(&item.slug)
                || crate::project_checks::is_check(&item.slug)
                || crate::store_core::skill_packs::pack_of(&item.slug).is_some();
            assert!(
                server || check || ours,
                "{} is offered and does nothing",
                item.slug
            );
        }
        let waiting = items.iter().filter(|item| item.not_connected.is_some());
        assert_eq!(
            waiting.count(),
            12,
            "eleven of the catalogue and the extension"
        );
    }

    #[test]
    fn the_registries_answer_with_the_names_the_page_reads() {
        let active = serde_json::json!({ "io.modelcontextprotocol.registry/official": { "status": "active" } });
        let servers = registry_entries(&serde_json::json!({ "servers": [
            { "server": { "name": "io.acme/files", "version": "1.2.0", "description": "Files.",
                "repository": { "url": "https://github.com/acme/files" },
                "remotes": [{ "type": "sse", "url": "https://acme.test/sse" },
                    { "type": "streamable-http", "url": "https://{tenant}.acme.test/mcp" },
                    { "type": "streamable-http", "url": "https://acme.test/mcp" }] }, "_meta": active },
            { "server": { "name": "io.acme/old", "version": "1.0.0", "description": "Gone." },
                "_meta": { "io.modelcontextprotocol.registry/official": { "status": "deleted" } } },
        ] }));
        assert_eq!(
            serde_json::to_value(servers).unwrap(),
            serde_json::json!([{ "name": "io.acme/files", "version": "1.2.0", "description": "Files.",
                "source": "https://github.com/acme/files", "remote": "https://acme.test/mcp" }])
        );

        let extensions = extension_entries(&serde_json::json!({ "extensions": [
            { "namespace": "Acme", "name": "Colours", "version": "2.0.1", "displayName": "All the colours" },
            { "namespace": "../etc", "name": "x", "version": "1.0.0" },
        ] }));
        assert_eq!(
            serde_json::to_value(extensions).unwrap(),
            serde_json::json!([{ "namespace": "Acme", "name": "Colours", "version": "2.0.1",
                "title": "All the colours", "description": "" }])
        );
    }

    #[test]
    fn trusted_raw_skill_url_table() {
        for url in [
            "https://raw.githubusercontent.com/anthropics/skills/main/skills/mcp-builder/SKILL.md",
            "https://raw.githubusercontent.com/openai/skills/main/skills/x/SKILL.md",
            "https://raw.githubusercontent.com/google-gemini/gemini-cli/main/x.md",
            "https://raw.githubusercontent.com/modelcontextprotocol/servers/main/x.md",
            "  https://raw.githubusercontent.com/anthropics/skills/main/x.md  ",
        ] {
            assert!(is_trusted_raw_skill_url(url), "{url}");
        }
        for url in [
            "",
            "http://raw.githubusercontent.com/anthropics/skills/main/x.md",
            "HTTPS://raw.githubusercontent.com/anthropics/skills/main/x.md",
            "https://raw.githubusercontent.com/anthropics/skills@evil/main/x.md",
            "https://raw.githubusercontent.com/anthropics/skills/../secret.md",
            "https://raw.githubusercontent.com/anthropics/skills.evil.com/main/x.md",
            "https://raw.githubusercontent.com/anthropic/skills/main/x.md",
            "https://github.com/anthropics/skills/main/x.md",
            "https://example.com/SKILL.md",
        ] {
            assert!(!is_trusted_raw_skill_url(url), "{url}");
        }
    }

    #[test]
    fn source_and_live_coercions_match_node() {
        for source in VALID_MARKET_SOURCES {
            assert_eq!(coerce_market_source(source), source);
        }
        assert_eq!(coerce_market_source("bogus"), "all");
        assert_eq!(coerce_market_source(""), "all");
        assert_eq!(coerce_market_source("ALL"), "all");
        assert_eq!(coerce_market_source("anthropic "), "all");

        assert!(coerce_live(None));
        assert!(!coerce_live(Some("false")));
        assert!(coerce_live(Some("False")));
        assert!(coerce_live(Some("0")));
        assert!(coerce_live(Some("")));
        assert!(coerce_live(Some(" false")));

        assert_eq!(query_str(None, 120), "");
        assert_eq!(query_str(Some("  padded  ".to_string()), 120), "padded");
        assert_eq!(query_str(Some("a".repeat(150)), 120).chars().count(), 120);
    }

    #[test]
    fn matches_source_table() {
        let skill = plain_item("skill", "skills_market", "anthropic", "anthropic");
        assert!(matches_source(&skill, "all"));
        assert!(matches_source(&skill, "skills_market"));
        assert!(matches_source(&skill, "anthropic"));
        assert!(!matches_source(&skill, "openai"));
        assert!(!matches_source(&skill, "open_vsx"));

        let mcp = plain_item("mcp", "mcp_market", "code", "modelcontextprotocol");
        assert!(matches_source(&mcp, "mcp_market"));
        assert!(!matches_source(&mcp, "skills_market"));
        // A plugin carrying the mcp_market source also matches, by source.
        let plugin = plain_item("plugin", "mcp_market", "api", "modelcontextprotocol");
        assert!(matches_source(&plugin, "mcp_market"));

        let vsx = plain_item("plugin", "open_vsx", "language", "redhat");
        assert!(matches_source(&vsx, "open_vsx"));
        assert!(!matches_source(&vsx, "mcp_market"));

        let google_skill = plain_item("skill", "skills_market", "google", "google");
        assert!(matches_source(&google_skill, "google"));
        assert!(!matches_source(&google_skill, "anthropic"));

        let antigravity = plain_item("plugin", "antigravity", "design", "antigravity");
        assert!(matches_source(&antigravity, "antigravity"));
        assert!(!matches_source(&antigravity, "google"));
    }

    #[test]
    fn slug_and_encoding_tables() {
        assert_eq!(sanitize_slug("Foo/Bar Baz!"), "foo-bar-baz");
        assert_eq!(sanitize_slug("a..b__c-d"), "a..b__c-d");
        assert_eq!(sanitize_slug("!!!"), "item");
        assert_eq!(sanitize_slug("   "), "item");
        assert_eq!(sanitize_slug("--UP--"), "up");
        assert_eq!(sanitize_slug(&"a".repeat(80)).chars().count(), 64);

        assert_eq!(encode_uri_component("a b"), "a%20b");
        assert_eq!(encode_uri_component("a/b"), "a%2Fb");
        assert_eq!(encode_uri_component("!'()*~-._"), "!'()*~-._");
        assert_eq!(encode_uri_component("caf\u{e9}"), "caf%C3%A9");
    }

    #[test]
    fn registry_url_builders_clamp_and_default() {
        let url = mcp_registry_url("  files  ", 2);
        assert!(
            url.starts_with("https://registry.modelcontextprotocol.io/v0.1/servers?"),
            "{url}"
        );
        assert!(url.contains("limit=6"), "{url}");
        assert!(url.contains("search=files"), "{url}");
        let url = mcp_registry_url("", 100);
        assert!(url.contains("limit=40"), "{url}");
        assert!(!url.contains("search="), "{url}");

        let url = open_vsx_url("", 100);
        assert!(url.contains("query=typescript"), "{url}");
        assert!(url.contains("size=30"), "{url}");
        let url = open_vsx_url("rust", 3);
        assert!(url.contains("query=rust"), "{url}");
        assert!(url.contains("size=6"), "{url}");
    }

    #[test]
    fn mcp_registry_mapping_matches_node() {
        let payload = json!({
            "servers": [
                {
                    "server": {
                        "name": "io.github.acme/files-mcp",
                        "description": "  Files tools  ",
                        "version": "2.1.0",
                        "repository": { "url": "https://github.com/acme/files" },
                        "packages": [
                            { "registryType": "pypi", "identifier": "acme-files" },
                            { "registryType": "npm", "identifier": "@acme/files-mcp" }
                        ],
                        "remotes": [{ "type": "http", "url": "http://insecure.example.com" }]
                    }
                },
                {
                    "name": "solo-server",
                    "remotes": [{ "type": "http", "url": "https://solo.example.com/mcp" }]
                },
                { "server": { "name": "io.github.acme/files-mcp" } },
                { "server": { "description": "nameless" } },
                "not-an-object"
            ]
        });
        let items = map_mcp_registry_payload(&payload);
        assert_eq!(items.len(), 2);
        let first = &items[0];
        assert_eq!(first.id, "live-mcp-io.github.acme-files-mcp");
        assert_eq!(first.kind, "mcp");
        assert_eq!(first.name, "files-mcp");
        assert_eq!(first.publisher, "io.github.acme");
        assert_eq!(first.version, "2.1.0");
        assert_eq!(first.description, "Files tools");
        assert_eq!(first.transport.as_deref(), Some("stdio"));
        assert_eq!(first.command.as_deref(), Some("npx -y @acme/files-mcp"));
        assert!(first.endpoint_url.is_none());
        assert_eq!(first.tools, Some(Vec::new()));
        assert_eq!(
            first.docs_url.as_deref(),
            Some("https://github.com/acme/files")
        );

        let second = &items[1];
        assert_eq!(second.publisher, "mcp-registry");
        assert_eq!(second.name, "solo-server");
        assert_eq!(second.version, "1.0.0");
        assert_eq!(
            second.description,
            "Official Model Context Protocol server from registry.modelcontextprotocol.io."
        );
        assert_eq!(second.transport.as_deref(), Some("http"));
        assert_eq!(
            second.endpoint_url.as_deref(),
            Some("https://solo.example.com/mcp")
        );
        assert_eq!(
            second.docs_url.as_deref(),
            Some("https://registry.modelcontextprotocol.io")
        );

        assert!(map_mcp_registry_payload(&json!({})).is_empty());
        assert!(map_mcp_registry_payload(&json!({ "servers": "nope" })).is_empty());
    }

    #[test]
    fn open_vsx_mapping_matches_node() {
        let payload = json!({
            "extensions": [
                {
                    "namespace": "red hat",
                    "name": "java",
                    "displayName": "  Java Language Support  ",
                    "version": "",
                    "description": "   ",
                    "url": ""
                },
                { "namespace": "", "name": "skip-me" },
                { "namespace": "ms", "name": "python", "version": "2024.1" }
            ]
        });
        let items = map_open_vsx_payload(&payload);
        assert_eq!(items.len(), 2);
        let first = &items[0];
        assert_eq!(first.id, "live-vsx-red-hat-java");
        assert_eq!(first.kind, "plugin");
        assert_eq!(first.name, "Java Language Support");
        assert_eq!(first.publisher, "red hat");
        assert_eq!(first.version, "1.0.0");
        assert_eq!(first.description, "OpenVSX extension red hat.java");
        assert_eq!(first.source, "open_vsx");
        assert_eq!(first.category, "language");
        assert_eq!(
            first.capabilities,
            Some(vec!["open_vsx_extension".to_string()])
        );
        assert_eq!(
            first.docs_url.as_deref(),
            Some("https://open-vsx.org/extension/red%20hat/java")
        );
        assert_eq!(items[1].name, "python");
        assert_eq!(items[1].version, "2024.1");
        assert_eq!(items[1].description, "OpenVSX extension ms.python");

        assert!(map_open_vsx_payload(&json!({ "extensions": 3 })).is_empty());
    }

    #[test]
    fn github_skills_mapping_matches_node() {
        let payload = json!([
            { "name": "mcp-builder", "type": "dir", "html_url": "https://github.com/anthropics/skills/tree/main/skills/mcp-builder" },
            { "name": ".hidden", "type": "dir" },
            { "name": "a_file.md", "type": "file" },
            { "name": "web_app-testing", "type": "dir" },
            { "type": "dir" }
        ]);
        let items = map_github_skills_payload(&payload, &SKILL_SHELVES[0]);
        assert_eq!(items.len(), 2);
        let first = &items[0];
        assert_eq!(first.id, "live-skill-anthropic-mcp-builder");
        assert_eq!(first.kind, "skill");
        assert_eq!(first.name, "Mcp Builder (Anthropic)");
        assert_eq!(first.publisher, "anthropic");
        assert_eq!(first.version, "SKILL.md");
        assert_eq!(
            first.description,
            "Official SKILL.md module from github.com/anthropics/skills/tree/main/skills/mcp-builder."
        );
        assert_eq!(first.source, "skills_market");
        assert_eq!(first.category, "anthropic");
        assert_eq!(
            first.tags,
            Some(vec![
                "anthropic".to_string(),
                "skill.md".to_string(),
                "mcp-builder".to_string()
            ])
        );
        assert_eq!(
            first.raw_skill_url.as_deref(),
            Some("https://raw.githubusercontent.com/anthropics/skills/main/skills/mcp-builder/SKILL.md")
        );
        assert_eq!(items[1].name, "Web App Testing (Anthropic)");
        assert_eq!(
            items[1].docs_url.as_deref(),
            Some("https://github.com/anthropics/skills/tree/main/skills/web_app-testing")
        );

        let openai = map_github_skills_payload(
            &json!([{ "name": "my skill", "type": "dir" }]),
            &SKILL_SHELVES[1],
        );
        assert_eq!(openai[0].name, "My skill (OpenAI)");
        assert_eq!(
            openai[0].raw_skill_url.as_deref(),
            Some("https://raw.githubusercontent.com/openai/skills/main/skills/.curated/my%20skill/SKILL.md")
        );
        assert!(map_github_skills_payload(&json!({}), &SKILL_SHELVES[1]).is_empty());
    }

    #[test]
    fn curated_items_match_node_shape() {
        let items = build_curated_marketplace_items();
        assert_eq!(items.len(), 39 + 21 + 10);

        let firebase_plugin = items
            .iter()
            .find(|item| item.id == "curated-plg-firebase")
            .expect("firebase plugin");
        assert_eq!(firebase_plugin.source, "google");

        let cloudflare_plugin = items
            .iter()
            .find(|item| item.id == "curated-plg-cloudflare")
            .expect("cloudflare plugin");
        assert_eq!(cloudflare_plugin.source, "antigravity");

        let firebase_mcp = items
            .iter()
            .find(|item| item.id == "curated-mcp-firebase-mcp")
            .expect("firebase mcp");
        assert_eq!(firebase_mcp.publisher, "google");
        assert_eq!(firebase_mcp.source, "google");
        assert_eq!(firebase_mcp.version, "MCP");

        let github_mcp = items
            .iter()
            .find(|item| item.id == "curated-mcp-github-mcp")
            .expect("github mcp");
        assert_eq!(github_mcp.publisher, "modelcontextprotocol");
        assert_eq!(github_mcp.source, "mcp_market");

        let skill = items
            .iter()
            .find(|item| item.slug == "anthropic-mcp-builder" && item.kind == "skill")
            .expect("curated skill");
        assert_eq!(skill.id, "curated-skill-anthropic-mcp-builder");
        assert_eq!(skill.source, "skills_market");
        assert_eq!(skill.category, "anthropic");
        assert_eq!(skill.version, "SKILL.md");
        assert!(!skill.live_from_registry);
        let raw = skill.raw_skill_url.as_deref().expect("raw url");
        assert!(is_trusted_raw_skill_url(raw), "{raw}");
        assert!(skill
            .markdown_body
            .as_deref()
            .is_some_and(|body| body.contains("MCP Server Builder")));
    }

    #[test]
    fn fallback_template_matches_node() {
        assert_eq!(
            fallback_skill_markdown("My Skill", "Does things."),
            "# My Skill\n\nDoes things.\n"
        );
    }

    #[tokio::test]
    async fn offline_search_returns_only_curated_items() {
        let result = search_unified_official_marketplace(None, "all", "", false).await;
        assert_eq!(result.source, "all");
        assert!(!result.live_registry_reachable);
        assert_eq!(result.items.len(), 70);
        assert!(result.items.iter().all(|item| !item.live_from_registry));

        // The words count, not the phrase.
        let words = search_unified_official_marketplace(None, "all", "builder MCP", false).await;
        assert!(words
            .items
            .iter()
            .any(|item| item.slug == "anthropic-mcp-builder"));

        let filtered =
            search_unified_official_marketplace(None, "anthropic", "mcp-builder", false).await;
        assert!(filtered
            .items
            .iter()
            .any(|item| item.slug == "anthropic-mcp-builder"));
        assert!(filtered.items.iter().all(|item| {
            item.source == "anthropic" || (item.kind == "skill" && item.category == "anthropic")
        }));
    }
}
