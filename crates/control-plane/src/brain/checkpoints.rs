//! Time-travel checkpoints (R5.3): before an edit lands in the workspace, the file's
//! previous state is snapshotted so the thread can rewind it later. Semantics mirror
//! the Node engine (`applyDiffWithCheckpoint` / `restoreCheckpointToDisk`), with one
//! hardening: restore validates every confined path before writing any of them.

use std::path::{Path, PathBuf};

use axum::http::StatusCode;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::workspace;

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct CheckpointFileRecord {
    #[serde(rename = "filePath")]
    pub file_path: String,
    pub existed: bool,
    pub content: String,
    // What the edit left in the file, so an undo can tell whether anyone wrote to it since.
    // Copies taken before 0.8.0 do not have it.
    #[serde(
        rename = "afterSha256",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub after_sha256: Option<String>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct CheckpointRecord {
    pub id: String,
    #[serde(rename = "sessionId")]
    pub session_id: String,
    #[serde(rename = "turnId", skip_serializing_if = "Option::is_none")]
    pub turn_id: Option<String>,
    #[serde(rename = "projectId", skip_serializing_if = "Option::is_none")]
    pub project_id: Option<Uuid>,
    pub label: String,
    pub files: Vec<CheckpointFileRecord>,
    #[serde(rename = "createdAt")]
    pub created_at: DateTime<Utc>,
}

#[derive(sqlx::FromRow)]
struct CheckpointRow {
    id: String,
    session_id: String,
    turn_id: Option<String>,
    project_id: Option<Uuid>,
    label: String,
    files: Value,
    created_at: DateTime<Utc>,
}

impl From<CheckpointRow> for CheckpointRecord {
    fn from(row: CheckpointRow) -> Self {
        CheckpointRecord {
            id: row.id,
            session_id: row.session_id,
            turn_id: row.turn_id,
            project_id: row.project_id,
            label: row.label,
            files: serde_json::from_value(row.files).unwrap_or_default(),
            created_at: row.created_at,
        }
    }
}

const CHECKPOINT_COLUMNS: &str = "id, session_id, turn_id, project_id, label, files, created_at";

pub type EngineResult<T> = Result<T, (StatusCode, String)>;

fn new_checkpoint_id() -> String {
    format!(
        "cp-{}",
        Uuid::new_v4()
            .simple()
            .to_string()
            .chars()
            .take(20)
            .collect::<String>()
    )
}

/// The next file content for a hunk, Node parity: `before` replaces its first
/// occurrence; an empty `before` appends to an existing file or creates a new one.
pub(crate) fn next_content(
    file_path: &str,
    previous: Option<&str>,
    before: &str,
    after: &str,
) -> EngineResult<String> {
    if !before.is_empty() {
        let Some(existing) = previous else {
            return Err((
                StatusCode::NOT_FOUND,
                format!("File \"{file_path}\" not found inside attached repository."),
            ));
        };
        if !existing.contains(before) {
            return Err((
                StatusCode::CONFLICT,
                "Target hunk no longer matches file content on disk.".to_string(),
            ));
        }
        return Ok(existing.replacen(before, after, 1));
    }
    match previous {
        Some(existing) => {
            if existing.ends_with('\n') || existing.is_empty() {
                Ok(format!("{existing}{after}"))
            } else {
                Ok(format!("{existing}\n{after}"))
            }
        }
        None => Ok(after.to_string()),
    }
}

/// Reads a confined file's current state: (existed, content).
async fn read_snapshot(target: &Path) -> (bool, String) {
    match tokio::fs::read(target).await {
        Ok(bytes) => (true, String::from_utf8_lossy(&bytes).into_owned()),
        Err(_) => (false, String::new()),
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

/// Whether the file still holds what the edit left in it. Unknown counts as no.
async fn is_as_left(target: &Path, file: &CheckpointFileRecord) -> bool {
    let (Some(left), Ok(now)) = (&file.after_sha256, tokio::fs::read(target).await) else {
        return false;
    };
    *left == sha256_hex(&now)
}

/// Saves one checkpoint row holding the file's state *before* the coming write.
/// Returns the checkpoint id. Failing closed here means the caller must not write.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn snapshot_before_write(
    pool: &PgPool,
    organization_id: Uuid,
    session_id: &str,
    turn_id: Option<&str>,
    project_id: Option<Uuid>,
    repository_id: Option<Uuid>,
    created_by: Option<Uuid>,
    rel_path: &str,
    target: &Path,
    next: &[u8],
) -> anyhow::Result<String> {
    let (existed, content) = read_snapshot(target).await;
    let id = new_checkpoint_id();
    let files = serde_json::json!([{
        "filePath": rel_path,
        "existed": existed,
        "content": content,
        "afterSha256": sha256_hex(next),
    }]);
    sqlx::query(
        "INSERT INTO brain_checkpoints \
            (id, organization_id, session_id, turn_id, project_id, repository_id, label, files, created_by) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9) \
         ON CONFLICT (id) DO UPDATE SET label = EXCLUDED.label, files = EXCLUDED.files",
    )
    .bind(&id)
    .bind(organization_id)
    .bind(session_id)
    .bind(turn_id)
    .bind(project_id)
    .bind(repository_id)
    .bind(format!("Before edit: {rel_path}"))
    .bind(files)
    .bind(created_by)
    .execute(pool)
    .await?;
    Ok(id)
}

pub(crate) async fn list_checkpoints(
    pool: &PgPool,
    organization_id: Uuid,
    session_id: &str,
) -> anyhow::Result<Vec<CheckpointRecord>> {
    let rows = sqlx::query_as::<_, CheckpointRow>(&format!(
        "SELECT {CHECKPOINT_COLUMNS} FROM brain_checkpoints \
         WHERE organization_id = $1 AND session_id = $2 \
         ORDER BY created_at DESC LIMIT 50"
    ))
    .bind(organization_id)
    .bind(session_id)
    .fetch_all(pool)
    .await?;
    Ok(rows.into_iter().map(CheckpointRecord::from).collect())
}

pub(crate) async fn get_checkpoint(
    pool: &PgPool,
    organization_id: Uuid,
    checkpoint_id: &str,
) -> anyhow::Result<Option<CheckpointRecord>> {
    let row = sqlx::query_as::<_, CheckpointRow>(&format!(
        "SELECT {CHECKPOINT_COLUMNS} FROM brain_checkpoints \
         WHERE organization_id = $1 AND id = $2"
    ))
    .bind(organization_id)
    .bind(checkpoint_id)
    .fetch_optional(pool)
    .await?;
    Ok(row.map(CheckpointRecord::from))
}

/// Applies one diff hunk inside `root`, checkpointing the previous content first.
/// Returns the checkpoint id.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn apply_diff_with_checkpoint(
    pool: &PgPool,
    organization_id: Uuid,
    root: &Path,
    file_path: &str,
    before: &str,
    after: &str,
    session_id: Option<&str>,
    turn_id: Option<&str>,
    project_id: Option<Uuid>,
    repository_id: Option<Uuid>,
    created_by: Option<Uuid>,
) -> EngineResult<String> {
    let Some(target) = workspace::confine(root, file_path, true) else {
        return Err((
            StatusCode::BAD_REQUEST,
            "Target path is restricted or escaped attached repository boundary.".to_string(),
        ));
    };
    let (existed, previous) = read_snapshot(&target).await;
    let previous_ref = existed.then_some(previous.as_str());
    let next = next_content(file_path, previous_ref, before, after)?;
    if next.len() > 512 * 1024 {
        return Err((
            StatusCode::PAYLOAD_TOO_LARGE,
            "Patched file exceeds maximum safe edit size (512 KB).".to_string(),
        ));
    }
    let checkpoint_id = snapshot_before_write(
        pool,
        organization_id,
        session_id
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("workspace"),
        turn_id,
        project_id,
        repository_id,
        created_by,
        file_path,
        &target,
        next.as_bytes(),
    )
    .await
    .map_err(|error| {
        tracing::error!(%error, "failed to save checkpoint");
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            "Could not save checkpoint.".to_string(),
        )
    })?;
    if let Some(parent) = target.parent() {
        tokio::fs::create_dir_all(parent).await.map_err(|_| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                "Could not save file.".to_string(),
            )
        })?;
    }
    tokio::fs::write(&target, next.as_bytes())
        .await
        .map_err(|_| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                "Could not save file.".to_string(),
            )
        })?;
    Ok(checkpoint_id)
}

