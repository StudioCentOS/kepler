//! The files where the owner writes what was asked, and the votes given. They are read as they are, never changed.

use std::{collections::BTreeMap, path::PathBuf};

use anyhow::{Context, Result};
use chrono::{DateTime, NaiveDate, NaiveTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{digest, Event, Kind};

/// Requests: `{"items": {"<id>": {"text", "owner", "state", "when", "changed", "proof", "project"}}}`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Requests {
    pub file: PathBuf,
    /// The states that mean closed with a proof.
    pub closed: Vec<String>,
}

/// Votes: one JSON object a line. The names of its fields are the owner's.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Votes {
    pub file: PathBuf,
    /// The field with the agent. A line without it is of no agent, and nobody guesses whose it is.
    pub agent: String,
    pub vote: String,
    pub day: String,
    pub id: String,
}

#[derive(Deserialize)]
struct Ledger {
    items: BTreeMap<String, Row>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Row {
    text: String,
    owner: String,
    state: String,
    when: String,
    changed: String,
    proof: String,
    project: String,
}

fn blank(machine: &str, id: String, at: DateTime<Utc>, kind: Kind, of: &str) -> Event {
    Event {
        id,
        at,
        kind,
        machine: machine.to_string(),
        session: of.to_string(),
        project: String::new(),
        from: None,
        to: None,
        signed: None,
        text: None,
        letters: None,
        mark: None,
        opening: None,
        first: false,
        seconds: None,
        what: None,
    }
}

/// Each request in the state it is in now. A change is a new event, so a request that opens again is seen.
pub(crate) fn requests(machine: &str, from: &Requests) -> Result<Vec<Event>> {
    let text = std::fs::read(&from.file).context("the requests were not read")?;
    let ledger: Ledger =
        serde_json::from_slice(&text).context("the requests have a shape that is not known")?;
    let mut events = Vec::new();
    for (key, row) in ledger.items {
        let Ok(asked) = row.when.parse::<DateTime<Utc>>() else {
            continue;
        };
        let changed = row.changed.parse::<DateTime<Utc>>().ok();
        let id = digest(&["request", &key, &row.state, &row.changed]);
        let mut event = blank(machine, id, changed.unwrap_or(asked), Kind::Request, &key);
        // Closed is a word of the owner's file and a proof: one without the other is still open.
        let closed = from.closed.contains(&row.state) && !row.proof.trim().is_empty();
        event.what = Some(if closed { "closed" } else { "open" }.to_string());
        event.seconds = changed
            .filter(|_| closed)
            .and_then(|at| u64::try_from((at - asked).num_seconds()).ok());
        event.to = Some(row.owner.trim().to_string()).filter(|owner| !owner.is_empty());
        event.project = row.project;
        event.text = Some(row.text);
        events.push(event);
    }
    Ok(events)
}

pub(crate) fn votes(machine: &str, from: &Votes) -> Result<Vec<Event>> {
    let text = std::fs::read_to_string(&from.file).context("the votes were not read")?;
    let mut events = Vec::new();
    for line in text.lines() {
        let Ok(row) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let (Some(agent), Some(vote)) = (row[&from.agent].as_str(), row[&from.vote].as_f64())
        else {
            continue;
        };
        let Some(day) = row[&from.day]
            .as_str()
            .and_then(|day| day.parse::<NaiveDate>().ok())
        else {
            continue;
        };
        let at = day
            .and_time(NaiveTime::from_hms_opt(12, 0, 0).unwrap_or_default())
            .and_utc();
        let key = row[&from.id].to_string();
        let id = digest(&["vote", &key, &day.to_string(), agent]);
        let mut event = blank(machine, id, at, Kind::Vote, &key);
        event.to = Some(agent.to_string());
        event.what = Some(vote.to_string());
        events.push(event);
    }
    Ok(events)
}
