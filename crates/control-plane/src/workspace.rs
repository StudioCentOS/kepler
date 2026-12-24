//! The workspace surface over an attached local checkout (R3c): file listing, reading,
//! saving and searching, git diff, live code intelligence, the allowlisted shell runner
//! and editor plugin actions.
//!
//! Deliberate hardenings over the Node handlers, recorded here so nobody "fixes" them back
//! into parity bugs: the root is always an explicitly attached repository of the caller's
//! organization (no cross-project fallback, no server-cwd fallback), paths are canonicalised
//! and must stay inside the root, `.git` and `.env*` segments are denied on read and write
//! alike, child processes run with a sanitised environment, and the host surface is closed
//! unless the bind is loopback or `KEPLER_ALLOW_HOST_WORKSPACE` opts in.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::path::{Component, Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::{
    extract::{Path as AxumPath, Query, State},
    http::{HeaderMap, StatusCode},
    response::{
        sse::{Event as SseEvent, KeepAlive, Sse},
        IntoResponse, Response,
    },
    routing::{get, post},
    Json, Router,
};
use chrono::{DateTime, Utc};
use kepler_agent_runtime::places::{AgentAtWork, AgentKind, AgentPlaces};
use kepler_terminal_engine::{
    unit, TerminalManager, TerminalMode, TerminalSession, TerminalSpawnConfig,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{
    api::{auth::node_error, guards},
    auth::AuthContext,
    error::ApiError,
    processes::Processes,
    repositories::{github_token, host_workspace_allowed, redact_token},
    state::AppState,
};

const SKIP_DIRS: &[&str] = &[
    "node_modules",
    ".git",
    "dist",
    "out",
    "build",
    ".next",
    ".playwright-cli",
    "coverage",
];
const BINARY_EXTS: &[&str] = &[
    ".png", ".jpg", ".jpeg", ".gif", ".webp", ".ico", ".woff", ".woff2", ".ttf", ".sqlite", ".db",
    ".lock", ".pdf", ".zip",
];

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/workspace/files", get(list_files))
        .route("/api/v1/workspace/file", get(read_file).put(save_file))
        .route("/api/v1/workspace/file/apply-diff", post(apply_diff_hunk))
        .route("/api/v1/workspace/search", get(search_files))
        .route("/api/v1/workspace/git-diff", get(git_diff))
        .route("/api/v1/workspace/code-intel", post(code_intel))
        .route("/api/v1/workspace/shell/exec", post(shell_exec))
        .route("/api/v1/workspace/plugin-action", post(plugin_action))
        .route("/api/v1/workspace/attach-current", post(attach_current))
        .route("/api/v1/workspace/clone-github", post(clone_github))
        .route(
            "/api/v1/workspace/worktrees",
            get(list_worktrees)
                .post(create_worktree)
                .delete(remove_worktree),
        )
        .route("/api/v1/workspace/worktrees/diff", get(worktree_diff))
        .route("/api/v1/workspace/worktrees/merge", post(merge_worktree))
        .route(
            "/api/v1/workspace/pty/sessions",
            get(list_pty_sessions).post(create_pty_session),
        )
        .route(
            "/api/v1/workspace/pty/sessions/{session_id}/stream",
            get(stream_pty_session),
        )
        .route(
            "/api/v1/workspace/pty/sessions/{session_id}/input",
            post(pty_input),
        )
        .route(
            "/api/v1/workspace/pty/sessions/{session_id}/resize",
            post(pty_resize),
        )
        .route(
            "/api/v1/workspace/pty/sessions/{session_id}",
            axum::routing::delete(pty_close),
        )
}

pub(crate) struct Root {
    pub full_name: String,
    pub path: PathBuf,
    pub repository_id: Option<Uuid>,
    pub project_id: Option<Uuid>,
}

/// The folder of a repository or of a project, for somebody who may open that project.
pub(crate) async fn resolve_root(
    state: &AppState,
    context: &AuthContext,
    project_id: Option<Uuid>,
    repository_id: Option<Uuid>,
) -> Result<Option<Root>, ApiError> {
    let row = if let Some(repository_id) = repository_id {
        sqlx::query_as::<_, (String, String, Uuid, Uuid)>(
            "SELECT r.full_name, r.local_path, r.id, r.project_id FROM repositories r \
             JOIN projects p ON p.id = r.project_id \
             WHERE r.id = $1 AND p.organization_id = $2 AND r.local_path IS NOT NULL",
        )
        .bind(repository_id)
        .bind(context.organization.id)
        .fetch_optional(&state.db)
        .await
        .map_err(ApiError::internal)?
    } else if let Some(project_id) = project_id {
        sqlx::query_as::<_, (String, String, Uuid, Uuid)>(
            "SELECT r.full_name, r.local_path, r.id, r.project_id FROM repositories r \
             JOIN projects p ON p.id = r.project_id \
             WHERE p.organization_id = $1 AND r.project_id = $2 AND r.local_path IS NOT NULL \
             ORDER BY r.created_at DESC LIMIT 1",
        )
        .bind(context.organization.id)
        .bind(project_id)
        .fetch_optional(&state.db)
        .await
        .map_err(ApiError::internal)?
    } else {
        None
    };
    if let Some((.., project_id)) = &row {
        if !crate::governance::can_access_project_id(state, context, Some(*project_id)).await {
            return Ok(None);
        }
    }
    Ok(
        row.and_then(|(full_name, local_path, repository_id, project_id)| {
            let path = PathBuf::from(&local_path);
            path.is_dir().then_some(Root {
                full_name,
                path,
                repository_id: Some(repository_id),
                project_id: Some(project_id),
            })
        }),
    )
}

fn parse_uuid(raw: Option<&String>) -> Option<Uuid> {
    raw.and_then(|value| value.trim().parse::<Uuid>().ok())
}

/// Canonical confinement: the target (or its nearest existing ancestor, for writes) must
/// stay inside the canonical root. Sensitive segments are denied when asked.
pub(crate) fn confine(root: &Path, rel: &str, block_sensitive: bool) -> Option<PathBuf> {
    if rel.is_empty() || rel.contains('\0') {
        return None;
    }
    let rel_path = Path::new(rel);
    if rel_path.is_absolute() {
        return None;
    }
    if block_sensitive {
        for component in rel_path.components() {
            if let Component::Normal(part) = component {
                let name = part.to_string_lossy();
                if name == ".git" || name.starts_with(".env") {
                    return None;
                }
            }
        }
    }
    let root_canon = std::fs::canonicalize(root).ok()?;
    let joined = root_canon.join(rel_path);
    let mut existing = joined.clone();
    while !existing.exists() {
        if !existing.pop() {
            return None;
        }
    }
    let canon_existing = std::fs::canonicalize(&existing).ok()?;
    if !canon_existing.starts_with(&root_canon) {
        return None;
    }
    let suffix = joined.strip_prefix(&existing).ok()?;
    if suffix.as_os_str().is_empty() {
        return Some(canon_existing);
    }
    Some(canon_existing.join(suffix))
}

fn collect_files(root: &Path, max_depth: usize, max_files: usize) -> Vec<(String, u64)> {
    fn walk(
        dir: &Path,
        base: &Path,
        depth: usize,
        max_depth: usize,
        max_files: usize,
        out: &mut Vec<(String, u64)>,
    ) {
        if depth > max_depth || out.len() >= max_files {
            return;
        }
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        let mut entries: Vec<_> = entries.flatten().collect();
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            if out.len() >= max_files {
                break;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            if SKIP_DIRS.contains(&name.as_str()) || name.starts_with(".env") {
                continue;
            }
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            let full = entry.path();
            if file_type.is_dir() {
                let canonical = std::fs::canonicalize(&full).ok();
                let inside = canonical
                    .as_ref()
                    .and_then(|path| path.strip_prefix(base).ok())
                    .is_some();
                if inside {
                    walk(&full, base, depth + 1, max_depth, max_files, out);
                }
            } else if file_type.is_file() {
                let size = entry.metadata().map(|meta| meta.len()).unwrap_or(0);
                if let Ok(relative) = full.strip_prefix(base) {
                    out.push((relative.to_string_lossy().replace('\\', "/"), size));
                }
            }
        }
    }
    let mut out = Vec::new();
    walk(root, root, 0, max_depth, max_files, &mut out);
    out
}

