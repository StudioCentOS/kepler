//! Claude Code as a chat model: the conversation goes to `claude -p` on standard input and the
//! owner's subscription pays for it, so no API key is read.
//!
//! The process is closed down: no MCP servers, no plugins, hooks or memory files, and no tool that
//! can change anything or reach the network. Text read from a project can reach the model here, and
//! it must not be able to act. When the project has a folder on this machine the model may read it
//! with `Read`, `Glob` and `Grep`, and only that folder; a picture the owner attached is sent as a
//! picture. Everything that changes the project goes through the owner and the control plane.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use futures::stream::Stream;
use serde::Serialize;
use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, Command};
use tokio::time::Instant;
use utoipa::ToSchema;
use uuid::Uuid;

use super::ChatMessage;
use crate::processes::ProcessTree;
use kepler_terminal_engine::unit::in_unit;

/// The model identifiers this backend answers to. The CLI resolves each family to its newest model.
pub const MODELS: [(&str, &str); 3] = [
    ("claude:opus", "Claude Opus"),
    ("claude:sonnet", "Claude Sonnet"),
    ("claude:haiku", "Claude Haiku"),
];

pub const EFFORTS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];

const TURN_LIMIT: Duration = Duration::from_secs(600);
/// Variables the CLI is given. Everything else the server holds stays with the server.
const CHILD_VARIABLES: &[&str] = &[
    "PATH",
    "HOME",
    "USER",
    "LOGNAME",
    "SHELL",
    "LANG",
    "TERM",
    "TMPDIR",
    "TZ",
    "CLAUDE_CONFIG_DIR",
    "CLAUDE_CODE_OAUTH_TOKEN",
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "NO_PROXY",
    "http_proxy",
    "https_proxy",
    "no_proxy",
    "SSL_CERT_FILE",
    "NODE_EXTRA_CA_CERTS",
];
const CHILD_PREFIXES: &[&str] = &["LC_", "XDG_"];
const SECRET_VARIABLES: [&str; 3] = [
    "ANTHROPIC_API_KEY",
    "ANTHROPIC_AUTH_TOKEN",
    "CLAUDE_CODE_API_KEY",
];

/// How much of one window of the subscription is used, as the CLI last reported it.
#[derive(Clone, Debug, PartialEq, Serialize, ToSchema)]
pub struct UsageWindow {
    /// The window's name in the CLI, such as `five_hour` or `seven_day`.
    pub window: String,
    /// The used fraction, from 0 to 1.
    pub used: f64,
    /// When the window starts again, in seconds since the Unix epoch.
    pub resets_at: i64,
}

static USAGE: Mutex<Vec<UsageWindow>> = Mutex::new(Vec::new());

/// The last figures seen. Empty until the first Claude turn since the engine started.
pub fn usage() -> Vec<UsageWindow> {
    USAGE
        .lock()
        .map(|windows| windows.clone())
        .unwrap_or_default()
}

static ANSWERED: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// The version in a model name of the CLI: `5.6` in `claude-opus-5-6`, without the date some names end with.
fn version(name: &str) -> Option<String> {
    let numbers: Vec<&str> = name
        .split('-')
        .filter(|part| part.len() <= 2 && part.parse::<u8>().is_ok())
        .collect();
    (!numbers.is_empty()).then(|| numbers.join("."))
}

fn remember_model(name: &str) {
    let Ok(mut answered) = ANSWERED.lock() else {
        return;
    };
    for (id, _) in MODELS {
        if family(id).is_some_and(|family| name.split('-').any(|part| part == family)) {
            answered.retain(|known| family(id).is_some_and(|family| !known.contains(family)));
            answered.push(name.to_string());
        }
    }
}

/// The name of a model with the version that last answered. Only the CLI knows which one a family is, so
/// the version is missing until its first answer since the engine started.
pub fn label(model: &str, name: &str) -> String {
    let known = ANSWERED.lock().ok().and_then(|answered| {
        let family = family(model)?;
        answered
            .iter()
            .find(|known| known.contains(family))
            .and_then(|known| version(known))
    });
    known.map_or_else(|| name.to_string(), |version| format!("{name} {version}"))
}

/// The variables to pass on, out of everything the server has.
fn child_environment(vars: impl Iterator<Item = (String, String)>) -> Vec<(String, String)> {
    vars.filter(|(name, _)| {
        !SECRET_VARIABLES.contains(&name.as_str())
            && (CHILD_VARIABLES.contains(&name.as_str())
                || CHILD_PREFIXES.iter().any(|prefix| name.starts_with(prefix)))
    })
    .collect()
}

/// The command line name for a model identifier, or `None` when it is not a Claude one.
pub fn family(model: &str) -> Option<&str> {
    MODELS
        .iter()
        .find(|(id, _)| *id == model)
        .and_then(|(id, _)| id.strip_prefix("claude:"))
}

/// The CLI to run: `KEPLER_CLAUDE_BIN`, else the first `claude` on the path.
pub fn binary() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("KEPLER_CLAUDE_BIN").map(PathBuf::from) {
        return path.is_file().then_some(path);
    }
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|directory| directory.join("claude"))
        .find(|candidate| candidate.is_file())
}

