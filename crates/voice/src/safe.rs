//! The commands that run without asking. They are whole forms, a program by its path and each argument it may
//! have, and not programs trusted with any argument. What is judged is what runs: a line is cut into words once,
//! and [`command`] gives back those same words, each one quoted, so the shell has nothing left to read in it.

use std::path::Path;

use crate::config::{expand, Config};

enum Word {
    Is(&'static str),
    One(&'static [&'static str]),
    /// Up to three digits.
    Number,
    /// `40%`, `5%+`, `10%-`, never above 100.
    Level,
    /// A page of Kepler: `#board`.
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
            Page => word.strip_prefix('#').is_some_and(|name| {
                (1..=30).contains(&name.len()) && name.bytes().all(|b| b.is_ascii_lowercase())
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
            let plain = |c: char| c.is_ascii_alphanumeric() || "-_./:@%+,#~".contains(c);
            (!word.is_empty() && word.chars().all(plain)).then(|| word.to_string())
        })
        .collect()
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
        for line in [
            "",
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
