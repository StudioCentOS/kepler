//! Kepler Agent Adapters (M3).
//!
//! Three-tier adapter system:
//! - Protocol adapters: structured JSON/event stream parsing
//! - Native adapters: CLI-specific argument and resume support
//! - Generic CLI adapter: universal argv/PTY fallback for any executable

use std::collections::BTreeMap;

use kepler_agent_discovery::{AdapterTier, AgentCapabilities, CapabilitySupport};
use serde::{Deserialize, Serialize};
use thiserror::Error;

pub const CLAUDE_CODE_RUNTIME: &str = "claude_code";
pub const CODEX_RUNTIME: &str = "codex";
pub const GEMINI_CLI_RUNTIME: &str = "gemini_cli";
pub const OPENCODE_RUNTIME: &str = "opencode";
pub const QWEN_CODE_RUNTIME: &str = "qwen_code";
pub const CURSOR_RUNTIME: &str = "cursor";
pub const AIDER_RUNTIME: &str = "aider";
pub const ANTIGRAVITY_RUNTIME: &str = "antigravity";
pub const GENERIC_CLI_RUNTIME: &str = "generic_cli";

pub const SUPPORTED_RUNTIMES: &[&str] = &[
    CLAUDE_CODE_RUNTIME,
    CODEX_RUNTIME,
    GEMINI_CLI_RUNTIME,
    OPENCODE_RUNTIME,
    QWEN_CODE_RUNTIME,
    CURSOR_RUNTIME,
    AIDER_RUNTIME,
    ANTIGRAVITY_RUNTIME,
    GENERIC_CLI_RUNTIME,
];

