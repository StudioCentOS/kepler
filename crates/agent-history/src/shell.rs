//! Reads which messages a shell command sends, without running it.
//!
//! It knows the forms agents use: a quoted text, `"$(cat <<'E' … E)"`, a variable set just before, a loop over
//! addresses, and the same through `ssh`. Words it cannot know are `None`, never a guess.

use std::{collections::HashMap, sync::LazyLock};

use regex::Regex;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Send {
    /// The machine the command runs on, when it goes through `ssh`.
    pub via: Option<String>,
    pub to: Option<String>,
    pub text: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
struct Word {
    text: String,
    /// Part of it is known only when it runs.
    dynamic: bool,
    quoted: bool,
}

const DEEP: usize = 4;

pub(crate) fn sends(command: &str) -> Vec<Send> {
    let mut found = Vec::new();
    read(command, None, None, 0, &mut found);
    found
}

/// Whether a `git commit` is one of the commands, and not a word in a text.
pub(crate) fn commits(command: &str) -> bool {
    commands(command, None).iter().any(|command| {
        let words = &command.words;
        let Some(at) = words.iter().position(|word| base(&word.text) == "git") else {
            return false;
        };
        if at > 0 && is_talk(&words[0]) {
            return false;
        }
        let mut rest = words[at + 1..].iter().map(|word| word.text.as_str());
        while let Some(word) = rest.next() {
            match word {
                "-C" | "-c" => drop(rest.next()),
                "commit" => return true,
                word if word.starts_with('-') => {}
                _ => return false,
            }
        }
        false
    })
}

fn base(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn is_talk(word: &Word) -> bool {
    matches!(
        base(&word.text),
        "echo" | "printf" | "grep" | "rg" | "cat" | "sed" | "awk" | "#"
    )
}

type Known = HashMap<String, Vec<String>>;

/// The words of a command, and what is fed to it when that is known.
#[derive(Debug, Clone, Default)]
struct Command {
    words: Vec<Word>,
    fed: Option<String>,
}

/// The files a script writes with a here-document, by the name it gives them.
fn files(script: &str) -> HashMap<String, String> {
    static WRITTEN: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?m)\bcat\s*(?:>\s*(\S+)\s*<<\s*(\S+)|<<\s*(\S+)\s*>\s*(\S+))[^\n]*\n"#)
            .expect("fixed")
    });
    let mut files = HashMap::new();
    for found in WRITTEN.captures_iter(script) {
        let part = |a: usize, b: usize| found.get(a).or(found.get(b)).map_or("", |m| m.as_str());
        let (name, end) = (part(1, 4).trim_matches('"'), part(2, 3));
        let plain = end.trim_matches(['\'', '"', '\\']);
        let from = found.get(0).map_or(0, |all| all.end());
        let (words, _) = document(&script[from..], plain);
        if plain != end || !words.contains(['$', '`']) {
            files.insert(name.to_string(), words.trim_end().to_string());
        }
    }
    files
}

fn read(script: &str, via: Option<&str>, fed: Option<&str>, depth: usize, found: &mut Vec<Send>) {
    if depth > DEEP {
        return;
    }
    for Command { words, fed } in commands(script, fed) {
        let fed = fed.as_deref();
        if words.is_empty() || is_talk(&words[0]) {
            continue;
        }
        let named = |name: &str| words.iter().position(|word| base(&word.text) == name);
        if let Some(at) = named("hc") {
            if words.get(at + 1).is_some_and(|word| word.text == "send") {
                found.extend(send(&words[at + 2..], via));
                continue;
            }
        }
        if let Some((host, inner)) = named("ssh").and_then(|at| remote(&words[at + 1..])) {
            read(&inner, Some(&host), fed, depth + 1, found);
        } else if let Some(at) = named("bash")
            .or_else(|| named("sh"))
            .or_else(|| named("zsh"))
        {
            let script = words[at + 1..]
                .iter()
                .position(|word| word.text.starts_with('-') && word.text.ends_with('c'));
            if let Some(script) = script.and_then(|flag| words.get(at + 2 + flag)) {
                read(&script.text, via, fed, depth + 1, found);
            }
        }
    }
}

