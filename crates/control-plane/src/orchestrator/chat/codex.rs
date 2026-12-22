//! Codex CLI as a chat model: the conversation goes to `codex exec` on standard input
//! and the owner's own Codex login pays for it, so no API key is read by this module.
//!
//! The process is closed down to plain text: ephemeral session, read-only sandbox,
//! outside any repository. Text read from a project can reach the model here, and it
//! must not be able to act.

use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

use futures::stream::Stream;
use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, Command};
use tokio::time::Instant;

use super::{claude, ChatMessage};
use crate::processes::ProcessTree;
use kepler_terminal_engine::unit::in_unit;

/// The reasoning efforts `model_reasoning_effort` accepts.
pub const EFFORTS: [&str; 5] = ["minimal", "low", "medium", "high", "xhigh"];

const TURN_LIMIT: Duration = Duration::from_secs(600);

/// The CLI to run: `KEPLER_CODEX_BIN`, else the first `codex` on the path.
pub fn binary() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("KEPLER_CODEX_BIN").map(PathBuf::from) {
        return path.is_file().then_some(path);
    }
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|directory| directory.join("codex"))
        .find(|candidate| candidate.is_file())
}

fn arguments(model: Option<&str>, effort: Option<&str>) -> Vec<String> {
    let mut arguments: Vec<String> = [
        "exec",
        "--json",
        "--ephemeral",
        "--sandbox",
        "read-only",
        "--skip-git-repo-check",
    ]
    .iter()
    .map(ToString::to_string)
    .collect();
    if let Some(model) = model.filter(|model| !model.trim().is_empty()) {
        arguments.extend(["-m".to_string(), model.trim().to_string()]);
    }
    if let Some(effort) = effort.filter(|effort| EFFORTS.contains(effort)) {
        arguments.extend(["-c".to_string(), format!("model_reasoning_effort={effort}")]);
    }
    // A lone dash reads the prompt from standard input.
    arguments.push("-".to_string());
    arguments
}

/// What one line of the CLI's output means for the chat.
#[derive(Debug, PartialEq)]
enum Line {
    Text(String),
    Finished(Result<(), String>),
    Other,
}

fn read_line(line: &str) -> Line {
    let Ok(event) = serde_json::from_str::<Value>(line) else {
        return Line::Other;
    };
    match event["type"].as_str() {
        Some("item.completed") if event["item"]["type"] == "agent_message" => event["item"]["text"]
            .as_str()
            .map_or(Line::Other, |text| Line::Text(text.to_string())),
        Some("turn.completed") => Line::Finished(Ok(())),
        Some("turn.failed") => Line::Finished(Err(event["error"]["message"]
            .as_str()
            .unwrap_or("Codex failed.")
            .to_string())),
        Some("error") => Line::Finished(Err(event["message"]
            .as_str()
            .unwrap_or("Codex returned an error.")
            .to_string())),
        _ => Line::Other,
    }
}

struct Turn {
    /// Before `child`: its programs are looked up while the CLI is still there.
    tree: ProcessTree,
    child: Child,
    lines: tokio::io::Lines<BufReader<tokio::process::ChildStdout>>,
    deadline: Instant,
    wrote_text: bool,
    done: bool,
}

