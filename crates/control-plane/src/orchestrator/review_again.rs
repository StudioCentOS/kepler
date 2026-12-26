//! Asks for the review of finished work once more, without doing the work again.
//!
//! Only for a review that gave no verdict: a reviewer that said no is not asked until it says yes. The
//! review reads exactly what the worker delivered, and the work is saved only when it says OK.

use std::path::Path;

use axum::{
    extract::{Path as AxumPath, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde_json::{json, Value};
use uuid::Uuid;

use super::cut_off;
use super::dispatch::{
    announce, compiles, finish_run, gather, repository_root, resolve_reviewer, run_review,
    save_work, say_kept, worker_chain, worktree_root, Delivery, MAX_REVIEWERS,
};
use super::orders::changes_rust;
use crate::error::ApiError;
use crate::state::AppState;
use crate::workspace;

const CHANGED: &str =
    "The work changed after it was delivered, so this review would read something else. \
    Start the order again.";

struct Asked {
    organization: Uuid,
    project: Uuid,
    run: Uuid,
    task: Uuid,
    delivery: Delivery,
}

/// The delivery of a review that may be asked again, or why it may not.
fn delivery_of(review: Option<Value>) -> Result<Delivery, &'static str> {
    let review = review.ok_or("This order was never reviewed.")?;
    if review["again"] == true {
        return Err("This work was reviewed a second time already. Start the order again.");
    }
    if review["answered"] != false {
        return Err("The reviewer gave its verdict. Correct the work instead of asking again.");
    }
    serde_json::from_value(review["delivery"].clone())
        .map_err(|_| "What the worker delivered was not recorded. Start the order again.")
}

/// The copy still holds what the worker delivered: the same commit, and nothing beside it.
async fn unchanged(delivery: &Delivery) -> bool {
    let git = |args: Vec<String>| async move {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        workspace::git_output(&delivery.folder, &args, 10).await
    };
    let branch = git(vec![
        "rev-parse".into(),
        format!("refs/heads/{}", delivery.branch),
    ])
    .await;
    let head = git(vec!["rev-parse".into(), "HEAD".into()]).await;
    let beside = git(vec!["status".into(), "--porcelain".into()]).await;
    [branch, head]
        .into_iter()
        .all(|found| found.is_ok_and(|found| found.trim() == delivery.commit))
        && beside.is_ok_and(|beside| beside.trim().is_empty())
}

#[utoipa::path(
    post,
    path = "/api/v1/tasks/{task_id}/review-again",
    tag = "orchestrator",
    params(("task_id" = Uuid, Path, description = "Task identifier")),
    responses(
        (status = 202, description = "The review started; its verdict arrives on the run"),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Forbidden", body = ApiError),
        (status = 409, description = "The review gave a verdict, was asked twice, or the work changed", body = ApiError),
        (status = 422, description = "Task not found", body = ApiError)
    )
)]
pub async fn review_again(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(task_id): AxumPath<Uuid>,
) -> Response {
    let context = match workspace::auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = workspace::require_writer_node(context.role, "runs:manage") {
        return response;
    }
    match start(&state, context.organization.id, task_id).await {
        Ok(()) => (StatusCode::ACCEPTED, Json(json!({ "ok": true }))).into_response(),
        Err(error) => error.into_response(),
    }
}

