//! The cold review: a worker with read-only hands reads the diff and answers `OK` or `FAIL`.
//!
//! The review runs in its own worktree, based on the worker's branch, with a fresh context. The
//! engine refuses the review if it writes a single file, so "read-only" is checked, not promised.
//! A verdict the parse does not recognise never passes: silence is a failure.

use kepler_agent_adapters::{CLAUDE_CODE_RUNTIME, OPENCODE_RUNTIME};
use kepler_swarm_engine::AgentLaunch;

use super::orders::Order;

/// At most this many diff lines reach the reviewer. Beyond it the file list carries the rest.
pub const DIFF_LINE_CAP: usize = 800;

/// What a reviewer said. `notes` holds one `FAIL` line each.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewVerdict {
    pub ok: bool,
    pub score: Option<i64>,
    pub notes: Vec<String>,
}

/// Reads the reviewer's answer. `OK` alone on a line passes; any `FAIL <file>:<line> <why>` fails.
/// An answer with neither is unrecognised, and an unrecognised answer must never pass a task. A no
/// without a reason is unrecognised too: nobody can check it or act on it, so the next model is asked.
pub fn parse_verdict(output: &str) -> Option<ReviewVerdict> {
    let mut saw_ok = false;
    let mut bare_no = false;
    let mut score: Option<i64> = None;
    let mut notes = Vec::new();
    for line in output.lines() {
        let line = line.trim();
        if line.eq_ignore_ascii_case("OK") {
            saw_ok = true;
        } else if let Some(rest) = line
            .strip_prefix("FAIL ")
            .or_else(|| line.strip_prefix("FAIL: "))
        {
            if gives_a_reason(rest) {
                notes.push(rest.trim().to_string());
            } else {
                bare_no = true;
            }
        } else if let Some(rest) = line
            .strip_prefix("SCORE:")
            .or_else(|| line.strip_prefix("Score:"))
            .or_else(|| line.strip_prefix("score="))
        {
            let value = rest
                .trim()
                .split(['/', ' '])
                .next()
                .and_then(|v| v.parse::<i64>().ok());
            match value {
                Some(n) if (1..=10).contains(&n) => score = Some(n),
                _ => return None,
            }
        }
    }
    if notes.is_empty() && (bare_no || score.is_some_and(|value| value < 9)) {
        return None;
    }
    if !notes.is_empty() {
        return Some(ReviewVerdict {
            ok: false,
            score,
            notes,
        });
    }
    let ok = match score {
        Some(value) => value >= 9,
        None => saw_ok,
    };
    if ok || saw_ok || score.is_some() {
        Some(ReviewVerdict { ok, score, notes })
    } else {
        None
    }
}

/// Whether a `FAIL` says more than where: `src/a.rs:12` alone does not.
fn gives_a_reason(note: &str) -> bool {
    let is_place = |word: &&str| word.contains(['/', ':', '.']) && !word.ends_with(['.', ':']);
    note.split_whitespace()
        .skip_while(is_place)
        .any(|word| word.chars().any(char::is_alphanumeric))
}

/// The reviewer receives the goal, the steps, when the work is done, the perimeter, the files the worker changed and the diff.
/// `unproven` is why the check says nothing about the work, when Kepler found that out by itself.
pub fn review_prompt(
    order: &Order,
    changed: &[String],
    diff: &str,
    unproven: Option<&str>,
) -> String {
    let mut out = String::from(
        "You are the reviewer. You may read and search files, and nothing else. \
         Do not edit, create or delete a single file.\n\n",
    );
    out.push_str(&format!("WORKER GOAL: {}\n", order.goal));
    // Without these a reviewer asks for what nobody ordered, as more tests than the one that was agreed.
    if !order.steps.is_empty() {
        out.push_str("THE STEPS IT WAS GIVEN:\n");
        for (index, step) in order.steps.iter().enumerate() {
            out.push_str(&format!("{}. {step}\n", index + 1));
        }
    }
    if !order.check.is_empty() {
        out.push_str("DONE WHEN:\n");
        for line in &order.check {
            out.push_str(&format!("- {line}\n"));
        }
    }
    out.push_str(&format!(
        "FILES THE WORKER WAS ALLOWED TO TOUCH: {}\n",
        order.files.join(", ")
    ));
    out.push_str(&format!(
        "FILES IT CHANGED: {}\n\nDIFF:\n{}\n\n",
        changed.join(", "),
        cap_lines(diff, DIFF_LINE_CAP)
    ));
    if let Some(command) = order.verify.as_deref().map(str::trim) {
        if !command.is_empty() {
            out.push_str(&format!(
                "THE CHECK THAT RAN: `{command}`\nIt ended green on this change: the code compiles and \
                 every test it runs passed. Never report that one of them fails.\n\n"
            ));
        }
    }
    out.push_str(
        "Answer with `SCORE: <1-10>` and one summary line: `OK` when the change is ready, or one \
         `FAIL <file>:<line> <why>` line for every defect you can prove. A score below 9 is a \
         failure and needs its `FAIL` line with the reason: without it the review does not count. Judge only what the diff shows.\n\
         The order is the measure. Something it asked for and the diff lacks is a defect. A test, a case \
         or a file it did not ask for is not one, however useful: leave it out of the score.\n",
    );
    out.push_str(&match unproven {
        // The owner sees the mark, so the weak check is not a second reason to refuse the work.
        Some(reason) => format!(
            "Kepler already marked this work as not proven: {reason}. That is not a defect, so do not \
             lower the score for the check. Nothing else looked at the change: compare every line with \
             the goal and with the code it speaks about.\n"
        ),
        // Reached only when the check went red with the change broken: a reviewer that guesses the
        // contrary would throw away good work.
        None => "Kepler broke this change on purpose and ran the command above again: a test failed. So \
                 the command does run the tests and they look at this change. Do not report a test as \
                 never called or not executed. Judge whether the change does what the goal says and \
                 whether it damages the code around it.\n"
            .to_string(),
    });
    out
}

