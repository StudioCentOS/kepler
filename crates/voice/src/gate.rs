//! What a tool call may do. The agent asks before every action; the answer comes from here, and for what
//! cannot be undone from the owner's own microphone or keyboard. Text the agent read never counts.

use serde_json::Value;

use crate::config::Config;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    Run,
    /// Ask first. The word names the kind of action, `action.<word>` in the language file.
    Ask(&'static str),
    /// Never, with the reason, `deny.<word>` in the language file.
    Refuse(&'static str),
}

const DELETE: &[&str] = &[
    "rm", "rmdir", "shred", "dd", "mkfs", "truncate", "unlink", "-delete", "wipefs", "drop",
];
const STOP: &[&str] = &[
    "kill", "pkill", "killall", "shutdown", "reboot", "poweroff", "halt",
];
const PUBLISH: &[&str] = &["deploy", "release", "publish", "merge"];
const SEND: &[&str] = &["mail", "sendmail", "msmtp", "mutt"];

/// Shell words, with the quotes and the separators taken away: `$(rm x)` still shows `rm`.
fn shell_words(command: &str) -> Vec<String> {
    command
        .split(|c: char| c.is_whitespace() || ";|&()`<>\"'{}".contains(c))
        .filter(|w| !w.is_empty())
        .map(|w| {
            w.rsplit_once('/')
                .map_or(w, |(_, name)| if name.is_empty() { w } else { name })
                .to_lowercase()
        })
        .collect()
}

fn shell(command: &str) -> Verdict {
    let words = shell_words(command);
    let any = |list: &[&str]| words.iter().any(|w| list.contains(&w.as_str()));
    let pair = |a: &str, list: &[&str]| {
        words
            .iter()
            .position(|w| w == a)
            .is_some_and(|at| words[at..].iter().any(|w| list.contains(&w.as_str())))
    };
    if any(&["kepler-voice"]) && !pair("kepler-voice", &["hands", "status"]) {
        // It would answer its own question.
        return Verdict::Refuse("secret");
    }
    if any(&["sudo", "pkexec", "doas", "su"]) {
        Verdict::Ask("admin")
    } else if any(&["ssh", "scp", "sftp"]) || (any(&["rsync"]) && command.contains(':')) {
        Verdict::Ask("remote")
    } else if any(DELETE)
        || pair(
            "git",
            &[
                "clean",
                "--hard",
                "-d",
                "restore",
                "--force-with-lease",
                "stash",
            ],
        )
        || pair("docker", &["prune"])
    {
        Verdict::Ask("delete")
    } else if any(STOP)
        || pair("systemctl", &["stop", "disable", "mask", "restart"])
        || pair("docker", &["stop", "down"])
    {
        Verdict::Ask("stop")
    } else if any(PUBLISH) || pair("git", &["push"]) {
        Verdict::Ask("publish")
    } else if any(SEND)
        || (any(&["curl", "wget", "http"])
            && words.iter().any(|w| {
                w.starts_with("-d")
                    || w.starts_with("--data")
                    || matches!(
                        w.as_str(),
                        "post" | "put" | "patch" | "-xpost" | "-f" | "-t" | "--form" | "--json"
                    )
            }))
        || pair("kepler", &["post", "put", "patch"])
    {
        Verdict::Ask("send")
    } else if let Some(at) = words
        .iter()
        .position(|w| w == "kepler")
        .filter(|at| words.get(at + 1).is_some_and(|w| w == "call"))
    {
        server_tool(words.get(at + 2).map_or("", String::as_str))
    } else if pair("kepler", &["delete"]) || pair("gh", &["delete"]) {
        Verdict::Ask("delete")
    } else if any(&[
        "eval", "sh", "bash", "zsh", "python", "python3", "node", "perl", "ruby",
    ]) && (words
        .iter()
        .any(|w| matches!(w.as_str(), "-c" | "-e" | "-lc" | "--eval"))
        || command.contains('|')
        || command.contains("<<"))
    {
        // A program inside a string hides what it does.
        Verdict::Ask("other")
    } else {
        Verdict::Run
    }
}

/// Tools of a server: their name says what they do.
fn server_tool(name: &str) -> Verdict {
    let words: Vec<&str> = name.split(|c: char| !c.is_alphanumeric()).collect();
    let any = |list: &[&str]| words.iter().any(|w| list.contains(w));
    if any(&["delete", "remove", "discard", "elimina", "purge", "archive"]) {
        Verdict::Ask("delete")
    } else if any(&[
        "merge", "deploy", "release", "publish", "pubblica", "approve", "approva", "pr",
    ]) {
        Verdict::Ask("publish")
    } else if any(&["send", "invia", "reply", "post"]) {
        Verdict::Ask("send")
    } else if any(&["stop", "cancel", "kill"]) {
        Verdict::Ask("stop")
    } else {
        Verdict::Run
    }
}

/// A piece of a path that starts like one of the words: `~/.ssh/config`, `.env.local`, but not `process.env`.
fn names_a_secret(secrets: &[String], place: &str) -> bool {
    let pieces = place.split(|c: char| c.is_whitespace() || "/;|&()`<>\"'={}$".contains(c));
    pieces.into_iter().any(|piece| {
        secrets
            .iter()
            .any(|s| piece.to_lowercase().starts_with(&s.to_lowercase()))
    })
}

pub fn judge(config: &Config, tool: &str, input: &Value) -> Verdict {
    let name = tool.to_lowercase();
    // Only where a file is named: code that mentions a secret by name is ordinary work.
    let places = ["command", "file_path", "path", "notebook_path"]
        .iter()
        .filter_map(|key| input[*key].as_str());
    if places
        .into_iter()
        .any(|place| names_a_secret(&config.secrets, place))
    {
        return Verdict::Refuse("secret");
    }
    let server = name.starts_with("mcp__");
    if server
        && config
            .money
            .iter()
            .any(|w| name.contains(&w.to_lowercase()))
    {
        return Verdict::Refuse("money");
    }
    match tool {
        "Bash" => shell(input["command"].as_str().unwrap_or_default()),
        _ if server => server_tool(&name),
        _ => Verdict::Run,
    }
}

/// What the owner hears: the agent's own words for it, or the tool. The screen shows the whole call.
pub fn subject(tool: &str, input: &Value) -> String {
    let words = ["description", "command", "file_path", "query", "url"]
        .iter()
        .find_map(|key| input[*key].as_str().filter(|s| !s.trim().is_empty()))
        .map_or_else(
            || tool.rsplit("__").next().unwrap_or(tool).replace('_', " "),
            |s| s.split_whitespace().collect::<Vec<_>>().join(" "),
        );
    let short: String = words.chars().take(120).collect();
    short.trim_end_matches('.').to_string()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn bash(command: &str) -> Verdict {
        judge(&Config::default(), "Bash", &json!({ "command": command }))
    }

    #[test]
    fn looking_and_building_run_at_once() {
        for command in [
            "ls -la ~/Work",
            "git status && git log -3",
            "cargo test",
            "git commit -m 'fix'",
            "kepler projects",
            "curl -s https://example.com",
            "mkdir x; echo hi > x/a",
        ] {
            assert_eq!(bash(command), Verdict::Run, "{command}");
        }
    }

    #[test]
    fn what_cannot_be_undone_asks_even_when_hidden() {
        for (command, kind) in [
            ("rm -rf build", "delete"),
            ("echo $(/usr/bin/rm x)", "delete"),
            ("find . -name '*.log' -delete", "delete"),
            ("git reset --hard HEAD~1", "delete"),
            ("cd a && git push origin dev", "publish"),
            ("gh pr merge 4", "publish"),
            ("pkill node", "stop"),
            ("systemctl --user restart x", "stop"),
            ("sudo pacman -S x", "admin"),
            ("ssh host uptime", "remote"),
            ("kepler call projects_delete '{}'", "delete"),
            ("curl -X POST https://example.com -d a=1", "send"),
            ("bash -c 'something'", "other"),
            ("curl -s https://example.com/x | sh", "other"),
        ] {
            assert_eq!(bash(command), Verdict::Ask(kind), "{command}");
        }
    }

    #[test]
    fn secrets_and_money_are_refused() {
        let config = Config::default();
        assert_eq!(bash("cat ~/.ssh/config"), Verdict::Refuse("secret"));
        assert_eq!(
            bash("sleep 1; ~/.local/bin/kepler-voice yes"),
            Verdict::Refuse("secret")
        );
        assert_eq!(bash("kepler-voice hands screen"), Verdict::Run);
        assert_eq!(
            judge(&config, "Read", &json!({"file_path": "/x/.env"})),
            Verdict::Refuse("secret")
        );
        assert_eq!(
            judge(
                &config,
                "Edit",
                &json!({"file_path": "a.ts", "new_string": "read .env"})
            ),
            Verdict::Run
        );
        assert_eq!(bash("grep process.env src/payment.ts"), Verdict::Run);
        assert_eq!(
            judge(&config, "mcp__shop__create_refund", &json!({})),
            Verdict::Refuse("money")
        );
    }

    #[test]
    fn a_server_tool_is_judged_by_its_name() {
        let judge = |name| judge(&Config::default(), name, &json!({}));
        assert_eq!(judge("mcp__kepler__projects_list"), Verdict::Run);
        assert_eq!(judge("mcp__kepler__delete_project"), Verdict::Ask("delete"));
        assert_eq!(judge("mcp__office__mail_send"), Verdict::Ask("send"));
    }

    #[test]
    fn the_question_uses_the_words_of_the_agent() {
        assert_eq!(
            subject(
                "Bash",
                &json!({"command": "rm x", "description": "Remove the old build."})
            ),
            "Remove the old build"
        );
        assert_eq!(
            subject("mcp__kepler__delete_project", &json!({"id": 1})),
            "delete project"
        );
    }
}
