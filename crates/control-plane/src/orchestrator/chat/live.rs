//! The answers being written now. The thread and the list of conversations read here what is still at
//! work, and Stop reaches the answer wherever the page that asked for it is.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard};

use tokio::sync::Notify;
use uuid::Uuid;

struct Live {
    organization_id: Uuid,
    conversation: Option<String>,
    stop: Arc<Notify>,
}

#[derive(Clone, Default)]
pub struct LiveAnswers(Arc<Mutex<HashMap<Uuid, Live>>>);

/// One answer at work, from the message to the last word. Dropping it takes it off the list.
pub struct LiveAnswer {
    id: Uuid,
    stop: Arc<Notify>,
    answers: LiveAnswers,
}

impl LiveAnswers {
    fn lock(&self) -> MutexGuard<'_, HashMap<Uuid, Live>> {
        self.0.lock().unwrap_or_else(|error| error.into_inner())
    }

    pub fn start(&self, organization_id: Uuid, conversation: Option<&str>) -> LiveAnswer {
        let id = Uuid::new_v4();
        let stop = Arc::new(Notify::new());
        self.lock().insert(
            id,
            Live {
                organization_id,
                conversation: conversation.map(str::to_string),
                stop: stop.clone(),
            },
        );
        LiveAnswer {
            id,
            stop,
            answers: self.clone(),
        }
    }

    /// Asks the answers of a conversation to stop. Returns how many were at work.
    pub fn stop(&self, organization_id: Uuid, conversation: &str) -> usize {
        let live = self.lock();
        let asked = live.values().filter(|answer| {
            answer.organization_id == organization_id
                && answer.conversation.as_deref() == Some(conversation)
        });
        // The request is kept when the answer is not listening yet.
        asked.map(|answer| answer.stop.notify_one()).count()
    }

    /// The conversations of an organization with an answer at work.
    pub fn conversations(&self, organization_id: Uuid) -> HashSet<String> {
        self.lock()
            .values()
            .filter(|answer| answer.organization_id == organization_id)
            .filter_map(|answer| answer.conversation.clone())
            .collect()
    }
}

impl LiveAnswer {
    /// Resolves when the owner asks to stop.
    pub async fn stopped(&self) {
        self.stop.notified().await;
    }
}

impl Drop for LiveAnswer {
    fn drop(&mut self) {
        self.answers.lock().remove(&self.id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn stop_reaches_only_the_conversation_of_the_same_organization() {
        let answers = LiveAnswers::default();
        let (mine, other) = (Uuid::new_v4(), Uuid::new_v4());
        let alpha = answers.start(mine, Some("alpha"));
        let beta = answers.start(mine, Some("beta"));
        assert_eq!(answers.stop(other, "alpha"), 0);
        assert_eq!(answers.stop(mine, "alpha"), 1);
        // Asked before it listened, and still heard.
        alpha.stopped().await;
        drop(alpha);
        assert_eq!(
            answers.conversations(mine),
            HashSet::from(["beta".to_string()])
        );
        drop(beta);
        assert!(answers.conversations(mine).is_empty());
    }
}
