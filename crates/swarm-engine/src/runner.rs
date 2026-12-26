use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use kepler_agent_adapters::{InvocationRequest, OPENCODE_RUNTIME};
use kepler_agent_runtime::{
    AgentRuntimeManager, AgentSessionSnapshot, AgentSessionStatus, ExecutionPolicy, RuntimeError,
    SpawnAgentRequest,
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::signs::{is_silent, Signs};

/// How to start one agent: which adapter, which binary, which fixed arguments.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentLaunch {
    pub runtime: String,
    pub command: String,
    #[serde(default)]
    pub base_args: Vec<String>,
    #[serde(default)]
    pub model: Option<String>,
    /// Models to try, in order, when the current one stays silent.
    #[serde(default)]
    pub fallbacks: Vec<String>,
    #[serde(default)]
    pub timeout_secs: Option<u64>,
    /// Extra environment for the process: the engine sets the swarm board here, a launch profile
    /// sets a base URL.
    #[serde(default)]
    pub env: BTreeMap<String, String>,
}

/// Why the runtime stopped waiting for a worker.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum StopReason {
    /// The worker ended by itself.
    Finished,
    /// It wrote nothing for longer than the silence budget, or never completed what it was writing, and
    /// was terminated.
    Silence,
    /// It hit the total time cap and was terminated.
    Deadline,
}

#[derive(Debug, Clone, Serialize)]
pub struct Execution {
    pub session_id: Uuid,
    pub status: AgentSessionStatus,
    pub exit_code: Option<i32>,
    pub output: String,
    pub total_bytes: u64,
    pub truncated: bool,
    pub stop: StopReason,
}

impl Execution {
    pub fn succeeded(&self) -> bool {
        self.status == AgentSessionStatus::Completed && self.exit_code == Some(0)
    }
}

pub(crate) async fn spawn_agent(
    manager: &AgentRuntimeManager,
    launch: &AgentLaunch,
    prompt: &str,
    directory: &Path,
    worker: bool,
) -> Result<(AgentSessionSnapshot, Option<Signs>), RuntimeError> {
    let mut env = launch.env.clone();
    let mut signs = None;
    let mut fence = Vec::new();
    if launch.runtime == OPENCODE_RUNTIME {
        crate::owner::keep_out(&mut env).map_err(|error| {
            RuntimeError::PolicyViolation(format!(
                "the owner's rules could not be kept out of the worker: {error}"
            ))
        })?;
        // Without them the worker is still watched, by what it prints.
        signs = Signs::listen(&mut env).unwrap_or_default();
        if worker && crate::fence::wanted().map_err(RuntimeError::PolicyViolation)? {
            fence = crate::fence::around(
                directory,
                &env,
                signs.as_ref().map(Signs::folder),
                launch.model.as_deref(),
            );
        }
    }
    let snapshot = manager
        .spawn(SpawnAgentRequest {
            runtime: launch.runtime.clone(),
            invocation: InvocationRequest {
                command: launch.command.clone(),
                base_args: launch.base_args.clone(),
                env,
                allowed_tools: vec![],
                disallowed_tools: vec![],
                model: launch.model.clone(),
                prompt: prompt.to_string(),
                working_directory: None,
            },
            policy: ExecutionPolicy {
                working_directory: Some(directory.to_path_buf()),
                timeout_secs: launch.timeout_secs,
                close_stdin: true,
                fence,
                ..ExecutionPolicy::default()
            },
        })
        .await?;
    Ok((snapshot, signs))
}

/// How long an agent may print nothing while a command it started is open: a compiler can be quiet for
/// minutes, a command that waits for input would be quiet for ever.
const OPEN_COMMAND_LIMIT: Duration = Duration::from_secs(900);

/// Every process as `(pid, parent, name)`. Empty when `ps` cannot be run.
async fn processes() -> Vec<(u32, u32, String)> {
    let listed = tokio::process::Command::new("ps")
        .args(["-A", "-o", "pid=,ppid=,comm="])
        .output()
        .await;
    let Ok(listed) = listed else {
        return Vec::new();
    };
    String::from_utf8_lossy(&listed.stdout)
        .lines()
        .filter_map(|line| {
            let (pid, rest) = line.trim().split_once(char::is_whitespace)?;
            let (parent, name) = rest.trim().split_once(char::is_whitespace)?;
            let name = name.trim().rsplit('/').next().unwrap_or_default();
            Some((
                pid.parse().ok()?,
                parent.parse().ok()?,
                name.trim_start_matches('-').to_string(),
            ))
        })
        .collect()
}

/// The processes under `root`, without it.
fn descendants(all: &[(u32, u32, String)], root: u32) -> Vec<(u32, u32, String)> {
    let mut found: Vec<(u32, u32, String)> = Vec::new();
    let mut parents = vec![root];
    while let Some(parent) = parents.pop() {
        for process in all.iter().filter(|process| process.1 == parent) {
            if process.0 != root && !found.iter().any(|seen| seen.0 == process.0) {
                parents.push(process.0);
                found.push(process.clone());
            }
        }
    }
    found
}

