//! The order: the contract the orchestrator hands to one worker.
//!
//! An order has no choices. It names the model, the kind of work, the only files the worker may
//! touch, the files it must read first, one goal, numbered steps and the checks that prove it.
//! [`validate_order`] refuses an order that leaves a decision to the worker or that breaks the
//! shape, so a weak worker never receives an ambiguous mandate.

use kepler_swarm_engine::{compiles_rust, is_code, only_parses};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

/// The kinds of work an order can ask for.
pub const ORDER_KINDS: [&str; 5] = ["file", "agent", "review", "3d", "report"];

/// Phrases that leave a decision to the worker instead of deciding it here.
pub const CHOICE_WORDS: [&str; 5] = [
    "consider",
    "if you want",
    "choose",
    "eventually",
    "evaluate",
];

/// Words of a goal that tell how the work is checked. The goal is the title of the job for the owner.
const CHECK_PHRASES: [&str; 4] = ["byte for byte", "tests pass", "test passes", "check passes"];

/// Source file suffixes used to tell a path from a symbol in a step.
const SOURCE_SUFFIXES: [&str; 15] = [
    ".rs", ".ts", ".tsx", ".js", ".jsx", ".sql", ".md", ".yaml", ".yml", ".toml", ".py", ".go",
    ".json", ".css", ".html",
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct Order {
    pub model: String,
    pub kind: String,
    pub files: Vec<String>,
    pub read: Vec<String>,
    pub goal: String,
    pub steps: Vec<String>,
    pub check: Vec<String>,
    /// One shell command that must exit 0 before the task can be reviewed. Required to dispatch.
    #[serde(default)]
    pub verify: Option<String>,
    /// The team member the orchestrator chose for this order. When absent, the pinned roster's
    /// first worker runs it. The order text does not carry this: a JSON order may.
    #[serde(default)]
    pub agent_id: Option<Uuid>,
    /// The role to resolve on the pinned roster when no `agent_id` is given.
    #[serde(default)]
    pub role: Option<String>,
    /// The specialist the order asks for, such as `v02-backend`. Ignored when `agent_id` is given.
    #[serde(default)]
    pub vertical: Option<String>,
}

/// The short rules every worker loads before its order. One file, for every runtime.
pub const RULES: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../config/lessons/RULES.md"
));

