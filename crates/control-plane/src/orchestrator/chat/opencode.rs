//! OpenCode CLI as a chat model: the conversation goes to `opencode run` on standard
//! input, in JSON event mode, archived so the turn never shows in session lists.
//!
//! The process runs outside any project and without a single tool: text read from a project
//! can reach the model here, and it must not be able to act. Leaving out the auto-approval is
//! not enough, because OpenCode writes files and runs commands without asking.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

use futures::stream::Stream;
use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, Command};
use tokio::time::Instant;

use super::{claude, ChatMessage};
use crate::processes::ProcessTree;
use kepler_agent_runtime::opencode_sessions::keep_apart;
use kepler_terminal_engine::unit::in_unit;

const TURN_LIMIT: Duration = Duration::from_secs(600);

/// OpenCode's settings for a model that only answers, over the ones of the user. They reach a server of
/// its own and not the shared one, which is why `--standalone` goes with them.
const NO_TOOLS: (&str, &str) = (
    "OPENCODE_CONFIG_CONTENT",
    r#"{"permissions":[{"action":"*","resource":"*","effect":"deny"}]}"#,
);

/// The CLI to run: `KEPLER_OPENCODE_BIN`, else the first `opencode` on the path.
pub fn binary() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("KEPLER_OPENCODE_BIN").map(PathBuf::from) {
        return path.is_file().then_some(path);
    }
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|directory| directory.join("opencode"))
        .find(|candidate| candidate.is_file())
}

/// Every model the CLI can reach, as `provider/model`, in its own order. Empty when the CLI is missing,
/// slow or silent: the picker then offers only the CLI's default. The list is kept for a short while,
/// because the picker asks on every open.
pub async fn models() -> Vec<String> {
    const KEEP: Duration = Duration::from_secs(120);
    const LIMIT: Duration = Duration::from_secs(8);
    static CACHE: std::sync::Mutex<Option<(Instant, Vec<String>)>> = std::sync::Mutex::new(None);
    if let Some((at, list)) = CACHE.lock().ok().and_then(|cache| cache.clone()) {
        if at.elapsed() < KEEP {
            return list;
        }
    }
    let Some(binary) = binary() else {
        return Vec::new();
    };
    let output = tokio::time::timeout(
        LIMIT,
        Command::new(binary)
            .arg("models")
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .output(),
    )
    .await;
    let list: Vec<String> = match output {
        Ok(Ok(output)) if output.status.success() => String::from_utf8_lossy(&output.stdout)
            .lines()
            .map(str::trim)
            .filter(|line| line.contains('/'))
            .map(str::to_string)
            .collect(),
        _ => Vec::new(),
    };
    if !list.is_empty() {
        if let Ok(mut cache) = CACHE.lock() {
            *cache = Some((Instant::now(), list.clone()));
        }
    }
    list
}

/// The model spec for `-m`: `provider/model`, with the effort as a `#variant` suffix
/// when the model does not already carry one.
fn model_spec(model: &str, effort: Option<&str>) -> String {
    match effort.filter(|effort| !effort.trim().is_empty()) {
        Some(effort) if !model.contains('#') => format!("{}#{}", model.trim(), effort.trim()),
        _ => model.trim().to_string(),
    }
}

