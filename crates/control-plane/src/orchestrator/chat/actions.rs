//! Changes the Orchestrator makes for the owner from a chat turn, run by the server.
//!
//! The first set of chat actions (notes, cards, goals, teams) is run by the window that shows the
//! answer. That does nothing for a client without a window: `kepler voice`, the desk widget, a script.
//! The actions here run on the server, with the permissions of the person who sent the turn, so every
//! client gets the same result.
//!
//! Two kinds exist. `stop_workers` runs at once, because the owner asked for it in the message. The
//! others (merge, discard, approve, reject) change work that is hard to take back, so they wait: the
//! turn records a pending action and only a call of the owner's own client, made after the owner said
//! yes, runs it. The model has no way to make that call, so text it read somewhere cannot say yes
//! for the owner.

use axum::{
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use utoipa::ToSchema;
use uuid::Uuid;

use super::store;
use crate::api::auth::require_auth;
use crate::error::ApiError;
use crate::state::AppState;

/// One answer may carry this many actions; the rest are not run.
const MAX_ACTIONS: usize = 40;
/// How long a pending action can still be confirmed: the owner is there and has just asked.
const CONFIRM_WINDOW_SECONDS: i64 = 600;
/// A lead works while nobody looks, so what it asks waits in the Inbox.
pub(super) const LEAD_WINDOW_SECONDS: i64 = 14 * 24 * 3600;

/// How long this pending action can be confirmed, from the event that recorded it.
pub fn confirm_window(pending: &Value) -> i64 {
    if pending["lead"] == json!(true) {
        LEAD_WINDOW_SECONDS
    } else {
        CONFIRM_WINDOW_SECONDS
    }
}

/// What a lead may ask its owner for. The rest it does by itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OwnerMatter {
    Release,
    Money,
    Customer,
    Deletion,
}

/// The answer an action comes from, and the model that wrote it.
#[derive(Debug, Clone, Default)]
pub struct Asker {
    /// The lead of a project wrote it, not the Orchestrator.
    pub lead: bool,
    pub model: Option<String>,
    pub effort: Option<String>,
}

/// An action the server runs. Any other `ACTION:` line is left for the window.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum ServerAction {
    StopWorkers {
        project: String,
    },
    /// Gives the lead of a project its part of a request.
    TellLead {
        project: String,
        text: String,
    },
    /// A lead asks for a yes to something only a person decides. The answer goes back to the lead.
    AskOwner {
        about: OwnerMatter,
        title: String,
        #[serde(default)]
        text: String,
    },
    MergeBranch {
        project: String,
        branch: String,
    },
    DiscardBranch {
        project: String,
        branch: String,
    },
    Approve {
        title: String,
    },
    Reject {
        title: String,
    },
    /// Opens a coding CLI (the one the owner has a subscription for) in a terminal that stays alive.
    SessionStart {
        cli: String,
        project: String,
        #[serde(default)]
        prompt: Option<String>,
    },
    /// Writes a line to a running CLI, as the owner would type it.
    SessionSend {
        session: String,
        text: String,
    },
    /// Reads what a CLI shows now and whether it is working, waiting for the owner or done.
    SessionRead {
        session: String,
    },
    /// Presses one control key in a CLI, to answer a prompt that asks for it (a choice, a confirmation).
    SessionKey {
        session: String,
        key: String,
    },
    SessionStop {
        session: String,
    },
}

impl ServerAction {
    /// Merge, discard and the decisions on approvals wait for the owner.
    pub fn needs_confirmation(&self) -> bool {
        !matches!(
            self,
            Self::StopWorkers { .. }
                | Self::TellLead { .. }
                | Self::SessionStart { .. }
                | Self::SessionSend { .. }
                | Self::SessionRead { .. }
                | Self::SessionKey { .. }
                | Self::SessionStop { .. }
        )
    }

