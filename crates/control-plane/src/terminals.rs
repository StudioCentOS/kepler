//! The coding agents that already run in terminals of this machine, and of the machines it is joined to.
//!
//! `KEPLER_TERMINALS` names the program that keeps them (`hc`). Kepler asks it at every reading and keeps nothing.
//! What a terminal shows is private, so only the person who set the server up reads it, from the page or the app:
//! never an agent, and never a program with the token of a session. Nothing is typed into them from here.

use std::{path::Path, process::Stdio, time::Duration};

use axum::{
    extract::{Query, State},
    http::HeaderMap,
    routing::get,
    Json, Router,
};
use serde::{Deserialize, Serialize};
use tokio::process::Command;
use utoipa::{IntoParams, ToSchema};

use crate::{error::ApiError, state::AppState};

const PATIENCE: Duration = Duration::from_secs(8);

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

fn program() -> Option<String> {
    std::env::var("KEPLER_TERMINALS")
        .ok()
        .filter(|program| !program.trim().is_empty())
}

/// What the program prints, or what it says when it refuses.
async fn run(program: &str, args: &[&str]) -> Result<String, ApiError> {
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
        .map_err(|_| ApiError::provider("The terminals did not answer in time."))?
        .map_err(|error| {
            tracing::warn!(%error, "the program that keeps the terminals did not start");
            ApiError::provider("The program that keeps the terminals did not start.")
        })?;
    if output.status.success() {
        return Ok(String::from_utf8_lossy(&output.stdout).into_owned());
    }
    let why = String::from_utf8_lossy(&output.stderr);
    let why = why.trim();
    Err(ApiError::conflict(if why.is_empty() {
        "The terminal refused.".to_string()
    } else {
        why.chars().take(400).collect()
    }))
}

/// What `hc ls --json` prints.
#[derive(Deserialize)]
struct Listed {
    terminals: Vec<Terminal>,
}

async fn list(program: &str) -> Result<Vec<Terminal>, ApiError> {
    let printed = run(program, &["ls", "--json"]).await?;
    let all: Listed = serde_json::from_str(&printed).map_err(ApiError::internal)?;
    // A shell with nobody in it is not an agent.
    Ok(all
        .terminals
        .into_iter()
        .filter(|t| t.agent.is_some())
        .collect())
}

/// The program and the terminal, only when it is one of those listed: an address is never an option.
async fn opened(state: &AppState, headers: &HeaderMap, id: &str) -> Result<String, ApiError> {
    crate::api::guards::require_auth_context(state, headers).await?;
    let program = match program() {
        Some(program) if crate::library::hosts(state, headers).await => program,
        _ => return Err(ApiError::not_found("No such terminal.")),
    };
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
    crate::api::guards::require_auth_context(&state, &headers).await?;
    let terminals = match program() {
        Some(program) if crate::library::hosts(&state, &headers).await => {
            Some(list(&program).await?)
        }
        _ => None,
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
            "#!/bin/sh\n[ \"$1\" = read ] && { echo 'it is gone' >&2; exit 3; }\n\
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
        assert!(format!("{:?}", refused.expect_err("refused")).contains("it is gone"));
        std::fs::remove_file(&file).expect("clean");
        assert!(list(program).await.is_err());
    }
}
