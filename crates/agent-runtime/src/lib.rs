//! Universal Agent Runtime (M3).
//!
//! Implements the Unified Execution Protocol:
//! `spawn`, `send_input`, `stream_output`, `interrupt`, `resume`, `observe`, `terminate`.

pub mod opencode_sessions;
pub mod places;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, Utc};
use kepler_agent_adapters::{
    adapter_for, AdapterError, AdapterInvocation, AgentStructuredEvent, InvocationRequest,
    ResumeRequest, OPENCODE_RUNTIME,
};
pub use kepler_terminal_engine::unit::no_compiler;
use kepler_terminal_engine::{
    unit, CapturedOutput, TerminalError, TerminalManager, TerminalMode, TerminalOutputChunk,
    TerminalSession, TerminalSpawnConfig,
};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use tokio::sync::{broadcast, RwLock};
use uuid::Uuid;

#[derive(Debug, Error)]
pub enum RuntimeError {
    #[error("adapter error: {0}")]
    Adapter(#[from] AdapterError),
    #[error("terminal error: {0}")]
    Terminal(#[from] TerminalError),
    #[error("agent session not found: {0}")]
    SessionNotFound(Uuid),
    #[error("invalid execution policy: {0}")]
    PolicyViolation(String),
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AgentSessionStatus {
    Running,
    Completed,
    Failed,
    Interrupted,
    TimedOut,
    Terminated,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExecutionPolicy {
    pub working_directory: Option<PathBuf>,
    pub inherit_env: bool,
    pub sanitize_secrets: bool,
    pub timeout_secs: Option<u64>,
    pub terminal_mode: TerminalMode,
    /// Close stdin after spawn. One-shot agents (swarm workers, reviews) must not wait for input.
    #[serde(default)]
    pub close_stdin: bool,
    /// The `bwrap` arguments that close the agent in, up to its program. Empty: it runs open.
    #[serde(default)]
    pub fence: Vec<String>,
}

impl Default for ExecutionPolicy {
    fn default() -> Self {
        Self {
            working_directory: None,
            inherit_env: true,
            sanitize_secrets: true,
            timeout_secs: Some(600),
            terminal_mode: TerminalMode::Pipe,
            close_stdin: false,
            fence: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SpawnAgentRequest {
    pub runtime: String,
    pub invocation: InvocationRequest,
    pub policy: ExecutionPolicy,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentRuntimeEvent {
    pub session_id: Uuid,
    pub runtime: String,
    pub chunk: Option<TerminalOutputChunk>,
    pub structured: Option<AgentStructuredEvent>,
    pub status: AgentSessionStatus,
    pub timestamp: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentSessionSnapshot {
    pub id: Uuid,
    pub runtime: String,
    pub program: String,
    pub args: Vec<String>,
    pub working_directory: Option<PathBuf>,
    pub status: AgentSessionStatus,
    pub pid: Option<u32>,
    pub native_session_id: Option<String>,
    pub exit_code: Option<i32>,
    pub created_at: DateTime<Utc>,
    pub ended_at: Option<DateTime<Utc>>,
}

struct ManagedAgentSession {
    id: Uuid,
    runtime: String,
    invocation: AdapterInvocation,
    terminal: TerminalSession,
    status: RwLock<AgentSessionStatus>,
    native_session_id: RwLock<Option<String>>,
    exit_code: RwLock<Option<i32>>,
    created_at: DateTime<Utc>,
    ended_at: RwLock<Option<DateTime<Utc>>>,
    event_tx: broadcast::Sender<AgentRuntimeEvent>,
}

#[derive(Clone, Default)]
pub struct AgentRuntimeManager {
    terminals: TerminalManager,
    sessions: Arc<RwLock<HashMap<Uuid, Arc<ManagedAgentSession>>>>,
    places: places::AgentPlaces,
}

impl AgentRuntimeManager {
    pub fn new() -> Self {
        Self::default()
    }

    /// A runtime whose agents share these places with everything else that runs agents here.
    pub fn with_places(places: places::AgentPlaces) -> Self {
        Self {
            places,
            ..Self::default()
        }
    }

    pub fn places(&self) -> &places::AgentPlaces {
        &self.places
    }

    pub async fn spawn(
        &self,
        req: SpawnAgentRequest,
    ) -> Result<AgentSessionSnapshot, RuntimeError> {
        let adapter = adapter_for(&req.runtime)?;
        let invocation = adapter.build_invocation(&req.invocation)?;
        self.spawn_invocation(invocation, req.policy).await
    }

    pub async fn resume(
        &self,
        runtime: &str,
        req: ResumeRequest,
        policy: ExecutionPolicy,
    ) -> Result<AgentSessionSnapshot, RuntimeError> {
        let adapter = adapter_for(runtime)?;
        let invocation = adapter.build_resume_invocation(&req)?;
        self.spawn_invocation(invocation, policy).await
    }

    async fn spawn_invocation(
        &self,
        invocation: AdapterInvocation,
        policy: ExecutionPolicy,
    ) -> Result<AgentSessionSnapshot, RuntimeError> {
        if let Some(dir) = &policy.working_directory {
            if !dir.exists() || !dir.is_dir() {
                return Err(RuntimeError::PolicyViolation(format!(
                    "working directory does not exist: {}",
                    dir.display()
                )));
            }
        }

        let working_dir = policy
            .working_directory
            .clone()
            .or_else(|| invocation.working_directory.as_ref().map(PathBuf::from));

        let mut agent_env = invocation.env.clone();
        if invocation.runtime == OPENCODE_RUNTIME {
            // Only the flags: a prompt that says "-s" comes after them.
            let after = |flag: &str| {
                let mut args = invocation.args.iter();
                args.find(|arg| *arg == flag)?;
                args.next().map(String::as_str)
            };
            opencode_sessions::keep_apart(
                &invocation.program,
                after("-m"),
                after("-s"),
                &mut agent_env,
            )
            .await
            .map_err(|error| {
                RuntimeError::PolicyViolation(format!(
                    "the session of the agent could not be kept apart from yours: {error}"
                ))
            })?;
        }
        let (mut effective_env, effective_inherit) =
            build_sanitized_env(&agent_env, policy.inherit_env, policy.sanitize_secrets);

        if !effective_inherit {
            effective_env.extend(unit::runtime_dir());
        }
        let (program, args) = if policy.fence.is_empty() {
            (invocation.program.clone(), invocation.args.clone())
        } else {
            let mut args = policy.fence.clone();
            // A login that renews itself lives only in the database of the user: that one agent sees it.
            if invocation.runtime == OPENCODE_RUNTIME && !agent_env.contains_key("OPENCODE_DB") {
                args.extend(opencode_sessions::theirs_open(&agent_env));
            }
            args.extend(["--".to_string(), invocation.program.clone()]);
            args.extend(invocation.args.clone());
            ("bwrap".to_string(), args)
        };
        let (program, args) = unit::in_unit(program, args);
        let terminal = self
            .terminals
            .spawn(TerminalSpawnConfig {
                program,
                args,
                working_directory: working_dir,
                env: effective_env,
                inherit_env: effective_inherit,
                mode: policy.terminal_mode,
                close_stdin: policy.close_stdin,
            })
            .await?;

        let (event_tx, _) = broadcast::channel(256);
        let session = Arc::new(ManagedAgentSession {
            id: terminal.id(),
            runtime: invocation.runtime.clone(),
            invocation,
            terminal: terminal.clone(),
            status: RwLock::new(AgentSessionStatus::Running),
            native_session_id: RwLock::new(None),
            exit_code: RwLock::new(None),
            created_at: Utc::now(),
            ended_at: RwLock::new(None),
            event_tx,
        });

        self.sessions
            .write()
            .await
            .insert(session.id, session.clone());

        spawn_session_monitor(session.clone(), policy.timeout_secs);

        Ok(snapshot_from(&session).await)
    }

    pub async fn send_input(&self, session_id: Uuid, data: &[u8]) -> Result<(), RuntimeError> {
        let session = self.get_session(session_id).await?;
        session.terminal.write_input(data).await?;
        Ok(())
    }

    pub async fn stream_output(
        &self,
        session_id: Uuid,
    ) -> Result<broadcast::Receiver<AgentRuntimeEvent>, RuntimeError> {
        let session = self.get_session(session_id).await?;
        Ok(session.event_tx.subscribe())
    }

    pub async fn read_history(&self, session_id: Uuid) -> Result<String, RuntimeError> {
        let session = self.get_session(session_id).await?;
        Ok(session.terminal.read_history())
    }

    /// The bounded full capture with its explicit metadata, waited for the pipe readers to drain.
    pub async fn read_output(&self, session_id: Uuid) -> Result<CapturedOutput, RuntimeError> {
        let session = self.get_session(session_id).await?;
        Ok(session
            .terminal
            .read_output_settled(Duration::from_secs(2))
            .await)
    }

    pub async fn interrupt(&self, session_id: Uuid) -> Result<(), RuntimeError> {
        let session = self.get_session(session_id).await?;
        session.terminal.interrupt().await?;
        *session.status.write().await = AgentSessionStatus::Interrupted;
        Ok(())
    }

    pub async fn terminate(&self, session_id: Uuid) -> Result<(), RuntimeError> {
        let session = self.get_session(session_id).await?;
        session.terminal.terminate().await?;
        *session.status.write().await = AgentSessionStatus::Terminated;
        let mut ended = session.ended_at.write().await;
        if ended.is_none() {
            *ended = Some(Utc::now());
        }
        Ok(())
    }

    pub async fn observe(&self, session_id: Uuid) -> Result<AgentSessionSnapshot, RuntimeError> {
        let session = self.get_session(session_id).await?;
        Ok(snapshot_from(&session).await)
    }

    pub async fn list_sessions(&self) -> Vec<AgentSessionSnapshot> {
        let sessions: Vec<Arc<ManagedAgentSession>> =
            self.sessions.read().await.values().cloned().collect();
        let mut out = Vec::with_capacity(sessions.len());
        for session in sessions {
            out.push(snapshot_from(&session).await);
        }
        out
    }

    pub async fn kill_switch_all(&self) -> Vec<Uuid> {
        let sessions: Vec<Arc<ManagedAgentSession>> =
            self.sessions.read().await.values().cloned().collect();
        let mut terminated = Vec::new();
        for session in sessions {
            let status = *session.status.read().await;
            if status == AgentSessionStatus::Running {
                let _ = session.terminal.terminate().await;
                *session.status.write().await = AgentSessionStatus::Terminated;
                let mut ended = session.ended_at.write().await;
                if ended.is_none() {
                    *ended = Some(Utc::now());
                }
                terminated.push(session.id);
            }
        }
        terminated
    }

    async fn get_session(
        &self,
        session_id: Uuid,
    ) -> Result<Arc<ManagedAgentSession>, RuntimeError> {
        self.sessions
            .read()
            .await
            .get(&session_id)
            .cloned()
            .ok_or(RuntimeError::SessionNotFound(session_id))
    }
}

async fn snapshot_from(session: &ManagedAgentSession) -> AgentSessionSnapshot {
    let term_snap = session.terminal.snapshot().await;
    let status = *session.status.read().await;
    let native_session_id = session.native_session_id.read().await.clone();
    let exit_code = (*session.exit_code.read().await).or(term_snap.exit_code);
    let ended_at = (*session.ended_at.read().await).or(term_snap.ended_at);

    AgentSessionSnapshot {
        id: session.id,
        runtime: session.runtime.clone(),
        program: session.invocation.program.clone(),
        args: session.invocation.args.clone(),
        working_directory: term_snap.working_directory,
        status,
        pid: term_snap.pid,
        native_session_id,
        exit_code,
        created_at: session.created_at,
        ended_at,
    }
}

fn spawn_session_monitor(session: Arc<ManagedAgentSession>, timeout_secs: Option<u64>) {
    let mut rx = session.terminal.subscribe();
    let output_session = session.clone();
    tokio::spawn(async move {
        let adapter = adapter_for(&output_session.runtime).ok();
        let mut line_buf = String::new();
        while let Ok(chunk) = rx.recv().await {
            line_buf.push_str(&chunk.data);
            while let Some(pos) = line_buf.find('\n') {
                let line = line_buf[..pos].to_string();
                line_buf.drain(..=pos);
                let structured = adapter.as_ref().and_then(|a| a.parse_output_line(&line));
                if let Some(AgentStructuredEvent::SessionStarted { ref session_id }) = structured {
                    *output_session.native_session_id.write().await = Some(session_id.clone());
                }
                if structured.is_some() {
                    let status = *output_session.status.read().await;
                    let _ = output_session.event_tx.send(AgentRuntimeEvent {
                        session_id: output_session.id,
                        runtime: output_session.runtime.clone(),
                        chunk: None,
                        structured,
                        status,
                        timestamp: Utc::now(),
                    });
                }
            }

            let status = *output_session.status.read().await;
            let _ = output_session.event_tx.send(AgentRuntimeEvent {
                session_id: output_session.id,
                runtime: output_session.runtime.clone(),
                chunk: Some(chunk),
                structured: None,
                status,
                timestamp: Utc::now(),
            });
        }
    });

    let lifecycle_session = session;
    tokio::spawn(async move {
        let deadline =
            timeout_secs.map(|secs| tokio::time::Instant::now() + Duration::from_secs(secs));
        loop {
            if let Some(dl) = deadline {
                if tokio::time::Instant::now() >= dl {
                    let _ = lifecycle_session.terminal.terminate().await;
                    *lifecycle_session.status.write().await = AgentSessionStatus::TimedOut;
                    *lifecycle_session.ended_at.write().await = Some(Utc::now());
                    break;
                }
            }

            let snap = lifecycle_session.terminal.snapshot().await;
            match snap.state {
                kepler_terminal_engine::SessionState::Running => {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
                kepler_terminal_engine::SessionState::Exited => {
                    let mut status = lifecycle_session.status.write().await;
                    if *status == AgentSessionStatus::Running {
                        *status = if snap.exit_code == Some(0) {
                            AgentSessionStatus::Completed
                        } else {
                            AgentSessionStatus::Failed
                        };
                    }
                    *lifecycle_session.exit_code.write().await = snap.exit_code;
                    *lifecycle_session.ended_at.write().await =
                        snap.ended_at.or_else(|| Some(Utc::now()));
                    break;
                }
                kepler_terminal_engine::SessionState::Terminated => {
                    let mut status = lifecycle_session.status.write().await;
                    if *status == AgentSessionStatus::Running {
                        *status = AgentSessionStatus::Terminated;
                    }
                    *lifecycle_session.ended_at.write().await =
                        snap.ended_at.or_else(|| Some(Utc::now()));
                    break;
                }
            }
        }
    });
}

fn build_sanitized_env(
    explicit_env: &std::collections::BTreeMap<String, String>,
    inherit_env: bool,
    sanitize_secrets: bool,
) -> (std::collections::BTreeMap<String, String>, bool) {
    if !inherit_env {
        return (explicit_env.clone(), false);
    }
    if !sanitize_secrets {
        return (explicit_env.clone(), true);
    }

    let mut out = std::collections::BTreeMap::new();
    for (k, v) in std::env::vars() {
        if is_sensitive_env_key(&k) {
            continue;
        }
        out.insert(k, v);
    }
    for (k, v) in explicit_env {
        out.insert(k.clone(), v.clone());
    }
    (out, false)
}

fn is_sensitive_env_key(key: &str) -> bool {
    let upper = key.to_ascii_uppercase();
    upper == "DATABASE_URL"
        || upper == "POSTGRES_PASSWORD"
        || upper.starts_with("KEPLER_")
        || upper.ends_with("_SECRET")
        || upper.ends_with("_PASSWORD")
        || upper.ends_with("_PRIVATE_KEY")
}

#[cfg(test)]
mod tests {
    use super::*;
    use kepler_agent_adapters::{CLAUDE_CODE_RUNTIME, GENERIC_CLI_RUNTIME};
    use std::collections::BTreeMap;
    use tokio::time::sleep;

    #[tokio::test]
    async fn spawns_and_completes_generic_agent_session() {
        let runtime = AgentRuntimeManager::new();
        let snap = runtime
            .spawn(SpawnAgentRequest {
                runtime: GENERIC_CLI_RUNTIME.into(),
                invocation: InvocationRequest {
                    command: "sh".into(),
                    base_args: vec!["-c".into()],
                    env: BTreeMap::new(),
                    allowed_tools: vec![],
                    disallowed_tools: vec![],
                    model: None,
                    prompt: "echo kepler-runtime-ok".into(),
                    working_directory: None,
                },
                policy: ExecutionPolicy::default(),
            })
            .await
            .expect("spawn generic agent");

        for _ in 0..40 {
            let observed = runtime.observe(snap.id).await.expect("observe");
            if observed.status != AgentSessionStatus::Running {
                assert_eq!(observed.status, AgentSessionStatus::Completed);
                assert_eq!(observed.exit_code, Some(0));
                let history = runtime.read_history(snap.id).await.expect("history");
                assert!(history.contains("kepler-runtime-ok"));
                return;
            }
            sleep(Duration::from_millis(25)).await;
        }
        panic!("agent session did not complete in time");
    }

    #[tokio::test]
    async fn closed_stdin_lets_a_one_shot_agent_finish() {
        // `cat` reads stdin until EOF. With the pipe left open the session never ends, which is the
        // "worker was silent" failure a real CLI produced. The policy must close stdin.
        let runtime = AgentRuntimeManager::new();
        let snap = runtime
            .spawn(SpawnAgentRequest {
                runtime: GENERIC_CLI_RUNTIME.into(),
                invocation: InvocationRequest {
                    command: "sh".into(),
                    base_args: vec!["-c".into()],
                    env: BTreeMap::new(),
                    allowed_tools: vec![],
                    disallowed_tools: vec![],
                    model: None,
                    prompt: "cat; echo one-shot-done".into(),
                    working_directory: None,
                },
                policy: ExecutionPolicy {
                    close_stdin: true,
                    ..ExecutionPolicy::default()
                },
            })
            .await
            .expect("spawn one-shot agent");

        for _ in 0..80 {
            let observed = runtime.observe(snap.id).await.expect("observe");
            if observed.status != AgentSessionStatus::Running {
                assert_eq!(observed.status, AgentSessionStatus::Completed);
                assert_eq!(observed.exit_code, Some(0));
                let history = runtime.read_history(snap.id).await.expect("history");
                assert!(history.contains("one-shot-done"));
                return;
            }
            sleep(Duration::from_millis(25)).await;
        }
        panic!("a one-shot agent must not wait for stdin forever");
    }

    #[tokio::test]
    async fn enforces_working_directory_policy() {
        let runtime = AgentRuntimeManager::new();
        let err = runtime
            .spawn(SpawnAgentRequest {
                runtime: GENERIC_CLI_RUNTIME.into(),
                invocation: InvocationRequest {
                    command: "sh".into(),
                    base_args: vec!["-c".into()],
                    env: BTreeMap::new(),
                    allowed_tools: vec![],
                    disallowed_tools: vec![],
                    model: None,
                    prompt: "echo never".into(),
                    working_directory: None,
                },
                policy: ExecutionPolicy {
                    working_directory: Some(PathBuf::from("/nonexistent/kepler-path-xyz")),
                    ..ExecutionPolicy::default()
                },
            })
            .await
            .expect_err("must reject invalid working directory");

        assert!(matches!(err, RuntimeError::PolicyViolation(_)));
    }

    #[tokio::test]
    async fn full_lifecycle_input_stream_interrupt_and_kill_switch() {
        let runtime = AgentRuntimeManager::new();
        let snap = runtime
            .spawn(SpawnAgentRequest {
                runtime: GENERIC_CLI_RUNTIME.into(),
                invocation: InvocationRequest {
                    command: "sh".into(),
                    base_args: vec!["-c".into()],
                    env: BTreeMap::new(),
                    allowed_tools: vec![],
                    disallowed_tools: vec![],
                    model: None,
                    prompt: "read line; echo \"got:$line\"; sleep 10".into(),
                    working_directory: None,
                },
                policy: ExecutionPolicy::default(),
            })
            .await
            .expect("spawn interactive shell");

        let mut rx = runtime.stream_output(snap.id).await.expect("subscribe");
        runtime
            .send_input(snap.id, b"kepler-input\n")
            .await
            .expect("send input");

        let mut saw_output = false;
        for _ in 0..40 {
            while let Ok(ev) = rx.try_recv() {
                if let Some(chunk) = ev.chunk {
                    if chunk.data.contains("got:kepler-input") {
                        saw_output = true;
                    }
                }
            }
            if saw_output {
                break;
            }
            sleep(Duration::from_millis(25)).await;
        }
        assert!(saw_output, "must observe streamed input echo");

        let killed = runtime.kill_switch_all().await;
        assert!(killed.contains(&snap.id));
        let observed = runtime.observe(snap.id).await.expect("observe");
        assert_eq!(observed.status, AgentSessionStatus::Terminated);
    }

    #[tokio::test]
    async fn resume_is_enforced_by_adapter_capability() {
        let runtime = AgentRuntimeManager::new();
        let err = runtime
            .resume(
                GENERIC_CLI_RUNTIME,
                ResumeRequest {
                    command: "sh".into(),
                    base_args: vec![],
                    env: BTreeMap::new(),
                    model: None,
                    native_session_id: "sess-1".into(),
                    prompt: None,
                    working_directory: None,
                },
                ExecutionPolicy::default(),
            )
            .await
            .expect_err("generic cli must not support resume");
        assert!(matches!(
            err,
            RuntimeError::Adapter(AdapterError::ResumeUnsupported(_))
        ));

        let claude_resumed = runtime
            .resume(
                CLAUDE_CODE_RUNTIME,
                ResumeRequest {
                    command: "echo".into(),
                    base_args: vec![],
                    env: BTreeMap::new(),
                    model: None,
                    native_session_id: "sess-99".into(),
                    prompt: Some("continue".into()),
                    working_directory: None,
                },
                ExecutionPolicy::default(),
            )
            .await
            .expect("claude adapter supports resume");
        assert!(claude_resumed.args.contains(&"--resume".into()));
        assert!(claude_resumed.args.contains(&"sess-99".into()));
    }

    #[tokio::test]
    async fn sanitizes_sensitive_environment_variables() {
        std::env::set_var("KEPLER_INTERNAL_TEST_SECRET", "do-not-leak");
        let runtime = AgentRuntimeManager::new();
        let snap = runtime
            .spawn(SpawnAgentRequest {
                runtime: GENERIC_CLI_RUNTIME.into(),
                invocation: InvocationRequest {
                    command: "sh".into(),
                    base_args: vec!["-c".into()],
                    env: BTreeMap::new(),
                    allowed_tools: vec![],
                    disallowed_tools: vec![],
                    model: None,
                    prompt: "echo \"secret=${KEPLER_INTERNAL_TEST_SECRET:-clean}\"".into(),
                    working_directory: None,
                },
                policy: ExecutionPolicy::default(),
            })
            .await
            .expect("spawn sanitized");

        for _ in 0..40 {
            let obs = runtime.observe(snap.id).await.expect("observe");
            if obs.status != AgentSessionStatus::Running {
                let hist = runtime.read_history(snap.id).await.expect("history");
                assert!(hist.contains("secret=clean"), "history was: {hist}");
                return;
            }
            sleep(Duration::from_millis(25)).await;
        }
        panic!("did not finish");
    }
}