    /// What the owner reads (and hears) before saying yes: the action and what it touches.
    pub fn describe(&self) -> String {
        match self {
            Self::StopWorkers { project } => format!("Stop every worker running in {project}"),
            Self::TellLead { project, .. } => format!("Write to the lead of {project}"),
            Self::AskOwner { about, title, .. } => {
                let matter = match about {
                    OwnerMatter::Release => "Release",
                    OwnerMatter::Money => "Money",
                    OwnerMatter::Customer => "Customer",
                    OwnerMatter::Deletion => "Deletion",
                };
                format!("{matter}: {title}")
            }
            Self::MergeBranch { project, branch } => {
                format!("Merge the branch {branch} of {project} into the main branch")
            }
            Self::DiscardBranch { project, branch } => {
                format!("Discard the branch {branch} of {project} and remove its workspace")
            }
            Self::Approve { title } => format!("Approve the request “{title}”"),
            Self::Reject { title } => format!("Reject the request “{title}”"),
            Self::SessionStart { cli, project, .. } => format!("Open {cli} in {project}"),
            Self::SessionSend { session, .. } => format!("Write to the session {session}"),
            Self::SessionRead { session } => format!("Read the session {session}"),
            Self::SessionKey { session, key } => format!("Press {key} in the session {session}"),
            Self::SessionStop { session } => format!("Close the session {session}"),
        }
    }
}

/// The server actions in an answer, in order. Lines inside a code fence are only text.
pub fn read_actions(answer: &str) -> Vec<ServerAction> {
    actions_in(answer, false)
}

/// The actions that stand in a code fence. They are not run, and the owner is told: a model can put
/// one there by mistake and then say that it did it.
pub fn fenced_actions(answer: &str) -> Vec<ServerAction> {
    actions_in(answer, true)
}

fn actions_in(answer: &str, in_fence: bool) -> Vec<ServerAction> {
    let mut actions = Vec::new();
    let mut fenced = false;
    for line in answer.lines() {
        let line = line.trim_start();
        if line.starts_with("```") {
            fenced = !fenced;
            continue;
        }
        if fenced != in_fence {
            continue;
        }
        let line = line
            .strip_prefix("- ")
            .or_else(|| line.strip_prefix("* "))
            .unwrap_or(line);
        let line = line.trim().trim_matches('`');
        let Some(json) = line.strip_prefix("ACTION:") else {
            continue;
        };
        if let Ok(action) = serde_json::from_str::<ServerAction>(json.trim()) {
            if actions.len() < MAX_ACTIONS {
                actions.push(action);
            }
        }
    }
    actions
}

