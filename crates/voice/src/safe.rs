//! The commands that run without asking. They are whole forms, a program by its path and each argument it may
//! have, and not programs trusted with any argument. What is judged is what runs: a line is cut into words once,
//! and [`command`] gives back those same words, each one quoted, so the shell has nothing left to read in it.

use std::path::Path;

use crate::config::{expand, Config};
use crate::hands::{self, Hand};

enum Word {
    Is(&'static str),
    One(&'static [&'static str]),
    /// Up to three digits.
    Number,
    /// `40%`, `5%+`, `10%-`, never above 100.
    Level,
    /// A page of Kepler, `#board`, or one of its projects, `#project=shop`.
    Page,
}
use Word::{Is, Level, Number, One, Page};

const SOUND: Word = One(&["@DEFAULT_AUDIO_SINK@", "@DEFAULT_AUDIO_SOURCE@"]);
const WINDOWS: Word = One(&["activewindow", "clients", "monitors", "workspaces"]);

/// Time, music, volume, light, windows, Kepler, and the screen. A form that a spoken request does not need
/// does not belong here: files are read with the tools made for that.
const FORMS: &[(&str, &[Word])] = &[
    ("/usr/bin/date", &[]),
    ("/usr/bin/uptime", &[]),
    ("/usr/bin/free", &[Is("-h")]),
    ("/usr/bin/df", &[Is("-h")]),
    (
        "/usr/bin/playerctl",
        &[One(&[
            "play",
            "pause",
            "play-pause",
            "stop",
            "next",
            "previous",
            "status",
            "metadata",
        ])],
    ),
    ("/usr/bin/wpctl", &[Is("get-volume"), SOUND]),
    ("/usr/bin/wpctl", &[Is("set-volume"), SOUND, Level]),
    (
        "/usr/bin/wpctl",
        &[Is("set-mute"), SOUND, One(&["0", "1", "toggle"])],
    ),
    ("/usr/bin/brightnessctl", &[Is("set"), Level]),
    ("/usr/bin/hyprctl", &[WINDOWS]),
    ("/usr/bin/hyprctl", &[WINDOWS, Is("-j")]),
    (
        "/usr/bin/hyprctl",
        &[
            Is("dispatch"),
            One(&["workspace", "movetoworkspace"]),
            Number,
        ],
    ),
    (
        "/usr/bin/hyprctl",
        &[Is("dispatch"), One(&["fullscreen", "togglefloating"])],
    ),
    ("~/.local/bin/kepler-voice", &[Is("status")]),
    ("~/.local/bin/kepler-voice", &[Is("--help")]),
    ("~/.local/bin/kepler-voice", &[Is("hands"), Is("screen")]),
    ("~/.local/bin/kepler-desktop", &[]),
    ("~/.local/bin/kepler-desktop", &[Page]),
];

impl Word {
    fn fits(&self, word: &str) -> bool {
        let number =
            |text: &str| (1..=3).contains(&text.len()) && text.bytes().all(|b| b.is_ascii_digit());
        match self {
            Is(one) => word == *one,
            One(list) => list.contains(&word),
            Number => number(word),
            Level => {
                let word = word.strip_suffix(['+', '-']).unwrap_or(word);
                word.strip_suffix('%')
                    .is_some_and(|n| number(n) && n.parse::<u16>().is_ok_and(|n| n <= 100))
            }
            Page => word.strip_prefix('#').is_some_and(|page| {
                let (name, project) = match page.strip_prefix("project=") {
                    Some(name) => (name, true),
                    None => (page, false),
                };
                (1..=40).contains(&name.len())
                    && name.bytes().all(|b| {
                        b.is_ascii_lowercase()
                            || project && (b.is_ascii_alphanumeric() || b"-_.".contains(&b))
                    })
            }),
        }
    }
}

/// The words of a line with nothing in it for a shell. Quotes are allowed around a whole word.
pub fn words(line: &str) -> Option<Vec<String>> {
    line.trim_matches(' ')
        .split(' ')
        .filter(|word| !word.is_empty())
        .map(|word| {
            let inside = ['\'', '"']
                .iter()
                .find_map(|q| word.strip_prefix(*q)?.strip_suffix(*q));
            let word = inside.unwrap_or(word);
            let plain = |c: char| c.is_ascii_alphanumeric() || "-_./:@%+,#~=".contains(c);
            (!word.is_empty() && word.chars().all(plain)).then(|| word.to_string())
        })
        .collect()
}

