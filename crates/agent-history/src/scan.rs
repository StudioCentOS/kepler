//! One reading of one machine: from where the last one ended to now.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

use chrono::{DateTime, Utc};
use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::{claude, mark_of, opencode, opening_of, Event, Kind};

/// The most letters kept of one text.
const TEXT: usize = 8_000;

/// Whose words may be kept. Nothing named means that every session gives numbers alone.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct Policy {
    /// The folders whose sessions keep their words. `~` is the home of the machine.
    pub text: Vec<String>,
    /// A folder with one of these words in it gives numbers alone, also inside the ones above.
    pub private: Vec<String>,
    /// A message with one of these words in it gives numbers alone.
    pub private_words: Vec<String>,
    /// How a message begins when it arrives without the name of its sender: each has one group, the terminal.
    pub signatures: Vec<String>,
}

impl Policy {
    fn allows(&self, home: &Path, folder: &str) -> bool {
        let low = folder.to_lowercase();
        let inside = |root: &String| {
            let root = match root.strip_prefix("~") {
                Some(rest) => home.join(rest.trim_start_matches('/')),
                None => root.into(),
            };
            Path::new(folder).starts_with(root)
        };
        !holds(&low, &self.private) && self.text.iter().any(inside)
    }
}

impl Policy {
    /// Whether a project has one of the words that close a folder.
    pub(crate) fn closes(&self, project: &str) -> bool {
        holds(&project.to_lowercase(), &self.private)
    }

    /// The words with no secret in them, or nothing when one of the private words is there.
    pub(crate) fn clean(&self, words: &str) -> Option<String> {
        if holds(&words.to_lowercase(), &self.private_words) {
            return None;
        }
        // The filter reads all of it: a key cut in two is no longer known as one.
        let safe = kepler_secret_filter::redact_secrets(words);
        Some(safe.chars().take(TEXT).collect())
    }
}

fn holds(low: &str, words: &[String]) -> bool {
    let named = |word: &String| !word.trim().is_empty() && low.contains(&word.to_lowercase());
    words.iter().any(named)
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Order {
    pub machine: String,
    #[serde(default)]
    pub policy: Policy,
    #[serde(default)]
    pub cursors: Cursors,
}

/// Where each source was left, with what a later line needs to be understood.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Cursors {
    pub files: BTreeMap<String, FileCursor>,
    /// The last change read of the other program, in milliseconds.
    pub rows: i64,
    /// When the person last wrote in each of its sessions, in milliseconds.
    pub asked: BTreeMap<String, i64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FileCursor {
    pub at: u64,
    pub folder: String,
    pub begun: bool,
    /// Commits asked and not yet answered, by the id of the call.
    pub commits: BTreeSet<String>,
    /// The tools called and not yet answered.
    pub tools: BTreeMap<String, String>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Fresh {
    pub events: Vec<Event>,
    pub cursors: Cursors,
    /// The sessions that worked in a folder whose words are not kept.
    pub closed: BTreeSet<String>,
    /// What could not be read. Its numbers are unknown, not zero.
    pub problems: Vec<String>,
}

/// Reads what is new under `home`.
pub fn scan(home: &Path, order: Order) -> Fresh {
    let mut fresh = Fresh {
        cursors: order.cursors,
        ..Fresh::default()
    };
    let signatures = order.policy.signatures.iter();
    let maker = Maker {
        signatures: signatures
            .filter_map(|rule| match Regex::new(rule) {
                Ok(rule) => Some(rule),
                Err(_) => {
                    fresh.problems.push("a signature is not a pattern".into());
                    None
                }
            })
            .collect(),
        home,
        machine: &order.machine,
        policy: &order.policy,
    };
    claude::read(&maker, &mut fresh);
    opencode::read(&maker, &mut fresh);
    fresh
}

/// Makes the events, so that no reader can forget the filter.
pub(crate) struct Maker<'a> {
    pub home: &'a Path,
    pub machine: &'a str,
    pub policy: &'a Policy,
    pub signatures: Vec<Regex>,
}

impl Maker<'_> {
    pub fn event(&self, id: String, at: DateTime<Utc>, kind: Kind, place: (&str, &str)) -> Event {
        let (session, folder) = place;
        let project = Path::new(folder)
            .file_name()
            .map(|name| name.to_string_lossy());
        Event {
            id,
            at,
            kind,
            machine: self.machine.to_string(),
            session: session.to_string(),
            project: project.unwrap_or_default().into_owned(),
            from: None,
            to: None,
            text: None,
            letters: None,
            signed: None,
            mark: None,
            opening: None,
            first: false,
            seconds: None,
            what: None,
        }
    }

    pub fn allows(&self, folder: &str) -> bool {
        self.policy.allows(self.home, folder)
    }

    /// Puts the words in: the numbers always, the text only where it may be kept, and never before the filter.
    pub fn say(&self, event: &mut Event, folder: &str, words: &str) {
        if event.kind == Kind::Prompt {
            let mut found = self
                .signatures
                .iter()
                .filter_map(|rule| rule.captures(words));
            let name = found.next().and_then(|found| found.get(1));
            event.signed = name.map(|name| name.as_str().chars().take(80).collect());
        }
        event.letters = Some(words.chars().count());
        event.mark = Some(mark_of(words));
        event.opening = Some(opening_of(words));
        if self.allows(folder) {
            event.text = self.policy.clean(words);
        }
    }
}
