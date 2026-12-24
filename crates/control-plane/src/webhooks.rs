//! Pre-auth webhook receivers: GitHub and EROS (Node `api.ts` parity).
//!
//! Both routes are registered ahead of the authenticated merges in
//! `api/mod.rs` and listed in `is_open_to_viewers`, so no bearer session is
//! ever required or consulted: the HMAC-SHA256 signature over the raw body
//! is the only credential. Fail closed, exactly like Node: a missing or
//! blank secret answers 503, a missing or invalid signature answers 401
//! with a denied audit entry, and both keep Node's response strings.
//!
//! The Node store is one workspace; the control plane is multi-organization
//! and a webhook carries no session, so effects are scoped by the
//! organizations that own the matched rows (repositories by full name,
//! herdr sessions by branch or PR number). Audit entries are appended once
//! per affected organization. When no row matches (unknown repository,
//! `ping`, every EROS event, every rejected signature) the audit falls back
//! to the oldest organization, which is the workspace a single-organization
//! deployment was claimed into; with no organization at all the audit is
//! skipped and the response is unchanged.
//!
//! Node's `projectIndexes` stale marking maps onto `knowledge_repositories`:
//! a knowledge row goes stale when it belongs to the matched repository's
//! project and its name equals the repository full name or its tail, or its
//! root path equals the repository local path.
//!
//! Deviations from the Node handlers, all of them outside persisted state:
//! the outbound Slack/Linear operational alert on a failed check run is not
//! dispatched (Node fires it and discards the result; the session buffer
//! sync it accompanies is ported), a malformed JSON body under a valid
//! signature parses as an empty object instead of failing in the JSON
//! middleware, an oversized body gets axum's plain 413 instead of the
//! express error page, herdr `updated_at` is bumped like every other Rust
//! session write, and a merged-PR lesson's internal `created_by` is the
//! session creator (or project owner, or the organization's first writer)
//! because the scoped store requires a real user row; the visible author
//! stays `webhook@github.internal` as in Node. Portfolio signals are only
//! persisted when a repository row matched, since `portfolio_signals`
//! requires an owning organization.

use std::collections::{BTreeMap, BTreeSet};

use axum::{
    body::Bytes,
    extract::{DefaultBodyLimit, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::post,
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
    audit::{audit_best_effort, NewAudit},
    brain::{
        memory::kind_for_type,
        scoped::{BrainScopeTarget, HumanMemoryDraft},
    },
    herdr::sessions::HerdrTerminalLine,
    state::AppState,
};

/// Node parses webhook JSON under the same 1 MB `express.json` limit as the
/// rest of the API and captures the raw bytes for the HMAC check.
const MAX_WEBHOOK_BODY: usize = 1024 * 1024;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/webhooks/github", post(github_webhook))
        .route("/api/v1/webhooks/eros", post(eros_webhook))
        .layer(DefaultBodyLimit::max(MAX_WEBHOOK_BODY))
}