/// Files that stay unreadable even inside the project: secrets, credentials and the repository's own
/// store. A list like this is best effort, so the folder itself is also limited (see `readable_root`).
const UNREADABLE: &[&str] = &[
    "**/.env*",
    "**/*.env",
    "**/.git/**",
    "**/.ssh/**",
    "**/.aws/**",
    "**/.gnupg/**",
    "**/.kube/**",
    "**/.docker/config.json",
    "**/.claude/**",
    "**/.mcp.json",
    "**/.npmrc",
    "**/.netrc",
    "**/.pgpass",
    "**/.pypirc",
    "**/.htpasswd",
    "**/.git-credentials",
    "**/.vault-token",
    "**/kubeconfig*",
    "**/*.tfstate*",
    "**/*.tfvars",
    "**/*.pem",
    "**/*.key",
    "**/*.p12",
    "**/*.pfx",
    "**/*.jks",
    "**/*.kdbx",
    "**/id_rsa*",
    "**/id_dsa*",
    "**/id_ecdsa*",
    "**/id_ed25519*",
    "**/credentials*",
    "**/secrets.*",
    "**/secrets/**",
    "**/token.json",
    "**/service-account*.json",
];

/// What the model is told when it may read the project.
pub const READ_ACCESS_PROMPT: &str = "# Reading the project\nYou can read this project with the tools Read, Glob and Grep, and only this project: other folders, secrets and the `.git` folder are refused. You cannot change anything and you cannot run anything; Kepler's agents do that when the owner approves your plan. Before you order work on a file, read it, so the order names real functions and real lines. Read quietly: do not describe each tool call, answer once you know. Say plainly when a file was refused or does not exist. Secrets and credentials are kept out of your reach on a best-effort basis: if you meet one anyway, do not repeat it.";

/// The permission rules that confine the tools to one folder, or `None` when the folder's name
/// could change what a rule means. Rules with `//` are absolute paths.
fn read_rules(root: &Path) -> Option<(Vec<String>, Vec<String>)> {
    let text = root.to_str()?;
    // Letters, digits and the few marks a folder name really has; anything else could mean something
    // else to the rule parser.
    let plain = |c: char| c.is_alphanumeric() || " _.,/@:+~-".contains(c);
    let parts: Vec<&str> = text.split('/').filter(|part| !part.is_empty()).collect();
    if !root.is_absolute()
        || !text.chars().all(plain)
        || parts.len() < 3
        || parts.iter().any(|part| part.trim() != *part)
        || parts.iter().any(|part| *part == ".." || *part == ".")
    {
        return None;
    }
    let base = format!("/{}/**", text.trim_end_matches('/'));
    let allowed = ["Read", "Glob", "Grep"]
        .iter()
        .map(|tool| format!("{tool}({base})"))
        .collect();
    let denied = ["Read", "Grep"]
        .iter()
        .flat_map(|tool| {
            UNREADABLE
                .iter()
                .map(move |pattern| format!("{tool}({pattern})"))
        })
        .collect();
    Some((allowed, denied))
}

fn arguments(
    family: &str,
    effort: Option<&str>,
    system_prompt_file: &str,
    project: Option<&Path>,
    with_images: bool,
) -> Vec<String> {
    let rules = project.and_then(read_rules);
    let mut arguments: Vec<String> = [
        "-p",
        "--output-format",
        "stream-json",
        "--verbose",
        "--include-partial-messages",
        "--safe-mode",
        "--strict-mcp-config",
        "--no-session-persistence",
        // No settings file of any folder or user: the rules below are the only ones.
        "--setting-sources",
        "",
        "--tools",
        if rules.is_some() {
            "Read,Glob,Grep"
        } else {
            ""
        },
        "--model",
        family,
        "--system-prompt-file",
        system_prompt_file,
    ]
    .iter()
    .map(ToString::to_string)
    .collect();
    if with_images {
        arguments.extend(["--input-format".to_string(), "stream-json".to_string()]);
    }
    if let Some((allowed, denied)) = rules {
        // `dontAsk` refuses everything the rules do not allow, instead of waiting for an answer
        // nobody can give.
        arguments.extend(["--permission-mode".to_string(), "dontAsk".to_string()]);
        arguments.push("--allowed-tools".to_string());
        arguments.extend(allowed);
        arguments.push("--disallowed-tools".to_string());
        arguments.extend(denied);
    }
    if let Some(effort) = effort.filter(|effort| EFFORTS.contains(effort)) {
        arguments.extend(["--effort".to_string(), effort.to_string()]);
    }
    arguments
}

/// The one line of input for a turn that carries pictures: the pictures, then the words.
fn image_message(history: &[ChatMessage]) -> Option<String> {
    let images = &history.last()?.images;
    if images.is_empty() {
        return None;
    }
    let mut content: Vec<Value> = images
        .iter()
        .map(|image| {
            serde_json::json!({
                "type": "image",
                "source": {"type": "base64", "media_type": image.media_type, "data": image.data_base64},
            })
        })
        .collect();
    content.push(serde_json::json!({"type": "text", "text": transcript(history)}));
    Some(
        serde_json::json!({"type": "user", "message": {"role": "user", "content": content}})
            .to_string(),
    )
}

/// One prompt out of the thread: the CLI takes a single message, so earlier turns are quoted.
pub(super) fn transcript(history: &[ChatMessage]) -> String {
    let Some((last, earlier)) = history.split_last() else {
        return String::new();
    };
    if earlier.is_empty() {
        return last.content.clone();
    }
    let mut prompt = String::from("The conversation so far, for context:\n\n");
    for message in earlier {
        let speaker = if message.role == "user" {
            "Owner"
        } else {
            "You"
        };
        prompt.push_str(&format!("{speaker}: {}\n\n", message.content));
    }
    prompt.push_str("Answer this new message:\n\n");
    prompt.push_str(&last.content);
    prompt
}

/// What one line of the CLI's output means for the chat.
#[derive(Debug, PartialEq)]
enum Line {
    Model(String),
    Text(String),
    /// A new block of text begins: after a tool call the answer continues in a new paragraph.
    TextBlock,
    Usage(Vec<UsageWindow>),
    /// A tool the CLI started, finished or filled in: the chat shows it as a step of the answer.
    Tool(Value),
    Finished(Result<Option<String>, String>),
    Other,
}

