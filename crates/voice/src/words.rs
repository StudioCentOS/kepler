//! What was said, compared without accents, capitals and punctuation. Word lists live in `i18n/`.

use std::collections::HashMap;

use serde::Deserialize;

#[derive(Debug, Clone, Deserialize)]
pub struct Language {
    pub code: String,
    greetings: Vec<String>,
    yes: Vec<String>,
    no: Vec<String>,
    stop: Vec<String>,
    open: Vec<String>,
    articles: Vec<String>,
    /// What the recogniser invents when nobody speaks.
    ghosts: Vec<String>,
    say: HashMap<String, String>,
    pub prompt: String,
}

impl Language {
    /// English when the language has no file.
    pub fn load(code: &str) -> Self {
        let text = match code {
            "it" => include_str!("../i18n/it.json"),
            _ => include_str!("../i18n/en.json"),
        };
        serde_json::from_str(text).expect("a language file that a test reads")
    }

    pub fn say(&self, key: &str) -> String {
        self.say
            .get(key)
            .cloned()
            .unwrap_or_else(|| key.to_string())
    }

    pub fn say_with(&self, key: &str, value: &str) -> String {
        self.say(key).replace("{0}", value)
    }

    /// What the recogniser reads before listening. It imitates the text it is given, so the name comes inside
    /// sentences a person says, not only in a list. Measured on 20 phrases, from 13 dB over the noise of a room
    /// to 3 dB under it: the name heard 18 times instead of 11, never in 14 sentences and noises without it.
    pub fn hint(&self, names: &[String], vocabulary: &str) -> String {
        let name = names.first().map_or("", String::as_str);
        format!(
            "{}. {vocabulary} {}",
            names.join(", "),
            self.say_with("calls", name)
        )
    }
}

/// Lower case, no accents, no punctuation, one space between words. Zero reads as the letter o.
pub fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars().flat_map(char::to_lowercase) {
        let c = match c {
            'à' | 'á' => 'a',
            'è' | 'é' => 'e',
            'ì' | 'í' => 'i',
            'ò' | 'ó' | '0' => 'o',
            'ù' | 'ú' => 'u',
            c => c,
        };
        if c.is_alphanumeric() {
            out.push(c);
        } else if !out.ends_with(' ') {
            out.push(' ');
        }
    }
    out.trim().to_string()
}

fn is_one_of(text: &str, list: &[String]) -> bool {
    let said = plain(text);
    !said.is_empty() && list.iter().any(|entry| plain(entry) == said)
}

/// `Some(true)` for a yes, `Some(false)` for a no. A longer sentence is neither: a yes to an action is
/// never guessed out of a conversation.
pub fn answer(language: &Language, text: &str) -> Option<bool> {
    if is_one_of(text, &language.no) {
        Some(false)
    } else {
        is_one_of(text, &language.yes).then_some(true)
    }
}

pub fn is_stop(language: &Language, text: &str) -> bool {
    is_one_of(text, &language.stop)
}

pub fn is_ghost(language: &Language, text: &str) -> bool {
    plain(text).is_empty() || is_one_of(text, &language.ghosts)
}

/// Edit distance of one at most: recognisers often miss one letter of a name they do not know.
fn close(a: &str, b: &str) -> bool {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let (long, short) = if a.len() >= b.len() {
        (&a, &b)
    } else {
        (&b, &a)
    };
    if long.len() - short.len() > 1 {
        return false;
    }
    let same = long.iter().zip(short).take_while(|(x, y)| x == y).count();
    let skip = usize::from(long.len() == short.len());
    long[(same + 1).min(long.len())..] == short[(same + skip).min(short.len())..]
}

/// The request after the wake name (empty when the name was said alone), or `None`.
///
/// Recognisers write a greeting and a name they do not know in many ways: "Eeros", "E ieros", "Ehi, ero
/// scrivi". So the letters are compared without the spaces: the name must be there after at most a
/// greeting or the few sounds one is misheard as. The name inside a sentence wakes nobody.
pub fn after_wake<'a>(language: &Language, names: &[String], text: &'a str) -> Option<&'a str> {
    let request = after_name(language, names, text)?;
    // Called twice.
    Some(after_name(language, names, request).unwrap_or(request))
}

