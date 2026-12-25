//! What the agents did and wrote to each other, for the Agents page (decision 0051).
//!
//! `KEPLER_HISTORY` names the folder of the owner. The server reads what is new every few minutes and answers from the
//! files: nothing of it is in the database, and only the person who set the server up sees it.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, Mutex},
    time::{Duration, SystemTime},
};

use axum::{
    extract::{Query, State},
    http::HeaderMap,
    routing::get,
    Json, Router,
};
use chrono::{DateTime, Utc};
use kepler_agent_history::{
    report::{Author, History},
    score::{self, Evidence, Measure},
    store::Store,
};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

use crate::{error::ApiError, state::AppState, terminals::for_the_owner};

const SETTING: &str = "KEPLER_HISTORY";
const EVERY: Duration = Duration::from_secs(300);
/// The most messages of one answer.
const MOST: usize = 3_000;

#[derive(Debug, Deserialize, IntoParams)]
pub struct HistoryQuery {
    /// From this moment. The page asks for a day of the person, wherever they are.
    pub from: DateTime<Utc>,
    /// To this one, which is not in it.
    pub to: DateTime<Utc>,
}

/// An agent and how it did, the same measures for each one. A number that is not there was not measured.
#[derive(Debug, Serialize, ToSchema)]
pub struct HistoryAgent {
    /// Its terminal, or its session where the terminal is not known.
    pub id: String,
    /// The projects it was in.
    pub projects: Vec<String>,
    /// Whether its messages are orders.
    pub lead: bool,
    pub orders: HistoryMeasure,
    pub closed: HistoryMeasure,
    pub reopened: HistoryMeasure,
    /// Seconds from a request to its proof, the one in the middle.
    pub proof: HistoryMeasure,
    pub unanswered: HistoryMeasure,
    pub errors: HistoryMeasure,
    /// The vote in the middle of those the owner gave.
    pub votes: HistoryMeasure,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct HistoryMeasure {
    pub value: Option<f64>,
    /// What it is made of, the last ones first.
    pub events: Vec<HistoryEvidence>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct HistoryEvidence {
    pub id: String,
    pub at: DateTime<Utc>,
    /// The other agent, the tool, the request or the vote.
    pub about: Option<String>,
    pub text: Option<String>,
}

impl From<Measure> for HistoryMeasure {
    fn from(measure: Measure) -> Self {
        let shown = |event: Evidence| HistoryEvidence {
            id: event.id,
            at: event.at,
            about: event.about,
            text: event.text,
        };
        Self {
            value: measure.value,
            events: measure.events.into_iter().map(shown).collect(),
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct HistoryMessage {
    pub id: String,
    pub at: DateTime<Utc>,
    /// The agent that wrote it. `None` when it is not known, or when a person did.
    pub from: Option<String>,
    pub to: Option<String>,
    /// Who wrote words with no sender: `person`, or `unknown`.
    pub author: Option<&'static str>,
    pub project: String,
    /// `None` where numbers alone are kept.
    pub text: Option<String>,
    pub letters: Option<usize>,
    /// Whether it was seen where it arrived.
    pub arrived: bool,
    /// Seconds to the first message back, when there is one.
    #[serde(rename = "answeredAfter")]
    pub answered_after: Option<i64>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct HistoryMachine {
    pub name: String,
    /// The last time all of it was read.
    #[serde(rename = "readAt")]
    pub read_at: Option<DateTime<Utc>>,
    /// Whether something there was not read, so its numbers are not measured.
    pub partial: bool,
}

#[derive(Debug, Default, Serialize, ToSchema)]
pub struct HistoryResponse {
    /// Whether this Kepler keeps a history for who asks.
    pub available: bool,
    /// The name of this machine in the ids.
    pub here: String,
    pub machines: Vec<HistoryMachine>,
    pub agents: Vec<HistoryAgent>,
    pub messages: Vec<HistoryMessage>,
    /// Whether there were more than one answer holds.
    pub cut: bool,
}

/// What was read, and the change of the file it was read from.
type Kept = Option<(PathBuf, SystemTime, Arc<History>)>;

fn history(folder: &Path) -> anyhow::Result<Arc<History>> {
    static LAST: LazyLock<Mutex<Kept>> = LazyLock::new(Mutex::default);
    let changed = std::fs::metadata(folder.join("events.jsonl"))
        .and_then(|file| file.modified())
        .unwrap_or(SystemTime::UNIX_EPOCH);
    let mut last = LAST.lock().unwrap_or_else(|broken| broken.into_inner());
    if let Some((of, when, history)) = last.as_ref() {
        if of == folder && *when == changed {
            return Ok(history.clone());
        }
    }
    let history = Arc::new(Store::open(folder)?.history()?);
    *last = Some((folder.to_path_buf(), changed, history.clone()));
    Ok(history)
}

/// The conversations of the agents between two moments, and how each agent did.
#[utoipa::path(
    get,
    path = "/api/v1/terminals/history",
    tag = "terminals",
    params(HistoryQuery),
    responses(
        (status = 200, description = "What is kept of those hours", body = HistoryResponse),
        (status = 401, description = "Not signed in"),
        (status = 422, description = "The end is not after the beginning, or it is more than 31 days"),
        (status = 503, description = "The history was not read"),
    ),
    security(("bearer_token" = []))
)]
pub async fn agent_history(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<HistoryQuery>,
) -> Result<Json<HistoryResponse>, ApiError> {
    let Some(folder) = for_the_owner(&state, &headers, SETTING).await? else {
        return Ok(Json(HistoryResponse::default()));
    };
    let long = query.to - query.from;
    if long <= chrono::TimeDelta::zero() || long > chrono::TimeDelta::days(31) {
        return Err(ApiError::validation("Ask for one to 31 days."));
    }
    let read = tokio::task::spawn_blocking(move || answer(Path::new(&folder), &query)).await;
    match read {
        Ok(Ok(answer)) => Ok(Json(answer)),
        // Its own words may quote what it read, or say where the folder is.
        Ok(Err(_)) | Err(_) => Err(ApiError::provider("The history was not read.")),
    }
}

fn answer(folder: &Path, query: &HistoryQuery) -> anyhow::Result<HistoryResponse> {
    let store = Store::open(folder)?;
    let (settings, state) = (store.settings()?, store.state()?);
    let history = history(folder)?;
    let inside = |at: DateTime<Utc>| at >= query.from && at < query.to;

    let mut messages: Vec<HistoryMessage> = history
        .messages
        .iter()
        .filter(|message| inside(message.at))
        .map(|message| HistoryMessage {
            id: message.id.clone(),
            at: message.at,
            from: message.from.clone(),
            to: message.to.clone(),
            author: None,
            project: message.project.clone(),
            text: message.text.clone(),
            letters: message.letters,
            arrived: message.arrived,
            answered_after: message.answered_after,
        })
        .collect();
    let said = history.words.iter().filter(|words| inside(words.at));
    messages.extend(said.filter_map(|words| {
        let author = match words.author {
            Author::Person => "person",
            Author::Unknown => "unknown",
            Author::Program => return None,
        };
        Some(HistoryMessage {
            id: words.id.clone(),
            at: words.at,
            from: None,
            to: Some(words.to.clone()),
            author: Some(author),
            project: words.project.clone(),
            text: words.text.clone(),
            letters: words.letters,
            arrived: true,
            answered_after: None,
        })
    }));
    messages.sort_by(|a, b| (a.at, &a.id).cmp(&(b.at, &b.id)));
    let cut = messages.len() > MOST;
    // The last ones: the first are found by asking for fewer hours.
    messages.drain(..messages.len().saturating_sub(MOST));

    let mut projects: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    let did = history.work.iter().filter(|(_, event)| inside(event.at));
    let did = did.map(|(who, event)| (who.as_str(), event.project.as_str()));
    let told = messages.iter().filter_map(|message| {
        let here = if message.arrived {
            &message.to
        } else {
            &message.from
        };
        Some((here.as_deref()?, message.project.as_str()))
    });
    for (who, project) in did.chain(told).filter(|(_, project)| !project.is_empty()) {
        projects.entry(who).or_default().insert(project);
    }
    let read: BTreeSet<String> = state
        .machines
        .iter()
        .filter(|(_, read)| read.at.is_some())
        .map(|(name, _)| name.clone())
        .collect();
    let scores = score::scores(&history, (query.from, query.to), &read, &settings.leads);
    let agents = scores.into_iter().map(|score| HistoryAgent {
        projects: projects
            .get(score.agent.as_str())
            .into_iter()
            .flatten()
            .map(|project| project.to_string())
            .collect(),
        lead: settings.leads.contains(&score.agent),
        id: score.agent,
        orders: score.orders.into(),
        closed: score.closed.into(),
        reopened: score.reopened.into(),
        proof: score.proof.into(),
        unanswered: score.unanswered.into(),
        errors: score.errors.into(),
        votes: score.votes.into(),
    });
    Ok(HistoryResponse {
        available: true,
        here: settings.machine,
        agents: agents.collect(),
        machines: state
            .machines
            .into_iter()
            .map(|(name, read)| HistoryMachine {
                name,
                read_at: read.at,
                partial: !read.problems.is_empty(),
            })
            .collect(),
        messages,
        cut,
    })
}

/// Reads what is new now and then every few minutes, for as long as the server runs. Without the setting it ends.
pub async fn keep() {
    let folder = std::env::var(SETTING).unwrap_or_default();
    let Some(home) = std::env::var_os("HOME").filter(|_| !folder.trim().is_empty()) else {
        return;
    };
    loop {
        let (folder, home) = (folder.clone(), home.clone());
        let read = tokio::task::spawn_blocking(move || {
            Store::open(Path::new(&folder))?.collect(Path::new(&home))
        });
        if !matches!(read.await, Ok(Ok(_))) {
            tracing::warn!("the history of the agents was not read");
        }
        tokio::time::sleep(EVERY).await;
    }
}

pub fn router() -> Router<AppState> {
    Router::new().route("/api/v1/terminals/history", get(agent_history))
}
