//! The coding agents that already run in terminals of this machine, and of the machines it is joined to.
//!
//! `KEPLER_TERMINALS` names the program that keeps them (`hc`). Kepler asks it at every reading and keeps nothing.
//! What a terminal shows is private, so only the person who set the server up reads it, from the page or the app:
//! never an agent, and never a program with the token of a session.
//!
//! Words typed into a terminal become commands there. So writing is a setting of its own, `KEPLER_TERMINALS_WRITE`,
//! off until it is `on`. The audit log says who wrote, where and when before it is typed, and never the words.

use std::{
    path::Path,
    process::Stdio,
    sync::LazyLock,
    time::{Duration, Instant},
};

use axum::{
    extract::{Query, State},
    http::{HeaderMap, StatusCode},
    routing::{get, post},
    Json, Router,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::{process::Command, sync::Mutex};
use utoipa::{IntoParams, ToSchema};

use crate::terminal_question::TerminalQuestion;
use crate::{
    audit::{append_audit, NewAudit},
    error::ApiError,
    state::AppState,
};

const PATIENCE: Duration = Duration::from_secs(8);
const LATE: &str = "The program did not answer in time.";
/// How long a list is good. Every reading of a screen needs it, and the program asks every machine for it.
const GOOD_FOR: Duration = Duration::from_secs(4);

/// One terminal with an agent in it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct Terminal {
    /// Its address, with the machine in front when it is another one: `t7`, or `server/t7`.
    #[serde(alias = "address")]
    pub id: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub agent: Option<String>,
    #[serde(rename = "place", alias = "where", default)]
    pub place: Option<String>,
    #[serde(rename = "folder", alias = "cwd", default)]
    pub folder: Option<String>,
    /// `working`, `blocked` (it asks something), `done`, `idle` or `error`.
    #[serde(default)]
    pub status: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct TerminalsResponse {
    /// Whether this Kepler shows terminals to who asks.
    pub available: bool,
    /// Whether who asks may write in one.
    pub writable: bool,
    pub terminals: Vec<Terminal>,
}

#[derive(Debug, Deserialize, IntoParams)]
pub struct TerminalQuery {
    pub id: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct TerminalScreen {
    pub text: String,
    /// What it asks, when the answer is one of the lines on the screen.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub question: Option<TerminalQuestion>,
}

/// A setting that names something private of the person who set the server up: `None` for everybody else, and for
/// an agent or a program that carries their token.
pub(crate) async fn for_the_owner(
    state: &AppState,
    headers: &HeaderMap,
    setting: &str,
) -> Result<Option<String>, ApiError> {
    crate::api::guards::require_auth_context(state, headers).await?;
    let set = std::env::var(setting).ok();
    let set = set.filter(|value| !value.trim().is_empty());
    Ok(match set {
        Some(value) if crate::library::hosts(state, headers).await => Some(value),
        _ => None,
    })
}

/// What the program prints, or what it says when it refuses.
pub(crate) async fn run(program: &str, args: &[&str]) -> Result<String, ApiError> {
    let mut command = Command::new(program);
    // It gets nothing of what the server knows.
    command.env_clear();
    for name in ["HOME", "PATH", "LANG", "XDG_RUNTIME_DIR"] {
        if let Some(value) = std::env::var_os(name) {
            command.env(name, value);
        }
    }
    let run = command
        .args(args)
        .current_dir(Path::new("/"))
        .stdin(Stdio::null())
        .kill_on_drop(true)
        .output();
    let output = tokio::time::timeout(PATIENCE, run)
        .await
        .map_err(|_| ApiError::provider(LATE))?
        .map_err(|error| {
            tracing::warn!(%error, "a program of the owner did not start");
            ApiError::provider("The program did not start.")
        })?;
    if output.status.success() {
        return Ok(String::from_utf8_lossy(&output.stdout).into_owned());
    }
    let why = String::from_utf8_lossy(&output.stderr);
    // The program says it as `{"error":{"message":…}}`.
    let said = serde_json::from_str::<serde_json::Value>(&why).ok();
    let said = said
        .as_ref()
        .and_then(|said| said["error"]["message"].as_str());
    let why = said.unwrap_or(&why).trim();
    Err(ApiError::conflict(if why.is_empty() {
        "The program refused.".to_string()
    } else {
        why.chars().take(400).collect()
    }))
}

/// Reads what a program printed. When it has another shape, only the place is told: the reason of the reader quotes
/// what it found there, and that is private.
pub(crate) fn printed<T: serde::de::DeserializeOwned>(text: &str) -> Result<T, ApiError> {
    serde_json::from_str(text).map_err(|error| {
        let (line, column) = (error.line(), error.column());
        ApiError::provider(format!(
            "The program answered in a shape that is not known, at line {line}, column {column}."
        ))
    })
}

/// What `hc ls --json` prints.
#[derive(Deserialize)]
struct Listed {
    terminals: Vec<Terminal>,
}

/// When the list was asked, of which program, and what it said.
type Kept = Option<(Instant, String, Vec<Terminal>)>;

/// The list, asked once for whoever wants it in the same few seconds.
async fn list(program: &str) -> Result<Vec<Terminal>, ApiError> {
    static LAST: LazyLock<Mutex<Kept>> = LazyLock::new(Mutex::default);
    let mut last = LAST.lock().await;
    if let Some((when, of, terminals)) = last.as_ref() {
        if of == program && when.elapsed() < GOOD_FOR {
            return Ok(terminals.clone());
        }
    }
    let terminals = ask_list(program).await?;
    *last = Some((Instant::now(), program.to_string(), terminals.clone()));
    Ok(terminals)
}

pub(crate) async fn ask_list(program: &str) -> Result<Vec<Terminal>, ApiError> {
    let all: Listed = printed(&run(program, &["ls", "--json"]).await?)?;
    // A shell with nobody in it is not an agent.
    Ok(all
        .terminals
        .into_iter()
        .filter(|t| t.agent.is_some())
        .collect())
}

/// The program and the terminal, only when it is one of those listed: an address is never an option.
async fn opened(state: &AppState, headers: &HeaderMap, id: &str) -> Result<String, ApiError> {
    let program = for_the_owner(state, headers, "KEPLER_TERMINALS").await?;
    let program = program.ok_or_else(|| ApiError::not_found("No such terminal."))?;
    if list(&program).await?.iter().any(|t| t.id == id) {
        Ok(program)
    } else {
        Err(ApiError::not_found("No such terminal."))
    }
}

/// The agents at work in terminals.
#[utoipa::path(
    get,
    path = "/api/v1/terminals",
    tag = "terminals",
    responses(
        (status = 200, description = "The terminals with an agent in them", body = TerminalsResponse),
        (status = 401, description = "Not signed in"),
        (status = 503, description = "The program that keeps them does not answer"),
    ),
    security(("bearer_token" = []))
)]
pub async fn list_terminals(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<TerminalsResponse>, ApiError> {
    let terminals = match for_the_owner(&state, &headers, "KEPLER_TERMINALS").await? {
        Some(program) => Some(list(&program).await?),
        None => None,
    };
    Ok(Json(TerminalsResponse {
        available: terminals.is_some(),
        writable: terminals.is_some() && writing_is_on(),
        terminals: terminals.unwrap_or_default(),
    }))
}

/// What a terminal shows now, with the lines just above.
#[utoipa::path(
    get,
    path = "/api/v1/terminals/screen",
    tag = "terminals",
    params(TerminalQuery),
    responses(
        (status = 200, description = "The text on it", body = TerminalScreen),
        (status = 401, description = "Not signed in"),
        (status = 404, description = "No such terminal"),
    ),
    security(("bearer_token" = []))
)]
pub async fn read_terminal(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<TerminalQuery>,
) -> Result<Json<TerminalScreen>, ApiError> {
    let program = opened(&state, &headers, &query.id).await?;
    let text = run(&program, &["read", "--lines", "120", "--", &query.id]).await?;
    let asks = list(&program)
        .await?
        .iter()
        .any(|t| t.id == query.id && t.status.as_deref() == Some("blocked"));
    let question = asks.then(|| TerminalQuestion::on(&text)).flatten();
    Ok(Json(TerminalScreen { text, question }))
}

