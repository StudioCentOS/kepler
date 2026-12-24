//! The coding agents that already run in terminals of this machine, and of the machines it is joined to.
//!
//! `KEPLER_TERMINALS` names the program that keeps them (`hc`). Kepler asks it at every reading and keeps nothing.
//! What a terminal shows is private, so only the person who set the server up reads it, from the page or the app:
//! never an agent, and never a program with the token of a session. Nothing is typed into them from here.

use std::{
    path::Path,
    process::Stdio,
    sync::LazyLock,
    time::{Duration, Instant},
};

use axum::{
    extract::{Query, State},
    http::HeaderMap,
    routing::get,
    Json, Router,
};
use serde::{Deserialize, Serialize};
use tokio::{process::Command, sync::Mutex};
use utoipa::{IntoParams, ToSchema};

use crate::{error::ApiError, state::AppState};

const PATIENCE: Duration = Duration::from_secs(8);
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
    pub terminals: Vec<Terminal>,
}

#[derive(Debug, Deserialize, IntoParams)]
pub struct TerminalQuery {
    pub id: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct TerminalScreen {
    pub text: String,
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
        .map_err(|_| ApiError::provider("The program did not answer in time."))?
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

async fn ask_list(program: &str) -> Result<Vec<Terminal>, ApiError> {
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
    Ok(Json(TerminalScreen { text }))
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/terminals", get(list_terminals))
        .route("/api/v1/terminals/screen", get(read_terminal))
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