/// Marks a stream item that is a tool step and not text of the answer. A private-use character
/// cannot start real text, so the answer is never mistaken for a step.
const TOOL_MARK: char = '\u{E000}';

/// The step a stream item carries, when it carries one.
pub fn tool_step(item: &str) -> Option<Value> {
    serde_json::from_str(item.strip_prefix(TOOL_MARK)?).ok()
}

/// One short line that says what a tool call does, from its input.
fn tool_label(name: &str, input: &Value) -> String {
    let pick = |keys: &[&str]| {
        keys.iter()
            .find_map(|key| input[*key].as_str())
            .map(|text| {
                text.lines()
                    .next()
                    .unwrap_or("")
                    .chars()
                    .take(90)
                    .collect::<String>()
            })
    };
    let target = pick(&[
        "file_path",
        "path",
        "command",
        "pattern",
        "url",
        "query",
        "description",
    ]);
    match target {
        Some(target) if !target.is_empty() => format!("{name} {target}"),
        _ => name.to_string(),
    }
}

fn tool_item(trace: &Value) -> String {
    format!("{TOOL_MARK}{trace}")
}

fn read_line(line: &str) -> Line {
    let Ok(event) = serde_json::from_str::<Value>(line) else {
        return Line::Other;
    };
    match event["type"].as_str() {
        Some("system") if event["subtype"] == "init" => event["model"]
            .as_str()
            .map_or(Line::Other, |model| Line::Model(model.to_string())),
        Some("stream_event") if event["event"]["delta"]["type"] == "text_delta" => event["event"]
            ["delta"]["text"]
            .as_str()
            .map_or(Line::Other, |text| Line::Text(text.to_string())),
        Some("stream_event")
            if event["event"]["type"] == "content_block_start"
                && event["event"]["content_block"]["type"] == "text" =>
        {
            Line::TextBlock
        }
        Some("stream_event")
            if event["event"]["type"] == "content_block_start"
                && event["event"]["content_block"]["type"] == "tool_use"
                && event["event"]["content_block"]["id"].is_string() =>
        {
            let block = &event["event"]["content_block"];
            let name = block["name"].as_str().unwrap_or("Tool");
            Line::Tool(serde_json::json!({
                "id": block["id"], "tool": name, "label": name,
                "status": "running", "summary": "",
            }))
        }
        Some("assistant") => event["message"]["content"]
            .as_array()
            .and_then(|blocks| blocks.iter().find(|block| block["type"] == "tool_use"))
            .map_or(Line::Other, |block| {
                let name = block["name"].as_str().unwrap_or("Tool");
                let label = tool_label(name, &block["input"]);
                Line::Tool(serde_json::json!({
                    "id": block["id"], "tool": name, "label": label,
                    "status": "running", "summary": label,
                }))
            }),
        Some("user") => event["message"]["content"]
            .as_array()
            .and_then(|blocks| blocks.iter().find(|block| block["type"] == "tool_result"))
            .map_or(Line::Other, |block| {
                let failed = block["is_error"].as_bool().unwrap_or(false);
                let output = match &block["content"] {
                    Value::String(text) => text.clone(),
                    other => other
                        .as_array()
                        .map(|parts| {
                            parts
                                .iter()
                                .filter_map(|part| part["text"].as_str())
                                .collect::<Vec<_>>()
                                .join("\n")
                        })
                        .unwrap_or_default(),
                };
                Line::Tool(serde_json::json!({
                    "id": block["tool_use_id"], "status": if failed { "error" } else { "ok" },
                    "output": output.chars().take(2000).collect::<String>(),
                }))
            }),
        Some("rate_limit_event") => {
            let windows = event["rate_limit_info"]["unifiedWindows"]
                .as_object()
                .into_iter()
                .flatten()
                .filter_map(|(name, window)| {
                    Some(UsageWindow {
                        window: name.clone(),
                        used: window["utilization"].as_f64()?,
                        resets_at: window["resetsAt"].as_i64()?,
                    })
                })
                .collect();
            Line::Usage(windows)
        }
        Some("result") => {
            let text = event["result"].as_str().map(str::to_string);
            if event["is_error"].as_bool().unwrap_or(false) {
                // An error of the CLI itself, unlike one of the model, comes in a list of its own.
                let own = || event["errors"][0].as_str().map(str::to_string);
                Line::Finished(Err(text
                    .or_else(own)
                    .unwrap_or_else(|| "Claude Code returned an error.".into())))
            } else {
                Line::Finished(Ok(text))
            }
        }
        _ => Line::Other,
    }
}

/// The system prompt on disk for the length of one turn: too long for an argument, and arguments are
/// visible to every process on the machine.
struct PromptFile(PathBuf);

impl PromptFile {
    async fn write(text: &str) -> std::io::Result<Self> {
        let path = std::env::temp_dir().join(format!("kepler-chat-{}.md", Uuid::new_v4()));
        let mut options = tokio::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        options.mode(0o600);
        let file = Self(path);
        let mut handle = options.open(&file.0).await?;
        handle.write_all(text.as_bytes()).await?;
        handle.flush().await?;
        Ok(file)
    }
}

impl Drop for PromptFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

struct Turn {
    /// Before `child`: its programs are looked up while the CLI is still there.
    tree: ProcessTree,
    child: Child,
    lines: tokio::io::Lines<BufReader<tokio::process::ChildStdout>>,
    deadline: Instant,
    model: Arc<OnceLock<String>>,
    wrote_text: bool,
    done: bool,
    files: Vec<PromptFile>,
    /// How to start again when the CLI or its session is not what Kepler expected.
    other_ways: Vec<OtherWay>,
}