/// Starts a turn. The answer arrives one agent message at a time (Codex emits whole
/// messages, not token deltas); an empty turn is reported through the exit path.
pub async fn open_stream(
    model: Option<&str>,
    effort: Option<&str>,
    system_prompt: &str,
    history: &[ChatMessage],
) -> Result<impl Stream<Item = Result<String, String>>, String> {
    let binary = binary().ok_or("Codex is not installed on this machine.")?;
    let (program, args) = in_unit(
        binary.to_string_lossy().into_owned(),
        arguments(model, effort),
    );
    let mut command = Command::new(program);
    command
        .args(args)
        // Outside any project, so no repository instruction file is picked up.
        .current_dir(std::env::temp_dir())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let mut child = command
        .spawn()
        .map_err(|error| format!("Codex could not start: {error}"))?;

    let mut stdin = child.stdin.take().ok_or("Codex has no input")?;
    let prompt = format!("{system_prompt}\n\n{}", claude::transcript(history));
    tokio::spawn(async move {
        let _ = stdin.write_all(prompt.as_bytes()).await;
    });
    let stdout = child.stdout.take().ok_or("Codex has no output")?;

    let turn = Turn {
        tree: ProcessTree::new(child.id()),
        child,
        lines: BufReader::new(stdout).lines(),
        deadline: Instant::now() + TURN_LIMIT,
        wrote_text: false,
        done: false,
    };

    Ok(futures::stream::unfold(turn, |mut turn| async move {
        while !turn.done {
            let next = tokio::time::timeout_at(turn.deadline, turn.lines.next_line()).await;
            let line = match next {
                Err(_) => {
                    turn.done = true;
                    return Some((Err("Codex did not finish in ten minutes.".into()), turn));
                }
                Ok(Err(error)) => {
                    turn.done = true;
                    return Some((Err(format!("Codex stopped: {error}")), turn));
                }
                Ok(Ok(None)) => {
                    turn.done = true;
                    if turn.wrote_text {
                        break;
                    }
                    let mut stderr = String::new();
                    if let Some(mut pipe) = turn.child.stderr.take() {
                        let _ = pipe.read_to_string(&mut stderr).await;
                    }
                    let reason = stderr
                        .lines()
                        .map(str::trim)
                        .find(|line| !line.is_empty())
                        .unwrap_or("Codex ended without an answer.");
                    return Some((Err(reason.to_string()), turn));
                }
                Ok(Ok(Some(line))) => line,
            };
            match read_line(&line) {
                Line::Text(text) => {
                    turn.wrote_text = true;
                    return Some((Ok(text), turn));
                }
                Line::Finished(result) => {
                    turn.done = true;
                    turn.tree.release();
                    if let Err(error) = result {
                        return Some((Err(error), turn));
                    }
                }
                Line::Other => {}
            }
        }
        None
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arguments_close_the_turn_down() {
        let args = arguments(Some("gpt-5-codex"), Some("high"));
        assert!(args.contains(&"--ephemeral".to_string()));
        assert!(args.contains(&"read-only".to_string()));
        assert!(args.contains(&"--skip-git-repo-check".to_string()));
        assert!(args.windows(2).any(|w| w == ["-m", "gpt-5-codex"]));
        assert!(args
            .windows(2)
            .any(|w| w == ["-c", "model_reasoning_effort=high"]));
        assert_eq!(
            args.last().map(String::as_str),
            Some("-"),
            "prompt comes from stdin"
        );
    }

    #[test]
    fn arguments_skip_unknown_efforts_and_empty_models() {
        let args = arguments(Some("  "), Some("ludicrous"));
        assert!(!args.iter().any(|arg| arg == "-m"));
        assert!(!args.iter().any(|arg| arg == "-c"));
    }

    #[test]
    fn lines_map_agent_messages_and_turn_end() {
        let message = r#"{"type":"item.completed","item":{"id":"item_1","type":"agent_message","text":"OK"}}"#;
        assert_eq!(read_line(message), Line::Text("OK".to_string()));
        assert_eq!(
            read_line(r#"{"type":"turn.completed","usage":{}}"#),
            Line::Finished(Ok(()))
        );
        assert_eq!(
            read_line(r#"{"type":"turn.failed","error":{"message":"boom"}}"#),
            Line::Finished(Err("boom".to_string()))
        );
        // The metadata warning arrives as an error item and must not end the turn.
        let warning =
            r#"{"type":"item.completed","item":{"type":"error","message":"metadata missing"}}"#;
        assert_eq!(read_line(warning), Line::Other);
        assert_eq!(read_line("not json"), Line::Other);
    }
}
