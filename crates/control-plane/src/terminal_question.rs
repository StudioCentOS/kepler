//! The question an agent asks in its terminal, read from the screen: the lines to choose from, and which one is
//! marked. A person answers with one of those lines, so the keys are counted here and never come from a caller.

use serde::Serialize;
use sha2::{Digest, Sha256};
use utoipa::ToSchema;

/// The pointer in front of the marked line.
const POINTER: char = '❯';
/// How much above the lines still belongs to what is asked: the command, the file, the difference to allow.
const ABOVE: usize = 60;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct TerminalQuestion {
    /// The lines to choose from, as they are written.
    pub options: Vec<String>,
    /// Stands for the whole question. An answer brings it back: when the screen asks something else, it is refused.
    pub mark: String,
    /// The line that is marked now.
    #[serde(skip)]
    marked: usize,
}

/// Where the words of a line begin, and the words. The pointer counts as a space.
fn words(line: &str) -> (usize, String) {
    let line = line.replacen(POINTER, " ", 1);
    let start = line
        .chars()
        .take_while(|letter| letter.is_whitespace())
        .count();
    (start, line.trim().to_string())
}

impl TerminalQuestion {
    /// The last question on a screen, or nothing when its shape is not a plain list with one line marked.
    pub fn on(screen: &str) -> Option<Self> {
        let lines: Vec<&str> = screen.lines().collect();
        let at = lines
            .iter()
            .rposition(|line| line.trim_start().starts_with(POINTER))?;
        let (column, _) = words(lines[at]);
        // A line further right goes on with the option above it. An empty one, or one further left, ends the list.
        let belongs = |line: &&&str| {
            let (start, text) = words(line);
            !text.is_empty() && start >= column
        };
        let above = lines[..at].iter().rev().take_while(belongs).count();
        let below = lines[at + 1..].iter().take_while(belongs).count();
        let list = &lines[at - above..=at + below];
        let mut options = Vec::new();
        let mut marked = 0;
        for line in list {
            let (start, text) = words(line);
            if start == column {
                if line.trim_start().starts_with(POINTER) {
                    marked = options.len();
                }
                options.push(text);
            }
        }
        // Boxes to tick need more than one key, so they stay in the terminal.
        let ticks = |option: &String| {
            let text =
                option.trim_start_matches(|c: char| c.is_ascii_digit() || c == '.' || c == ' ');
            text.starts_with(['[', '☐', '☑', '☒'])
        };
        if options.len() < 2 || options.iter().any(ticks) {
            return None;
        }
        // The pointer may move while the question stays the same, so it is not part of the mark.
        let asked: Vec<String> = lines[(at - above).saturating_sub(ABOVE)..=at + below]
            .iter()
            .map(|line| words(line).1)
            .collect();
        let mark = format!("{:x}", Sha256::digest(asked.join("\n").as_bytes()));
        Some(Self {
            options,
            mark,
            marked,
        })
    }

    /// The keys from the marked line to this one, and the one that confirms.
    pub fn keys(&self, option: usize) -> Option<Vec<&'static str>> {
        if option >= self.options.len() {
            return None;
        }
        let way = if option > self.marked { "down" } else { "up" };
        let mut keys = vec![way; option.abs_diff(self.marked)];
        keys.push("enter");
        Some(keys)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TRUST: &str = "────\n Trust this folder?\n\n /work/shop\n\n ❯ No, exit\n   Yes, I trust this folder\n\n enter to confirm · esc to cancel\n";
    const ALLOW: &str = "❯ bake\n\n Bash command\n   rm crumbs\n Do you want to proceed?\n   1. Yes\n ❯ 2. Yes, and don't ask again\n      for this folder\n   3. No\n\n Esc to cancel";

    #[test]
    fn the_lines_to_choose_from_are_read_and_the_keys_are_counted() {
        let trust = TerminalQuestion::on(TRUST).expect("question");
        assert_eq!(trust.options, ["No, exit", "Yes, I trust this folder"]);
        assert_eq!(trust.keys(0), Some(vec!["enter"]));
        assert_eq!(trust.keys(1), Some(vec!["down", "enter"]));
        assert_eq!(trust.keys(2), None);
        let allow = TerminalQuestion::on(ALLOW).expect("question");
        assert_eq!(
            allow.options,
            ["1. Yes", "2. Yes, and don't ask again", "3. No"]
        );
        assert_eq!(allow.keys(0), Some(vec!["up", "enter"]));
        assert_eq!(allow.keys(2), Some(vec!["down", "enter"]));
    }

    #[test]
    fn the_mark_follows_the_question_and_not_the_pointer() {
        let mark = |screen: &str| TerminalQuestion::on(screen).expect("question").mark;
        let moved = ALLOW
            .replace("   1. Yes", " ❯ 1. Yes")
            .replace(" ❯ 2.", "   2.");
        assert_eq!(mark(ALLOW), mark(&moved));
        // Same choices, another command: the yes was for the first one.
        assert_ne!(mark(ALLOW), mark(&ALLOW.replace("rm crumbs", "rm shop")));
    }

    #[test]
    fn what_is_not_a_plain_list_is_not_answered() {
        for screen in [
            "",
            "❯ \n────",
            "❯ go on\n\n working",
            " ❯ 1. [ ] Bread\n   2. [x] Cake\n",
            " ❯ ☐ Bread\n   ☐ Cake\n",
        ] {
            assert_eq!(TerminalQuestion::on(screen), None, "{screen:?}");
        }
    }
}