fn read_lossy(path: &Path) -> Option<String> {
    let bytes = std::fs::read(path).ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

pub(crate) async fn auth_or_node_error(
    state: &AppState,
    headers: &HeaderMap,
) -> Result<AuthContext, Response> {
    crate::api::auth::require_auth(state, headers)
        .await
        .map_err(|_| node_error(StatusCode::UNAUTHORIZED, "Authentication required"))
}

pub(crate) fn require_writer_node(
    role: crate::auth::Role,
    permission: &str,
) -> Result<(), Response> {
    if role.can_create_project() {
        Ok(())
    } else {
        Err(node_error(
            StatusCode::FORBIDDEN,
            format!("Insufficient role permissions ({permission} required)"),
        ))
    }
}

pub(crate) fn host_gate(message: &str) -> Result<(), Response> {
    if host_workspace_allowed() {
        Ok(())
    } else {
        Err(node_error(StatusCode::FORBIDDEN, message.to_string()))
    }
}

pub(crate) async fn project_access(
    state: &AppState,
    headers: &HeaderMap,
    project_id: Option<Uuid>,
) -> Result<Option<AuthContext>, Response> {
    match project_id {
        Some(project_id) => guards::ensure_project_access(state, headers, project_id)
            .await
            .map(Some)
            .map_err(|error| error.into_response()),
        None => crate::api::auth::require_auth(state, headers)
            .await
            .map(Some)
            .map_err(|error| error.into_response()),
    }
}

#[derive(Debug, Deserialize, Default)]
pub struct WorkspaceQuery {
    #[serde(default, rename = "projectId")]
    pub project_id: Option<String>,
    #[serde(default, rename = "repositoryId")]
    pub repository_id: Option<String>,
    #[serde(default)]
    pub q: Option<String>,
    #[serde(default)]
    pub path: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct WorkspaceFileEntry {
    pub path: String,
    pub size: u64,
}

#[utoipa::path(
    get,
    path = "/api/v1/workspace/files",
    tag = "workspace",
    params(
        ("projectId" = Option<String>, Query, description = "Project identifier"),
        ("repositoryId" = Option<String>, Query, description = "Repository identifier")
    ),
    responses(
        (status = 200, description = "Workspace file listing", body = serde_json::Value),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Host workspace access disabled", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn list_files(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<WorkspaceQuery>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = host_gate("Host workspace access disabled.") {
        return response;
    }
    let project_id = parse_uuid(query.project_id.as_ref());
    let repository_id = parse_uuid(query.repository_id.as_ref());
    if let Some(project_id) = project_id {
        if let Err(response) = project_access(&state, &headers, Some(project_id)).await {
            return response;
        }
    }
    let root = match resolve_root(&state, &context, project_id, repository_id).await {
        Ok(root) => root,
        Err(error) => return error.into_response(),
    };
    let Some(root) = root else {
        return Json(json!({ "attached": false, "files": [] })).into_response();
    };
    let files: Vec<WorkspaceFileEntry> = collect_files(&root.path, 4, 250)
        .into_iter()
        .map(|(path, size)| WorkspaceFileEntry { path, size })
        .collect();
    Json(json!({
        "attached": true,
        "repoFullName": root.full_name,
        "files": files,
    }))
    .into_response()
}

#[utoipa::path(
    get,
    path = "/api/v1/workspace/file",
    tag = "workspace",
    params(
        ("path" = String, Query, description = "Workspace-relative file path"),
        ("projectId" = Option<String>, Query, description = "Project identifier"),
        ("repositoryId" = Option<String>, Query, description = "Repository identifier")
    ),
    responses(
        (status = 200, description = "File content", body = serde_json::Value),
        (status = 400, description = "Invalid file path", body = crate::api::auth::NodeErrorBody),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Host workspace access disabled", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "File not found", body = crate::api::auth::NodeErrorBody),
        (status = 409, description = "No local checkout attached", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn read_file(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<WorkspaceQuery>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = host_gate("Host workspace access disabled.") {
        return response;
    }
    let rel = query.path.clone().unwrap_or_default();
    if rel.trim().is_empty() || rel.contains(".env") {
        return node_error(StatusCode::BAD_REQUEST, "Invalid file path.");
    }
    let project_id = parse_uuid(query.project_id.as_ref());
    let repository_id = parse_uuid(query.repository_id.as_ref());
    if let Some(project_id) = project_id {
        if let Err(response) = project_access(&state, &headers, Some(project_id)).await {
            return response;
        }
    }
    let root = match resolve_root(&state, &context, project_id, repository_id).await {
        Ok(root) => root,
        Err(error) => return error.into_response(),
    };
    let Some(root) = root else {
        return node_error(
            StatusCode::CONFLICT,
            "No local checkout attached to this project.",
        );
    };
    let Some(target) = confine(&root.path, &rel, true) else {
        return node_error(
            StatusCode::NOT_FOUND,
            "File not found inside attached workspace.",
        );
    };
    if !target.is_file() {
        return node_error(
            StatusCode::NOT_FOUND,
            "File not found inside attached workspace.",
        );
    }
    let content = read_lossy(&target).unwrap_or_default();
    let truncated: String = content.chars().take(120_000).collect();
    Json(json!({ "path": rel, "content": truncated })).into_response()
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct SaveFilePayload {
    pub path: String,
    pub content: Option<String>,
    #[serde(default, rename = "projectId")]
    pub project_id: Option<String>,
    #[serde(default, rename = "repositoryId")]
    pub repository_id: Option<String>,
    #[serde(default, rename = "sessionId")]
    pub session_id: Option<String>,
    #[serde(default, rename = "turnId")]
    pub turn_id: Option<String>,
}

#[utoipa::path(
    put,
    path = "/api/v1/workspace/file",
    tag = "workspace",
    request_body = SaveFilePayload,
    responses(
        (status = 200, description = "File saved", body = serde_json::Value),
        (status = 400, description = "Validation error", body = crate::api::auth::NodeErrorBody),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions", body = crate::api::auth::NodeErrorBody),
        (status = 409, description = "No local checkout attached", body = crate::api::auth::NodeErrorBody),
        (status = 413, description = "File too large", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn save_file(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<SaveFilePayload>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = require_writer_node(context.role, "runs:manage") {
        return response;
    }
    if let Err(response) = host_gate("Host workspace edits disabled.") {
        return response;
    }
    let rel = payload.path.trim().to_string();
    let Some(content) = payload.content else {
        return node_error(
            StatusCode::BAD_REQUEST,
            "Valid relative file path and content are required.",
        );
    };
    if rel.is_empty() || rel.contains(".env") {
        return node_error(
            StatusCode::BAD_REQUEST,
            "Valid relative file path and content are required.",
        );
    }
    if content.len() > 512 * 1024 {
        return node_error(
            StatusCode::PAYLOAD_TOO_LARGE,
            "File exceeds maximum Web Editor size (512 KB).",
        );
    }
    let project_uuid = parse_uuid(payload.project_id.as_ref());
    let repository_uuid = parse_uuid(payload.repository_id.as_ref());
    if let Some(project_id) = project_uuid {
        if let Err(response) = project_access(&state, &headers, Some(project_id)).await {
            return response;
        }
    }
    let root = match resolve_root(&state, &context, project_uuid, repository_uuid).await {
        Ok(root) => root,
        Err(error) => return error.into_response(),
    };
    let Some(root) = root else {
        return node_error(
            StatusCode::CONFLICT,
            "Attach a local checkout before saving files.",
        );
    };
    let Some(target) = confine(&root.path, &rel, true) else {
        return node_error(
            StatusCode::BAD_REQUEST,
            "Target path escaped attached workspace boundary.",
        );
    };
    if let Some(parent) = target.parent() {
        if let Err(error) = tokio::fs::create_dir_all(parent).await {
            let _ = error;
            return node_error(StatusCode::INTERNAL_SERVER_ERROR, "Could not save file.");
        }
    }
    // Time-travel checkpoint of the previous state, saved before the write lands
    // (R5.3). A failed snapshot fails the save closed: no checkpoint, no write.
    let session_id = payload
        .session_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("workspace");
    let checkpoint_id = match crate::brain::checkpoints::snapshot_before_write(
        &state.db,
        context.organization.id,
        session_id,
        payload.turn_id.as_deref(),
        root.project_id.or(project_uuid),
        root.repository_id.or(repository_uuid),
        Some(context.user.id),
        &rel,
        &target,
        content.as_bytes(),
    )
    .await
    {
        Ok(id) => id,
        Err(error) => {
            tracing::error!(%error, "failed to save checkpoint before file write");
            return node_error(StatusCode::INTERNAL_SERVER_ERROR, "Could not save file.");
        }
    };
    if tokio::fs::write(&target, content.as_bytes()).await.is_err() {
        return node_error(StatusCode::INTERNAL_SERVER_ERROR, "Could not save file.");
    }
    state.realtime.publish_to(
        context.organization.id,
        "workspace:updated",
        Some(rel.clone()),
        None,
    );
    Json(json!({
        "ok": true,
        "path": rel,
        "bytes": content.len(),
        "checkpointId": checkpoint_id,
    }))
    .into_response()
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct ApplyDiffPayload {
    #[serde(rename = "filePath")]
    pub file_path: String,
    #[serde(default)]
    pub before: Option<String>,
    #[serde(default)]
    pub after: Option<String>,
    #[serde(default, rename = "projectId")]
    pub project_id: Option<String>,
    #[serde(default, rename = "repositoryId")]
    pub repository_id: Option<String>,
    #[serde(default, rename = "sessionId")]
    pub session_id: Option<String>,
    #[serde(default, rename = "turnId")]
    pub turn_id: Option<String>,
    #[serde(default, rename = "artifactId")]
    pub artifact_id: Option<String>,
    #[serde(default, rename = "hunkId")]
    pub hunk_id: Option<String>,
}

#[utoipa::path(
    post,
    path = "/api/v1/workspace/file/apply-diff",
    tag = "workspace",
    request_body = ApplyDiffPayload,
    responses(
        (status = 200, description = "Diff applied with checkpoint", body = serde_json::Value),
        (status = 400, description = "Validation error", body = crate::api::auth::NodeErrorBody),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "File not found", body = crate::api::auth::NodeErrorBody),
        (status = 409, description = "No checkout or hunk conflict", body = crate::api::auth::NodeErrorBody),
        (status = 413, description = "File too large", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn apply_diff_hunk(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<ApplyDiffPayload>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = require_writer_node(context.role, "runs:manage") {
        return response;
    }
    if let Err(response) = host_gate("Host workspace edits disabled.") {
        return response;
    }
    let file_path: String = payload.file_path.trim().chars().take(400).collect();
    let before = payload.before.unwrap_or_default();
    let after = payload.after.unwrap_or_default();
    let project_uuid = parse_uuid(payload.project_id.as_ref());
    let repository_uuid = parse_uuid(payload.repository_id.as_ref());
    if let Some(project_id) = project_uuid {
        if let Err(response) = project_access(&state, &headers, Some(project_id)).await {
            return response;
        }
    }
    let root = match resolve_root(&state, &context, project_uuid, repository_uuid).await {
        Ok(root) => root,
        Err(error) => return error.into_response(),
    };
    let Some(root) = root else {
        return node_error(
            StatusCode::CONFLICT,
            "Attach a local checkout before applying diff hunks.",
        );
    };
    let session_id = payload
        .session_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let checkpoint_id = match crate::brain::checkpoints::apply_diff_with_checkpoint(
        &state.db,
        context.organization.id,
        &root.path,
        &file_path,
        &before,
        &after,
        session_id,
        payload.turn_id.as_deref(),
        project_uuid.or(root.project_id),
        repository_uuid.or(root.repository_id),
        Some(context.user.id),
    )
    .await
    {
        Ok(id) => id,
        Err((status, message)) => return node_error(status, message),
    };
    if let Some(hunk_id) = payload
        .hunk_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let _ = sqlx::query(
            "INSERT INTO brain_hunk_statuses \
                (organization_id, session_id, turn_id, artifact_id, hunk_id, status, checkpoint_id) \
             VALUES ($1, $2, $3, $4, $5, 'accepted', $6) \
             ON CONFLICT (organization_id, session_id, turn_id, hunk_id) \
             DO UPDATE SET status = 'accepted', checkpoint_id = EXCLUDED.checkpoint_id, updated_at = now()",
        )
        .bind(context.organization.id)
        .bind(session_id.unwrap_or("workspace"))
        .bind(payload.turn_id.as_deref().unwrap_or(""))
        .bind(payload.artifact_id.as_deref())
        .bind(hunk_id)
        .bind(&checkpoint_id)
        .execute(&state.db)
        .await;
    }
    state.realtime.publish_to(
        context.organization.id,
        "workspace:updated",
        Some(file_path.clone()),
        None,
    );
    Json(json!({
        "ok": true,
        "filePath": file_path,
        "checkpointId": checkpoint_id,
    }))
    .into_response()
}

pub fn sanitized_env(command: &mut tokio::process::Command) {
    command.env_clear();
    match std::env::var("PATH") {
        Ok(path) if !path.is_empty() => {
            command.env("PATH", path);
        }
        _ => {
            command.env("PATH", "/usr/local/bin:/usr/bin:/bin");
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        command.env("HOME", home);
    }
    command.env("LANG", "C");
    command.env("GIT_TERMINAL_PROMPT", "0");
}

pub struct CommandOutput {
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
    pub timed_out: bool,
}

pub async fn run_command(
    program: &str,
    args: &[&str],
    cwd: &Path,
    timeout_secs: u64,
) -> CommandOutput {
    let mut command = tokio::process::Command::new(program);
    command
        .args(args)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    sanitized_env(&mut command);
    match tokio::time::timeout(Duration::from_secs(timeout_secs), command.output()).await {
        Ok(Ok(output)) => CommandOutput {
            code: output.status.code().unwrap_or(1),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
            timed_out: false,
        },
        Ok(Err(error)) => CommandOutput {
            code: 1,
            stdout: String::new(),
            stderr: error.to_string(),
            timed_out: false,
        },
        Err(_) => CommandOutput {
            code: 124,
            stdout: String::new(),
            stderr: "command timed out".to_string(),
            timed_out: true,
        },
    }
}

/// `git merge --no-ff` with a committer identity. A server host often has none configured (a container, a
/// fresh runner), and git then refuses to create the merge commit. A configured identity always wins; only a
/// missing name or email is filled in, for this one command.
pub async fn git_merge_no_ff(
    root: &Path,
    branch: &str,
    message: &str,
    timeout_secs: u64,
) -> Result<String, String> {
    git_as_someone(
        root,
        &["merge", "--no-ff", branch, "-m", message],
        timeout_secs,
    )
    .await
}

/// A git command that writes a commit: as the person of the folder, else as Kepler.
pub async fn git_as_someone(
    root: &Path,
    command: &[&str],
    timeout_secs: u64,
) -> Result<String, String> {
    let mut args: Vec<String> = Vec::new();
    for (key, fallback) in [("user.name", "Kepler"), ("user.email", "kepler@localhost")] {
        let configured = git_output(root, &["config", "--get", key], 3)
            .await
            .map(|value| !value.trim().is_empty())
            .unwrap_or(false);
        if !configured {
            args.push("-c".to_string());
            args.push(format!("{key}={fallback}"));
        }
    }
    args.extend(command.iter().map(|part| part.to_string()));
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    git_output(root, &refs, timeout_secs).await
}

pub async fn git_output(root: &Path, args: &[&str], timeout_secs: u64) -> Result<String, String> {
    let mut full_args: Vec<&str> = vec![
        "-c",
        "core.fsmonitor=false",
        "-c",
        "core.hooksPath=/dev/null",
    ];
    full_args.extend_from_slice(args);
    let output = run_command("git", &full_args, root, timeout_secs).await;
    if output.code == 0 {
        Ok(output.stdout)
    } else if output.timed_out {
        Err("git timed out".to_string())
    } else {
        let detail = output.stderr.trim().to_string();
        Err(if detail.is_empty() {
            format!("git failed with exit code {}", output.code)
        } else {
            detail
        })
    }
}

pub fn sanitize_output(text: &str) -> String {
    let mut cleaned = redact_token(text, github_token().as_deref());
    for (name, value) in std::env::vars() {
        let upper = name.to_uppercase();
        if (upper.contains("TOKEN")
            || upper.contains("SECRET")
            || upper.contains("PASSWORD")
            || upper.contains("API_KEY")
            || upper.contains("PRIVATE_KEY"))
            && value.len() >= 8
        {
            cleaned = cleaned.replace(&value, "[redacted]");
        }
    }
    cleaned
}

fn truncate_chars(text: &str, max: usize) -> String {
    text.chars().take(max).collect()
}

#[derive(Debug, Serialize, ToSchema)]
pub struct SearchMatch {
    pub path: String,
    pub line: i32,
    pub text: String,
}

#[utoipa::path(
    get,
    path = "/api/v1/workspace/search",
    tag = "workspace",
    params(
        ("q" = Option<String>, Query, description = "Substring to search for, case-insensitive"),
        ("projectId" = Option<String>, Query, description = "Project identifier"),
        ("repositoryId" = Option<String>, Query, description = "Repository identifier")
    ),
    responses(
        (status = 200, description = "Search matches", body = serde_json::Value),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Host workspace access disabled", body = crate::api::auth::NodeErrorBody),
        (status = 409, description = "No local checkout attached", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn search_files(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<WorkspaceQuery>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = host_gate("Host workspace access disabled.") {
        return response;
    }
    let needle = query.q.clone().unwrap_or_default();
    let needle = needle.trim().to_lowercase();
    if needle.is_empty() {
        return Json(json!({ "matches": [] })).into_response();
    }
    let project_id = parse_uuid(query.project_id.as_ref());
    let repository_id = parse_uuid(query.repository_id.as_ref());
    if let Some(project_id) = project_id {
        if let Err(response) = project_access(&state, &headers, Some(project_id)).await {
            return response;
        }
    }
    let root = match resolve_root(&state, &context, project_id, repository_id).await {
        Ok(root) => root,
        Err(error) => return error.into_response(),
    };
    let Some(root) = root else {
        return node_error(
            StatusCode::CONFLICT,
            "Attach a local checkout before searching files.",
        );
    };
    let mut matches: Vec<SearchMatch> = Vec::new();
    for (rel, size) in collect_files(&root.path, 5, usize::MAX) {
        if matches.len() >= 40 {
            break;
        }
        if size > 250_000
            || BINARY_EXTS
                .iter()
                .any(|ext| rel.to_lowercase().ends_with(ext))
        {
            continue;
        }
        let Some(full) = confine(&root.path, &rel, true) else {
            continue;
        };
        let Some(content) = read_lossy(&full) else {
            continue;
        };
        if !content.to_lowercase().contains(&needle) {
            continue;
        }
        for (index, line) in content.lines().enumerate() {
            if matches.len() >= 40 {
                break;
            }
            if line.to_lowercase().contains(&needle) {
                matches.push(SearchMatch {
                    path: rel.clone(),
                    line: (index + 1) as i32,
                    text: truncate_chars(line.trim(), 180),
                });
            }
        }
    }
    Json(json!({ "query": needle, "matches": matches })).into_response()
}

#[utoipa::path(
    get,
    path = "/api/v1/workspace/git-diff",
    tag = "workspace",
    params(
        ("projectId" = Option<String>, Query, description = "Project identifier"),
        ("repositoryId" = Option<String>, Query, description = "Repository identifier")
    ),
    responses(
        (status = 200, description = "Git status and diff", body = serde_json::Value),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Host workspace access disabled", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn git_diff(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<WorkspaceQuery>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = host_gate("Host workspace access disabled.") {
        return response;
    }
    let project_id = parse_uuid(query.project_id.as_ref());
    let repository_id = parse_uuid(query.repository_id.as_ref());
    if let Some(project_id) = project_id {
        if let Err(response) = project_access(&state, &headers, Some(project_id)).await {
            return response;
        }
    }
    let root = match resolve_root(&state, &context, project_id, repository_id).await {
        Ok(root) => root,
        Err(error) => return error.into_response(),
    };
    let Some(root) = root else {
        return Json(json!({
            "attached": false, "branch": "unattached", "status": "", "diff": ""
        }))
        .into_response();
    };
    let result = async {
        let branch = git_output(&root.path, &["rev-parse", "--abbrev-ref", "HEAD"], 3).await?;
        let status = git_output(&root.path, &["status", "--short"], 3).await?;
        let diff = git_output(&root.path, &["diff", "--unified=3"], 4).await?;
        Ok::<(String, String, String), String>((
            branch.trim().to_string(),
            status.trim().to_string(),
            truncate_chars(&diff, 60_000),
        ))
    }
    .await;
    match result {
        Ok((branch, status, diff)) => Json(json!({
            "attached": true,
            "repoFullName": root.full_name,
            "branch": branch,
            "status": status,
            "diff": diff,
        }))
        .into_response(),
        Err(message) => Json(json!({
            "attached": true,
            "repoFullName": root.full_name,
            "branch": "local",
            "status": "",
            "diff": "",
            "note": sanitize_output(&message),
        }))
        .into_response(),
    }
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct CodeIntelPayload {
    #[serde(default, rename = "projectId")]
    pub project_id: Option<String>,
    #[serde(default, rename = "repositoryId")]
    pub repository_id: Option<String>,
    #[serde(default, rename = "filePath")]
    pub file_path: Option<String>,
    #[serde(default)]
    pub line: Option<i64>,
    #[serde(default)]
    pub column: Option<i64>,
    #[serde(default)]
    pub symbol: Option<String>,
    #[serde(default)]
    pub content: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct CodeIntelDefinition {
    pub path: String,
    pub line: i32,
    pub column: i32,
    pub kind: String,
    pub signature: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct CodeIntelHover {
    pub symbol: String,
    pub signature: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub documentation: Option<String>,
    #[serde(rename = "definedIn")]
    pub defined_in: String,
    pub line: i32,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct CodeIntelResult {
    pub symbol: String,
    pub definitions: Vec<CodeIntelDefinition>,
    pub hover: Option<CodeIntelHover>,
    pub suggestions: Vec<String>,
}

fn is_word_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_' || ch == '$'
}

fn extract_symbol_at(content: &str, line_index: usize, column_index: usize) -> String {
    let Some(line) = content.lines().nth(line_index) else {
        return String::new();
    };
    let chars: Vec<char> = line.chars().collect();
    let col = column_index.min(chars.len());
    let mut start = col;
    while start > 0 && is_word_char(chars[start - 1]) {
        start -= 1;
    }
    let mut end = col;
    while end < chars.len() && is_word_char(chars[end]) {
        end += 1;
    }
    chars[start..end].iter().collect()
}

fn strip_keyword<'a>(text: &'a str, keyword: &str) -> Option<&'a str> {
    let rest = text.strip_prefix(keyword)?;
    if rest.is_empty() || rest.starts_with(|c: char| c.is_whitespace()) {
        Some(rest.trim_start())
    } else {
        None
    }
}

fn strip_optional<'a>(text: &'a str, keyword: &str) -> &'a str {
    strip_keyword(text, keyword).unwrap_or(text)
}

fn word_matches_at(text: &str, word: &str) -> bool {
    text.starts_with(word)
        && text[word.len()..]
            .chars()
            .next()
            .is_none_or(|ch| !is_word_char(ch))
}

fn match_definition(line: &str, symbol: &str) -> Option<&'static str> {
    let text = line.trim_start();
    // function: [export] [default] [async] function NAME
    let candidate = strip_optional(
        strip_optional(strip_optional(text, "export"), "default"),
        "async",
    );
    if let Some(rest) = strip_keyword(candidate, "function") {
        if word_matches_at(rest, symbol) {
            return Some("function");
        }
    }
    let candidate = strip_optional(
        strip_optional(strip_optional(text, "export"), "default"),
        "abstract",
    );
    if let Some(rest) = strip_keyword(candidate, "class") {
        if word_matches_at(rest, symbol) {
            return Some("class");
        }
    }
    let candidate = strip_optional(text, "export");
    if let Some(rest) = strip_keyword(candidate, "interface") {
        if word_matches_at(rest, symbol) {
            return Some("interface");
        }
    }
    if let Some(rest) = strip_keyword(candidate, "type") {
        if word_matches_at(rest, symbol) {
            return Some("type");
        }
    }
    for keyword in ["const", "let", "var", "enum"] {
        if let Some(rest) = strip_keyword(candidate, keyword) {
            if word_matches_at(rest, symbol) {
                return Some("const");
            }
        }
    }
    let candidate = strip_optional(text, "async");
    if let Some(rest) = strip_keyword(candidate, "def") {
        if word_matches_at(rest, symbol) {
            return Some("function");
        }
    }
    let candidate = strip_optional(strip_optional(text, "pub"), "async");
    if let Some(rest) = strip_keyword(candidate, "fn") {
        if word_matches_at(rest, symbol) {
            return Some("function");
        }
    }
    let candidate = strip_optional(text, "pub");
    for keyword in ["struct", "enum", "trait"] {
        if let Some(rest) = strip_keyword(candidate, keyword) {
            if word_matches_at(rest, symbol) {
                return Some("symbol");
            }
        }
    }
    None
}

fn clean_doc_line(line: &str) -> String {
    let mut text = line.trim();
    for prefix in ["/**", "/*", "*", "//", "#"] {
        if let Some(rest) = text.strip_prefix(prefix) {
            text = rest.trim_start_matches(' ');
            break;
        }
    }
    if let Some(rest) = text.strip_suffix("*/") {
        text = rest.trim_end();
    }
    text.to_string()
}

#[utoipa::path(
    post,
    path = "/api/v1/workspace/code-intel",
    tag = "workspace",
    request_body = CodeIntelPayload,
    responses(
        (status = 200, description = "Code intelligence result", body = CodeIntelResult),
        (status = 400, description = "Invalid file path", body = crate::api::auth::NodeErrorBody),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Host workspace access disabled", body = crate::api::auth::NodeErrorBody),
        (status = 409, description = "No local checkout attached", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn code_intel(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<CodeIntelPayload>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = host_gate("Host workspace access disabled.") {
        return response;
    }
    let project_id = parse_uuid(payload.project_id.as_ref());
    let repository_id = parse_uuid(payload.repository_id.as_ref());
    if let Some(project_id) = project_id {
        if let Err(response) = project_access(&state, &headers, Some(project_id)).await {
            return response;
        }
    }
    let root = match resolve_root(&state, &context, project_id, repository_id).await {
        Ok(root) => root,
        Err(error) => return error.into_response(),
    };
    let Some(root) = root else {
        return node_error(
            StatusCode::CONFLICT,
            "No local checkout attached to this project.",
        );
    };

    let line_index = payload.line.unwrap_or(0).max(0) as usize;
    let column_index = payload.column.unwrap_or(0).max(0) as usize;
    let mut symbol: String = payload
        .symbol
        .as_deref()
        .unwrap_or_default()
        .trim()
        .chars()
        .filter(|ch| ch.is_alphanumeric() || *ch == '_' || *ch == '$')
        .take(80)
        .collect();
    let mut active_content = payload
        .content
        .as_ref()
        .map(|content| truncate_chars(content, 150_000));
    let file_path = payload.file_path.clone().filter(|path| !path.is_empty());
    if let Some(file_path) = &file_path {
        let Some(confined) = confine(&root.path, file_path, true) else {
            return node_error(
                StatusCode::BAD_REQUEST,
                "File path escaped workspace boundary.",
            );
        };
        if symbol.is_empty() && confined.is_file() {
            if active_content.is_none() {
                active_content = read_lossy(&confined);
            }
            if let Some(content) = &active_content {
                symbol = extract_symbol_at(content, line_index, column_index);
            }
        }
    }
    if symbol.is_empty() {
        return Json(CodeIntelResult {
            symbol: String::new(),
            definitions: Vec::new(),
            hover: None,
            suggestions: Vec::new(),
        })
        .into_response();
    }

    let prefix_lower = symbol.to_lowercase();
    let mut definitions: Vec<CodeIntelDefinition> = Vec::new();
    let mut hover: Option<CodeIntelHover> = None;
    let mut suggestions: Vec<String> = Vec::new();
    let intel_exts = [
        ".ts", ".tsx", ".js", ".jsx", ".mts", ".cts", ".mjs", ".cjs", ".py", ".rs", ".go",
    ];
    for (rel, size) in collect_files(&root.path, 5, usize::MAX) {
        if definitions.len() >= 20 {
            break;
        }
        let lower = rel.to_lowercase();
        if size > 250_000 || !intel_exts.iter().any(|ext| lower.ends_with(ext)) {
            continue;
        }
        let Some(full) = confine(&root.path, &rel, true) else {
            continue;
        };
        let Some(content) = read_lossy(&full) else {
            continue;
        };
        if content.contains(&symbol) {
            let lines: Vec<&str> = content.lines().collect();
            for (index, line_text) in lines.iter().enumerate() {
                if definitions.len() >= 20 {
                    break;
                }
                let Some(kind) = match_definition(line_text, &symbol) else {
                    continue;
                };
                let column = line_text.find(&symbol).unwrap_or(0);
                let signature = truncate_chars(line_text.trim(), 180);
                definitions.push(CodeIntelDefinition {
                    path: rel.clone(),
                    line: (index + 1) as i32,
                    column: (column + 1) as i32,
                    kind: kind.to_string(),
                    signature: signature.clone(),
                });
                if hover.is_none() {
                    let mut doc_lines: Vec<String> = Vec::new();
                    let mut k = index;
                    while k > 0 && k + 6 > index {
                        k -= 1;
                        let prev = lines[k].trim();
                        if prev.starts_with("//")
                            || prev.starts_with('*')
                            || prev.starts_with("/**")
                            || prev.starts_with('#')
                        {
                            doc_lines.insert(0, clean_doc_line(prev));
                        } else if prev.is_empty() {
                            if !doc_lines.is_empty() {
                                break;
                            }
                        } else {
                            break;
                        }
                        if k == 0 {
                            break;
                        }
                    }
                    let documentation = {
                        let joined = doc_lines
                            .iter()
                            .filter(|text| !text.is_empty())
                            .cloned()
                            .collect::<Vec<_>>()
                            .join(" ");
                        let joined = truncate_chars(&joined, 320);
                        if joined.is_empty() {
                            None
                        } else {
                            Some(joined)
                        }
                    };
                    hover = Some(CodeIntelHover {
                        symbol: symbol.clone(),
                        signature,
                        documentation,
                        defined_in: rel.clone(),
                        line: (index + 1) as i32,
                    });
                }
            }
        }
        if suggestions.len() < 20 && prefix_lower.len() >= 2 {
            for line_text in content.lines() {
                let trimmed = line_text.trim_start();
                let Some(mut rest) = strip_keyword(trimmed, "export") else {
                    continue;
                };
                rest = strip_optional(rest, "default");
                rest = strip_optional(rest, "async");
                for keyword in ["function", "class", "interface", "type", "const", "enum"] {
                    if let Some(after) = strip_keyword(rest, keyword) {
                        let name: String = after
                            .chars()
                            .take_while(|ch| ch.is_alphanumeric() || *ch == '_' || *ch == '$')
                            .collect();
                        if !name.is_empty()
                            && name != symbol
                            && name.to_lowercase().starts_with(&prefix_lower)
                            && !suggestions.contains(&name)
                        {
                            suggestions.push(name);
                        }
                        break;
                    }
                }
                if suggestions.len() >= 20 {
                    break;
                }
            }
        }
    }
    if let Some(active) = &file_path {
        definitions.sort_by_key(|def| usize::from(def.path != *active));
    }
    Json(CodeIntelResult {
        symbol,
        definitions,
        hover,
        suggestions: suggestions.into_iter().take(16).collect(),
    })
    .into_response()
}

const SAFE_COMMANDS: &[(&str, &str, &[&str], &str)] = &[
    (
        "git status",
        "git",
        &["status", "--short", "--branch"],
        "git status",
    ),
    (
        "git log",
        "git",
        &["log", "-n", "12", "--oneline"],
        "git log",
    ),
    (
        "git diff --stat",
        "git",
        &["diff", "--stat"],
        "git diff --stat",
    ),
    ("git branch", "git", &["branch", "-a"], "git branch"),
    ("node -v", "node", &["-v"], "node -v"),
    ("npm run lint", "npm", &["run", "lint"], "npm run lint"),
    ("npm run build", "npm", &["run", "build"], "npm run build"),
    ("ls", "ls", &["-la"], "ls -la"),
    ("pwd", "pwd", &[], "pwd"),
];

#[derive(Debug, Deserialize, ToSchema)]
pub struct ShellExecPayload {
    pub command: String,
    #[serde(default, rename = "projectId")]
    pub project_id: Option<String>,
}

#[utoipa::path(
    post,
    path = "/api/v1/workspace/shell/exec",
    tag = "workspace",
    request_body = ShellExecPayload,
    responses(
        (status = 200, description = "Command outcome", body = serde_json::Value),
        (status = 400, description = "Unsupported command", body = serde_json::Value),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions", body = crate::api::auth::NodeErrorBody),
        (status = 409, description = "No local checkout attached", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn shell_exec(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<ShellExecPayload>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = require_writer_node(context.role, "runs:manage") {
        return response;
    }
    if let Err(response) = host_gate("Host workspace shell disabled.") {
        return response;
    }
    let key = payload.command.trim().to_lowercase();
    let Some((_, program, args, label)) = SAFE_COMMANDS.iter().find(|(name, _, _, _)| *name == key)
    else {
        let allowed: Vec<&str> = SAFE_COMMANDS.iter().map(|(name, _, _, _)| *name).collect();
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({
                "error": format!("Unsupported web command \"{key}\". Allowed: {}", allowed.join(", ")),
                "allowedCommands": allowed,
            })),
        )
            .into_response();
    };
    let project_id = parse_uuid(payload.project_id.as_ref());
    if let Some(project_id) = project_id {
        if let Err(response) = project_access(&state, &headers, Some(project_id)).await {
            return response;
        }
    }
    let root = match resolve_root(&state, &context, project_id, None).await {
        Ok(root) => root,
        Err(error) => return error.into_response(),
    };
    let Some(root) = root else {
        return node_error(
            StatusCode::CONFLICT,
            "Attach a local checkout before running commands.",
        );
    };
    let started = Instant::now();
    let output = run_command(program, args, &root.path, 20).await;
    let cwd_label = root
        .path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let duration_ms = started.elapsed().as_millis() as i64;
    let stdout = truncate_chars(&sanitize_output(&output.stdout), 512 * 1024);
    let stderr = truncate_chars(&sanitize_output(&output.stderr), 512 * 1024);
    if output.code == 0 && !output.timed_out {
        Json(json!({
            "ok": true,
            "command": label,
            "cwd": cwd_label,
            "durationMs": duration_ms,
            "stdout": stdout,
            "stderr": stderr,
        }))
        .into_response()
    } else {
        Json(json!({
            "ok": false,
            "command": label,
            "cwd": cwd_label,
            "durationMs": duration_ms,
            "stdout": stdout,
            "stderr": if stderr.is_empty() && !output.stderr.is_empty() { stderr } else if stderr.is_empty() { "Command failed".to_string() } else { stderr },
            "exitCode": output.code,
        }))
        .into_response()
    }
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct PluginActionPayload {
    pub action: String,
    #[serde(default, rename = "filePath")]
    pub file_path: Option<String>,
    #[serde(default, rename = "projectId")]
    pub project_id: Option<String>,
    #[serde(default, rename = "repositoryId")]
    pub repository_id: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct PluginFinding {
    pub line: i32,
    pub severity: String,
    pub rule: String,
    pub message: String,
}

fn contains_word(text: &str, word: &str) -> bool {
    let bytes = text.as_bytes();
    let mut from = 0;
    while let Some(pos) = text[from..].find(word) {
        let start = from + pos;
        let before_ok = start == 0 || {
            let ch = text[..start].chars().last().unwrap_or(' ');
            !ch.is_alphanumeric() && ch != '_' && ch != '$'
        };
        let after_index = start + word.len();
        let after_ok = text[after_index..]
            .chars()
            .next()
            .is_none_or(|ch| !is_word_char(ch));
        let _ = bytes;
        if before_ok && after_ok {
            return true;
        }
        from = start + word.len();
    }
    false
}

fn followed_by_paren(text: &str, word: &str) -> bool {
    let mut from = 0;
    while let Some(pos) = text[from..].find(word) {
        let start = from + pos;
        let before_ok = start == 0 || {
            let ch = text[..start].chars().last().unwrap_or(' ');
            !ch.is_alphanumeric() && ch != '_' && ch != '$'
        };
        if before_ok {
            let rest = text[start + word.len()..].trim_start();
            if rest.starts_with('(') {
                return true;
            }
        }
        from = start + word.len();
    }
    false
}

fn has_secret_assignment(line: &str) -> bool {
    let lower = line.to_lowercase();
    let keys = [
        "api_key", "api-key", "apikey", "secret", "password", "token",
    ];
    for key in keys {
        let mut from = 0;
        while let Some(pos) = lower[from..].find(key) {
            let start = from + pos;
            let mut index = start + key.len();
            let bytes = lower.as_bytes();
            while index < bytes.len() && bytes[index].is_ascii_whitespace() {
                index += 1;
            }
            if index < bytes.len() && (bytes[index] == b':' || bytes[index] == b'=') {
                index += 1;
                while index < bytes.len() && bytes[index].is_ascii_whitespace() {
                    index += 1;
                }
                if index < bytes.len() && (bytes[index] == b'\'' || bytes[index] == b'"') {
                    index += 1;
                    let value_start = index;
                    while index < bytes.len()
                        && (bytes[index].is_ascii_alphanumeric()
                            || bytes[index] == b'_'
                            || bytes[index] == b'-')
                    {
                        index += 1;
                    }
                    if index - value_start >= 16
                        && index < bytes.len()
                        && (bytes[index] == b'\'' || bytes[index] == b'"')
                    {
                        return true;
                    }
                }
            }
            from = start + key.len();
        }
    }
    false
}

#[utoipa::path(
    post,
    path = "/api/v1/workspace/plugin-action",
    tag = "workspace",
    request_body = PluginActionPayload,
    responses(
        (status = 200, description = "Plugin action outcome", body = serde_json::Value),
        (status = 400, description = "Validation error", body = crate::api::auth::NodeErrorBody),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions", body = crate::api::auth::NodeErrorBody),
        (status = 409, description = "No local checkout attached", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn plugin_action(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<PluginActionPayload>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = require_writer_node(context.role, "runs:manage") {
        return response;
    }
    if let Err(response) =
        host_gate("Workspace plugin actions are available on local Kepler server.")
    {
        return response;
    }
    let action = payload.action.trim().to_string();
    let known = [
        "typecheck_workspace",
        "run_file_tests",
        "lint_file",
        "git_blame_file",
        "security_scan_file",
    ];
    if !known.contains(&action.as_str()) {
        return node_error(
            StatusCode::BAD_REQUEST,
            format!("Unsupported plugin action \"{action}\"."),
        );
    }
    let project_id = parse_uuid(payload.project_id.as_ref());
    let repository_id = parse_uuid(payload.repository_id.as_ref());
    if let Some(project_id) = project_id {
        if let Err(response) = project_access(&state, &headers, Some(project_id)).await {
            return response;
        }
    }
    let root = match resolve_root(&state, &context, project_id, repository_id).await {
        Ok(root) => root,
        Err(error) => return error.into_response(),
    };
    let Some(root) = root else {
        return node_error(
            StatusCode::CONFLICT,
            "Attach a local checkout before running plugin actions.",
        );
    };
    let rel_file_path = payload.file_path.clone().unwrap_or_default();
    let confined = if rel_file_path.is_empty() {
        None
    } else {
        match confine(&root.path, &rel_file_path, true) {
            Some(path) => Some(path),
            None => {
                return node_error(
                    StatusCode::BAD_REQUEST,
                    "Invalid or out-of-workspace filePath.",
                )
            }
        }
    };

    // IDE Store gate (Node `findPlugin`): the action needs an enabled plugin
    // matching its slug or category, checked after confinement and before
    // any file work. A database error fails closed with a 500.
    {
        let (gate_slugs, gate_categories, gate_message): (&[&str], &[&str], &str) =
            match action.as_str() {
                "typecheck_workspace" => (
                    &["typescript-language-pack"],
                    &["language"],
                    "Enable the TypeScript & React Language Pack plugin in the Market first.",
                ),
                "run_file_tests" => (
                    &["vitest-runner"],
                    &["testing"],
                    "Enable the Vitest Focused Test Runner plugin in the Market first.",
                ),
                "lint_file" => (
                    &["eslint-strict-guard"],
                    &["lint"],
                    "Enable the ESLint & Code Quality Guard plugin in the Market first.",
                ),
                "git_blame_file" => (
                    &["git-lens-provenance"],
                    &["git"],
                    "Enable the Git Blame & Commit Provenance plugin in the Market first.",
                ),
                _ => (
                    &["owasp-secret-scanner"],
                    &["security"],
                    "Enable the OWASP & Secret Leak Scanner plugin in the Market first.",
                ),
            };
        if let Err(error) =
            crate::store_core::ensure_plugins_seeded(&state, context.organization.id).await
        {
            return ApiError::internal(error).into_response();
        }
        let gate_slugs: Vec<String> = gate_slugs.iter().map(|slug| slug.to_string()).collect();
        let gate_categories: Vec<String> = gate_categories
            .iter()
            .map(|slug| slug.to_string())
            .collect();
        let enabled_plugin: Option<String> = match sqlx::query_scalar(
            "SELECT id FROM store_plugins \
             WHERE organization_id = $1 AND enabled = true \
               AND (slug = ANY($2) OR category = ANY($3)) \
             ORDER BY seq DESC LIMIT 1",
        )
        .bind(context.organization.id)
        .bind(&gate_slugs)
        .bind(&gate_categories)
        .fetch_optional(&state.db)
        .await
        {
            Ok(found) => found,
            Err(error) => return ApiError::internal(error).into_response(),
        };
        if enabled_plugin.is_none() {
            return node_error(StatusCode::CONFLICT, gate_message);
        }
    }

    let started = Instant::now();
    let mut ok = true;
    let mut output: String;
    let mut findings: Vec<PluginFinding> = Vec::new();
    let plugin_name = match action.as_str() {
        "typecheck_workspace" => "TypeScript Strict LSP",
        "run_file_tests" => "Vitest Runner Bridge",
        "lint_file" => "ESLint Guard",
        "git_blame_file" => "GitLens Diff Inspector",
        _ => "Security SAST Scanner",
    };

    match action.as_str() {
        "typecheck_workspace" => {
            let result = run_command("npx", &["tsc", "--noEmit"], &root.path, 25).await;
            if result.code == 0 && !result.timed_out {
                let text = format!("{}{}", result.stdout, result.stderr);
                output = sanitize_output(text.trim());
                if output.is_empty() {
                    output = "TypeScript check passed with 0 errors.".to_string();
                }
            } else {
                ok = false;
                output = truncate_chars(
                    &sanitize_output(&format!("{}\n{}", result.stdout, result.stderr)),
                    6000,
                );
            }
        }
        "run_file_tests" => {
            let Some(file) = confined.clone() else {
                return node_error(
                    StatusCode::BAD_REQUEST,
                    "Open a test file (*.test.ts or *.spec.ts) to run file tests.",
                );
            };
            if !file.is_file() {
                return node_error(
                    StatusCode::BAD_REQUEST,
                    "Open a test file (*.test.ts or *.spec.ts) to run file tests.",
                );
            }
            let lower = file.to_string_lossy().to_lowercase();
            let is_test = [
                ".test.ts",
                ".test.tsx",
                ".test.js",
                ".test.mjs",
                ".spec.ts",
                ".spec.tsx",
                ".spec.js",
                ".spec.mjs",
            ]
            .iter()
            .any(|ext| lower.ends_with(ext));
            if !is_test {
                return node_error(
                    StatusCode::BAD_REQUEST,
                    "Active file is not a *.test.* or *.spec.* test suite.",
                );
            }
            let rel_target = file
                .strip_prefix(&root.path)
                .unwrap_or(&file)
                .to_string_lossy()
                .replace('\\', "/");
            let runner_args: Vec<&str> =
                if rel_target.contains("src/renderer/") || rel_target.contains("phase11") {
                    vec!["vitest", "run", &rel_target]
                } else {
                    vec!["tsx", "--test", &rel_target]
                };
            let result = run_command("npx", &runner_args, &root.path, 25).await;
            if result.code != 0 || result.timed_out {
                ok = false;
            }
            let combined = sanitize_output(&format!("{}\n{}", result.stdout, result.stderr));
            output = truncate_chars(combined.trim(), 6000);
        }
        "lint_file" => {
            let Some(file) = confined.clone().filter(|path| path.is_file()) else {
                return node_error(StatusCode::BAD_REQUEST, "Select a workspace file to lint.");
            };
            let content = read_lossy(&file).unwrap_or_default();
            for (index, line) in content.lines().enumerate() {
                if contains_word(line, "console") && line.contains(".log(") {
                    findings.push(PluginFinding {
                        line: (index + 1) as i32,
                        severity: "info".to_string(),
                        rule: "no-console".to_string(),
                        message: "Unexpected console.log statement.".to_string(),
                    });
                }
                if contains_word(line, "any") && (line.contains(": any") || line.contains("as any"))
                {
                    findings.push(PluginFinding {
                        line: (index + 1) as i32,
                        severity: "medium".to_string(),
                        rule: "no-explicit-any".to_string(),
                        message: "Avoid explicit `any` type.".to_string(),
                    });
                }
                if line.contains("TODO") || line.contains("FIXME") {
                    findings.push(PluginFinding {
                        line: (index + 1) as i32,
                        severity: "info".to_string(),
                        rule: "no-warning-comments".to_string(),
                        message: "Pending TODO/FIXME marker.".to_string(),
                    });
                }
            }
            let rel = file
                .strip_prefix(&root.path)
                .unwrap_or(&file)
                .to_string_lossy()
                .replace('\\', "/");
            output = if findings.is_empty() {
                format!("Lint clean for {rel} (0 diagnostics).")
            } else {
                findings
                    .iter()
                    .map(|f| format!("L{} [{}] {}: {}", f.line, f.severity, f.rule, f.message))
                    .collect::<Vec<_>>()
                    .join("\n")
            };
        }
        "git_blame_file" => {
            let Some(file) = confined.clone().filter(|path| path.is_file()) else {
                return node_error(
                    StatusCode::BAD_REQUEST,
                    "Select a workspace file to inspect git history.",
                );
            };
            let rel_target = file
                .strip_prefix(&root.path)
                .unwrap_or(&file)
                .to_string_lossy()
                .replace('\\', "/");
            let log = git_output(
                &root.path,
                &[
                    "log",
                    "-n",
                    "8",
                    "--pretty=format:%h %ad %an — %s",
                    "--date=short",
                    "--",
                    &rel_target,
                ],
                8,
            )
            .await;
            let stat = git_output(&root.path, &["status", "--short", "--", &rel_target], 5).await;
            match (log, stat) {
                (Ok(log_out), Ok(stat_out)) => {
                    let log_trimmed = log_out.trim();
                    output = [
                        format!("File: {rel_target}"),
                        format!(
                            "Status: {}",
                            if stat_out.trim().is_empty() {
                                "clean".to_string()
                            } else {
                                stat_out.trim().to_string()
                            }
                        ),
                        "Recent Commits:".to_string(),
                        if log_trimmed.is_empty() {
                            "(no commit history found)".to_string()
                        } else {
                            log_trimmed.to_string()
                        },
                    ]
                    .join("\n");
                }
                (Err(message), _) | (_, Err(message)) => {
                    ok = false;
                    output = sanitize_output(&message);
                }
            }
        }
        _ => {
            // security_scan_file
            let Some(file) = confined.clone().filter(|path| path.is_file()) else {
                return node_error(StatusCode::BAD_REQUEST, "Select a workspace file to scan.");
            };
            let content = read_lossy(&file).unwrap_or_default();
            for (index, line) in content.lines().enumerate() {
                let mut push = |severity: &str, rule: &str, message: &str| {
                    findings.push(PluginFinding {
                        line: (index + 1) as i32,
                        severity: severity.to_string(),
                        rule: rule.to_string(),
                        message: message.to_string(),
                    });
                };
                if followed_by_paren(line, "eval") {
                    push("high", "sast/no-eval", "Dynamic eval() execution detected.");
                }
                if line.contains("dangerouslySetInnerHTML") {
                    push(
                        "high",
                        "sast/xss-html",
                        "Raw HTML injection via dangerouslySetInnerHTML.",
                    );
                }
                if shell_true_present(line) {
                    push(
                        "high",
                        "sast/shell-injection",
                        "Child process spawned with shell: true.",
                    );
                }
                if followed_by_paren(line, "execSync") || followed_by_paren(line, "exec") {
                    push(
                        "medium",
                        "sast/shell-exec",
                        "Prefer argv-based execFile/execFileSync over shell exec.",
                    );
                }
                if has_secret_assignment(line) {
                    push(
                        "high",
                        "sast/hardcoded-secret",
                        "Potential hardcoded secret literal.",
                    );
                }
                if contains_word(line, "innerHTML") && line.contains("innerHTML") {
                    let after = line.split("innerHTML").nth(1).unwrap_or_default();
                    if after.trim_start().starts_with('=') {
                        push("high", "sast/dom-xss", "Direct innerHTML assignment.");
                    }
                }
            }
            ok = !findings.iter().any(|finding| finding.severity == "high");
            let rel = file
                .strip_prefix(&root.path)
                .unwrap_or(&file)
                .to_string_lossy()
                .replace('\\', "/");
            output = if findings.is_empty() {
                format!("SAST Scan PASSED for {rel} (0 security findings).")
            } else {
                findings
                    .iter()
                    .map(|f| {
                        format!(
                            "L{} [{}] {}: {}",
                            f.line,
                            f.severity.to_uppercase(),
                            f.rule,
                            f.message
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            };
        }
    }

    Json(json!({
        "ok": ok,
        "action": action,
        "pluginName": plugin_name,
        "filePath": if rel_file_path.is_empty() { Value::Null } else { json!(rel_file_path) },
        "findings": findings,
        "output": sanitize_output(&output),
        "durationMs": started.elapsed().as_millis() as i64,
    }))
    .into_response()
}

fn shell_true_present(line: &str) -> bool {
    let mut from = 0;
    while let Some(pos) = line[from..].find("shell") {
        let start = from + pos;
        let mut index = start + "shell".len();
        let bytes = line.as_bytes();
        while index < bytes.len() && bytes[index].is_ascii_whitespace() {
            index += 1;
        }
        if index < bytes.len() && bytes[index] == b':' {
            index += 1;
            while index < bytes.len() && bytes[index].is_ascii_whitespace() {
                index += 1;
            }
            if line[index..].starts_with("true") {
                let after = &line[index + 4..];
                if after.chars().next().is_none_or(|ch| !is_word_char(ch)) {
                    return true;
                }
            }
        }
        from = start + "shell".len();
    }
    false
}

// ---------------------------------------------------------------------------
// R3c-2: PTY sessions, isolated worktrees, attach-current and clone-github.
// ---------------------------------------------------------------------------

const PTY_MAX_PER_USER: usize = 12;
const PTY_MAX_TOTAL: usize = 32;
/// Below this much free memory no new terminal opens: the ones at work need it.
const PTY_MIN_FREE_MIB: u64 = 1024;
const PTY_IDLE_TTL: Duration = Duration::from_secs(15 * 60);
/// An agent that prints nothing for this long waits for its owner: it is not at work.
const AGENT_QUIET: Duration = Duration::from_secs(20);
const AGENT_WATCH_INTERVAL: Duration = Duration::from_secs(2);
const PTY_REAP_INTERVAL: Duration = Duration::from_secs(60);
const PTY_BUFFER_CHUNKS: usize = 300;
const PTY_SUB_LIMIT: usize = 64;
const PTY_INPUT_MAX: usize = 8192;

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct PtyInfo {
    pub id: Uuid,
    #[serde(rename = "cwdLabel")]
    pub cwd_label: String,
    pub mode: String,
    #[serde(rename = "createdAt")]
    pub created_at: DateTime<Utc>,
    pub closed: bool,
    #[serde(rename = "projectId", skip_serializing_if = "Option::is_none")]
    pub project_id: Option<Uuid>,
    /// Whether a program runs in it now. Such a terminal ends only when its owner asks.
    pub running: bool,
    /// The name of that program.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub program: Option<String>,
}

#[derive(Debug, Clone)]
pub enum PtyEvent {
    Data { chunk: String },
    Exit { exit_code: i32 },
}

#[allow(dead_code)]
pub struct PtySubscribe {
    pub info: PtyInfo,
    pub replay: String,
    pub closed: bool,
    pub exit_code: i32,
    pub rx: tokio::sync::mpsc::Receiver<PtyEvent>,
    /// Held for its Drop side effect: unsubscribes when the stream ends.
    #[allow(dead_code)]
    pub guard: PtySubGuard,
}

pub struct PtySubGuard {
    registry: Option<WebPtyRegistry>,
    session_id: Uuid,
    sub_id: u64,
}

impl Drop for PtySubGuard {
    fn drop(&mut self) {
        if let Some(registry) = self.registry.take() {
            registry.unsubscribe(self.session_id, self.sub_id);
        }
    }
}

/// What a terminal printed, the window it printed in and how long it has been still.
pub struct PtyScreen {
    pub info: PtyInfo,
    pub output: String,
    pub cols: u16,
    pub rows: u16,
    pub quiet: Duration,
}

struct ManagedPty {
    id: Uuid,
    owner_user_id: Uuid,
    organization_id: Uuid,
    project_id: Option<Uuid>,
    cwd_label: String,
    created_at: DateTime<Utc>,
    terminal: TerminalSession,
    size: Mutex<(u16, u16)>,
    last_activity: Mutex<Instant>,
    buffer: Mutex<VecDeque<String>>,
    subscribers: Mutex<HashMap<u64, tokio::sync::mpsc::Sender<PtyEvent>>>,
    next_sub: Mutex<u64>,
    closed: Mutex<bool>,
    exit_code: Mutex<Option<i32>>,
    opened: Instant,
    /// Held by whoever is typing; true once the shell has been seen waiting for a line.
    typing: tokio::sync::Mutex<bool>,
}

/// How long a new shell has to print its prompt, and how long it is quiet after it.
const SHELL_STARTS: Duration = Duration::from_secs(2);
const PROMPT_IS_OUT: Duration = Duration::from_millis(80);

impl ManagedPty {
    /// A shell that is starting throws away what was typed before its prompt: a command sent as soon as
    /// the terminal opened was lost now and then. A program that prints nothing waits the whole time once.
    async fn shell_is_listening(&self) {
        while self.opened.elapsed() < SHELL_STARTS && !self.is_closed() {
            let printed = !self
                .buffer
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .is_empty();
            let quiet = self
                .last_activity
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .elapsed();
            if printed && quiet >= PROMPT_IS_OUT {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    fn is_closed(&self) -> bool {
        *self.closed.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn is_running(&self, processes: &Processes) -> bool {
        !self.is_closed()
            && self
                .terminal
                .pid()
                .is_none_or(|pid| processes.shell_is_busy(pid))
    }

    fn info(&self, processes: &Processes) -> PtyInfo {
        PtyInfo {
            id: self.id,
            cwd_label: self.cwd_label.clone(),
            mode: "pty".to_string(),
            created_at: self.created_at,
            closed: self.is_closed(),
            project_id: self.project_id,
            running: self.is_running(processes),
            program: self
                .terminal
                .pid()
                .filter(|_| !self.is_closed())
                .and_then(|pid| processes.program_in(pid)),
        }
    }
}

fn broadcast_pty(rec: &ManagedPty, event: &PtyEvent) {
    let mut subscribers = rec.subscribers.lock().unwrap_or_else(|e| e.into_inner());
    subscribers.retain(|_, tx| tx.try_send(event.clone()).is_ok());
}

pub enum PtyCreateError {
    Capacity,
    Memory,
    Spawn(String),
}

#[derive(Clone)]
pub struct WebPtyRegistry {
    terminals: TerminalManager,
    sessions: Arc<tokio::sync::RwLock<HashMap<Uuid, Arc<ManagedPty>>>>,
    /// One terminal opens at a time, so two requests never pass the limit together.
    opening: Arc<tokio::sync::Mutex<()>>,
}

impl WebPtyRegistry {
    pub fn new(terminals: TerminalManager) -> Self {
        let registry = Self {
            terminals,
            sessions: Arc::new(tokio::sync::RwLock::new(HashMap::new())),
            opening: Arc::default(),
        };
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            let reaper = registry.clone();
            handle.spawn(async move {
                loop {
                    tokio::time::sleep(PTY_REAP_INTERVAL).await;
                    reaper.reap_idle(PTY_IDLE_TTL).await;
                }
            });
        }
        registry
    }

    pub async fn create(
        &self,
        user_id: Uuid,
        organization_id: Uuid,
        project_id: Option<Uuid>,
        cwd: &Path,
        cols: f64,
        rows: f64,
    ) -> Result<PtyInfo, PtyCreateError> {
        let _opening = self.opening.lock().await;
        self.reap_idle(PTY_IDLE_TTL).await;
        // At the limit the new terminal is refused. An open one is never ended to make room.
        {
            let sessions = self.sessions.read().await;
            let open = sessions.values().filter(|rec| !rec.is_closed());
            let mine = open
                .clone()
                .filter(|rec| {
                    rec.owner_user_id == user_id && rec.organization_id == organization_id
                })
                .count();
            if mine >= PTY_MAX_PER_USER || open.count() >= PTY_MAX_TOTAL {
                return Err(PtyCreateError::Capacity);
            }
        }
        if crate::processes::available_memory_mib().is_some_and(|free| free < PTY_MIN_FREE_MIB) {
            return Err(PtyCreateError::Memory);
        }
        let (program, args) = shell_program();
        let (program, args) = unit::in_unit(program, args);
        let config = TerminalSpawnConfig {
            program,
            args,
            working_directory: Some(cwd.to_path_buf()),
            env: pty_child_env(),
            inherit_env: false,
            mode: TerminalMode::Pty {
                rows: safe_rows(rows),
                cols: safe_cols(cols),
            },
            close_stdin: false,
        };
        let terminal = self
            .terminals
            .spawn(config)
            .await
            .map_err(|error| PtyCreateError::Spawn(error.to_string()))?;
        let id = terminal.id();
        let rec = Arc::new(ManagedPty {
            id,
            owner_user_id: user_id,
            organization_id,
            project_id,
            cwd_label: cwd
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .filter(|name| !name.is_empty())
                .unwrap_or_else(|| cwd.display().to_string()),
            created_at: Utc::now(),
            terminal: terminal.clone(),
            size: Mutex::new((safe_cols(cols), safe_rows(rows))),
            last_activity: Mutex::new(Instant::now()),
            buffer: Mutex::new(VecDeque::new()),
            subscribers: Mutex::new(HashMap::new()),
            next_sub: Mutex::new(1),
            closed: Mutex::new(false),
            exit_code: Mutex::new(None),
            opened: Instant::now(),
            typing: tokio::sync::Mutex::new(false),
        });
        // Before the history is read: a line printed between the two would be on nobody's screen.
        let mut rx = terminal.subscribe();
        {
            let history = redact_secrets(&terminal.read_history());
            if !history.is_empty() {
                rec.buffer
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .push_back(history);
            }
        }
        self.sessions.write().await.insert(id, rec.clone());

        let monitor_rec = rec.clone();
        tokio::spawn(async move {
            loop {
                match rx.recv().await {
                    Ok(chunk) => {
                        let text = redact_secrets(&chunk.data);
                        {
                            let mut buffer =
                                monitor_rec.buffer.lock().unwrap_or_else(|e| e.into_inner());
                            buffer.push_back(text.clone());
                            while buffer.len() > PTY_BUFFER_CHUNKS {
                                buffer.pop_front();
                            }
                        }
                        *monitor_rec
                            .last_activity
                            .lock()
                            .unwrap_or_else(|e| e.into_inner()) = Instant::now();
                        broadcast_pty(&monitor_rec, &PtyEvent::Data { chunk: text });
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(_) => break,
                }
            }
        });
        let watch_rec = rec.clone();
        tokio::spawn(async move {
            loop {
                let snapshot = watch_rec.terminal.snapshot().await;
                let running = format!("{:?}", snapshot.state) == "Running";
                if !running {
                    let code = snapshot.exit_code.unwrap_or(0);
                    *watch_rec
                        .exit_code
                        .lock()
                        .unwrap_or_else(|e| e.into_inner()) = Some(code);
                    *watch_rec.closed.lock().unwrap_or_else(|e| e.into_inner()) = true;
                    broadcast_pty(&watch_rec, &PtyEvent::Exit { exit_code: code });
                    watch_rec
                        .subscribers
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .clear();
                    break;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        });
        Ok(rec.info(&Processes::read()))
    }

    async fn owned(
        &self,
        id: Uuid,
        user_id: Uuid,
        organization_id: Uuid,
    ) -> Option<Arc<ManagedPty>> {
        let sessions = self.sessions.read().await;
        let rec = sessions.get(&id)?;
        (rec.owner_user_id == user_id && rec.organization_id == organization_id)
            .then(|| rec.clone())
    }

    pub async fn write_input(
        &self,
        id: Uuid,
        user_id: Uuid,
        organization_id: Uuid,
        data: &str,
    ) -> bool {
        let Some(rec) = self.owned(id, user_id, organization_id).await else {
            return false;
        };
        if *rec.closed.lock().unwrap_or_else(|e| e.into_inner()) {
            return false;
        }
        let mut truncated = data.to_string();
        while truncated.len() > PTY_INPUT_MAX {
            truncated.pop();
        }
        // One write at a time, so what is typed keeps its order also while the shell starts.
        let mut listening = rec.typing.lock().await;
        if !*listening {
            rec.shell_is_listening().await;
            *listening = true;
        }
        let ok = rec.terminal.write_input(truncated.as_bytes()).await.is_ok();
        if ok {
            *rec.last_activity.lock().unwrap_or_else(|e| e.into_inner()) = Instant::now();
        }
        ok
    }

    pub async fn resize(
        &self,
        id: Uuid,
        user_id: Uuid,
        organization_id: Uuid,
        cols: f64,
        rows: f64,
    ) -> bool {
        let Some(rec) = self.owned(id, user_id, organization_id).await else {
            return false;
        };
        if *rec.closed.lock().unwrap_or_else(|e| e.into_inner()) {
            return false;
        }
        let resized = rec
            .terminal
            .resize(safe_rows(rows), safe_cols(cols))
            .await
            .is_ok();
        if resized {
            *rec.size.lock().unwrap_or_else(|e| e.into_inner()) =
                (safe_cols(cols), safe_rows(rows));
        }
        resized
    }

    pub async fn screen(
        &self,
        id: Uuid,
        user_id: Uuid,
        organization_id: Uuid,
    ) -> Option<PtyScreen> {
        let rec = self.owned(id, user_id, organization_id).await?;
        let (cols, rows) = *rec.size.lock().unwrap_or_else(|e| e.into_inner());
        let output = rec
            .buffer
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .map(String::as_str)
            .collect();
        let quiet = rec
            .last_activity
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .elapsed();
        Some(PtyScreen {
            info: rec.info(&Processes::read()),
            output,
            cols,
            rows,
            quiet,
        })
    }

    pub async fn subscribe(
        &self,
        id: Uuid,
        user_id: Uuid,
        organization_id: Uuid,
    ) -> Option<PtySubscribe> {
        let rec = self.owned(id, user_id, organization_id).await?;
        let (tx, rx) = tokio::sync::mpsc::channel::<PtyEvent>(PTY_SUB_LIMIT);
        let sub_id = {
            let mut next = rec.next_sub.lock().unwrap_or_else(|e| e.into_inner());
            let value = *next;
            *next += 1;
            value
        };
        rec.subscribers
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(sub_id, tx);
        let replay = rec
            .buffer
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .cloned()
            .collect::<Vec<_>>()
            .join("");
        let closed_now = *rec.closed.lock().unwrap_or_else(|e| e.into_inner());
        let exit_code_now = rec
            .exit_code
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .unwrap_or(0);
        Some(PtySubscribe {
            info: rec.info(&Processes::read()),
            replay,
            closed: closed_now,
            exit_code: exit_code_now,
            rx,
            guard: PtySubGuard {
                registry: Some(self.clone()),
                session_id: id,
                sub_id,
            },
        })
    }

    fn unsubscribe(&self, session_id: Uuid, sub_id: u64) {
        if let Ok(sessions) = self.sessions.try_read() {
            if let Some(rec) = sessions.get(&session_id) {
                if let Ok(mut subscribers) = rec.subscribers.lock() {
                    subscribers.remove(&sub_id);
                }
            }
        }
    }

    pub async fn close(&self, id: Uuid, user_id: Uuid, organization_id: Uuid) -> bool {
        let Some(rec) = self.owned(id, user_id, organization_id).await else {
            return false;
        };
        self.terminate_record(&rec).await;
        self.sessions.write().await.remove(&id);
        let _ = self.terminals.remove(id).await;
        true
    }

    /// Keeps the places of the machine told of the agents people run in the terminals.
    pub fn watch_agents(&self, places: AgentPlaces) {
        let registry = self.clone();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(AGENT_WATCH_INTERVAL).await;
                places.set_terminals(registry.agents(AGENT_QUIET).await);
            }
        });
    }

    async fn agents(&self, quiet: Duration) -> Vec<AgentAtWork> {
        let sessions = self.sessions.read().await;
        let active: Vec<&Arc<ManagedPty>> = sessions
            .values()
            .filter(|rec| !rec.is_closed())
            .filter(|rec| {
                let last = *rec.last_activity.lock().unwrap_or_else(|e| e.into_inner());
                last.elapsed() < quiet
            })
            .collect();
        if active.is_empty() {
            return Vec::new();
        }
        let processes = Processes::read();
        let mut agents: Vec<AgentAtWork> = active
            .into_iter()
            .filter_map(|rec| {
                let name = processes.agent_in(rec.terminal.pid()?)?;
                let mut agent = AgentAtWork::new(AgentKind::Terminal, name)
                    .of(rec.organization_id, rec.project_id)
                    .reference(Some(rec.id.to_string()));
                agent.since = rec.created_at;
                Some(agent)
            })
            .collect();
        agents.sort_by_key(|agent| agent.since);
        agents
    }

    /// The open terminals of a person in an organization, oldest first.
    pub async fn list(&self, user_id: Uuid, organization_id: Uuid) -> Vec<PtyInfo> {
        let processes = Processes::read();
        let sessions = self.sessions.read().await;
        let mut open: Vec<PtyInfo> = sessions
            .values()
            .filter(|rec| rec.owner_user_id == user_id && rec.organization_id == organization_id)
            .filter(|rec| !rec.is_closed())
            .map(|rec| rec.info(&processes))
            .collect();
        open.sort_by_key(|info| info.created_at);
        open
    }

    /// Forgets the terminals that ended, and ends the silent ones with nothing running in them. A
    /// program that prints nothing for hours is still a program at work.
    async fn reap_idle(&self, silent_for: Duration) {
        let stale: Vec<Arc<ManagedPty>> = {
            let sessions = self.sessions.read().await;
            let now = Instant::now();
            sessions
                .values()
                .filter(|rec| {
                    rec.is_closed()
                        || now.duration_since(
                            *rec.last_activity.lock().unwrap_or_else(|e| e.into_inner()),
                        ) > silent_for
                })
                .cloned()
                .collect()
        };
        if stale.is_empty() {
            return;
        }
        let processes = Processes::read();
        for rec in stale.iter().filter(|rec| !rec.is_running(&processes)) {
            self.terminate_record(rec).await;
            self.sessions.write().await.remove(&rec.id);
            let _ = self.terminals.remove(rec.id).await;
        }
    }

    async fn terminate_record(&self, rec: &ManagedPty) {
        let _ = rec.terminal.terminate().await;
        let stored = *rec.exit_code.lock().unwrap_or_else(|e| e.into_inner());
        let snapshot = rec.terminal.snapshot().await;
        let code = stored.or(snapshot.exit_code).unwrap_or(0);
        *rec.exit_code.lock().unwrap_or_else(|e| e.into_inner()) = Some(code);
        let was_closed = *rec.closed.lock().unwrap_or_else(|e| e.into_inner());
        *rec.closed.lock().unwrap_or_else(|e| e.into_inner()) = true;
        if !was_closed {
            broadcast_pty(rec, &PtyEvent::Exit { exit_code: code });
        }
        rec.subscribers
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
    }
}

fn shell_program() -> (String, Vec<String>) {
    #[cfg(windows)]
    {
        ("powershell.exe".to_string(), Vec::new())
    }
    #[cfg(not(windows))]
    {
        let program = if Path::new("/bin/bash").exists() {
            "/bin/bash"
        } else {
            "/bin/sh"
        };
        (
            program.to_string(),
            vec!["--norc".to_string(), "--noprofile".to_string()],
        )
    }
}

fn pty_child_env() -> BTreeMap<String, String> {
    let mut env = BTreeMap::new();
    env.extend(unit::runtime_dir());
    match std::env::var("PATH") {
        Ok(path) if !path.is_empty() => {
            env.insert("PATH".to_string(), path);
        }
        _ => {
            env.insert(
                "PATH".to_string(),
                "/usr/local/bin:/usr/bin:/bin".to_string(),
            );
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        env.insert("HOME".to_string(), home);
    }
    env.insert("LANG".to_string(), "C".to_string());
    env.insert("GIT_TERMINAL_PROMPT".to_string(), "0".to_string());
    env.insert("TERM".to_string(), "xterm-256color".to_string());
    env.insert("PS1".to_string(), "\\w $ ".to_string());
    env
}

fn safe_cols(value: f64) -> u16 {
    if !value.is_finite() || value <= 0.0 {
        return 100;
    }
    (value.floor() as i64).clamp(40, 240) as u16
}

fn safe_rows(value: f64) -> u16 {
    if !value.is_finite() || value <= 0.0 {
        return 24;
    }
    (value.floor() as i64).clamp(10, 80) as u16
}

/// Node's regex secret redaction, hand-rolled (no regex crate): env-value redaction via
/// `sanitize_output` plus well-known token prefixes with long token bodies.
fn redact_secrets(text: &str) -> String {
    let scrubbed = sanitize_output(text);
    const PREFIXES: &[&str] = &[
        "sk_live_", "rk_test_", "sk-", "AIza", "AKIA", "ASIA", "xoxb-", "xoxp-",
    ];
    let mut out = String::with_capacity(scrubbed.len());
    let mut rest = scrubbed.as_str();
    while !rest.is_empty() {
        let mut next_at = usize::MAX;
        let mut next_prefix = "";
        for prefix in PREFIXES {
            if let Some(pos) = rest.find(prefix) {
                if pos < next_at {
                    next_at = pos;
                    next_prefix = prefix;
                }
            }
        }
        if next_at == usize::MAX {
            out.push_str(rest);
            break;
        }
        out.push_str(&rest[..next_at]);
        let after = &rest[next_at + next_prefix.len()..];
        let run: usize = after
            .chars()
            .take_while(|ch| ch.is_ascii_alphanumeric() || *ch == '_' || *ch == '-')
            .map(|ch| ch.len_utf8())
            .sum();
        if run >= 10 {
            out.push_str("[REDACTED]");
            rest = &after[run..];
        } else {
            out.push_str(&rest[next_at..next_at + next_prefix.len()]);
            rest = &rest[next_at + next_prefix.len()..];
        }
    }
    out
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct CreatePtyPayload {
    #[serde(default, rename = "projectId")]
    pub project_id: Option<String>,
    #[serde(default)]
    pub cols: Option<f64>,
    #[serde(default)]
    pub rows: Option<f64>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct PtySessionResponse {
    pub ok: bool,
    pub session: PtyInfo,
}

fn pty_host_gate() -> Result<(), Response> {
    if host_workspace_allowed() {
        Ok(())
    } else {
        Err(node_error(
            StatusCode::FORBIDDEN,
            "Host workspace terminal disabled.",
        ))
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct PtySessionListResponse {
    pub sessions: Vec<PtyInfo>,
}

#[utoipa::path(
    get,
    path = "/api/v1/workspace/pty/sessions",
    tag = "workspace-pty",
    responses(
        (status = 200, description = "The caller's open terminals, of every project", body = PtySessionListResponse),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn list_pty_sessions(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    Json(PtySessionListResponse {
        sessions: state
            .pty
            .list(context.user.id, context.organization.id)
            .await,
    })
    .into_response()
}

#[utoipa::path(
    post,
    path = "/api/v1/workspace/pty/sessions",
    tag = "workspace-pty",
    request_body = CreatePtyPayload,
    responses(
        (status = 201, description = "Terminal session started", body = PtySessionResponse),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions", body = crate::api::auth::NodeErrorBody),
        (status = 409, description = "No local checkout attached", body = crate::api::auth::NodeErrorBody),
        (status = 429, description = "Terminal capacity reached", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn create_pty_session(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<CreatePtyPayload>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = require_writer_node(context.role, "runs:manage") {
        return response;
    }
    if let Err(response) = pty_host_gate() {
        return response;
    }
    let project_id = parse_uuid(payload.project_id.as_ref());
    if let Some(project_id) = project_id {
        if let Err(response) = project_access(&state, &headers, Some(project_id)).await {
            return response;
        }
    }
    let root = match resolve_root(&state, &context, project_id, None).await {
        Ok(root) => root,
        Err(error) => return error.into_response(),
    };
    let Some(root) = root else {
        return node_error(
            StatusCode::CONFLICT,
            "Attach a local checkout before opening a terminal.",
        );
    };
    match state
        .pty
        .create(
            context.user.id,
            context.organization.id,
            project_id,
            &root.path,
            payload.cols.unwrap_or(100.0),
            payload.rows.unwrap_or(24.0),
        )
        .await
    {
        Ok(info) => (
            StatusCode::CREATED,
            Json(PtySessionResponse {
                ok: true,
                session: info,
            }),
        )
            .into_response(),
        Err(PtyCreateError::Capacity) => node_error(
            StatusCode::TOO_MANY_REQUESTS,
            "Every terminal place is taken. End one to open another.",
        ),
        Err(PtyCreateError::Memory) => node_error(
            StatusCode::TOO_MANY_REQUESTS,
            "This machine is short of memory. End a terminal to open another.",
        ),
        Err(PtyCreateError::Spawn(error)) => {
            tracing::error!(%error, "pty spawn failed");
            node_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Failed to start terminal.",
            )
        }
    }
}

#[allow(dead_code)]
struct PtyStreamState {
    guard: Option<PtySubGuard>,
    initial: std::collections::VecDeque<SseEvent>,
    rx: Option<tokio::sync::mpsc::Receiver<PtyEvent>>,
    finished: bool,
}

fn sse_json_event(name: &str, payload: serde_json::Value) -> SseEvent {
    SseEvent::default().event(name).data(payload.to_string())
}

#[utoipa::path(
    get,
    path = "/api/v1/workspace/pty/sessions/{session_id}/stream",
    tag = "workspace-pty",
    params(("session_id" = Uuid, Path, description = "Terminal session identifier")),
    responses(
        (status = 200, description = "Terminal stream (SSE)", body = String),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Host workspace terminal disabled", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "Terminal session not found", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn stream_pty_session(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(session_id): AxumPath<Uuid>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = pty_host_gate() {
        return response;
    }
    let Some(subscription) = state
        .pty
        .subscribe(session_id, context.user.id, context.organization.id)
        .await
    else {
        return node_error(StatusCode::NOT_FOUND, "Terminal session not found.");
    };
    let info = subscription.info.clone();
    let mut initial: std::collections::VecDeque<SseEvent> = std::collections::VecDeque::new();
    initial.push_back(sse_json_event(
        "ready",
        json!({
            "id": info.id,
            "cwdLabel": info.cwd_label,
            "mode": info.mode,
            "closed": subscription.closed,
        }),
    ));
    if !subscription.replay.is_empty() {
        initial.push_back(sse_json_event(
            "data",
            json!({ "chunk": subscription.replay }),
        ));
    }
    let finished = subscription.closed;
    if finished {
        initial.push_back(sse_json_event(
            "exit",
            json!({ "exitCode": subscription.exit_code }),
        ));
    }
    let state_stream = PtyStreamState {
        guard: Some(subscription.guard),
        initial,
        rx: Some(subscription.rx),
        finished,
    };
    let stream = futures::stream::unfold(state_stream, |mut st| async move {
        if let Some(event) = st.initial.pop_front() {
            return Some((Ok::<SseEvent, std::io::Error>(event), st));
        }
        if st.finished {
            return None;
        }
        let rx = st.rx.as_mut().expect("receiver present until finished");
        match rx.recv().await {
            Some(PtyEvent::Data { chunk }) => {
                let event = sse_json_event("data", json!({ "chunk": chunk }));
                Some((Ok(event), st))
            }
            Some(PtyEvent::Exit { exit_code }) => {
                st.finished = true;
                let event = sse_json_event("exit", json!({ "exitCode": exit_code }));
                Some((Ok(event), st))
            }
            None => None,
        }
    });
    let mut response = Sse::new(stream)
        .keep_alive(
            KeepAlive::new()
                .interval(Duration::from_secs(20))
                .text("ping"),
        )
        .into_response();
    response.headers_mut().insert(
        axum::http::header::CACHE_CONTROL,
        axum::http::HeaderValue::from_static("no-cache, no-transform"),
    );
    response.headers_mut().insert(
        "x-accel-buffering",
        axum::http::HeaderValue::from_static("no"),
    );
    response
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct PtyInputPayload {
    #[serde(default)]
    pub data: Option<String>,
}

#[utoipa::path(
    post,
    path = "/api/v1/workspace/pty/sessions/{session_id}/input",
    tag = "workspace-pty",
    params(("session_id" = Uuid, Path, description = "Terminal session identifier")),
    request_body = PtyInputPayload,
    responses(
        (status = 200, description = "Input written", body = serde_json::Value),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "Terminal session is closed or not found", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn pty_input(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(session_id): AxumPath<Uuid>,
    Json(payload): Json<PtyInputPayload>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = require_writer_node(context.role, "runs:manage") {
        return response;
    }
    if let Err(response) = pty_host_gate() {
        return response;
    }
    let data = payload.data.unwrap_or_default();
    if state
        .pty
        .write_input(session_id, context.user.id, context.organization.id, &data)
        .await
    {
        Json(json!({ "ok": true })).into_response()
    } else {
        node_error(
            StatusCode::NOT_FOUND,
            "Terminal session is closed or not found.",
        )
    }
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct ResizePtyPayload {
    #[serde(default)]
    pub cols: Option<f64>,
    #[serde(default)]
    pub rows: Option<f64>,
}

#[utoipa::path(
    post,
    path = "/api/v1/workspace/pty/sessions/{session_id}/resize",
    tag = "workspace-pty",
    params(("session_id" = Uuid, Path, description = "Terminal session identifier")),
    request_body = ResizePtyPayload,
    responses(
        (status = 200, description = "Resize acknowledged", body = serde_json::Value),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "Terminal session is closed or not found", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn pty_resize(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(session_id): AxumPath<Uuid>,
    Json(payload): Json<ResizePtyPayload>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = require_writer_node(context.role, "runs:manage") {
        return response;
    }
    if let Err(response) = pty_host_gate() {
        return response;
    }
    let resized = state
        .pty
        .resize(
            session_id,
            context.user.id,
            context.organization.id,
            payload.cols.unwrap_or(100.0),
            payload.rows.unwrap_or(24.0),
        )
        .await;
    // The page asks this to know whether the terminal it remembers is still there.
    if !resized {
        return node_error(
            StatusCode::NOT_FOUND,
            "Terminal session is closed or not found.",
        );
    }
    Json(json!({ "ok": true })).into_response()
}

#[utoipa::path(
    delete,
    path = "/api/v1/workspace/pty/sessions/{session_id}",
    tag = "workspace-pty",
    params(("session_id" = Uuid, Path, description = "Terminal session identifier")),
    responses(
        (status = 200, description = "Terminal closed", body = serde_json::Value),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn pty_close(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(session_id): AxumPath<Uuid>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = require_writer_node(context.role, "runs:manage") {
        return response;
    }
    if let Err(response) = pty_host_gate() {
        return response;
    }
    let _ = state
        .pty
        .close(session_id, context.user.id, context.organization.id)
        .await;
    Json(json!({ "ok": true })).into_response()
}

// --- Worktrees, attach-current, clone-github ---

pub fn sanitize_branch_slug(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.starts_with('-')
        || trimmed.contains("..")
        || trimmed.contains("@{")
    {
        return None;
    }
    let mut cleaned = String::new();
    let mut last_dash = false;
    for ch in trimmed.to_lowercase().chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-' | '/') {
            cleaned.push(ch);
            last_dash = false;
        } else if !last_dash {
            cleaned.push('-');
            last_dash = true;
        }
    }
    let mut collapsed = String::new();
    let mut last_slash = false;
    for ch in cleaned.chars() {
        if ch == '/' {
            if last_slash {
                continue;
            }
            last_slash = true;
        } else {
            last_slash = false;
        }
        collapsed.push(ch);
    }
    let cleaned = collapsed.trim_matches(|c| c == '-' || c == '/');
    if cleaned.len() < 2 || cleaned.len() > 64 {
        return None;
    }
    if cleaned.contains("..") || cleaned.starts_with('-') || cleaned.contains("@{") {
        return None;
    }
    let mut chars = cleaned.chars();
    let first = chars.next()?;
    if !first.is_ascii_alphanumeric() {
        return None;
    }
    if !chars.all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-' | '/')) {
        return None;
    }
    Some(cleaned.to_string())
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct GitWorktreeEntry {
    pub path: String,
    pub head: String,
    pub branch: String,
    #[serde(rename = "isMain")]
    pub is_main: bool,
    #[serde(rename = "isKeplerManaged")]
    pub is_kepler_managed: bool,
}

fn parse_worktree_porcelain(
    raw: &str,
    root_canon: &Path,
    container_canon: &Path,
) -> Vec<GitWorktreeEntry> {
    let mut entries = Vec::new();
    for (idx, block) in raw
        .trim()
        .split("\n\n")
        .filter(|b| !b.trim().is_empty())
        .enumerate()
    {
        let mut wt_path = String::new();
        let mut head = String::new();
        let mut branch = "detached".to_string();
        for line in block.lines() {
            if let Some(rest) = line.strip_prefix("worktree ") {
                wt_path = rest.trim().to_string();
            } else if let Some(rest) = line.strip_prefix("HEAD ") {
                head = rest.trim().chars().take(10).collect();
            } else if let Some(rest) = line.strip_prefix("branch ") {
                branch = rest
                    .trim()
                    .strip_prefix("refs/heads/")
                    .unwrap_or(rest.trim())
                    .to_string();
            }
        }
        if wt_path.is_empty() {
            continue;
        }
        let raw_path = PathBuf::from(&wt_path);
        let canon = std::fs::canonicalize(&raw_path).unwrap_or(raw_path);
        let is_main = idx == 0 || canon == root_canon;
        let is_kepler_managed = canon != container_canon && canon.starts_with(container_canon);
        entries.push(GitWorktreeEntry {
            path: canon.display().to_string(),
            head,
            branch,
            is_main,
            is_kepler_managed,
        });
    }
    entries
}

async fn list_git_worktrees(root: &Path) -> Vec<GitWorktreeEntry> {
    let Ok(raw) = git_output(root, &["worktree", "list", "--porcelain"], 3).await else {
        return Vec::new();
    };
    let root_canon = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let container = root_canon.join(".kepler-worktrees");
    let container_canon = std::fs::canonicalize(&container).unwrap_or(container);
    let mut entries = parse_worktree_porcelain(&raw, &root_canon, &container_canon);
    let base = crate::orchestrator::dispatch::worktree_base();
    for path in task_copies(&root_canon, &container_canon, base.as_deref()) {
        let head = git_output(&path, &["rev-parse", "HEAD"], 3).await;
        let branch = git_output(&path, &["rev-parse", "--abbrev-ref", "HEAD"], 3).await;
        if let (Ok(head), Ok(branch)) = (head, branch) {
            entries.push(GitWorktreeEntry {
                is_kepler_managed: path.starts_with(&container_canon),
                path: path.display().to_string(),
                head: head.trim().chars().take(10).collect(),
                branch: branch.trim().to_string(),
                is_main: false,
            });
        }
    }
    entries
}

/// The copies made for tasks of the project at `root_canon`: those under `.kepler-worktrees/`, and
/// those of its runs, one folder per run under the swarm's base.
fn task_copies(root_canon: &Path, container: &Path, swarm_base: Option<&Path>) -> Vec<PathBuf> {
    let folders = |dir: &Path| -> Vec<PathBuf> {
        std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path())
            .collect()
    };
    let mut paths = folders(container);
    for run in swarm_base.map(folders).unwrap_or_default() {
        paths.extend(folders(&run));
    }
    let mut copies: Vec<PathBuf> = paths
        .into_iter()
        .filter(|path| kepler_swarm_engine::is_task_copy_of(root_canon, path))
        .filter_map(|path| std::fs::canonicalize(path).ok())
        .collect();
    copies.sort();
    copies
}

/// True when `target` is a linked worktree of the repository at `root_canon`: its `.git` file
/// points into that repository's own `worktrees` directory.
fn is_linked_worktree_of(root_canon: &Path, target: &Path) -> bool {
    let Ok(text) = std::fs::read_to_string(target.join(".git")) else {
        return false;
    };
    let Some(gitdir) = text.trim().strip_prefix("gitdir:") else {
        return false;
    };
    let Ok(gitdir) = std::fs::canonicalize(gitdir.trim()) else {
        return false;
    };
    let Ok(admin) = std::fs::canonicalize(root_canon.join(".git/worktrees")) else {
        return false;
    };
    gitdir.starts_with(admin)
}

/// A worktree this workspace may diff, merge or remove: one under `.kepler-worktrees/`, or one a
/// swarm run created under its worktree base that belongs to this very repository.
pub(crate) fn confined_worktree(root: &Path, raw: &str) -> Option<PathBuf> {
    confined_worktree_in(root, raw, crate::orchestrator::dispatch::worktree_base())
}

fn confined_worktree_in(root: &Path, raw: &str, swarm_base: Option<PathBuf>) -> Option<PathBuf> {
    if raw.is_empty() || raw.contains('\0') {
        return None;
    }
    let root_canon = std::fs::canonicalize(root).ok()?;
    let target = if Path::new(raw).is_absolute() {
        PathBuf::from(raw)
    } else {
        root_canon.join(raw)
    };
    let target_canon = std::fs::canonicalize(&target).ok()?;
    if let Ok(container_canon) = std::fs::canonicalize(root_canon.join(".kepler-worktrees")) {
        if target_canon.starts_with(&container_canon) && target_canon != container_canon {
            return Some(target_canon);
        }
    }
    let base = std::fs::canonicalize(swarm_base?).ok()?;
    (target_canon.starts_with(&base)
        && target_canon != base
        && (is_linked_worktree_of(&root_canon, &target_canon)
            || kepler_swarm_engine::is_task_copy_of(&root_canon, &target_canon)))
    .then_some(target_canon)
}

#[derive(Debug, Clone)]
pub(crate) struct WorkspaceWorktreePlan {
    pub branch: String,
    pub target: PathBuf,
}

/// Validates the branch slug and derives the single confined path under `.kepler-worktrees/`.
pub(crate) fn workspace_worktree_plan(
    root: &Path,
    raw_slug: &str,
) -> Result<WorkspaceWorktreePlan, String> {
    let slug = sanitize_branch_slug(raw_slug).ok_or_else(|| {
        "Invalid branch slug (use 2-64 letters, numbers, dashes, or slashes).".to_string()
    })?;
    let container = root.join(".kepler-worktrees");
    let dir_name = slug.replace('/', "--");
    let target = container.join(&dir_name);
    if !target.starts_with(&container) || target == container {
        return Err("Worktree path escaped isolation root.".to_string());
    }
    let branch = if slug.starts_with("kepler/") {
        slug.clone()
    } else {
        format!("kepler/{slug}")
    };
    Ok(WorkspaceWorktreePlan { branch, target })
}

pub(crate) fn validate_optional_base_ref(base_ref: Option<&str>) -> Result<Option<String>, String> {
    let Some(raw) = base_ref.map(str::trim).filter(|value| !value.is_empty()) else {
        return Ok(None);
    };
    if raw.starts_with('-')
        || raw.contains("..")
        || raw.contains("@{")
        || raw.chars().any(|ch| {
            ch.is_control()
                || ch.is_whitespace()
                || matches!(ch, '~' | '^' | ':' | '?' | '*' | '[' | '\\')
        })
        || raw.len() > 200
    {
        return Err("Invalid base reference name.".to_string());
    }
    Ok(Some(raw.to_string()))
}

/// True when the branch is currently checked out in any worktree of the repository.
async fn branch_checked_out(root: &Path, branch: &str) -> Result<bool, String> {
    let listed = git_output(root, &["worktree", "list", "--porcelain"], 3).await?;
    let needle = format!("branch refs/heads/{branch}");
    Ok(listed.lines().any(|line| line.trim() == needle))
}

fn validate_branch_name_safe(branch: &str) -> Result<(), String> {
    if branch.is_empty()
        || branch.len() > 200
        || branch.starts_with('-')
        || branch.starts_with('/')
        || branch.ends_with('/')
        || branch.ends_with('.')
        || branch.contains("..")
        || branch.contains("//")
        || branch.contains("@{")
    {
        return Err("Invalid branch name.".to_string());
    }
    if !branch
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-' | '/'))
    {
        return Err("Invalid branch name.".to_string());
    }
    if branch
        .split('/')
        .any(|segment| segment.is_empty() || segment.starts_with('.') || segment.ends_with(".lock"))
    {
        return Err("Invalid branch name.".to_string());
    }
    Ok(())
}

/// Makes (or, with `reuse`, returns) one isolated copy of the project at an already confined path.
/// The branch lives in the copy only; a failed setup leaves nothing behind.
pub(crate) async fn create_isolated_worktree_at(
    root: &Path,
    branch: &str,
    target: &Path,
    base_ref: Option<&str>,
    reuse: bool,
) -> Result<GitWorktreeEntry, String> {
    validate_branch_name_safe(branch)?;
    let base_ref = validate_optional_base_ref(base_ref)?;
    if target.as_os_str().is_empty() || target.to_string_lossy().contains('\0') {
        return Err("Invalid worktree path.".to_string());
    }
    if target.exists() {
        if reuse {
            let current = git_output(target, &["rev-parse", "--abbrev-ref", "HEAD"], 3)
                .await
                .map_err(|error| truncate_chars(&sanitize_output(&error), 240))?;
            if current.trim() == branch {
                let target_canon =
                    std::fs::canonicalize(target).unwrap_or_else(|_| target.to_path_buf());
                return Ok(GitWorktreeEntry {
                    path: target_canon.display().to_string(),
                    head: "HEAD".to_string(),
                    branch: branch.to_string(),
                    is_main: false,
                    is_kepler_managed: true,
                });
            }
            return Err("Worktree path exists on another branch.".to_string());
        }
        return Err(format!(
            "Worktree already exists at .kepler-worktrees/{}",
            target
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default()
        ));
    }
    if branch_checked_out(root, branch).await? {
        return Err(format!(
            "Branch {branch} is already checked out in another worktree."
        ));
    }
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| truncate_chars(&sanitize_output(&error.to_string()), 240))?;
    }
    kepler_swarm_engine::make_task_copy(
        root,
        root,
        target,
        branch,
        base_ref.as_deref().unwrap_or("HEAD"),
    )
    .await
    .map_err(|error| truncate_chars(&sanitize_output(&error.to_string()), 240))?;
    let target_canon = std::fs::canonicalize(target).unwrap_or_else(|_| target.to_path_buf());
    let entries = list_git_worktrees(root).await;
    Ok(entries
        .into_iter()
        .find(|entry| entry.path == target_canon.display().to_string())
        .unwrap_or(GitWorktreeEntry {
            path: target_canon.display().to_string(),
            head: "HEAD".to_string(),
            branch: branch.to_string(),
            is_main: false,
            is_kepler_managed: true,
        }))
}

/// Makes (or, with `reuse`, returns) one isolated copy of the project under `.kepler-worktrees/`.
pub(crate) async fn create_isolated_worktree_with_spec(
    root: &Path,
    raw_slug: &str,
    base_ref: Option<&str>,
    reuse: bool,
) -> Result<GitWorktreeEntry, String> {
    let plan = workspace_worktree_plan(root, raw_slug)?;
    let _ = container_guard(root, &plan.target)?;
    create_isolated_worktree_at(root, &plan.branch, &plan.target, base_ref, reuse).await
}

fn container_guard(root: &Path, target: &Path) -> Result<PathBuf, String> {
    let container = root.join(".kepler-worktrees");
    if !target.starts_with(&container) || target == container {
        return Err("Worktree path escaped isolation root.".to_string());
    }
    Ok(container)
}

pub(crate) async fn remove_isolated_worktree(root: &Path, raw: &str) -> Result<(), String> {
    let Some(target) = confined_worktree(root, raw) else {
        return Err(
            "Only Kepler-managed worktrees under .kepler-worktrees/ can be removed.".to_string(),
        );
    };
    if kepler_swarm_engine::is_task_copy_of(root, &target) {
        return tokio::fs::remove_dir_all(&target)
            .await
            .map_err(|error| truncate_chars(&sanitize_output(&error.to_string()), 240));
    }
    git_output(
        root,
        &[
            "worktree",
            "remove",
            "--force",
            &target.display().to_string(),
        ],
        8,
    )
    .await
    .map_err(|error| truncate_chars(&sanitize_output(&error), 240))?;
    if target.exists() {
        let _ = tokio::fs::remove_dir_all(&target).await;
    }
    Ok(())
}

#[derive(Debug, Serialize, ToSchema)]
pub struct WorktreeDiff {
    pub ok: bool,
    pub branch: String,
    #[serde(rename = "mainBranch")]
    pub main_branch: String,
    pub status: String,
    pub diff: String,
    #[serde(rename = "commitCount")]
    pub commit_count: i64,
}

async fn isolated_worktree_diff(root: &Path, raw: &str) -> Result<WorktreeDiff, String> {
    let Some(target) = confined_worktree(root, raw) else {
        return Err(
            "Worktree must reside inside .kepler-worktrees/ and exist on disk.".to_string(),
        );
    };
    let fail = |error: String| truncate_chars(&sanitize_output(&error), 240);
    let main_branch = git_output(root, &["rev-parse", "--abbrev-ref", "HEAD"], 3)
        .await
        .map(|text| text.trim().to_string())
        .unwrap_or_default();
    let main_branch = if main_branch.is_empty() {
        "main".to_string()
    } else {
        main_branch
    };
    let branch_raw = git_output(&target, &["rev-parse", "--abbrev-ref", "HEAD"], 3)
        .await
        .map_err(fail)?;
    let branch = {
        let trimmed = branch_raw.trim();
        if trimmed.is_empty() {
            "HEAD".to_string()
        } else {
            trimmed.to_string()
        }
    };
    let status = git_output(&target, &["status", "--short"], 3)
        .await
        .map_err(fail)?;
    let uncommitted = git_output(&target, &["diff", "HEAD"], 4)
        .await
        .map_err(fail)?;
    let mut commit_count: i64 = 0;
    let mut branch_diff = String::new();
    // Counted in the copy itself, against the commit the project is on: neither side has the other's
    // branch, and the project may have moved on since the copy was made.
    let base = git_output(root, &["rev-parse", "HEAD"], 3).await;
    if let Ok(base) = base.as_deref().map(str::trim) {
        kepler_swarm_engine::bring_commit(&target, root, base)
            .await
            .map_err(|error| fail(error.to_string()))?;
        let count = git_output(
            &target,
            &["rev-list", "--count", &format!("{base}..HEAD")],
            3,
        )
        .await
        .map_err(fail)?;
        commit_count = count.trim().parse::<i64>().unwrap_or(0);
        if commit_count > 0 {
            branch_diff = git_output(&target, &["diff", &format!("{base}...HEAD")], 4)
                .await
                .map_err(fail)?;
        }
    }
    let combined = [branch_diff.trim(), uncommitted.trim()]
        .iter()
        .filter(|part| !part.is_empty())
        .cloned()
        .collect::<Vec<_>>()
        .join("\n\n");
    Ok(WorktreeDiff {
        ok: true,
        branch,
        main_branch,
        status: status.trim().to_string(),
        diff: truncate_chars(&combined, 80_000),
        commit_count,
    })
}

#[derive(Debug, Serialize, ToSchema)]
pub struct MergeOutcome {
    pub ok: bool,
    #[serde(rename = "mergedBranch")]
    pub merged_branch: String,
    #[serde(rename = "mainBranch")]
    pub main_branch: String,
    pub output: String,
}

async fn merge_isolated_worktree(
    root: &Path,
    raw: &str,
    commit_message: Option<&str>,
) -> Result<MergeOutcome, String> {
    let Some(target) = confined_worktree(root, raw) else {
        return Err(
            "Only Kepler-managed worktrees under .kepler-worktrees/ can be merged.".to_string(),
        );
    };
    let fail = |error: String| truncate_chars(&sanitize_output(&error), 240);
    let main_status = git_output(root, &["status", "--short"], 3)
        .await
        .map_err(fail)?;
    // The managed container itself is untracked by construction; Node's check trips on it
    // and refuses every merge. Ignore exactly that line, nothing else.
    let main_dirty = main_status
        .lines()
        .any(|line| !line.trim().is_empty() && !line.starts_with("?? .kepler-worktrees"));
    if main_dirty {
        return Err(
            "Main checkout has uncommitted changes. Commit or stash before merging worktree."
                .to_string(),
        );
    }
    let wt_status = git_output(&target, &["status", "--short"], 3)
        .await
        .map_err(fail)?;
    if !wt_status.trim().is_empty() {
        git_output(&target, &["add", "-A"], 5).await.map_err(fail)?;
        let message = commit_message
            .map(|text| text.trim().to_string())
            .filter(|text| !text.is_empty())
            .map(|text| truncate_chars(&text, 120))
            .unwrap_or_else(|| "chore(kepler): checkpoint isolated worktree changes".to_string());
        git_output(
            &target,
            &["-c", "commit.gpgsign=false", "commit", "-m", &message],
            5,
        )
        .await
        .map_err(fail)?;
    }
    let main_branch_raw = git_output(root, &["rev-parse", "--abbrev-ref", "HEAD"], 3)
        .await
        .map_err(fail)?;
    let main_branch = {
        let trimmed = main_branch_raw.trim();
        if trimmed.is_empty() {
            "main".to_string()
        } else {
            trimmed.to_string()
        }
    };
    let branch_raw = git_output(&target, &["rev-parse", "--abbrev-ref", "HEAD"], 3)
        .await
        .map_err(fail)?;
    let branch = branch_raw.trim().to_string();
    if branch.is_empty() || branch == "HEAD" || branch == main_branch {
        return Err(
            "Worktree must be on a named feature branch distinct from main checkout.".to_string(),
        );
    }
    let merge_message = format!("Merge isolated worktree branch {branch}");
    // Fetched by commit, so the project gets the work and no branch.
    let commit = git_output(&target, &["rev-parse", "HEAD"], 3)
        .await
        .map_err(fail)?;
    kepler_swarm_engine::bring_commit(root, &target, commit.trim())
        .await
        .map_err(|error| fail(error.to_string()))?;
    match git_merge_no_ff(root, commit.trim(), &merge_message, 8).await {
        Ok(output) => Ok(MergeOutcome {
            ok: true,
            merged_branch: branch.clone(),
            main_branch: main_branch.clone(),
            output: {
                let trimmed = output.trim().to_string();
                if trimmed.is_empty() {
                    format!("Merged {branch} into {main_branch}")
                } else {
                    trimmed
                }
            },
        }),
        Err(error) => {
            // Hardening deviation from Node: never leave the main checkout mid-merge.
            let _ = git_output(root, &["merge", "--abort"], 3).await;
            Err(fail(error))
        }
    }
}

/// Saves the accepted work of a run on the working branch of the project, with nobody asked: the one
/// chosen for it, else `dev`. A folder on another branch, or with changes of its own, is left as it is. Returns the branch that has the work.
pub(crate) async fn save_on_working_branch(
    root: &Path,
    copy: &Path,
    chosen: Option<&str>,
) -> Result<String, String> {
    let current = git_output(root, &["rev-parse", "--abbrev-ref", "HEAD"], 3)
        .await
        .map_err(|error| truncate_chars(&sanitize_output(&error), 240))?;
    let current = current.trim();
    let working = chosen.unwrap_or(crate::work_branch::DEFAULT);
    if current != working {
        return Err(format!(
            "The project's folder is on {current} and its working branch is {working}. Switch it to {working}, then merge the result."
        ));
    }
    merge_isolated_worktree(root, &copy.to_string_lossy(), None)
        .await
        .map(|outcome| outcome.main_branch)
}

#[derive(Debug, Serialize, ToSchema)]
pub struct WorktreeEntryResponse {
    pub ok: bool,
    pub worktree: GitWorktreeEntry,
}

#[utoipa::path(
    get,
    path = "/api/v1/workspace/worktrees",
    tag = "workspace-worktrees",
    params(("projectId" = Option<String>, Query, description = "Project identifier")),
    responses(
        (status = 200, description = "Worktree listing", body = serde_json::Value),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Host workspace access disabled", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn list_worktrees(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<WorkspaceQuery>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = host_gate("Host workspace access disabled.") {
        return response;
    }
    let project_id = parse_uuid(query.project_id.as_ref());
    if let Some(project_id) = project_id {
        if let Err(response) = project_access(&state, &headers, Some(project_id)).await {
            return response;
        }
    }
    let root = match resolve_root(&state, &context, project_id, None).await {
        Ok(root) => root,
        Err(error) => return error.into_response(),
    };
    let Some(root) = root else {
        return Json(json!({ "attached": false, "worktrees": [] })).into_response();
    };
    let worktrees = list_git_worktrees(&root.path).await;
    Json(json!({
        "attached": true,
        "repoFullName": root.full_name,
        "worktrees": worktrees,
    }))
    .into_response()
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct CreateWorktreePayload {
    pub branch: String,
    #[serde(default, rename = "projectId")]
    pub project_id: Option<String>,
    /// When true, queue a durable creation job and return 202 with the job; default stays sync.
    #[serde(default, alias = "async", alias = "job", alias = "asyncMode")]
    pub background: bool,
    #[serde(default, rename = "baseRef")]
    pub base_ref: Option<String>,
    #[serde(default, alias = "fetchRemote")]
    pub fetch: bool,
    #[serde(default, rename = "taskId")]
    pub task_id: Option<String>,
    #[serde(default, rename = "runId")]
    pub run_id: Option<String>,
}

#[utoipa::path(
    post,
    path = "/api/v1/workspace/worktrees",
    tag = "workspace-worktrees",
    request_body = CreateWorktreePayload,
    responses(
        (status = 201, description = "Worktree created", body = WorktreeEntryResponse),
        (status = 400, description = "Validation error", body = crate::api::auth::NodeErrorBody),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions", body = crate::api::auth::NodeErrorBody),
        (status = 409, description = "No local checkout attached", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn create_worktree(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<CreateWorktreePayload>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = require_writer_node(context.role, "runs:manage") {
        return response;
    }
    if let Err(response) = host_gate("Host workspace edits disabled.") {
        return response;
    }
    let project_id = parse_uuid(payload.project_id.as_ref());
    if let Some(project_id) = project_id {
        if let Err(response) = project_access(&state, &headers, Some(project_id)).await {
            return response;
        }
    }
    let root = match resolve_root(&state, &context, project_id, None).await {
        Ok(root) => root,
        Err(error) => return error.into_response(),
    };
    let Some(root) = root else {
        return node_error(
            StatusCode::CONFLICT,
            "Attach a local git checkout before creating isolated worktrees.",
        );
    };
    let task_id =
        match crate::worktree_jobs::parse_optional_uuid(payload.task_id.as_deref(), "taskId") {
            Ok(value) => value,
            Err(error) => return error.into_response(),
        };
    let run_id = match crate::worktree_jobs::parse_optional_uuid(payload.run_id.as_deref(), "runId")
    {
        Ok(value) => value,
        Err(error) => return error.into_response(),
    };
    let project_id = match root.project_id {
        Some(value) => value,
        None => return ApiError::validation("Project checkout not found").into_response(),
    };
    if let Err(error) = crate::worktree_jobs::validate_task_run(
        &state,
        context.organization.id,
        project_id,
        task_id,
        run_id,
    )
    .await
    {
        return error.into_response();
    }
    if payload.background {
        let input = crate::worktree_jobs::JobStartInput {
            branch: payload.branch.clone(),
            base_ref: payload.base_ref.clone(),
            fetch: payload.fetch,
            task_id,
            run_id,
            kind: "workspace".to_string(),
        };
        return match crate::worktree_jobs::start_worktree_job_inner(&state, &context, &root, input)
            .await
        {
            Ok(job) => (StatusCode::ACCEPTED, Json(job)).into_response(),
            Err(error) => error.into_response(),
        };
    }
    let branch: String = payload.branch.chars().take(80).collect();
    let base_ref = match crate::workspace::validate_optional_base_ref(payload.base_ref.as_deref()) {
        Ok(value) => value,
        Err(error) => return node_error(StatusCode::BAD_REQUEST, error),
    };
    if payload.fetch {
        if let Err(error) = git_output(&root.path, &["fetch", "--no-tags", "origin"], 60).await {
            return node_error(
                StatusCode::BAD_REQUEST,
                truncate_chars(&sanitize_output(&format!("git fetch failed: {error}")), 240),
            );
        }
    }
    match create_isolated_worktree_with_spec(&root.path, &branch, base_ref.as_deref(), false).await
    {
        Ok(worktree) => {
            let _ = crate::worktree_jobs::record_workspace_ready_job(
                &state,
                &context,
                &root,
                &worktree.branch,
                &worktree.path,
                base_ref.as_deref(),
                task_id,
                run_id,
            )
            .await;
            (
                StatusCode::CREATED,
                Json(WorktreeEntryResponse { ok: true, worktree }),
            )
                .into_response()
        }
        Err(error) => node_error(StatusCode::BAD_REQUEST, error),
    }
}

#[derive(Debug, Deserialize, Default)]
pub struct WorktreePathQuery {
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default, rename = "projectId")]
    pub project_id: Option<String>,
}

#[derive(Debug, Deserialize, Default, ToSchema)]
pub struct WorktreePathPayload {
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default, rename = "projectId")]
    pub project_id: Option<String>,
}

#[utoipa::path(
    delete,
    path = "/api/v1/workspace/worktrees",
    tag = "workspace-worktrees",
    params(
        ("path" = Option<String>, Query, description = "Worktree path"),
        ("projectId" = Option<String>, Query, description = "Project identifier")
    ),
    request_body = WorktreePathPayload,
    responses(
        (status = 200, description = "Worktree removed", body = serde_json::Value),
        (status = 400, description = "Validation error", body = crate::api::auth::NodeErrorBody),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn remove_worktree(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<WorktreePathQuery>,
    body: Option<Json<WorktreePathPayload>>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = require_writer_node(context.role, "runs:manage") {
        return response;
    }
    if let Err(response) = host_gate("Host workspace edits disabled.") {
        return response;
    }
    let worktree_path = body
        .as_ref()
        .and_then(|b| b.path.clone())
        .or_else(|| query.path.clone())
        .unwrap_or_default();
    let raw_project = body
        .as_ref()
        .and_then(|b| b.project_id.clone())
        .or_else(|| query.project_id.clone());
    let project_id = parse_uuid(raw_project.as_ref());
    if let Some(project_id) = project_id {
        if let Err(response) = project_access(&state, &headers, Some(project_id)).await {
            return response;
        }
    }
    let root = match resolve_root(&state, &context, project_id, None).await {
        Ok(root) => root,
        Err(error) => return error.into_response(),
    };
    let Some(root) = root.filter(|_| !worktree_path.is_empty()) else {
        return node_error(
            StatusCode::BAD_REQUEST,
            "Valid project checkout and worktree path are required.",
        );
    };
    match remove_isolated_worktree(&root.path, &worktree_path).await {
        Ok(()) => Json(json!({ "ok": true })).into_response(),
        Err(error) => node_error(StatusCode::BAD_REQUEST, error),
    }
}

#[utoipa::path(
    get,
    path = "/api/v1/workspace/worktrees/diff",
    tag = "workspace-worktrees",
    params(
        ("path" = String, Query, description = "Worktree path"),
        ("projectId" = Option<String>, Query, description = "Project identifier")
    ),
    responses(
        (status = 200, description = "Worktree diff", body = WorktreeDiff),
        (status = 400, description = "Validation error", body = crate::api::auth::NodeErrorBody),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Host workspace access disabled", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn worktree_diff(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<WorktreePathQuery>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = host_gate("Host workspace access disabled.") {
        return response;
    }
    let project_id = parse_uuid(query.project_id.as_ref());
    if let Some(project_id) = project_id {
        if let Err(response) = project_access(&state, &headers, Some(project_id)).await {
            return response;
        }
    }
    let worktree_path = query.path.clone().unwrap_or_default();
    let root = match resolve_root(&state, &context, project_id, None).await {
        Ok(root) => root,
        Err(error) => return error.into_response(),
    };
    let Some(root) = root.filter(|_| !worktree_path.is_empty()) else {
        return node_error(
            StatusCode::BAD_REQUEST,
            "Valid project checkout and worktree path are required.",
        );
    };
    match isolated_worktree_diff(&root.path, &worktree_path).await {
        Ok(diff) => Json(diff).into_response(),
        Err(error) => node_error(StatusCode::BAD_REQUEST, error),
    }
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct MergeWorktreePayload {
    pub path: String,
    #[serde(default, rename = "commitMessage")]
    pub commit_message: Option<String>,
    #[serde(default, rename = "projectId")]
    pub project_id: Option<String>,
}

#[utoipa::path(
    post,
    path = "/api/v1/workspace/worktrees/merge",
    tag = "workspace-worktrees",
    request_body = MergeWorktreePayload,
    responses(
        (status = 200, description = "Worktree merged", body = MergeOutcome),
        (status = 400, description = "Validation error", body = crate::api::auth::NodeErrorBody),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions", body = crate::api::auth::NodeErrorBody),
        (status = 409, description = "Merge refused", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn merge_worktree(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<MergeWorktreePayload>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = require_writer_node(context.role, "runs:manage") {
        return response;
    }
    if let Err(response) = host_gate("Host workspace edits disabled.") {
        return response;
    }
    let project_id = parse_uuid(payload.project_id.as_ref());
    if let Some(project_id) = project_id {
        if let Err(response) = project_access(&state, &headers, Some(project_id)).await {
            return response;
        }
    }
    let root = match resolve_root(&state, &context, project_id, None).await {
        Ok(root) => root,
        Err(error) => return error.into_response(),
    };
    let Some(root) = root.filter(|_| !payload.path.is_empty()) else {
        return node_error(
            StatusCode::BAD_REQUEST,
            "Valid project checkout and worktree path are required.",
        );
    };
    match merge_isolated_worktree(&root.path, &payload.path, payload.commit_message.as_deref())
        .await
    {
        Ok(outcome) => Json(outcome).into_response(),
        Err(error) => node_error(StatusCode::CONFLICT, error),
    }
}

pub(crate) fn workspace_root() -> Result<PathBuf, String> {
    if let Ok(value) = std::env::var("KEPLER_HOST_WORKSPACE_ROOT") {
        let trimmed = value.trim();
        if !trimmed.is_empty() {
            return std::fs::canonicalize(trimmed)
                .map_err(|_| format!("Local directory does not exist: {trimmed}"));
        }
    }
    let cwd = std::env::current_dir().map_err(|error| error.to_string())?;
    std::fs::canonicalize(&cwd).map_err(|error| error.to_string())
}

fn resolve_attach_target(raw: Option<&str>) -> Result<PathBuf, String> {
    let root = workspace_root()?;
    let trimmed = raw.unwrap_or_default().trim();
    if trimmed.is_empty() || trimmed == "." {
        crate::repositories::refuse_whole_home(&root)?;
        return Ok(root);
    }
    let joined = if Path::new(trimmed).is_absolute() {
        PathBuf::from(trimmed)
    } else {
        root.join(trimmed)
    };
    let canon = std::fs::canonicalize(&joined)
        .map_err(|_| format!("Local directory does not exist: {}", joined.display()))?;
    if !canon.is_dir() {
        return Err(format!(
            "Local directory does not exist: {}",
            canon.display()
        ));
    }
    if std::env::var_os("KEPLER_HOST_WORKSPACE_ROOT").is_some_and(|v| !v.is_empty())
        && !canon.starts_with(&root)
    {
        return Err("Local path is outside the configured workspace root.".to_string());
    }
    crate::repositories::refuse_whole_home(&canon)?;
    Ok(canon)
}

const REPO_RETURNING: &str = "id, project_id, provider, owner, name, full_name, default_branch, \
    visibility, url, local_path, sync_status, last_synced_at, last_sync_error, \
    rate_limit_remaining, index_status, last_indexed_at, indexed_commit_sha, \
    snapshot, created_at, updated_at";

#[derive(Debug, Deserialize, ToSchema)]
pub struct AttachCurrentPayload {
    #[serde(default, rename = "projectId")]
    pub project_id: Option<String>,
    #[serde(default, rename = "localPath")]
    pub local_path: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct AttachCurrentResponse {
    pub repository: crate::repositories::RepositoryRecord,
    pub attached: bool,
}

#[utoipa::path(
    post,
    path = "/api/v1/workspace/attach-current",
    tag = "workspace-worktrees",
    request_body = AttachCurrentPayload,
    responses(
        (status = 201, description = "Checkout attached", body = AttachCurrentResponse),
        (status = 200, description = "Checkout already attached", body = AttachCurrentResponse),
        (status = 400, description = "Validation error", body = crate::api::auth::NodeErrorBody),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions", body = crate::api::auth::NodeErrorBody),
        (status = 409, description = "Attached to another project", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn attach_current(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<AttachCurrentPayload>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = require_writer_node(context.role, "projects:write") {
        return response;
    }
    if let Err(response) = host_gate("Host workspace attach is available on local Kepler server.") {
        return response;
    }
    let Some(project_id) = parse_uuid(payload.project_id.as_ref()) else {
        return node_error(
            StatusCode::BAD_REQUEST,
            "Create or select a project before attaching a local checkout.",
        );
    };
    if let Err(response) = project_access(&state, &headers, Some(project_id)).await {
        return response;
    }
    let target = match resolve_attach_target(payload.local_path.as_deref()) {
        Ok(target) => target,
        Err(message) => return node_error(StatusCode::BAD_REQUEST, message),
    };
    let target_text = target.display().to_string();
    let default_branch = git_output(&target, &["rev-parse", "--abbrev-ref", "HEAD"], 2)
        .await
        .map(|text| {
            let trimmed = text.trim().to_string();
            if trimmed.is_empty() {
                "main".to_string()
            } else {
                trimmed
            }
        })
        .unwrap_or_else(|_| "main".to_string());

    let folder = target
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .map(|name| {
            name.chars()
                .map(|ch| {
                    if ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-') {
                        ch
                    } else {
                        '-'
                    }
                })
                .collect::<String>()
        })
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "workspace".to_string());
    let full_name = format!("local/{folder}");

    let existing =
        match sqlx::query_as::<_, crate::repositories::RepositoryRow>(CONFLICT_FREE_SELECT)
            .bind(context.organization.id)
            .bind(project_id)
            .bind(&target_text)
            .bind(&full_name)
            .fetch_optional(&state.db)
            .await
        {
            Ok(existing) => existing,
            Err(error) => return ApiError::internal(error).into_response(),
        };
    if let Some(row) = existing {
        let updated = sqlx::query_as::<_, crate::repositories::RepositoryRow>(&format!(
            "UPDATE repositories SET local_path = $3, default_branch = $4, \
             sync_status = 'synced', last_synced_at = now(), updated_at = now() \
             WHERE id = $1 AND organization_id = $2 \
             RETURNING {REPO_RETURNING}"
        ))
        .bind(row.id)
        .bind(context.organization.id)
        .bind(&target_text)
        .bind(&default_branch)
        .fetch_one(&state.db)
        .await;
        return match updated {
            Ok(row) => Json(AttachCurrentResponse {
                repository: crate::repositories::RepositoryRecord::from(row),
                attached: true,
            })
            .into_response(),
            Err(error) => ApiError::internal(error).into_response(),
        };
    }

    let collision: Option<Uuid> = match sqlx::query_scalar(
        "SELECT id FROM repositories WHERE organization_id = $1 AND lower(full_name) = lower($2) \
         AND project_id <> $3",
    )
    .bind(context.organization.id)
    .bind(&full_name)
    .bind(project_id)
    .fetch_optional(&state.db)
    .await
    {
        Ok(collision) => collision,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    if collision.is_some() {
        return node_error(
            StatusCode::CONFLICT,
            "Repository already attached to another project.",
        );
    }

    let now = Utc::now();
    let inserted = sqlx::query_as::<_, crate::repositories::RepositoryRow>(
        r#"
        INSERT INTO repositories
            (organization_id, project_id, provider, owner, name, full_name, default_branch,
             visibility, url, local_path, sync_status, last_synced_at, index_status, snapshot,
             created_at, updated_at)
        VALUES ($1, $2, 'local', 'local', $3, $4, $5, 'private', $6, $7, 'synced', $8, 'not_indexed', NULL, $8, $8)
        RETURNING id, project_id, provider, owner, name, full_name, default_branch, visibility,
                  url, local_path, sync_status, last_synced_at, last_sync_error,
                  rate_limit_remaining, index_status, last_indexed_at, indexed_commit_sha,
                  snapshot, created_at, updated_at
        "#,
    )
    .bind(context.organization.id)
    .bind(project_id)
    .bind(&folder)
    .bind(&full_name)
    .bind(&default_branch)
    .bind(format!("file://{target_text}"))
    .bind(&target_text)
    .bind(now)
    .fetch_one(&state.db)
    .await;
    match inserted {
        Ok(row) => (
            StatusCode::CREATED,
            Json(AttachCurrentResponse {
                repository: crate::repositories::RepositoryRecord::from(row),
                attached: true,
            }),
        )
            .into_response(),
        Err(error) => ApiError::internal(error).into_response(),
    }
}

const CONFLICT_FREE_SELECT: &str = "SELECT id, project_id, provider, owner, name, full_name, \
    default_branch, visibility, url, local_path, sync_status, last_synced_at, last_sync_error, \
    rate_limit_remaining, index_status, last_indexed_at, indexed_commit_sha, snapshot, \
    created_at, updated_at \
    FROM repositories \
    WHERE organization_id = $1 AND project_id = $2 AND (local_path = $3 OR full_name = $4) \
    ORDER BY created_at DESC LIMIT 1";

pub struct CloneChecked {
    pub clone_url: String,
    pub host: String,
    pub owner: String,
    pub repo_name: String,
    pub full_name: String,
}

pub fn validate_git_clone_url(raw: &str) -> Result<CloneChecked, String> {
    let trimmed = raw.trim();
    let valid_part = |part: &str| {
        !part.is_empty()
            && part.len() <= 100
            && part
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
    };
    let shorthand: Option<(String, String)> = {
        let parts: Vec<&str> = trimmed.split('/').collect();
        if parts.len() == 2 && valid_part(parts[0]) && valid_part(parts[1]) {
            Some((parts[0].to_string(), parts[1].to_string()))
        } else {
            None
        }
    };
    let candidate = match &shorthand {
        Some((owner, repo)) => format!("https://github.com/{owner}/{repo}.git"),
        None => trimmed.to_string(),
    };
    let parsed = reqwest::Url::parse(&candidate).map_err(|_| {
        "Enter a valid HTTPS GitHub/GitLab URL or owner/repo shorthand.".to_string()
    })?;
    if parsed.scheme() != "https" {
        return Err("Only HTTPS repository URLs are permitted for cloning.".to_string());
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err("Do not embed credentials directly in the clone URL.".to_string());
    }
    let host = parsed.host_str().unwrap_or_default().to_lowercase();
    if !matches!(host.as_str(), "github.com" | "gitlab.com" | "bitbucket.org") {
        return Err("Cloning is limited to github.com, gitlab.com, and bitbucket.org.".to_string());
    }
    let mut path = parsed.path().trim_matches('/').to_string();
    if let Some(stripped) = path.strip_suffix(".git") {
        path = stripped.to_string();
    } else if let Some(stripped) = path.strip_suffix(".GIT") {
        path = stripped.to_string();
    }
    let segments: Vec<&str> = path.split('/').filter(|seg| !seg.is_empty()).collect();
    if segments.len() != 2 {
        return Err("Repository URL must specify owner/repository.".to_string());
    }
    let owner = segments[0];
    let repo_name = segments[1];
    if !valid_part(owner) || !valid_part(repo_name) {
        return Err("Repository owner or name contains unsupported characters.".to_string());
    }
    if owner == "." || owner == ".." || repo_name == "." || repo_name == ".." {
        return Err("Invalid repository path.".to_string());
    }
    Ok(CloneChecked {
        clone_url: format!("https://{host}/{owner}/{repo_name}.git"),
        host,
        owner: owner.to_string(),
        repo_name: repo_name.to_string(),
        full_name: format!("{owner}/{repo_name}"),
    })
}

pub(crate) fn clones_root() -> Result<PathBuf, String> {
    let base = match std::env::var("KEPLER_CLONES_DIR") {
        Ok(value) if !value.trim().is_empty() => PathBuf::from(value.trim()),
        _ => workspace_root()?.join("data").join("workspaces"),
    };
    std::fs::create_dir_all(&base).map_err(|error| error.to_string())?;
    std::fs::canonicalize(&base).map_err(|error| error.to_string())
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct CloneGithubPayload {
    pub url: String,
    #[serde(default, rename = "projectId")]
    pub project_id: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct CloneGithubResponse {
    pub ok: bool,
    pub repository: crate::repositories::RepositoryRecord,
}

#[utoipa::path(
    post,
    path = "/api/v1/workspace/clone-github",
    tag = "workspace-worktrees",
    request_body = CloneGithubPayload,
    responses(
        (status = 201, description = "Repository cloned and attached", body = CloneGithubResponse),
        (status = 400, description = "Validation error", body = crate::api::auth::NodeErrorBody),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions", body = crate::api::auth::NodeErrorBody),
        (status = 409, description = "Attached to another project", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn clone_github(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<CloneGithubPayload>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = require_writer_node(context.role, "projects:write") {
        return response;
    }
    if let Err(response) = host_gate("Host workspace cloning disabled.") {
        return response;
    }
    let Some(project_id) = parse_uuid(payload.project_id.as_ref()) else {
        return node_error(
            StatusCode::BAD_REQUEST,
            "Create or select a workspace project first.",
        );
    };
    if let Err(response) = project_access(&state, &headers, Some(project_id)).await {
        return response;
    }
    let checked = match validate_git_clone_url(&payload.url) {
        Ok(checked) => checked,
        Err(message) => return node_error(StatusCode::BAD_REQUEST, message),
    };
    let base = match clones_root() {
        Ok(base) => base,
        Err(message) => return node_error(StatusCode::BAD_REQUEST, message),
    };
    let folder: String = format!("{}--{}", checked.owner, checked.repo_name)
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-') {
                ch
            } else {
                '-'
            }
        })
        .collect();
    let target = base.join(&folder);
    if !target.starts_with(&base) || target == base {
        return node_error(
            StatusCode::BAD_REQUEST,
            "Clone destination escaped confined workspace root.",
        );
    }
    let target_text = target.display().to_string();
    if !target.exists() {
        if let Err(error) = git_output(
            &base,
            &[
                "clone",
                "--depth",
                "1",
                "--",
                &checked.clone_url,
                &target_text,
            ],
            45,
        )
        .await
        {
            return node_error(
                StatusCode::BAD_REQUEST,
                truncate_chars(&sanitize_output(&error), 240),
            );
        }
    } else if git_output(&target, &["rev-parse", "--git-dir"], 3)
        .await
        .is_err()
    {
        return node_error(
            StatusCode::BAD_REQUEST,
            "Clone destination already exists and is not a git repository.",
        );
    }
    let default_branch = git_output(&target, &["rev-parse", "--abbrev-ref", "HEAD"], 3)
        .await
        .map(|text| {
            let trimmed = text.trim().to_string();
            if trimmed.is_empty() {
                "main".to_string()
            } else {
                trimmed
            }
        })
        .unwrap_or_else(|_| "main".to_string());

    let existing =
        match sqlx::query_as::<_, crate::repositories::RepositoryRow>(CONFLICT_FREE_SELECT)
            .bind(context.organization.id)
            .bind(project_id)
            .bind(&target_text)
            .bind(&checked.full_name)
            .fetch_optional(&state.db)
            .await
        {
            Ok(existing) => existing,
            Err(error) => return ApiError::internal(error).into_response(),
        };
    if let Some(row) = existing {
        let updated = sqlx::query_as::<_, crate::repositories::RepositoryRow>(&format!(
            "UPDATE repositories SET local_path = $3, default_branch = $4, \
             sync_status = 'synced', last_synced_at = now(), updated_at = now() \
             WHERE id = $1 AND organization_id = $2 \
             RETURNING {REPO_RETURNING}"
        ))
        .bind(row.id)
        .bind(context.organization.id)
        .bind(&target_text)
        .bind(&default_branch)
        .fetch_one(&state.db)
        .await;
        return match updated {
            Ok(row) => (
                StatusCode::CREATED,
                Json(CloneGithubResponse {
                    ok: true,
                    repository: crate::repositories::RepositoryRecord::from(row),
                }),
            )
                .into_response(),
            Err(error) => ApiError::internal(error).into_response(),
        };
    }
    let collision: Option<Uuid> = match sqlx::query_scalar(
        "SELECT id FROM repositories WHERE organization_id = $1 AND lower(full_name) = lower($2) \
         AND project_id <> $3",
    )
    .bind(context.organization.id)
    .bind(&checked.full_name)
    .bind(project_id)
    .fetch_optional(&state.db)
    .await
    {
        Ok(collision) => collision,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    if collision.is_some() {
        return node_error(
            StatusCode::CONFLICT,
            "Repository already attached to another project.",
        );
    }
    let provider = if checked.host == "github.com" {
        "github"
    } else {
        "local"
    };
    let url = format!(
        "https://{}/{}/{}",
        checked.host, checked.owner, checked.repo_name
    );
    let now = Utc::now();
    let inserted = sqlx::query_as::<_, crate::repositories::RepositoryRow>(
        r#"
        INSERT INTO repositories
            (organization_id, project_id, provider, owner, name, full_name, default_branch,
             visibility, url, local_path, sync_status, last_synced_at, index_status, snapshot,
             created_at, updated_at)
        VALUES ($1, $2, $3, $4, $5, $6, $7, 'public', $8, $9, 'synced', $10, 'not_indexed', NULL, $10, $10)
        RETURNING id, project_id, provider, owner, name, full_name, default_branch, visibility,
                  url, local_path, sync_status, last_synced_at, last_sync_error,
                  rate_limit_remaining, index_status, last_indexed_at, indexed_commit_sha,
                  snapshot, created_at, updated_at
        "#,
    )
    .bind(context.organization.id)
    .bind(project_id)
    .bind(provider)
    .bind(&checked.owner)
    .bind(&checked.repo_name)
    .bind(&checked.full_name)
    .bind(&default_branch)
    .bind(&url)
    .bind(&target_text)
    .bind(now)
    .fetch_one(&state.db)
    .await;
    match inserted {
        Ok(row) => (
            StatusCode::CREATED,
            Json(CloneGithubResponse {
                ok: true,
                repository: crate::repositories::RepositoryRecord::from(row),
            }),
        )
            .into_response(),
        Err(error) => ApiError::internal(error).into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn accepted_work_is_saved_on_the_working_branch_and_never_beside_it() {
        let git = |dir: &Path, args: &[&str]| {
            let out = std::process::Command::new("git")
                .arg("-C")
                .arg(dir)
                .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
                .args(args)
                .output()
                .expect("git runs");
            assert!(
                out.status.success(),
                "git {args:?}: {}",
                String::from_utf8_lossy(&out.stderr)
            );
        };
        let repo = std::env::temp_dir().join(format!("kepler-save-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&repo).expect("dir");
        git(&repo, &["init", "-q", "-b", "main"]);
        git(&repo, &["commit", "-q", "--allow-empty", "-m", "init"]);
        let copy = |name: &str| {
            let path = repo.join(".kepler-worktrees").join(name);
            let text = path.display().to_string();
            git(&repo, &["worktree", "add", "-q", "-b", name, &text]);
            std::fs::write(path.join(name), "work").expect("write");
            git(&path, &["add", name]);
            git(&path, &["commit", "-q", "-m", name]);
            path
        };

        // Nothing is written while the folder is on the release branch, with no `dev` and then with one.
        let first = copy("first");
        let refused = save_on_working_branch(&repo, &first, None).await;
        assert!(refused.unwrap_err().contains("is on main"));
        assert!(!repo.join("first").exists());
        git(&repo, &["branch", "dev", "first"]);
        let second = copy("second");
        let refused = save_on_working_branch(&repo, &second, None)
            .await
            .unwrap_err();
        assert!(refused.contains("is on main"), "{refused}");
        assert!(!repo.join("second").exists());

        // Changes of the owner stop it too, and stay as they were.
        git(&repo, &["checkout", "-q", "dev"]);
        std::fs::write(repo.join("first"), "the owner's").expect("write");
        assert!(save_on_working_branch(&repo, &second, None).await.is_err());
        assert_eq!(
            std::fs::read_to_string(repo.join("first")).expect("read"),
            "the owner's"
        );
        git(&repo, &["checkout", "-q", "--", "first"]);
        assert_eq!(
            save_on_working_branch(&repo, &second, None)
                .await
                .as_deref(),
            Ok("dev")
        );
        assert!(repo.join("second").exists());

        // A branch chosen for the project wins over `dev`, on which the folder is.
        let third = copy("third");
        let refused = save_on_working_branch(&repo, &third, Some("harness"))
            .await
            .unwrap_err();
        assert!(
            refused.contains("is on dev and its working branch is harness"),
            "{refused}"
        );
        assert!(!repo.join("third").exists());
        git(&repo, &["checkout", "-q", "-b", "harness"]);
        assert_eq!(
            save_on_working_branch(&repo, &third, Some("harness"))
                .await
                .as_deref(),
            Ok("harness")
        );
        assert!(repo.join("third").exists());
        std::fs::remove_dir_all(&repo).expect("clean up");
    }

    #[tokio::test]
    async fn a_swarm_worktree_of_this_repository_is_accepted_and_nothing_else() {
        let git = |dir: &Path, args: &[&str]| {
            let out = std::process::Command::new("git")
                .arg("-C")
                .arg(dir)
                .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
                .args(args)
                .output()
                .expect("git runs");
            assert!(
                out.status.success(),
                "git {args:?}: {}",
                String::from_utf8_lossy(&out.stderr)
            );
        };
        let tmp = std::env::temp_dir().join(format!("kepler-swarm-confine-{}", Uuid::new_v4()));
        let repo = tmp.join("repo");
        let other = tmp.join("other");
        let base = tmp.join("swarm");
        for dir in [&repo, &other, &base] {
            std::fs::create_dir_all(dir).expect("dir");
        }
        for dir in [&repo, &other] {
            git(dir, &["init", "-q", "-b", "main"]);
            git(dir, &["commit", "-q", "--allow-empty", "-m", "init"]);
        }
        let mine = base.join("run-1/task-a");
        let stranger = base.join("run-1/task-b");
        git(
            &repo,
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                "work/a",
                &mine.display().to_string(),
            ],
        );
        git(
            &other,
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                "work/b",
                &stranger.display().to_string(),
            ],
        );

        let accepted = confined_worktree_in(&repo, &mine.display().to_string(), Some(base.clone()));
        assert_eq!(accepted, std::fs::canonicalize(&mine).ok());
        assert!(
            confined_worktree_in(&repo, &stranger.display().to_string(), Some(base.clone()))
                .is_none(),
            "a worktree of another repository is refused even under the swarm base"
        );
        let copy = base.join("run-1/task-c");
        kepler_swarm_engine::make_task_copy(&repo, &repo, &copy, "work/c", "HEAD")
            .await
            .expect("copy");
        let copy_text = copy.display().to_string();
        assert_eq!(
            confined_worktree_in(&repo, &copy_text, Some(base.clone())),
            std::fs::canonicalize(&copy).ok()
        );
        assert!(
            confined_worktree_in(&other, &copy_text, Some(base.clone())).is_none(),
            "a copy of another project is refused"
        );
        assert_eq!(
            task_copies(
                &std::fs::canonicalize(&repo).expect("repo"),
                &repo.join(".kepler-worktrees"),
                Some(&base)
            ),
            vec![std::fs::canonicalize(&copy).expect("copy")],
            "the list shows this project's copies and no other folder"
        );
        assert!(
            confined_worktree_in(&repo, &repo.display().to_string(), Some(base.clone())).is_none(),
            "the main checkout is not a swarm worktree"
        );
        assert!(
            confined_worktree_in(&repo, &base.display().to_string(), Some(base.clone())).is_none(),
            "the base itself is refused"
        );
        assert!(
            confined_worktree_in(&repo, &mine.display().to_string(), None).is_none(),
            "without a swarm base only .kepler-worktrees/ is allowed"
        );
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn confinement_blocks_escapes_and_sensitive_segments() {
        let root = std::env::temp_dir().join(format!("kepler-ws-confine-{}", std::process::id()));
        std::fs::create_dir_all(root.join("src")).expect("temp root");
        let canon = std::fs::canonicalize(&root).expect("canonical root");
        assert_eq!(
            confine(&root, "src/main.rs", true),
            Some(canon.join("src/main.rs"))
        );
        assert_eq!(confine(&root, "../escape.rs", true), None);
        assert_eq!(confine(&root, "/etc/passwd", true), None);
        assert_eq!(confine(&root, ".git/config", true), None);
        assert_eq!(confine(&root, ".env", true), None);
        assert_eq!(confine(&root, "config/.env.local", true), None);
        assert!(confine(&root, ".git/config", false).is_some());
        let written = confine(&root, "src/new.rs", true).expect("write target confined");
        std::fs::create_dir_all(written.parent().expect("parent")).expect("parent dir");
        std::fs::write(&written, "pub fn added() {}\n").expect("write file");
        let read_back = confine(&root, "src/new.rs", true).expect("read target confined");
        assert!(read_back.is_file(), "written file must be found by confine");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn definition_matching_covers_the_node_languages() {
        assert_eq!(
            match_definition("export function greet() {}", "greet"),
            Some("function")
        );
        assert_eq!(
            match_definition("pub async fn run() {}", "run"),
            Some("function")
        );
        assert_eq!(
            match_definition("def helper():", "helper"),
            Some("function")
        );
        assert_eq!(match_definition("class Widget {}", "Widget"), Some("class"));
        assert_eq!(
            match_definition("export interface Shape {}", "Shape"),
            Some("interface")
        );
        assert_eq!(
            match_definition("export type Alias = string;", "Alias"),
            Some("type")
        );
        assert_eq!(match_definition("const total = 1;", "total"), Some("const"));
        assert_eq!(
            match_definition("pub struct Point;", "Point"),
            Some("symbol")
        );
        assert_eq!(match_definition("function other() {}", "greet"), None);
        assert_eq!(match_definition("function greetings() {}", "greet"), None);
    }

    #[test]
    fn symbol_extraction_walks_word_chars() {
        let content = "const alpha = beta + gamma;\nsecond line here";
        assert_eq!(extract_symbol_at(content, 0, 14), "beta");
        assert_eq!(extract_symbol_at(content, 1, 8), "line");
        assert_eq!(extract_symbol_at(content, 9, 0), "");
    }

    async fn open(registry: &WebPtyRegistry, user: Uuid, script: &str) -> Uuid {
        let info = registry
            .create(user, Uuid::nil(), None, &std::env::temp_dir(), 80.0, 24.0)
            .await
            .unwrap_or_else(|_| panic!("the terminal opens"));
        assert!(
            registry
                .write_input(info.id, user, Uuid::nil(), &format!("{script}\n"))
                .await
        );
        info.id
    }

    /// Waits until `count` terminals have a program in them.
    async fn wait_running(registry: &WebPtyRegistry, user: Uuid, count: usize) {
        for _ in 0..100 {
            let list = registry.list(user, Uuid::nil()).await;
            if list.iter().filter(|info| info.running).count() == count {
                return;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("the programs did not start");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_full_set_of_terminals_refuses_a_new_one_and_ends_none() {
        let registry = WebPtyRegistry::new(TerminalManager::new());
        let user = Uuid::new_v4();
        let mut ids = Vec::new();
        for _ in 0..PTY_MAX_PER_USER {
            ids.push(open(&registry, user, "sleep 60").await);
        }
        wait_running(&registry, user, PTY_MAX_PER_USER).await;

        let refused = registry
            .create(user, Uuid::nil(), None, &std::env::temp_dir(), 80.0, 24.0)
            .await;
        assert!(matches!(refused, Err(PtyCreateError::Capacity)));
        wait_running(&registry, user, PTY_MAX_PER_USER).await;

        // Ending one, by hand, makes room.
        assert!(registry.close(ids[0], user, Uuid::nil()).await);
        ids[0] = open(&registry, user, "true").await;
        for id in ids {
            registry.close(id, user, Uuid::nil()).await;
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn the_screen_of_a_terminal_is_read_by_its_owner_only() {
        let registry = WebPtyRegistry::new(TerminalManager::new());
        let (user, organization) = (Uuid::new_v4(), Uuid::nil());
        let id = open(&registry, user, "echo $((40+2)); sleep 30").await;
        let resized = registry.resize(id, user, organization, 90.0, 30.0).await;
        let mut seen = None;
        for _ in 0..100 {
            seen = registry.screen(id, user, organization).await;
            if seen.as_ref().is_some_and(|seen| seen.output.contains("42")) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        let other = registry.screen(id, Uuid::new_v4(), organization).await;
        // It is closed before anything is checked: the test would wait for ever for an open terminal.
        assert!(registry.close(id, user, organization).await);
        let seen = seen.expect("screen");
        assert!(resized);
        assert!(seen.output.contains("42"), "{:?}", seen.output);
        assert_eq!((seen.cols, seen.rows), (90, 30));
        assert!(other.is_none());
        assert!(registry.screen(id, user, organization).await.is_none());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn silence_ends_an_empty_shell_and_never_a_program() {
        let registry = WebPtyRegistry::new(TerminalManager::new());
        let user = Uuid::new_v4();
        let working = open(&registry, user, "sleep 60").await;
        let empty = open(&registry, user, "true").await;
        wait_running(&registry, user, 1).await;
        tokio::time::sleep(Duration::from_millis(300)).await;

        registry.reap_idle(Duration::ZERO).await;
        let left: Vec<Uuid> = registry
            .list(user, Uuid::nil())
            .await
            .iter()
            .map(|info| info.id)
            .collect();
        assert_eq!(left, vec![working]);
        assert!(!left.contains(&empty));
        registry.close(working, user, Uuid::nil()).await;
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn an_agent_in_a_terminal_counts_and_a_command_does_not() {
        let registry = WebPtyRegistry::new(TerminalManager::new());
        let user = Uuid::new_v4();
        let script = std::env::temp_dir().join(format!("kepler-pty-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&script).expect("folder");
        let script = script.join("claude");
        std::fs::write(&script, "while :; do echo .; sleep 0.2; done").expect("script");
        let agent = open(&registry, user, &format!("sh {}", script.display())).await;
        let command = open(&registry, user, "while :; do echo .; sleep 0.2; done").await;
        wait_running(&registry, user, 2).await;

        let seen = registry.agents(Duration::from_secs(5)).await;
        let seen: Vec<_> = seen
            .iter()
            .map(|agent| (agent.label.as_str(), agent.reference.clone()))
            .collect();
        assert_eq!(seen, [("claude", Some(agent.to_string()))]);
        // One that says nothing waits for its owner.
        assert!(registry.agents(Duration::ZERO).await.is_empty());
        for id in [agent, command] {
            registry.close(id, user, Uuid::nil()).await;
        }
    }
}