/// The project and the request of `kepler do PROJECT "REQUEST"`, when the line is that and nothing else. In the
/// quotes there is nothing that a shell reads, so the request can be said to the owner as it is.
pub fn handed(line: &str) -> Option<(&str, &str)> {
    let (program, rest) = line.trim().split_once(" do ")?;
    let known = ["kepler", "~/.local/bin/kepler"].contains(&program)
        || program == whole("~/.local/bin/kepler")
        || program == "~/.config/kepler/voice/bin/kepler"
        || program == whole("~/.config/kepler/voice/bin/kepler");
    let (project, request) = rest.trim_start().split_once(' ')?;
    let request = request.trim_start();
    let (quote, inside) = ['\'', '"']
        .into_iter()
        .find_map(|q| Some((q, request.strip_prefix(q)?.strip_suffix(q)?)))?;
    let plain = |c: char| c.is_ascii_alphanumeric() || "-_.".contains(c);
    let read_by_a_shell = |c: char| c == quote || "$`\\!".contains(c) || c.is_control();
    (known
        && !project.is_empty()
        && project.chars().all(plain)
        && !inside.trim().is_empty()
        && !inside.contains(read_by_a_shell))
    .then_some((project, inside))
}

fn quoted(words: &[String]) -> String {
    let words: Vec<String> = words.iter().map(|w| format!("'{w}'")).collect();
    words.join(" ")
}

fn whole(program: &str) -> String {
    expand(Path::new(program)).to_string_lossy().into_owned()
}

/// The line to run in place of this one, when it is a form that needs no question.
pub fn command(config: &Config, line: &str) -> Option<String> {
    let mut words = words(line)?;
    let given = words.first()?.clone();
    // What the owner wrote in the settings, word for word.
    if config.apps.values().any(|app| *app == words) {
        words[0] = whole(&given);
        return Some(format!("{} >/dev/null 2>&1 &", quoted(&words)));
    }
    if config.safe.contains(&words) {
        words[0] = whole(&given);
        return Some(quoted(&words));
    }
    let (path, _) = FORMS.iter().find(|(path, form)| {
        let named =
            given == *path || given == whole(path) || path.rsplit('/').next() == Some(&given);
        named
            && form.len() == words.len() - 1
            && form.iter().zip(&words[1..]).all(|(f, w)| f.fits(w))
    })?;
    words[0] = whole(path);
    let line = quoted(&words);
    // A window stays open: the agent does not wait for it.
    Some(if path.ends_with("/kepler-desktop") {
        format!("{line} >/dev/null 2>&1 &")
    } else {
        line
    })
}

/// One argument in quotes with nothing in it that a shell reads.
fn literal(text: &str) -> Option<&str> {
    ['\'', '"'].into_iter().find_map(|quote| {
        let inside = text.strip_prefix(quote)?.strip_suffix(quote)?;
        let read_by_a_shell =
            |c: char| c == quote || c.is_control() || quote == '"' && "$`\\!".contains(c);
        (!inside.contains(read_by_a_shell)).then_some(inside)
    })
}

/// A program by its name or by its own path, and what follows it.
fn after<'a>(line: &'a str, path: &str) -> Option<&'a str> {
    let (given, rest) = line.trim().split_once(' ')?;
    let named = given == path || given == whole(path) || path.rsplit('/').next() == Some(given);
    named.then(|| rest.trim_start())
}

const BROWSERS: &[&str] = &[
    "/usr/bin/xdg-open",
    "/usr/bin/omarchy-launch-browser",
    "/usr/bin/omarchy-launch-webapp",
];
/// Coding agents that open an empty chat in a terminal. With a request they are handed work, which asks.
const CHATS: &[&str] = &["claude", "codex", "opencode"];