#[derive(Debug, Serialize, ToSchema)]
pub struct GithubWebhookResponse {
    pub ok: bool,
    pub provider: String,
    pub event: String,
    #[serde(rename = "deliveryId")]
    pub delivery_id: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ErosWebhookResponse {
    pub ok: bool,
    pub provider: String,
    pub event: String,
}

// ---------------------------------------------------------------------------
// Small Node-shaped helpers (`str`, header picks, HMAC verification)
// ---------------------------------------------------------------------------

/// Node's `str(value, maxLen)`: strings only, trimmed, then truncated.
fn trunc(value: &str, max_chars: usize) -> String {
    value.trim().chars().take(max_chars).collect()
}

/// `str()` over a JSON field: anything that is not a string reads as empty.
fn body_str(value: Option<&Value>, max_chars: usize) -> String {
    match value.and_then(Value::as_str) {
        Some(text) => trunc(text, max_chars),
        None => String::new(),
    }
}

fn header_str(headers: &HeaderMap, name: &str) -> Option<String> {
    headers
        .get(name)
        .and_then(|value| value.to_str().ok())
        .map(str::to_string)
}

/// The env secret, trimmed like Node's `process.env.X?.trim()`: blank is unset.
fn webhook_secret(env_name: &str) -> Option<String> {
    std::env::var(env_name)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

/// Node's `verifyHmacSha256Signature(raw, secret, header, 'sha256=')`: the
/// header must carry the `sha256=` prefix and exactly 64 hex digits, and the
/// digest is compared against the decoded bytes in constant time.
pub(crate) fn verify_hmac_sha256_signature(
    raw: &[u8],
    secret: &str,
    signature_header: Option<&str>,
) -> bool {
    let Some(signature) = signature_header else {
        return false;
    };
    if secret.is_empty() {
        return false;
    }
    let Some(hex) = signature.trim().strip_prefix("sha256=") else {
        return false;
    };
    if hex.len() != 64 || !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return false;
    }
    let Ok(provided) = crate::auth::hex_decode(hex) else {
        return false;
    };
    let expected = crate::auth::hmac_sha256(secret.as_bytes(), raw);
    crate::auth::constant_time_eq(&expected, &provided)
}

/// A body that signed correctly but does not parse reads as an empty object,
/// so the field picks below answer with Node's empty-string defaults.
fn parse_body(raw: &[u8]) -> Value {
    serde_json::from_slice(raw).unwrap_or_else(|_| json!({}))
}

fn sanitize_http_url(raw: &str) -> Option<String> {
    let parsed = reqwest::Url::parse(raw.trim()).ok()?;
    if parsed.scheme() != "http" && parsed.scheme() != "https" {
        return None;
    }
    Some(parsed.to_string())
}

fn short_id(prefix: &str) -> String {
    let hex = Uuid::new_v4().simple().to_string();
    format!("{prefix}-{}", &hex[..8])
}

// ---------------------------------------------------------------------------
// Event classification (pure, Node `api.ts` gates)
// ---------------------------------------------------------------------------

/// The outer gate: effects only run for these events on a named repository.
fn gated_event(event: &str) -> bool {
    matches!(
        event,
        "push" | "pull_request" | "workflow_run" | "issues" | "check_run" | "check_suite"
    )
}

/// Only pushes and pull requests stale the indexes.
fn marks_index_stale(event: &str) -> bool {
    matches!(event, "push" | "pull_request")
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct SignalSpec {
    event_name: &'static str,
    severity: &'static str,
    title: String,
    detail: String,
}

/// The portfolio signal a verified event ingests, if any. `repo_full_name` is
/// already lowercased, as Node passes it.
fn signal_spec(
    event: &str,
    workflow_conclusion: &str,
    workflow_name: &str,
    repo_full_name: &str,
    delivery_id: &str,
) -> Option<SignalSpec> {
    if event == "workflow_run"
        && (workflow_conclusion == "failure" || workflow_conclusion == "timed_out")
    {
        let name = if workflow_name.is_empty() {
            "CI Pipeline"
        } else {
            workflow_name
        };
        Some(SignalSpec {
            event_name: "workflow_run_failure",
            severity: "high",
            title: format!("GitHub Actions failed: {name}"),
            detail: format!(
                "Webhook delivery {delivery_id} reported workflow conclusion=\"{workflow_conclusion}\"."
            ),
        })
    } else if event == "push" {
        Some(SignalSpec {
            event_name: "push",
            severity: "low",
            title: format!("Repository push received on {repo_full_name}"),
            detail: format!(
                "Webhook delivery {delivery_id} invalidated AST index and queued autonomous verification."
            ),
        })
    } else {
        None
    }
}

/// Node's `buildSignalFingerprint` for webhook signals (no evidence file),
/// kept byte-identical with the autonomous scan's fingerprint.
fn build_signal_fingerprint(repository_full_name: &str, source: &str, title: &str) -> String {
    let raw = format!(
        "{}|{}|{}|",
        repository_full_name.to_lowercase(),
        source,
        title.to_lowercase().trim()
    );
    let digest = Sha256::digest(raw.as_bytes());
    let hex: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
    hex[..20].to_string()
}

fn recommended_vertical(event_name: &str) -> &'static str {
    if event_name.contains("security") {
        "v04-security"
    } else {
        "v05-devops"
    }
}

fn pr_buffer_text(
    pr_number: Option<i32>,
    merged: bool,
    action: &str,
    head_branch: &str,
    session_branch: Option<&str>,
) -> String {
    let number = pr_number.map_or_else(|| "?".to_string(), |n| n.to_string());
    let outcome = if merged {
        "MERGED".to_string()
    } else if action.is_empty() {
        "updated".to_string()
    } else {
        action.to_string()
    };
    let branch = if !head_branch.is_empty() {
        head_branch
    } else {
        session_branch.unwrap_or("unknown")
    };
    format!("[github-webhook] PR #{number} {outcome} on branch {branch}.")
}

fn check_buffer_text(
    check_name: &str,
    conclusion: &str,
    status: &str,
    head_branch: &str,
) -> String {
    let state = if !conclusion.is_empty() {
        conclusion
    } else if !status.is_empty() {
        status
    } else {
        "updated"
    };
    format!("[github-ci] {check_name}: {state} ({head_branch})")
}

/// Appends one line to a stored terminal buffer, capped at the last 200
/// lines exactly as Node slices it.
fn append_buffer_line(
    existing: &Value,
    timestamp: DateTime<Utc>,
    stream: &str,
    text: String,
) -> Value {
    let mut lines: Vec<HerdrTerminalLine> =
        serde_json::from_value(existing.clone()).unwrap_or_default();
    lines.push(HerdrTerminalLine {
        timestamp,
        stream: stream.to_string(),
        text,
    });
    if lines.len() > 200 {
        lines = lines.split_off(lines.len() - 200);
    }
    serde_json::to_value(&lines).unwrap_or_else(|_| json!([]))
}

// ---------------------------------------------------------------------------
// Organization resolution and audit
// ---------------------------------------------------------------------------

async fn oldest_organization(state: &AppState) -> Option<Uuid> {
    sqlx::query_scalar(
        "SELECT id FROM organizations WHERE id <> $1 ORDER BY created_at, id LIMIT 1",
    )
    .bind(Uuid::nil())
    .fetch_optional(&state.db)
    .await
    .ok()
    .flatten()
}

async fn repo_organizations(state: &AppState, repo_full_name_lower: &str) -> BTreeSet<Uuid> {
    if repo_full_name_lower.is_empty() {
        return BTreeSet::new();
    }
    let rows: Vec<Uuid> = sqlx::query_scalar(
        "SELECT DISTINCT organization_id FROM repositories WHERE lower(full_name) = lower($1)",
    )
    .bind(repo_full_name_lower)
    .fetch_all(&state.db)
    .await
    .unwrap_or_default();
    rows.into_iter().collect()
}

/// The audit targets: the affected organizations when any row matched, else
/// the oldest organization (the single-workspace fallback), else none.
async fn audit_organizations(state: &AppState, affected: &BTreeSet<Uuid>) -> Vec<Uuid> {
    if !affected.is_empty() {
        return affected.iter().copied().collect();
    }
    match oldest_organization(state).await {
        Some(org) => vec![org],
        None => Vec::new(),
    }
}

fn webhook_audit(
    actor_email: &str,
    actor_role: &str,
    action: &str,
    resource_id: String,
    outcome: &'static str,
    details: String,
) -> NewAudit {
    NewAudit {
        actor_user_id: None,
        actor_email: actor_email.to_string(),
        actor_role: actor_role.to_string(),
        action: action.to_string(),
        resource_type: "webhook".to_string(),
        resource_id: Some(resource_id),
        outcome,
        details,
    }
}

async fn append_webhook_audit(state: &AppState, orgs: &[Uuid], entry: &NewAudit) {
    for org in orgs {
        audit_best_effort(&state.db, *org, entry.clone()).await;
    }
}

// ---------------------------------------------------------------------------
// Matched rows
// ---------------------------------------------------------------------------

#[derive(sqlx::FromRow)]
struct RepoMatch {
    id: Uuid,
    organization_id: Uuid,
    project_id: Uuid,
    full_name: String,
    local_path: Option<String>,
}

#[derive(sqlx::FromRow, Clone)]
struct SessionMatch {
    organization_id: Uuid,
    id: String,
    title: String,
    project_id: Option<Uuid>,
    vertical_id: Option<String>,
    cli_name: String,
    branch_name: Option<String>,
    terminal_buffer: Value,
    structured_evidence: Option<Value>,
    created_by: String,
}

const SESSION_MATCH_COLUMNS: &str = "organization_id, id, title, project_id, vertical_id, \
    cli_name, branch_name, terminal_buffer, structured_evidence, created_by";

async fn mark_knowledge_repositories_stale(state: &AppState, repo: &RepoMatch) {
    let tail = repo.full_name.rsplit('/').next().unwrap_or(&repo.full_name);
    let result = sqlx::query(
        "UPDATE knowledge_repositories SET status = 'stale' \
         WHERE organization_id = $1 AND project_id = $2 AND status = 'indexed' \
           AND (lower(name) = lower($3) OR lower(name) = lower($4) \
                OR ($5::text IS NOT NULL AND $5::text <> '' AND root_path = $5))",
    )
    .bind(repo.organization_id)
    .bind(repo.project_id)
    .bind(&repo.full_name)
    .bind(tail)
    .bind(repo.local_path.as_deref())
    .execute(&state.db)
    .await;
    if let Err(error) = result {
        tracing::warn!(%error, "failed to stale knowledge repository for webhook");
    }
}

/// Node's `ingestWebhookPortfolioSignal` for one matched repository row:
/// fingerprint dedup, mandate lookup, insert, then the newest-300 prune.
async fn ingest_portfolio_signal(state: &AppState, repo: &RepoMatch, spec: &SignalSpec) {
    let fingerprint = build_signal_fingerprint(
        &repo.full_name,
        "github_webhook",
        &format!("{}:{}", spec.event_name, spec.title),
    );
    let existing: Option<String> = sqlx::query_scalar(
        "SELECT id FROM portfolio_signals WHERE organization_id = $1 AND fingerprint = $2 \
         AND status <> 'resolved' LIMIT 1",
    )
    .bind(repo.organization_id)
    .bind(&fingerprint)
    .fetch_optional(&state.db)
    .await
    .ok()
    .flatten();
    if existing.is_some() {
        return;
    }

    // Node falls back to the mandate's project when the repository has none;
    // a matched repository row always carries its project, so only the
    // mandate id reaches the signal document.
    let mandate_id: Option<String> = sqlx::query_scalar(
        "SELECT id FROM autonomous_mandates \
         WHERE organization_id = $1 AND repository_id = $2 AND status = 'active' \
         ORDER BY created_at ASC, id ASC LIMIT 1",
    )
    .bind(repo.organization_id)
    .bind(repo.id)
    .fetch_optional(&state.db)
    .await
    .ok()
    .flatten();

    let signal_id = short_id("sig");
    let document = json!({
        "id": signal_id,
        "fingerprint": fingerprint.clone(),
        "mandateId": mandate_id,
        "projectId": repo.project_id,
        "repositoryId": repo.id,
        "repositoryFullName": repo.full_name,
        "source": "github_webhook",
        "severity": spec.severity,
        "title": spec.title,
        "detail": spec.detail,
        "recommendedVerticalId": recommended_vertical(spec.event_name),
        "requiresProtectedOperation": spec.severity == "critical",
        "status": "open",
        "detectedAt": Utc::now(),
    });
    let inserted = sqlx::query(
        "INSERT INTO portfolio_signals \
         (organization_id, id, project_id, repository_id, fingerprint, status, severity, document) \
         VALUES ($1, $2, $3, $4, $5, 'open', $6, $7)",
    )
    .bind(repo.organization_id)
    .bind(&signal_id)
    .bind(repo.project_id)
    .bind(repo.id)
    .bind(&fingerprint)
    .bind(spec.severity)
    .bind(&document)
    .execute(&state.db)
    .await;
    if let Err(error) = inserted {
        tracing::warn!(%error, "failed to persist webhook portfolio signal");
        return;
    }
    let pruned = sqlx::query(
        "DELETE FROM portfolio_signals WHERE organization_id = $1 AND id NOT IN \
         (SELECT id FROM portfolio_signals WHERE organization_id = $1 \
          ORDER BY seq DESC LIMIT 300)",
    )
    .bind(repo.organization_id)
    .execute(&state.db)
    .await;
    if let Err(error) = pruned {
        tracing::warn!(%error, "failed to prune portfolio signals");
    }
}

/// The user row a merged-PR lesson is written under (see module docs): the
/// session creator inside the organization, else the project owner, else
/// the organization's first writer.
async fn resolve_lesson_actor(state: &AppState, org: Uuid, session: &SessionMatch) -> Option<Uuid> {
    if !session.created_by.trim().is_empty() {
        let by_creator: Option<Uuid> = sqlx::query_scalar(
            "SELECT u.id FROM users u \
             JOIN memberships m ON m.user_id = u.id AND m.organization_id = $2 \
             WHERE lower(u.email) = lower($1) LIMIT 1",
        )
        .bind(&session.created_by)
        .bind(org)
        .fetch_optional(&state.db)
        .await
        .ok()
        .flatten();
        if by_creator.is_some() {
            return by_creator;
        }
    }
    if let Some(project_id) = session.project_id {
        let by_owner: Option<Uuid> = sqlx::query_scalar(
            "SELECT owner_id FROM projects WHERE id = $1 AND organization_id = $2",
        )
        .bind(project_id)
        .bind(org)
        .fetch_optional(&state.db)
        .await
        .ok()
        .flatten();
        if by_owner.is_some() {
            return by_owner;
        }
    }
    sqlx::query_scalar(
        "SELECT user_id FROM memberships WHERE organization_id = $1 \
         ORDER BY CASE role WHEN 'owner' THEN 0 WHEN 'admin' THEN 1 WHEN 'member' THEN 2 ELSE 3 END, \
                  user_id ASC LIMIT 1",
    )
    .bind(org)
    .fetch_optional(&state.db)
    .await
    .ok()
    .flatten()
}

/// The PR facts a merged-PR lesson is built from.
struct PullRequestContext<'a> {
    pr_number: Option<i32>,
    head_branch: &'a str,
    repo_full_name_lower: &'a str,
    delivery_id: &'a str,
    pr_url: &'a Option<String>,
}

