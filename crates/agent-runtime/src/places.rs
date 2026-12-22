//! How many agents work at the same time on this machine, whatever started them: an answer in chat, a
//! worker, a review, an agent the owner opened in a terminal. The others wait in a line that can be
//! read, and an answer the owner is waiting for goes ahead of the workers.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard};

use chrono::{DateTime, Utc};
use tokio::sync::watch;
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum AgentKind {
    Chat,
    Session,
    Review,
    Worker,
    /// Opened by hand in a terminal: it takes a place and never waits for one.
    Terminal,
}

impl AgentKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Chat => "chat",
            Self::Session => "session",
            Self::Review => "review",
            Self::Worker => "worker",
            Self::Terminal => "terminal",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct AgentAtWork {
    pub kind: AgentKind,
    pub label: String,
    pub organization_id: Option<Uuid>,
    pub project_id: Option<Uuid>,
    /// The conversation or the terminal it belongs to.
    pub reference: Option<String>,
    /// Since when it works, or waits.
    pub since: DateTime<Utc>,
}

impl AgentAtWork {
    pub fn new(kind: AgentKind, label: impl Into<String>) -> Self {
        Self {
            kind,
            label: label.into(),
            organization_id: None,
            project_id: None,
            reference: None,
            since: Utc::now(),
        }
    }

    pub fn of(mut self, organization_id: Uuid, project_id: Option<Uuid>) -> Self {
        self.organization_id = Some(organization_id);
        self.project_id = project_id;
        self
    }

    pub fn reference(mut self, reference: Option<String>) -> Self {
        self.reference = reference;
        self
    }
}

#[derive(Default)]
struct Line {
    next: u64,
    working: BTreeMap<u64, AgentAtWork>,
    /// A chat first, then in order of arrival.
    waiting: BTreeMap<(bool, u64), AgentAtWork>,
    terminals: Vec<AgentAtWork>,
}

struct Shared {
    limit: usize,
    line: Mutex<Line>,
    changed: watch::Sender<u64>,
}

#[derive(Clone)]
pub struct AgentPlaces(Arc<Shared>);

/// Without a limit: a command line tool or a test that runs its own agents.
impl Default for AgentPlaces {
    fn default() -> Self {
        Self::new(usize::MAX)
    }
}

/// What is at work and what waits, in order.
#[derive(Debug, Clone)]
pub struct PlacesView {
    pub limit: usize,
    pub working: Vec<AgentAtWork>,
    pub waiting: Vec<AgentAtWork>,
}

/// One agent in the line or at work. Dropping it lets the next one start.
pub struct Place {
    id: u64,
    chat: bool,
    places: AgentPlaces,
}

impl AgentPlaces {
    pub fn new(limit: usize) -> Self {
        Self(Arc::new(Shared {
            limit: limit.max(1),
            line: Mutex::default(),
            changed: watch::Sender::new(0),
        }))
    }

    fn line(&self) -> MutexGuard<'_, Line> {
        self.0
            .line
            .lock()
            .unwrap_or_else(|error| error.into_inner())
    }

    fn announce(&self) {
        self.0.changed.send_modify(|version| *version += 1);
    }

    /// Changes every time an agent starts, ends or joins the line.
    pub fn subscribe(&self) -> watch::Receiver<u64> {
        self.0.changed.subscribe()
    }

    /// Waits for a place. A caller that gives up while waiting leaves the line.
    pub async fn take(&self, agent: AgentAtWork) -> Place {
        let mut changed = self.subscribe();
        let place = {
            let mut line = self.line();
            let id = line.next;
            line.next += 1;
            let chat = agent.kind == AgentKind::Chat;
            line.waiting.insert((!chat, id), agent);
            Place {
                id,
                chat,
                places: self.clone(),
            }
        };
        self.announce();
        loop {
            changed.borrow_and_update();
            if place.start() {
                self.announce();
                return place;
            }
            // The sender lives in `self`: it cannot close while this waits.
            let _ = changed.changed().await;
        }
    }

    /// Takes a place only when one is free and nobody waits for it.
    pub fn try_take(&self, agent: AgentAtWork) -> Option<Place> {
        let id = {
            let mut line = self.line();
            if !line.waiting.is_empty() || line.busy() >= self.0.limit {
                return None;
            }
            let id = line.next;
            line.next += 1;
            line.working.insert(id, agent);
            id
        };
        self.announce();
        Some(Place {
            id,
            chat: false,
            places: self.clone(),
        })
    }

    /// The agents seen at work in the terminals now.
    pub fn set_terminals(&self, agents: Vec<AgentAtWork>) {
        {
            let mut line = self.line();
            let same = line.terminals.len() == agents.len()
                && line
                    .terminals
                    .iter()
                    .zip(&agents)
                    .all(|(old, new)| old.reference == new.reference && old.label == new.label);
            if same {
                return;
            }
            line.terminals = agents;
        }
        self.announce();
    }

    pub fn view(&self) -> PlacesView {
        let line = self.line();
        PlacesView {
            limit: self.0.limit,
            working: line
                .working
                .values()
                .chain(&line.terminals)
                .cloned()
                .collect(),
            waiting: line.waiting.values().cloned().collect(),
        }
    }
}

