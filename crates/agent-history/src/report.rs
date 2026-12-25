//! What the events say together: who is who, and which messages went between them.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use chrono::{DateTime, TimeDelta, Utc};
use serde::Serialize;

use crate::{Event, Kind};

/// How often the same beginning comes before it is a program that writes it.
const REPEATED: usize = 3;

/// Which terminal each session is, and which other names it goes by.
pub struct People {
    /// `machine/session` to its terminal.
    sessions: HashMap<String, String>,
    aliases: HashMap<String, String>,
}

fn key(event: &Event) -> String {
    format!("{}/{}", event.machine, event.session)
}

impl People {
    pub fn of(events: &[Event]) -> Self {
        let (mut sessions, mut moved) = (HashMap::new(), Vec::new());
        for event in events.iter().filter(|event| event.kind == Kind::Terminal) {
            if let Some(from) = &event.from {
                // A session that goes on in another terminal is still the same agent.
                match sessions.insert(key(event), from.clone()) {
                    Some(old) if old != *from => moved.push((old, key(event))),
                    _ => {}
                }
            }
        }
        // The two ends of a message have the same words: each end names the other.
        let mut arrived: HashMap<&str, Vec<&Event>> = HashMap::new();
        for event in events {
            if matches!(event.kind, Kind::Received | Kind::Prompt) {
                if let Some(mark) = &event.mark {
                    arrived.entry(mark).or_default().push(event);
                }
            }
        }
        let mut wrote: HashMap<&str, Vec<&Event>> = HashMap::new();
        for sent in events.iter().filter(|event| event.kind == Kind::Sent) {
            if let Some(mark) = &sent.mark {
                wrote.entry(mark).or_default().push(sent);
            }
        }
        let mut votes: BTreeMap<String, BTreeMap<String, usize>> = BTreeMap::new();
        let mut vote = |of: &Event, name: &String| {
            // A terminal is on the machine its name says, so it is never a session of another one.
            if name.split('/').next() == Some(of.machine.as_str()) {
                *votes
                    .entry(key(of))
                    .or_default()
                    .entry(name.clone())
                    .or_default() += 1;
            }
        };
        for (mark, sents) in wrote {
            // The same words of two agents do not say which is which.
            let one_sender = sents.iter().all(|sent| key(sent) == key(sents[0]));
            let ends = arrived.get(mark).into_iter().flatten();
            let ends: Vec<_> = ends
                .filter(|end| sents.iter().any(|sent| near(sent, end)))
                .collect();
            if one_sender {
                for from in ends.iter().filter_map(|end| end.from.as_ref()) {
                    vote(sents[0], from);
                }
            }
            // One address on a machine and one arrival there are the same agent.
            for end in &ends {
                let on = |place: &str| place.split('/').next() == Some(end.machine.as_str());
                let to: BTreeSet<_> = sents.iter().filter_map(|sent| sent.to.as_ref()).collect();
                let to: Vec<_> = to.into_iter().filter(|to| on(to)).collect();
                let here = ends.iter().filter(|other| other.machine == end.machine);
                let here: BTreeSet<_> = here.map(|other| &other.session).collect();
                if let ([to], 1) = (to.as_slice(), here.len()) {
                    vote(end, to);
                }
            }
        }
        let now = |(old, session): (String, String)| Some((old, sessions.get(&session)?.clone()));
        let mut aliases: HashMap<String, String> = moved.into_iter().filter_map(now).collect();
        for (session, names) in votes {
            let most = names
                .iter()
                .max_by_key(|(_, count)| **count)
                .map(|(name, _)| name);
            let Some(most) = most else { continue };
            let known = sessions
                .entry(session)
                .or_insert_with(|| most.clone())
                .clone();
            for name in names.into_keys().filter(|name| *name != known) {
                aliases.insert(name, known.clone());
            }
        }
        // A terminal that a session is in is itself, whatever a vote said.
        let own: BTreeSet<&String> = sessions.values().collect();
        aliases.retain(|name, _| !own.contains(name));
        Self { aliases, sessions }
    }

    /// The agent a session is.
    fn who(&self, event: &Event) -> String {
        match self.sessions.get(&key(event)) {
            Some(name) => name.clone(),
            None => {
                let short: String = event.session.chars().take(8).collect();
                format!("{}/{short}", event.machine)
            }
        }
    }

    fn named(&self, address: &str) -> String {
        self.aliases
            .get(address)
            .cloned()
            .unwrap_or_else(|| address.to_string())
    }

    /// The terminal a text without a tag says it comes from.
    fn signed(&self, event: &Event) -> Option<String> {
        Some(self.alone(event.signed.as_deref()?))
    }

