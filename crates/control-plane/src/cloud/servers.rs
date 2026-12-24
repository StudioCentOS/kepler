//! The other servers. Their keys belong to another account of this machine (`kepler_host::keys`), and
//! `pkexec` asks the person for their password before a restart or a backup: an agent has the same account as
//! Kepler, and no password.

use std::path::Path as FsPath;
use std::process::{Output, Stdio};
use std::time::Duration;

use axum::{
    extract::{Path, State},
    http::HeaderMap,
    routing::{get, post},
    Json, Router,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use utoipa::ToSchema;

use super::signed_in;
use crate::{
    api::auth::is_agent, audit::audit_best_effort, audit::NewAudit, auth::AuthContext,
    error::ApiError, state::AppState,
};

const KEEPER: &str = "/usr/lib/kepler/kepler-keys";
const READ_TIMEOUT: Duration = Duration::from_secs(15);
/// The person has to find the window and write a password.
const ASK_TIMEOUT: Duration = Duration::from_secs(120);

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/cloud/servers", get(list_servers))
        .route(
            "/api/v1/cloud/servers/{server}/restart",
            post(restart_service),
        )
        .route("/api/v1/cloud/servers/{server}/backup", post(backup_server))
}

/// The program that keeps the keys, and what starts it. A test puts its own here.
#[derive(Debug, Clone)]
pub struct Keeper {
    pub program: String,
    pub started_by: Vec<String>,
}

impl Default for Keeper {
    fn default() -> Self {
        let started_by = [
            "pkexec",
            "--disable-internal-agent",
            "--user",
            "kepler-keys",
        ];
        Self {
            program: KEEPER.to_string(),
            started_by: started_by.map(str::to_string).to_vec(),
        }
    }
}

impl Keeper {
    async fn ask(&self, args: &[&str], limit: Duration) -> Result<Output, String> {
        let words: Vec<&str> = self
            .started_by
            .iter()
            .map(String::as_str)
            .chain([self.program.as_str()])
            .chain(args.iter().copied())
            .collect();
        let run = tokio::process::Command::new(words[0])
            .args(&words[1..])
            .stdin(Stdio::null())
            .kill_on_drop(true)
            .output();
        match tokio::time::timeout(limit, run).await {
            Ok(Ok(output)) => Ok(output),
            Ok(Err(error)) => Err(format!("The keys could not be asked: {error}")),
            Err(_) => Err("No answer in time.".to_string()),
        }
    }
}