#[derive(Debug, Error)]
pub enum AdapterError {
    #[error("unsupported agent runtime: {0}")]
    UnsupportedRuntime(String),
    #[error("agent command cannot be empty")]
    EmptyCommand,
    #[error("agent command contains an invalid NUL character")]
    InvalidCommand,
    #[error("agent argument contains an invalid NUL character")]
    InvalidArgument,
    #[error("agent prompt cannot be empty")]
    EmptyPrompt,
    #[error("resume is not supported by runtime {0}")]
    ResumeUnsupported(String),
    #[error("native session id cannot be empty for resume")]
    EmptySessionId,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InvocationRequest {
    pub command: String,
    pub base_args: Vec<String>,
    pub env: BTreeMap<String, String>,
    pub allowed_tools: Vec<String>,
    pub disallowed_tools: Vec<String>,
    pub model: Option<String>,
    pub prompt: String,
    pub working_directory: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResumeRequest {
    pub command: String,
    pub base_args: Vec<String>,
    pub env: BTreeMap<String, String>,
    pub model: Option<String>,
    pub native_session_id: String,
    pub prompt: Option<String>,
    pub working_directory: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AdapterInvocation {
    pub runtime: String,
    pub tier: AdapterTier,
    pub program: String,
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
    pub working_directory: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AgentStructuredEvent {
    SessionStarted {
        session_id: String,
    },
    Message {
        role: String,
        content: String,
    },
    ToolUse {
        tool: String,
    },
    Result {
        success: bool,
        summary: Option<String>,
    },
}

pub trait AgentAdapter: Send + Sync {
    fn runtime_id(&self) -> &'static str;
    fn tier(&self) -> AdapterTier;
    fn capabilities(&self) -> AgentCapabilities;

    fn validate_common(&self, command: &str, base_args: &[String]) -> Result<(), AdapterError> {
        if command.trim().is_empty() {
            return Err(AdapterError::EmptyCommand);
        }
        if command.contains('\0') {
            return Err(AdapterError::InvalidCommand);
        }
        if base_args.iter().any(|arg| arg.contains('\0')) {
            return Err(AdapterError::InvalidArgument);
        }
        Ok(())
    }

    fn build_invocation(&self, req: &InvocationRequest) -> Result<AdapterInvocation, AdapterError>;

    fn build_resume_invocation(
        &self,
        _req: &ResumeRequest,
    ) -> Result<AdapterInvocation, AdapterError> {
        Err(AdapterError::ResumeUnsupported(self.runtime_id().into()))
    }

    fn parse_output_line(&self, _line: &str) -> Option<AgentStructuredEvent> {
        None
    }
}

pub fn adapter_for(runtime: &str) -> Result<Box<dyn AgentAdapter>, AdapterError> {
    match runtime {
        CLAUDE_CODE_RUNTIME => Ok(Box::new(ClaudeCodeAdapter)),
        CODEX_RUNTIME => Ok(Box::new(CodexAdapter)),
        GEMINI_CLI_RUNTIME => Ok(Box::new(GeminiCliAdapter)),
        OPENCODE_RUNTIME => Ok(Box::new(OpenCodeAdapter)),
        QWEN_CODE_RUNTIME => Ok(Box::new(QwenCodeAdapter)),
        CURSOR_RUNTIME => Ok(Box::new(CursorAdapter)),
        AIDER_RUNTIME => Ok(Box::new(AiderAdapter)),
        ANTIGRAVITY_RUNTIME => Ok(Box::new(AntigravityAdapter)),
        GENERIC_CLI_RUNTIME => Ok(Box::new(GenericCliAdapter)),
        other => Err(AdapterError::UnsupportedRuntime(other.to_string())),
    }
}

pub struct ClaudeCodeAdapter;

impl AgentAdapter for ClaudeCodeAdapter {
    fn runtime_id(&self) -> &'static str {
        CLAUDE_CODE_RUNTIME
    }

    fn tier(&self) -> AdapterTier {
        AdapterTier::Protocol
    }

    fn capabilities(&self) -> AgentCapabilities {
        AgentCapabilities {
            non_interactive: CapabilitySupport::Supported,
            pty: CapabilitySupport::Supported,
            json_stream: CapabilitySupport::Supported,
            resume: CapabilitySupport::Supported,
            tool_policy: CapabilitySupport::Supported,
            verified: true,
        }
    }

    fn build_invocation(&self, req: &InvocationRequest) -> Result<AdapterInvocation, AdapterError> {
        self.validate_common(&req.command, &req.base_args)?;
        if req.prompt.trim().is_empty() {
            return Err(AdapterError::EmptyPrompt);
        }

        let mut args = req.base_args.clone();
        args.extend([
            "-p".into(),
            req.prompt.clone(),
            // A headless run cannot answer a permission prompt: in `default` mode every edit is
            // refused. `acceptEdits` lets the worker write inside its working directory only.
            "--permission-mode".into(),
            "acceptEdits".into(),
            // Plain `-p` prints nothing until the run ends, so a slow worker looked silent and was
            // killed; the JSON stream emits events as they happen (parsed by `parse_output_line`).
            "--output-format".into(),
            "stream-json".into(),
            "--verbose".into(),
        ]);

        if !req.allowed_tools.is_empty() {
            args.push("--allowedTools".into());
            args.push(req.allowed_tools.join(","));
        }
        if !req.disallowed_tools.is_empty() {
            args.push("--disallowedTools".into());
            args.push(req.disallowed_tools.join(","));
        }
        if let Some(model) = &req.model {
            args.push("--model".into());
            args.push(model.clone());
        }

        Ok(AdapterInvocation {
            runtime: self.runtime_id().into(),
            tier: self.tier(),
            program: req.command.clone(),
            args,
            env: req.env.clone(),
            working_directory: req.working_directory.clone(),
        })
    }

    fn build_resume_invocation(
        &self,
        req: &ResumeRequest,
    ) -> Result<AdapterInvocation, AdapterError> {
        self.validate_common(&req.command, &req.base_args)?;
        if req.native_session_id.trim().is_empty() {
            return Err(AdapterError::EmptySessionId);
        }
        let mut args = req.base_args.clone();
        args.push("--resume".into());
        args.push(req.native_session_id.clone());
        if let Some(prompt) = &req.prompt {
            if !prompt.trim().is_empty() {
                args.push("-p".into());
                args.push(prompt.clone());
            }
        }
        if let Some(model) = &req.model {
            args.push("--model".into());
            args.push(model.clone());
        }
        Ok(AdapterInvocation {
            runtime: self.runtime_id().into(),
            tier: self.tier(),
            program: req.command.clone(),
            args,
            env: req.env.clone(),
            working_directory: req.working_directory.clone(),
        })
    }

    fn parse_output_line(&self, line: &str) -> Option<AgentStructuredEvent> {
        let value: serde_json::Value = serde_json::from_str(line.trim()).ok()?;
        let kind = value.get("type")?.as_str()?;
        match kind {
            "system" => value.get("session_id").and_then(|v| v.as_str()).map(|id| {
                AgentStructuredEvent::SessionStarted {
                    session_id: id.to_string(),
                }
            }),
            "assistant" => {
                let text = value
                    .pointer("/message/content/0/text")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default()
                    .to_string();
                Some(AgentStructuredEvent::Message {
                    role: "assistant".into(),
                    content: text,
                })
            }
            "result" => {
                let is_error = value
                    .get("is_error")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                let summary = value
                    .get("result")
                    .and_then(|v| v.as_str())
                    .map(ToString::to_string);
                Some(AgentStructuredEvent::Result {
                    success: !is_error,
                    summary,
                })
            }
            _ => None,
        }
    }
}

pub struct CodexAdapter;

impl AgentAdapter for CodexAdapter {
    fn runtime_id(&self) -> &'static str {
        CODEX_RUNTIME
    }

    fn tier(&self) -> AdapterTier {
        AdapterTier::Protocol
    }

    fn capabilities(&self) -> AgentCapabilities {
        AgentCapabilities {
            non_interactive: CapabilitySupport::Supported,
            pty: CapabilitySupport::Supported,
            json_stream: CapabilitySupport::Supported,
            resume: CapabilitySupport::Supported,
            tool_policy: CapabilitySupport::Supported,
            verified: true,
        }
    }

    fn build_invocation(&self, req: &InvocationRequest) -> Result<AdapterInvocation, AdapterError> {
        self.validate_common(&req.command, &req.base_args)?;
        if req.prompt.trim().is_empty() {
            return Err(AdapterError::EmptyPrompt);
        }

        let mut args = req.base_args.clone();
        args.extend(["exec".into(), "--sandbox".into(), "workspace-write".into()]);
        if let Some(model) = &req.model {
            args.push("-m".into());
            args.push(model.clone());
        }
        args.push(req.prompt.clone());

        Ok(AdapterInvocation {
            runtime: self.runtime_id().into(),
            tier: self.tier(),
            program: req.command.clone(),
            args,
            env: req.env.clone(),
            working_directory: req.working_directory.clone(),
        })
    }

    fn build_resume_invocation(
        &self,
        req: &ResumeRequest,
    ) -> Result<AdapterInvocation, AdapterError> {
        self.validate_common(&req.command, &req.base_args)?;
        if req.native_session_id.trim().is_empty() {
            return Err(AdapterError::EmptySessionId);
        }
        let mut args = req.base_args.clone();
        args.extend([
            "exec".into(),
            "resume".into(),
            req.native_session_id.clone(),
        ]);
        if let Some(prompt) = &req.prompt {
            if !prompt.trim().is_empty() {
                args.push(prompt.clone());
            }
        }
        Ok(AdapterInvocation {
            runtime: self.runtime_id().into(),
            tier: self.tier(),
            program: req.command.clone(),
            args,
            env: req.env.clone(),
            working_directory: req.working_directory.clone(),
        })
    }

    fn parse_output_line(&self, line: &str) -> Option<AgentStructuredEvent> {
        let value: serde_json::Value = serde_json::from_str(line.trim()).ok()?;
        let kind = value.get("type")?.as_str()?;
        match kind {
            "thread.started" => value.get("thread_id").and_then(|v| v.as_str()).map(|id| {
                AgentStructuredEvent::SessionStarted {
                    session_id: id.to_string(),
                }
            }),
            "turn.completed" => Some(AgentStructuredEvent::Result {
                success: true,
                summary: None,
            }),
            _ => None,
        }
    }
}

pub struct GeminiCliAdapter;

impl AgentAdapter for GeminiCliAdapter {
    fn runtime_id(&self) -> &'static str {
        GEMINI_CLI_RUNTIME
    }

    fn tier(&self) -> AdapterTier {
        AdapterTier::Native
    }

    fn capabilities(&self) -> AgentCapabilities {
        AgentCapabilities {
            non_interactive: CapabilitySupport::Supported,
            pty: CapabilitySupport::Supported,
            json_stream: CapabilitySupport::Supported,
            resume: CapabilitySupport::Supported,
            tool_policy: CapabilitySupport::Unsupported,
            verified: true,
        }
    }

    fn build_invocation(&self, req: &InvocationRequest) -> Result<AdapterInvocation, AdapterError> {
        self.validate_common(&req.command, &req.base_args)?;
        if req.prompt.trim().is_empty() {
            return Err(AdapterError::EmptyPrompt);
        }
        let mut args = req.base_args.clone();
        args.push("-p".into());
        args.push(req.prompt.clone());
        if let Some(model) = &req.model {
            args.push("-m".into());
            args.push(model.clone());
        }
        Ok(AdapterInvocation {
            runtime: self.runtime_id().into(),
            tier: self.tier(),
            program: req.command.clone(),
            args,
            env: req.env.clone(),
            working_directory: req.working_directory.clone(),
        })
    }

    fn build_resume_invocation(
        &self,
        req: &ResumeRequest,
    ) -> Result<AdapterInvocation, AdapterError> {
        self.validate_common(&req.command, &req.base_args)?;
        if req.native_session_id.trim().is_empty() {
            return Err(AdapterError::EmptySessionId);
        }
        let mut args = req.base_args.clone();
        args.push("--resume".into());
        args.push(req.native_session_id.clone());
        if let Some(prompt) = &req.prompt {
            if !prompt.trim().is_empty() {
                args.push("-p".into());
                args.push(prompt.clone());
            }
        }
        Ok(AdapterInvocation {
            runtime: self.runtime_id().into(),
            tier: self.tier(),
            program: req.command.clone(),
            args,
            env: req.env.clone(),
            working_directory: req.working_directory.clone(),
        })
    }
}

pub struct OpenCodeAdapter;

impl AgentAdapter for OpenCodeAdapter {
    fn runtime_id(&self) -> &'static str {
        OPENCODE_RUNTIME
    }

