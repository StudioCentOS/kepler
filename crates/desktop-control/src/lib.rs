//! The fast lane of the voice assistant: sentences that need no model.
//!
//! A sentence matches as a whole or not at all, so "do not close the window" is never read as
//! "close the window". Anything unknown returns `None` and goes to the planner. Commands are
//! argument vectors: no shell ever sees what was said.

/// Longest text that "scrivi ..." will type.
const MAX_TYPED: usize = 500;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Terminal,
    Browser,
    Workspace(u8),
    NextWorkspace,
    PreviousWorkspace,
    CloseWindow,
    Fullscreen,
    Type(String),
}

impl Action {
    /// Closing a window can lose unsaved work: the caller asks before doing it.
    pub fn needs_confirmation(&self) -> bool {
        matches!(self, Action::CloseWindow)
    }

    /// Program and arguments that perform the action on Omarchy (Hyprland with Lua dispatchers).
    pub fn command(&self) -> Vec<String> {
        let dispatch = |lua: String| vec!["hyprctl".into(), "dispatch".into(), lua];
        match self {
            Action::Terminal => vec!["omarchy-launch-terminal".into()],
            Action::Browser => vec!["omarchy-launch-browser".into()],
            Action::Workspace(n) => dispatch(format!("hl.dsp.focus({{ workspace = \"{n}\" }})")),
            Action::NextWorkspace => dispatch("hl.dsp.focus({ workspace = \"m+1\" })".into()),
            Action::PreviousWorkspace => dispatch("hl.dsp.focus({ workspace = \"m-1\" })".into()),
            Action::CloseWindow => dispatch("hl.dsp.window.close()".into()),
            Action::Fullscreen => {
                dispatch("hl.dsp.window.fullscreen({ mode = \"fullscreen\" })".into())
            }
            Action::Type(text) => vec!["wtype".into(), "--".into(), text.clone()],
        }
    }
}

fn number(word: &str) -> Option<u8> {
    const WORDS: [&str; 10] = [
        "uno", "due", "tre", "quattro", "cinque", "sei", "sette", "otto", "nove", "dieci",
    ];
    let spoken = WORDS.iter().position(|w| *w == word).map(|i| i as u8 + 1);
    let n = spoken.or_else(|| word.parse().ok())?;
    (1..=20).contains(&n).then_some(n)
}

/// Reads one transcribed Italian sentence.
pub fn parse(sentence: &str) -> Option<Action> {
    let clean = sentence.trim().trim_end_matches(['.', '!', '?']).trim_end();

    // What follows "scrivi" is typed as it was said, capitals included.
    if let Some((first, rest)) = clean.split_once(char::is_whitespace) {
        if first.eq_ignore_ascii_case("scrivi") {
            let text: String = rest.trim().chars().filter(|c| !c.is_control()).collect();
            let fits = !text.is_empty() && text.chars().count() <= MAX_TYPED;
            return fits.then_some(Action::Type(text));
        }
    }

    let lower = clean.to_lowercase();
    let words: Vec<&str> = lower.split_whitespace().collect();
    match words.as_slice() {
        ["apri", "il", "terminale"] | ["apri", "terminale"] | ["apri", "un", "terminale"] => {
            Some(Action::Terminal)
        }
        ["apri", "il", "browser"] | ["apri", "browser"] => Some(Action::Browser),
        ["chiudi", "la", "finestra"] | ["chiudi", "finestra"] => Some(Action::CloseWindow),
        ["schermo", "intero"] | ["a", "schermo", "intero"] | ["a", "tutto", "schermo"] => {
            Some(Action::Fullscreen)
        }
        ["area", "successiva"] | ["prossima", "area"] => Some(Action::NextWorkspace),
        ["area", "precedente"] => Some(Action::PreviousWorkspace),
        ["area", n] | ["vai", "all'area", n] | ["vai", "area", n] | ["vai", "nell'area", n] => {
            number(n).map(Action::Workspace)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_sentences_become_actions() {
        assert_eq!(parse("Apri il terminale."), Some(Action::Terminal));
        assert_eq!(parse("apri browser"), Some(Action::Browser));
        assert_eq!(parse("Vai all'area tre"), Some(Action::Workspace(3)));
        assert_eq!(parse("area 11"), Some(Action::Workspace(11)));
        assert_eq!(parse("Schermo intero!"), Some(Action::Fullscreen));
        assert_eq!(parse("area precedente"), Some(Action::PreviousWorkspace));
    }

    #[test]
    fn anything_else_goes_to_the_planner() {
        for sentence in [
            "",
            "non chiudere la finestra",
            "apri il terminale e cancella tutto",
            "area 0",
            "area 99",
            "scrivi",
        ] {
            assert_eq!(parse(sentence), None, "{sentence:?}");
        }
    }

    #[test]
    fn typed_text_is_one_argument_after_the_separator() {
        let action = parse("Scrivi Ciao; rm -rf / $(id)").expect("a typing action");
        assert_eq!(action.command(), ["wtype", "--", "Ciao; rm -rf / $(id)"]);
        assert_eq!(parse(&format!("scrivi {}", "a".repeat(501))), None);
    }

    #[test]
    fn only_closing_a_window_asks_first() {
        assert!(Action::CloseWindow.needs_confirmation());
        assert!(!Action::Workspace(2).needs_confirmation());
        assert_eq!(
            Action::Workspace(2).command(),
            ["hyprctl", "dispatch", "hl.dsp.focus({ workspace = \"2\" })"]
        );
    }
}