fn send(words: &[Word], via: Option<&str>) -> Option<Send> {
    let mut places = Vec::new();
    let mut words = words.iter();
    while let Some(word) = words.next() {
        match word.text.as_str() {
            "--if" | "--timeout" if !word.quoted => drop(words.next()),
            "--" if !word.quoted => {
                places.extend(words.by_ref());
            }
            "--help" | "-h" => return None,
            text if !word.quoted && text.starts_with("--") => {}
            _ => places.push(word),
        }
    }
    let sure = |word: &&Word| (!word.dynamic).then(|| word.text.clone());
    let to = places.first()?;
    // Other words after the text are of a command this reader did not split.
    let text = places.get(1)?;
    Some(Send {
        via: via.map(str::to_string),
        to: sure(to).filter(|to| !to.is_empty()),
        text: sure(text),
    })
}

/// The host and the command of an `ssh`.
fn remote(words: &[Word]) -> Option<(String, String)> {
    let mut at = 0;
    while let Some(word) = words.get(at) {
        let text = word.text.as_str();
        if !text.starts_with('-') {
            break;
        }
        let takes_one = text.len() == 2 && "BbcDEeFIiJLlmOopQRSWw".contains(&text[1..]);
        at += if takes_one { 2 } else { 1 };
    }
    let host = words.get(at)?.text.rsplit('@').next()?.to_string();
    let inner: Vec<&str> = words[at + 1..].iter().map(|w| w.text.as_str()).collect();
    (!inner.is_empty()).then(|| (host, inner.join(" ")))
}

/// The commands of a script, one list of words each. A loop over plain words gives its commands once for each word.
fn commands(script: &str, fed: Option<&str>) -> Vec<Command> {
    let mut reader = Reader {
        text: script,
        at: 0,
        known: HashMap::new(),
        files: files(script),
        outside: fed.map(str::to_string),
        fed: None,
        pending: Vec::new(),
        loops: Vec::new(),
    };
    let mut all = Vec::new();
    let mut words: Vec<Word> = Vec::new();
    loop {
        let end = match reader.next() {
            Token::Word(word) => {
                let keyword = !word.quoted
                    && words.is_empty()
                    && matches!(
                        word.text.as_str(),
                        "do" | "then" | "else" | "if" | "while" | "until" | "!" | "{" | "}"
                    );
                if !keyword {
                    words.push(word);
                }
                continue;
            }
            Token::Break => false,
            Token::End => true,
        };
        if !words.is_empty() {
            let done = std::mem::take(&mut words);
            reader.learn(&done);
            let fed = reader.fed.take().or_else(|| reader.outside.clone());
            for words in reader.turns(&done) {
                let fed = fed.clone();
                all.push(Command { words, fed });
            }
        }
        if end {
            return all;
        }
    }
}

enum Token {
    Word(Word),
    Break,
    End,
}

struct Reader<'a> {
    text: &'a str,
    at: usize,
    known: Known,
    files: HashMap<String, String>,
    /// What the whole script is fed, and what the command being read is.
    outside: Option<String>,
    fed: Option<String>,
    /// The ends of the here-documents that begin at the next line.
    pending: Vec<String>,
    loops: Vec<String>,
}

/// Stands for a variable of a loop until each of its words takes the place.
const HOLE: char = '\u{1}';