/// The most letters of one message.
const MESSAGE: usize = 4_000;

fn writing_is_on() -> bool {
    std::env::var("KEPLER_TERMINALS_WRITE").is_ok_and(|value| value.trim() == "on")
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct TerminalMessage {
    pub id: String,
    pub text: String,
}

/// Why a message is not typed, from what the program says of the terminal at that moment.
fn refusal(terminal: Option<&Terminal>) -> Option<&'static str> {
    match terminal?.status.as_deref() {
        Some("idle" | "done" | "working") => None,
        // An answer to its question could be a yes to a permission: `answer_terminal` ties it to what was read.
        Some("blocked") => Some("It is asking something. Answer it in its own terminal."),
        _ => Some("It is not known what it is doing, so nothing was written."),
    }
}

/// Writes to an agent in a terminal, as its owner would.
#[utoipa::path(
    post,
    path = "/api/v1/terminals/message",
    tag = "terminals",
    request_body = TerminalMessage,
    responses(
        (status = 204, description = "Typed and submitted"),
        (status = 422, description = "Empty, too long, or with keys in it"),
        (status = 401, description = "Not signed in"),
        (status = 404, description = "No such terminal, or writing is off"),
        (status = 409, description = "It asks something, or the program refused"),
    ),
    security(("bearer_token" = []))
)]
pub async fn write_terminal(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(message): Json<TerminalMessage>,
) -> Result<StatusCode, ApiError> {
    let context = crate::api::guards::require_auth_context(&state, &headers).await?;
    let program = for_the_owner(&state, &headers, "KEPLER_TERMINALS").await?;
    let program = program
        .filter(|_| writing_is_on())
        .ok_or_else(|| ApiError::not_found("No such terminal."))?;
    let text = message_of(&message.text)?;
    // Asked now, not taken from the list that is kept: it may have begun to ask something a second ago.
    let all = ask_list(&program).await?;
    let terminal = all.iter().find(|t| t.id == message.id);
    if terminal.is_none() {
        return Err(ApiError::not_found("No such terminal."));
    }
    let entry = |outcome: &'static str, details: String| NewAudit {
        actor_user_id: Some(context.user.id),
        actor_email: context.user.email.clone(),
        actor_role: context.role.as_str().to_string(),
        action: "terminal:write".to_string(),
        resource_type: "terminal".to_string(),
        resource_id: Some(message.id.clone()),
        outcome,
        details,
    };
    let organization = context.organization.id;
    if let Some(why) = refusal(terminal) {
        append_audit(&state.db, organization, entry("denied", why.to_string()))
            .await
            .map_err(ApiError::internal)?;
        return Err(ApiError::conflict(why));
    }
    // First the log, then the terminal: nothing is typed that nobody can find again. The words stay out of it, because
    // more people read the log than the screen: who has them can prove with the digest that these are the ones.
    let mark = mark_of(text);
    append_audit(
        &state.db,
        organization,
        entry("success", format!("asked: {mark}")),
    )
    .await
    .map_err(ApiError::internal)?;
    // The program looks again and refuses a terminal that asks something. It is never told to force. It types only if
    // the terminal still does what the list said; for one that is done it has no such word, and refuses the asking alone.
    let status = terminal.and_then(|t| t.status.as_deref());
    let only_if = status.filter(|status| matches!(*status, "idle" | "working"));
    let mut args = vec!["send"];
    args.extend(only_if.iter().flat_map(|status| ["--if", status]));
    args.extend(["--", &message.id, text]);
    if let Err(error) = run(&program, &args).await {
        // Its own words may repeat the message, so the log only says which of the two happened.
        let late = error.message == LATE;
        let how = if late { "no answer in time" } else { "refused" };
        append_audit(
            &state.db,
            organization,
            entry("error", format!("{how}: {mark}")),
        )
        .await
        .map_err(ApiError::internal)?;
        return Err(if late {
            ApiError::provider("It may have arrived. Look at the screen before you send it again.")
        } else {
            error
        });
    }
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct TerminalAnswer {
    pub id: String,
    /// The mark of the question the person read.
    pub mark: String,
    /// Which of its lines, from zero.
    pub option: usize,
}