impl Line {
    fn busy(&self) -> usize {
        self.working.len() + self.terminals.len()
    }
}

impl Place {
    /// Starts when this is the first of the line and a place is free.
    fn start(&self) -> bool {
        let mut line = self.places.line();
        let key = (!self.chat, self.id);
        let first = line.waiting.keys().next() == Some(&key);
        if !first || line.busy() >= self.places.0.limit {
            return false;
        }
        if let Some(mut agent) = line.waiting.remove(&key) {
            agent.since = Utc::now();
            line.working.insert(self.id, agent);
        }
        true
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        {
            let mut line = self.places.line();
            line.working.remove(&self.id);
            line.waiting.remove(&(!self.chat, self.id));
        }
        self.places.announce();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn agent(kind: AgentKind, label: &str) -> AgentAtWork {
        AgentAtWork::new(kind, label)
    }

    fn labels(agents: &[AgentAtWork]) -> Vec<&str> {
        agents.iter().map(|agent| agent.label.as_str()).collect()
    }

    /// Lets the tasks that can run do so.
    async fn settle() {
        tokio::time::sleep(Duration::from_millis(30)).await;
    }

    #[tokio::test]
    async fn the_fourth_agent_waits_in_a_visible_line_and_a_chat_goes_first() {
        let places = AgentPlaces::new(3);
        let first = places.take(agent(AgentKind::Worker, "a")).await;
        let _second = places.take(agent(AgentKind::Review, "b")).await;
        places.set_terminals(vec![agent(AgentKind::Terminal, "claude")]);

        let started = Arc::new(Mutex::new(Vec::new()));
        for (kind, label) in [(AgentKind::Worker, "late"), (AgentKind::Chat, "chat")] {
            let (places, started) = (places.clone(), started.clone());
            tokio::spawn(async move {
                let place = places.take(agent(kind, label)).await;
                started.lock().unwrap().push(label);
                tokio::time::sleep(Duration::from_secs(60)).await;
                drop(place);
            });
            settle().await;
        }
        assert_eq!(labels(&places.view().waiting), ["chat", "late"]);
        assert_eq!(labels(&places.view().working), ["a", "b", "claude"]);
        assert!(started.lock().unwrap().is_empty());
        assert!(places.try_take(agent(AgentKind::Session, "x")).is_none());

        drop(first);
        settle().await;
        assert_eq!(*started.lock().unwrap(), ["chat"]);
        // The agent in the terminal ended: its place goes to the next one.
        places.set_terminals(Vec::new());
        settle().await;
        assert_eq!(*started.lock().unwrap(), ["chat", "late"]);
        assert!(places.view().waiting.is_empty());
    }

    #[tokio::test]
    async fn one_that_gives_up_leaves_the_line_and_blocks_nobody() {
        let places = AgentPlaces::new(1);
        let first = places.take(agent(AgentKind::Worker, "a")).await;
        let gone = places.take(agent(AgentKind::Chat, "stopped"));
        assert!(tokio::time::timeout(Duration::from_millis(30), gone)
            .await
            .is_err());
        assert!(places.view().waiting.is_empty());
        drop(first);
        let next = places.take(agent(AgentKind::Worker, "b"));
        assert!(tokio::time::timeout(Duration::from_secs(1), next)
            .await
            .is_ok());
    }
}