/// Runs one action with the caller's own permissions. The message is what the owner is told.
pub async fn run_action(
    state: &AppState,
    headers: &HeaderMap,
    organization_id: Uuid,
    asker: Option<&Asker>,
    action: &ServerAction,
) -> Result<String, String> {
    match action {
        ServerAction::TellLead { project, text } => {
            let project_id = project_by_name(state, organization_id, project).await?;
            super::lead::tell(
                state,
                headers,
                organization_id,
                asker,
                project_id,
                project,
                &format!("From the Orchestrator: {}", text.trim()),
            )
            .await
        }
        ServerAction::StopWorkers { project } => {
            let project_id = project_by_name(state, organization_id, project).await?;
            let runs = state
                .swarm
                .list_runs(project_id)
                .await
                .map_err(|error| error.to_string())?;
            let live: Vec<Uuid> = runs
                .iter()
                .filter(|run| {
                    matches!(
                        run.status.as_str(),
                        "queued" | "running" | "awaiting_approval"
                    )
                })
                .map(|run| run.id)
                .collect();
            if live.is_empty() {
                return Ok(format!("No worker was running in {project}."));
            }
            for run_id in &live {
                let response = crate::swarm::api::stop_run(
                    State(state.clone()),
                    headers.clone(),
                    Path(*run_id),
                )
                .await;
                check(response).await?;
            }
            Ok(format!("Stopped {} run(s) in {project}.", live.len()))
        }
        // Answered in `confirm`, which knows the project and gives the lead the answer.
        ServerAction::AskOwner { .. } => Err("Only the owner answers this.".into()),
        ServerAction::MergeBranch { project, branch } => {
            let project_id = project_by_name(state, organization_id, project).await?;
            let path = worktree_of(state, headers, project_id, branch).await?;
            let payload = crate::workspace::MergeWorktreePayload {
                path,
                commit_message: None,
                project_id: Some(project_id.to_string()),
            };
            let response = crate::workspace::merge_worktree(
                State(state.clone()),
                headers.clone(),
                Json(payload),
            )
            .await;
            check(response).await?;
            Ok(format!(
                "Merged {branch} into the main branch of {project}."
            ))
        }
        ServerAction::DiscardBranch { project, branch } => {
            let project_id = project_by_name(state, organization_id, project).await?;
            let path = worktree_of(state, headers, project_id, branch).await?;
            let payload = crate::workspace::WorktreePathPayload {
                path: Some(path),
                project_id: Some(project_id.to_string()),
            };
            let response = crate::workspace::remove_worktree(
                State(state.clone()),
                headers.clone(),
                Query(crate::workspace::WorktreePathQuery::default()),
                Some(Json(payload)),
            )
            .await;
            check(response).await?;
            Ok(format!("Discarded {branch}. Its workspace is removed."))
        }
        ServerAction::Approve { title } => {
            decide(state, headers, organization_id, title, "approved").await
        }
        ServerAction::Reject { title } => {
            decide(state, headers, organization_id, title, "rejected").await
        }
        ServerAction::SessionStart {
            cli,
            project,
            prompt,
        } => {
            let project_id = project_by_name(state, organization_id, project).await?;
            let mut body = json!({"cliId": cli.trim(), "projectId": project_id.to_string()});
            if let Some(prompt) = prompt.as_deref().filter(|p| !p.trim().is_empty()) {
                body["initialPrompt"] = json!(prompt);
            }
            let response = crate::herdr::sessions::spawn_session(
                State(state.clone()),
                headers.clone(),
                Some(Json(body)),
            )
            .await;
            let value = check(response).await?;
            let session = &value["session"];
            Ok(format!(
                "Opened {} in {project}. Session {} ({}).",
                session["cliName"].as_str().unwrap_or(cli),
                session["id"].as_str().unwrap_or("?"),
                session["state"].as_str().unwrap_or("starting"),
            ))
        }
        ServerAction::SessionSend { session, text } => {
            let id = session_by_name(state, organization_id, session).await?;
            let response = crate::herdr::sessions::send_session_prompt(
                State(state.clone()),
                headers.clone(),
                Path(id.clone()),
                Some(Json(json!({"prompt": text}))),
            )
            .await;
            check(response).await?;
            Ok(format!("Sent to {session}."))
        }
        ServerAction::SessionRead { session } => {
            let id = session_by_name(state, organization_id, session).await?;
            let response = crate::herdr::sessions::capture_session(
                State(state.clone()),
                headers.clone(),
                Path(id),
            )
            .await;
            let value = check(response).await?;
            let record = &value["session"];
            let lines: Vec<&str> = record["terminalBuffer"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|line| line["text"].as_str().or_else(|| line.as_str()))
                .collect();
            let tail = lines[lines.len().saturating_sub(12)..].join("\n");
            Ok(format!(
                "{session} is {}.\n{tail}",
                record["state"].as_str().unwrap_or("unknown")
            ))
        }
        ServerAction::SessionKey { session, key } => {
            let id = session_by_name(state, organization_id, session).await?;
            let response = crate::herdr::sessions::send_session_keys(
                State(state.clone()),
                headers.clone(),
                Path(id),
                Some(Json(json!({"key": key.trim().to_lowercase()}))),
            )
            .await;
            check(response).await?;
            Ok(format!("Pressed {key} in {session}."))
        }
        ServerAction::SessionStop { session } => {
            let id = session_by_name(state, organization_id, session).await?;
            let response = crate::herdr::sessions::stop_session(
                State(state.clone()),
                headers.clone(),
                Path(id),
            )
            .await;
            check(response).await?;
            Ok(format!("Closed {session}."))
        }
    }
}

