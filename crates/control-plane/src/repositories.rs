//! Repositories attached to projects: GitHub sync, local attach and indexing (R3b).
//!
//! Shapes mirror the Node store's `Repository` rows exactly, because the Command Center
//! renders them unchanged. GitHub calls carry `KEPLER_GITHUB_TOKEN` when set (the Node
//! integration secret stays with Node until R8); without one, public repositories only.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use axum::{
    extract::{Path as AxumPath, Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{delete, get, post},
    Json, Router,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{api::auth::node_error, error::ApiError, state::AppState};

const COLUMNS: &str = "r.id, r.project_id, r.provider, r.owner, r.name, r.full_name, \
    r.default_branch, r.visibility, r.url, r.local_path, r.sync_status, r.last_synced_at, \
    r.last_sync_error, r.rate_limit_remaining, r.index_status, r.last_indexed_at, \
    r.indexed_commit_sha, r.snapshot, r.created_at, r.updated_at";

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct RepositoryRecord {
    pub id: Uuid,
    #[serde(rename = "projectId")]
    pub project_id: Uuid,
    pub provider: String,
    pub owner: String,
    pub name: String,
    #[serde(rename = "fullName")]
    pub full_name: String,
    #[serde(rename = "defaultBranch")]
    pub default_branch: String,
    pub visibility: String,
    pub url: String,
    #[serde(rename = "localPath", skip_serializing_if = "Option::is_none")]
    pub local_path: Option<String>,
    #[serde(rename = "syncStatus")]
    pub sync_status: String,
    #[serde(rename = "lastSyncedAt", skip_serializing_if = "Option::is_none")]
    pub last_synced_at: Option<DateTime<Utc>>,
    #[serde(rename = "lastSyncError", skip_serializing_if = "Option::is_none")]
    pub last_sync_error: Option<String>,
    #[serde(rename = "rateLimitRemaining", skip_serializing_if = "Option::is_none")]
    pub rate_limit_remaining: Option<i32>,
    #[serde(rename = "indexStatus", skip_serializing_if = "Option::is_none")]
    pub index_status: Option<String>,
    #[serde(rename = "lastIndexedAt", skip_serializing_if = "Option::is_none")]
    pub last_indexed_at: Option<DateTime<Utc>>,
    #[serde(rename = "indexedCommitSha", skip_serializing_if = "Option::is_none")]
    pub indexed_commit_sha: Option<String>,
    pub snapshot: Option<Value>,
    #[serde(rename = "createdAt")]
    pub created_at: DateTime<Utc>,
    #[serde(rename = "updatedAt")]
    pub updated_at: DateTime<Utc>,
}

#[derive(sqlx::FromRow)]
pub(crate) struct RepositoryRow {
    pub(crate) id: Uuid,
    project_id: Uuid,
    provider: String,
    owner: String,
    name: String,
    full_name: String,
    default_branch: String,
    visibility: String,
    url: String,
    local_path: Option<String>,
    sync_status: String,
    last_synced_at: Option<DateTime<Utc>>,
    last_sync_error: Option<String>,
    rate_limit_remaining: Option<i32>,
    index_status: Option<String>,
    last_indexed_at: Option<DateTime<Utc>>,
    indexed_commit_sha: Option<String>,
    snapshot: Option<Value>,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

impl From<RepositoryRow> for RepositoryRecord {
    fn from(row: RepositoryRow) -> Self {
        RepositoryRecord {
            id: row.id,
            project_id: row.project_id,
            provider: row.provider,
            owner: row.owner,
            name: row.name,
            full_name: row.full_name,
            default_branch: row.default_branch,
            visibility: row.visibility,
            url: row.url,
            local_path: row.local_path,
            sync_status: row.sync_status,
            last_synced_at: row.last_synced_at,
            last_sync_error: row.last_sync_error,
            rate_limit_remaining: row.rate_limit_remaining,
            index_status: row.index_status,
            last_indexed_at: row.last_indexed_at,
            indexed_commit_sha: row.indexed_commit_sha,
            snapshot: row.snapshot,
            created_at: row.created_at,
            updated_at: row.updated_at,
        }
    }
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/v1/repositories",
            get(list_repositories).post(create_repository),
        )
        .route(
            "/api/v1/repositories/attach-local/folders",
            get(list_folders_handler),
        )
        .route("/api/v1/repositories/attach-local", post(attach_local))
        .route(
            "/api/v1/repositories/{repository_id}/sync",
            post(sync_repository),
        )
        .route(
            "/api/v1/repositories/{repository_id}/index",
            post(index_repository),
        )
        .route(
            "/api/v1/repositories/{repository_id}",
            delete(delete_repository),
        )
}

/// Host-workspace surface is opt-in: an explicit allow env, or a loopback bind — the same
/// polarity as the Node standalone server. A network-bound control plane stays closed.
pub(crate) fn host_workspace_allowed() -> bool {
    let opted_in = matches!(
        std::env::var("KEPLER_ALLOW_HOST_WORKSPACE").as_deref(),
        Ok("true") | Ok("1")
    );
    let loopback = matches!(
        std::env::var("KEPLER_HOST").as_deref(),
        Ok("127.0.0.1") | Ok("localhost") | Ok("::1") | Ok("[::1]")
    );
    opted_in || loopback
}

pub(crate) fn host_gate() -> Result<(), Response> {
    if host_workspace_allowed() {
        Ok(())
    } else {
        Err(node_error(
            StatusCode::FORBIDDEN,
            "Host workspace controls are available on the local Kepler server.",
        ))
    }
}

fn require_writer(role: crate::auth::Role, permission: &str) -> Result<(), Response> {
    if role.can_create_project() {
        Ok(())
    } else {
        Err(node_error(
            StatusCode::FORBIDDEN,
            format!("Insufficient role permissions ({permission} required)"),
        ))
    }
}

async fn load_repository(
    state: &AppState,
    organization_id: Uuid,
    repository_id: Uuid,
) -> anyhow::Result<Option<RepositoryRecord>> {
    let row = sqlx::query_as::<_, RepositoryRow>(&format!(
        "SELECT {COLUMNS} FROM repositories r JOIN projects p ON p.id = r.project_id \
         WHERE r.id = $1 AND p.organization_id = $2"
    ))
    .bind(repository_id)
    .bind(organization_id)
    .fetch_optional(&state.db)
    .await?;
    Ok(row.map(RepositoryRecord::from))
}

#[derive(Debug, Serialize, ToSchema)]
pub struct RepositoryListResponse {
    pub repositories: Vec<RepositoryRecord>,
}

#[utoipa::path(
    get,
    path = "/api/v1/repositories",
    tag = "repositories",
    responses(
        (status = 200, description = "Repositories of the caller's organization", body = RepositoryListResponse),
        (status = 401, description = "Unauthorized", body = ApiError)
    )
)]
pub async fn list_repositories(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<RepositoryListResponse>, ApiError> {
    let context = crate::api::auth::require_auth(&state, &headers).await?;
    let visible = crate::api::guards::visible_projects(&state, &context).await?;
    let rows = sqlx::query_as::<_, RepositoryRow>(&format!(
        "SELECT {COLUMNS} FROM repositories r JOIN projects p ON p.id = r.project_id \
         WHERE p.organization_id = $1 AND ($2::uuid[] IS NULL OR r.project_id IS NULL OR r.project_id = ANY($2)) ORDER BY r.created_at DESC"
    ))
    .bind(context.organization.id)
    .bind(visible.ids())
    .fetch_all(&state.db)
    .await
    .map_err(ApiError::internal)?;
    Ok(Json(RepositoryListResponse {
        repositories: rows.into_iter().map(RepositoryRecord::from).collect(),
    }))
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct CreateRepositoryPayload {
    #[serde(default, rename = "fullName")]
    pub full_name: Option<String>,
    #[serde(default, rename = "projectId")]
    pub project_id: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct RepositoryResponse {
    pub repository: RepositoryRecord,
}

/// Node's slug rule: optional github.com URL prefix and .git suffix stripped, then
/// `owner/name` with both parts in `[A-Za-z0-9_.-]` and neither a dot segment.
fn parse_github_slug(raw: &str) -> Option<(String, String, String)> {
    let mut text = raw.trim();
    for prefix in ["https://github.com/", "http://github.com/"] {
        if let Some(rest) = text.strip_prefix(prefix) {
            text = rest;
            break;
        }
    }
    if let Some(rest) = text
        .strip_suffix(".git")
        .or_else(|| text.strip_suffix(".GIT"))
    {
        text = rest;
    }
    let text = text.trim_end_matches('/');
    let mut parts = text.split('/');
    let owner = parts.next()?;
    let name = parts.next()?;
    if parts.next().is_some() {
        return None;
    }
    let valid = |part: &str| {
        !part.is_empty()
            && part.len() <= 100
            && part != "."
            && part != ".."
            && part
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
    };
    if valid(owner) && valid(name) {
        Some((
            owner.to_string(),
            name.to_string(),
            format!("{owner}/{name}"),
        ))
    } else {
        None
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/repositories",
    tag = "repositories",
    request_body = CreateRepositoryPayload,
    responses(
        (status = 201, description = "Repository connected", body = RepositoryResponse),
        (status = 400, description = "Validation error", body = crate::api::auth::NodeErrorBody),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Insufficient permissions", body = crate::api::auth::NodeErrorBody),
        (status = 409, description = "Already connected", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn create_repository(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<CreateRepositoryPayload>,
) -> Response {
    let context = match crate::api::auth::require_auth(&state, &headers).await {
        Ok(context) => context,
        Err(error) => return error.into_response(),
    };
    if let Err(response) = require_writer(context.role, "repos:write") {
        return response;
    }
    let Some((owner, name, full_name)) = payload.full_name.as_deref().and_then(parse_github_slug)
    else {
        return node_error(
            StatusCode::BAD_REQUEST,
            "Valid GitHub repository (owner/repo) is required",
        );
    };
    let Some(project_id) = payload
        .project_id
        .as_deref()
        .and_then(|raw| raw.trim().parse::<Uuid>().ok())
    else {
        return node_error(
            StatusCode::BAD_REQUEST,
            "Select an existing project to attach this repository",
        );
    };
    let project = match state.get_project_record(project_id).await {
        Ok(project) => project,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let Some(project) = project else {
        return node_error(
            StatusCode::BAD_REQUEST,
            "Select an existing project to attach this repository",
        );
    };
    if project.organization_id != context.organization.id
        || !crate::governance::can_access_project_id(&state, &context, Some(project_id)).await
    {
        return node_error(
            StatusCode::FORBIDDEN,
            "Access denied: you are not assigned to this project",
        );
    }
    let duplicate: Option<Uuid> = match sqlx::query_scalar(
        "SELECT id FROM repositories WHERE organization_id = $1 AND lower(full_name) = lower($2)",
    )
    .bind(context.organization.id)
    .bind(&full_name)
    .fetch_optional(&state.db)
    .await
    {
        Ok(duplicate) => duplicate,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    if duplicate.is_some() {
        return node_error(
            StatusCode::CONFLICT,
            format!("Repository {full_name} is already connected"),
        );
    }

    let app_token = state.github_app.read_token().await;
    let outcome = sync_github_repository(&owner, &name, app_token.or_else(github_token)).await;
    let now = Utc::now();
    let inserted = sqlx::query_as::<_, RepositoryRow>(
        r#"
        INSERT INTO repositories
            (organization_id, project_id, provider, owner, name, full_name, default_branch,
             visibility, url, sync_status, last_synced_at, last_sync_error, rate_limit_remaining,
             snapshot, created_at, updated_at)
        VALUES ($1, $2, 'github', $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $14)
        RETURNING id, project_id, provider, owner, name, full_name, default_branch, visibility,
                  url, local_path, sync_status, last_synced_at, last_sync_error,
                  rate_limit_remaining, index_status, last_indexed_at, indexed_commit_sha,
                  snapshot, created_at, updated_at
        "#,
    )
    .bind(context.organization.id)
    .bind(project_id)
    .bind(&owner)
    .bind(&name)
    .bind(&full_name)
    .bind(outcome.default_branch.as_deref().unwrap_or("main"))
    .bind(outcome.visibility.as_deref().unwrap_or("public"))
    .bind(
        outcome
            .html_url
            .clone()
            .unwrap_or_else(|| format!("https://github.com/{full_name}")),
    )
    .bind(if outcome.ok { "synced" } else { "error" })
    .bind(if outcome.ok { Some(now) } else { None })
    .bind(if outcome.ok {
        None
    } else {
        outcome.error.clone()
    })
    .bind(outcome.rate_limit_remaining)
    .bind(outcome.snapshot.clone())
    .bind(now)
    .fetch_one(&state.db)
    .await;
    match inserted {
        Ok(row) => (
            StatusCode::CREATED,
            Json(RepositoryResponse {
                repository: RepositoryRecord::from(row),
            }),
        )
            .into_response(),
        Err(error) => ApiError::internal(error).into_response(),
    }
}

pub(crate) fn github_token() -> Option<String> {
    std::env::var("KEPLER_GITHUB_TOKEN")
        .ok()
        .filter(|value| !value.trim().is_empty())
}

struct GithubOutcome {
    ok: bool,
    default_branch: Option<String>,
    visibility: Option<String>,
    html_url: Option<String>,
    rate_limit_remaining: Option<i32>,
    snapshot: Option<Value>,
    error: Option<String>,
}

struct GithubReply {
    ok: bool,
    data: Option<Value>,
    rate_limit_remaining: Option<i32>,
    error: Option<String>,
}

pub(crate) fn redact_token(message: &str, token: Option<&str>) -> String {
    match token {
        Some(token) if !token.is_empty() => message.replace(token, "[redacted]"),
        _ => message.to_string(),
    }
}

async fn github_get(client: &reqwest::Client, path: &str, token: Option<&str>) -> GithubReply {
    let url = format!("https://api.github.com{path}");
    let mut request = client
        .get(&url)
        .header("Accept", "application/vnd.github+json")
        .header("User-Agent", "AutCir-DevOps-Command-Center/1.0")
        .header("X-GitHub-Api-Version", "2022-11-28");
    if let Some(token) = token {
        request = request.bearer_auth(token);
    }
    let response = match request.send().await {
        Ok(response) => response,
        Err(_) => {
            return GithubReply {
                ok: false,
                data: None,
                rate_limit_remaining: None,
                error: Some("Network error calling GitHub API".to_string()),
            }
        }
    };
    let status = response.status();
    let rate_limit_remaining = response
        .headers()
        .get("x-ratelimit-remaining")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<i32>().ok());
    if !status.is_success() {
        let text = response.text().await.unwrap_or_default();
        let mut message = format!("GitHub API error ({})", status.as_u16());
        if let Ok(parsed) = serde_json::from_str::<Value>(&text) {
            if let Some(detail) = parsed.get("message").and_then(|v| v.as_str()) {
                message = format!("{message}: {detail}");
            }
        }
        return GithubReply {
            ok: false,
            data: None,
            rate_limit_remaining,
            error: Some(redact_token(&message, token)),
        };
    }
    match response.json::<Value>().await {
        Ok(data) => GithubReply {
            ok: true,
            data: Some(data),
            rate_limit_remaining,
            error: None,
        },
        Err(_) => GithubReply {
            ok: false,
            data: None,
            rate_limit_remaining,
            error: Some("Invalid JSON received from GitHub API".to_string()),
        },
    }
}

fn str_field(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_string()
}

fn arr_field<'a>(value: &'a Value, key: &str) -> Vec<&'a Value> {
    value
        .get(key)
        .and_then(|v| v.as_array())
        .map(|items| items.iter().collect())
        .unwrap_or_default()
}

async fn sync_github_repository(owner: &str, name: &str, token: Option<String>) -> GithubOutcome {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(12))
        .build()
        .unwrap_or_default();
    let base = format!("/repos/{}/{name}", percent_segment(owner));
    let repo = github_get(&client, &base, token.as_deref()).await;
    let Some(repo_data) = repo.data.clone().filter(|_| repo.ok) else {
        return GithubOutcome {
            ok: false,
            default_branch: None,
            visibility: None,
            html_url: None,
            rate_limit_remaining: repo.rate_limit_remaining,
            snapshot: None,
            error: repo
                .error
                .or_else(|| Some("Failed to read repository metadata from GitHub".to_string())),
        };
    };

    let branches = github_get(
        &client,
        &format!("{base}/branches?per_page=15"),
        token.as_deref(),
    )
    .await;
    let commits = github_get(
        &client,
        &format!("{base}/commits?per_page=10"),
        token.as_deref(),
    )
    .await;
    let pulls = github_get(
        &client,
        &format!("{base}/pulls?state=all&per_page=15"),
        token.as_deref(),
    )
    .await;
    let issues = github_get(
        &client,
        &format!("{base}/issues?state=open&per_page=15"),
        token.as_deref(),
    )
    .await;
    let runs = github_get(
        &client,
        &format!("{base}/actions/runs?per_page=10"),
        token.as_deref(),
    )
    .await;
    let releases = github_get(
        &client,
        &format!("{base}/releases?per_page=5"),
        token.as_deref(),
    )
    .await;

    let short = |text: &str| text.chars().take(7).collect::<String>();
    let branches_json: Vec<Value> = branches
        .data
        .as_ref()
        .and_then(|v| v.as_array())
        .map(|items| {
            items
                .iter()
                .map(|b| {
                    json!({
                        "name": str_field(b, "name"),
                        "sha": short(b.pointer("/commit/sha").and_then(|v| v.as_str()).unwrap_or_default()),
                        "protected": b.get("protected").and_then(|v| v.as_bool()).unwrap_or(false),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let commits_json: Vec<Value> = commits
        .data
        .as_ref()
        .and_then(|v| v.as_array())
        .map(|items| {
            items
                .iter()
                .map(|c| {
                    json!({
                        "sha": short(&str_field(c, "sha")),
                        "message": str_field2(c, "/commit/message").split('\n').next().unwrap_or_default(),
                        "author": c.pointer("/commit/author/name").and_then(|v| v.as_str()).unwrap_or("unknown"),
                        "date": c.pointer("/commit/author/date").and_then(|v| v.as_str()).unwrap_or_default(),
                        "url": str_field(c, "html_url"),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let pulls_json: Vec<Value> = pulls
        .data
        .as_ref()
        .and_then(|v| v.as_array())
        .map(|items| {
            items
                .iter()
                .map(|pr| {
                    let merged = pr.get("merged_at").and_then(|v| v.as_str()).is_some_and(|s| !s.is_empty());
                    let state = if merged {
                        "merged"
                    } else if str_field(pr, "state") == "open" {
                        "open"
                    } else {
                        "closed"
                    };
                    json!({
                        "number": pr.get("number").and_then(|v| v.as_i64()).unwrap_or_default(),
                        "title": str_field(pr, "title"),
                        "state": state,
                        "draft": pr.get("draft").and_then(|v| v.as_bool()).unwrap_or(false),
                        "author": pr.pointer("/user/login").and_then(|v| v.as_str()).unwrap_or("unknown"),
                        "headRef": pr.pointer("/head/ref").and_then(|v| v.as_str()).unwrap_or_default(),
                        "baseRef": pr.pointer("/base/ref").and_then(|v| v.as_str()).unwrap_or_default(),
                        "updatedAt": str_field(pr, "updated_at"),
                        "url": str_field(pr, "html_url"),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let issues_json: Vec<Value> = issues
        .data
        .as_ref()
        .and_then(|v| v.as_array())
        .map(|items| {
            items
                .iter()
                .filter(|i| i.get("pull_request").is_none())
                .map(|i| {
                    let labels: Vec<String> = i
                        .get("labels")
                        .and_then(|v| v.as_array())
                        .map(|labels| {
                            labels
                                .iter()
                                .filter_map(|l| l.get("name").and_then(|v| v.as_str()).map(str::to_string))
                                .collect()
                        })
                        .unwrap_or_default();
                    json!({
                        "number": i.get("number").and_then(|v| v.as_i64()).unwrap_or_default(),
                        "title": str_field(i, "title"),
                        "state": str_field(i, "state"),
                        "author": i.pointer("/user/login").and_then(|v| v.as_str()).unwrap_or("unknown"),
                        "labels": labels,
                        "updatedAt": str_field(i, "updated_at"),
                        "url": str_field(i, "html_url"),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let runs_json: Vec<Value> = runs
        .data
        .as_ref()
        .map(|data| arr_field(data, "workflow_runs"))
        .unwrap_or_default()
        .iter()
        .map(|w| {
            json!({
                "id": w.get("id").and_then(|v| v.as_i64()).unwrap_or_default(),
                "name": w.get("name").and_then(|v| v.as_str()).filter(|s| !s.is_empty()).unwrap_or("Workflow"),
                "status": w.get("status").and_then(|v| v.as_str()).filter(|s| !s.is_empty()).unwrap_or("unknown"),
                "conclusion": w.get("conclusion").cloned().unwrap_or(Value::Null),
                "branch": str_field(w, "head_branch"),
                "commitSha": short(&str_field(w, "head_sha")),
                "updatedAt": str_field(w, "updated_at"),
                "url": w.get("html_url").and_then(|v| v.as_str()).map(str::to_string).unwrap_or_else(|| str_field(&repo_data, "html_url")),
            })
        })
        .collect();
    let releases_json: Vec<Value> = releases
        .data
        .as_ref()
        .and_then(|v| v.as_array())
        .map(|items| {
            items
                .iter()
                .map(|r| {
                    let tag = str_field(r, "tag_name");
                    json!({
                        "id": r.get("id").and_then(|v| v.as_i64()).unwrap_or_default(),
                        "tagName": tag,
                        "name": r.get("name").and_then(|v| v.as_str()).filter(|s| !s.is_empty()).unwrap_or(&tag),
                        "draft": r.get("draft").and_then(|v| v.as_bool()).unwrap_or(false),
                        "prerelease": r.get("prerelease").and_then(|v| v.as_bool()).unwrap_or(false),
                        "publishedAt": str_field(r, "published_at"),
                        "url": str_field(r, "html_url"),
                    })
                })
                .collect()
        })
        .unwrap_or_default();

    let snapshot = json!({
        "description": str_field(&repo_data, "description"),
        "stars": repo_data.get("stargazers_count").and_then(|v| v.as_i64()).unwrap_or_default(),
        "openIssuesCount": repo_data.get("open_issues_count").and_then(|v| v.as_i64()).unwrap_or_default(),
        "language": repo_data.get("language").cloned().unwrap_or(Value::Null),
        "pushedAt": repo_data.get("pushed_at").cloned().unwrap_or(Value::Null),
        "branches": branches_json,
        "recentCommits": commits_json,
        "pullRequests": pulls_json,
        "issues": issues_json,
        "workflowRuns": runs_json,
        "releases": releases_json,
    });

    GithubOutcome {
        ok: true,
        default_branch: Some(str_field(&repo_data, "default_branch")),
        visibility: Some(
            if repo_data
                .get("private")
                .and_then(|v| v.as_bool())
                .unwrap_or(false)
            {
                "private".to_string()
            } else {
                "public".to_string()
            },
        ),
        html_url: Some(str_field(&repo_data, "html_url")),
        rate_limit_remaining: releases
            .rate_limit_remaining
            .or(runs.rate_limit_remaining)
            .or(repo.rate_limit_remaining),
        snapshot: Some(snapshot),
        error: None,
    }
}

fn str_field2(value: &Value, pointer: &str) -> String {
    value
        .pointer(pointer)
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_string()
}

fn percent_segment(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                out.push(byte as char)
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

#[utoipa::path(
    post,
    path = "/api/v1/repositories/{repository_id}/sync",
    tag = "repositories",
    params(("repository_id" = Uuid, Path, description = "Repository identifier")),
    responses(
        (status = 200, description = "Repository synced", body = RepositoryResponse),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Insufficient permissions", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "Repository not found", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn sync_repository(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(repository_id): AxumPath<Uuid>,
) -> Response {
    let context = match crate::api::auth::require_auth(&state, &headers).await {
        Ok(context) => context,
        Err(error) => return error.into_response(),
    };
    if let Err(response) = require_writer(context.role, "repos:sync") {
        return response;
    }
    let Some(existing) =
        (match load_repository(&state, context.organization.id, repository_id).await {
            Ok(row) => row,
            Err(error) => return ApiError::internal(error).into_response(),
        })
    else {
        return node_error(StatusCode::NOT_FOUND, "Repository not found");
    };
    if !crate::governance::can_access_project_id(&state, &context, Some(existing.project_id)).await
    {
        return node_error(StatusCode::NOT_FOUND, "Repository not found");
    }
    if existing.provider != "github" {
        let updated = touch_sync_error(
            &state,
            repository_id,
            "Local repositories do not sync from GitHub",
        )
        .await;
        return match updated {
            Ok(record) => Json(RepositoryResponse { repository: record }).into_response(),
            Err(error) => ApiError::internal(error).into_response(),
        };
    }
    let app_token = state.github_app.read_token().await;
    let outcome = sync_github_repository(
        &existing.owner,
        &existing.name,
        app_token.or_else(github_token),
    )
    .await;
    let now = Utc::now();
    let updated = sqlx::query_as::<_, RepositoryRow>(&format!(
        "UPDATE repositories r SET sync_status = $3, updated_at = $4, \
         rate_limit_remaining = COALESCE($5, rate_limit_remaining), \
         snapshot = CASE WHEN $6 THEN $7 ELSE snapshot END, \
         default_branch = CASE WHEN $6 THEN $8 ELSE default_branch END, \
         visibility = CASE WHEN $6 THEN $9 ELSE visibility END, \
         last_synced_at = CASE WHEN $6 THEN $4 ELSE last_synced_at END, \
         last_sync_error = CASE WHEN $6 THEN NULL ELSE $10 END \
         WHERE id = $1 AND organization_id = $2 \
         RETURNING {COLUMNS}"
    ))
    .bind(repository_id)
    .bind(context.organization.id)
    .bind(if outcome.ok { "synced" } else { "error" })
    .bind(now)
    .bind(outcome.rate_limit_remaining)
    .bind(outcome.ok)
    .bind(outcome.snapshot.clone())
    .bind(
        outcome
            .default_branch
            .as_deref()
            .unwrap_or(&existing.default_branch),
    )
    .bind(
        outcome
            .visibility
            .as_deref()
            .unwrap_or(&existing.visibility),
    )
    .bind(if outcome.ok {
        None
    } else {
        outcome.error.as_deref()
    })
    .fetch_one(&state.db)
    .await;
    match updated {
        Ok(row) => Json(RepositoryResponse {
            repository: RepositoryRecord::from(row),
        })
        .into_response(),
        Err(error) => ApiError::internal(error).into_response(),
    }
}

async fn touch_sync_error(
    state: &AppState,
    repository_id: Uuid,
    message: &str,
) -> anyhow::Result<RepositoryRecord> {
    let row = sqlx::query_as::<_, RepositoryRow>(
        "UPDATE repositories SET sync_status = 'error', last_sync_error = $2, updated_at = now() \
         WHERE id = $1 \
         RETURNING id, project_id, provider, owner, name, full_name, default_branch, visibility, \
                  url, local_path, sync_status, last_synced_at, last_sync_error, \
                  rate_limit_remaining, index_status, last_indexed_at, indexed_commit_sha, \
                  snapshot, created_at, updated_at",
    )
    .bind(repository_id)
    .bind(message)
    .fetch_one(&state.db)
    .await?;
    Ok(RepositoryRecord::from(row))
}

#[utoipa::path(
    delete,
    path = "/api/v1/repositories/{repository_id}",
    tag = "repositories",
    params(("repository_id" = Uuid, Path, description = "Repository identifier")),
    responses(
        (status = 200, description = "Repository deleted", body = crate::api::auth::OkResponse),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Insufficient permissions", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "Repository not found", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn delete_repository(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(repository_id): AxumPath<Uuid>,
) -> Response {
    let context = match crate::api::auth::require_auth(&state, &headers).await {
        Ok(context) => context,
        Err(error) => return error.into_response(),
    };
    if let Err(response) = require_writer(context.role, "repos:write") {
        return response;
    }
    let repository = match load_repository(&state, context.organization.id, repository_id).await {
        Ok(Some(repository)) => repository,
        Ok(None) => return node_error(StatusCode::NOT_FOUND, "Repository not found"),
        Err(error) => return ApiError::internal(error).into_response(),
    };
    if !crate::governance::can_access_project_id(&state, &context, Some(repository.project_id))
        .await
    {
        return node_error(StatusCode::NOT_FOUND, "Repository not found");
    }
    let mut tx = match state.db.begin().await {
        Ok(tx) => tx,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    // Remove the knowledge rows this repository produced so the code map does not keep
    // reporting a disconnected repository. Nodes and edges cascade with the knowledge repository.
    if let Err(error) = sqlx::query(
        "DELETE FROM knowledge_repositories WHERE organization_id = $1 AND project_id = $2 \
         AND (($3::text IS NOT NULL AND root_path = $3) \
              OR lower(name) = lower($4) OR lower(name) = lower($5))",
    )
    .bind(context.organization.id)
    .bind(repository.project_id)
    .bind(repository.local_path.as_deref())
    .bind(&repository.full_name)
    .bind(&repository.name)
    .execute(&mut *tx)
    .await
    {
        return ApiError::internal(error).into_response();
    }
    if let Err(error) =
        sqlx::query("DELETE FROM repositories WHERE id = $1 AND organization_id = $2")
            .bind(repository_id)
            .bind(context.organization.id)
            .execute(&mut *tx)
            .await
    {
        return ApiError::internal(error).into_response();
    }
    match tx.commit().await {
        Ok(()) => Json(crate::api::auth::OkResponse { ok: true }).into_response(),
        Err(error) => ApiError::internal(error).into_response(),
    }
}

#[derive(Debug, Deserialize)]
pub struct FoldersQuery {
    pub path: Option<String>,
}

fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
}

fn list_folders(requested: Option<&str>) -> Option<Value> {
    let home = home_dir()?;
    let home_real = std::fs::canonicalize(&home).ok()?;
    let wanted = requested.unwrap_or_default();
    let joined = if wanted.is_empty() {
        home_real.clone()
    } else {
        let path = PathBuf::from(wanted);
        if path.is_absolute() {
            path
        } else {
            home_real.join(path)
        }
    };
    let path = std::fs::canonicalize(&joined).ok()?;
    if path != home_real && !path.starts_with(&home_real) {
        return None;
    }
    let mut folders: Vec<Value> = Vec::new();
    let entries = std::fs::read_dir(&path).ok()?;
    let mut names: Vec<(String, PathBuf, bool)> = Vec::new();
    for entry in entries.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        let name = entry.file_name().to_string_lossy().into_owned();
        if !file_type.is_dir() || name.starts_with('.') || name == "node_modules" {
            continue;
        }
        let full = entry.path();
        names.push((name, full.clone(), full.join(".git").exists()));
    }
    names.sort_by(|a, b| a.0.cmp(&b.0));
    names.truncate(500);
    for (name, full, git) in names {
        folders.push(json!({
            "name": name,
            "path": full.display().to_string(),
            "git": git,
        }));
    }
    Some(json!({
        "path": path.display().to_string(),
        "parent": if path == home_real { Value::Null } else { json!(path.parent().map(|p| p.display().to_string())) },
        "folders": folders,
    }))
}

#[utoipa::path(
    get,
    path = "/api/v1/repositories/attach-local/folders",
    tag = "repositories",
    params(("path" = Option<String>, Query, description = "Folder to open inside the home directory")),
    responses(
        (status = 200, description = "Folder listing", body = Value),
        (status = 400, description = "Folder cannot be opened", body = crate::api::auth::NodeErrorBody),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Insufficient permissions", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn list_folders_handler(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<FoldersQuery>,
) -> Response {
    let context = match crate::api::auth::require_auth(&state, &headers).await {
        Ok(context) => context,
        Err(error) => return error.into_response(),
    };
    if let Err(response) = require_writer(context.role, "repos:write") {
        return response;
    }
    if let Err(response) = host_gate() {
        return response;
    }
    match list_folders(query.path.as_deref()) {
        Some(listing) => Json(listing).into_response(),
        None => node_error(StatusCode::BAD_REQUEST, "That folder cannot be opened"),
    }
}

async fn git_output(cwd: &Path, args: &[&str]) -> Option<String> {
    let output = tokio::time::timeout(
        Duration::from_secs(5),
        tokio::process::Command::new("git")
            .args(args)
            .current_dir(cwd)
            .stdin(Stdio::null())
            .output(),
    )
    .await
    .ok()?
    .ok()?;
    if !output.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

struct GitMeta {
    is_git_repo: bool,
    branch: String,
    commit_sha: String,
    github_slug: Option<String>,
}

async fn inspect_local_git(cwd: &Path) -> GitMeta {
    let Some(commit_sha) = git_output(cwd, &["rev-parse", "HEAD"]).await else {
        let digest = Sha256::digest(cwd.display().to_string().as_bytes());
        let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
        return GitMeta {
            is_git_repo: false,
            branch: "local".to_string(),
            commit_sha: format!("local-{}", &hex[..12]),
            github_slug: None,
        };
    };
    let branch = match git_output(cwd, &["branch", "--show-current"]).await {
        Some(branch) if !branch.is_empty() => branch,
        _ => git_output(cwd, &["rev-parse", "--abbrev-ref", "HEAD"])
            .await
            .unwrap_or_else(|| "HEAD".to_string()),
    };
    let origin = git_output(cwd, &["config", "--get", "remote.origin.url"]).await;
    let github_slug = origin.and_then(|url| parse_remote_github_slug(&url));
    GitMeta {
        is_git_repo: true,
        branch,
        commit_sha,
        github_slug,
    }
}

fn parse_remote_github_slug(url: &str) -> Option<String> {
    let trimmed = url.trim();
    let rest = trimmed
        .strip_prefix("https://github.com/")
        .or_else(|| trimmed.strip_prefix("git@github.com:"))
        .or_else(|| trimmed.strip_prefix("ssh://git@github.com/"))?;
    parse_github_slug(rest).map(|(_, _, full)| full)
}

pub(crate) fn validate_local_path(input: &str) -> Result<PathBuf, String> {
    let trimmed = input.trim();
    if trimmed.is_empty() || trimmed.contains('\0') {
        return Err("Invalid local repository path".to_string());
    }
    let resolved = if Path::new(trimmed).is_absolute() {
        PathBuf::from(trimmed)
    } else {
        std::env::current_dir()
            .map_err(|_| "Unable to inspect local repository directory".to_string())?
            .join(trimmed)
    };
    let canonical = std::fs::canonicalize(&resolved)
        .map_err(|_| format!("Path does not exist: {}", resolved.display()))?;
    if !canonical.is_dir() {
        return Err("Local repository path must be a directory".to_string());
    }
    refuse_whole_home(&canonical)?;
    Ok(canonical)
}

/// Agents work on every file of a project: the whole home, or a folder above it, would hand them
/// everything the owner has. Every way to attach a folder goes through here.
pub(crate) fn refuse_whole_home(canonical: &Path) -> Result<(), String> {
    let home = home_dir().and_then(|home| std::fs::canonicalize(home).ok());
    refuse_folder_above(canonical, home.as_deref())
}

fn refuse_folder_above(folder: &Path, home: Option<&Path>) -> Result<(), String> {
    if home.is_some_and(|home| home.starts_with(folder)) {
        return Err(
            "This is your whole home folder, not a project. Choose the folder of the project inside it."
                .to_string(),
        );
    }
    Ok(())
}

fn name_taken_response(constraint: Option<&str>, name: &str) -> Option<Response> {
    if constraint == Some("idx_repositories_org_full_name") {
        return Some(node_error(
            StatusCode::CONFLICT,
            format!(
                "The name \"{name}\" is already used by another folder of this organization. \
                 Choose a different name."
            ),
        ));
    }
    None
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct AttachLocalPayload {
    #[serde(default, rename = "projectId")]
    pub project_id: Option<String>,
    #[serde(default, rename = "localPath")]
    pub local_path: Option<String>,
    #[serde(default, rename = "useWorkspaceRoot")]
    pub use_workspace_root: Option<bool>,
    #[serde(default)]
    pub name: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct AttachLocalResponse {
    pub repository: RepositoryRecord,
    #[serde(rename = "alreadyAttached", skip_serializing_if = "Option::is_none")]
    pub already_attached: Option<bool>,
}

#[utoipa::path(
    post,
    path = "/api/v1/repositories/attach-local",
    tag = "repositories",
    request_body = AttachLocalPayload,
    responses(
        (status = 201, description = "Local repository attached", body = AttachLocalResponse),
        (status = 200, description = "Already attached", body = AttachLocalResponse),
        (status = 400, description = "Validation error", body = crate::api::auth::NodeErrorBody),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Insufficient permissions", body = crate::api::auth::NodeErrorBody),
        (status = 409, description = "The name belongs to another folder", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn attach_local(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<AttachLocalPayload>,
) -> Response {
    let context = match crate::api::auth::require_auth(&state, &headers).await {
        Ok(context) => context,
        Err(error) => return error.into_response(),
    };
    if let Err(response) = require_writer(context.role, "repos:write") {
        return response;
    }
    if let Err(response) = host_gate() {
        return response;
    }
    let Some(project_id) = payload
        .project_id
        .as_deref()
        .and_then(|raw| raw.trim().parse::<Uuid>().ok())
    else {
        return node_error(
            StatusCode::BAD_REQUEST,
            "Select an existing project to attach this local repository",
        );
    };
    let project = match state.get_project_record(project_id).await {
        Ok(project) => project,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let Some(project) = project else {
        return node_error(
            StatusCode::BAD_REQUEST,
            "Select an existing project to attach this local repository",
        );
    };
    if project.organization_id != context.organization.id
        || !crate::governance::can_access_project_id(&state, &context, Some(project_id)).await
    {
        return node_error(
            StatusCode::FORBIDDEN,
            "Access denied: you are not assigned to this project",
        );
    }

    let use_current =
        payload.use_workspace_root == Some(true) || payload.local_path.as_deref() == Some(".");
    let requested = if use_current {
        match std::env::current_dir() {
            Ok(cwd) => cwd.to_string_lossy().into_owned(),
            Err(_) => return node_error(StatusCode::BAD_REQUEST, "Invalid local repository path"),
        }
    } else {
        payload.local_path.clone().unwrap_or_default()
    };
    let resolved = match validate_local_path(&requested) {
        Ok(resolved) => resolved,
        Err(message) => return node_error(StatusCode::BAD_REQUEST, message),
    };
    let resolved_text = resolved.display().to_string();

    let existing = match sqlx::query_as::<_, RepositoryRow>(&format!(
        "SELECT {COLUMNS} FROM repositories r \
         WHERE r.project_id = $1 AND r.local_path = $2"
    ))
    .bind(project_id)
    .bind(&resolved_text)
    .fetch_optional(&state.db)
    .await
    {
        Ok(existing) => existing,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    if let Some(row) = existing {
        return Json(AttachLocalResponse {
            repository: RepositoryRecord::from(row),
            already_attached: Some(true),
        })
        .into_response();
    }

    let meta = inspect_local_git(&resolved).await;
    if let Some(slug) = &meta.github_slug {
        let remote = match sqlx::query_as::<_, RepositoryRow>(&format!(
            "SELECT {COLUMNS} FROM repositories r \
             WHERE r.project_id = $1 AND r.provider = 'github' AND lower(r.full_name) = lower($2)"
        ))
        .bind(project_id)
        .bind(slug)
        .fetch_optional(&state.db)
        .await
        {
            Ok(remote) => remote,
            Err(error) => return ApiError::internal(error).into_response(),
        };
        if remote.is_some() {
            let linked = sqlx::query_as::<_, RepositoryRow>(&format!(
                "UPDATE repositories r SET local_path = $3, updated_at = now() \
                 WHERE project_id = $1 AND provider = 'github' AND lower(full_name) = lower($2) \
                 RETURNING {COLUMNS}"
            ))
            .bind(project_id)
            .bind(slug)
            .bind(&resolved_text)
            .fetch_one(&state.db)
            .await;
            return match linked {
                Ok(row) => Json(AttachLocalResponse {
                    repository: RepositoryRecord::from(row),
                    already_attached: Some(true),
                })
                .into_response(),
                Err(error) => ApiError::internal(error).into_response(),
            };
        }
    }

    let dir_name = resolved
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "workspace".to_string());
    let custom_name = payload
        .name
        .as_deref()
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .unwrap_or(&dir_name)
        .to_string();
    let full_name = format!("local/{custom_name}");
    let now = Utc::now();
    let short7 = |text: &str| text.chars().take(7).collect::<String>();
    let snapshot = json!({
        "description": if meta.is_git_repo {
            format!("Local Git repository ({} @ {})", meta.branch, &meta.commit_sha[..8.min(meta.commit_sha.len())])
        } else {
            "Local workspace directory".to_string()
        },
        "stars": 0,
        "openIssuesCount": 0,
        "language": Value::Null,
        "pushedAt": now.to_rfc3339(),
        "branches": [{ "name": meta.branch, "sha": short7(&meta.commit_sha), "protected": false }],
        "recentCommits": if meta.is_git_repo {
            json!([{ "sha": short7(&meta.commit_sha), "message": "Current local HEAD", "author": "local", "date": now.to_rfc3339(), "url": "" }])
        } else {
            json!([])
        },
        "pullRequests": [],
        "issues": [],
        "workflowRuns": [],
        "releases": [],
    });
    let inserted = sqlx::query_as::<_, RepositoryRow>(
        r#"
        INSERT INTO repositories
            (organization_id, project_id, provider, owner, name, full_name, default_branch,
             visibility, url, local_path, sync_status, last_synced_at, index_status, snapshot,
             created_at, updated_at)
        VALUES ($1, $2, 'local', 'local', $3, $4, $5, 'private', $6, $7, 'synced', $8, 'not_indexed', $9, $8, $8)
        RETURNING id, project_id, provider, owner, name, full_name, default_branch, visibility,
                  url, local_path, sync_status, last_synced_at, last_sync_error,
                  rate_limit_remaining, index_status, last_indexed_at, indexed_commit_sha,
                  snapshot, created_at, updated_at
        "#,
    )
    .bind(context.organization.id)
    .bind(project_id)
    .bind(&custom_name)
    .bind(&full_name)
    .bind(&meta.branch)
    .bind(format!("file://{resolved_text}"))
    .bind(&resolved_text)
    .bind(now)
    .bind(snapshot)
    .fetch_one(&state.db)
    .await;
    match inserted {
        Ok(row) => (
            StatusCode::CREATED,
            Json(AttachLocalResponse {
                repository: RepositoryRecord::from(row),
                already_attached: None,
            }),
        )
            .into_response(),
        Err(error) => {
            if let Some(response) = name_taken_response(
                error.as_database_error().and_then(|db| db.constraint()),
                &custom_name,
            ) {
                return response;
            }
            ApiError::internal(error).into_response()
        }
    }
}

#[derive(Debug, Deserialize, Default, ToSchema)]
pub struct ReadRepositoryPayload {
    /// Reads every file again, even when the commit is the one already read.
    #[serde(default)]
    pub again: bool,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct IndexOutcome {
    pub repository: RepositoryRecord,
    /// How many source files the index holds.
    pub files: i32,
    /// The commit was already read, so no file was opened.
    pub unchanged: bool,
}

#[utoipa::path(
    post,
    path = "/api/v1/repositories/{repository_id}/index",
    tag = "repositories",
    params(("repository_id" = Uuid, Path, description = "Repository identifier")),
    request_body = ReadRepositoryPayload,
    responses(
        (status = 200, description = "Repository indexed", body = IndexOutcome),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Insufficient permissions", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "Repository not found", body = crate::api::auth::NodeErrorBody),
        (status = 501, description = "Remote indexing not available", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn index_repository(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(repository_id): AxumPath<Uuid>,
    Json(payload): Json<ReadRepositoryPayload>,
) -> Response {
    let context = match crate::api::auth::require_auth(&state, &headers).await {
        Ok(context) => context,
        Err(error) => return error.into_response(),
    };
    if let Err(response) = require_writer(context.role, "repos:sync") {
        return response;
    }
    if let Err(response) = host_gate() {
        return response;
    }
    let repository = match load_repository(&state, context.organization.id, repository_id).await {
        Ok(Some(repository)) => repository,
        Ok(None) => return node_error(StatusCode::NOT_FOUND, "Repository not found"),
        Err(error) => return ApiError::internal(error).into_response(),
    };
    if !crate::governance::can_access_project_id(&state, &context, Some(repository.project_id))
        .await
    {
        return node_error(StatusCode::NOT_FOUND, "Repository not found");
    }
    let Some(local_path) = repository.local_path.clone() else {
        return node_error(
            StatusCode::NOT_IMPLEMENTED,
            "Indexing a remote repository from the control plane is not available yet",
        );
    };
    let root = PathBuf::from(&local_path);
    let head = kepler_knowledge_engine::detect_git_head(&root);
    let organization_id = context.organization.id;
    let project_id = repository.project_id;
    let repo_name = repository.full_name.clone();
    let known = match head.clone().filter(|_| !payload.again) {
        Some(commit) => {
            state
                .knowledge
                .unchanged(organization_id, Some(project_id), &local_path, &commit)
                .await
        }
        None => Ok(None),
    };
    let (commit_sha, files, unchanged) = match known {
        Ok(Some((record, _, _))) => (
            head.clone().unwrap_or_default(),
            record.files_indexed.max(0),
            true,
        ),
        Ok(None) => {
            let root_clone = root.clone();
            let indexed = tokio::task::spawn_blocking(move || {
                kepler_knowledge_engine::index_repository(&root_clone)
            })
            .await;
            let kg = match indexed {
                Ok(Ok(kg)) => kg,
                Ok(Err(error)) => {
                    return node_error(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        redact_token(&error.to_string(), github_token().as_deref()),
                    )
                }
                Err(error) => return ApiError::internal(error).into_response(),
            };
            let commit_sha = head.clone().unwrap_or_else(|| "local".to_string());
            if let Err(error) = state
                .knowledge
                .persist_snapshot(organization_id, Some(project_id), &repo_name, &kg.snapshot)
                .await
            {
                return ApiError::internal(error).into_response();
            }
            let files = i32::try_from(kg.snapshot.files_indexed).unwrap_or(i32::MAX);
            (commit_sha, files, false)
        }
        Err(error) => return ApiError::internal(error).into_response(),
    };

    let now = Utc::now();
    let updated = sqlx::query_as::<_, RepositoryRow>(&format!(
        "UPDATE repositories r SET index_status = 'indexed', last_indexed_at = $3, \
         indexed_commit_sha = $4, updated_at = $3 \
         WHERE id = $1 AND organization_id = $2 \
         RETURNING {COLUMNS}"
    ))
    .bind(repository_id)
    .bind(organization_id)
    .bind(now)
    .bind(&commit_sha)
    .fetch_one(&state.db)
    .await;
    let row = match updated {
        Ok(row) => row,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    Json(IndexOutcome {
        repository: RepositoryRecord::from(row),
        files,
        unchanged,
    })
    .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_whole_home_and_what_is_above_it_are_never_a_project() {
        let home = Some(Path::new("/home/someone"));
        for folder in ["/", "/home", "/home/someone"] {
            assert!(
                refuse_folder_above(Path::new(folder), home).is_err(),
                "{folder}"
            );
        }
        for folder in ["/home/someone/shop", "/home/someone-else", "/srv/shop"] {
            assert!(
                refuse_folder_above(Path::new(folder), home).is_ok(),
                "{folder}"
            );
        }
    }

    #[test]
    fn github_slugs_follow_the_node_rules() {
        assert_eq!(
            parse_github_slug("octocat/Hello-World"),
            Some((
                "octocat".into(),
                "Hello-World".into(),
                "octocat/Hello-World".into()
            ))
        );
        assert_eq!(
            parse_github_slug("https://github.com/octocat/Hello-World.git"),
            Some((
                "octocat".into(),
                "Hello-World".into(),
                "octocat/Hello-World".into()
            ))
        );
        assert_eq!(parse_github_slug("not-a-slug"), None);
        assert_eq!(parse_github_slug("../escape"), None);
        assert_eq!(parse_github_slug("owner/"), None);
        assert_eq!(parse_github_slug("a/b/c"), None);
    }

    #[test]
    fn remote_urls_parse_to_slugs() {
        assert_eq!(
            parse_remote_github_slug("git@github.com:octocat/Hello-World.git").as_deref(),
            Some("octocat/Hello-World")
        );
        assert_eq!(
            parse_remote_github_slug("https://github.com/octocat/Hello-World.git").as_deref(),
            Some("octocat/Hello-World")
        );
        assert_eq!(parse_remote_github_slug("https://example.com/a/b"), None);
    }

    #[tokio::test]
    async fn a_taken_folder_name_answers_409() {
        let response = name_taken_response(Some("idx_repositories_org_full_name"), "notes")
            .expect("a taken folder name should answer 409");
        assert_eq!(response.status(), StatusCode::CONFLICT);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let text = String::from_utf8_lossy(&body);
        assert!(text.contains("notes"));
        assert!(text.contains("already used"));
        assert!(text.contains("different name"));

        assert!(name_taken_response(Some("another_index"), "notes").is_none());
        assert!(name_taken_response(None, "notes").is_none());
    }
}