/// Node's auto-learning loop: one Central Brain lesson per merged session.
async fn create_merged_pr_lesson(
    state: &AppState,
    org: Uuid,
    session: &SessionMatch,
    context: &PullRequestContext<'_>,
) {
    let PullRequestContext {
        pr_number,
        head_branch,
        repo_full_name_lower,
        delivery_id,
        pr_url,
    } = context;
    let pr_number = *pr_number;
    let Some(actor_id) = resolve_lesson_actor(state, org, session).await else {
        tracing::warn!(session_id = %session.id, "no user to attribute the merged-PR lesson to");
        return;
    };
    let target = match session.project_id {
        Some(project_id) => BrainScopeTarget {
            scope: "project".to_string(),
            owner_user_id: None,
            team_id: None,
            project_id: Some(project_id),
            agent_id: None,
        },
        None => BrainScopeTarget {
            scope: "organization".to_string(),
            owner_user_id: None,
            team_id: None,
            project_id: None,
            agent_id: None,
        },
    };
    let title: String = format!(
        "Merged PR #{}: {}",
        pr_number.map_or_else(String::new, |n| n.to_string()),
        session.title
    )
    .chars()
    .take(120)
    .collect();
    let summary = session
        .structured_evidence
        .as_ref()
        .and_then(|evidence| evidence.get("summary"))
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
        .unwrap_or(&session.title);
    let branch = if !head_branch.is_empty() {
        head_branch.to_string()
    } else {
        session
            .branch_name
            .clone()
            .unwrap_or_else(|| "kepler".to_string())
    };
    let content = format!(
        "Branch {branch} merged into {repo_full_name_lower} via {}. Task summary: {summary}.",
        session.cli_name
    );
    let source = format!(
        "github:pr:{}",
        pr_number.map_or_else(|| delivery_id.to_string(), |n| n.to_string())
    );
    let draft = HumanMemoryDraft {
        kind: kind_for_type("lesson_learned").to_string(),
        memory_type: "lesson_learned".to_string(),
        title,
        content,
        repository_id: None,
        vertical: session.vertical_id.clone(),
        source,
        author_name: "webhook@github.internal".to_string(),
        confidence: 0.92,
        evidence_refs: (*pr_url).clone().into_iter().collect(),
        approved_decision: false,
        fact_type: "world".to_string(),
        actor_id,
    };
    if let Err(error) = state
        .scoped_brain
        .create_human_memory(org, &target, draft)
        .await
    {
        tracing::warn!(%error, session_id = %session.id, "failed to record merged-PR lesson");
    }
}

