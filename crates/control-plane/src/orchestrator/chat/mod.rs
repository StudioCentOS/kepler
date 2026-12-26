use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use utoipa::ToSchema;
use uuid::Uuid;

pub mod actions;
pub mod api;
mod app;
mod board;
pub mod claude;
pub mod codex;
pub mod context;
mod direct;
pub(crate) use direct::repository_root as attached_folder;
mod examples;
pub mod lead;
pub mod live;
pub mod model;
pub mod opencode;
pub mod options;
mod owner;
pub mod plans;
mod roster;
pub mod store;
mod terminal;
pub mod why;

/// One message in the Orchestrator thread. A turn is written by the control plane, not by the
/// renderer: the conversation is part of the product, so it survives a window that closes.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct Turn {
    pub id: Uuid,
    pub organization_id: Uuid,
    pub project_id: Option<Uuid>,
    pub run_id: Option<Uuid>,
    pub agent_id: Uuid,
    pub role: String,
    pub content: String,
    pub created_at: DateTime<Utc>,
}

/// What happened inside a turn, in the order it happened: the assembled answer, the plan it
/// produced, the workers it dispatched, the error that stopped it.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct TurnEvent {
    pub id: i64,
    pub turn_id: Uuid,
    pub kind: String,
    pub payload: Value,
    pub created_at: DateTime<Utc>,
}

/// The body of `POST /api/v1/agents/{agent_id}/messages`.
#[derive(Debug, Deserialize, ToSchema)]
pub struct CreateMessagePayload {
    /// What the owner wrote.
    pub content: String,
    /// The project the conversation belongs to; the thread is scoped to it.
    pub project_id: Option<Uuid>,
    /// The run the answer may dispatch work into. Without it the plan is shown and not started.
    pub run_id: Option<Uuid>,
    /// Which conversation this message belongs to. The model sees only that conversation; without it
    /// the message joins the project's single thread.
    #[serde(default)]
    pub conversation_id: Option<String>,
    /// A model from `GET /api/v1/orchestrator/options`. Absent or `auto` uses the configured one.
    #[serde(default)]
    pub model: Option<String>,
    /// How hard the chosen model should think, where its CLI takes an effort.
    #[serde(default)]
    pub effort: Option<String>,
    /// Another agent to answer as, with its instructions and Brain notes.
    #[serde(default)]
    pub as_agent: Option<Uuid>,
    /// Images the owner attached to this message. Only the models that can see read them.
    #[serde(default)]
    pub attachments: Vec<ChatAttachment>,
    /// Talk to the chosen CLI itself: it works with its own tools in a worktree of its own and the
    /// Orchestrator's prompt and plan reading stay out of the way. Only Claude Code answers so for now.
    #[serde(default)]
    pub direct: bool,
}

/// The image formats a model can be shown, and how many one message may carry.
pub const IMAGE_TYPES: [&str; 4] = ["image/png", "image/jpeg", "image/gif", "image/webp"];
pub const MAX_IMAGES: usize = 5;
/// The largest image, as base64 text: the model API refuses more than 5 MB of picture.
pub const MAX_IMAGE_BASE64: usize = 6_800_000;

/// One picture attached to a message.
#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct ChatAttachment {
    pub name: String,
    /// One of `image/png`, `image/jpeg`, `image/gif`, `image/webp`.
    pub media_type: String,
    pub data_base64: String,
}

impl ChatAttachment {
    /// Whether this is a picture a model can be shown, in a size it accepts.
    pub fn is_usable_image(&self) -> bool {
        IMAGE_TYPES.contains(&self.media_type.as_str())
            && !self.data_base64.is_empty()
            && self.data_base64.len() <= MAX_IMAGE_BASE64
    }
}

/// One message of the model conversation. The system prompt is kept separate, so history stays
/// exactly what the owner and the Orchestrator said.
#[derive(Debug, Clone, Serialize)]
pub struct ChatMessage {
    pub role: String,
    pub content: String,
    /// Pictures that came with this message. They are never written back to the thread.
    #[serde(skip)]
    pub images: Vec<ChatAttachment>,
}

impl ChatMessage {
    pub fn text(role: impl Into<String>, content: impl Into<String>) -> Self {
        Self {
            role: role.into(),
            content: content.into(),
            images: Vec::new(),
        }
    }
}

/// A plan entry, as it will be shown to the owner and (when the order is valid) dispatched.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct PlannedOrder {
    pub index: usize,
    /// The order text exactly as the Orchestrator wrote it.
    pub text: String,
    pub valid: bool,
    pub goal: String,
    pub files: Vec<String>,
    pub violations: Vec<ViolationSummary>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct ViolationSummary {
    pub rule: String,
    pub message: String,
}

impl From<super::orders::OrderViolation> for ViolationSummary {
    fn from(violation: super::orders::OrderViolation) -> Self {
        Self {
            rule: violation.rule,
            message: violation.message,
        }
    }
}