fn cap_lines(text: &str, max: usize) -> String {
    let mut lines: Vec<&str> = text.lines().collect();
    if lines.len() <= max {
        return text.to_string();
    }
    let dropped = lines.len() - max;
    lines.truncate(max);
    format!("{}\n... {dropped} more lines", lines.join("\n"))
}

/// The reviewer's launch: the worker's runtime, or `KEPLER_REVIEW_MODEL` (`runtime/model`) when
/// set, so a cold review can use a different model than the one that wrote the code.
pub fn reviewer_launch(
    worker: &AgentLaunch,
    model_line: Option<&str>,
) -> Result<AgentLaunch, String> {
    match model_line.map(str::trim).filter(|line| !line.is_empty()) {
        Some(line) => super::dispatch::launch_for_model(line),
        None => Ok(worker.clone()),
    }
}

/// The same agent with nothing but its eyes. The diff and the files are what it judges; what it wrote or
/// ran would reach the computer before anybody saw it. Codex and the others keep their own limits.
pub fn read_only(mut launch: AgentLaunch) -> AgentLaunch {
    crate::store_core::for_agents::unequip(&mut launch);
    match launch.runtime.as_str() {
        OPENCODE_RUNTIME => {
            let rule = |action: &str, effect: &str| serde_json::json!({ "action": action, "resource": "*", "effect": effect });
            let rules = serde_json::json!({ "permissions": [
                rule("*", "deny"), rule("read", "allow"), rule("glob", "allow"), rule("grep", "allow"),
            ] });
            let variable = crate::store_core::for_agents::OPENCODE_CONFIG;
            launch.env.insert(variable.to_string(), rules.to_string());
        }
        CLAUDE_CODE_RUNTIME => launch.base_args.extend([
            "--disallowedTools".to_string(),
            "Edit,Write,NotebookEdit,Bash,Task,WebFetch,WebSearch".to_string(),
        ]),
        _ => {}
    }
    launch
}