/// A live session named by its id, the start of its id, or its title.
async fn session_by_name(
    state: &AppState,
    organization_id: Uuid,
    name: &str,
) -> Result<String, String> {
    let needle = name.trim();
    let ids: Vec<String> = sqlx::query_scalar(
        "SELECT id FROM herdr_sessions WHERE organization_id = $1 AND stopped_at IS NULL \
         AND (id = $2 OR id LIKE $3 OR lower(title) = lower($2)) ORDER BY created_at DESC LIMIT 5",
    )
    .bind(organization_id)
    .bind(needle)
    .bind(format!("{}%", needle.replace('%', "")))
    .fetch_all(&state.db)
    .await
    .map_err(|error| error.to_string())?;
    if ids.is_empty() {
        // The owner often says "the session in Calc" or "the last one": the newest open session of
        // that project, or of the organization, is what they mean.
        let newest: Option<String> = sqlx::query_scalar(
            "SELECT s.id FROM herdr_sessions s LEFT JOIN projects p ON p.id = s.project_id \
             WHERE s.organization_id = $1 AND s.stopped_at IS NULL \
             AND (lower($2) IN ('latest', 'last', 'current') OR lower(p.name) = lower($2)) \
             ORDER BY s.created_at DESC LIMIT 1",
        )
        .bind(organization_id)
        .bind(needle)
        .fetch_optional(&state.db)
        .await
        .map_err(|error| error.to_string())?;
        return newest.ok_or_else(|| format!("No open session is called {name}."));
    }
    match ids.as_slice() {
        [id] => Ok(id.clone()),
        [] => Err(format!("No open session is called {name}.")),
        [first, ..] if ids.iter().all(|id| id == first) => Ok(first.clone()),
        _ => Err(format!("Several open sessions match {name}. Use its id.")),
    }
}

async fn decide(
    state: &AppState,
    headers: &HeaderMap,
    organization_id: Uuid,
    title: &str,
    decision: &str,
) -> Result<String, String> {
    let ids: Vec<Uuid> = sqlx::query_scalar(
        "SELECT id FROM approvals WHERE organization_id = $1 AND status = 'pending' \
         AND lower(title) = lower($2)",
    )
    .bind(organization_id)
    .bind(title.trim())
    .fetch_all(&state.db)
    .await
    .map_err(|error| error.to_string())?;
    let id = match ids.as_slice() {
        [id] => *id,
        [] => return Err(format!("No pending request is called “{title}”.")),
        _ => {
            return Err(format!(
                "Several pending requests are called “{title}”. Decide on the board."
            ))
        }
    };
    let payload = crate::governance::DecideApprovalPayload {
        decision: decision.to_string(),
        note: Some("Decided from the chat after the owner confirmed.".into()),
    };
    let response = crate::governance::decide_approval(
        State(state.clone()),
        headers.clone(),
        Path(id),
        Json(payload),
    )
    .await;
    check(response).await?;
    Ok(format!(
        "{} “{title}”.",
        if decision == "approved" {
            "Approved"
        } else {
            "Rejected"
        }
    ))
}

async fn project_by_name(
    state: &AppState,
    organization_id: Uuid,
    name: &str,
) -> Result<Uuid, String> {
    let ids: Vec<Uuid> = sqlx::query_scalar(
        "SELECT id FROM projects WHERE organization_id = $1 AND lower(name) = lower($2)",
    )
    .bind(organization_id)
    .bind(name.trim())
    .fetch_all(&state.db)
    .await
    .map_err(|error| error.to_string())?;
    match ids.as_slice() {
        [id] => Ok(*id),
        [] => Err(format!("There is no project called {name}.")),
        _ => Err(format!("Several projects are called {name}.")),
    }
}

/// The folder of a swarm branch, taken from the repository's own list of worktrees. The main
/// checkout is never a candidate.
async fn worktree_of(
    state: &AppState,
    headers: &HeaderMap,
    project_id: Uuid,
    branch: &str,
) -> Result<String, String> {
    let query = crate::workspace::WorkspaceQuery {
        project_id: Some(project_id.to_string()),
        ..Default::default()
    };
    let response =
        crate::workspace::list_worktrees(State(state.clone()), headers.clone(), Query(query)).await;
    let body = check(response).await?;
    let wanted = branch.trim().trim_start_matches("refs/heads/");
    body["worktrees"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|entry| {
            entry["isMain"] != json!(true)
                && entry["branch"]
                    .as_str()
                    .map(|b| b.trim_start_matches("refs/heads/"))
                    == Some(wanted)
        })
        .and_then(|entry| entry["path"].as_str().map(str::to_string))
        .ok_or_else(|| format!("There is no workspace for the branch {branch}."))
}