fn arguments(model: Option<&str>, effort: Option<&str>) -> Vec<String> {
    let mut arguments: Vec<String> = ["run", "--standalone", "--format", "json", "--archived"]
        .iter()
        .map(ToString::to_string)
        .collect();
    if let Some(model) = model.filter(|model| !model.trim().is_empty()) {
        arguments.extend(["-m".to_string(), model_spec(model, effort)]);
    }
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
        Some("text") if event["part"]["type"] == "text" => event["part"]["text"]
            .as_str()
            .map_or(Line::Other, |text| Line::Text(text.to_string())),
        Some("step_finish") if event["part"]["reason"] == "stop" => Line::Finished(Ok(())),
        Some("error") => Line::Finished(Err(event["error"]["data"]["message"]
            .as_str()
            .or_else(|| event["error"]["message"].as_str())
            .unwrap_or("OpenCode returned an error.")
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

/// Starts a turn. Text parts stream as they arrive; a finished step with reason
/// `stop` ends the turn.
pub async fn open_stream(
    model: Option<&str>,
    effort: Option<&str>,
    system_prompt: &str,
    history: &[ChatMessage],
) -> Result<impl Stream<Item = Result<String, String>>, String> {
    let binary = binary().ok_or("OpenCode is not installed on this machine.")?;
    // A turn that was cut short must never go on in the user's own service: there it would have tools.
    let mut apart = BTreeMap::new();
    let program = binary.to_string_lossy();
    keep_apart(&program, model, None, &mut apart)
        .await
        .map_err(|error| format!("OpenCode could not start: {error}"))?;
    let (program, args) = in_unit(
        binary.to_string_lossy().into_owned(),
        arguments(model, effort),
    );
    let mut command = Command::new(program);
    command
        .args(args)
        // Outside any project, so no repository instruction file is picked up.
        .current_dir(std::env::temp_dir())
        .envs(apart)
        .env(NO_TOOLS.0, NO_TOOLS.1)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let mut child = command
        .spawn()
        .map_err(|error| format!("OpenCode could not start: {error}"))?;

    let mut stdin = child.stdin.take().ok_or("OpenCode has no input")?;
    let prompt = format!("{system_prompt}\n\n{}", claude::transcript(history));
    tokio::spawn(async move {
        let _ = stdin.write_all(prompt.as_bytes()).await;
    });
    let stdout = child.stdout.take().ok_or("OpenCode has no output")?;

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
                    return Some((Err("OpenCode did not finish in ten minutes.".into()), turn));
                }
                Ok(Err(error)) => {
                    turn.done = true;
                    return Some((Err(format!("OpenCode stopped: {error}")), turn));
                }
                Ok(Ok(None)) => {
                    turn.done = true;
                    match claude::cut_short(&mut turn.child, "OpenCode", turn.wrote_text).await {
                        Some(reason) => return Some((Err(reason), turn)),
                        None => break,
                    }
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
    fn arguments_carry_the_model_and_variant() {
        let args = arguments(Some("opencode/gpt-5-codex"), Some("high"));
        assert!(args.contains(&"--format".to_string()));
        assert!(args.contains(&"json".to_string()));
        assert!(args.contains(&"--archived".to_string()));
        // Without it the turn runs in the shared server, which never sees that tools are off.
        assert!(args.contains(&"--standalone".to_string()));
        let rules: Value = serde_json::from_str(NO_TOOLS.1).unwrap();
        let everything = serde_json::json!([{ "action": "*", "resource": "*", "effect": "deny" }]);
        assert_eq!(rules["permissions"], everything);
        assert!(args
            .windows(2)
            .any(|w| w == ["-m", "opencode/gpt-5-codex#high"]));
        let own_default = arguments(None, Some("high"));
        assert!(
            !own_default.iter().any(|arg| arg == "-m"),
            "no model, no flag"
        );
        let already_variant = arguments(Some("anthropic/claude#low"), Some("high"));
        assert!(already_variant
            .windows(2)
            .any(|w| w == ["-m", "anthropic/claude#low"]));
    }

    #[test]
    fn lines_map_text_parts_and_stop() {
        let text = r#"{"type":"text","part":{"type":"text","text":"OK"}}"#;
        assert_eq!(read_line(text), Line::Text("OK".to_string()));
        let stop = r#"{"type":"step_finish","part":{"type":"step-finish","reason":"stop"}}"#;
        assert_eq!(read_line(stop), Line::Finished(Ok(())));
        let tool_step =
            r#"{"type":"step_finish","part":{"type":"step-finish","reason":"tool-calls"}}"#;
        assert_eq!(read_line(tool_step), Line::Other);
        let error = r#"{"type":"error","error":{"data":{"message":"no provider"}}}"#;
        assert_eq!(
            read_line(error),
            Line::Finished(Err("no provider".to_string()))
        );
        assert_eq!(read_line("plain log line"), Line::Other);
    }
}
