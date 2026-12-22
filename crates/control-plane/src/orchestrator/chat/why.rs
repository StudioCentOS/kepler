//! Why an answer came out as it did: what the model was given, kept with the turn.
//!
//! The record holds names and sizes, never the text. The instructions are long, they may quote the
//! project's files, and every member who can open the thread can read this record.

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::brain::prompt::UsedNote;

/// One block of the instructions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ContextPart {
    pub name: String,
    pub chars: usize,
}

/// What the model was given for one answer.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct TurnContext {
    pub parts: Vec<ContextPart>,
    /// Brain notes, mental models and lessons that fitted in the instructions.
    pub notes: Vec<UsedNote>,
    /// Earlier messages of the conversation sent along with the new one.
    #[serde(rename = "historyTurns")]
    pub history_turns: usize,
}

/// The instructions of a turn as they are put together, with a record of each block.
#[derive(Debug, Default)]
pub struct Instructions {
    text: String,
    context: TurnContext,
}

impl Instructions {
    pub fn add(&mut self, name: &str, block: Option<String>) {
        let Some(block) = block.filter(|block| !block.trim().is_empty()) else {
            return;
        };
        if !self.text.is_empty() {
            self.text.push_str("\n\n");
        }
        self.context.parts.push(ContextPart {
            name: name.to_string(),
            chars: block.chars().count(),
        });
        self.text.push_str(&block);
    }

    pub fn add_notes(&mut self, notes: Option<(String, Vec<UsedNote>)>) {
        if let Some((text, used)) = notes {
            self.add("Brain notes and lessons", Some(text));
            self.context.notes = used;
        }
    }

    pub fn finish(mut self, history_turns: usize) -> (String, TurnContext) {
        self.context.history_turns = history_turns;
        (self.text, self.context)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_block_is_recorded_once_and_an_absent_one_is_not() {
        let mut instructions = Instructions::default();
        instructions.add("Agent", Some("You plan.".into()));
        instructions.add("Team", None);
        instructions.add("Board", Some("  ".into()));
        instructions.add("Project", Some("àè".into()));
        let (text, context) = instructions.finish(3);
        assert_eq!(text, "You plan.\n\nàè");
        let parts: Vec<(&str, usize)> = context
            .parts
            .iter()
            .map(|part| (part.name.as_str(), part.chars))
            .collect();
        assert_eq!(parts, [("Agent", 9), ("Project", 2)]);
        assert_eq!(context.history_turns, 3);
    }
}