/// The JSON of a successful response, or the error text of a failed one.
async fn check(response: Response) -> Result<Value, String> {
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 4 * 1024 * 1024)
        .await
        .map_err(|error| error.to_string())?;
    let value: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    if status.is_success() {
        return Ok(value);
    }
    let message = value["error"]
        .as_str()
        .or_else(|| value["message"].as_str())
        .unwrap_or("The server refused the change.");
    Err(message.to_string())
}

/// Something an answer proposed and that waits for a person.
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PendingAction {
    pub turn_id: Uuid,
    /// The position of the action in the answer, for the confirm call.
    pub index: i64,
    pub title: String,
    /// Why it is asked, when the lead said it.
    pub detail: String,
    pub project_id: Option<Uuid>,
    pub conversation_id: Option<String>,
    pub created_at: chrono::DateTime<Utc>,
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PendingActionsResponse {
    pub actions: Vec<PendingAction>,
}

#[utoipa::path(
    get,
    path = "/api/v1/orchestrator/pending-actions",
    tag = "orchestrator",
    responses(
        (status = 200, description = "What waits for a person, from every project the caller can open", body = PendingActionsResponse),
        (status = 401, description = "Unauthorized", body = ApiError)
    )
)]
pub async fn list_pending_actions(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<PendingActionsResponse>, ApiError> {
    #[derive(sqlx::FromRow)]
    struct Row {
        turn_id: Uuid,
        payload: Value,
        project_id: Option<Uuid>,
        conversation_id: Option<String>,
        created_at: chrono::DateTime<Utc>,
    }
    let context = require_auth(&state, &headers).await?;
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT e.turn_id, e.payload, t.project_id, t.conversation_id, e.created_at \
         FROM orchestrator_events e JOIN orchestrator_turns t ON t.id = e.turn_id \
         WHERE t.organization_id = $1 AND e.kind = 'action_pending' \
           AND COALESCE(e.payload->'action'->>'do', '') NOT IN ('approve', 'reject') \
           AND e.created_at > now() - make_interval(secs => $2) \
           AND NOT EXISTS (SELECT 1 FROM orchestrator_events d WHERE d.turn_id = e.turn_id \
             AND d.kind = 'action_done' AND d.payload->'index' = e.payload->'index') \
         ORDER BY e.created_at DESC LIMIT 200",
    )
    .bind(context.organization.id)
    .bind(LEAD_WINDOW_SECONDS as f64)
    .fetch_all(&state.db)
    .await
    .map_err(ApiError::internal)?;
    let mut actions = Vec::new();
    for row in rows {
        let age = (Utc::now() - row.created_at).num_seconds();
        if age > confirm_window(&row.payload)
            || !crate::governance::can_access_project_id(&state, &context, row.project_id).await
        {
            continue;
        }
        let text = |value: &Value| value.as_str().unwrap_or_default().to_string();
        actions.push(PendingAction {
            turn_id: row.turn_id,
            index: row.payload["index"].as_i64().unwrap_or_default(),
            title: text(&row.payload["description"]),
            detail: text(&row.payload["action"]["text"]),
            project_id: row.project_id,
            conversation_id: row.conversation_id,
            created_at: row.created_at,
        });
    }
    Ok(Json(PendingActionsResponse { actions }))
}

/// What the owner's client sends to answer a pending action.
#[derive(Debug, Deserialize, ToSchema)]
pub struct ActionDecision {
    /// `confirm` runs the action; `cancel` drops it.
    pub decision: String,
}

/// The outcome of an answer to a pending action.
#[derive(Debug, Serialize, ToSchema)]
pub struct ActionOutcome {
    pub ok: bool,
    pub message: String,
}

#[utoipa::path(
    post,
    path = "/api/v1/orchestrator/turns/{turn_id}/actions/{index}/confirm",
    tag = "orchestrator",
    params(
        ("turn_id" = Uuid, Path, description = "The turn that proposed the action"),
        ("index" = usize, Path, description = "The position of the action in the answer, from 0")
    ),
    request_body = ActionDecision,
    responses(
        (status = 200, description = "The action ran, or was dropped", body = ActionOutcome),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "An agent asked, or the caller may not decide this", body = ApiError),
        (status = 404, description = "No such pending action", body = ApiError),
        (status = 409, description = "Already answered, or too old to confirm", body = ApiError),
        (status = 422, description = "The decision is neither confirm nor cancel", body = ApiError)
    )
)]
pub async fn confirm_action(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((turn_id, index)): Path<(Uuid, usize)>,
    Json(payload): Json<ActionDecision>,
) -> Response {
    match confirm(&state, &headers, turn_id, index, &payload.decision).await {
        Ok(outcome) => Json(outcome).into_response(),
        Err((status, message)) => (status, Json(json!({ "error": message }))).into_response(),
    }
}