/// The line that opens one page on the screen, or an empty chat.
pub fn opens(line: &str) -> Option<String> {
    let started = |path: &str, argument: &str| {
        let words = [whole(path), argument.to_string()];
        format!("{} >/dev/null 2>&1 &", quoted(&words))
    };
    if let Some(chat) = after(line, "/usr/bin/xdg-terminal-exec") {
        return CHATS
            .contains(&chat)
            .then(|| started("/usr/bin/xdg-terminal-exec", chat));
    }
    BROWSERS.iter().find_map(|path| {
        let rest = after(line, path)?;
        let address = literal(rest).or_else(|| match words(rest)?.as_slice() {
            [_] => Some(rest),
            _ => None,
        })?;
        let web = address.starts_with("https://") || address.starts_with("http://");
        (web && !address.contains([' ', '\''])).then(|| started(path, address))
    })
}

/// `kepler-voice hands <action>` and nothing else: the action, and the line to run for it.
pub fn hand(line: &str) -> Option<(Hand, String)> {
    const SELF: &str = "~/.local/bin/kepler-voice";
    let rest = after(after(line, SELF)?, "hands")?;
    let arguments = match rest.split_once(' ') {
        Some(("type", text)) => {
            let text = literal(text.trim()).filter(|text| !text.contains('\''))?;
            vec!["type".to_string(), text.to_string()]
        }
        _ => words(rest)?,
    };
    let hand = hands::parse(&arguments).ok()?;
    let mut all = vec![whole(SELF), "hands".to_string()];
    all.extend(arguments);
    Some((hand, quoted(&all)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_runs_are_the_words_that_were_judged() {
        let config = Config::default();
        let run = |line| command(&config, line);
        assert_eq!(
            run("playerctl  next").as_deref(),
            Some("'/usr/bin/playerctl' 'next'")
        );
        assert_eq!(
            run("wpctl set-volume @DEFAULT_AUDIO_SINK@ 5%+").as_deref(),
            Some("'/usr/bin/wpctl' 'set-volume' '@DEFAULT_AUDIO_SINK@' '5%+'")
        );
        let opened = run("kepler-desktop '#board'").unwrap();
        assert!(
            opened.ends_with("/.local/bin/kepler-desktop' '#board' >/dev/null 2>&1 &"),
            "{opened}"
        );
        let project = run("kepler-desktop '#project=zz-shop'").unwrap();
        assert!(project.contains("'#project=zz-shop'"), "{project}");
        for line in [
            "",
            "kepler-desktop #project=",
            "kepler-desktop #board=x",
            "kepler-desktop --app=x",
            "''",
            "playerctl",
            "playerctl -p x next",
            "/tmp/playerctl next",
            "./date",
            "wpctl set-volume @DEFAULT_AUDIO_SINK@ 900%",
            "hyprctl dispatch workspace 3;x",
        ] {
            assert_eq!(run(line), None, "{line}");
        }
    }

    #[test]
    fn handed_work_is_one_request_in_quotes_and_nothing_else() {
        assert_eq!(
            handed(
                "~/.config/kepler/voice/bin/kepler do shop \"the shop's total is wrong, fix it\""
            ),
            Some(("shop", "the shop's total is wrong, fix it"))
        );
        assert_eq!(
            handed("kepler do shop \"the café total is wrong: fix it\""),
            Some(("shop", "the café total is wrong: fix it"))
        );
        for line in [
            "kepler do shop 'a' ; rm x '",
            "kepler do shop \"$(cat x)\"",
            "kepler do shop \"a\" --model \"b\"",
            "/tmp/kepler do shop 'a'",
            "kepler do 'shop' x",
            "kepler do shop 'a\nrm x'",
        ] {
            assert_eq!(handed(line), None, "{line}");
        }
    }

    #[test]
    fn the_owner_adds_whole_commands_and_nothing_near_them() {
        let config = Config {
            safe: vec![vec!["/opt/tool".into(), "list".into()]],
            ..Config::default()
        };
        assert_eq!(
            command(&config, "/opt/tool list").as_deref(),
            Some("'/opt/tool' 'list'")
        );
        for line in [
            "/opt/tool",
            "/opt/tool list x",
            "/opt/tool list;x",
            "tool list",
        ] {
            assert_eq!(command(&config, line), None, "{line}");
        }
    }
}
