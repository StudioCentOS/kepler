//! How the owner of this machine works: the rules they already keep in files, and what they decided before.
//!
//! Neither is copied into Kepler. The files are read at every message and the decisions are asked to the program
//! that keeps them, so a change made anywhere holds at the next answer.

use std::{ffi::OsStr, path::Path, process::Stdio, time::Duration};

use tokio::process::Command;

/// Characters of rules in one answer.
const RULES: usize = 48_000;
/// Characters of earlier decisions in one answer.
const DECISIONS: usize = 6_000;
/// Sentences of one message that are looked up, the longest ones.
const SENTENCES: usize = 6;
/// Words looked up together: a person who writes without punctuation asks two things in one breath.
const WORDS: usize = 16;
/// The person is waiting: a slow program is left out.
const PATIENCE: Duration = Duration::from_secs(4);

fn head(text: &str, most: usize) -> &str {
    text.char_indices()
        .nth(most)
        .map_or(text, |(end, _)| &text[..end])
}

/// The rules in `KEPLER_OWNER_RULES`, files separated like `PATH`.
pub fn rules() -> Option<String> {
    rules_in(&std::env::var_os("KEPLER_OWNER_RULES")?)
}

fn rules_in(files: &OsStr) -> Option<String> {
    let mut all = String::new();
    for file in std::env::split_paths(files).filter(|file| !file.as_os_str().is_empty()) {
        match std::fs::read_to_string(&file) {
            Ok(text) => {
                all.push_str(text.trim());
                all.push_str("\n\n");
            }
            Err(error) => {
                tracing::warn!(%error, file = %file.display(), "rules of the owner not read");
            }
        }
    }
    let all = all.trim();
    if all.is_empty() {
        return None;
    }
    let kept = head(all, RULES);
    let cut = if kept.len() < all.len() {
        "\n\n(The rest did not fit.)"
    } else {
        ""
    };
    Some(format!(
        "# How the owner works\nThe owner wrote these rules for every agent on this machine. Follow them here \
         too, in the language they are written in. What the owner says in this conversation wins over them.\n\n\
         {kept}{cut}"
    ))
}

/// What a message asks, one thing at a time: a decision about the second question is not found by the first.
fn sentences(request: &str) -> Vec<String> {
    let mut all = Vec::new();
    // A full stop inside a name, as in `example.com`, ends nothing.
    for sentence in request
        .replace(". ", "\n")
        .split(['!', '?', ';', '\n'])
        .map(|sentence| sentence.split_whitespace().collect::<Vec<_>>())
        .filter(|words| {
            let real = |word: &&&str| word.chars().filter(|c| c.is_alphabetic()).count() > 1;
            words.iter().filter(real).count() > 2
        })
    {
        let size = sentence.len().div_ceil(sentence.len().div_ceil(WORDS));
        all.extend(sentence.chunks(size).map(|part| part.join(" ")));
    }
    if all.is_empty() {
        return vec![request.trim().to_string()];
    }
    let mut longest: Vec<usize> = (0..all.len()).collect();
    longest.sort_by_key(|&at| std::cmp::Reverse(all[at].split(' ').count()));
    longest.truncate(SENTENCES);
    longest.sort_unstable();
    longest
        .into_iter()
        .map(|at| std::mem::take(&mut all[at]))
        .collect()
}

/// The best line of every answer, then the second of every answer, each once and whole, as far as they fit.
fn merge(answers: &[String]) -> String {
    let mut lines: Vec<_> = answers.iter().map(|answer| answer.lines()).collect();
    let (mut seen, mut merged, mut room) =
        (std::collections::HashSet::new(), String::new(), DECISIONS);
    loop {
        let round: Vec<&str> = lines.iter_mut().filter_map(Iterator::next).collect();
        if round.is_empty() {
            return merged;
        }
        for line in round {
            if line.trim().is_empty() || !seen.insert(line) {
                continue;
            }
            let line = head(line, DECISIONS - 1);
            let length = line.chars().count() + 1;
            if length > room {
                return merged;
            }
            room -= length;
            merged.push_str(line);
            merged.push('\n');
        }
    }
}

/// What the program in `KEPLER_OWNER_DECISIONS` finds about this request. It runs once for each sentence, gets
/// it as its last argument and prints what it found, the best first.
pub async fn decisions(request: &str) -> Option<String> {
    let program = std::env::var("KEPLER_OWNER_DECISIONS").ok()?;
    decisions_from(&program, request).await
}