const OTHER_QUESTION: &str = "It asks something else now. Read it again.";

/// Answers what an agent asks in its terminal, with one of the lines on the screen.
#[utoipa::path(
    post,
    path = "/api/v1/terminals/answer",
    tag = "terminals",
    request_body = TerminalAnswer,
    responses(
        (status = 204, description = "Chosen"),
        (status = 401, description = "Not signed in"),
        (status = 404, description = "No such terminal, or writing is off"),
        (status = 409, description = "It asks nothing, or something else than what was read"),
        (status = 422, description = "No such line"),
    ),
    security(("bearer_token" = []))
)]
pub async fn answer_terminal(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(answer): Json<TerminalAnswer>,
) -> Result<StatusCode, ApiError> {
    let context = crate::api::guards::require_auth_context(&state, &headers).await?;
    let program = for_the_owner(&state, &headers, "KEPLER_TERMINALS").await?;
    let program = program
        .filter(|_| writing_is_on())
        .ok_or_else(|| ApiError::not_found("No such terminal."))?;
    let all = ask_list(&program).await?;
    let terminal = all.iter().find(|t| t.id == answer.id);
    let terminal = terminal.ok_or_else(|| ApiError::not_found("No such terminal."))?;
    // Read now, not from what the page kept: a yes for one command must not become a yes for the next.
    let screen = run(&program, &["read", "--lines", "120", "--", &answer.id]).await?;
    let question = TerminalQuestion::on(&screen)
        .filter(|_| terminal.status.as_deref() == Some("blocked"))
        .filter(|question| question.mark == answer.mark);
    let entry = |outcome: &'static str, details: String| NewAudit {
        actor_user_id: Some(context.user.id),
        actor_email: context.user.email.clone(),
        actor_role: context.role.as_str().to_string(),
        action: "terminal:answer".to_string(),
        resource_type: "terminal".to_string(),
        resource_id: Some(answer.id.clone()),
        outcome,
        details,
    };
    let organization = context.organization.id;
    let Some(question) = question else {
        append_audit(
            &state.db,
            organization,
            entry("denied", OTHER_QUESTION.to_string()),
        )
        .await
        .map_err(ApiError::internal)?;
        return Err(ApiError::conflict(OTHER_QUESTION));
    };
    let keys = question
        .keys(answer.option)
        .ok_or_else(|| ApiError::validation("It has no such line."))?;
    // The log has the place of the line and the mark of the question, never the words on the screen.
    let details = format!("line {}, question {}", answer.option + 1, question.mark);
    append_audit(&state.db, organization, entry("success", details.clone()))
        .await
        .map_err(ApiError::internal)?;
    let mut args = vec!["keys", "--", &answer.id];
    args.extend(keys);
    if let Err(error) = run(&program, &args).await {
        append_audit(&state.db, organization, entry("error", details))
            .await
            .map_err(ApiError::internal)?;
        return Err(if error.message == LATE {
            ApiError::provider("It may have arrived. Look at the screen before you answer again.")
        } else {
            error
        });
    }
    Ok(StatusCode::NO_CONTENT)
}