    fn tier(&self) -> AdapterTier {
        AdapterTier::Native
    }

    fn capabilities(&self) -> AgentCapabilities {
        AgentCapabilities {
            non_interactive: CapabilitySupport::Supported,
            pty: CapabilitySupport::Supported,
            json_stream: CapabilitySupport::Unsupported,
            resume: CapabilitySupport::Supported,
            tool_policy: CapabilitySupport::Unsupported,
            verified: true,
        }
    }

    fn build_invocation(&self, req: &InvocationRequest) -> Result<AdapterInvocation, AdapterError> {
        self.validate_common(&req.command, &req.base_args)?;
        if req.prompt.trim().is_empty() {
            return Err(AdapterError::EmptyPrompt);
        }
        let mut args = req.base_args.clone();
        // Without its own server the commands of the agent run in the user's background service:
        // outside the unit and its memory limit, and still running after the agent was ended.
        args.extend(["run".into(), "--standalone".into()]);
        if let Some(model) = &req.model {
            args.push("-m".into());
            args.push(model.clone());
        }
        args.push(req.prompt.clone());
        Ok(AdapterInvocation {
            runtime: self.runtime_id().into(),
            tier: self.tier(),
            program: req.command.clone(),
            args,
            env: req.env.clone(),
            working_directory: req.working_directory.clone(),
        })
    }