async fn start(state: &AppState, organization: Uuid, task: Uuid) -> Result<(), ApiError> {
    let found: Option<(Uuid, Uuid, String)> = sqlx::query_as(
        "SELECT r.project_id, r.id, r.status FROM tasks t JOIN runs r ON r.id = t.run_id \
         JOIN projects p ON p.id = r.project_id WHERE t.id = $1 AND p.organization_id = $2",
    )
    .bind(task)
    .bind(organization)
    .fetch_optional(&state.db)
    .await
    .map_err(ApiError::internal)?;
    let (project, run, status) = found.ok_or_else(|| ApiError::validation("Task not found"))?;
    if status != "failed" {
        return Err(ApiError::conflict("The run has not failed."));
    }
    let review: Option<Value> = sqlx::query_scalar(
        "SELECT payload FROM events WHERE run_id = $1 AND kind = 'review' \
         AND payload->>'task_id' = $2 ORDER BY id DESC LIMIT 1",
    )
    .bind(run)
    .bind(task.to_string())
    .fetch_optional(&state.db)
    .await
    .map_err(ApiError::internal)?;
    let delivery = delivery_of(review).map_err(ApiError::conflict)?;
    if !unchanged(&delivery).await {
        return Err(ApiError::conflict(CHANGED));
    }
    let root = repository_root(state, organization, project).await?;
    // Two clicks start one review.
    let claimed = sqlx::query(
        "UPDATE tasks SET status = 'running', updated_at = now() WHERE id = $1 AND status = 'failed'",
    )
    .bind(task)
    .execute(&state.db)
    .await
    .map_err(ApiError::internal)?;
    if claimed.rows_affected() == 0 {
        return Err(ApiError::conflict("This order is at work already."));
    }
    let carried = cut_off::carry(run);
    state
        .swarm
        .update_run(run, "executing".into(), 0)
        .await
        .map_err(ApiError::internal)?;
    announce(state, run).await;
    let asked = Asked {
        organization,
        project,
        run,
        task,
        delivery,
    };
    let state = state.clone();
    tokio::spawn(async move {
        let _carried = carried;
        let _held = cut_off::hold(&state, run).await;
        // A restart in the middle leaves the run open, and the next server ends it.
        cut_off::unless_stopping(judge(&state, &asked, &root)).await;
    });
    Ok(())
}

async fn judge(state: &AppState, asked: &Asked, root: &str) {
    let (run, task, delivery) = (asked.run, asked.task, &asked.delivery);
    let outcome = review(state, asked, root).await;
    let (ok, notes) = match outcome {
        Ok(notes) => (true, notes),
        Err(notes) => (false, notes),
    };
    let summary = format!(
        "{}; branch={:?}; files={:?}; reviewed again: {}",
        if ok { "succeeded" } else { "failed" },
        Some(&delivery.branch),
        delivery.files,
        notes.join(" | ")
    );
    let status = if ok { "done" } else { "failed" };
    if let Err(error) = state
        .swarm
        .update_task(task, status.to_string(), Some(summary))
        .await
    {
        tracing::warn!(%error, %task, "failed to record the second review");
    }
    if let Err(error) = crate::project_cards::sync_card_for_task(state, task).await {
        tracing::warn!(%error, %task, "failed to sync the task card");
    }
    if ok {
        save(state, asked, root).await;
    }
    let failed: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM tasks WHERE run_id = $1 AND status <> 'done')",
    )
    .bind(run)
    .fetch_one(&state.db)
    .await
    .unwrap_or(true);
    finish_run(
        state,
        run,
        failed,
        usize::from(ok && delivery.unproven.is_some()),
        None,
    )
    .await;
}