impl Reader<'_> {
    fn rest(&self) -> &str {
        &self.text[self.at..]
    }

    fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }

    fn take(&mut self) -> Option<char> {
        let letter = self.peek()?;
        self.at += letter.len_utf8();
        Some(letter)
    }

    fn next(&mut self) -> Token {
        loop {
            match self.peek() {
                None => return Token::End,
                Some('\n') => {
                    self.take();
                    self.skip_documents();
                    return Token::Break;
                }
                Some(' ' | '\t' | '\r') => drop(self.take()),
                Some('\\') if self.rest().starts_with("\\\n") => self.at += 2,
                Some('#') => {
                    self.at += self.rest().find('\n').unwrap_or(self.rest().len());
                }
                Some(';' | '|' | '&' | '(' | ')') => {
                    self.take();
                    return Token::Break;
                }
                Some('<' | '>') => self.redirect(),
                Some(_) => return Token::Word(self.word()),
            }
        }
    }

    fn redirect(&mut self) {
        let here = self.rest().starts_with("<<") && !self.rest().starts_with("<<<");
        let from = self.peek() == Some('<') && !self.rest().starts_with("<<<");
        while matches!(self.peek(), Some('<' | '>' | '&' | '-')) {
            self.take();
        }
        while matches!(self.peek(), Some(' ' | '\t')) {
            self.take();
        }
        if matches!(self.peek(), None | Some('\n' | '(' | ';' | '|')) {
            return;
        }
        let start = self.at;
        let target = self.word();
        if here {
            let quoted = target.quoted;
            let body = self.rest().split_once('\n').map(|(_, body)| body);
            let (words, _) = document(body.unwrap_or_default(), &target.text);
            let sure = quoted || !words.contains(['$', '`']);
            self.fed = sure.then(|| words.trim_end().to_string());
            self.pending.push(target.text);
        } else if from {
            let name = self.text[start..self.at].trim_matches('"');
            self.fed = self.files.get(name).cloned();
        }
    }

    fn skip_documents(&mut self) {
        for end in std::mem::take(&mut self.pending) {
            let (_, next) = document(self.rest(), &end);
            self.at += next;
        }
    }

    fn word(&mut self) -> Word {
        let mut word = Word::default();
        while let Some(letter) = self.peek() {
            match letter {
                ' ' | '\t' | '\r' | '\n' | ';' | '|' | '&' | '(' | ')' | '<' | '>' => break,
                '\'' => {
                    self.take();
                    word.quoted = true;
                    let end = self.rest().find('\'').unwrap_or(self.rest().len());
                    word.text.push_str(&self.rest()[..end]);
                    self.at = (self.at + end + 1).min(self.text.len());
                }
                '"' => {
                    self.take();
                    word.quoted = true;
                    self.double(&mut word);
                }
                '\\' => {
                    self.take();
                    word.text.extend(self.take().filter(|next| *next != '\n'));
                }
                '$' | '`' => self.expansion(&mut word),
                _ => word.text.extend(self.take()),
            }
        }
        word
    }

    fn double(&mut self, word: &mut Word) {
        while let Some(letter) = self.peek() {
            match letter {
                '"' => {
                    self.take();
                    return;
                }
                '\\' => {
                    self.take();
                    match self.take() {
                        Some('\n') | None => {}
                        Some(next @ ('"' | '\\' | '$' | '`')) => word.text.push(next),
                        Some(next) => word.text.extend(['\\', next]),
                    }
                }
                '$' | '`' => self.expansion(word),
                _ => word.text.extend(self.take()),
            }
        }
    }

    fn expansion(&mut self, word: &mut Word) {
        if self.peek() == Some('`') {
            self.take();
            self.at += self
                .rest()
                .find('`')
                .map_or(self.rest().len(), |end| end + 1);
            word.dynamic = true;
            return;
        }
        if self.rest().starts_with("$(") {
            if let Some((text, next)) = printed_document(self.rest()) {
                word.text.push_str(text);
                self.at += next;
            } else {
                let end = closed(self.rest());
                let inside = self.rest()[2..end].trim_end_matches(')').trim();
                let shown = inside.strip_prefix("cat").map(str::trim);
                let words = match shown {
                    Some("") => self.outside.clone(),
                    Some(name) => self.files.get(name.trim_matches('"')).cloned(),
                    None => None,
                };
                self.at += end;
                match words {
                    Some(words) => word.text.push_str(&words),
                    None => word.dynamic = true,
                }
            }
            return;
        }
        self.take();
        let braces = self.peek() == Some('{');
        let rest = &self.rest()[usize::from(braces)..];
        let name: String = rest
            .chars()
            .take_while(|letter| letter.is_ascii_alphanumeric() || *letter == '_')
            .collect();
        if name.is_empty() && !braces {
            word.text.push('$');
            return;
        }
        let plain = !braces || rest[name.len()..].starts_with('}');
        self.at += if braces {
            self.rest()
                .find('}')
                .map_or(self.rest().len(), |end| end + 1)
        } else {
            name.len()
        };
        match self.known.get(&name).map(Vec::as_slice) {
            Some([only]) if plain => word.text.push_str(only),
            Some([_, _, ..]) if plain => {
                if !self.loops.contains(&name) {
                    self.loops.push(name.clone());
                }
                word.text.extend([HOLE]);
                word.text.push_str(&name);
                word.text.extend([HOLE]);
            }
            _ => word.dynamic = true,
        }
    }

    /// `name=value` alone, or the words a loop goes over.
    fn learn(&mut self, words: &[Word]) {
        if let [name, inside, over @ ..] = words.get(1..).unwrap_or_default() {
            if words[0].text == "for" && inside.text == "in" {
                let sure = !over.is_empty() && over.iter().all(|word| !word.dynamic);
                let over = over.iter().map(|word| word.text.clone()).collect();
                self.set(&name.text, sure.then_some(over));
                return;
            }
        }
        for word in words {
            let Some((name, value)) = word.text.split_once('=') else {
                return;
            };
            if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                return;
            }
            self.set(name, (!word.dynamic).then(|| vec![value.to_string()]));
        }
    }

    fn set(&mut self, name: &str, value: Option<Vec<String>>) {
        match value.filter(|value| !value.iter().any(|one| one.contains(HOLE))) {
            Some(value) => drop(self.known.insert(name.to_string(), value)),
            None => drop(self.known.remove(name)),
        }
    }

    /// The same command for each word of the loop it is in.
    fn turns(&self, words: &[Word]) -> Vec<Vec<Word>> {
        let mut turns = vec![words.to_vec()];
        for name in &self.loops {
            let hole = format!("{HOLE}{name}{HOLE}");
            if !words.iter().any(|word| word.text.contains(&hole)) {
                continue;
            }
            let over = self.known.get(name).cloned().unwrap_or_default();
            turns = turns
                .iter()
                .flat_map(|turn| {
                    over.iter().map(|one| {
                        let put = |word: &Word| Word {
                            text: word.text.replace(&hole, one),
                            ..word.clone()
                        };
                        turn.iter().map(put).collect()
                    })
                })
                .collect();
        }
        turns
    }
}

