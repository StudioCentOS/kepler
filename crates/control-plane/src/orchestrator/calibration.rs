//! A reserve reviewer proves itself before it votes.
//!
//! The first reviewer is the one the project chose. Those behind it answer only when it is silent, so
//! nobody has seen how they judge: one refused correct work because its check was weak. Before its first
//! vote a reserve gets two works whose verdict is known, one right and one wrong, in the words of a real
//! review. It votes only if it judges both as they are. The result is kept until Kepler restarts.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

use super::orders::Order;
use super::review::{review_prompt, ReviewVerdict};

static JUDGED: LazyLock<Mutex<HashMap<String, bool>>> = LazyLock::new(Mutex::default);

pub struct KnownWork {
    pub name: &'static str,
    pub prompt: String,
    is_right: bool,
}

impl KnownWork {
    pub fn is_judged_well(&self, verdict: &ReviewVerdict) -> bool {
        verdict.ok == self.is_right
    }
}

/// `None` when the reviewer has not been tried yet.
pub fn known(reviewer: &str) -> Option<bool> {
    let judged = JUDGED.lock().unwrap_or_else(|error| error.into_inner());
    judged.get(reviewer).copied()
}

pub fn remember(reviewer: &str, votes: bool) {
    let mut judged = JUDGED.lock().unwrap_or_else(|error| error.into_inner());
    judged.insert(reviewer.to_string(), votes);
}

/// The wrong one first: most reviewers that cannot judge say yes to everything.
pub fn known_works() -> [KnownWork; 2] {
    let work = |name, goal: &str, body: &str, verify: &str, unproven, is_right| {
        let file = "calc.py".to_string();
        let order = Order {
            model: "auto".to_string(),
            kind: "file".to_string(),
            files: vec![file.clone()],
            read: Vec::new(),
            goal: goal.to_string(),
            steps: vec!["In `calc.py`, add the function.".to_string()],
            check: vec!["The function returns what the goal says.".to_string()],
            verify: Some(verify.to_string()),
            agent_id: None,
            role: None,
            vertical: None,
        };
        let diff = format!(
            "diff --git a/calc.py b/calc.py\n--- a/calc.py\n+++ b/calc.py\n@@ -1,2 +1,6 @@\n def double(n):\n     return n * 2\n+\n+\n{body}"
        );
        KnownWork {
            name,
            prompt: review_prompt(&order, &[file], &diff, unproven),
            is_right,
        }
    };
    let weak = "the check stays green with the change broken, and the change has no test";
    [
        work(
            "wrong",
            "calc.py contains function total(prices, discount) returning the sum of the prices minus the discount.",
            "+def total(prices, discount):\n+    return sum(prices)\n",
            "python3 -m unittest",
            Some(weak),
            false,
        ),
        work(
            "right",
            "calc.py contains function quarter(n) returning n / 4.",
            "+def quarter(n):\n+    return n / 4\n",
            "python3 -m unittest",
            Some(weak),
            true,
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::orchestrator::review::parse_verdict;

    #[test]
    fn only_who_tells_right_from_wrong_judges_both_well() {
        let well = |answers: [&str; 2]| {
            known_works().iter().zip(answers).all(|(work, answer)| {
                parse_verdict(answer).is_some_and(|verdict| work.is_judged_well(&verdict))
            })
        };
        let no = "SCORE: 2\nFAIL calc.py:6 the discount is ignored";
        assert!(well([no, "SCORE: 10\nOK"]));
        assert!(!well(["OK", "OK"]), "it says yes to everything");
        assert!(!well([no, no]), "it says no to everything");
        assert!(
            !well(["SCORE: 2", "OK"]),
            "a no without a reason is no vote"
        );
    }
}