fn pr_number_of(value: Option<&Value>) -> Option<i32> {
    let number = value?;
    let integer = number
        .as_i64()
        .or_else(|| number.as_f64().map(|f| f as i64))?;
    i32::try_from(integer).ok()
}

/// Node's pull_request sync: matched sessions take the PR fields, merged
/// ones complete with a lesson, and the first session per organization is
/// published on the realtime bus.
async fn sync_pull_request_sessions(
    state: &AppState,
    body: &Value,
    repo_full_name_lower: &str,
    delivery_id: &str,
    affected: &mut BTreeSet<Uuid>,
) {
    let Some(pr) = body.get("pull_request").filter(|value| !value.is_null()) else {
        return;
    };
    let head_branch = body_str(pr.get("head").and_then(|head| head.get("ref")), 160);
    let pr_number = pr_number_of(pr.get("number"));
    let pr_action = body_str(body.get("action"), 40);
    let merged = pr.get("merged").and_then(Value::as_bool).unwrap_or(false);
    let pr_url = sanitize_http_url(&body_str(pr.get("html_url"), 400));

    let sessions: Vec<SessionMatch> = sqlx::query_as(&format!(
        "SELECT {SESSION_MATCH_COLUMNS} FROM herdr_sessions \
         WHERE ($1::text IS NOT NULL AND branch_name = $1) \
            OR ($2::integer IS NOT NULL AND pr_number = $2) \
         ORDER BY created_at ASC, id ASC"
    ))
    .bind(if head_branch.is_empty() {
        None
    } else {
        Some(head_branch.as_str())
    })
    .bind(pr_number)
    .fetch_all(&state.db)
    .await
    .unwrap_or_default();

    let mut first_by_org: BTreeMap<Uuid, String> = BTreeMap::new();
    for session in &sessions {
        let now = Utc::now();
        let text = pr_buffer_text(
            pr_number,
            merged,
            &pr_action,
            &head_branch,
            session.branch_name.as_deref(),
        );
        let buffer = append_buffer_line(&session.terminal_buffer, now, "system", text);
        let updated = sqlx::query(
            "UPDATE herdr_sessions SET \
                pr_url = CASE WHEN $3::boolean THEN $4 ELSE pr_url END, \
                pr_number = CASE WHEN $5::boolean THEN $6 ELSE pr_number END, \
                pr_merged = CASE WHEN $7::boolean THEN true ELSE pr_merged END, \
                state = CASE WHEN $7::boolean THEN 'completed' ELSE state END, \
                stopped_at = CASE WHEN $7::boolean THEN COALESCE(stopped_at, $8) ELSE stopped_at END, \
                last_activity_at = $8, terminal_buffer = $9, updated_at = now() \
             WHERE organization_id = $1 AND id = $2",
        )
        .bind(session.organization_id)
        .bind(&session.id)
        .bind(pr_url.is_some())
        .bind(pr_url.as_deref())
        .bind(pr_number.is_some())
        .bind(pr_number)
        .bind(merged)
        .bind(now)
        .bind(&buffer)
        .execute(&state.db)
        .await;
        if let Err(error) = updated {
            tracing::warn!(%error, session_id = %session.id, "failed to sync herdr session from PR webhook");
            continue;
        }
        affected.insert(session.organization_id);
        first_by_org
            .entry(session.organization_id)
            .or_insert_with(|| session.id.clone());
        if merged {
            let context = PullRequestContext {
                pr_number,
                head_branch: &head_branch,
                repo_full_name_lower,
                delivery_id,
                pr_url: &pr_url,
            };
            create_merged_pr_lesson(state, session.organization_id, session, &context).await;
        }
    }

    for (org, session_id) in first_by_org {
        let mut detail = serde_json::Map::new();
        detail.insert("event".to_string(), json!("github_pr_sync"));
        detail.insert("merged".to_string(), json!(merged));
        if let Some(number) = pr_number {
            detail.insert("prNumber".to_string(), json!(number));
        }
        state.realtime.publish_to(
            org,
            "herdr:updated",
            Some(session_id),
            Some(Value::Object(detail)),
        );
    }
}

