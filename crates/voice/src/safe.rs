//! The commands that run without asking: those that only look, and the few that move windows and sound.
//! Whatever is not recognised here asks, so a new way around is a question and not an accident.

use crate::config::Config;

/// Stands for an unquoted `*`, `?` or `[`, so that a quoted one stays an ordinary letter.
const ANY: char = '\u{E000}';

/// They only print, whatever the arguments.
const LOOK: &[&str] = &[
    "basename",
    "cal",
    "cat",
    "cd",
    "cmp",
    "column",
    "cut",
    "date",
    "df",
    "diff",
    "dirname",
    "du",
    "echo",
    "false",
    "fd",
    "file",
    "find",
    "free",
    "git",
    "grep",
    "head",
    "id",
    "jq",
    "journalctl",
    "ls",
    "lsblk",
    "lscpu",
    "lspci",
    "lsusb",
    "md5sum",
    "mkdir",
    "nl",
    "notify-send",
    "nproc",
    "nvidia-smi",
    "pgrep",
    "playerctl",
    "printf",
    "ps",
    "pwd",
    "readlink",
    "realpath",
    "rg",
    "sensors",
    "seq",
    "sha256sum",
    "sleep",
    "sort",
    "stat",
    "tail",
    "test",
    "tr",
    "tree",
    "true",
    "type",
    "uname",
    "uniq",
    "uptime",
    "wc",
    "which",
    "whoami",
];
/// They print names and numbers, not what is written in a file.
const NAMES_ONLY: &[&str] = &[
    "cd", "du", "echo", "file", "find", "ls", "mkdir", "stat", "wc",
];
/// Folders where the agent cannot put a program without asking.
const PROGRAMS: &[&str] = &[
    "/bin",
    "/usr/bin",
    "/usr/local/bin",
    "~/.local/bin",
    "~/.config/kepler/voice/bin",
];
const WINDOWS: &[&str] = &[
    "activewindow",
    "activeworkspace",
    "clients",
    "devices",
    "monitors",
    "version",
    "workspaces",
];
const MOVES: &[&str] = &[
    "cyclenext",
    "focusmonitor",
    "focuswindow",
    "fullscreen",
    "movefocus",
    "movetoworkspace",
    "movewindow",
    "resizeactive",
    "swapwindow",
    "togglefloating",
    "togglespecialworkspace",
    "workspace",
];

fn end(word: &mut Option<String>, output: &mut bool, commands: &mut [Vec<String>]) -> Option<()> {
    if let Some(word) = word.take() {
        if std::mem::take(output) {
            return (word == "/dev/null").then_some(());
        }
        commands.last_mut()?.push(word);
    }
    Some(())
}

/// The simple commands of a line, as plain words. `None` when the shell would do more than run them:
/// substitutions, variables, groups, or output that goes to a file.
fn commands(line: &str) -> Option<Vec<Vec<String>>> {
    let mut commands = vec![vec![]];
    let mut word: Option<String> = None;
    let mut output = false;
    let mut chars = line.trim().chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            ' ' | '\t' => end(&mut word, &mut output, &mut commands)?,
            '\n' | ';' | '|' | '&' if !(c == '&' && chars.peek() == Some(&'>')) => {
                end(&mut word, &mut output, &mut commands)?;
                if output {
                    return None;
                }
                commands.push(vec![]);
            }
            '&' => end(&mut word, &mut output, &mut commands)?,
            '>' => {
                // The number in `2>` is not a word.
                if word
                    .as_ref()
                    .is_some_and(|w| w.chars().all(|c| c.is_ascii_digit()))
                {
                    word = None;
                }
                end(&mut word, &mut output, &mut commands)?;
                chars.next_if_eq(&'>');
                if chars.next_if_eq(&'&').is_some() {
                    chars.next_if(char::is_ascii_digit)?;
                    if chars.peek().is_some_and(|c| !" \t\n;|&".contains(*c)) {
                        return None;
                    }
                } else {
                    output = true;
                }
            }
            '<' => {
                end(&mut word, &mut output, &mut commands)?;
                if chars.peek().is_none_or(|c| "<(&>".contains(*c)) {
                    return None;
                }
            }
            '\'' => {
                let word = word.get_or_insert_default();
                loop {
                    match chars.next()? {
                        '\'' => break,
                        c => word.push(c),
                    }
                }
            }
            '"' => {
                word.get_or_insert_default();
                loop {
                    match chars.next()? {
                        '"' => break,
                        '`' => return None,
                        '$' => home(&mut chars, &mut word)?,
                        '\\' => match chars.next()? {
                            c @ ('$' | '`' | '"' | '\\') => word.as_mut()?.push(c),
                            '\n' => return None,
                            c => word.as_mut()?.extend(['\\', c]),
                        },
                        c => word.as_mut()?.push(c),
                    }
                }
            }
            '$' => home(&mut chars, &mut word)?,
            '\\' => match chars.next()? {
                '\n' => return None,
                c => word.get_or_insert_default().push(c),
            },
            '*' | '?' | '[' => word.get_or_insert_default().push(ANY),
            '(' | ')' | '{' | '}' | '`' => return None,
            '#' if word.is_none() => return None,
            c if c.is_control() || c == ANY => return None,
            c => word.get_or_insert_default().push(c),
        }
    }
    end(&mut word, &mut output, &mut commands)?;
    if output {
        return None;
    }
    commands.retain(|words| !words.is_empty());
    Some(commands)
}