fn after_name<'a>(language: &Language, names: &[String], text: &'a str) -> Option<&'a str> {
    // Letters of the first words, each with its place in the text and its word.
    let mut letters: Vec<(char, usize, usize)> = Vec::new();
    let mut word = 0;
    for (at, c) in text.char_indices() {
        match plain(c.encode_utf8(&mut [0; 4])).chars().next() {
            Some(letter) => letters.push((letter, at, word)),
            None => word += 1,
        }
        if letters.len() > 24 {
            break;
        }
    }
    let rest = |from: usize| {
        text[from..]
            .trim_start_matches(|c: char| !c.is_alphanumeric())
            .trim_end()
    };
    let word_start = |n: usize| {
        letters
            .iter()
            .find(|l| l.2 == n)
            .map_or(text.len(), |l| l.1)
    };
    let word_after = |n: usize| letters.iter().find(|l| l.2 > n).map_or(text.len(), |l| l.1);
    let greeting = |letters: &[(char, usize, usize)]| {
        let said: String = letters.iter().map(|l| l.0).collect();
        language.greetings.iter().any(|g| plain(g) == said)
    };
    for name in names
        .iter()
        .map(|n| plain(n).chars().filter(|c| *c != ' ').collect::<Vec<_>>())
    {
        for start in 0..=GREETING.min(letters.len().saturating_sub(name.len())) {
            let (before, here) = letters.split_at(start);
            if name.is_empty()
                || here.len() < name.len()
                || !here.iter().zip(&name).all(|(l, n)| l.0 == *n)
            {
                continue;
            }
            let sounds = before.len() <= 4 && before.iter().all(|l| "aehijy".contains(l.0));
            if !sounds && !greeting(before) {
                continue;
            }
            let last = here[name.len() - 1];
            let ends_a_word = here.get(name.len()).is_none_or(|next| next.2 != last.2);
            if ends_a_word {
                return Some(rest(word_after(last.2)));
            }
            // "Ehi, ero scrivi": the last letter went to the next word. Without a greeting it is a sentence.
            // Only that letter: in "Ehi, è rosso" three letters are of the next word.
            if !before.is_empty() && here[..name.len() - 1].iter().all(|l| l.2 < last.2) {
                return Some(rest(word_start(last.2)));
            }
        }
        // "Ehi ero": a greeting, and the name with one letter wrong.
        let (first, second): (Vec<_>, Vec<_>) = (
            letters
                .iter()
                .filter(|l| l.2 == word_of(&letters, 0))
                .copied()
                .collect(),
            letters
                .iter()
                .filter(|l| l.2 == word_of(&letters, 1))
                .map(|l| l.0)
                .collect(),
        );
        if greeting(&first)
            && close(
                &name.iter().collect::<String>(),
                &second.iter().collect::<String>(),
            )
        {
            return Some(rest(word_after(word_of(&letters, 1))));
        }
    }
    None
}

/// Longest greeting, in letters.
const GREETING: usize = 8;

/// The number of the nth word that has letters.
fn word_of(letters: &[(char, usize, usize)], nth: usize) -> usize {
    let mut words: Vec<usize> = letters.iter().map(|l| l.2).collect();
    words.dedup();
    words.get(nth).copied().unwrap_or(usize::MAX)
}

/// "open kepler": the name of an app of the configuration, when the sentence asks for nothing else.
pub fn app_to_open<'a>(
    language: &Language,
    apps: impl IntoIterator<Item = &'a String>,
    text: &str,
) -> Option<&'a String> {
    let said = plain(text);
    let mut rest = language.open.iter().find_map(|verb| {
        let rest = said.strip_prefix(&plain(verb))?;
        rest.starts_with(' ').then(|| rest.trim_start())
    })?;
    for article in &language.articles {
        if let Some(shorter) = rest.strip_prefix(&format!("{} ", plain(article))) {
            rest = shorter;
            break;
        }
    }
    apps.into_iter().find(|name| plain(name) == rest)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Deserialize)]
    struct Cases {
        wakes: Vec<(String, String)>,
        sleeps: Vec<String>,
        yes: Vec<String>,
        no: Vec<String>,
        neither: Vec<String>,
        opens: Vec<(String, String)>,
        opens_nothing: Vec<String>,
    }

    fn cases() -> Cases {
        serde_json::from_str(include_str!("../i18n/cases-it.json")).unwrap()
    }

    #[test]
    fn both_languages_say_the_same_things() {
        let (it, en) = (Language::load("it"), Language::load("en"));
        let keys = |l: &Language| {
            let mut keys: Vec<_> = l
                .say
                .iter()
                .map(|(k, v)| (k.clone(), v.contains("{0}")))
                .collect();
            keys.sort();
            keys
        };
        assert_eq!(keys(&it), keys(&en));
        assert_eq!((it.code.as_str(), en.code.as_str()), ("it", "en"));
    }

    #[test]
    fn the_name_wakes_and_the_rest_is_the_request() {
        let (it, names) = (Language::load("it"), vec!["eros".to_string()]);
        for (said, request) in cases().wakes {
            assert_eq!(
                after_wake(&it, &names, &said),
                Some(request.as_str()),
                "{said}"
            );
        }
        for said in cases().sleeps {
            assert_eq!(after_wake(&it, &names, &said), None, "{said}");
        }
    }

    #[test]
    fn a_yes_is_a_yes_only_alone() {
        let it = Language::load("it");
        for (list, expected) in [
            (cases().yes, Some(true)),
            (cases().no, Some(false)),
            (cases().neither, None),
        ] {
            for said in list {
                assert_eq!(answer(&it, &said), expected, "{said}");
            }
        }
    }

    #[test]
    fn an_app_opens_by_name_and_only_when_nothing_else_is_asked() {
        let (it, apps) = (
            Language::load("it"),
            vec!["kepler".to_string(), "er0s".to_string()],
        );
        for (said, app) in cases().opens {
            assert_eq!(app_to_open(&it, &apps, &said), Some(&app), "{said}");
        }
        for said in cases().opens_nothing {
            assert_eq!(app_to_open(&it, &apps, &said), None, "{said}");
        }
    }

    #[test]
    fn the_hint_calls_the_name_inside_sentences() {
        let names = ["eros".to_string()];
        for code in ["it", "en"] {
            let language = Language::load(code);
            let hint = language.hint(&names, "Kepler.");
            assert!(hint.contains("Kepler."));
            let calls = hint
                .split(['.', '?'])
                .filter(|sentence| {
                    after_wake(&language, &names, sentence).is_some_and(|rest| !rest.is_empty())
                })
                .count();
            assert!(calls >= 2, "{code}: {hint}");
        }
    }
}
