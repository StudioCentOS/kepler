//! How an agent did, measured the same way for each one, the orchestrator too. Every number comes with the events it is
//! made of, and what was not measured is `None`: a zero is a thing that was looked for and not found.

use std::collections::{BTreeMap, BTreeSet};

use chrono::{DateTime, Utc};
use serde::Serialize;

use crate::{
    report::{Author, History},
    Kind,
};

/// The most events shown under one number. The number counts all of them.
const SHOWN: usize = 200;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Evidence {
    pub id: String,
    pub at: DateTime<Utc>,
    /// The other agent, the tool or the request.
    pub about: Option<String>,
    pub text: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Measure {
    pub value: Option<f64>,
    pub events: Vec<Evidence>,
}

impl Measure {
    fn count(mut events: Vec<Evidence>) -> Self {
        let value = Some(events.len() as f64);
        events.sort_by(|a, b| b.at.cmp(&a.at));
        events.truncate(SHOWN);
        Self { value, events }
    }

    fn middle(mut numbers: Vec<f64>, events: Vec<Evidence>) -> Self {
        numbers.sort_by(f64::total_cmp);
        let half = numbers.len() / 2;
        let value = match numbers.len() {
            0 => None,
            even if even % 2 == 0 => Some((numbers[half - 1] + numbers[half]) / 2.0),
            _ => Some(numbers[half]),
        };
        let value_only = Self::count(events);
        Self {
            value,
            ..value_only
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Score {
    pub agent: String,
    pub orders: Measure,
    pub closed: Measure,
    pub reopened: Measure,
    /// Seconds from the request to its proof, the one in the middle.
    pub proof: Measure,
    pub unanswered: Measure,
    pub errors: Measure,
    /// The vote in the middle of those the owner gave.
    pub votes: Measure,
}

/// Every agent seen between two moments. `read` are the machines that were read, `leads` the agents whose messages are
/// orders.
pub fn scores(
    history: &History,
    (from, to): (DateTime<Utc>, DateTime<Utc>),
    read: &BTreeSet<String>,
    leads: &[String],
) -> Vec<Score> {
    let inside = |at: DateTime<Utc>| at >= from && at < to;
    let mut agents: BTreeSet<&String> = BTreeSet::new();
    agents.extend(
        history
            .work
            .iter()
            .filter(|(_, e)| inside(e.at))
            .map(|(who, _)| who),
    );
    agents.extend(history.words.iter().filter(|w| inside(w.at)).map(|w| &w.to));
    for message in history.messages.iter().filter(|m| inside(m.at)) {
        agents.extend(message.from.iter().chain(&message.to));
    }
    let requests = requests(history);
    agents
        .into_iter()
        .map(|agent| {
            // What happens where nobody reads is not zero.
            let known = agent
                .split('/')
                .next()
                .is_some_and(|machine| read.contains(machine));
            let only = |measure: Measure| if known { measure } else { Measure::default() };
            let mine = |kind| {
                let mine = history.work.iter().filter(move |(who, _)| who == agent);
                mine.map(|(_, e)| e)
                    .filter(move |e| e.kind == kind && inside(e.at))
            };
            let told = history
                .messages
                .iter()
                .filter(|m| m.to.as_ref() == Some(agent) && inside(m.at));
            let told: Vec<_> = told.collect();
            let evidence = |m: &&crate::report::Message| Evidence {
                id: m.id.clone(),
                at: m.at,
                about: m.from.clone(),
                text: m.text.clone(),
            };
            let ordered = told
                .iter()
                .filter(|m| m.from.as_ref().is_some_and(|f| leads.contains(f)));
            let mut orders: Vec<_> = ordered.map(evidence).collect();
            let asked = history.words.iter().filter(|w| w.author == Author::Person);
            let asked = asked.filter(|w| w.to == *agent && inside(w.at));
            orders.extend(asked.map(|w| Evidence {
                id: w.id.clone(),
                at: w.at,
                about: None,
                text: w.text.clone(),
            }));
            let silent = told
                .iter()
                .filter(|m| m.answered_by.is_none() && m.from.is_some());

            // An agent that is on no request was not measured by them.
            let of = requests.get(agent.as_str());
            let changes = |name: &str| -> Vec<&Change> {
                let all = of.into_iter().flatten();
                all.filter(|c| c.name == name && inside(c.shown.at))
                    .collect()
            };
            let shown = |all: &[&Change]| all.iter().map(|c| c.shown.clone()).collect::<Vec<_>>();
            let (closed, reopened) = (changes("closed"), changes("reopened"));
            let times = closed.iter().filter_map(|c| c.seconds).collect();
            let on = |measure: Measure| {
                if of.is_some() {
                    measure
                } else {
                    Measure::default()
                }
            };

            let errors = mine(Kind::ToolError).map(|e| Evidence {
                id: e.id.clone(),
                at: e.at,
                about: e.what.clone(),
                text: None,
            });
            let votes: Vec<_> = mine(Kind::Vote).collect();
            let given = votes
                .iter()
                .filter_map(|e| e.what.as_deref()?.parse().ok())
                .collect();
            let votes = votes.iter().map(|e| Evidence {
                id: e.id.clone(),
                at: e.at,
                about: e.what.clone(),
                text: None,
            });
            Score {
                agent: agent.clone(),
                orders: only(Measure::count(orders)),
                proof: on(Measure::middle(times, shown(&closed))),
                closed: on(Measure::count(shown(&closed))),
                reopened: on(Measure::count(shown(&reopened))),
                unanswered: only(Measure::count(silent.map(evidence).collect())),
                errors: only(Measure::count(errors.collect())),
                votes: Measure::middle(given, votes.collect()),
            }
        })
        .collect()
}

struct Change {
    name: &'static str,
    shown: Evidence,
    seconds: Option<f64>,
}

/// What happened to the requests of each agent.
fn requests(history: &History) -> BTreeMap<&str, Vec<Change>> {
    let mut states: BTreeMap<&str, Vec<(&String, &crate::Event)>> = BTreeMap::new();
    for (who, event) in history
        .work
        .iter()
        .filter(|(_, event)| event.kind == Kind::Request)
    {
        states.entry(&event.session).or_default().push((who, event));
    }
    let mut found: BTreeMap<&str, Vec<Change>> = BTreeMap::new();
    for mut steps in states.into_values() {
        steps.sort_by_key(|(_, event)| event.at);
        let mut before: Option<&str> = None;
        for (who, event) in steps {
            let now = event.what.as_deref();
            let name = match (before, now) {
                (Some("closed"), Some("open")) => "reopened",
                (Some("closed"), _) => "same",
                (_, Some("closed")) => "closed",
                _ => "open",
            };
            before = now;
            found.entry(who).or_default().push(Change {
                name,
                seconds: event.seconds.map(|seconds| seconds as f64),
                shown: Evidence {
                    id: event.id.clone(),
                    at: event.at,
                    about: Some(event.session.clone()),
                    text: event.text.clone(),
                },
            });
        }
    }
    found
}