async fn decisions_from(program: &str, request: &str) -> Option<String> {
    let sentences = sentences(request);
    let answers = sentences.iter().map(|sentence| ask(program, sentence));
    let answers: Vec<String> = futures::future::join_all(answers)
        .await
        .into_iter()
        .flatten()
        .collect();
    let found = merge(&answers);
    (!found.is_empty()).then(|| {
        format!(
            "# What the owner already decided\nFound for this request, the newest one holds. Do not ask again \
             what is answered here. A line that has nothing to do with the request is to be ignored.\n\n{}",
            found.trim_end()
        )
    })
}

async fn ask(program: &str, sentence: &str) -> Option<String> {
    let mut words = program.split_whitespace();
    let name = words.next()?;
    let mut command = Command::new(name);
    // It gets nothing of what the server knows.
    command.env_clear();
    for name in ["HOME", "PATH", "LANG"] {
        if let Some(value) = std::env::var_os(name) {
            command.env(name, value);
        }
    }
    // A request that starts with a dash is not an option.
    let sentence = format!(" {}", head(sentence, 500));
    let run = command
        .args(words)
        .arg(sentence)
        .current_dir(Path::new("/"))
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .output();
    match tokio::time::timeout(PATIENCE, run).await {
        Ok(Ok(output)) if output.status.success() => {
            Some(String::from_utf8_lossy(&output.stdout).into_owned())
        }
        Ok(Ok(_)) => None,
        Ok(Err(error)) => {
            tracing::warn!(%error, "the decisions of the owner were not read");
            None
        }
        Err(_) => {
            tracing::warn!("the decisions of the owner took too long");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_rules_are_read_from_their_files_at_every_message() {
        let folder = std::env::temp_dir().join(format!("kepler-owner-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&folder).expect("folder");
        let (one, two) = (folder.join("one.md"), folder.join("two.md"));
        std::fs::write(&one, "Push at once.").expect("one");
        let files = std::env::join_paths([&one, &two]).expect("list");
        let read = || rules_in(&files);
        // The second file is not there yet: the first is read all the same.
        assert!(read().expect("rules").contains("Push at once."));
        std::fs::write(&two, "ü ".repeat(RULES)).expect("two");
        let long = read().expect("rules");
        assert!(long.contains("Push at once.") && long.ends_with("did not fit.)"));
        assert!(long.chars().count() < RULES + 500);
        std::fs::remove_dir_all(&folder).expect("clean");
        assert_eq!(read(), None);
    }

    #[tokio::test]
    async fn a_decision_is_asked_with_the_request_and_no_secret_goes_along() {
        let found = decisions_from("printf %s\\n decided", "--help").await;
        let found = found.expect("found");
        assert!(found.contains("decided") && found.contains(" --help"));
        std::env::set_var("KEPLER_TEST_ONLY_SECRET", "hidden");
        let all = decisions_from("env", "").await;
        std::env::remove_var("KEPLER_TEST_ONLY_SECRET");
        assert!(!all.unwrap_or_default().contains("hidden"));
        assert_eq!(decisions_from("false", "x").await, None);
        assert_eq!(decisions_from("/no/such/program", "x").await, None);
        assert_eq!(decisions_from("", "x").await, None);
    }

    #[tokio::test]
    async fn every_question_of_a_long_message_is_looked_up() {
        let request = "do we keep the shop on example.com ?!?! ^ 1 who writes the posts of this week! Two sentences.";
        assert_eq!(
            sentences(request),
            [
                "do we keep the shop on example.com",
                "^ 1 who writes the posts of this week"
            ]
        );
        assert_eq!(sentences(" ok? "), ["ok?"]);
        let breath = sentences(&"word ".repeat(40));
        assert_eq!((breath.len(), breath[0].split(' ').count()), (3, 14));
        assert_eq!(
            sentences(&"one two three four! ".repeat(20)).len(),
            SENTENCES
        );
        // The program answers every sentence with a line they share and one of its own.
        let found = decisions_from("printf shared\\n%s\\n", request).await;
        let found = found.expect("found");
        assert_eq!(found.matches("shared").count(), 1);
        assert!(found.contains("example.com") && found.contains("who writes"));
        let long = vec!["a".repeat(DECISIONS / 2), "b".repeat(DECISIONS / 2)];
        assert_eq!(merge(&long).chars().count(), DECISIONS / 2 + 1);
    }
}