/// A machine where a project can live.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct Machine {
    pub name: String,
    /// `connected`, or what the program says when it is not.
    #[serde(default)]
    pub state: String,
}

#[derive(Debug, Default, Serialize, Deserialize, ToSchema)]
pub struct MachinesResponse {
    pub machines: Vec<Machine>,
}

/// The names of the machines that answer now.
pub(crate) async fn joined_machines(
    program: &str,
) -> Result<std::collections::HashSet<String>, ApiError> {
    let all: MachinesResponse = printed(&run(program, &["machine", "ls", "--json"]).await?)?;
    let answers = all
        .machines
        .into_iter()
        .filter(|machine| machine.state == "connected");
    Ok(answers.map(|machine| machine.name).collect())
}

/// The machines the terminals are joined to, besides this one.
#[utoipa::path(
    get,
    path = "/api/v1/terminals/machines",
    tag = "terminals",
    responses(
        (status = 200, description = "The machines", body = MachinesResponse),
        (status = 401, description = "Not signed in"),
    ),
    security(("bearer_token" = []))
)]
pub async fn list_machines(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<MachinesResponse>, ApiError> {
    Ok(Json(
        match for_the_owner(&state, &headers, "KEPLER_TERMINALS").await? {
            Some(program) => printed(&run(&program, &["machine", "ls", "--json"]).await?)?,
            None => MachinesResponse::default(),
        },
    ))
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct NewTerminal {
    #[serde(rename = "projectId")]
    pub project_id: uuid::Uuid,
    /// What the agent is asked to do.
    pub task: String,
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct StartedTerminal {
    #[serde(alias = "address")]
    pub id: String,
}

/// A name of a terminal: the program takes small letters, digits and `-`, and no two alike.
fn terminal_name(project: &str) -> String {
    let words = project.to_lowercase();
    let words = words.split(|letter: char| !letter.is_ascii_alphanumeric());
    let words: Vec<&str> = words.filter(|word| !word.is_empty()).collect();
    let short: String = words.join("-").chars().take(24).collect();
    let mark = uuid::Uuid::new_v4().simple().to_string();
    let short = match short.trim_matches('-') {
        "" => "project",
        some => some,
    };
    format!("{short}-{}", &mark[..4])
}

/// Starts an agent where the project lives, in a terminal that goes on when the app and this computer are off.
#[utoipa::path(
    post,
    path = "/api/v1/terminals",
    tag = "terminals",
    request_body = NewTerminal,
    responses(
        (status = 201, description = "Started", body = StartedTerminal),
        (status = 401, description = "Not signed in"),
        (status = 404, description = "No such project, or writing is off"),
        (status = 409, description = "The project has no folder, or the program refused"),
        (status = 422, description = "Empty, too long, or with keys in it"),
    ),
    security(("bearer_token" = []))
)]
pub async fn start_terminal(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(new): Json<NewTerminal>,
) -> Result<(StatusCode, Json<StartedTerminal>), ApiError> {
    let context = crate::api::guards::require_auth_context(&state, &headers).await?;
    let program = for_the_owner(&state, &headers, "KEPLER_TERMINALS").await?;
    let program = program
        .filter(|_| writing_is_on())
        .ok_or_else(|| ApiError::not_found("No such project."))?;
    let task = message_of(&new.task)?;
    let organization = context.organization.id;
    let project = state
        .get_project_record(new.project_id)
        .await
        .map_err(ApiError::internal)?
        .filter(|project| project.organization_id == organization)
        .ok_or_else(|| ApiError::not_found("No such project."))?;
    let folder = project.home_folder.as_deref().ok_or_else(|| {
        ApiError::conflict("Say first where this project lives: a machine and a folder.")
    })?;
    // The owner of the server names the agent, never who asks.
    let agent = std::env::var("KEPLER_TERMINALS_AGENT").ok();
    let agent = agent.as_deref().map(str::trim).filter(|a| !a.is_empty());
    let name = terminal_name(&project.name);
    let mut args = vec!["run", "--json", "--bg", "--keep", "--no-parent"];
    args.extend(["--name", &name, "--cwd", folder]);
    if let Some(machine) = project.home_machine.as_deref() {
        args.extend(["--on", machine]);
    }
    args.push("--");
    args.extend(agent.unwrap_or("claude").split_whitespace());
    args.extend(["--", task]);
    let place = project.home_machine.as_deref().unwrap_or("this computer");
    let entry = |outcome: &'static str, how: &str| NewAudit {
        actor_user_id: Some(context.user.id),
        actor_email: context.user.email.clone(),
        actor_role: context.role.as_str().to_string(),
        action: "terminal:start".to_string(),
        resource_type: "project".to_string(),
        resource_id: Some(project.id.to_string()),
        outcome,
        details: format!("{how}: {name} on {place}, {}", mark_of(task)),
    };
    append_audit(&state.db, organization, entry("success", "asked"))
        .await
        .map_err(ApiError::internal)?;
    match run(&program, &args).await {
        Ok(text) => {
            let started: StartedTerminal = printed(&text)?;
            // The agent is at work already: without a card it goes on, and the log says so.
            if let Err(error) = crate::terminal_cards::open(
                &state,
                organization,
                project.id,
                context.user.id,
                &name,
                &started.id,
            )
            .await
            {
                tracing::warn!(%error, terminal = %started.id, "the work of a terminal is not on the board");
            }
            Ok((StatusCode::CREATED, Json(started)))
        }
        Err(error) => {
            let late = error.message == LATE;
            let how = if late { "no answer in time" } else { "refused" };
            append_audit(&state.db, organization, entry("error", how))
                .await
                .map_err(ApiError::internal)?;
            Err(if late {
                ApiError::provider("It may have started. Look at the list before you ask again.")
            } else {
                error
            })
        }
    }
}