/// The lines before the one that is `end`, and where the text goes on after it.
fn document<'a>(text: &'a str, end: &str) -> (&'a str, usize) {
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        if line.trim() == end {
            return (&text[..at], at + line.len());
        }
        at += line.len();
    }
    (text, text.len())
}

/// `$(cat <<'E' … E)`: the words of the document, when nothing in it is expanded.
fn printed_document(text: &str) -> Option<(&str, usize)> {
    let inner = text.strip_prefix("$(")?.trim_start();
    let inner = inner.strip_prefix("cat")?.trim_start();
    let inner = inner.strip_prefix("<<")?;
    let inner = inner.strip_prefix('-').unwrap_or(inner).trim_start();
    let (first, body) = inner.split_once('\n')?;
    let first = first.trim();
    let end = first.trim_matches(['\'', '"', '\\']);
    if end.is_empty() || !end.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return None;
    }
    let (words, next) = document(body, end);
    if end == first && words.contains(['$', '`']) {
        return None;
    }
    let after = &body[next..];
    let close = after.find(')')?;
    if !after[..close].trim().is_empty() {
        return None;
    }
    Some((words.trim_end(), text.len() - after.len() + close + 1))
}

/// Where a `$( … )` ends, or the end of the text when it does not.
fn closed(text: &str) -> usize {
    let (mut depth, mut quote, mut skip) = (0usize, None, false);
    for (at, letter) in text.char_indices() {
        if skip {
            skip = false;
            continue;
        }
        match (letter, quote) {
            ('\\', q) if q != Some('\'') => skip = true,
            ('\'' | '"', None) => quote = Some(letter),
            (letter, Some(open)) if letter == open => quote = None,
            ('(', None) => depth += 1,
            (')', None) => {
                depth -= 1;
                if depth == 0 {
                    return at + 1;
                }
            }
            _ => {}
        }
    }
    text.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn told(command: &str) -> Vec<(Option<String>, Option<String>, Option<String>)> {
        sends(command)
            .into_iter()
            .map(|send| (send.via, send.to, send.text))
            .collect()
    }

    fn one(
        via: Option<&str>,
        to: Option<&str>,
        text: Option<&str>,
    ) -> (Option<String>, Option<String>, Option<String>) {
        let own = |word: Option<&str>| word.map(str::to_string);
        (own(via), own(to), own(text))
    }

    #[test]
    fn the_forms_agents_use_are_read() {
        for (command, expected) in [
            (r#"cd /x && hc send t7 "all done" | tail -1"#, one(None, Some("t7"), Some("all done"))),
            ("hc send --if idle -- far/t7 'it'\"'\"'s in'", one(None, Some("far/t7"), Some("it's in"))),
            (
                "hc send far/t7 \"$(cat <<'E'\nIt's (almost) done: \"a; b\"\nhc send t9 no\nE\n)\" | tail -1",
                one(None, Some("far/t7"), Some("It's (almost) done: \"a; b\"\nhc send t9 no")),
            ),
            ("M='ready'; ~/.local/bin/hc send t7 \"$M\"", one(None, Some("t7"), Some("ready"))),
            (
                "timeout 40 ssh -o BatchMode=yes me@far \"~/.local/bin/hc send t7 \\\"\\$(cat)\\\"\" <<'E' | cut -c1-6\nhello; hc send t8 no\nE",
                one(Some("far"), Some("t7"), Some("hello; hc send t8 no")),
            ),
            (
                "cat > $S/m.txt <<'E'\nready (now)\nE\nhc send t7 \"$(cat $S/m.txt)\"",
                one(None, Some("t7"), Some("ready (now)")),
            ),
            (
                "cat > m <<'E'\nready\nE\nssh far 'hc send t7 \"$(cat)\"' < m",
                one(Some("far"), Some("t7"), Some("ready")),
            ),
            ("ssh far '~/.local/bin/hc send t7 \"on it\"' < /dev/null", one(Some("far"), Some("t7"), Some("on it"))),
            ("hc send $t \"$(cat m.txt)\"", one(None, None, None)),
        ] {
            assert_eq!(told(command), [expected], "{command}");
        }
    }

    #[test]
    fn a_loop_is_a_message_for_each_agent() {
        let script =
            "for t in t1 far/t2; do ssh far \"hc send $t \\\"\\$(cat)\\\"\" < m.txt & done; wait";
        assert_eq!(
            told(script),
            [
                one(Some("far"), Some("t1"), None),
                one(Some("far"), Some("far/t2"), None)
            ]
        );
    }

    #[test]
    fn talk_of_a_message_is_not_a_message() {
        for command in [
            "grep -rn 'hc send t7 hello' .",
            "cat > order.txt <<'E'\nhc send t7 \"hello\"\nE",
            "echo hc send t7 hello",
            "hc send --help",
            "hc read t7",
        ] {
            assert_eq!(told(command), [], "{command}");
        }
    }

    #[test]
    fn a_commit_is_a_command_and_not_a_word() {
        assert!(commits(
            "cd x && git -C /y -c a=b commit -qm 'words' && git push"
        ));
        assert!(!commits("git log --grep commit"));
        assert!(!commits("echo git commit"));
        assert!(!commits("cat > a <<'E'\ngit commit -m x\nE"));
    }
}