    /// The agent of a name without its machine: it is known when one terminal alone has it.
    fn alone(&self, name: &str) -> String {
        if name.contains('/') {
            return self.named(name);
        }
        let ends = format!("/{name}");
        let all: BTreeSet<&String> = self.sessions.values().chain(self.aliases.keys()).collect();
        let all: BTreeSet<String> = all
            .into_iter()
            .filter(|n| n.ends_with(&ends))
            .map(|n| self.named(n))
            .collect();
        match all.first() {
            Some(only) if all.len() == 1 => only.clone(),
            _ => format!("?/{name}"),
        }
    }

    /// Whether the words of an event stay out, because one of its two ends gives numbers alone.
    pub(crate) fn private(&self, event: &Event, closed: &BTreeSet<String>) -> bool {
        if closed.contains(&key(event)) {
            return true;
        }
        let ends = [event.from.as_deref(), event.to.as_deref()];
        let ends: Vec<String> = ends
            .into_iter()
            .flatten()
            .map(|end| self.named(end))
            .collect();
        let ends = ends.into_iter().chain(self.signed(event));
        let ends: Vec<String> = ends.collect();
        closed.iter().any(|session| {
            self.sessions
                .get(session)
                .is_some_and(|name| ends.contains(name))
        })
    }
}

/// Whether one can be the arrival of the other: a busy agent gets its messages when it is done.
fn near(sent: &Event, end: &Event) -> bool {
    let after = end.at - sent.at;
    after > TimeDelta::seconds(-10) && after < TimeDelta::hours(12)
}

#[derive(Debug, Clone, Serialize)]
pub struct Message {
    pub id: String,
    pub at: DateTime<Utc>,
    /// `None` when the command did not say it and no arrival was found.
    pub from: Option<String>,
    pub to: Option<String>,
    pub project: String,
    pub text: Option<String>,
    pub letters: Option<usize>,
    /// Whether it was seen where it arrived.
    pub arrived: bool,
    /// The first message back, and how long after.
    #[serde(rename = "answeredBy")]
    pub answered_by: Option<String>,
    #[serde(rename = "answeredAfter")]
    pub answered_after: Option<i64>,
}

/// Who wrote words that have no sender on them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Author {
    /// Typed in a session already open, in words that do not come again.
    Person,
    /// The same beginning again and again.
    Program,
    /// The first words of a session: a person or whoever started it.
    Unknown,
}

/// Words without the name of an agent on them.
#[derive(Debug, Clone, Serialize)]
pub struct Words {
    pub id: String,
    pub at: DateTime<Utc>,
    pub author: Author,
    pub to: String,
    pub project: String,
    pub text: Option<String>,
    pub letters: Option<usize>,
}

pub struct History {
    pub messages: Vec<Message>,
    pub words: Vec<Words>,
    /// Everything else an agent did, with the agent.
    pub work: Vec<(String, Event)>,
    pub counts: BTreeMap<&'static str, usize>,
}