pub struct RestoreOutcome {
    pub restored_files: Vec<String>,
    pub truncated_turns: i64,
    pub checkpoint: CheckpointRecord,
}

/// Restores every snapshot of one checkpoint onto disk, then optionally truncates
/// the thread after the checkpoint's turn. All paths are confined before the
/// first write (hardening over the Node engine's partial-restore order).
pub(crate) async fn restore_checkpoint(
    pool: &PgPool,
    organization_id: Uuid,
    root: &Path,
    checkpoint_id: &str,
    truncate_thread: bool,
    only_if_unchanged: bool,
) -> EngineResult<RestoreOutcome> {
    let Some(checkpoint) = get_checkpoint(pool, organization_id, checkpoint_id)
        .await
        .map_err(|error| {
            tracing::error!(%error, "failed to load checkpoint");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                "Could not load checkpoint.".to_string(),
            )
        })?
    else {
        return Err((StatusCode::NOT_FOUND, "Checkpoint not found.".to_string()));
    };
    let mut targets: Vec<(PathBuf, &CheckpointFileRecord)> =
        Vec::with_capacity(checkpoint.files.len());
    for file in &checkpoint.files {
        let Some(target) = workspace::confine(root, &file.file_path, true) else {
            return Err((
                StatusCode::BAD_REQUEST,
                format!("Refused to restore restricted path: {}", file.file_path),
            ));
        };
        targets.push((target, file));
    }
    if only_if_unchanged {
        for (target, file) in &targets {
            if !is_as_left(target, file).await {
                return Err((
                    StatusCode::PRECONDITION_FAILED,
                    format!("{} changed after this edit.", file.file_path),
                ));
            }
        }
    }
    let mut restored_files: Vec<String> = Vec::new();
    for (target, file) in &targets {
        let write_result: Result<(), std::io::Error> = if file.existed {
            let mkdir_result = match target.parent() {
                Some(parent) => tokio::fs::create_dir_all(parent).await,
                None => Ok(()),
            };
            match mkdir_result {
                Ok(()) => tokio::fs::write(target, file.content.as_bytes()).await,
                Err(error) => Err(error),
            }
        } else if target.exists() {
            tokio::fs::remove_file(target).await
        } else {
            Ok(())
        };
        write_result.map_err(|_| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("Could not restore {}.", file.file_path),
            )
        })?;
        restored_files.push(file.file_path.clone());
    }

    let mut truncated_turns: i64 = 0;
    if truncate_thread {
        if let Some(turn_id) = checkpoint.turn_id.as_deref() {
            if let Ok(turn_uuid) = turn_id.parse::<Uuid>() {
                let target_at: Option<DateTime<Utc>> = sqlx::query_scalar(
                    "SELECT created_at FROM orchestrator_turns \
                     WHERE organization_id = $1 AND conversation_id = $2 AND id = $3",
                )
                .bind(organization_id)
                .bind(&checkpoint.session_id)
                .bind(turn_uuid)
                .fetch_optional(pool)
                .await
                .unwrap_or(None);
                if let Some(at) = target_at {
                    match sqlx::query(
                        "DELETE FROM orchestrator_turns \
                         WHERE organization_id = $1 AND conversation_id = $2 AND created_at > $3",
                    )
                    .bind(organization_id)
                    .bind(&checkpoint.session_id)
                    .bind(at)
                    .execute(pool)
                    .await
                    {
                        Ok(result) => truncated_turns = result.rows_affected() as i64,
                        Err(error) => {
                            tracing::warn!(%error, "failed to truncate thread");
                        }
                    }
                }
            }
        }
    }

    Ok(RestoreOutcome {
        restored_files,
        truncated_turns,
        checkpoint,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn next_content_replaces_first_occurrence_only() {
        let next = next_content("a.txt", Some("one two one"), "one", "1").expect("replace");
        assert_eq!(next, "1 two one");
    }

    #[test]
    fn next_content_appends_with_newline_when_missing() {
        assert_eq!(
            next_content("a.txt", Some("line"), "", "more").expect("append"),
            "line\nmore"
        );
        assert_eq!(
            next_content("a.txt", Some("line\n"), "", "more").expect("append"),
            "line\nmore"
        );
    }

    #[test]
    fn next_content_creates_when_absent_and_refuses_missing_before() {
        assert_eq!(
            next_content("a.txt", None, "", "fresh").expect("create"),
            "fresh"
        );
        let missing = next_content("a.txt", None, "x", "y").expect_err("missing");
        assert_eq!(missing.0, StatusCode::NOT_FOUND);
        let conflict = next_content("a.txt", Some("abc"), "zzz", "y").expect_err("conflict");
        assert_eq!(conflict.0, StatusCode::CONFLICT);
    }
}
