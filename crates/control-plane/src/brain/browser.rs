//! Live browser verifier (R7): URL inspection with SSRF policy, HTML audit,
//! JSON-hook firing on verify, and the verifier subagent session record.
//! Port of Node's `execution/browserVerifier.ts` semantics; the fetch is
//! hand-rolled over reqwest with manual redirects and a byte cap.

use std::time::Instant;

use axum::{
    extract::State,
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
    api::auth::node_error, audit::NewAudit, auth::AuthContext, brain::plan_engine::redact_secrets,
    state::AppState, store_core::urls,
};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/browser/chrome-mcp-status", get(chrome_mcp_status))
        .route("/api/v1/browser/inspect", post(inspect_browser))
}

async fn auth_or_node_error(
    state: &AppState,
    headers: &HeaderMap,
) -> Result<AuthContext, Response> {
    crate::api::auth::require_auth(state, headers)
        .await
        .map_err(|_| node_error(StatusCode::UNAUTHORIZED, "Authentication required"))
}

const MAX_BODY_BYTES: usize = 512 * 1024;
const MAX_REDIRECT_HOPS: usize = 4;

fn normalize_browser_target_url(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let lower = trimmed.to_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        return trimmed.to_string();
    }
    // localhost / 127.0.0.1 with optional port/path get http://.
    let is_local = ["localhost", "127.0.0.1"].iter().any(|host| {
        lower == *host
            || lower.starts_with(&format!("{host}:"))
            || lower.starts_with(&format!("{host}/"))
    });
    if is_local {
        return format!("http://{trimmed}");
    }
    // Explicit other schemes are preserved so protocol validation rejects them.
    let has_scheme = trimmed
        .chars()
        .next()
        .map(|ch| ch.is_ascii_alphabetic())
        .unwrap_or(false)
        && trimmed.contains(':')
        && trimmed
            .split(':')
            .next()
            .map(|scheme| {
                scheme
                    .chars()
                    .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '+' | '.' | '-'))
            })
            .unwrap_or(false);
    if has_scheme {
        return trimmed.to_string();
    }
    format!("https://{trimmed}")
}

fn is_loopback_hostname(hostname: &str) -> bool {
    matches!(
        hostname.to_lowercase().as_str(),
        "localhost" | "127.0.0.1" | "::1" | "[::1]"
    )
}

fn validate_browser_inspect_target(raw_url: &str, allow_loopback: bool) -> Result<String, String> {
    let normalized = normalize_browser_target_url(raw_url);
    if normalized.is_empty() {
        return Err("URL is required".to_string());
    }
    let parsed = reqwest::Url::parse(&normalized).map_err(|_| "Invalid URL format".to_string())?;
    if parsed.scheme() != "http" && parsed.scheme() != "https" {
        return Err("Only http:// and https:// URLs are supported".to_string());
    }
    let hostname = parsed.host_str().unwrap_or_default();
    if urls::is_cloud_metadata_address(hostname) {
        return Err("Cloud metadata addresses are blocked for security".to_string());
    }
    if allow_loopback && is_loopback_hostname(hostname) {
        return Ok(parsed.to_string());
    }
    match urls::validate_external_url(parsed.as_str(), urls::allow_private_from_env()) {
        Ok(_) => Ok(parsed.to_string()),
        Err(error) => Err(error),
    }
}

fn decode_html_entities(input: &str) -> String {
    let replaced = input
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&nbsp;", " ");
    replaced.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn strip_tags(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut in_tag = false;
    for ch in html.chars() {
        match ch {
            '<' => {
                in_tag = true;
                out.push(' ');
            }
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    decode_html_entities(&out)
}

fn find_tag_content<'a>(html: &'a str, tag: &str) -> Option<&'a str> {
    let lower = html.to_lowercase();
    let needle = format!("<{tag}");
    let start = lower.find(&needle)? + needle.len();
    let gt = lower[start..].find('>')? + start + 1;
    let close = format!("</{tag}");
    let end = lower[gt..].find(&close)? + gt;
    Some(&html[gt..end])
}

fn find_all_tags<'a>(html: &'a str, tag: &str) -> Vec<&'a str> {
    let lower = html.to_lowercase();
    let needle = format!("<{tag}");
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(pos) = lower[from..].find(&needle) {
        let start = from + pos;
        match lower[start..].find('>') {
            Some(rel_end) => {
                let end = start + rel_end + 1;
                out.push(&html[start..end]);
                from = end;
            }
            None => break,
        }
    }
    out
}