/// The CLI keeps the instructions of the first turn for the whole session unless this is off, and the
/// board, the projects and the orders of a turn change with every message.
const FRESH_INSTRUCTIONS: [&str; 2] = ["--system-prompt-snapshot", "off"];
const NO_FRESH_INSTRUCTIONS: &str = "unknown option '--system-prompt-snapshot'";

/// The same direct turn started in another way: on the other side of its session (opened again when it was
/// to be resumed, resumed when it was to be opened), or without an option that an older CLI does not have.
struct OtherWay {
    /// What the CLI says when this is the way to go on.
    when: &'static str,
    binary: PathBuf,
    args: Vec<String>,
    cwd: PathBuf,
    prompt: String,
}

impl Turn {
    /// Starts again in the way that `reason` asks for, each way once. The CLI deletes old
    /// sessions and a copied database never had them: without this the conversation would never answer
    /// again. The opposite happens when the first answer was cut off after the session was opened.
    fn go_on_after(&mut self, reason: &str) -> bool {
        if self.wrote_text {
            return false;
        }
        let Some(found) = self
            .other_ways
            .iter()
            .position(|other| reason.contains(other.when))
        else {
            return false;
        };
        let other = self.other_ways.remove(found);
        let mut other_ways = std::mem::take(&mut self.other_ways);
        if other.when == NO_FRESH_INSTRUCTIONS {
            for way in &mut other_ways {
                way.args = without_fresh_instructions(&way.args);
            }
        }
        let files = std::mem::take(&mut self.files);
        match spawn_turn(other.binary, other.args, other.cwd, other.prompt, files) {
            Ok((turn, _)) => {
                *self = Turn {
                    deadline: self.deadline,
                    model: self.model.clone(),
                    other_ways,
                    ..turn
                };
                true
            }
            Err(error) => {
                tracing::warn!(%error, "the conversation could not start another CLI session");
                false
            }
        }
    }
}

/// Starts a turn. The returned cell holds the exact model name once the CLI has said it.
pub async fn open_stream(
    family: &str,
    effort: Option<&str>,
    system_prompt: &str,
    history: &[ChatMessage],
    project: Option<&Path>,
) -> Result<
    (
        impl Stream<Item = Result<String, String>>,
        Arc<OnceLock<String>>,
    ),
    String,
> {
    let binary = binary().ok_or("Claude Code is not installed on this machine.")?;
    let project = project.filter(|root| read_rules(root).is_some() && root.is_dir());
    let system_prompt = match project {
        Some(_) => format!("{system_prompt}\n\n{READ_ACCESS_PROMPT}"),
        None => system_prompt.to_string(),
    };
    let picture_line = image_message(history);
    let prompt_file = PromptFile::write(&system_prompt)
        .await
        .map_err(|error| format!("the instructions could not be written: {error}"))?;

    let (turn, model) = spawn_turn(
        binary,
        arguments(
            family,
            effort,
            &prompt_file.0.to_string_lossy(),
            project,
            picture_line.is_some(),
        ),
        // The project itself when the model may read it, else outside any project, so no
        // instruction file of a repository is picked up.
        project.map_or_else(std::env::temp_dir, Path::to_path_buf),
        picture_line.unwrap_or_else(|| transcript(history)),
        vec![prompt_file],
    )?;
    Ok((into_stream(turn), model))
}

/// How a direct conversation reaches its CLI session: the first turn opens it, later ones resume it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Session {
    pub id: Uuid,
    pub resume: bool,
}

/// The personal instructions of whoever runs the server are not the project's. Leaving `user` out of the
/// setting sources is not enough: the CLI also reads `.claude/CLAUDE.md` in every folder above the one it
/// works in, and the worktrees are under the home folder.
fn without_personal_instructions(home: &Path) -> String {
    let personal = home.join(".claude");
    serde_json::json!({
        "claudeMdExcludes": [personal.join("CLAUDE.md"), personal.join("rules/**")]
    })
    .to_string()
}

/// The command line of a direct turn: the CLI as the owner would run it, with its own tools, in a
/// folder of its own. Edits are accepted; the folder is a worktree, so the owner's checkout is
/// never the one that changes.
fn direct_arguments(
    family: &str,
    effort: Option<&str>,
    system_prompt_file: &str,
    session: Session,
    mcp: Option<(&str, &str)>,
) -> Vec<String> {
    const TOOLS: &str = "Read,Glob,Grep,Edit,Write,Bash,WebFetch,WebSearch,Task,TodoWrite";
    let tools = match mcp {
        Some((_, servers)) => format!("{TOOLS},{servers}"),
        None => TOOLS.to_string(),
    };
    let mut arguments: Vec<String> = [
        "-p",
        "--output-format",
        "stream-json",
        "--verbose",
        "--include-partial-messages",
        "--model",
        family,
        // No plugin servers and no user hooks: they cost about two seconds before the first word,
        // and the repository's own instructions still apply.
        "--strict-mcp-config",
        "--setting-sources",
        "project,local",
        "--append-system-prompt-file",
        system_prompt_file,
        "--permission-mode",
        "acceptEdits",
        "--allowed-tools",
        &tools,
    ]
    .iter()
    .map(ToString::to_string)
    .collect();
    if let Some(home) = std::env::var_os("HOME") {
        arguments.extend([
            "--settings".to_string(),
            without_personal_instructions(Path::new(&home)),
        ]);
    }
    arguments.extend(FRESH_INSTRUCTIONS.map(String::from));
    arguments.extend([
        if session.resume {
            "--resume"
        } else {
            "--session-id"
        }
        .to_string(),
        session.id.to_string(),
    ]);
    if let Some((file, _)) = mcp {
        arguments.extend(["--mcp-config".to_string(), file.to_string()]);
    }
    if let Some(effort) = effort.filter(|effort| EFFORTS.contains(effort)) {
        arguments.extend(["--effort".to_string(), effort.to_string()]);
    }
    arguments
}