/// Node's check_run/check_suite sync: matched sessions take a CI line in
/// their terminal buffer.
async fn sync_check_sessions(state: &AppState, body: &Value, affected: &mut BTreeSet<Uuid>) {
    let check = body
        .get("check_run")
        .filter(|value| !value.is_null())
        .or_else(|| body.get("check_suite").filter(|value| !value.is_null()))
        .cloned()
        .unwrap_or_else(|| json!({}));
    let head_branch = {
        let nested = check
            .get("check_suite")
            .and_then(|suite| suite.get("head_branch"));
        let text = body_str(nested, 160);
        if text.is_empty() {
            body_str(check.get("head_branch"), 160)
        } else {
            text
        }
    };
    if head_branch.is_empty() {
        return;
    }
    let conclusion = body_str(check.get("conclusion"), 40);
    let status = body_str(check.get("status"), 40);
    let mut check_name = body_str(check.get("name"), 120);
    if check_name.is_empty() {
        check_name = "CI Check".to_string();
    }

    let sessions: Vec<SessionMatch> = sqlx::query_as(&format!(
        "SELECT {SESSION_MATCH_COLUMNS} FROM herdr_sessions \
         WHERE branch_name = $1 ORDER BY created_at ASC, id ASC"
    ))
    .bind(&head_branch)
    .fetch_all(&state.db)
    .await
    .unwrap_or_default();

    let mut first_by_org: BTreeMap<Uuid, String> = BTreeMap::new();
    for session in &sessions {
        let now = Utc::now();
        let stream = if conclusion == "failure" {
            "stderr"
        } else {
            "system"
        };
        let text = check_buffer_text(&check_name, &conclusion, &status, &head_branch);
        let buffer = append_buffer_line(&session.terminal_buffer, now, stream, text);
        let updated = sqlx::query(
            "UPDATE herdr_sessions SET last_activity_at = $3, terminal_buffer = $4, \
                updated_at = now() \
             WHERE organization_id = $1 AND id = $2",
        )
        .bind(session.organization_id)
        .bind(&session.id)
        .bind(now)
        .bind(&buffer)
        .execute(&state.db)
        .await;
        if let Err(error) = updated {
            tracing::warn!(%error, session_id = %session.id, "failed to sync herdr session from CI webhook");
            continue;
        }
        affected.insert(session.organization_id);
        first_by_org
            .entry(session.organization_id)
            .or_insert_with(|| session.id.clone());
        // Node also dispatches an operational alert on failure here; that
        // outbound call is fire-and-forget with its result discarded, and
        // has no persisted effect to port (see module docs).
    }

    for (org, session_id) in first_by_org {
        state.realtime.publish_to(
            org,
            "herdr:updated",
            Some(session_id),
            Some(json!({
                "event": "github_ci_sync",
                "checkName": check_name,
                "conclusion": conclusion,
            })),
        );
    }
}