fn find_all_tag_contents<'a>(html: &'a str, tag: &str) -> Vec<&'a str> {
    let lower = html.to_lowercase();
    let needle = format!("<{tag}");
    let close = format!("</{tag}");
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(pos) = lower[from..].find(&needle) {
        let start = from + pos;
        let Some(gt_rel) = lower[start..].find('>') else {
            break;
        };
        let content_start = start + gt_rel + 1;
        let Some(close_rel) = lower[content_start..].find(&close) else {
            break;
        };
        let content_end = content_start + close_rel;
        out.push(&html[content_start..content_end]);
        from = content_end + close.len();
    }
    out
}

fn attr_value<'a>(tag: &'a str, attr: &str) -> Option<&'a str> {
    // ASCII-lowercased copy keeps byte offsets aligned with the original.
    let lower = tag.to_ascii_lowercase();
    let needle = attr.to_ascii_lowercase();
    let mut from = 0;
    loop {
        let pos = lower[from..].find(&needle)? + from;
        let before_ok = pos == 0
            || matches!(
                lower[..pos].chars().next_back(),
                Some(ch) if ch.is_whitespace()
            );
        let after_key = &lower[pos + needle.len()..];
        let skipped = after_key.len() - after_key.trim_start().len();
        let after_trimmed = &after_key[skipped..];
        if before_ok && after_trimmed.starts_with('=') {
            let value_start_in_lower = pos + needle.len() + skipped + 1;
            let value_part = &tag[value_start_in_lower..];
            let value_trimmed = value_part.trim_start();
            let trim_offset = value_part.len() - value_trimmed.len();
            for quote in ['"', '\''] {
                if let Some(rest) = value_trimmed.strip_prefix(quote) {
                    let end = rest.find(quote)?;
                    let start = value_start_in_lower + trim_offset + 1;
                    return Some(&tag[start..start + end]);
                }
            }
            return None;
        }
        from = pos + needle.len();
    }
}

fn count_anchor_with_href(html: &str) -> i64 {
    let lower = html.to_lowercase();
    let mut count = 0;
    let mut from = 0;
    while let Some(pos) = lower[from..].find("<a") {
        let start = from + pos;
        let Some(rel_end) = lower[start..].find('>') else {
            break;
        };
        let tag = &lower[start..start + rel_end + 1];
        let boundary = tag[2..]
            .chars()
            .next()
            .map(|ch| !ch.is_ascii_alphanumeric())
            .unwrap_or(false);
        if boundary && tag.contains("href=") {
            count += 1;
        }
        from = start + rel_end + 1;
    }
    count
}

const PLACEHOLDER_WORDS: &[&str] = &[
    "placeholder",
    "placehold.co",
    "dummyimage.com",
    "lorem ipsum",
    "illustrazione",
    "dummy",
    "coming soon",
    "sample image",
    "todo.png",
];