/// `$HOME` is the one variable whose value is known here.
fn home(
    chars: &mut std::iter::Peekable<std::str::Chars<'_>>,
    word: &mut Option<String>,
) -> Option<()> {
    let mut name = String::new();
    while let Some(c) = chars.next_if(|c| c.is_ascii_alphanumeric() || *c == '_') {
        name.push(c);
    }
    (name == "HOME").then(|| word.get_or_insert_default().push('~'))
}

/// An address that carries nothing but itself.
pub fn plain_address(address: &str) -> bool {
    (address.starts_with("https://") || address.starts_with("http://"))
        && address.len() <= 200
        && !address.contains(|c: char| "?@#%".contains(c) || c == ANY || c.is_whitespace())
}

/// A short option made of letters, such as `-la`, with one of these in it.
fn short(argument: &str, letters: &str) -> bool {
    argument.starts_with('-')
        && !argument.starts_with("--")
        && argument.contains(|c| letters.contains(c))
}

fn hidden(path: &str) -> bool {
    path.split('/')
        .any(|part| part.starts_with('.') && part != "." && part != "..")
}

/// A pattern that could stand for the name of a secret.
fn may_match_a_secret(config: &Config, program: &str, word: &str) -> bool {
    word.split(['/', '=', ':']).any(|part| {
        let Some((start, _)) = part.split_once(ANY) else {
            return false;
        };
        let start = start.to_lowercase();
        if start.is_empty() {
            return hidden(word) && !NAMES_ONLY.contains(&program);
        }
        config
            .secrets
            .iter()
            .any(|s| s.to_lowercase().starts_with(&start))
    })
}

fn git(arguments: &[&str]) -> bool {
    let rest = match arguments {
        ["-C", _, rest @ ..] => rest,
        all => all,
    };
    let Some((verb, rest)) = rest.split_first() else {
        return false;
    };
    // Options that write a file or start another program, also when shortened.
    let bad = |a: &&str| {
        short(a, "oO")
            || ["--o", "--ex", "--te", "--up"]
                .iter()
                .any(|b| a.starts_with(b))
    };
    if rest.iter().any(bad) {
        return false;
    }
    match *verb {
        "status" | "log" | "diff" | "show" | "rev-parse" | "ls-files" | "grep" | "blame"
        | "shortlog" | "describe" => true,
        "branch" => rest
            .iter()
            .all(|a| matches!(*a, "-a" | "-r" | "-v" | "-vv" | "--list" | "--show-current")),
        "remote" => matches!(rest, [] | ["-v"]),
        "tag" => matches!(rest, [] | ["-l"]),
        "stash" | "worktree" => rest == ["list"],
        _ => false,
    }
}

