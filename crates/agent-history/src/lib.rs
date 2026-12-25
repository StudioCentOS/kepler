//! What coding agents did, read from the transcripts they already write.
//!
//! [`scan`] reads what is new on one machine, line by line, and [`store`] puts the machines together in a folder of
//! the owner. A text leaves the machine only when its folder is one the owner named and the secret filter has
//! read it; every other session gives numbers alone.

mod claude;
mod ledger;
mod opencode;
pub mod report;
mod scan;
pub mod score;
mod shell;
pub mod store;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub use scan::{scan, Cursors, Fresh, Order, Policy};

/// What an event says. The names are the ones on disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// A message of another agent arrived.
    Received,
    /// This agent wrote to another one.
    Sent,
    /// Words with no sender on them, typed or passed when the session began.
    Prompt,
    /// A turn ended. `seconds` says how long it was.
    Turn,
    Commit,
    ToolError,
    /// The session runs in the terminal `from`.
    Terminal,
    /// A request of the owner is in another state: `what` is `open` or `closed`, `to` who has it.
    Request,
    /// The owner gave a vote to `to`: `what` is the number.
    Vote,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Event {
    /// The same record read twice has the same id.
    pub id: String,
    pub at: DateTime<Utc>,
    pub kind: Kind,
    pub machine: String,
    pub session: String,
    /// The last part of the folder the session works in.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub project: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
    /// Without it, there are numbers alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub letters: Option<usize>,
    /// The terminal the words name as their sender, when they came without the tag.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signed: Option<String>,
    /// Stands for the words, so the two ends of a message are known to be one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mark: Option<String>,
    /// Stands for how the words begin, so what a program repeats is not taken for a person.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opening: Option<String>,
    /// The first words of its session, which whoever started it may have passed.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub first: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seconds: Option<u64>,
    /// The tool that failed, or the commit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub what: Option<String>,
}

pub(crate) fn digest(parts: &[&str]) -> String {
    let mut hash = Sha256::new();
    for part in parts {
        hash.update(part.as_bytes());
        hash.update([0]);
    }
    format!("{:x}", hash.finalize())[..16].to_string()
}

/// The words with their spaces made even: a terminal wraps and trims what is pasted in it.
pub(crate) fn mark_of(text: &str) -> String {
    digest(&[&text.split_whitespace().collect::<Vec<_>>().join(" ")])
}

pub(crate) fn opening_of(text: &str) -> String {
    let even = text.split_whitespace().collect::<Vec<_>>().join(" ");
    digest(&["opening", &even.chars().take(60).collect::<String>()])
}

/// `t7` on this machine is `machine/t7`; an address that names its machine stays.
pub(crate) fn address(machine: &str, name: &str) -> String {
    if name.contains('/') {
        name.to_string()
    } else {
        format!("{machine}/{name}")
    }
}