/// The second review, written down. `Ok` only when a reviewer said OK about the delivered work.
async fn review(state: &AppState, asked: &Asked, root: &str) -> Result<Vec<String>, Vec<String>> {
    let failed = |error: String| vec![error];
    let delivery = &asked.delivery;
    let worktrees = worktree_root(asked.run).map_err(|error| failed(error.message))?;
    let worker = worker_chain(&delivery.worker).map_err(failed)?;
    let version: Option<Uuid> =
        sqlx::query_scalar("SELECT team_version_id FROM runs WHERE id = $1")
            .bind(asked.run)
            .fetch_one(&state.db)
            .await
            .map_err(|error| failed(error.to_string()))?;
    let members = match version {
        Some(version) => state.teams.members(version).await.unwrap_or_default(),
        None => Vec::new(),
    };
    let reviewer = resolve_reviewer(state, &members).await;
    let model = std::env::var("KEPLER_REVIEW_MODEL").ok();
    let mut review = run_review(
        state,
        asked.run,
        asked.organization,
        asked.project,
        asked.task,
        &delivery.order,
        &delivery.report(),
        root,
        &worktrees,
        &worker,
        reviewer.as_ref(),
        model.as_deref(),
        MAX_REVIEWERS,
    )
    .await;
    if review.verdict.ok && !unchanged(delivery).await {
        review.verdict.ok = false;
        review.verdict.notes = vec![CHANGED.to_string()];
    }
    let verdict = if review.verdict.ok { "ok" } else { "fail" };
    let recorded = state
        .swarm
        .create_review(
            asked.organization,
            asked.task,
            asked.run,
            review.reviewer.clone(),
            reviewer.as_ref().map(|(member, _)| *member),
            verdict.to_string(),
            review.verdict.score,
            review
                .reviewer
                .split_once('/')
                .and_then(|(_, model)| (model != "default").then(|| model.to_string())),
            review.verdict.notes.join("\n"),
            delivery.files.clone(),
        )
        .await;
    let _ = state
        .swarm
        .append_event(
            asked.run,
            review.reviewer.clone(),
            "review".to_string(),
            json!({
                "task_id": asked.task,
                "reviewer": review.reviewer,
                "passed": review.verdict.ok,
                "verdict": verdict,
                "notes": review.verdict.notes,
                "answered": review.answered,
                "again": true,
            }),
        )
        .await;
    recorded.map_err(|error| failed(error.to_string()))?;
    if review.verdict.ok {
        Ok(review.verdict.notes)
    } else {
        Err(review.verdict.notes)
    }
}

/// Puts the work where accepted work goes: on the working branch when the run saves by itself, else it
/// waits in its copy for the owner's merge.
async fn save(state: &AppState, asked: &Asked, root: &str) {
    let delivery = &asked.delivery;
    let (organization, project, run) = (asked.organization, asked.project, asked.run);
    if !delivery.save {
        let kept = [delivery.folder.clone()];
        say_kept(state, run, organization, project, &kept, false).await;
        return;
    }
    let gathered = match worktree_root(run) {
        Ok(worktrees) => {
            let name = format!("reviewed-{}", &asked.task.simple().to_string()[..8]);
            gather(
                root,
                &worktrees,
                run,
                &name,
                std::iter::once(&delivery.branch),
            )
            .await
            .map_err(|error| error.to_string())
        }
        Err(error) => Err(error.message),
    };
    // Read again after the merge: what was put together is what the reviewer read.
    let same = unchanged(delivery).await;
    let copy = match gathered {
        Ok(copy) if same => copy,
        other => {
            let reason = other.err().unwrap_or_else(|| CHANGED.to_string());
            tracing::warn!(%run, %reason, "the reviewed work could not be put together");
            let kept = [delivery.folder.clone()];
            say_kept(state, run, organization, project, &kept, true).await;
            return;
        }
    };
    let uncompiled = changes_rust(&delivery.files) && !compiles(&delivery.order);
    save_work(
        state,
        run,
        organization,
        project,
        Path::new(root),
        &copy,
        uncompiled,
        false,
    )
    .await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_review_without_a_verdict_is_asked_again_and_only_once() {
        let refused = |review: Value| delivery_of(Some(review)).expect_err("refused");
        assert!(refused(json!({ "answered": true, "passed": false })).contains("gave its verdict"));
        // Reviews written before this existed say nothing about it.
        assert!(refused(json!({ "passed": false })).contains("gave its verdict"));
        assert!(refused(json!({ "answered": false, "again": true })).contains("second time"));
        assert!(refused(json!({ "answered": false })).contains("not recorded"));
        assert!(delivery_of(None).is_err());
    }
}