/// Every tool of the servers in these settings, as the list of allowed tools names them.
fn server_names(config: &str) -> String {
    let config: serde_json::Value = serde_json::from_str(config).unwrap_or_default();
    let servers = config["mcpServers"].as_object();
    let names = servers.into_iter().flatten();
    let names: Vec<String> = names.map(|(name, _)| format!("mcp__{name}")).collect();
    names.join(",")
}

fn without_fresh_instructions(arguments: &[String]) -> Vec<String> {
    let at = arguments
        .iter()
        .position(|item| item == FRESH_INSTRUCTIONS[0]);
    let skipped = |index: usize| at.is_some_and(|at| index == at || index == at + 1);
    let kept = arguments
        .iter()
        .enumerate()
        .filter(|(index, _)| !skipped(*index));
    kept.map(|(_, item)| item.clone()).collect()
}

/// Starts a direct turn: Claude Code itself is the conversation. Tool steps come out of the stream
/// as items that [`tool_step`] reads.
pub async fn open_direct(
    family: &str,
    effort: Option<&str>,
    system_prompt: &str,
    history: &[ChatMessage],
    folder: &Path,
    session: Session,
    mcp_config: Option<&str>,
) -> Result<
    (
        impl Stream<Item = Result<String, String>>,
        Arc<OnceLock<String>>,
    ),
    String,
> {
    let binary = binary().ok_or("Claude Code is not installed on this machine.")?;
    direct_turn(
        binary,
        family,
        effort,
        system_prompt,
        history,
        folder,
        session,
        mcp_config,
    )
    .await
    .map(|(turn, model)| (into_stream(turn), model))
}

#[allow(clippy::too_many_arguments)]
async fn direct_turn(
    binary: PathBuf,
    family: &str,
    effort: Option<&str>,
    system_prompt: &str,
    history: &[ChatMessage],
    folder: &Path,
    session: Session,
    mcp_config: Option<&str>,
) -> Result<(Turn, Arc<OnceLock<String>>), String> {
    let prompt_file = PromptFile::write(system_prompt)
        .await
        .map_err(|error| format!("the instructions could not be written: {error}"))?;
    // The tool server's settings carry a token: on disk for this turn only, readable by the owner.
    let mcp_file = match mcp_config {
        Some(config) => Some((
            PromptFile::write(config)
                .await
                .map_err(|error| format!("the tool settings could not be written: {error}"))?,
            server_names(config),
        )),
        None => None,
    };
    let args = |session| {
        direct_arguments(
            family,
            effort,
            &prompt_file.0.to_string_lossy(),
            session,
            mcp_file
                .as_ref()
                .map(|(file, servers)| (file.0.to_str().unwrap_or_default(), servers.as_str())),
        )
    };
    // A resumed session already holds the earlier turns: only the new message goes in.
    let prompt = |session: Session| match (session.resume, history.last()) {
        (true, Some(last)) => last.content.clone(),
        _ => transcript(history),
    };
    let other = Session {
        resume: !session.resume,
        ..session
    };
    let other_session = OtherWay {
        when: if session.resume {
            "No conversation found with session ID"
        } else {
            "is already in use"
        },
        binary: binary.clone(),
        args: args(other),
        cwd: folder.to_path_buf(),
        prompt: prompt(other),
    };
    let (args, prompt) = (args(session), prompt(session));
    let older_cli = OtherWay {
        when: NO_FRESH_INSTRUCTIONS,
        binary: binary.clone(),
        args: without_fresh_instructions(&args),
        cwd: folder.to_path_buf(),
        prompt: prompt.clone(),
    };
    let (mut turn, model) = spawn_turn(
        binary,
        args,
        folder.to_path_buf(),
        prompt,
        std::iter::once(prompt_file)
            .chain(mcp_file.map(|(file, _)| file))
            .collect(),
    )?;
    turn.other_ways = vec![other_session, older_cli];
    Ok((turn, model))
}

/// Starts the CLI process for one turn and hands it the prompt.
fn spawn_turn(
    binary: PathBuf,
    args: Vec<String>,
    cwd: PathBuf,
    prompt: String,
    files: Vec<PromptFile>,
) -> Result<(Turn, Arc<OnceLock<String>>), String> {
    let (program, args) = in_unit(binary.to_string_lossy().into_owned(), args);
    let mut command = Command::new(program);
    command
        .args(args)
        .current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    // Only what the CLI needs to find its own login: nothing of the server's configuration, such as
    // its database address, reaches a process that reads text from projects.
    command.env_clear();
    for (name, value) in child_environment(std::env::vars()) {
        command.env(name, value);
    }
    let mut child = command
        .spawn()
        .map_err(|error| format!("Claude Code could not start: {error}"))?;

    let mut stdin = child.stdin.take().ok_or("Claude Code has no input")?;
    tokio::spawn(async move {
        let _ = stdin.write_all(prompt.as_bytes()).await;
        let _ = stdin.write_all(b"\n").await;
    });
    let stdout = child.stdout.take().ok_or("Claude Code has no output")?;

    let model = Arc::new(OnceLock::new());
    let turn = Turn {
        tree: ProcessTree::new(child.id()),
        child,
        lines: BufReader::new(stdout).lines(),
        deadline: Instant::now() + TURN_LIMIT,
        model: model.clone(),
        wrote_text: false,
        done: false,
        files,
        other_ways: Vec::new(),
    };
    Ok((turn, model))
}