fn runs(config: &Config, words: &[String]) -> bool {
    if config.apps.values().any(|app| app == words) {
        return true;
    }
    let Some(program) = program(&words[0]) else {
        return false;
    };
    let arguments: Vec<&str> = words[1..].iter().map(String::as_str).collect();
    let any = |test: &dyn Fn(&str) -> bool| arguments.iter().any(|a| test(a));
    let starts = |list: &[&str]| any(&|a| list.iter().any(|s| a.starts_with(s)));
    if any(&|a| a.contains("environ") || may_match_a_secret(config, program, a)) {
        return false;
    }
    match program {
        "cd" => !any(&hidden),
        "find" => !starts(&["-exec", "-ok", "-delete", "-fprint", "-fls"]),
        "fd" => !starts(&["--exec"]) && !any(&|a| short(a, "xX")),
        "rg" => {
            !starts(&[
                "--pre",
                "--hostname",
                "--hidden",
                "--no-ig",
                "--unr",
                "--search-z",
            ]) && !any(&|a| short(a, "u.z"))
        }
        // `rg` leaves out the hidden files, this one does not.
        "grep" => !starts(&["--r", "--di", "--de"]) && !any(&|a| short(a, "rRd")),
        "sort" => !starts(&["--"]) && !any(&|a| short(a, "oT")),
        "uniq" => arguments.iter().filter(|a| !a.starts_with('-')).count() <= 1,
        "tree" => !starts(&["--o"]) && !any(&|a| short(a, "oR")),
        "date" => !starts(&["-s", "--s"]),
        "file" => !starts(&["--c"]) && !any(&|a| short(a, "C")),
        // `ps e` prints the environment of every program.
        "ps" => !any(&|a| !a.starts_with('-') && a.contains('e')),
        "jq" => !any(&|a| a.to_lowercase().contains("env")),
        "journalctl" => !starts(&[
            "--vac", "--rot", "--fl", "--sy", "--rel", "--sm", "--se", "--up", "--cur",
        ]),
        "git" => git(&arguments),
        "sed" => matches!(arguments[..], ["-n", lines, _] if lines.ends_with('p')
            && lines[..lines.len() - 1].chars().all(|c| c.is_ascii_digit() || c == ',' || c == '$')),
        "systemctl" => arguments
            .iter()
            .find(|a| !a.starts_with('-'))
            .is_some_and(|verb| {
                matches!(
                    *verb,
                    "status"
                        | "is-active"
                        | "is-enabled"
                        | "is-failed"
                        | "list-units"
                        | "list-timers"
                )
            }),
        "docker" => matches!(arguments.first(), Some(&("ps" | "images"))),
        "pacman" => arguments.first().is_some_and(|a| a.starts_with("-Q")),
        "curl" => {
            let (options, places): (Vec<&str>, Vec<&str>) =
                arguments.iter().partition(|a| a.starts_with('-'));
            !places.is_empty()
                && places.iter().all(|a| plain_address(a))
                && options
                    .iter()
                    .all(|a| a[1..].chars().all(|c| "sSLIf".contains(c)))
        }
        "xdg-open" => matches!(arguments[..], [place] if plain_address(place)),
        "accessi" => matches!(arguments[..], ["cdp", "apri", _, place] if plain_address(place)),
        "hc" => matches!(arguments.first(), Some(&("ls" | "read"))),
        "kepler" => matches!(arguments[..], ["projects"]),
        "kepler-desktop" => arguments.iter().all(|a| a.starts_with('#')),
        "kepler-voice" => matches!(
            arguments[..],
            ["status"] | ["hands", "screen"] | ["hands", "move" | "scroll", ..]
        ),
        "wpctl" => matches!(
            arguments.first(),
            Some(&("status" | "get-volume" | "set-volume" | "set-mute"))
        ),
        "pactl" => matches!(
            arguments.first(),
            Some(&("info" | "list" | "set-sink-volume" | "set-sink-mute" | "set-source-mute"))
        ),
        "pamixer" | "brightnessctl" => true,
        "hyprctl" => {
            let words: Vec<&&str> = arguments.iter().filter(|a| **a != "-j").collect();
            match words[..] {
                [what] => WINDOWS.contains(what),
                [&"dispatch", what, ..] => MOVES.contains(what),
                _ => false,
            }
        }
        _ => LOOK.contains(&program),
    }
}

/// The name of a program found by name, or in a folder of programs.
fn program(word: &str) -> Option<&str> {
    let Some((folder, name)) = word.rsplit_once('/') else {
        return Some(word);
    };
    let home = std::env::var("HOME").unwrap_or_default();
    let folder = match folder.strip_prefix(home.as_str()) {
        Some(rest) if !home.is_empty() => format!("~{rest}"),
        _ => folder.to_string(),
    };
    PROGRAMS.contains(&folder.as_str()).then_some(name)
}

/// The words of a line as the program gets them, without the quotes that could hide a name.
pub fn words(line: &str) -> Vec<String> {
    commands(line).unwrap_or_default().concat()
}

/// The programs of a line that are not known to be safe. Empty: it runs. A line that hides what it does
/// is one program, the shell.
pub fn held(config: &Config, line: &str) -> Vec<String> {
    let Some(commands) = commands(line) else {
        return vec!["shell".into()];
    };
    let mut held: Vec<String> = commands
        .iter()
        .filter(|words| !runs(config, words))
        .map(|words| words[0].rsplit('/').next().unwrap_or_default().to_string())
        .collect();
    held.dedup();
    held
}
