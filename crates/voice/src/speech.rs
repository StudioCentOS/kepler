//! The answer of a model, made fit for a voice: whole sentences, as soon as each is finished, without
//! code, links, lists marks and paths.

#[derive(Default)]
pub struct Sentences {
    pending: String,
    code: bool,
}

impl Sentences {
    /// Adds a piece of the answer and returns the sentences it finished.
    pub fn push(&mut self, piece: &str) -> Vec<String> {
        self.pending.push_str(piece);
        let mut out = Vec::new();
        while let Some(end) = sentence_end(&self.pending) {
            let sentence: String = self.pending.drain(..end).collect();
            out.extend(self.clean(&sentence));
        }
        out
    }

    /// The last sentence, which may have no full stop.
    pub fn finish(&mut self) -> Option<String> {
        let last = std::mem::take(&mut self.pending);
        let spoken = self.clean(&last);
        self.code = false;
        spoken
    }

    fn clean(&mut self, sentence: &str) -> Option<String> {
        if sentence.trim_start().starts_with("```") {
            self.code = !self.code;
            return None;
        }
        if self.code {
            return None;
        }
        let mut words = Vec::new();
        for word in sentence.split_whitespace() {
            let unmarked: String = word.chars().filter(|c| !"*`#>\"".contains(*c)).collect();
            let bare = unmarked
                .trim_matches(|c: char| "_()[]".contains(c))
                .to_string();
            let path = bare.starts_with('/')
                || bare.starts_with("~/")
                || bare.contains("://")
                || bare.matches('/').count() > 1;
            if !path && bare.chars().any(char::is_alphanumeric) {
                words.push(bare);
            }
        }
        (!words.is_empty()).then(|| as_said(&words.join(" ")))
    }
}

/// A zero between letters is a letter in disguise: "er0s" is read "eros".
fn as_said(text: &str) -> String {
    let letters: Vec<char> = text.chars().collect();
    let letter = |at: Option<usize>| {
        at.and_then(|n| letters.get(n))
            .is_some_and(|c| c.is_alphabetic())
    };
    let said = |(at, c): (usize, &char)| {
        if *c == '0' && letter(at.checked_sub(1)) && letter(Some(at + 1)) {
            'o'
        } else {
            *c
        }
    };
    letters.iter().enumerate().map(said).collect()
}

/// Where the first finished sentence ends. A dot between digits or letters ("3.5", "main.rs") is not an end.
fn sentence_end(text: &str) -> Option<usize> {
    let mut chars = text.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        let after = at + c.len_utf8();
        if c == '\n' {
            return Some(after);
        }
        let ends = matches!(c, '.' | '!' | '?' | ';' | ':' | '…');
        if ends && chars.peek().is_some_and(|(_, next)| next.is_whitespace()) {
            return Some(after);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(pieces: &[&str]) -> Vec<String> {
        let mut sentences = Sentences::default();
        let mut out: Vec<String> = pieces.iter().flat_map(|p| sentences.push(p)).collect();
        out.extend(sentences.finish());
        out
    }

    #[test]
    fn a_sentence_is_ready_before_the_answer_ends() {
        let mut sentences = Sentences::default();
        assert!(sentences.push("Version 3.5 is").is_empty());
        assert_eq!(
            sentences.push(" out. And").as_slice(),
            ["Version 3.5 is out."]
        );
        assert_eq!(sentences.finish().as_deref(), Some("And"));
    }

    #[test]
    fn code_paths_and_marks_are_not_read() {
        assert_eq!(
            all(&["**Done**.\n```sh\nrm -rf x\n```\nSee `/tmp/a.txt` now"]),
            ["Done.", "See now"]
        );
        assert_eq!(
            all(&["er0s has 10 rooms and `a/b/c`"]),
            ["eros has 10 rooms and"]
        );
        assert_eq!(all(&["- one\n- two"]), ["one", "two"]);
        assert!(all(&["```\nlet a = 1;\n"]).is_empty());
    }
}