    fn build_resume_invocation(
        &self,
        req: &ResumeRequest,
    ) -> Result<AdapterInvocation, AdapterError> {
        self.validate_common(&req.command, &req.base_args)?;
        if req.native_session_id.trim().is_empty() {
            return Err(AdapterError::EmptySessionId);
        }
        let mut args = req.base_args.clone();
        args.extend([
            "run".into(),
            "--standalone".into(),
            "-s".into(),
            req.native_session_id.clone(),
        ]);
        if let Some(prompt) = &req.prompt {
            if !prompt.trim().is_empty() {
                args.push(prompt.clone());
            }
        }
        Ok(AdapterInvocation {
            runtime: self.runtime_id().into(),
            tier: self.tier(),
            program: req.command.clone(),
            args,
            env: req.env.clone(),
            working_directory: req.working_directory.clone(),
        })
    }
}

pub struct QwenCodeAdapter;

impl AgentAdapter for QwenCodeAdapter {
    fn runtime_id(&self) -> &'static str {
        QWEN_CODE_RUNTIME
    }
    fn tier(&self) -> AdapterTier {
        AdapterTier::Native
    }
    fn capabilities(&self) -> AgentCapabilities {
        AgentCapabilities {
            non_interactive: CapabilitySupport::Supported,
            pty: CapabilitySupport::Supported,
            json_stream: CapabilitySupport::Unsupported,
            resume: CapabilitySupport::Unsupported,
            tool_policy: CapabilitySupport::Unsupported,
            verified: true,
        }
    }
    fn build_invocation(&self, req: &InvocationRequest) -> Result<AdapterInvocation, AdapterError> {
        self.validate_common(&req.command, &req.base_args)?;
        if req.prompt.trim().is_empty() {
            return Err(AdapterError::EmptyPrompt);
        }
        let mut args = req.base_args.clone();
        args.push("-p".into());
        args.push(req.prompt.clone());
        if let Some(model) = &req.model {
            args.push("-m".into());
            args.push(model.clone());
        }
        Ok(AdapterInvocation {
            runtime: self.runtime_id().into(),
            tier: self.tier(),
            program: req.command.clone(),
            args,
            env: req.env.clone(),
            working_directory: req.working_directory.clone(),
        })
    }
}