impl Order {
    /// The order as the worker receives it: the shared rules, then the goal, the steps and the
    /// checks, in that order.
    pub fn mandate(&self) -> String {
        let mut out = format!("{RULES}\nGOAL: {}\n", self.goal);
        for (index, step) in self.steps.iter().enumerate() {
            out.push_str(&format!("{}. {}\n", index + 1, step));
        }
        out.push_str("\nCHECK:\n");
        for check in &self.check {
            out.push_str(&format!("- {check}\n"));
        }
        if let Some(verify) = &self.verify {
            out.push_str(&format!("\nVERIFY: {verify}\n"));
        }
        out
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct OrderViolation {
    /// The rule that was broken, stable enough to assert on.
    pub rule: String,
    pub message: String,
}

impl OrderViolation {
    fn new(rule: &str, message: impl Into<String>) -> Self {
        Self {
            rule: rule.to_string(),
            message: message.into(),
        }
    }
}

/// Parses the shape of section 2.1: front matter between `---`, then `GOAL:`, numbered steps and
/// `CHECK:`. The parser is strict about the delimiters and lenient about the rest, so every
/// problem is reported by [`validate_order`] with a rule name instead of stopping at the first.
pub fn parse_order(text: &str) -> Result<Order, OrderViolation> {
    let normalized = text.replace("\r\n", "\n");
    let lines: Vec<&str> = normalized.lines().collect();
    let start = lines
        .iter()
        .position(|line| !line.trim().is_empty())
        .ok_or_else(|| OrderViolation::new("shape", "The order is empty."))?;
    if lines[start].trim() != "---" {
        return Err(OrderViolation::new(
            "shape",
            "The order must start with the front matter delimiter `---`.",
        ));
    }
    // Free models forget the second delimiter, or write it at the end. `GOAL:` is no front matter key,
    // so the first one ends the front matter as surely as the delimiter does.
    let end = lines[start + 1..]
        .iter()
        .position(|line| line.trim() == "---" || line.trim_start().starts_with("GOAL:"))
        .map(|offset| start + 1 + offset)
        .ok_or_else(|| {
            OrderViolation::new(
                "shape",
                "The front matter is not closed with a second `---`.",
            )
        })?;

    let mut model = String::new();
    let mut kind = String::new();
    let mut files: Vec<String> = Vec::new();
    let mut read: Vec<String> = Vec::new();
    let mut verify: Option<String> = None;
    let mut vertical: Option<String> = None;
    let mut current_key = "";

    for line in &lines[start + 1..end] {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("- ") {
            match current_key {
                "files" => files.push(strip_quotes(rest)),
                "read" => read.push(strip_quotes(rest)),
                _ => {}
            }
            continue;
        }
        let Some((key, value)) = trimmed.split_once(':') else {
            continue;
        };
        let key = key.trim();
        let value = strip_quotes(value.trim());
        current_key = key;
        match key {
            "model" => model = value,
            "kind" => kind = value,
            "verify" => verify = (!value.is_empty()).then_some(value),
            "vertical" => vertical = (!value.is_empty()).then_some(value),
            "files" | "read" if !value.is_empty() => {
                let list = if key == "files" {
                    &mut files
                } else {
                    &mut read
                };
                // A one-line list is written as `files: [a, b]`; accept it.
                if value.starts_with('[') {
                    for item in value.trim_matches(['[', ']']).split(',') {
                        let item = strip_quotes(item.trim());
                        if !item.is_empty() {
                            list.push(item);
                        }
                    }
                } else {
                    list.push(value);
                }
            }
            _ => {}
        }
    }

    let mut goal = String::new();
    let mut steps: Vec<String> = Vec::new();
    let mut check: Vec<String> = Vec::new();
    let mut in_check = false;

    for line in &lines[end..] {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed == "---" {
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("GOAL:") {
            goal = rest.trim().to_string();
            continue;
        }
        if trimmed == "CHECK:" {
            in_check = true;
            continue;
        }
        if in_check {
            if let Some(item) = trimmed.strip_prefix("- ") {
                check.push(item.trim().to_string());
            } else {
                // A continuation of the previous check.
                if let Some(last) = check.last_mut() {
                    last.push(' ');
                    last.push_str(trimmed);
                }
            }
            continue;
        }
        if let Some(step) = numbered_step(trimmed) {
            steps.push(step);
        } else if let Some(last) = steps.last_mut() {
            // A continuation of the previous step, such as a pasted error.
            last.push(' ');
            last.push_str(trimmed);
        }
    }

    Ok(Order {
        model,
        kind,
        files,
        read,
        goal,
        steps,
        check,
        verify,
        agent_id: None,
        role: None,
        vertical,
    })
}

/// Pulls the orders out of a reply. An order is a fenced block that parses; a reply that is
/// nothing but an order counts too. Prose is never guessed into an order, because a guess would
/// dispatch work nobody wrote.
pub fn extract_orders(text: &str) -> Vec<String> {
    let mut orders = fenced_blocks(text);
    orders.retain(|block| parse_order(block).is_ok());
    if orders.is_empty() {
        let trimmed = text.trim();
        if !trimmed.is_empty() && parse_order(trimmed).is_ok() {
            orders.push(trimmed.to_string());
        }
    }
    orders
}

/// Blocks written as an order that cannot be read as one, with the reason. Without this the answer
/// looks complete, the reader finds no order and nothing starts.
pub fn unreadable_orders(text: &str) -> Vec<OrderViolation> {
    fenced_blocks(text)
        .iter()
        .filter(|block| {
            let mut lines = block.lines().map(str::trim);
            lines.next() == Some("---")
                && lines.any(|line| line.starts_with("GOAL:") || line.starts_with("model:"))
        })
        .filter_map(|block| parse_order(block).err())
        .map(|violation| {
            let message = format!("An order cannot be read: {}", violation.message);
            OrderViolation::new("shape", message)
        })
        .chain(unfenced_order(text).then(|| {
            OrderViolation::new(
                "shape",
                "An order is written outside a fenced code block, where Kepler does not read it: put \
                 each order between two lines of three backticks.",
            )
        }))
        .collect()
}

/// Whether the prose of a reply carries the head of an order: a `---` line with `model:` or `kind:`
/// right after it, and a `GOAL:` further down. A reply that is one bare order is read as it is.
fn unfenced_order(text: &str) -> bool {
    if parse_order(text.trim()).is_ok() {
        return false;
    }
    let mut fence = 0;
    let mut prose = Vec::new();
    for line in text.lines().map(str::trim) {
        let ticks = line.len() - line.trim_start_matches('`').len();
        if fence == 0 && ticks >= 3 {
            fence = ticks;
        } else if fence > 0 {
            if ticks >= fence && line[ticks..].is_empty() {
                fence = 0;
            }
        } else if !line.is_empty() {
            prose.push(line);
        }
    }
    prose.windows(2).enumerate().any(|(index, pair)| {
        pair[0] == "---"
            && (pair[1].starts_with("model:") || pair[1].starts_with("kind:"))
            && prose[index..].iter().any(|line| line.starts_with("GOAL:"))
    })
}

/// The fenced blocks of a reply, in order.
fn fenced_blocks(text: &str) -> Vec<String> {
    let mut orders = Vec::new();
    let mut current = String::new();
    // Length of the fence that opened the block, and how many blocks are open inside it.
    let mut outer = 0;
    let mut inner = 0;

    for line in text.lines() {
        let trimmed = line.trim();
        let ticks = trimmed.len() - trimmed.trim_start_matches('`').len();
        let info = !trimmed[ticks..].trim().is_empty();
        if outer == 0 {
            if ticks >= 3 {
                outer = ticks;
            }
            continue;
        }
        // An order often carries the code a worker has to write. A fence with a language opens a
        // block inside the order, and the next bare fence closes that block, not the order.
        if ticks >= 3 {
            if info {
                inner += 1;
            } else if inner > 0 {
                inner -= 1;
            } else if ticks >= outer {
                let candidate = current.trim().to_string();
                if !candidate.is_empty() {
                    orders.push(candidate);
                }
                current.clear();
                outer = 0;
                continue;
            }
        }
        current.push_str(line);
        current.push('\n');
    }

    orders
}

/// Parses and validates in one call. The first error is a shape error; the rest are rule breaks.
pub fn validate_order(text: &str) -> Result<Order, Vec<OrderViolation>> {
    let order = parse_order(text).map_err(|violation| vec![violation])?;
    let mut violations = Vec::new();

    if order.model.trim().is_empty() {
        violations.push(OrderViolation::new(
            "model",
            "The order does not name the model that runs it.",
        ));
    }
    if order.kind.trim().is_empty() {
        violations.push(OrderViolation::new(
            "kind",
            "The order does not name its kind: file, agent, report or 3d.",
        ));
    } else if order.kind.trim() == "review" {
        // The dispatcher refuses it, so a plan that carries one must not look valid.
        violations.push(OrderViolation::new(
            "kind",
            "A review order is not needed: every order is reviewed after its worker. Use file, agent, report or 3d.",
        ));
    } else if !ORDER_KINDS.contains(&order.kind.trim()) {
        violations.push(OrderViolation::new(
            "kind",
            format!(
                "Unknown kind \"{}\": use one of {}.",
                order.kind.trim(),
                ORDER_KINDS.join(", ")
            ),
        ));
    }
    // A report order changes nothing, so it has no files to touch: demanding a perimeter refused the
    // read-only plans the Orchestrator is told to write.
    if order.files.is_empty() && order.kind.trim() != "report" {
        violations.push(OrderViolation::new(
            "files",
            "The order has no file perimeter: list the only files the worker may touch.",
        ));
    }
    if order.goal.trim().is_empty() {
        violations.push(OrderViolation::new(
            "goal",
            "The order has no `GOAL:` line.",
        ));
    }
    if order.steps.is_empty() {
        violations.push(OrderViolation::new(
            "steps",
            "The order has no numbered step.",
        ));
    }
    if order.check.is_empty() {
        violations.push(OrderViolation::new(
            "check",
            "The order has no `CHECK:` item: nothing would prove the work.",
        ));
    }
    // The dispatcher refuses an order without a command to run, so the plan must not look valid:
    // the card would offer a launch that can only fail.
    if order.verify.as_deref().unwrap_or("").trim().is_empty() {
        violations.push(OrderViolation::new(
            "verify",
            "The order has no `verify:` command: name the command that proves the work.",
        ));
    }

    // Said before a worker starts: at the end the work could only be left in its copy.
    if order.kind.trim() != "report"
        && changes_rust(&order.files)
        && !compiles_rust(order.verify.as_deref().unwrap_or_default())
    {
        violations.push(OrderViolation::new(
            "compile",
            "The order changes Rust code and its `verify:` never runs the compiler: add `cargo check`, `cargo test` or `cargo clippy` to it.",
        ));
    }
    if order.kind.trim() != "report"
        && order.files.iter().any(|file| is_code(file))
        && only_parses(order.verify.as_deref().unwrap_or_default())
    {
        violations.push(OrderViolation::new(
            "weak_verify",
            "The `verify:` command only reads the code and stays green when the code is wrong: run a test that looks at the result.",
        ));
    }
    for phrase in CHECK_PHRASES {
        if contains_word(&order.goal, phrase) {
            violations.push(OrderViolation::new(
                "goal_is_check",
                format!("`GOAL:` says \"{phrase}\", which is how the work is checked: say what the work changes, and leave the proof to `CHECK:`."),
            ));
        }
    }

    // One step names exactly one file of the perimeter. A step that names none, or two, leaves
    // the worker to decide where the work goes. With a single file there is nothing to decide: the
    // perimeter is that file, and every step works on it.
    if order.files.len() > 1 {
        for (index, step) in order.steps.iter().enumerate() {
            let referenced: Vec<&str> = order
                .files
                .iter()
                .map(String::as_str)
                .filter(|file| mentions_path(step, file))
                .collect();
            if referenced.len() != 1 {
                violations.push(OrderViolation::new(
                    "step_file",
                    format!(
                        "Step {} names {} files of the perimeter; it must name exactly one.",
                        index + 1,
                        referenced.len()
                    ),
                ));
            }
        }
    }

    // A path written in a step must be one the order gave: either writable or read-only.
    let declared: Vec<&str> = order
        .files
        .iter()
        .chain(order.read.iter())
        .map(String::as_str)
        .collect();
    for (index, step) in order.steps.iter().enumerate() {
        for token in backticked(step) {
            // A report reads and writes nothing in the repository, so the paths it mentions are
            // not a perimeter: refusing `Cargo.toml` in a step refused every read-only plan.
            if order.kind.trim() == "report" || !looks_like_path(token) || declared.contains(&token)
            {
                continue;
            }
            violations.push(OrderViolation::new(
                "undeclared_path",
                format!(
                    "Step {} names `{}`, which is neither in `files` nor in `read`.",
                    index + 1,
                    token
                ),
            ));
        }
    }

    for word in CHOICE_WORDS {
        let mut found = false;
        let mut collect = |text: &str| {
            if contains_word(text, word) {
                found = true;
            }
        };
        collect(&order.goal);
        for step in &order.steps {
            collect(step);
        }
        for check in &order.check {
            collect(check);
        }
        if found {
            violations.push(OrderViolation::new(
                "choice",
                format!(
                    "The order leaves a choice with \"{word}\": decide it here and state the answer."
                ),
            ));
        }
    }

    if violations.is_empty() {
        Ok(order)
    } else {
        Err(violations)
    }
}

/// Why the dispatcher would refuse the orders written in an answer, one line per broken rule.
/// Empty when the answer carries no order or every order passes.
pub fn refusal_reasons(answer: &str) -> Vec<String> {
    let mut reasons: Vec<String> = unreadable_orders(answer)
        .into_iter()
        .map(|violation| violation.message)
        .collect();
    for (index, text) in extract_orders(answer).iter().enumerate() {
        if let Err(violations) = validate_order(text) {
            for violation in violations {
                reasons.push(format!("Order {}: {}", index + 1, violation.message));
            }
        }
    }
    reasons
}

/// Whether the orders of `second` correct the plan written in `first`: each file they change was named
/// there. A model asked for a correction can write an older order of the conversation again, and that
/// work was not asked for.
pub fn corrects(first: &str, second: &str) -> bool {
    extract_orders(second)
        .iter()
        .filter_map(|text| parse_order(text).ok())
        .flat_map(|order| order.files)
        .all(|file| mentions_path(first, &file))
}

/// The message that sends a refused plan back to the model for one correction.
pub fn refusal_prompt(reasons: &[String]) -> String {
    let mut text =
        String::from("Kepler checked your plan before running anything and refused it:\n");
    for reason in reasons {
        text.push_str("- ");
        text.push_str(reason);
        text.push('\n');
    }
    text.push_str(
        "\nCorrect these orders and no other: an earlier order of the conversation is not asked again. \
         Reply with the corrected order blocks only, each in its own fenced block in the shape \
         you were given, then one short sentence in the owner's language saying what you changed. \
         Do not repeat any action and do not say that something is running.",
    );
    text
}

fn numbered_step(line: &str) -> Option<String> {
    let (number, rest) = line.split_once('.')?;
    if number.is_empty() || !number.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let rest = rest.trim();
    if rest.is_empty() {
        return None;
    }
    Some(rest.to_string())
}

fn strip_quotes(value: &str) -> String {
    let value = value.trim();
    // Only a pair that wraps the whole value: `grep -q "x"` ends with a quote and keeps it.
    for quote in ['"', '\''] {
        if let Some(inner) = value
            .strip_prefix(quote)
            .and_then(|rest| rest.strip_suffix(quote))
        {
            return inner.trim().to_string();
        }
    }
    value.to_string()
}

fn backticked(text: &str) -> Vec<&str> {
    text.split('`')
        .enumerate()
        .filter(|(index, _)| index % 2 == 1)
        .map(|(_, token)| token.trim())
        .filter(|token| !token.is_empty())
        .collect()
}

/// Whether `step` names `file` as a path of its own. `calc.py` is not named by `test_calc.py` or by
/// `src/calc.py`: the characters around the match must not continue a path.
/// Whether any of `files` is part of a Rust build.
pub fn changes_rust(files: &[String]) -> bool {
    files.iter().any(|file| {
        let name = file.rsplit('/').next().unwrap_or(file);
        name.ends_with(".rs") || name == "Cargo.toml" || name == "Cargo.lock"
    })
}

fn mentions_path(step: &str, file: &str) -> bool {
    let continues = |c: char| c.is_alphanumeric() || matches!(c, '_' | '-' | '/');
    step.match_indices(file).any(|(start, _)| {
        let before = step[..start].chars().next_back();
        let mut after = step[start + file.len()..].chars();
        let next = after.next();
        let extends = match next {
            Some('.') => after.next().is_some_and(char::is_alphanumeric),
            Some(c) => continues(c),
            None => false,
        };
        !extends && !before.is_some_and(|c| continues(c) || c == '.')
    })
}

fn looks_like_path(token: &str) -> bool {
    // Quoted code such as `return a / b` has a slash and spaces: it is code, not a path. A path with
    // a space in it is not one a worker can be given by name.
    if token.chars().any(char::is_whitespace) {
        return false;
    }
    let lower = token.to_ascii_lowercase();
    if SOURCE_SUFFIXES.iter().any(|suffix| lower.ends_with(suffix)) {
        return true;
    }
    // A slash alone does not make a path: `Seller/Buyer` and `application/json` are words. With a
    // slash, a path ends in a name with an extension. Any other file a worker touches is still
    // refused after its work, when Kepler compares the changes with the perimeter.
    token.rsplit_once('/').is_some_and(|(_, name)| {
        name.rsplit_once('.')
            .is_some_and(|(_, end)| !end.is_empty() && end.chars().all(char::is_alphanumeric))
    })
}

fn contains_word(haystack: &str, needle: &str) -> bool {
    let haystack = haystack.to_ascii_lowercase();
    if needle.contains(' ') {
        return haystack.contains(needle);
    }
    haystack
        .split(|c: char| !c.is_ascii_alphanumeric())
        .any(|word| word == needle)
}

#[cfg(test)]
mod tests {
    use super::*;

    const VALID: &str = r#"---
model: opencode/nemotron-3-nano
kind: file
files:
  - src/greet.rs
  - src/greet_test.rs
read: src/lib.rs
verify: cargo test
---
GOAL: `greet` returns the name it is given.
1. Create `src/greet.rs` with `pub fn greet(name: &str) -> String`.
2. In `src/greet_test.rs` write one test that calls `greet("ciro")`.
CHECK:
- `greet` is exported from `src/greet.rs`.
- The test in `src/greet_test.rs` passes.
"#;

    fn rules(violations: &[OrderViolation]) -> Vec<&str> {
        violations.iter().map(|v| v.rule.as_str()).collect()
    }

    #[test]
    fn quotes_are_removed_only_when_they_wrap_the_value() {
        assert_eq!(strip_quotes("\"README.md\""), "README.md");
        assert_eq!(strip_quotes("'a'"), "a");
        assert_eq!(
            strip_quotes("tail -n 1 README.md | grep -q \"ok\""),
            "tail -n 1 README.md | grep -q \"ok\""
        );
    }

    #[test]
    fn accepts_a_complete_order() {
        let order = validate_order(VALID).expect("valid order");
        assert_eq!(order.model, "opencode/nemotron-3-nano");
        assert_eq!(order.kind, "file");
        assert_eq!(order.files.len(), 2);
        assert_eq!(order.read, vec!["src/lib.rs"]);
        assert_eq!(order.steps.len(), 2);
        assert_eq!(order.check.len(), 2);
        assert!(order.mandate().contains("CHECK:"));
        assert!(
            order.mandate().starts_with("# Rules every worker loads"),
            "every mandate carries the shared rules"
        );
    }

    #[test]
    fn rejects_an_order_without_a_numbered_step() {
        let text = VALID
            .replace(
                "1. Create `src/greet.rs` with `pub fn greet(name: &str) -> String`.",
                "Create the function.",
            )
            .replace(
                "2. In `src/greet_test.rs` write one test that calls `greet(\"ciro\")`.",
                "Write the test.",
            );
        let violations = validate_order(&text).expect_err("no numbered step");
        assert!(rules(&violations).contains(&"steps"));
    }

    #[test]
    fn rejects_an_order_without_check() {
        let text = VALID.split("CHECK:").next().expect("head");
        let violations = validate_order(text).expect_err("no check");
        assert!(rules(&violations).contains(&"check"));
    }

    #[test]
    fn rejects_every_choice_leaving_word() {
        for word in CHOICE_WORDS {
            let text = VALID.replace(
                "GOAL: `greet` returns the name it is given.",
                &format!("GOAL: {word} what `greet` does."),
            );
            let violations = validate_order(&text).expect_err("choice word");
            assert!(
                rules(&violations).contains(&"choice"),
                "{word} was accepted"
            );
        }
    }

    #[test]
    fn rejects_a_step_that_names_no_file_or_two() {
        let none = VALID.replace(
            "1. Create `src/greet.rs` with `pub fn greet(name: &str) -> String`.",
            "1. Write the function.",
        );
        assert!(rules(&validate_order(&none).expect_err("no file")).contains(&"step_file"));

        let two = VALID.replace(
            "1. Create `src/greet.rs` with `pub fn greet(name: &str) -> String`.",
            "1. Create `src/greet.rs` and `src/greet_test.rs`.",
        );
        assert!(rules(&validate_order(&two).expect_err("two files")).contains(&"step_file"));
    }

    #[test]
    fn rejects_an_order_without_a_verify_command() {
        // The dispatcher refuses such an order at launch; a plan that carries one must not look
        // valid, or the card offers a launch that can only fail.
        let without = VALID.replace("verify: cargo test\n", "");
        assert!(rules(&validate_order(&without).expect_err("no verify")).contains(&"verify"));
        let blank = VALID.replace("verify: cargo test", "verify:");
        assert!(rules(&validate_order(&blank).expect_err("blank verify")).contains(&"verify"));
        validate_order(VALID).expect("the same order with a verify command is valid");
    }

    #[test]
    fn a_file_is_not_named_by_a_longer_path_that_ends_with_it() {
        // `calc.py` and `test_calc.py` are two files; a step on one of them names exactly one.
        let text = "---\nmodel: auto\nkind: file\nfiles:\n- calc.py\n- test_calc.py\nread:\n- calc.py\nverify: python -m pytest -q\n---\nGOAL: divide rejects zero.\n1. In `calc.py`, raise `ValueError` when the divisor is zero.\n2. In `test_calc.py`, add a test for the zero divisor.\nCHECK:\n- `python -m pytest -q` passes.";
        assert!(
            validate_order(text).is_ok(),
            "{:?}",
            validate_order(text)
                .err()
                .map(|v| rules(&v).iter().map(|r| r.to_string()).collect::<Vec<_>>())
        );
        assert!(mentions_path("edit `src/calc.py` now", "src/calc.py"));
        assert!(mentions_path("edit calc.py.", "calc.py"));
        assert!(!mentions_path("edit `src/calc.py`", "calc.py"));
        assert!(!mentions_path("edit `test_calc.py`", "calc.py"));
        assert!(!mentions_path("edit calc.pyc", "calc.py"));
        assert!(mentions_path("calc.py", "calc.py"));
    }

    #[test]
    fn quoted_code_with_a_slash_is_not_taken_for_a_path() {
        let text = "---\nmodel: auto\nkind: file\nfiles:\n- calc.py\nread:\n- calc.py\nverify: python -m pytest -q\n---\nGOAL: divide rejects zero.\n1. In `calc.py`, before `return a / b`, raise when `b / 1` is zero.\nCHECK:\n- `python -m pytest -q` passes.";
        assert!(
            validate_order(text).is_ok(),
            "{:?}",
            validate_order(text)
                .err()
                .map(|v| v.iter().map(|x| x.rule.clone()).collect::<Vec<_>>())
        );
        assert!(!looks_like_path("return a / b"));
        assert!(looks_like_path("src/main.rs"));
        assert!(looks_like_path("calc.py"));
    }

    #[test]
    fn accepts_steps_that_leave_a_single_file_implicit() {
        // One file is not a choice: the perimeter already says where the work goes.
        let single = "---\nmodel: coder\nkind: file\nfiles:\n- src/greet.rs\nread:\n- src/greet.rs\nverify: cargo test\n---\nGOAL: `greet` returns the name it is given.\n1. Create the function with `pub fn greet(name: &str) -> String`.\n2. Add the doc comment above it.\nCHECK:\n- `cargo test` passes.\n";
        let order = validate_order(single).expect("a single-file order is unambiguous");
        assert_eq!(order.files, vec!["src/greet.rs".to_string()]);
    }

    #[test]
    fn rejects_a_path_the_order_did_not_give() {
        let text = VALID.replace(
            "1. Create `src/greet.rs` with `pub fn greet(name: &str) -> String`.",
            "1. Create `src/greet.rs` and change `src/secret.rs`.",
        );
        let violations = validate_order(&text).expect_err("undeclared path");
        assert!(rules(&violations).contains(&"undeclared_path"));
    }

    #[test]
    fn rejects_a_missing_shape_and_unknown_kind() {
        assert_eq!(parse_order("GOAL: nothing").unwrap_err().rule, "shape");

        let text = VALID.replace("kind: file", "kind: whatever");
        assert!(rules(&validate_order(&text).expect_err("kind")).contains(&"kind"));

        let text = VALID.replace("model: opencode/nemotron-3-nano", "model:");
        assert!(rules(&validate_order(&text).expect_err("model")).contains(&"model"));
    }

    #[test]
    fn a_report_order_needs_no_file_perimeter_but_a_file_order_does() {
        let report = "---\nmodel: auto\nkind: report\nverify: cargo metadata --no-deps --format-version 1\n---\nGOAL: the owner has a list of every crate.\n1. Run `cargo metadata --no-deps --format-version 1` and list each member.\nCHECK:\n- `cargo metadata --no-deps --format-version 1` passes.\n";
        validate_order(report).expect("a read-only report names no file");
        let file = report.replace("kind: report", "kind: file");
        assert!(rules(&validate_order(&file).expect_err("no files")).contains(&"files"));
    }

    #[test]
    fn a_report_may_name_paths_it_reads_but_a_file_order_may_not() {
        let report = "---\nmodel: auto\nkind: report\nverify: cargo metadata --no-deps --format-version 1\n---\nGOAL: the owner has a list of every crate.\n1. Read `Cargo.toml` and each crate's `src/lib.rs`.\nCHECK:\n- `cargo metadata --no-deps --format-version 1` passes.\n";
        validate_order(report).expect("a report may name what it reads");
        let file = report.replace("kind: report", "kind: file\nfiles:\n- out.txt");
        assert!(rules(&validate_order(&file).expect_err("undeclared")).contains(&"undeclared_path"));
    }

    #[test]
    fn a_check_that_only_reads_the_code_is_refused() {
        let order = |file: &str, verify: &str| {
            format!("---\nmodel: auto\nkind: file\nfiles:\n- {file}\nverify: {verify}\n---\nGOAL: quarter returns a fourth.\n1. In `{file}`, write it.\nCHECK:\n- `quarter(8)` is 2.")
        };
        let weak = validate_order(&order("calc.py", "python3 -m py_compile calc.py"));
        assert!(rules(&weak.expect_err("weak")).contains(&"weak_verify"));
        validate_order(&order("calc.py", "python3 test_calc.py")).expect("a test");
        validate_order(&order("NOTES.md", "echo done")).expect("no code to prove");
    }

    #[test]
    fn a_correction_is_about_the_files_of_the_refused_plan() {
        let order = |file: &str| {
            format!("```\n---\nmodel: auto\nkind: file\nfiles:\n- calc.py\n- {file}\nverify: true\n---\nGOAL: done.\n1. In `{file}`, write it.\nCHECK:\n- `true` passes.\n```")
        };
        let refused = "GOAL: NOTES.md says what `calc.py` is for.\n1. Write NOTES.md.";
        assert!(corrects(refused, &order("NOTES.md")));
        assert!(!corrects(refused, &order("test_triple.py")));
    }

    #[test]
    fn a_refused_plan_is_turned_into_a_message_for_the_model() {
        let answer = "Here is the plan.\n\n```\n---\nmodel: auto\nkind: file\n---\nGOAL: do it.\n1. Do it.\nCHECK:\n- It is done.\n```\n";
        let reasons = refusal_reasons(answer);
        assert!(
            reasons
                .iter()
                .any(|r| r.starts_with("Order 1: The order has no file perimeter")),
            "{reasons:?}"
        );
        let prompt = refusal_prompt(&reasons);
        assert!(
            prompt.contains("refused it") && prompt.contains("- Order 1:"),
            "{prompt}"
        );
        assert!(refusal_reasons("No order here, only prose.").is_empty());
        assert!(refusal_reasons(&format!("```\n{VALID}```")).is_empty());
    }

    #[test]
    fn a_report_order_is_valid() {
        let text = VALID.replace("kind: file", "kind: report");
        validate_order(&text).expect("a report order passes the rules");
    }

    #[test]
    fn a_review_order_is_not_valid_because_the_dispatcher_refuses_it() {
        let text = VALID.replace("kind: file", "kind: review");
        let violations = validate_order(&text).expect_err("review");
        assert!(rules(&violations).contains(&"kind"));
        assert!(violations
            .iter()
            .any(|violation| violation.message.contains("not needed")));
    }

    #[test]
    fn extracts_orders_from_a_reply() {
        let reply = format!(
            "Here is the plan.\n\n```\n{}\n```\n\nTwo points remain open.\n",
            VALID.trim_end()
        );
        let orders = extract_orders(&reply);
        assert_eq!(orders.len(), 1, "one fenced block is one order");
        assert!(validate_order(&orders[0]).is_ok());

        let prose = "Here is the plan, with no blocks.";
        assert!(
            extract_orders(prose).is_empty(),
            "prose that is not an order is not dispatched"
        );

        // A reply that is nothing but an order still counts.
        assert_eq!(extract_orders(VALID).len(), 1);
    }

    #[test]
    fn a_forgotten_or_misplaced_second_delimiter_does_not_lose_the_order() {
        let second = VALID.match_indices("---").nth(1).expect("closing").0;
        let open = format!("{}{}", &VALID[..second], &VALID[second + 4..]);
        let expected = parse_order(VALID).expect("order");
        for written in [open.trim_end().to_string(), format!("{open}---")] {
            let orders = extract_orders(&format!("I start it.\n\n```\n{written}\n```\n"));
            assert_eq!(orders.len(), 1, "{written}");
            assert_eq!(validate_order(&orders[0]).expect("valid"), expected);
        }
    }

    #[test]
    fn an_order_that_cannot_be_read_is_refused_and_not_ignored() {
        let reply = "I start it.\n\n```\n---\nmodel: auto\nkind: file\nDo the thing.\n```\n";
        assert!(extract_orders(reply).is_empty());
        let reasons = refusal_reasons(reply);
        assert_eq!(reasons.len(), 1, "{reasons:?}");
        assert!(reasons[0].contains("not closed"), "{reasons:?}");
        // A block that only shows something is not an order.
        assert!(refusal_reasons("```\n---\ntitle: a page\n```").is_empty());
    }

    #[test]
    fn an_order_outside_a_fenced_block_is_refused_and_not_ignored() {
        let bare = VALID.trim_end();
        for reply in [
            format!("I send two orders.\n\n{bare}\n\n{bare}\n"),
            // One order in a block does not hide the one beside it.
            format!("I send two orders.\n\n```\n{bare}\n```\n\n{bare}\n"),
        ] {
            let reasons = refusal_reasons(&reply);
            assert_eq!(reasons.len(), 1, "{reasons:?}");
            assert!(reasons[0].contains("outside a fenced"), "{reasons:?}");
        }
        for fine in [
            VALID.to_string(),
            format!("Plan.\n\n```\n{bare}\n```\n\n---\nDone.\n"),
            "Some notes.\n\n---\n\nmodel: the word alone is not an order.\n".to_string(),
        ] {
            assert!(refusal_reasons(&fine).is_empty(), "{fine}");
        }
    }

    #[test]
    fn a_word_with_a_slash_is_not_taken_for_a_file() {
        for word in ["Seller/Buyer", "application/json", "and/or"] {
            let text = VALID.replace("`pub fn greet(name: &str) -> String`", &format!("`{word}`"));
            assert_ne!(text, VALID);
            assert!(validate_order(&text).is_ok(), "{word}");
        }
        for path in ["src/other.rs", "deploy/unit.service", "notes.md"] {
            let text = VALID.replace("`pub fn greet(name: &str) -> String`", &format!("`{path}`"));
            let violations = validate_order(&text).expect_err(path);
            assert!(rules(&violations).contains(&"undeclared_path"), "{path}");
        }
    }

    #[test]
    fn a_code_block_inside_an_order_does_not_cut_it() {
        let inner = VALID.replace(
            "CHECK:",
            "Add exactly this:\n```markdown\nStart with `npm start`.\n```\nCHECK:",
        );
        for fence in ["```", "````"] {
            let reply = format!(
                "Piano.\n\n{fence}\n{}\n{fence}\n\nFine.\n",
                inner.trim_end()
            );
            let orders = extract_orders(&reply);
            assert_eq!(orders.len(), 1, "fence {fence}");
            assert!(
                validate_order(&orders[0]).is_ok(),
                "fence {fence}: {}",
                orders[0]
            );
            assert!(orders[0].contains("Start with"), "the inner block stays");
        }

        // A longer outer fence also keeps a bare inner block.
        let bare = VALID.replace("CHECK:", "```\nnpm start\n```\nCHECK:");
        let orders = extract_orders(&format!("````\n{}\n````\n", bare.trim_end()));
        assert_eq!(orders.len(), 1);
        assert!(validate_order(&orders[0]).is_ok());

        // Two orders stay two.
        let two = format!("```\n{0}\n```\n```\n{0}\n```\n", VALID.trim_end());
        assert_eq!(extract_orders(&two).len(), 2);
    }

    #[test]
    fn rejects_an_order_without_files() {
        let text = VALID
            .replace("files:\n  - src/greet.rs\n  - src/greet_test.rs\n", "")
            .replace("`src/greet.rs`", "the file")
            .replace("`src/greet_test.rs`", "the test file");
        let violations = validate_order(&text).expect_err("no files");
        assert!(rules(&violations).contains(&"files"));
    }

    #[test]
    fn a_check_that_never_calls_the_compiler_does_not_compile_rust() {
        assert!(changes_rust(&["crates/a/src/lib.rs".to_string()]));
        assert!(changes_rust(&["Cargo.toml".to_string()]));
        assert!(!changes_rust(&["docs/rs.md".to_string()]));
        for command in [
            "cargo test",
            "cd rust && CARGO_BUILD_JOBS=2 nice cargo +stable --locked check -p a",
            "test -s a.rs; ~/.cargo/bin/cargo clippy",
            "cargo run -p a -- --help",
            "cargo doc --no-deps",
        ] {
            assert!(compiles_rust(command), "{command}");
        }
        for command in [
            "printf '%s' 'aa  src/lib.rs' | sha256sum -c -",
            "grep -q cargo src/lib.rs && echo test",
            "cargo fmt --check",
            "cargo metadata --no-deps",
        ] {
            assert!(!compiles_rust(command), "{command}");
        }
    }

    #[test]
    fn rust_without_a_compiler_and_a_goal_that_is_a_check_are_refused_before_the_start() {
        let rules = |text: &str| -> Vec<String> {
            let refused = validate_order(text).err().unwrap_or_default();
            refused
                .into_iter()
                .map(|violation| violation.rule)
                .collect()
        };
        assert!(rules(VALID).is_empty(), "{:?}", rules(VALID));
        let unbuilt = VALID.replace("verify: cargo test", "verify: sha256sum -c list");
        assert_eq!(rules(&unbuilt), ["compile"]);
        let goal = VALID.lines().find(|line| line.starts_with("GOAL:"));
        let check = "GOAL: both files are identical, byte for byte, to the tested code.";
        let checked = VALID.replace(goal.expect("goal"), check);
        assert_eq!(rules(&checked), ["goal_is_check"]);
    }
}