impl History {
    pub fn of(events: &[Event]) -> Self {
        let people = People::of(events);
        let mut openings: HashMap<&str, usize> = HashMap::new();
        for event in events.iter().filter(|event| event.kind == Kind::Prompt) {
            *openings
                .entry(event.opening.as_deref().unwrap_or_default())
                .or_default() += 1;
        }
        let mut messages = Vec::new();
        let mut places = Vec::new();
        let mut by_mark: HashMap<&str, Vec<usize>> = HashMap::new();
        for event in events {
            if !matches!(event.kind, Kind::Received | Kind::Prompt) {
                continue;
            }
            let from = event.from.as_deref().map(|from| people.named(from));
            let from = from.or_else(|| people.signed(event));
            by_mark
                .entry(event.mark.as_deref().unwrap_or_default())
                .or_default()
                .push(places.len());
            places.push((event, from, people.who(event)));
        }
        let mut taken = vec![false; places.len()];
        let mut alone = Vec::new();
        let mut sents: Vec<&Event> = events.iter().filter(|e| e.kind == Kind::Sent).collect();
        // The sure ones first, so a guess does not take their place.
        sents.sort_by_key(|sent| (sent.mark.is_none(), sent.at));
        for sent in sents {
            let sender = people.who(sent);
            let to = sent.to.as_deref().map(|to| people.named(to));
            let fits = |at: usize| {
                let (end, from, there) = &places[at];
                !taken[at]
                    && near(sent, end)
                    && to.as_ref().is_none_or(|to| to == there)
                    && from.as_ref().is_none_or(|from| *from == sender)
            };
            let gap = |at: &usize| (places[*at].0.at - sent.at).abs();
            let found = match sent.mark.as_deref() {
                Some(mark) => {
                    let same = by_mark.get(mark).into_iter().flatten().copied();
                    same.filter(|at| fits(*at)).min_by_key(gap)
                }
                // Without the words, only a signed one that came at once, or nothing.
                None => (0..places.len())
                    .filter(|at| places[*at].1.is_some() && fits(*at))
                    .filter(|at| gap(at) < TimeDelta::minutes(2))
                    .min_by_key(gap),
            };
            match found {
                Some(at) => {
                    taken[at] = true;
                    places[at].1 = Some(sender);
                }
                None => alone.push((sent, sender, to)),
            }
        }
        let mut words = Vec::new();
        for (event, from, to) in places {
            if from.is_none() && event.kind == Kind::Prompt {
                let author = match openings.get(event.opening.as_deref().unwrap_or_default()) {
                    Some(count) if *count >= REPEATED => Author::Program,
                    _ if event.first => Author::Unknown,
                    _ => Author::Person,
                };
                words.push(Words {
                    id: event.id.clone(),
                    at: event.at,
                    author,
                    to,
                    project: event.project.clone(),
                    text: event.text.clone(),
                    letters: event.letters,
                });
                continue;
            }
            messages.push(message(event, from, Some(to), true));
        }
        messages.extend(
            alone
                .into_iter()
                .map(|(e, from, to)| message(e, Some(from), to, false)),
        );
        messages.sort_by(|a, b| (a.at, &a.id).cmp(&(b.at, &b.id)));
        answers(&mut messages);

        let work = events.iter().filter_map(|event| {
            let who = match event.kind {
                Kind::Received | Kind::Sent | Kind::Prompt => return None,
                Kind::Request | Kind::Vote => people.alone(event.to.as_deref()?),
                _ => people.who(event),
            };
            Some((who, event.clone()))
        });
        let work = work.collect();

        let mut counts = BTreeMap::new();
        for event in events {
            let name = match event.kind {
                Kind::Received => "arrivals with a sender",
                Kind::Sent => "sends in commands",
                Kind::Prompt => "words without a sender",
                Kind::Turn => "turns",
                Kind::Commit => "commits",
                Kind::ToolError => "tool errors",
                Kind::Terminal => "sessions tied to a terminal",
                Kind::Request => "changes of a request",
                Kind::Vote => "votes",
            };
            *counts.entry(name).or_default() += 1;
        }
        Self {
            messages,
            words,
            work,
            counts,
        }
    }

    /// Every two agents that wrote to each other, and how many messages went between them.
    pub fn pairs(&self) -> BTreeMap<(String, String), usize> {
        let mut pairs = BTreeMap::new();
        for message in &self.messages {
            if let (Some(from), Some(to)) = (&message.from, &message.to) {
                let (a, b) = if from <= to { (from, to) } else { (to, from) };
                *pairs.entry((a.clone(), b.clone())).or_default() += 1;
            }
        }
        pairs
    }
}

fn message(event: &Event, from: Option<String>, to: Option<String>, arrived: bool) -> Message {
    Message {
        id: event.id.clone(),
        at: event.at,
        from,
        to,
        project: event.project.clone(),
        text: event.text.clone(),
        letters: event.letters,
        arrived,
        answered_by: None,
        answered_after: None,
    }
}

/// The answer is the first message back. From the end, so each looks only at what came after.
fn answers(messages: &mut [Message]) {
    let mut next: HashMap<(String, String), (String, DateTime<Utc>)> = HashMap::new();
    for message in messages.iter_mut().rev() {
        let (Some(from), Some(to)) = (message.from.clone(), message.to.clone()) else {
            continue;
        };
        if let Some((id, at)) = next.get(&(to.clone(), from.clone())) {
            message.answered_by = Some(id.clone());
            message.answered_after = Some((*at - message.at).num_seconds());
        }
        next.insert((from, to), (message.id.clone(), message.at));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(id: &str, minute: i64, kind: Kind, from: Option<&str>) -> Event {
        let start = DateTime::from_timestamp(1_750_000_000, 0).expect("time");
        let told = serde_json::json!({
            "id": id, "at": start + TimeDelta::minutes(minute), "kind": kind, "machine": "desk",
            "session": "aaaa", "from": from,
        });
        serde_json::from_value(told).expect("event")
    }

    #[test]
    fn a_session_that_moves_to_another_terminal_is_one_agent() {
        let mut to_old = event("m", 1, Kind::Sent, None);
        to_old.session = "bbbb".into();
        to_old.to = Some("desk/t1".into());
        let history = History::of(&[
            event("a", 0, Kind::Terminal, Some("desk/t1")),
            event("b", 9, Kind::Terminal, Some("desk/t2")),
            to_old,
        ]);
        assert_eq!(history.messages[0].to.as_deref(), Some("desk/t2"));
    }
}