/// Whether the agent `root` has a command open: a shell under it, or what a terminal helper such as
/// `opencode-pty` runs. Its tool servers are neither, and stay open for its whole life.
fn has_open_command(all: &[(u32, u32, String)], root: u32) -> bool {
    let under = descendants(all, root);
    under.iter().any(|(_, parent, name)| {
        matches!(name.as_str(), "sh" | "bash" | "dash" | "zsh" | "fish")
            || under
                .iter()
                .any(|(pid, _, helper)| pid == parent && helper.ends_with("-pty"))
    })
}

/// Ends a session with everything under it. A command can live in a process group of its own, and
/// would go on alone after its agent.
async fn end(
    manager: &AgentRuntimeManager,
    id: Uuid,
    pid: Option<u32>,
) -> Result<(), RuntimeError> {
    let under = match pid {
        Some(pid) => descendants(&processes().await, pid),
        None => Vec::new(),
    };
    manager.terminate(id).await?;
    if !under.is_empty() {
        let pids = under.iter().map(|(pid, _, _)| pid.to_string());
        let _ = tokio::process::Command::new("kill")
            .arg("-KILL")
            .args(pids)
            .stderr(std::process::Stdio::null())
            .status()
            .await;
    }
    Ok(())
}

/// Polls a session until it leaves `Running`. It is terminated after `limit`, or after `silence`
/// without a single output chunk. Silence is measured from the last chunk, not from the start, so
/// a worker that keeps talking is never killed for being slow. A worker with a command open is not
/// silent: it waits for that command, up to `OPEN_COMMAND_LIMIT`. One with a request to its model open
/// has longer too, see [`crate::signs`].
pub(crate) async fn wait_for(
    manager: &AgentRuntimeManager,
    session_id: Uuid,
    limit: Duration,
    silence: Option<Duration>,
    signs: Option<&Signs>,
) -> Result<Execution, RuntimeError> {
    let started = tokio::time::Instant::now();
    let mut last_output = tokio::time::Instant::now();
    let mut events = manager.stream_output(session_id).await?;
    let mut next_look = started;
    loop {
        while let Ok(event) = events.try_recv() {
            if event.chunk.is_some() {
                last_output = tokio::time::Instant::now();
            }
        }
        let snapshot = manager.observe(session_id).await?;
        if snapshot.status != AgentSessionStatus::Running {
            let captured = manager.read_output(session_id).await?;
            return Ok(Execution {
                session_id,
                status: snapshot.status,
                exit_code: snapshot.exit_code,
                output: captured.content,
                total_bytes: captured.total_bytes,
                truncated: captured.truncated,
                stop: StopReason::Finished,
            });
        }
        let silent = silence.is_some_and(|budget| {
            let printed = last_output.elapsed();
            // The file is looked at only when nothing was printed for that long.
            printed >= budget && is_silent(printed, signs.and_then(Signs::request), budget)
        }) && tokio::time::Instant::now() >= next_look
            && match snapshot.pid {
                Some(pid) if last_output.elapsed() < OPEN_COMMAND_LIMIT => {
                    next_look = tokio::time::Instant::now() + Duration::from_secs(1);
                    !has_open_command(&processes().await, pid)
                }
                _ => true,
            };
        let stop = if started.elapsed() >= limit {
            Some(StopReason::Deadline)
        } else if silent {
            Some(StopReason::Silence)
        } else {
            None
        };
        if let Some(stop) = stop {
            end(manager, session_id, snapshot.pid).await?;
            let captured = manager.read_output(session_id).await?;
            return Ok(Execution {
                session_id,
                status: AgentSessionStatus::TimedOut,
                exit_code: snapshot.exit_code,
                output: captured.content,
                total_bytes: captured.total_bytes,
                truncated: captured.truncated,
                stop,
            });
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shell_or_a_terminal_child_is_an_open_command_and_a_tool_server_is_not() {
        let process = |pid, parent, name: &str| (pid, parent, name.to_string());
        let mut all = vec![
            process(10, 1, "opencode"),
            process(11, 10, "opencode"),
            process(12, 11, "node"),
            process(13, 11, "opencode-pty"),
            // A command of somebody else.
            process(20, 1, "opencode-pty"),
            process(21, 20, "bash"),
        ];
        assert!(!has_open_command(&all, 10));
        all.push(process(14, 13, "cargo"));
        assert!(has_open_command(&all, 10));
        all.pop();
        all.push(process(15, 11, "bash"));
        assert!(has_open_command(&all, 10));
        assert_eq!(descendants(&all, 10).len(), 4);
    }

    #[test]
    fn preview_keeps_the_beginning_and_end_of_long_text() {
        let text = format!("START{}END", "x".repeat(100));
        let preview = crate::output::bounded_preview(&text, 30);
        assert!(preview.starts_with("START"));
        assert!(preview.ends_with("END"));
        assert!(preview.contains("chars omitted"));
    }
}