pub struct CursorAdapter;

impl AgentAdapter for CursorAdapter {
    fn runtime_id(&self) -> &'static str {
        CURSOR_RUNTIME
    }
    fn tier(&self) -> AdapterTier {
        AdapterTier::Native
    }
    fn capabilities(&self) -> AgentCapabilities {
        AgentCapabilities {
            non_interactive: CapabilitySupport::Unsupported,
            pty: CapabilitySupport::Supported,
            json_stream: CapabilitySupport::Unsupported,
            resume: CapabilitySupport::Unsupported,
            tool_policy: CapabilitySupport::Unsupported,
            verified: true,
        }
    }
    fn build_invocation(&self, req: &InvocationRequest) -> Result<AdapterInvocation, AdapterError> {
        self.validate_common(&req.command, &req.base_args)?;
        if req.prompt.trim().is_empty() {
            return Err(AdapterError::EmptyPrompt);
        }
        let mut args = req.base_args.clone();
        args.push(req.prompt.clone());
        Ok(AdapterInvocation {
            runtime: self.runtime_id().into(),
            tier: self.tier(),
            program: req.command.clone(),
            args,
            env: req.env.clone(),
            working_directory: req.working_directory.clone(),
        })
    }
}

pub struct AiderAdapter;

impl AgentAdapter for AiderAdapter {
    fn runtime_id(&self) -> &'static str {
        AIDER_RUNTIME
    }
    fn tier(&self) -> AdapterTier {
        AdapterTier::Native
    }
    fn capabilities(&self) -> AgentCapabilities {
        AgentCapabilities {
            non_interactive: CapabilitySupport::Supported,
            pty: CapabilitySupport::Supported,
            json_stream: CapabilitySupport::Unsupported,
            resume: CapabilitySupport::Unsupported,
            tool_policy: CapabilitySupport::Unsupported,
            verified: true,
        }
    }
    fn build_invocation(&self, req: &InvocationRequest) -> Result<AdapterInvocation, AdapterError> {
        self.validate_common(&req.command, &req.base_args)?;
        if req.prompt.trim().is_empty() {
            return Err(AdapterError::EmptyPrompt);
        }
        let mut args = req.base_args.clone();
        args.extend([
            "--message".into(),
            req.prompt.clone(),
            "--yes-always".into(),
        ]);
        if let Some(model) = &req.model {
            args.push("--model".into());
            args.push(model.clone());
        }
        Ok(AdapterInvocation {
            runtime: self.runtime_id().into(),
            tier: self.tier(),
            program: req.command.clone(),
            args,
            env: req.env.clone(),
            working_directory: req.working_directory.clone(),
        })
    }
}

pub struct AntigravityAdapter;

impl AgentAdapter for AntigravityAdapter {
    fn runtime_id(&self) -> &'static str {
        ANTIGRAVITY_RUNTIME
    }
    fn tier(&self) -> AdapterTier {
        AdapterTier::Native
    }
    fn capabilities(&self) -> AgentCapabilities {
        AgentCapabilities {
            non_interactive: CapabilitySupport::Supported,
            pty: CapabilitySupport::Supported,
            json_stream: CapabilitySupport::Unsupported,
            resume: CapabilitySupport::Supported,
            tool_policy: CapabilitySupport::Unsupported,
            verified: true,
        }
    }
    fn build_invocation(&self, req: &InvocationRequest) -> Result<AdapterInvocation, AdapterError> {
        self.validate_common(&req.command, &req.base_args)?;
        if req.prompt.trim().is_empty() {
            return Err(AdapterError::EmptyPrompt);
        }
        let mut args = req.base_args.clone();
        args.push("-p".into());
        args.push(req.prompt.clone());
        Ok(AdapterInvocation {
            runtime: self.runtime_id().into(),
            tier: self.tier(),
            program: req.command.clone(),
            args,
            env: req.env.clone(),
            working_directory: req.working_directory.clone(),
        })
    }
    fn build_resume_invocation(
        &self,
        req: &ResumeRequest,
    ) -> Result<AdapterInvocation, AdapterError> {
        self.validate_common(&req.command, &req.base_args)?;
        if req.native_session_id.trim().is_empty() {
            return Err(AdapterError::EmptySessionId);
        }
        let mut args = req.base_args.clone();
        args.extend(["--resume".into(), req.native_session_id.clone()]);
        if let Some(prompt) = &req.prompt {
            if !prompt.trim().is_empty() {
                args.push("-p".into());
                args.push(prompt.clone());
            }
        }
        Ok(AdapterInvocation {
            runtime: self.runtime_id().into(),
            tier: self.tier(),
            program: req.command.clone(),
            args,
            env: req.env.clone(),
            working_directory: req.working_directory.clone(),
        })
    }
}