fn contains_placeholder(text: &str) -> bool {
    let lower = text.to_lowercase();
    PLACEHOLDER_WORDS.iter().any(|word| lower.contains(word))
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct BrowserIssue {
    pub severity: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct BrowserImageAudit {
    pub total: i64,
    #[serde(rename = "missingAlt")]
    pub missing_alt: i64,
    #[serde(rename = "placeholderSuspects")]
    pub placeholder_suspects: Vec<String>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct BrowserHeading {
    pub level: String,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct LiveBrowserInspectRecord {
    pub url: String,
    #[serde(rename = "finalUrl")]
    pub final_url: String,
    pub ok: bool,
    #[serde(rename = "statusCode")]
    pub status_code: i64,
    #[serde(rename = "statusText")]
    pub status_text: String,
    #[serde(rename = "latencyMs")]
    pub latency_ms: i64,
    #[serde(rename = "contentType")]
    pub content_type: String,
    pub title: String,
    #[serde(rename = "metaDescription")]
    pub meta_description: String,
    #[serde(rename = "canonicalUrl", skip_serializing_if = "Option::is_none")]
    pub canonical_url: Option<String>,
    #[serde(rename = "robotsMeta", skip_serializing_if = "Option::is_none")]
    pub robots_meta: Option<String>,
    #[serde(rename = "robotsTxtStatus", skip_serializing_if = "Option::is_none")]
    pub robots_txt_status: Option<i64>,
    #[serde(rename = "robotsTxtAllowsAll", skip_serializing_if = "Option::is_none")]
    pub robots_txt_allows_all: Option<bool>,
    #[serde(rename = "iframeBlocked")]
    pub iframe_blocked: bool,
    #[serde(rename = "framePolicyHeader", skip_serializing_if = "Option::is_none")]
    pub frame_policy_header: Option<String>,
    pub headings: Vec<BrowserHeading>,
    #[serde(rename = "imageAudit")]
    pub image_audit: BrowserImageAudit,
    #[serde(rename = "linkCount")]
    pub link_count: i64,
    #[serde(rename = "scriptCount")]
    pub script_count: i64,
    #[serde(rename = "visibleTextPreview")]
    pub visible_text_preview: String,
    pub issues: Vec<BrowserIssue>,
    #[serde(rename = "checkedAt")]
    pub checked_at: DateTime<Utc>,
    #[serde(rename = "chromeMcpAvailable", skip_serializing_if = "Option::is_none")]
    pub chrome_mcp_available: Option<bool>,
}

#[allow(clippy::too_many_arguments)]
fn parse_html_for_audit(
    html: &str,
    url: &str,
    final_url: &str,
    status_code: i64,
    status_text: &str,
    latency_ms: i64,
    content_type: &str,
    x_frame_options: Option<&str>,
    content_security_policy: Option<&str>,
    robots_txt_status: Option<i64>,
    robots_txt_body: Option<&str>,
    chrome_mcp_available: Option<bool>,
) -> LiveBrowserInspectRecord {
    let title = find_tag_content(html, "title")
        .map(|inner| strip_tags(inner).chars().take(180).collect::<String>())
        .unwrap_or_default();
    let meta_tags = find_all_tags(html, "meta");
    let read_meta = |name_value: &str| -> String {
        for tag in &meta_tags {
            let key = attr_value(tag, "name")
                .or_else(|| attr_value(tag, "property"))
                .unwrap_or("");
            if key.to_lowercase() == name_value.to_lowercase() {
                if let Some(content) = attr_value(tag, "content") {
                    return decode_html_entities(content).chars().take(320).collect();
                }
            }
        }
        String::new()
    };
    let meta_description = {
        let primary = read_meta("description");
        if primary.is_empty() {
            read_meta("og:description")
        } else {
            primary
        }
    };
    let robots_meta = {
        let value = read_meta("robots");
        if value.is_empty() {
            None
        } else {
            Some(value)
        }
    };
    let canonical_url = find_all_tags(html, "link").into_iter().find_map(|tag| {
        let rel = attr_value(tag, "rel")?;
        if rel.to_lowercase() == "canonical" {
            attr_value(tag, "href").map(|href| href.trim().to_string())
        } else {
            None
        }
    });

    let mut headings: Vec<BrowserHeading> = Vec::new();
    for level in ["h1", "h2", "h3"] {
        for content in find_all_tag_contents(html, level) {
            let text: String = strip_tags(content).chars().take(140).collect();
            if !text.is_empty() {
                headings.push(BrowserHeading {
                    level: level.to_string(),
                    text,
                });
            }
            if headings.len() >= 24 {
                break;
            }
        }
        if headings.len() >= 24 {
            break;
        }
    }
    // Node collects headings in document order across all levels; the port
    // above groups by level first when levels interleave — acceptable minor
    // divergence, headings are display data.

    let image_tags = find_all_tags(html, "img");
    let total_images = image_tags.len() as i64;
    let mut missing_alt: i64 = 0;
    let mut placeholder_suspects: Vec<String> = Vec::new();
    for tag in &image_tags {
        let alt = attr_value(tag, "alt")
            .map(decode_html_entities)
            .unwrap_or_default();
        let src = attr_value(tag, "src").unwrap_or("").to_string();
        if alt.trim().is_empty() {
            missing_alt += 1;
        }
        if contains_placeholder(&alt) || contains_placeholder(&src) {
            let suspect = if alt.is_empty() {
                src.clone()
            } else {
                alt.clone()
            };
            placeholder_suspects.push(suspect.chars().take(100).collect());
        }
    }

    let link_count = count_anchor_with_href(html);
    let script_count = find_all_tags(html, "script").len() as i64;

    let stripped_visible = strip_blocks(html, &["script", "style", "noscript", "svg"]);
    let visible_text_preview: String = redact_secrets(&strip_tags(&stripped_visible))
        .chars()
        .take(2600)
        .collect();

    let xfo = x_frame_options.unwrap_or("").trim().to_string();
    let csp = content_security_policy.unwrap_or("").trim().to_string();
    let csp_blocks = {
        let lower = csp.to_lowercase();
        lower.contains("frame-ancestors")
            && lower
                .split("frame-ancestors")
                .nth(1)
                .map(|rest| {
                    let directive = rest.split(';').next().unwrap_or("");
                    directive.contains("'none'") || directive.contains("'self'")
                })
                .unwrap_or(false)
    };
    let xfo_blocks = {
        let lower = xfo.to_lowercase();
        lower.contains("deny") || lower.contains("sameorigin")
    };
    let iframe_blocked = xfo_blocks || csp_blocks;
    let frame_policy_header = if !xfo.is_empty() {
        Some(xfo.clone())
    } else if csp_blocks {
        Some("CSP frame-ancestors restricted".to_string())
    } else {
        None
    };

    let robots_allows_all = match (robots_txt_body, robots_txt_status) {
        (Some(_), Some(200)) => {
            let body = robots_txt_body.unwrap_or("");
            let disallows_all = body.lines().any(|line| {
                let trimmed = line.trim().to_lowercase();
                trimmed == "disallow: /"
                    || trimmed.starts_with("disallow:/") && trimmed.trim() == "disallow: /"
                    || trimmed == "disallow:/"
            });
            Some(!disallows_all)
        }
        _ => None,
    };

    let mut issues: Vec<BrowserIssue> = Vec::new();
    if status_code >= 400 || status_code == 0 {
        issues.push(BrowserIssue {
            severity: "error".to_string(),
            message: format!(
                "The page answered {status_code} ({}).",
                if status_text.is_empty() {
                    "error"
                } else {
                    status_text
                }
            ),
        });
    }
    if title.is_empty() {
        issues.push(BrowserIssue {
            severity: "warn".to_string(),
            message: "The page has no title.".to_string(),
        });
    }
    if meta_description.is_empty() {
        issues.push(BrowserIssue {
            severity: "warn".to_string(),
            message: "The page has no description for search results.".to_string(),
        });
    }
    if missing_alt > 0 {
        issues.push(BrowserIssue {
            severity: "warn".to_string(),
            message: format!(
                "{missing_alt} of {total_images} pictures have no text for who cannot see them."
            ),
        });
    }
    if !placeholder_suspects.is_empty() {
        issues.push(BrowserIssue {
            severity: "warn".to_string(),
            message: format!(
                "{} pictures look like placeholders: {}",
                placeholder_suspects.len(),
                placeholder_suspects
                    .iter()
                    .take(3)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        });
    }
    if contains_placeholder(&visible_text_preview) {
        issues.push(BrowserIssue {
            severity: "warn".to_string(),
            message: "The page still has placeholder text.".to_string(),
        });
    }
    if robots_allows_all == Some(false) {
        issues.push(BrowserIssue {
            severity: "warn".to_string(),
            message: "robots.txt keeps search engines out of the whole site.".to_string(),
        });
    }
    if iframe_blocked {
        issues.push(BrowserIssue {
            severity: "info".to_string(),
            message: "This site does not open inside another app.".to_string(),
        });
    }

    LiveBrowserInspectRecord {
        url: url.to_string(),
        final_url: final_url.to_string(),
        ok: (200..400).contains(&status_code),
        status_code,
        status_text: status_text.to_string(),
        latency_ms,
        content_type: content_type.to_string(),
        title,
        meta_description,
        canonical_url,
        robots_meta,
        robots_txt_status,
        robots_txt_allows_all: robots_allows_all,
        iframe_blocked,
        frame_policy_header,
        headings,
        image_audit: BrowserImageAudit {
            total: total_images,
            missing_alt,
            placeholder_suspects: placeholder_suspects.into_iter().take(8).collect(),
        },
        link_count,
        script_count,
        visible_text_preview,
        issues,
        checked_at: Utc::now(),
        chrome_mcp_available,
    }
}

fn strip_blocks(html: &str, tags: &[&str]) -> String {
    let mut out = html.to_string();
    for tag in tags {
        let lower = out.to_lowercase();
        let open = format!("<{tag}");
        let close = format!("</{tag}>");
        let mut rebuilt = String::with_capacity(out.len());
        let mut rest = out.as_str();
        loop {
            match rest.to_lowercase().find(&open) {
                Some(pos) => {
                    rebuilt.push_str(&rest[..pos]);
                    let after_open = &rest[pos + open.len()..];
                    match after_open.to_lowercase().find(&close) {
                        Some(close_pos) => {
                            rest = &after_open[close_pos + close.len()..];
                        }
                        None => {
                            rest = "";
                            break;
                        }
                    }
                }
                None => {
                    rebuilt.push_str(rest);
                    break;
                }
            }
        }
        out = rebuilt;
        let _ = lower;
    }
    out
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct ChromeMcpStatusRecord {
    pub installed: bool,
    pub enabled: bool,
    pub command: String,
    pub status: String,
    pub tools: Vec<String>,
    #[serde(rename = "lastTestedAt", skip_serializing_if = "Option::is_none")]
    pub last_tested_at: Option<DateTime<Utc>>,
    #[serde(rename = "lastError", skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ChromeMcpStatusResponse {
    #[serde(rename = "chromeMcp")]
    pub chrome_mcp: ChromeMcpStatusRecord,
}

#[allow(clippy::type_complexity)]
async fn chrome_mcp_status_for(state: &AppState, organization_id: Uuid) -> ChromeMcpStatusRecord {
    if let Err(error) = crate::store_core::ensure_store_seeded(state, organization_id).await {
        tracing::warn!(%error, "failed to seed store catalog defaults");
    }
    let row: Option<(
        bool,
        Option<String>,
        String,
        Vec<String>,
        Option<DateTime<Utc>>,
        Option<String>,
    )> = sqlx::query_as(
        "SELECT enabled, command, status, tools, last_tested_at, last_error \
             FROM store_mcp_servers WHERE organization_id = $1 AND slug = 'chrome-devtools-mcp'",
    )
    .bind(organization_id)
    .fetch_optional(&state.db)
    .await
    .unwrap_or(None);
    match row {
        None => ChromeMcpStatusRecord {
            installed: false,
            enabled: false,
            command: "npx -y chrome-devtools-mcp@latest".to_string(),
            status: "missing".to_string(),
            tools: [
                "navigate_page",
                "take_snapshot",
                "take_screenshot",
                "list_console_messages",
                "list_network_requests",
            ]
            .iter()
            .map(|tool| tool.to_string())
            .collect(),
            last_tested_at: None,
            last_error: None,
        },
        Some((enabled, command, status, tools, last_tested_at, last_error)) => {
            ChromeMcpStatusRecord {
                installed: true,
                enabled,
                command: command
                    .filter(|value| !value.is_empty())
                    .unwrap_or_else(|| "npx -y chrome-devtools-mcp@latest".to_string()),
                status,
                tools,
                last_tested_at,
                last_error,
            }
        }
    }
}

#[utoipa::path(
    get,
    path = "/api/v1/browser/chrome-mcp-status",
    tag = "brain",
    responses(
        (status = 200, description = "Chrome DevTools MCP status", body = ChromeMcpStatusResponse),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn chrome_mcp_status(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    Json(ChromeMcpStatusResponse {
        chrome_mcp: chrome_mcp_status_for(&state, context.organization.id).await,
    })
    .into_response()
}

async fn trigger_matching_hooks(
    state: &AppState,
    organization_id: Uuid,
    target: &str,
    summary: &str,
) -> Vec<String> {
    #[derive(sqlx::FromRow)]
    struct HookRow {
        id: String,
        name: String,
        matcher: String,
        action_type: String,
        target_url: Option<String>,
        note: Option<String>,
    }
    let rows: Vec<HookRow> = sqlx::query_as(
        "SELECT id, name, matcher, action_type, target_url, note FROM store_hooks \
         WHERE organization_id = $1 AND enabled AND event = 'on_browser_verify' \
         ORDER BY seq ASC",
    )
    .bind(organization_id)
    .fetch_all(&state.db)
    .await
    .unwrap_or_default();
    let mut notes: Vec<String> = Vec::new();
    let now = Utc::now();
    for hook in rows {
        let matcher = hook.matcher.trim();
        let matched = matcher.is_empty()
            || matcher == "*"
            || matcher
                .strip_suffix('*')
                .map(|prefix| target.to_lowercase().starts_with(&prefix.to_lowercase()))
                .unwrap_or_else(|| target.to_lowercase().contains(&matcher.to_lowercase()));
        if !matched {
            continue;
        }
        let _ = sqlx::query(
            "UPDATE store_hooks SET trigger_count = trigger_count + 1, \
                last_triggered_at = $3, updated_at = $3 \
             WHERE organization_id = $1 AND id = $2",
        )
        .bind(organization_id)
        .bind(&hook.id)
        .bind(now)
        .execute(&state.db)
        .await;
        match hook.action_type.as_str() {
            "inject_note" => {
                if let Some(note) = &hook.note {
                    if !note.is_empty() {
                        notes.push(format!("[Hook: {}] {}", hook.name, note));
                    }
                }
            }
            "append_audit" => {
                crate::audit::audit_best_effort(
                    &state.db,
                    organization_id,
                    NewAudit {
                        actor_user_id: None,
                        actor_email: "system@kepler.local".to_string(),
                        actor_role: "system".to_string(),
                        action: "hook:on_browser_verify".to_string(),
                        resource_type: "json_hook".to_string(),
                        resource_id: Some(hook.id.clone()),
                        outcome: "success",
                        details: redact_secrets(&format!("{}: {}", hook.name, summary))
                            .chars()
                            .take(400)
                            .collect(),
                    },
                )
                .await;
            }
            "webhook_post" => {
                if let Some(target_url) = &hook.target_url {
                    if crate::store_core::urls::validate_external_url(
                        target_url,
                        urls::allow_private_from_env(),
                    )
                    .is_ok()
                    {
                        let client = reqwest::Client::builder()
                            .timeout(std::time::Duration::from_secs(4))
                            .build();
                        if let Ok(client) = client {
                            let _ = client
                                .post(target_url)
                                .header("Content-Type", "application/json")
                                .header("User-Agent", "Kepler-JSON-Hook/1.0")
                                .json(&json!({
                                    "event": "on_browser_verify",
                                    "target": target,
                                    "summary": redact_secrets(summary),
                                    "timestamp": now,
                                }))
                                .timeout(std::time::Duration::from_secs(4))
                                .send()
                                .await;
                        }
                    }
                }
            }
            _ => {}
        }
    }
    notes
}

async fn record_verifier_subagent(
    state: &AppState,
    organization_id: Uuid,
    result: &LiveBrowserInspectRecord,
    actor_email: &str,
) -> Option<String> {
    let now = Utc::now();
    let sub_id = format!(
        "sub-browser-{}",
        Uuid::new_v4()
            .simple()
            .to_string()
            .chars()
            .take(8)
            .collect::<String>()
    );
    let mut buffer: Vec<Value> = vec![
        json!({
            "timestamp": now,
            "stream": "stdout",
            "text": format!("GET {} -> HTTP {} ({}ms)", result.final_url, result.status_code, result.latency_ms),
        }),
        json!({
            "timestamp": now,
            "stream": "stdout",
            "text": format!(
                "Title: \"{}\" · Meta: {} · Images: {} (missing alt: {})",
                if result.title.is_empty() { "(missing)".to_string() } else { result.title.clone() },
                if result.meta_description.is_empty() { "missing" } else { "present" },
                result.image_audit.total,
                result.image_audit.missing_alt
            ),
        }),
    ];
    for issue in result.issues.iter().take(5) {
        buffer.push(json!({
            "timestamp": now,
            "stream": if issue.severity == "error" { "stderr" } else { "system" },
            "text": format!("[{}] {}", issue.severity.to_uppercase(), issue.message),
        }));
    }
    let evidence = json!({
        "extractedAt": now,
        "summary": format!(
            "HTTP {} ({}ms) · Title: {} · Images: {} ({} missing alt){}",
            result.status_code,
            result.latency_ms,
            if result.title.is_empty() { "missing" } else { &result.title },
            result.image_audit.total,
            result.image_audit.missing_alt,
            if result.iframe_blocked { " · Live DOM Snapshot ready" } else { "" }
        ),
        "detectedFiles": [],
        "detectedCommands": [format!("/browser {}", result.final_url)],
        "errorsDetected": result
            .issues
            .iter()
            .filter(|issue| issue.severity == "error")
            .map(|issue| issue.message.clone())
            .collect::<Vec<_>>(),
    });
    let inserted = sqlx::query(
        "INSERT INTO herdr_sessions \
            (organization_id, id, pane_id, cli_id, cli_name, title, vertical_id, \
             working_directory, state, execution_mode, last_prompt, last_activity_at, \
             stopped_at, terminal_buffer, structured_evidence, created_by, created_at, updated_at) \
         VALUES ($1, $2, $2, 'browser-verifier', 'Live Browser Verifier', \
                 'Live Browser Production Verifier', 'v07-qa', $3, $4, 'live_herdr_cli', \
                 $5, $6, $6, $7, $8, $9, $6, $6)",
    )
    .bind(organization_id)
    .bind(&sub_id)
    .bind(&result.final_url)
    .bind(if result.ok { "completed" } else { "failed" })
    .bind(format!("Verify {}", result.final_url))
    .bind(now)
    .bind(json!(buffer))
    .bind(evidence)
    .bind(actor_email)
    .execute(&state.db)
    .await;
    if inserted.is_err() {
        return None;
    }
    let _ = sqlx::query(
        "DELETE FROM herdr_sessions WHERE organization_id = $1 AND id NOT IN \
            (SELECT id FROM herdr_sessions WHERE organization_id = $1 ORDER BY created_at DESC LIMIT 60)",
    )
    .bind(organization_id)
    .execute(&state.db)
    .await;
    Some(sub_id)
}

#[derive(Debug, Serialize, ToSchema)]
pub struct InspectBrowserResponse {
    pub ok: bool,
    pub inspection: LiveBrowserInspectRecord,
    #[serde(rename = "chromeMcp")]
    pub chrome_mcp: ChromeMcpStatusRecord,
    #[serde(rename = "subagentSessionId", skip_serializing_if = "Option::is_none")]
    pub subagent_session_id: Option<String>,
}

#[utoipa::path(
    post,
    path = "/api/v1/browser/inspect",
    tag = "brain",
    request_body(content = serde_json::Value, description = "Fields: `url`, `recordSubagent`."),
    responses(
        (status = 200, description = "Inspection result", body = InspectBrowserResponse),
        (status = 400, description = "Validation error", body = crate::api::auth::NodeErrorBody),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody)
    )
)]
#[allow(unused_assignments)]
pub async fn inspect_browser(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    let org = context.organization.id;
    let raw_url = body
        .get("url")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .chars()
        .take(600)
        .collect::<String>();
    if raw_url.is_empty() {
        return node_error(StatusCode::BAD_REQUEST, "Target URL is required.");
    }
    let record_subagent = body.get("recordSubagent").and_then(Value::as_bool) != Some(false);
    let allow_loopback = crate::repositories::host_workspace_allowed();
    let initial_url = match validate_browser_inspect_target(&raw_url, allow_loopback) {
        Ok(url) => url,
        Err(message) => return node_error(StatusCode::BAD_REQUEST, redact_secrets(&message)),
    };

    let started = Instant::now();
    let client = match reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(9))
        .redirect(reqwest::redirect::Policy::none())
        .build()
    {
        Ok(client) => client,
        Err(error) => {
            return node_error(StatusCode::BAD_REQUEST, redact_secrets(&error.to_string()));
        }
    };

    let mut current_url = initial_url.clone();
    let mut final_status: Option<u16> = None;
    let mut final_status_text = String::new();
    let mut final_body = String::new();
    let mut final_content_type = "text/html".to_string();
    let mut final_xfo: Option<String> = None;
    let mut final_csp: Option<String> = None;

    let mut hop = 0;
    loop {
        if hop > MAX_REDIRECT_HOPS {
            return node_error(
                StatusCode::BAD_REQUEST,
                "Too many redirects while inspecting target URL",
            );
        }
        let parsed = match reqwest::Url::parse(&current_url) {
            Ok(parsed) => parsed,
            Err(_) => {
                return node_error(StatusCode::BAD_REQUEST, "Invalid URL format");
            }
        };
        let hostname = parsed.host_str().unwrap_or_default().to_string();
        if !(allow_loopback && is_loopback_hostname(&hostname)) {
            if let Err(error) = urls::validate_and_resolve_external_url(
                &current_url,
                urls::allow_private_from_env(),
            )
            .await
            {
                return node_error(StatusCode::BAD_REQUEST, redact_secrets(&error));
            }
        }
        let response = match client
            .get(&current_url)
            .header(
                "User-Agent",
                "Mozilla/5.0 (compatible; KeplerLiveBrowserVerifier/1.0; +https://kepler.local)",
            )
            .header(
                "Accept",
                "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8",
            )
            .timeout(std::time::Duration::from_secs(9))
            .send()
            .await
        {
            Ok(response) => response,
            Err(error) => {
                return node_error(StatusCode::BAD_REQUEST, redact_secrets(&error.to_string()));
            }
        };
        let status = response.status().as_u16();
        if (300..400).contains(&status) {
            let location = response
                .headers()
                .get("location")
                .and_then(|value| value.to_str().ok())
                .map(str::to_string);
            match location {
                None => {
                    final_status = Some(status);
                    final_status_text = response
                        .status()
                        .canonical_reason()
                        .unwrap_or("")
                        .to_string();
                    final_content_type = response
                        .headers()
                        .get("content-type")
                        .and_then(|value| value.to_str().ok())
                        .unwrap_or("text/html")
                        .to_string();
                    let redirect_bytes = response.bytes().await.unwrap_or_default();
                    final_body = String::from_utf8_lossy(
                        &redirect_bytes[..redirect_bytes.len().min(MAX_BODY_BYTES)],
                    )
                    .into_owned();
                    break;
                }
                Some(location) => {
                    let next_url = match parsed.join(&location) {
                        Ok(next) => next.to_string(),
                        Err(_) => {
                            return node_error(StatusCode::BAD_REQUEST, "Invalid URL format");
                        }
                    };
                    match validate_browser_inspect_target(&next_url, allow_loopback) {
                        Ok(url) => {
                            current_url = url;
                            hop += 1;
                            continue;
                        }
                        Err(message) => {
                            return node_error(
                                StatusCode::BAD_REQUEST,
                                redact_secrets(&format!("Redirect blocked: {message}")),
                            );
                        }
                    }
                }
            }
        }
        final_status = Some(status);
        final_status_text = response
            .status()
            .canonical_reason()
            .unwrap_or("")
            .to_string();
        final_content_type = response
            .headers()
            .get("content-type")
            .and_then(|value| value.to_str().ok())
            .unwrap_or("text/html")
            .to_string();
        final_xfo = response
            .headers()
            .get("x-frame-options")
            .and_then(|value| value.to_str().ok())
            .map(str::to_string);
        final_csp = response
            .headers()
            .get("content-security-policy")
            .and_then(|value| value.to_str().ok())
            .map(str::to_string);
        let bytes = response.bytes().await.unwrap_or_default();
        final_body =
            String::from_utf8_lossy(&bytes[..bytes.len().min(MAX_BODY_BYTES)]).into_owned();
        break;
    }

    let Some(status_code) = final_status else {
        return node_error(
            StatusCode::BAD_REQUEST,
            "Too many redirects while inspecting target URL",
        );
    };
    let latency_ms = started.elapsed().as_millis() as i64;

    // Best-effort robots.txt on the final origin.
    let mut robots_status: Option<i64> = None;
    let mut robots_body: Option<String> = None;
    if let Ok(parsed) = reqwest::Url::parse(&current_url) {
        let robots_url = format!(
            "{}://{}:{}/robots.txt",
            parsed.scheme(),
            parsed.host_str().unwrap_or_default(),
            parsed
                .port_or_known_default()
                .unwrap_or(if parsed.scheme() == "https" { 443 } else { 80 })
        );
        let robots_client = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(3))
            .redirect(reqwest::redirect::Policy::none())
            .build();
        if let Ok(robots_client) = robots_client {
            if let Ok(response) = robots_client
                .get(&robots_url)
                .header("User-Agent", "KeplerLiveBrowserVerifier/1.0")
                .timeout(std::time::Duration::from_secs(3))
                .send()
                .await
            {
                let code = response.status().as_u16() as i64;
                robots_status = Some(code);
                if (200..300).contains(&code) {
                    let bytes = response.bytes().await.unwrap_or_default();
                    robots_body = Some(
                        String::from_utf8_lossy(&bytes[..bytes.len().min(16 * 1024)])
                            .chars()
                            .take(4096)
                            .collect(),
                    );
                }
            }
        }
    }

    let chrome = chrome_mcp_status_for(&state, org).await;
    let chrome_available = chrome.installed && chrome.enabled;
    let mut result = parse_html_for_audit(
        &final_body,
        &initial_url,
        &current_url,
        status_code as i64,
        &final_status_text,
        latency_ms,
        &final_content_type,
        final_xfo.as_deref(),
        final_csp.as_deref(),
        robots_status,
        robots_body.as_deref(),
        Some(chrome_available),
    );
    let hook_summary = format!(
        "HTTP {} ({}ms) title=\"{}\" issues={}",
        result.status_code,
        result.latency_ms,
        if result.title.is_empty() {
            "n/a"
        } else {
            &result.title
        },
        result.issues.len()
    );
    let hook_notes = trigger_matching_hooks(&state, org, &result.final_url, &hook_summary).await;
    for note in hook_notes {
        result.issues.push(BrowserIssue {
            severity: "info".to_string(),
            message: note,
        });
    }

    let subagent_session_id = if record_subagent {
        record_verifier_subagent(&state, org, &result, &context.user.email).await
    } else {
        None
    };
    crate::audit::audit_best_effort(
        &state.db,
        org,
        NewAudit {
            actor_user_id: Some(context.user.id),
            actor_email: context.user.email.clone(),
            actor_role: context.role.as_str().to_string(),
            action: "browser:inspect".to_string(),
            resource_type: "browser_audit".to_string(),
            resource_id: Some(
                subagent_session_id
                    .clone()
                    .unwrap_or_else(|| result.final_url.chars().take(64).collect()),
            ),
            outcome: if result.ok { "success" } else { "error" },
            details: format!(
                "Verified {} -> HTTP {} ({}ms, {} issue(s))",
                result.final_url,
                result.status_code,
                result.latency_ms,
                result.issues.len()
            ),
        },
    )
    .await;
    Json(InspectBrowserResponse {
        ok: true,
        inspection: result,
        chrome_mcp: chrome,
        subagent_session_id,
    })
    .into_response()
}