/// A stable name for the reviewer, recorded on the review row.
pub fn reviewer_name(launch: &AgentLaunch) -> String {
    match launch.model.as_deref() {
        Some(model) if !model.is_empty() => format!("{}/{model}", launch.runtime),
        _ => format!("{}/default", launch.runtime),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn order() -> Order {
        Order {
            model: "opencode/a".to_string(),
            kind: "file".to_string(),
            files: vec!["src/a.rs".to_string()],
            read: Vec::new(),
            goal: "Add a greeting.".to_string(),
            steps: vec!["Write the greeting.".to_string()],
            check: vec!["It compiles.".to_string()],
            verify: Some("cargo check".to_string()),
            agent_id: None,
            role: None,
            vertical: None,
        }
    }

    #[test]
    fn the_reviewer_knows_what_was_ordered_and_asks_for_nothing_more() {
        let prompt = review_prompt(&order(), &["src/a.rs".to_string()], "+ hello", None);
        assert!(prompt.contains("THE STEPS IT WAS GIVEN:\n1. Write the greeting.\n"));
        assert!(prompt.contains("DONE WHEN:\n- It compiles.\n"));
        assert!(prompt.contains("did not ask for is not one"));
    }

    #[test]
    fn ok_passes_and_every_fail_line_is_kept() {
        assert_eq!(
            parse_verdict("...\nOK\n"),
            Some(ReviewVerdict {
                ok: true,
                score: None,
                notes: Vec::new()
            })
        );
        let verdict =
            parse_verdict("FAIL src/a.rs:12 unwrap on None\nFAIL src/a.rs:20 dead code\n")
                .expect("verdict");
        assert!(!verdict.ok);
        assert_eq!(verdict.notes.len(), 2);
        assert_eq!(verdict.notes[0], "src/a.rs:12 unwrap on None");
    }

    #[test]
    fn a_reviewer_that_does_not_answer_never_passes() {
        assert_eq!(parse_verdict(""), None);
        assert_eq!(parse_verdict("I looked at it, seems fine."), None);
        assert_eq!(
            parse_verdict("OK, looks good to me"),
            None,
            "the answer must be exactly OK, not a sentence that starts with it"
        );
        assert!(parse_verdict("ok").is_some(), "case does not matter");
    }

    #[test]
    fn a_fail_wins_over_an_ok_in_the_same_answer() {
        let verdict = parse_verdict("OK\nFAIL src/a.rs:1 wrong\n").expect("verdict");
        assert!(!verdict.ok);
        assert_eq!(verdict.notes, vec!["src/a.rs:1 wrong".to_string()]);
    }

    #[test]
    fn the_prompt_carries_the_perimeter_the_changed_files_and_a_capped_diff() {
        let diff = "x\n".repeat(DIFF_LINE_CAP + 20);
        let prompt = review_prompt(&order(), &["src/a.rs".to_string()], &diff, None);
        assert!(prompt.contains("src/a.rs"));
        assert!(prompt.contains("Do not edit, create or delete a single file"));
        assert!(prompt.contains("more lines"), "long diff must be capped");
        assert!(prompt.contains("`OK`"));
        assert!(prompt.contains("SCORE:"));
        let mut checked = order();
        checked.verify = Some("python3 test_a.py".to_string());
        let prompt = review_prompt(&checked, &["test_a.py".to_string()], "x", None);
        assert!(prompt.contains("THE CHECK THAT RAN: `python3 test_a.py`"));
        assert!(prompt.contains("It ended green on this change"));
    }

    #[test]
    fn a_check_already_marked_is_not_a_reason_to_refuse_the_work() {
        let files = ["NOTES.md".to_string()];
        let proven = review_prompt(&order(), &files, "x", None);
        assert!(proven.contains("a test failed"));
        assert!(proven.contains("Do not report a test as never called"));
        let marked = review_prompt(&order(), &files, "x", Some("the change has no test"));
        assert!(marked.contains("not proven: the change has no test"));
        assert!(!marked.contains("a test failed"));
    }

    #[test]
    fn the_reviewer_is_named_after_its_runtime_and_model() {
        let launch = AgentLaunch {
            runtime: "claude_code".to_string(),
            command: "claude".to_string(),
            base_args: Vec::new(),
            model: Some("sonnet".to_string()),
            fallbacks: Vec::new(),
            timeout_secs: None,
            env: Default::default(),
        };
        assert_eq!(reviewer_name(&launch), "claude_code/sonnet");
        assert_eq!(reviewer_launch(&launch, None).unwrap(), launch);
    }

    #[test]
    fn the_reviewer_starts_without_hands() {
        let worker = |line: &str| super::super::dispatch::launch_for_model(line).unwrap();
        let judge = read_only(worker("opencode/a/one"));
        let rules: serde_json::Value =
            serde_json::from_str(&judge.env["OPENCODE_CONFIG_CONTENT"]).unwrap();
        // The last rule that matches wins: everything is closed first, then reading opens.
        let effect = |action: &str| {
            let mut rules = rules["permissions"].as_array().unwrap().iter();
            let last = rules.rfind(|rule| rule["action"] == "*" || rule["action"] == action);
            last.unwrap()["effect"].as_str().unwrap().to_string()
        };
        assert_eq!(
            (effect("read"), effect("grep")),
            ("allow".into(), "allow".into())
        );
        assert_eq!(
            (effect("edit"), effect("shell")),
            ("deny".into(), "deny".into())
        );
        let judge = read_only(worker("claude_code/sonnet"));
        let closed = judge.base_args.last().unwrap();
        assert!(
            closed.contains("Edit,Write") && closed.contains("Bash"),
            "{closed}"
        );
    }

    #[test]
    fn a_no_without_a_reason_is_no_verdict() {
        for silent in [
            "SCORE: 8",
            "SCORE: 3\nOK",
            "FAIL src/a.rs:12",
            "FAIL src/a.rs:12 -",
            "SCORE: 4\nFAIL: src/a.rs",
        ] {
            assert_eq!(parse_verdict(silent), None, "{silent}");
        }
        let short = parse_verdict("SCORE: 4\nFAIL src/a.rs:12 wrong").expect("verdict");
        assert_eq!(short.notes, ["src/a.rs:12 wrong"]);
        let mixed = parse_verdict("FAIL src/a.rs:1\nFAIL src/a.rs:12 wrong").expect("verdict");
        assert_eq!(mixed.notes, ["src/a.rs:12 wrong"]);
        assert!(parse_verdict("FAIL the total ignores the discount").is_some());
    }

    #[test]
    fn score_eight_fails_and_score_nine_passes() {
        let eight = parse_verdict("SCORE: 8\nFAIL src/a.rs:1 missing bound\n").expect("verdict");
        assert!(!eight.ok);
        assert_eq!(eight.score, Some(8));
        let nine = parse_verdict("SCORE: 9\nOK\n").expect("verdict");
        assert!(nine.ok);
        assert_eq!(nine.score, Some(9));
        assert!(parse_verdict("SCORE: 9\n").expect("verdict").ok);
        assert_eq!(parse_verdict("SCORE: 11\nOK\n"), None);
    }
}