async fn confirm(
    state: &AppState,
    headers: &HeaderMap,
    turn_id: Uuid,
    index: usize,
    decision: &str,
) -> Result<ActionOutcome, (StatusCode, String)> {
    if decision != "confirm" && decision != "cancel" {
        return Err((
            StatusCode::UNPROCESSABLE_ENTITY,
            "Decide with confirm or cancel.".into(),
        ));
    }
    let context = require_auth(state, headers).await.map_err(|_| {
        (
            StatusCode::UNAUTHORIZED,
            "Authentication required".to_string(),
        )
    })?;
    if crate::api::auth::is_agent(headers) {
        return Err((
            StatusCode::FORBIDDEN,
            "An agent cannot answer for the owner.".into(),
        ));
    }
    let internal =
        |error: &dyn std::fmt::Display| (StatusCode::INTERNAL_SERVER_ERROR, error.to_string());
    let not_found = || (StatusCode::NOT_FOUND, "No such pending action.".to_string());

    let turn = store::get_turn(&state.db, turn_id)
        .await
        .map_err(|error| internal(&error))?
        .filter(|turn| turn.organization_id == context.organization.id)
        .ok_or_else(not_found)?;

    // One answer at a time per action: a second tap or a repeated "yes" waits here, then sees the
    // first one's outcome and is refused.
    let mut tx = state.db.begin().await.map_err(|error| internal(&error))?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
        .bind(format!("chat_action:{turn_id}:{index}"))
        .execute(&mut *tx)
        .await
        .map_err(|error| internal(&error))?;

    let events = store::list_events(&state.db, turn.id)
        .await
        .map_err(|error| internal(&error))?;
    let at = |event: &super::TurnEvent| event.payload["index"].as_u64() == Some(index as u64);
    let pending = events
        .iter()
        .find(|event| event.kind == "action_pending" && at(event))
        .ok_or_else(not_found)?;
    if events
        .iter()
        .any(|event| event.kind == "action_done" && at(event))
    {
        return Err((
            StatusCode::CONFLICT,
            "This action was already answered.".into(),
        ));
    }
    if (Utc::now() - pending.created_at).num_seconds() > confirm_window(&pending.payload) {
        return Err((
            StatusCode::CONFLICT,
            "This action is too old to confirm. Ask again.".into(),
        ));
    }
    let action: ServerAction = serde_json::from_value(pending.payload["action"].clone())
        .map_err(|error| internal(&error))?;

    let (ok, message) = if let ServerAction::AskOwner { title, .. } = &action {
        let project_id = turn.project_id.ok_or_else(not_found)?;
        if !context.role.can_manage_members()
            || !crate::governance::can_access_project_id(state, &context, Some(project_id)).await
        {
            return Err((
                StatusCode::FORBIDDEN,
                "Only an owner or an admin of this project answers this.".into(),
            ));
        }
        let yes = decision == "confirm";
        let asker = Asker {
            lead: false,
            model: pending.payload["model"].as_str().map(str::to_string),
            effort: pending.payload["effort"].as_str().map(str::to_string),
        };
        let answer = if yes { "yes" } else { "no" };
        super::lead::tell(
            state,
            headers,
            context.organization.id,
            Some(&asker),
            project_id,
            "this project",
            &format!("From the owner: {answer} to \"{title}\"."),
        )
        .await
        // Nothing is recorded: the request stays in the list and can be answered again.
        .map_err(|message| (StatusCode::CONFLICT, message))?;
        let said = if yes { "Yes" } else { "No" };
        (true, format!("{said}. The lead knows and goes on."))
    } else if decision == "cancel" {
        (true, format!("Dropped: {}.", action.describe()))
    } else {
        match run_action(state, headers, context.organization.id, None, &action).await {
            Ok(message) => (true, message),
            Err(message) => (false, message),
        }
    };
    store::append_event(
        &state.db,
        turn.id,
        "action_done",
        &json!({
            "turn_id": turn.id,
            "index": index,
            "action": action.describe(),
            "ok": ok,
            "message": message,
            "cancelled": decision == "cancel",
        }),
    )
    .await
    .map_err(|error| internal(&error))?;
    tx.commit().await.map_err(|error| internal(&error))?;
    Ok(ActionOutcome { ok, message })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_actions_run_at_once_and_are_read_from_the_answer() {
        let answer = "ACTION: {\"do\":\"session_start\",\"cli\":\"codex-cli\",\"project\":\"Alpha\",\"prompt\":\"fix the test\"}\n\
            ACTION: {\"do\":\"session_start\",\"cli\":\"claude-code\",\"project\":\"Alpha\"}\n\
            ACTION: {\"do\":\"session_read\",\"session\":\"fix-1\"}\n\
            ACTION: {\"do\":\"session_send\",\"session\":\"fix-1\",\"text\":\"yes\"}\n\
            ACTION: {\"do\":\"session_key\",\"session\":\"fix-1\",\"key\":\"enter\"}\n\
            ACTION: {\"do\":\"session_stop\",\"session\":\"fix-1\"}";
        let actions = read_actions(answer);
        assert_eq!(actions.len(), 6);
        assert!(actions.iter().all(|a| !a.needs_confirmation()));
        assert_eq!(
            actions[1],
            ServerAction::SessionStart {
                cli: "claude-code".into(),
                project: "Alpha".into(),
                prompt: None
            }
        );
        assert_eq!(actions[2].describe(), "Read the session fix-1");
    }

    #[test]
    fn it_reads_the_server_actions_and_leaves_the_others_to_the_window() {
        let answer = "Done.\n\
            ACTION: {\"do\":\"stop_workers\",\"project\":\"Alpha\"}\n\
            - `ACTION: {\"do\":\"merge_branch\",\"project\":\"Alpha\",\"branch\":\"work/ab/task-x\"}`\n\
            ACTION: {\"do\":\"add_goal\",\"project\":\"Alpha\",\"title\":\"Ship\"}\n\
            ACTION: {\"do\":\"approve\",\"title\":\"Deploy\"}";
        assert_eq!(
            read_actions(answer),
            vec![
                ServerAction::StopWorkers {
                    project: "Alpha".into()
                },
                ServerAction::MergeBranch {
                    project: "Alpha".into(),
                    branch: "work/ab/task-x".into()
                },
                ServerAction::Approve {
                    title: "Deploy".into()
                },
            ]
        );
    }

    #[test]
    fn a_line_inside_a_code_fence_is_only_text() {
        let answer = "Example:\n```\nACTION: {\"do\":\"stop_workers\",\"project\":\"Alpha\"}\n```";
        assert!(read_actions(answer).is_empty());
        assert_eq!(fenced_actions(answer).len(), 1);
    }

    #[test]
    fn only_stopping_workers_runs_without_a_confirmation() {
        assert!(!ServerAction::StopWorkers {
            project: "A".into()
        }
        .needs_confirmation());
        for action in [
            ServerAction::MergeBranch {
                project: "A".into(),
                branch: "b".into(),
            },
            ServerAction::DiscardBranch {
                project: "A".into(),
                branch: "b".into(),
            },
            ServerAction::Approve { title: "t".into() },
            ServerAction::Reject { title: "t".into() },
        ] {
            assert!(action.needs_confirmation(), "{action:?}");
        }
    }

    #[test]
    fn a_confirmation_names_the_action_and_what_it_touches() {
        let text = ServerAction::MergeBranch {
            project: "Alpha".into(),
            branch: "work/ab/task-x".into(),
        }
        .describe();
        assert!(
            text.contains("work/ab/task-x") && text.contains("Alpha") && text.contains("Merge")
        );
    }

    #[test]
    fn a_malformed_or_unknown_line_is_ignored() {
        let answer = "ACTION: {\"do\":\"merge_branch\",\"project\":\"A\"}\nACTION: not json\nACTION: {\"do\":\"format_disk\"}";
        assert!(read_actions(answer).is_empty());
    }
}