fn why(output: &Output) -> String {
    let text = String::from_utf8_lossy(&output.stderr);
    let last = text.trim().lines().last().unwrap_or_default();
    match output.status.code() {
        // pkexec: 126 is a window closed by the person, 127 a password that was wrong or never asked.
        Some(126) => "Nobody gave the password, so nothing was done.".to_string(),
        Some(127) if text.contains("Not authorized") => {
            "The password was not accepted, so nothing was done.".to_string()
        }
        Some(127) => {
            "This needs your password on the computer Kepler runs on, and nothing there could ask for it.".to_string()
        }
        _ if last.is_empty() => "The server gave no answer.".to_string(),
        _ => last.chars().take(200).collect(),
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ServerService {
    pub name: String,
    pub running: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ServerBackup {
    pub made_at: Option<DateTime<Utc>>,
    /// When a copy was last restored and checked. It can be an older one than the newest.
    pub proven_at: Option<DateTime<Utc>>,
    pub newest_is_proven: bool,
    /// `make` or `prove`, when that step failed last.
    pub failed: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ServerReading {
    pub read_at: DateTime<Utc>,
    /// `ok`, `attention`, `unwell` or `unknown`.
    pub state: String,
    pub reasons: Vec<String>,
    pub disk_percent: Option<u8>,
    pub memory_percent: Option<u8>,
    pub firewall: Option<bool>,
    pub services: Vec<ServerService>,
    /// Null when that server has no backup set up, or an older `kepler-host`.
    pub backup: Option<ServerBackup>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct CloudServer {
    pub name: String,
    /// Null when the server did not answer; `problem` says why.
    pub reading: Option<ServerReading>,
    pub problem: Option<String>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct CloudServersResponse {
    /// Whether the account that keeps the keys is set up on this machine.
    pub installed: bool,
    pub problem: Option<String>,
    pub servers: Vec<CloudServer>,
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct RestartPayload {
    pub service: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ServiceRestarted {
    pub restarted: String,
    /// Read two seconds after the restart.
    pub running: Option<bool>,
    pub accepted: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct BackupStarted {
    /// The copy goes on by itself: the reading of the server says when it is made.
    pub accepted: bool,
}

/// The servers belong to the computer, not to one organization.
pub(super) async fn governor(
    state: &AppState,
    headers: &HeaderMap,
) -> Result<AuthContext, ApiError> {
    governs(signed_in(state, headers).await?)
}

/// The same for a change, which an agent never makes. It is told so whatever its role is.
pub(super) async fn person(state: &AppState, headers: &HeaderMap) -> Result<AuthContext, ApiError> {
    let context = signed_in(state, headers).await?;
    if is_agent(headers) {
        return Err(ApiError::forbidden("An agent asks: a person does it."));
    }
    governs(context)
}

fn governs(context: AuthContext) -> Result<AuthContext, ApiError> {
    if context.role.can_manage_members() {
        Ok(context)
    } else {
        Err(ApiError::forbidden(
            "Only an owner or an admin sees the servers and acts on them.",
        ))
    }
}

async fn read(keeper: &Keeper, name: String) -> CloudServer {
    let said = match keeper.ask(&["status", &name], READ_TIMEOUT).await {
        Ok(output) if output.status.success() => serde_json::from_slice(&output.stdout)
            .map_err(|_| "The server answered something else.".to_string()),
        Ok(output) => Err(why(&output)),
        Err(problem) => Err(problem),
    };
    let (reading, problem) = match said {
        Ok(reading) => (Some(reading), None),
        Err(problem) => (None, Some(problem)),
    };
    CloudServer {
        name,
        reading,
        problem,
    }
}

#[utoipa::path(
    get,
    path = "/api/v1/cloud/servers",
    tag = "cloud",
    summary = "The other servers and what each one says about itself",
    responses(
        (status = 200, description = "Servers", body = CloudServersResponse),
        (status = 401, description = "Missing or invalid session", body = crate::error::ApiError),
        (status = 403, description = "Needs owner or admin", body = crate::error::ApiError)
    )
)]
pub async fn list_servers(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<CloudServersResponse>, ApiError> {
    governor(&state, &headers).await?;
    let keeper = &state.cloud.keeper;
    let mut answer = CloudServersResponse {
        installed: FsPath::new(&keeper.program).is_file(),
        problem: None,
        servers: Vec::new(),
    };
    if !answer.installed {
        return Ok(Json(answer));
    }
    match keeper.ask(&["list"], READ_TIMEOUT).await {
        Ok(output) if output.status.success() => {
            let names = String::from_utf8_lossy(&output.stdout).to_string();
            let reads = names.lines().map(|name| read(keeper, name.to_string()));
            answer.servers = futures::future::join_all(reads).await;
        }
        Ok(output) => answer.problem = Some(why(&output)),
        Err(problem) => answer.problem = Some(problem),
    }
    Ok(Json(answer))
}

#[utoipa::path(
    post,
    path = "/api/v1/cloud/servers/{server}/restart",
    tag = "cloud",
    params(("server" = String, Path, description = "Server name")),
    summary = "Restart one listed service on a server, after the password of the person",
    request_body = RestartPayload,
    responses(
        (status = 200, description = "What is true after the restart", body = ServiceRestarted),
        (status = 401, description = "Missing or invalid session", body = crate::error::ApiError),
        (status = 403, description = "Needs owner or admin, never an agent", body = crate::error::ApiError),
        (status = 502, description = "Not done, with the reason", body = crate::error::ApiError)
    )
)]
pub async fn restart_service(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(server): Path<String>,
    Json(payload): Json<RestartPayload>,
) -> Result<Json<ServiceRestarted>, ApiError> {
    let args = ["restart", &server, &payload.service];
    let refused = "The server refused: this service is not in its list.";
    let done: Result<ServiceRestarted, ApiError> =
        act(&state, &headers, &server, &args, refused, |done| {
            json!({
                "service": payload.service,
                "running": done.ok().and_then(|done: &ServiceRestarted| done.running),
                "problem": done.err(),
            })
        })
        .await;
    done.map(Json)
}

#[utoipa::path(
    post,
    path = "/api/v1/cloud/servers/{server}/backup",
    tag = "cloud",
    params(("server" = String, Path, description = "Server name")),
    summary = "Start a new copy of a server, after the password of the person",
    responses(
        (status = 200, description = "Whether the copy started", body = BackupStarted),
        (status = 401, description = "Missing or invalid session", body = crate::error::ApiError),
        (status = 403, description = "Needs owner or admin, never an agent", body = crate::error::ApiError),
        (status = 502, description = "Not done, with the reason", body = crate::error::ApiError)
    )
)]
pub async fn backup_server(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(server): Path<String>,
) -> Result<Json<BackupStarted>, ApiError> {
    let args = ["backup", &server];
    let refused = "The server refused: no backup is set up there.";
    let done: Result<BackupStarted, ApiError> =
        act(&state, &headers, &server, &args, refused, |done| {
            json!({
                "accepted": done.ok().map(|done: &BackupStarted| done.accepted),
                "problem": done.err(),
            })
        })
        .await;
    done.map(Json)
}

/// One order that changes a server: a person who governs asks it, and how it ended is written down.
async fn act<T: serde::de::DeserializeOwned>(
    state: &AppState,
    headers: &HeaderMap,
    server: &str,
    args: &[&str],
    refused: &str,
    details: impl FnOnce(Result<&T, &String>) -> serde_json::Value,
) -> Result<T, ApiError> {
    let context = person(state, headers).await?;
    let done = match state.cloud.keeper.ask(args, ASK_TIMEOUT).await {
        Ok(output) if output.status.success() => serde_json::from_slice::<T>(&output.stdout)
            .map_err(|_| "The server answered something else.".to_string()),
        Ok(output) if output.status.code() == Some(3) => Err(refused.to_string()),
        Ok(output) => Err(why(&output)),
        Err(problem) => Err(problem),
    };
    audit_best_effort(
        &state.db,
        context.organization.id,
        NewAudit {
            actor_user_id: Some(context.user.id),
            actor_email: context.user.email.clone(),
            actor_role: context.role.as_str().to_string(),
            action: format!("cloud:server:{}", args[0]),
            resource_type: "cloud_server".to_string(),
            resource_id: Some(server.to_string()),
            outcome: if done.is_ok() { "success" } else { "error" },
            details: details(done.as_ref()).to_string(),
        },
    )
    .await;
    done.map_err(ApiError::provider)
}
