//! Takes the saved work of a run back from the working branch.
//!
//! The work is undone by a new commit, so nothing that others did after it is lost and no history is
//! rewritten. When a later change stands on it, nothing happens and the person is told.

use std::path::Path;

use axum::{
    extract::{Path as AxumPath, State},
    http::HeaderMap,
    response::{IntoResponse, Response},
    Json,
};
use serde_json::{json, Value};
use uuid::Uuid;

use super::dispatch::repository_root;
use crate::{
    error::ApiError,
    state::AppState,
    workspace::{self, git_as_someone, git_output},
};

#[utoipa::path(
    post,
    path = "/api/v1/runs/{run_id}/take-back",
    tag = "orchestrator",
    params(("run_id" = Uuid, Path, description = "Run identifier")),
    responses(
        (status = 200, description = "The work is off the working branch: `safe` says if that was pushed", body = Value),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Forbidden", body = ApiError),
        (status = 409, description = "Nothing to take back, or later work stands on it", body = ApiError),
        (status = 422, description = "Run not found", body = ApiError)
    )
)]
pub async fn take_back(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(run_id): AxumPath<Uuid>,
) -> Response {
    let context = match workspace::auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = workspace::require_writer_node(context.role, "runs:manage") {
        return response;
    }
    if let Err(error) = crate::api::guards::ensure_run_access(&state, &headers, run_id).await {
        return error.into_response();
    }
    match undo(&state, context.organization.id, run_id).await {
        Ok(event) => Json(event).into_response(),
        Err(error) => error.into_response(),
    }
}

async fn undo(state: &AppState, organization: Uuid, run: Uuid) -> Result<Value, ApiError> {
    let project: Option<Uuid> = sqlx::query_scalar(
        "SELECT r.project_id FROM runs r JOIN projects p ON p.id = r.project_id \
         WHERE r.id = $1 AND p.organization_id = $2",
    )
    .bind(run)
    .bind(organization)
    .fetch_optional(&state.db)
    .await
    .map_err(ApiError::internal)?;
    let project = project.ok_or_else(|| ApiError::validation("Run not found"))?;
    let root = repository_root(state, organization, project).await?;
    // The same turn as the saving of work: both write on the folder of the project.
    let _saving = super::dispatch::SAVING.lock().await;
    let last: Option<(String, Value)> = sqlx::query_as(
        "SELECT kind, payload FROM events WHERE run_id = $1 AND kind IN ('work_saved', 'work_taken_back') \
         ORDER BY id DESC LIMIT 1",
    )
    .bind(run)
    .fetch_optional(&state.db)
    .await
    .map_err(ApiError::internal)?;
    let field = |payload: &Value, key: &str| payload[key].as_str().map(str::to_string);
    let saved = last
        .filter(|(kind, _)| kind == "work_saved")
        .and_then(|(_, payload)| Some((field(&payload, "commit")?, field(&payload, "branch")?)));
    let (commit, branch) = saved.ok_or_else(|| {
        ApiError::conflict("This run has no saved work to take back, or it was taken back already.")
    })?;
    revert(Path::new(&root), &branch, &commit)
        .await
        .map_err(ApiError::conflict)?;
    let working = crate::work_branch::chosen(&state.db, project).await;
    let working = working.map_err(ApiError::conflict)?;
    let working = working.as_deref().unwrap_or(crate::work_branch::DEFAULT);
    let reason = super::safekeeping::push(Path::new(&root), &branch, working)
        .await
        .err();
    let event =
        json!({ "branch": branch, "commit": commit, "safe": reason.is_none(), "reason": reason });
    state
        .swarm
        .append_event(
            run,
            "orchestrator".to_string(),
            "work_taken_back".to_string(),
            event.clone(),
        )
        .await
        .map_err(ApiError::internal)?;
    Ok(event)
}

/// Undoes the merge `commit` on `branch` with a new commit, or changes nothing.
async fn revert(root: &Path, branch: &str, commit: &str) -> Result<(), String> {
    let read = |args: Vec<&'static str>| async move { git_output(root, &args, 10).await };
    let current = read(vec!["rev-parse", "--abbrev-ref", "HEAD"]).await?;
    if current.trim() != branch {
        return Err(format!(
            "The project's folder is on {}, and the work is on {branch}. Switch it first.",
            current.trim()
        ));
    }
    let own = read(vec!["status", "--porcelain", "--untracked-files=no"]).await?;
    if !own.trim().is_empty() {
        return Err("The project's folder has changes that are not saved. Save them first.".into());
    }
    if git_output(root, &["merge-base", "--is-ancestor", commit, "HEAD"], 10)
        .await
        .is_err()
    {
        return Err(format!("The work is not on {branch} any more."));
    }
    let undo = ["revert", "--no-edit", "-m", "1", commit];
    if git_as_someone(root, &undo, 60).await.is_err() {
        let _ = git_output(root, &["revert", "--abort"], 10).await;
        return Err("Later work changed the same lines, so this cannot be taken back by itself. Nothing was changed.".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn git(root: &Path, args: &[&str]) -> String {
        let done = std::process::Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
            .args(args)
            .current_dir(root)
            .output()
            .expect("git");
        assert!(done.status.success(), "{args:?}");
        String::from_utf8_lossy(&done.stdout).trim().to_string()
    }

    fn write(root: &Path, file: &str, text: &str) {
        std::fs::write(root.join(file), text).expect("write");
        git(root, &["add", file]);
        git(root, &["commit", "-q", "-m", file]);
    }

    /// Saves a change of `file` the way the work of a run is saved, and gives back the merge.
    fn save(root: &Path, file: &str, text: &str) -> String {
        git(root, &["checkout", "-q", "-b", "work"]);
        write(root, file, text);
        git(root, &["checkout", "-q", "dev"]);
        git(root, &["merge", "-q", "--no-ff", "work", "-m", "work"]);
        git(root, &["branch", "-q", "-D", "work"]);
        git(root, &["rev-parse", "HEAD"])
    }

    #[tokio::test]
    async fn work_is_taken_back_alone_and_never_with_what_came_after() {
        let root = std::env::temp_dir().join(format!("kepler-back-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&root).expect("dir");
        git(&root, &["init", "-q", "-b", "dev"]);
        write(&root, "a.txt", "before\n");
        let first = save(&root, "a.txt", "the run\n");
        write(&root, "later.txt", "by somebody else\n");

        std::fs::write(root.join("later.txt"), "not saved\n").expect("write");
        assert!(revert(&root, "dev", &first).await.is_err(), "own changes");
        git(&root, &["checkout", "-q", "later.txt"]);
        assert!(revert(&root, "main", &first).await.is_err(), "other branch");

        revert(&root, "dev", &first).await.expect("taken back");
        let text = |file: &str| std::fs::read_to_string(root.join(file)).expect("read");
        assert_eq!(text("a.txt"), "before\n");
        assert_eq!(text("later.txt"), "by somebody else\n");

        // A later change of the same line: nothing moves.
        let second = save(&root, "a.txt", "second run\n");
        write(&root, "a.txt", "a person on top\n");
        let head = git(&root, &["rev-parse", "HEAD"]);
        let refused = revert(&root, "dev", &second).await.unwrap_err();
        assert!(refused.contains("Later work"), "{refused}");
        assert_eq!(git(&root, &["rev-parse", "HEAD"]), head);
        assert_eq!(git(&root, &["status", "--porcelain"]), "");
        std::fs::remove_dir_all(&root).expect("clean up");
    }
}