pub struct GenericCliAdapter;

impl AgentAdapter for GenericCliAdapter {
    fn runtime_id(&self) -> &'static str {
        GENERIC_CLI_RUNTIME
    }
    fn tier(&self) -> AdapterTier {
        AdapterTier::Generic
    }
    fn capabilities(&self) -> AgentCapabilities {
        AgentCapabilities {
            non_interactive: CapabilitySupport::Unknown,
            pty: CapabilitySupport::Supported,
            json_stream: CapabilitySupport::Unsupported,
            resume: CapabilitySupport::Unsupported,
            tool_policy: CapabilitySupport::Unsupported,
            verified: true,
        }
    }
    fn build_invocation(&self, req: &InvocationRequest) -> Result<AdapterInvocation, AdapterError> {
        self.validate_common(&req.command, &req.base_args)?;
        let mut args = req.base_args.clone();
        if !req.prompt.trim().is_empty() {
            args.push(req.prompt.clone());
        }
        Ok(AdapterInvocation {
            runtime: self.runtime_id().into(),
            tier: self.tier(),
            program: req.command.clone(),
            args,
            env: req.env.clone(),
            working_directory: req.working_directory.clone(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_all_supported_adapters() {
        for runtime in SUPPORTED_RUNTIMES {
            let adapter = adapter_for(runtime).expect("adapter should resolve");
            assert_eq!(adapter.runtime_id(), *runtime);
        }
    }

    #[test]
    fn parses_claude_and_codex_protocol_events() {
        let claude = ClaudeCodeAdapter;
        let event = claude
            .parse_output_line(r#"{"type":"system","session_id":"sess-123"}"#)
            .expect("parse session");
        assert_eq!(
            event,
            AgentStructuredEvent::SessionStarted {
                session_id: "sess-123".into()
            }
        );

        let codex = CodexAdapter;
        let event = codex
            .parse_output_line(r#"{"type":"thread.started","thread_id":"thr-456"}"#)
            .expect("parse thread");
        assert_eq!(
            event,
            AgentStructuredEvent::SessionStarted {
                session_id: "thr-456".into()
            }
        );
    }

    #[test]
    fn claude_headless_run_can_edit_and_streams_its_events() {
        let inv = ClaudeCodeAdapter
            .build_invocation(&InvocationRequest {
                command: "claude".into(),
                base_args: vec![],
                env: BTreeMap::new(),
                allowed_tools: vec![],
                disallowed_tools: vec![],
                model: Some("sonnet".into()),
                prompt: "Write one file".into(),
                working_directory: None,
            })
            .expect("build claude invocation");
        let after = |flag: &str| {
            let at = inv.args.iter().position(|a| a == flag).expect(flag);
            inv.args[at + 1].clone()
        };
        assert_eq!(after("--permission-mode"), "acceptEdits");
        assert_eq!(after("--output-format"), "stream-json");
        assert!(inv.args.contains(&"--verbose".to_string()));
        assert_eq!(after("--model"), "sonnet");
    }

    #[test]
    fn generic_adapter_supports_arbitrary_argv() {
        let generic = GenericCliAdapter;
        let inv = generic
            .build_invocation(&InvocationRequest {
                command: "sh".into(),
                base_args: vec!["-c".into()],
                env: BTreeMap::new(),
                allowed_tools: vec![],
                disallowed_tools: vec![],
                model: None,
                prompt: "echo ok".into(),
                working_directory: None,
            })
            .expect("build generic invocation");
        assert_eq!(inv.program, "sh");
        assert_eq!(inv.args, vec!["-c", "echo ok"]);
    }
}