/// The words for an agent, or why they are refused.
fn message_of(text: &str) -> Result<&str, ApiError> {
    let text = text.trim();
    // A control letter is a key: Escape and Ctrl+C do more than write.
    let key = |letter: char| letter.is_control() && letter != '\n';
    if text.is_empty() || text.chars().count() > MESSAGE || text.contains(key) {
        return Err(ApiError::validation(format!(
            "Write up to {MESSAGE} letters, with no control characters."
        )));
    }
    Ok(text)
}

/// What the log keeps of the words: who has them can prove that these are the ones.
fn mark_of(text: &str) -> String {
    format!(
        "{} letters, sha256 {:x}",
        text.chars().count(),
        Sha256::digest(text.as_bytes())
    )
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/v1/terminals",
            get(list_terminals).post(start_terminal),
        )
        .route("/api/v1/terminals/machines", get(list_machines))
        .route("/api/v1/terminals/screen", get(read_terminal))
        .route("/api/v1/terminals/message", post(write_terminal))
        .route("/api/v1/terminals/answer", post(answer_terminal))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[tokio::test]
    async fn the_program_is_asked_and_its_refusal_is_told() {
        let file = std::env::temp_dir().join(format!("kepler-terminals-{}", uuid::Uuid::new_v4()));
        std::fs::write(
            &file,
            "#!/bin/sh\n[ \"$1\" = read ] && { echo '{\"error\":{\"message\":\"it is gone\"}}' >&2; exit 3; }\n\
             echo asked >> \"$0.asked\"\n\
             echo '{\"terminals\":[{\"address\":\"far/t1\",\"agent\":\"a\",\"where\":\"shop / 1\",\"cwd\":\"/shop\",\"status\":\"working\",\"turn\":4},{\"address\":\"t2\"}]}'\n",
        )
        .expect("program");
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).expect("mode");
        let program = file.to_str().expect("path");
        let found = list(program).await.expect("list");
        assert_eq!(found.len(), 1);
        assert_eq!(
            serde_json::to_value(&found[0]).expect("json"),
            serde_json::json!({"id": "far/t1", "name": null, "agent": "a", "place": "shop / 1", "folder": "/shop", "status": "working"})
        );
        let refused = run(program, &["read", "--", "far/t1"]).await;
        assert_eq!(refused.expect_err("refused").message, "it is gone");
        list(program).await.expect("the same list");
        let asked = file.with_extension("asked");
        assert_eq!(std::fs::read_to_string(&asked).expect("asked"), "asked\n");
        std::fs::remove_file(&asked).expect("clean");
        std::fs::remove_file(&file).expect("clean");
        assert!(ask_list(program).await.is_err());
    }
}
