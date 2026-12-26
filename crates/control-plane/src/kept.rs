//! Answers that cost seconds to ask for, kept by key: the last one is given at once, and a newer one is
//! fetched behind it.

use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};
use std::time::Duration;

use tokio::time::Instant;

struct Slot<T> {
    /// When it was fetched, and what came. No time: the fetch failed, so the next caller asks again.
    last: Option<(Option<Instant>, T)>,
    fetching: Arc<tokio::sync::Mutex<()>>,
}

pub struct Kept<T> {
    fresh: Duration,
    slots: LazyLock<Mutex<HashMap<String, Slot<T>>>>,
}

impl<T: Clone + Default + Send + 'static> Kept<T> {
    pub const fn new(fresh: Duration) -> Self {
        Self {
            fresh,
            slots: LazyLock::new(|| Mutex::new(HashMap::new())),
        }
    }

    fn slots(&self) -> MutexGuard<'_, HashMap<String, Slot<T>>> {
        self.slots
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn look(&self, key: &str) -> (Option<(bool, T)>, Arc<tokio::sync::Mutex<()>>) {
        let mut slots = self.slots();
        let slot = slots.entry(key.to_string()).or_insert_with(|| Slot {
            last: None,
            fetching: Arc::default(),
        });
        let last = slot.last.as_ref().map(|(at, value)| {
            let fresh = at.is_some_and(|at| at.elapsed() < self.fresh);
            (fresh, value.clone())
        });
        (last, slot.fetching.clone())
    }

    /// A fetch that failed never takes the place of an answer that came.
    fn store(&self, key: &str, came: Option<T>) -> T {
        let mut slots = self.slots();
        let Some(slot) = slots.get_mut(key) else {
            return came.unwrap_or_default();
        };
        slot.last = Some(match (came, slot.last.take()) {
            (Some(value), _) => (Some(Instant::now()), value),
            (None, Some((_, value))) => (None, value),
            (None, None) => (None, T::default()),
        });
        slot.last
            .as_ref()
            .map(|(_, value)| value.clone())
            .unwrap_or_default()
    }

    /// The first caller waits for the fetch, and whoever comes meanwhile waits for the same one. `None`
    /// is a fetch that failed.
    pub async fn get<F>(&'static self, key: &str, fetch: F) -> T
    where
        F: Future<Output = Option<T>> + Send + 'static,
    {
        let (last, fetching) = self.look(key);
        if let Some((fresh, value)) = last {
            if !fresh {
                if let Ok(turn) = fetching.try_lock_owned() {
                    let key = key.to_string();
                    tokio::spawn(async move {
                        let came = fetch.await;
                        self.store(&key, came);
                        drop(turn);
                    });
                }
            }
            return value;
        }
        let _turn = fetching.lock().await;
        if let (Some((_, value)), _) = self.look(key) {
            return value;
        }
        let came = fetch.await;
        self.store(key, came)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[tokio::test]
    async fn the_last_answer_comes_at_once_and_a_failure_does_not_replace_it() {
        static KEPT: Kept<Vec<u8>> = Kept::new(Duration::from_millis(100));
        static ASKED: AtomicUsize = AtomicUsize::new(0);
        async fn slow(came: Option<Vec<u8>>) -> Option<Vec<u8>> {
            ASKED.fetch_add(1, Ordering::SeqCst);
            tokio::time::sleep(Duration::from_millis(300)).await;
            came
        }
        // Two at once: one fetch, and both have its answer.
        let (a, b) = tokio::join!(
            KEPT.get("cli", slow(Some(vec![1]))),
            KEPT.get("cli", slow(Some(vec![9])))
        );
        assert_eq!((a, b), (vec![1], vec![1]));
        assert_eq!(ASKED.load(Ordering::SeqCst), 1);

        tokio::time::sleep(Duration::from_millis(150)).await;
        let started = Instant::now();
        assert_eq!(KEPT.get("cli", slow(None)).await, vec![1]);
        assert!(
            started.elapsed() < Duration::from_millis(200),
            "nobody waits"
        );
        tokio::time::sleep(Duration::from_millis(600)).await;
        // The failure kept the old list, and the next caller asks again.
        assert_eq!(KEPT.get("cli", slow(Some(vec![2]))).await, vec![1]);
        tokio::time::sleep(Duration::from_millis(600)).await;
        assert_eq!(KEPT.get("cli", slow(None)).await, vec![2]);
        assert_eq!(ASKED.load(Ordering::SeqCst), 3);
    }

    #[tokio::test]
    async fn a_first_failure_is_waited_for_once() {
        static KEPT: Kept<Vec<u8>> = Kept::new(Duration::from_millis(100));
        async fn silent() -> Option<Vec<u8>> {
            tokio::time::sleep(Duration::from_millis(300)).await;
            None
        }
        assert!(KEPT.get("cli", silent()).await.is_empty());
        let started = Instant::now();
        assert!(KEPT.get("cli", silent()).await.is_empty());
        assert!(started.elapsed() < Duration::from_millis(200));
    }
}