// ---------------------------------------------------------------------------
// Handlers
// ---------------------------------------------------------------------------

#[utoipa::path(
    post,
    path = "/api/v1/webhooks/github",
    tag = "webhooks",
    request_body = String,
    responses(
        (status = 200, description = "Verified GitHub webhook event", body = GithubWebhookResponse),
        (status = 401, description = "Invalid webhook signature", body = crate::api::auth::NodeErrorBody),
        (status = 503, description = "Webhook secret not configured", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn github_webhook(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let secret = webhook_secret("GITHUB_WEBHOOK_SECRET")
        .or_else(|| webhook_secret("KEPLER_GITHUB_APP_WEBHOOK_SECRET"));
    let Some(secret) = secret else {
        return node_error(
            StatusCode::SERVICE_UNAVAILABLE,
            "GITHUB_WEBHOOK_SECRET is not configured on the server",
        );
    };

    let parsed = parse_body(&body);
    let repo_full_name = body_str(
        parsed
            .get("repository")
            .and_then(|repo| repo.get("full_name")),
        220,
    )
    .to_lowercase();

    if !verify_hmac_sha256_signature(
        &body,
        &secret,
        header_str(&headers, "x-hub-signature-256").as_deref(),
    ) {
        let affected = repo_organizations(&state, &repo_full_name).await;
        let orgs = audit_organizations(&state, &affected).await;
        append_webhook_audit(
            &state,
            &orgs,
            &webhook_audit(
                "webhook@github.internal",
                "observer",
                "webhook:github",
                "github".to_string(),
                "denied",
                "Rejected GitHub webhook with missing or invalid X-Hub-Signature-256".to_string(),
            ),
        )
        .await;
        return node_error(StatusCode::UNAUTHORIZED, "Invalid webhook signature");
    }

    let event_name = {
        let text =
            header_str(&headers, "x-github-event").map_or_else(String::new, |v| trunc(&v, 80));
        if text.is_empty() {
            "unknown".to_string()
        } else {
            text
        }
    };
    let delivery_id = {
        let text =
            header_str(&headers, "x-github-delivery").map_or_else(String::new, |v| trunc(&v, 80));
        if text.is_empty() {
            Uuid::new_v4().simple().to_string()[..8].to_string()
        } else {
            text
        }
    };

    let mut affected: BTreeSet<Uuid> = BTreeSet::new();
    if !repo_full_name.is_empty() && gated_event(&event_name) {
        let repos: Vec<RepoMatch> = sqlx::query_as(
            "SELECT id, organization_id, project_id, full_name, local_path FROM repositories \
             WHERE lower(full_name) = lower($1) ORDER BY created_at ASC, id ASC",
        )
        .bind(&repo_full_name)
        .fetch_all(&state.db)
        .await
        .unwrap_or_default();
        for repo in &repos {
            affected.insert(repo.organization_id);
        }

        if marks_index_stale(&event_name) {
            let staled = sqlx::query(
                "UPDATE repositories SET index_status = 'stale' \
                 WHERE lower(full_name) = lower($1) AND index_status = 'indexed'",
            )
            .bind(&repo_full_name)
            .execute(&state.db)
            .await;
            if let Err(error) = staled {
                tracing::warn!(%error, "failed to stale repositories from webhook");
            }
            for repo in &repos {
                mark_knowledge_repositories_stale(&state, repo).await;
            }
        }

        let spec = signal_spec(
            &event_name,
            &body_str(
                parsed
                    .get("workflow_run")
                    .and_then(|run| run.get("conclusion")),
                40,
            ),
            &body_str(
                parsed.get("workflow_run").and_then(|run| run.get("name")),
                120,
            ),
            &repo_full_name,
            &delivery_id,
        );
        if let Some(spec) = &spec {
            for repo in &repos {
                ingest_portfolio_signal(&state, repo, spec).await;
            }
        }

        if event_name == "pull_request" {
            sync_pull_request_sessions(
                &state,
                &parsed,
                &repo_full_name,
                &delivery_id,
                &mut affected,
            )
            .await;
        } else if event_name == "check_run" || event_name == "check_suite" {
            sync_check_sessions(&state, &parsed, &mut affected).await;
        }
    }

    crate::github_connector::handle_github_webhook(
        &state,
        &event_name,
        &delivery_id,
        &parsed,
        &mut affected,
    )
    .await;

    let orgs = audit_organizations(&state, &affected).await;
    let details = if repo_full_name.is_empty() {
        format!("Verified GitHub webhook event \"{event_name}\" (delivery={delivery_id})")
    } else {
        format!(
            "Verified GitHub webhook event \"{event_name}\" (delivery={delivery_id}, repo={repo_full_name})"
        )
    };
    append_webhook_audit(
        &state,
        &orgs,
        &webhook_audit(
            "webhook@github.internal",
            "devops",
            "webhook:github",
            delivery_id.clone(),
            "success",
            details,
        ),
    )
    .await;

    Json(GithubWebhookResponse {
        ok: true,
        provider: "github".to_string(),
        event: event_name,
        delivery_id,
    })
    .into_response()
}

#[utoipa::path(
    post,
    path = "/api/v1/webhooks/eros",
    tag = "webhooks",
    request_body = String,
    responses(
        (status = 200, description = "Verified EROS webhook event", body = ErosWebhookResponse),
        (status = 401, description = "Invalid webhook signature", body = crate::api::auth::NodeErrorBody),
        (status = 503, description = "Webhook secret not configured", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn eros_webhook(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let Some(secret) = webhook_secret("EROS_WEBHOOK_SECRET") else {
        return node_error(
            StatusCode::SERVICE_UNAVAILABLE,
            "EROS_WEBHOOK_SECRET is not configured on the server",
        );
    };

    if !verify_hmac_sha256_signature(
        &body,
        &secret,
        header_str(&headers, "x-eros-signature-256").as_deref(),
    ) {
        let orgs = audit_organizations(&state, &BTreeSet::new()).await;
        append_webhook_audit(
            &state,
            &orgs,
            &webhook_audit(
                "webhook@eros.internal",
                "observer",
                "webhook:eros",
                "eros".to_string(),
                "denied",
                "Rejected EROS webhook with missing or invalid X-EROS-Signature-256".to_string(),
            ),
        )
        .await;
        return node_error(StatusCode::UNAUTHORIZED, "Invalid webhook signature");
    }

    let parsed = parse_body(&body);
    let event_name = {
        let text = body_str(parsed.get("event"), 80);
        if text.is_empty() {
            "eros.event".to_string()
        } else {
            text
        }
    };

    let orgs = audit_organizations(&state, &BTreeSet::new()).await;
    append_webhook_audit(
        &state,
        &orgs,
        &webhook_audit(
            "webhook@eros.internal",
            "devops",
            "webhook:eros",
            Uuid::new_v4().simple().to_string()[..8].to_string(),
            "success",
            format!("Verified EROS webhook event \"{event_name}\""),
        ),
    )
    .await;

    Json(ErosWebhookResponse {
        ok: true,
        provider: "eros".to_string(),
        event: event_name,
    })
    .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    // HMAC-SHA256("key", "The quick brown fox jumps over the lazy dog"), the
    // classic published vector, in Node's `sha256=` header format.
    const FOX_HEX: &str = "f7bc83f430538424b13298e6aa6fb143ef4d59a14946175997479dbc2d1a3cd8";

    #[test]
    fn signature_verification_matches_node_rules() {
        let raw = b"The quick brown fox jumps over the lazy dog";
        let good = format!("sha256={FOX_HEX}");
        assert!(verify_hmac_sha256_signature(raw, "key", Some(&good)));
        // Node's hex regex accepts uppercase digits.
        assert!(verify_hmac_sha256_signature(
            raw,
            "key",
            Some(&format!("sha256={}", FOX_HEX.to_uppercase()))
        ));
        // Surrounding whitespace is trimmed.
        assert!(verify_hmac_sha256_signature(
            raw,
            "key",
            Some(&format!("  {good}  "))
        ));
        // Missing header, missing prefix, wrong secret, tampered body.
        assert!(!verify_hmac_sha256_signature(raw, "key", None));
        assert!(!verify_hmac_sha256_signature(raw, "key", Some(FOX_HEX)));
        assert!(!verify_hmac_sha256_signature(raw, "other-key", Some(&good)));
        assert!(!verify_hmac_sha256_signature(
            b"tampered",
            "key",
            Some(&good)
        ));
        // Short, long, and non-hex signatures never verify.
        assert!(!verify_hmac_sha256_signature(
            raw,
            "key",
            Some("sha256=deadbeef")
        ));
        assert!(!verify_hmac_sha256_signature(
            raw,
            "key",
            Some(&format!("sha256={FOX_HEX}00"))
        ));
        assert!(!verify_hmac_sha256_signature(
            raw,
            "key",
            Some(&format!("sha256={}", "g".repeat(64)))
        ));
        // An empty secret never verifies (the handler answers 503 instead).
        assert!(!verify_hmac_sha256_signature(raw, "", Some(&good)));

        // A second Node-format vector over a JSON body.
        let body = br#"{"a":1}"#;
        let sig = "sha256=51426af50a41dd7ff2cd3f116594734766d4018d15d6fb07169aee5d2959adf5";
        assert!(verify_hmac_sha256_signature(body, "whsec_test", Some(sig)));
    }

    #[test]
    fn event_gates_match_node() {
        for event in [
            "push",
            "pull_request",
            "workflow_run",
            "issues",
            "check_run",
            "check_suite",
        ] {
            assert!(gated_event(event), "{event}");
        }
        for event in ["ping", "unknown", "", "release", "Push"] {
            assert!(!gated_event(event), "{event}");
        }
        assert!(marks_index_stale("push"));
        assert!(marks_index_stale("pull_request"));
        assert!(!marks_index_stale("workflow_run"));
        assert!(!marks_index_stale("check_run"));
    }

    #[test]
    fn signal_classification_matches_node() {
        let failure = signal_spec(
            "workflow_run",
            "failure",
            "CI Pipeline",
            "kepler/app",
            "delivery-1",
        )
        .expect("failure ingests");
        assert_eq!(failure.event_name, "workflow_run_failure");
        assert_eq!(failure.severity, "high");
        assert_eq!(failure.title, "GitHub Actions failed: CI Pipeline");
        assert_eq!(
            failure.detail,
            "Webhook delivery delivery-1 reported workflow conclusion=\"failure\"."
        );

        let timed_out =
            signal_spec("workflow_run", "timed_out", "", "kepler/app", "d2").expect("timed out");
        assert_eq!(timed_out.severity, "high");
        assert_eq!(timed_out.title, "GitHub Actions failed: CI Pipeline");

        assert!(signal_spec("workflow_run", "success", "CI", "kepler/app", "d").is_none());
        assert!(signal_spec("pull_request", "failure", "CI", "kepler/app", "d").is_none());

        let push = signal_spec("push", "", "", "kepler/app", "delivery-9").expect("push ingests");
        assert_eq!(push.event_name, "push");
        assert_eq!(push.severity, "low");
        assert_eq!(push.title, "Repository push received on kepler/app");
        assert_eq!(
            push.detail,
            "Webhook delivery delivery-9 invalidated AST index and queued autonomous verification."
        );
    }

    #[test]
    fn fingerprint_matches_node_vectors() {
        // sha256("owner/repo|github_webhook|push:repository push received on owner/repo|")[..20]
        assert_eq!(
            build_signal_fingerprint(
                "Owner/Repo",
                "github_webhook",
                "push:Repository push received on owner/repo",
            ),
            "423699952f861338d3da"
        );
        // sha256("kepler/app|github_webhook|workflow_run_failure:github actions failed: ci pipeline|")[..20]
        assert_eq!(
            build_signal_fingerprint(
                "kepler/app",
                "github_webhook",
                "workflow_run_failure:GitHub Actions failed: CI Pipeline",
            ),
            "598f37e3841e89aadb36"
        );
    }

    #[test]
    fn node_str_rules_trim_and_truncate() {
        assert_eq!(trunc("  abc  ", 80), "abc");
        assert_eq!(trunc(&"x".repeat(90), 80).chars().count(), 80);
        assert_eq!(body_str(Some(&json!("  hi ")), 80), "hi");
        assert_eq!(body_str(Some(&json!(42)), 80), "");
        assert_eq!(body_str(None, 80), "");
        assert_eq!(body_str(Some(&json!({"a": 1})), 80), "");
    }

    #[test]
    fn buffer_texts_match_node() {
        assert_eq!(
            pr_buffer_text(Some(42), true, "closed", "kepler/x", Some("kepler/y")),
            "[github-webhook] PR #42 MERGED on branch kepler/x."
        );
        assert_eq!(
            pr_buffer_text(Some(7), false, "opened", "", Some("kepler/y")),
            "[github-webhook] PR #7 opened on branch kepler/y."
        );
        assert_eq!(
            pr_buffer_text(None, false, "", "", None),
            "[github-webhook] PR #? updated on branch unknown."
        );
        assert_eq!(
            check_buffer_text("build", "failure", "completed", "kepler/x"),
            "[github-ci] build: failure (kepler/x)"
        );
        assert_eq!(
            check_buffer_text("build", "", "in_progress", "kepler/x"),
            "[github-ci] build: in_progress (kepler/x)"
        );
        assert_eq!(
            check_buffer_text("build", "", "", "kepler/x"),
            "[github-ci] build: updated (kepler/x)"
        );
    }

    #[test]
    fn buffer_append_caps_at_200_lines() {
        let existing = json!((0..250)
            .map(|i| json!({
                "timestamp": "2026-01-01T00:00:00Z",
                "stream": "system",
                "text": format!("line {i}"),
            }))
            .collect::<Vec<_>>());
        let now = DateTime::parse_from_rfc3339("2026-01-02T00:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let out = append_buffer_line(&existing, now, "system", "fresh".to_string());
        let lines: Vec<HerdrTerminalLine> = serde_json::from_value(out).expect("lines");
        assert_eq!(lines.len(), 200);
        assert_eq!(lines[0].text, "line 51");
        assert_eq!(lines.last().expect("last").text, "fresh");
    }

    #[test]
    fn only_http_urls_are_kept() {
        assert_eq!(
            sanitize_http_url("https://github.com/o/r/pull/1").as_deref(),
            Some("https://github.com/o/r/pull/1")
        );
        assert!(sanitize_http_url("http://example.com/x").is_some());
        assert_eq!(sanitize_http_url("ftp://example.com/x"), None);
        assert_eq!(sanitize_http_url("javascript:alert(1)"), None);
        assert_eq!(sanitize_http_url("not a url"), None);
        assert_eq!(sanitize_http_url(""), None);
    }

    #[test]
    fn recommended_vertical_follows_node_rule() {
        assert_eq!(recommended_vertical("push"), "v05-devops");
        assert_eq!(recommended_vertical("security_alert"), "v04-security");
    }
}