/// Why a CLI whose output ended has not answered in full: it wrote nothing, or it failed or was ended
/// (by its memory limit, for one) after the first words. `None` when the answer is whole.
pub(super) async fn cut_short(child: &mut Child, name: &str, wrote_text: bool) -> Option<String> {
    let mut stderr = String::new();
    let end = async {
        if let Some(mut pipe) = child.stderr.take() {
            let _ = pipe.read_to_string(&mut stderr).await;
        }
        child.wait().await
    };
    // A command it left behind can keep the pipe open.
    let status = tokio::time::timeout(Duration::from_secs(5), end).await;
    let failed = matches!(status, Ok(Ok(status)) if !status.success());
    if wrote_text && !failed {
        return None;
    }
    let reason = stderr.lines().map(str::trim).find(|line| !line.is_empty());
    Some(match reason {
        Some(reason) => reason.to_string(),
        None if wrote_text => format!("{name} ended before the answer was complete."),
        None => format!("{name} ended without an answer."),
    })
}

fn into_stream(turn: Turn) -> impl Stream<Item = Result<String, String>> {
    futures::stream::unfold(turn, |mut turn| async move {
        while !turn.done {
            let next = tokio::time::timeout_at(turn.deadline, turn.lines.next_line()).await;
            let line = match next {
                Err(_) => {
                    turn.done = true;
                    return Some((
                        Err("Claude Code did not finish in ten minutes.".into()),
                        turn,
                    ));
                }
                Ok(Err(error)) => {
                    turn.done = true;
                    return Some((Err(format!("Claude Code stopped: {error}")), turn));
                }
                Ok(Ok(None)) => {
                    turn.done = true;
                    match cut_short(&mut turn.child, "Claude Code", turn.wrote_text).await {
                        Some(reason) if turn.go_on_after(&reason) => continue,
                        Some(reason) => return Some((Err(reason), turn)),
                        None => break,
                    }
                }
                Ok(Ok(Some(line))) => line,
            };
            match read_line(&line) {
                Line::Model(name) => {
                    remember_model(&name);
                    let _ = turn.model.set(name);
                }
                Line::Text(text) => {
                    turn.wrote_text = true;
                    return Some((Ok(text), turn));
                }
                Line::TextBlock if turn.wrote_text => {
                    return Some((Ok("\n\n".to_string()), turn));
                }
                Line::TextBlock => {}
                Line::Usage(windows) => {
                    if let Ok(mut usage) = USAGE.lock() {
                        *usage = windows;
                    }
                }
                Line::Tool(step) => return Some((Ok(tool_item(&step)), turn)),
                Line::Finished(result) => {
                    turn.done = true;
                    turn.tree.release();
                    match result {
                        Err(error) if turn.go_on_after(&error) => {}
                        Err(error) => return Some((Err(error), turn)),
                        // A turn that sent no partial text still has its answer here.
                        Ok(Some(text)) if !turn.wrote_text => return Some((Ok(text), turn)),
                        Ok(_) => {}
                    }
                }
                Line::Other => {}
            }
        }
        None
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_family_shows_the_version_that_last_answered() {
        assert_eq!(label("claude:opus", "Claude Opus"), "Claude Opus");
        remember_model("claude-opus-5-5");
        remember_model("claude-opus-5-6");
        remember_model("claude-haiku-4-5-20251001");
        assert_eq!(label("claude:opus", "Claude Opus"), "Claude Opus 5.6");
        assert_eq!(label("claude:haiku", "Claude Haiku"), "Claude Haiku 4.5");
        assert_eq!(label("claude:sonnet", "Claude Sonnet"), "Claude Sonnet");
    }

    #[test]
    fn the_chat_runs_with_no_tools_and_no_customizations() {
        let arguments = arguments("opus", Some("high"), "/tmp/prompt.md", None, false);
        let after = |flag: &str| {
            let position = arguments.iter().position(|item| item == flag)?;
            arguments.get(position + 1).map(String::as_str)
        };

        assert_eq!(after("--tools"), Some(""));
        assert!(arguments.iter().any(|item| item == "--safe-mode"));
        assert!(arguments.iter().any(|item| item == "--strict-mcp-config"));
        assert_eq!(after("--model"), Some("opus"));
        assert_eq!(after("--effort"), Some("high"));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_conversation_whose_cli_session_is_gone_goes_on_in_a_new_one() {
        use futures::StreamExt;
        use std::os::unix::fs::PermissionsExt;
        let folder = std::env::temp_dir().join(format!("kepler-session-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&folder).expect("folder");
        let cli = folder.join("claude");
        // It keeps no session: it refuses to resume one, and to open one that `taken` names.
        let script = r#"#!/bin/sh
asked=$(cat)
case "$*" in
*--resume*) if [ ! -e taken ]; then
  echo '{"type":"result","is_error":true,"errors":["No conversation found with session ID: x"]}'; exit 1
fi;;
*) if [ -e taken ]; then echo "Error: Session ID x is already in use." >&2; exit 1; fi;;
esac
printf '%s' "$asked" > asked
echo '{"type":"result","is_error":false,"result":"I am here."}'
"#;
        std::fs::write(&cli, script).expect("cli");
        std::fs::set_permissions(&cli, std::fs::Permissions::from_mode(0o755)).expect("mode");
        let history = [
            ChatMessage::text("user", "Remember blue."),
            ChatMessage::text("assistant", "I will."),
            ChatMessage::text("user", "Which colour?"),
        ];
        let answer = |resume| {
            let session = Session {
                id: Uuid::new_v4(),
                resume,
            };
            let (cli, folder, history) = (cli.clone(), &folder, &history);
            async move {
                let turn = direct_turn(cli, "sonnet", None, "", history, folder, session, None);
                let (turn, _) = turn.await.expect("turn");
                into_stream(turn).collect::<Vec<_>>().await
            }
        };
        let here = vec![Ok("I am here.".to_string())];
        assert_eq!(answer(true).await, here);
        let asked = std::fs::read_to_string(folder.join("asked")).expect("asked");
        assert!(asked.contains("Remember blue."), "{asked}");

        std::fs::write(folder.join("taken"), "").expect("taken");
        assert_eq!(answer(false).await, here);
        let asked = std::fs::read_to_string(folder.join("asked")).expect("asked");
        assert_eq!(asked.trim(), "Which colour?");

        // An older CLI does not know every option, and its session may be gone as well.
        std::fs::remove_file(folder.join("taken")).expect("free");
        let older = script.replace(
            "case \"$*\" in\n",
            "case \"$*\" in\n*--system-prompt-snapshot*) echo \"error: unknown option '--system-prompt-snapshot'\" >&2; exit 1;;\n",
        );
        std::fs::write(&cli, older).expect("cli");
        assert_eq!(answer(true).await, here);
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn a_direct_turn_gets_the_tools_of_the_cli_and_a_session_that_resumes() {
        let id = Uuid::nil();
        let first = direct_arguments(
            "opus",
            None,
            "/tmp/p.md",
            Session { id, resume: false },
            None,
        );
        let later = direct_arguments(
            "opus",
            None,
            "/tmp/p.md",
            Session { id, resume: true },
            Some((
                "/tmp/m.json",
                &server_names(r#"{"mcpServers":{"kepler":{},"kepler-notes":{}}}"#),
            )),
        );
        let after = |arguments: &[String], flag: &str| {
            let position = arguments.iter().position(|item| item == flag)?;
            arguments.get(position + 1).cloned()
        };
        assert_eq!(after(&first, "--session-id"), Some(id.to_string()));
        assert_eq!(after(&later, "--resume"), Some(id.to_string()));
        assert_eq!(
            after(&later, "--mcp-config").as_deref(),
            Some("/tmp/m.json")
        );
        assert!(after(&later, "--allowed-tools")
            .is_some_and(|tools| tools.ends_with("TodoWrite,mcp__kepler,mcp__kepler-notes")));
        // What changed since the first message reaches a resumed session too.
        assert_eq!(
            after(&later, "--system-prompt-snapshot"),
            Some("off".to_string())
        );
        assert_eq!(without_fresh_instructions(&later).len(), later.len() - 2);
        assert!(!first
            .iter()
            .any(|item| item == "--tools" || item == "--safe-mode"));
        // The project's own instructions apply, the personal ones of the machine's user do not.
        let home = std::env::var("HOME").expect("home");
        let settings: serde_json::Value =
            serde_json::from_str(&after(&first, "--settings").expect("settings")).expect("json");
        assert_eq!(
            settings["claudeMdExcludes"],
            serde_json::json!([
                format!("{home}/.claude/CLAUDE.md"),
                format!("{home}/.claude/rules/**")
            ])
        );
        assert!(after(&first, "--allowed-tools")
            .is_some_and(|tools| tools.contains("Edit") && tools.contains("Bash")));
        assert_eq!(
            after(&first, "--permission-mode").as_deref(),
            Some("acceptEdits")
        );
    }

    #[test]
    fn tool_calls_and_their_results_become_steps_and_text_stays_text() {
        let started = read_line(
            r#"{"type":"stream_event","event":{"type":"content_block_start","content_block":{"type":"tool_use","id":"t1","name":"Edit"}}}"#,
        );
        assert!(
            matches!(&started, Line::Tool(step) if step["status"] == "running" && step["tool"] == "Edit")
        );
        let filled = read_line(
            r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t1","name":"Edit","input":{"file_path":"calc.py"}}]}}"#,
        );
        assert!(matches!(&filled, Line::Tool(step) if step["label"] == "Edit calc.py"));
        let done = read_line(
            r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t1","content":"ok","is_error":false}]}}"#,
        );
        assert!(matches!(&done, Line::Tool(step) if step["status"] == "ok" && step["id"] == "t1"));

        let item = tool_item(&serde_json::json!({"id": "t1"}));
        assert_eq!(
            tool_step(&item).map(|step| step["id"].clone()),
            Some(serde_json::json!("t1"))
        );
        assert_eq!(tool_step("an answer that begins like prose"), None);
    }

    #[test]
    fn an_unknown_effort_is_not_passed_on() {
        let arguments = arguments(
            "haiku",
            Some("--dangerously"),
            "/tmp/prompt.md",
            None,
            false,
        );

        assert!(!arguments.iter().any(|item| item == "--effort"));
        assert!(!arguments.iter().any(|item| item == "--dangerously"));
    }

    #[test]
    fn only_the_listed_identifiers_name_a_claude_model() {
        assert_eq!(family("claude:sonnet"), Some("sonnet"));
        assert_eq!(family("claude:--help"), None);
        assert_eq!(family("nvidia/nemotron"), None);
    }

    #[test]
    fn output_lines_become_text_model_usage_and_errors() {
        assert_eq!(
            read_line(
                r#"{"type":"stream_event","event":{"delta":{"type":"text_delta","text":"Hi"}}}"#
            ),
            Line::Text("Hi".into())
        );
        assert_eq!(
            read_line(r#"{"type":"system","subtype":"init","model":"claude-opus-5-5"}"#),
            Line::Model("claude-opus-5-5".into())
        );
        assert_eq!(
            read_line(
                r#"{"type":"rate_limit_event","rate_limit_info":{"unifiedWindows":{"seven_day":{"utilization":0.4,"resetsAt":100}}}}"#
            ),
            Line::Usage(vec![UsageWindow {
                window: "seven_day".into(),
                used: 0.4,
                resets_at: 100
            }])
        );
        assert_eq!(
            read_line(r#"{"type":"result","is_error":true,"result":"Not logged in"}"#),
            Line::Finished(Err("Not logged in".into()))
        );
    }

    #[test]
    fn earlier_turns_are_quoted_before_the_new_message() {
        let message = |role: &str, content: &str| ChatMessage::text(role, content);
        assert_eq!(transcript(&[message("user", "Hello")]), "Hello");

        let prompt = transcript(&[
            message("user", "Name it Kepler"),
            message("assistant", "Done"),
            message("user", "What did I call it?"),
        ]);

        assert!(prompt.contains("Owner: Name it Kepler"));
        assert!(prompt.contains("You: Done"));
        assert!(prompt.ends_with("What did I call it?"));
    }

    fn after<'a>(arguments: &'a [String], flag: &str) -> Vec<&'a str> {
        let Some(position) = arguments.iter().position(|item| item == flag) else {
            return Vec::new();
        };
        arguments[position + 1..]
            .iter()
            .take_while(|item| !item.starts_with("--"))
            .map(String::as_str)
            .collect()
    }

    #[test]
    fn a_project_folder_opens_three_read_tools_and_nothing_else() {
        let root = Path::new("/home/someone/work/demo");
        let arguments = arguments("sonnet", None, "/tmp/p.md", Some(root), false);

        assert_eq!(after(&arguments, "--tools"), ["Read,Glob,Grep"]);
        assert_eq!(after(&arguments, "--permission-mode"), ["dontAsk"]);
        assert_eq!(
            after(&arguments, "--allowed-tools"),
            [
                "Read(//home/someone/work/demo/**)",
                "Glob(//home/someone/work/demo/**)",
                "Grep(//home/someone/work/demo/**)",
            ]
        );
        let denied = after(&arguments, "--disallowed-tools");
        assert!(denied.contains(&"Read(**/.env*)"));
        assert!(denied.contains(&"Grep(**/.env*)"));
        assert!(denied.contains(&"Read(**/.git/**)"));
        // Nothing that writes or runs is ever named.
        let all = arguments.join(" ");
        for tool in ["Bash", "Edit", "Write", "WebFetch", "WebSearch", "Task"] {
            assert!(!all.contains(tool), "{tool} must not be offered");
        }
    }

    #[test]
    fn a_folder_name_that_could_change_a_rule_gets_no_tools() {
        for name in [
            "/work/a*b",
            "/work/a(b)",
            "/work/a[b]",
            "/work/{a,b}",
            "/work/a\nb",
            "relative/path",
        ] {
            let arguments = arguments("sonnet", None, "/tmp/p.md", Some(Path::new(name)), false);
            assert_eq!(after(&arguments, "--tools"), [""], "{name}");
            assert!(!arguments.iter().any(|item| item == "--allowed-tools"));
        }
    }

    #[test]
    fn a_message_with_a_picture_is_sent_as_one_line_of_input() {
        use super::super::ChatAttachment;
        let mut message = ChatMessage::text("user", "What does it say?");
        message.images.push(ChatAttachment {
            name: "shot.png".into(),
            media_type: "image/png".into(),
            data_base64: "AAAA".into(),
        });
        let line = image_message(&[message]).expect("a line");
        assert!(!line.contains('\n'));
        let sent: Value = serde_json::from_str(&line).expect("json");
        assert_eq!(sent["message"]["content"][0]["type"], "image");
        assert_eq!(sent["message"]["content"][0]["source"]["data"], "AAAA");
        assert_eq!(sent["message"]["content"][1]["text"], "What does it say?");

        let arguments = arguments("haiku", None, "/tmp/p.md", None, true);
        assert_eq!(after(&arguments, "--input-format"), ["stream-json"]);
        assert!(image_message(&[ChatMessage::text("user", "hi")]).is_none());
    }

    #[test]
    fn a_new_block_of_text_starts_a_new_paragraph() {
        assert_eq!(
            read_line(
                r#"{"type":"stream_event","event":{"type":"content_block_start","content_block":{"type":"text"}}}"#
            ),
            Line::TextBlock
        );
        assert_eq!(
            read_line(
                r#"{"type":"stream_event","event":{"type":"content_block_start","content_block":{"type":"tool_use"}}}"#
            ),
            Line::Other
        );
    }

    #[test]
    fn the_child_gets_its_login_and_none_of_the_servers_configuration() {
        let all = [
            ("PATH", "/usr/bin"),
            ("HOME", "/home/x"),
            ("LC_ALL", "C"),
            ("XDG_CONFIG_HOME", "/home/x/.config"),
            ("DATABASE_URL", "postgres://secret"),
            ("KEPLER_DESKTOP_CREDENTIAL", "secret"),
            ("ANTHROPIC_API_KEY", "secret"),
        ]
        .map(|(name, value)| (name.to_string(), value.to_string()));
        let kept: Vec<String> = child_environment(all.into_iter())
            .into_iter()
            .map(|(name, _)| name)
            .collect();
        assert_eq!(kept, ["PATH", "HOME", "LC_ALL", "XDG_CONFIG_HOME"]);
    }

    #[test]
    fn a_folder_near_the_top_or_with_odd_characters_gets_no_tools() {
        for name in [
            "/",
            "/home",
            "/home/someone",
            "/work/a#b",
            "/work/a^b",
            "/work/a b ",
            "/a/b/../c",
            "/a/b/./c",
        ] {
            assert!(read_rules(Path::new(name)).is_none(), "{name}");
        }
        assert!(read_rules(Path::new("/home/someone/work/my project, v2")).is_some());
    }

    #[test]
    fn no_settings_file_is_read() {
        let arguments = arguments("sonnet", None, "/tmp/p.md", None, false);
        assert_eq!(after(&arguments, "--setting-sources"), [""]);
    }
}
