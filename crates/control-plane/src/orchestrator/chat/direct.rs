//! A direct conversation: the CLI the owner picked is the conversation itself. It keeps one
//! worktree and one CLI session per conversation, so a later message resumes where the last one
//! stopped and nothing it edits lands in the owner's own checkout.

use std::path::{Path, PathBuf};

use sqlx::PgPool;
use uuid::Uuid;

use super::claude::Session;

/// What the CLI is told on top of the Orchestrator's own instructions.
pub const DIRECT_PROMPT: &str = "# This conversation\n\
You are working inside Kepler, in a git worktree made for this conversation, and you have your own \
tools there. The owner never picks a mode: you decide for each request.\n\
- A small job (one change, a fix, an answer that needs the code): do it yourself here. Edit, run the \
checks, then say in plain words what you changed. This overrides \"you do not write code\" above.\n\
- A big job, or one with parts that can go in parallel: do not do it yourself. Write the orders in the \
plan format above. Kepler makes the team, runs the orders in separate worktrees, reviews and keeps the \
results. Say in one or two sentences what you split and why.\n\
Never do the same work yourself and also write orders for it. The owner reads you as a chat \
message: write prose and keep tool output out of it. The `kepler` tools are there to look things up, \
such as the board, the lessons and the rules of this project.";

/// The settings that connect the CLI to Kepler's own tools: the tool server, the address of this
/// server and a token that stops working with the turn.
pub fn mcp_config(binary: &Path, api_url: &str, token: &str) -> String {
    serde_json::json!({
        "mcpServers": {
            "kepler": {
                "command": binary,
                "args": [],
                "env": {
                    "KEPLER_API_URL": api_url,
                    "KEPLER_API_TOKEN": token,
                    // Work, not administration: no sign-in, billing, accounts or webhooks.
                    "KEPLER_MCP_TAGS": "orchestrator,runs,tasks,agents,projects,repositories,herdr,brain,scoped-brain,knowledge,goals,skills,boards,swarm-boards,evidence,memories,workspace-worktrees,teamswarm"
                }
            }
        }
    })
    .to_string()
}

/// The tool server to start: `KEPLER_MCP_BIN`, else the one next to this server, else the path.
pub fn mcp_binary() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("KEPLER_MCP_BIN").map(PathBuf::from) {
        return path.is_file().then_some(path);
    }
    let beside = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join("kepler-mcp")))
        .filter(|path| path.is_file());
    beside.or_else(|| {
        std::env::split_paths(&std::env::var_os("PATH")?)
            .map(|dir| dir.join("kepler-mcp"))
            .find(|path| path.is_file())
    })
}

/// Where this server listens, as a CLI on this machine reaches it.
pub fn local_api_url() -> String {
    let port = std::env::var("KEPLER_PORT").unwrap_or_else(|_| "3001".into());
    format!("http://127.0.0.1:{port}")
}

/// The same CLI session for every message of one conversation, derived from its id.
pub fn session_for(conversation: &str, resume: bool) -> Session {
    let id = Uuid::parse_str(conversation).unwrap_or_else(|_| {
        use std::hash::{Hash, Hasher};
        let mut high = std::collections::hash_map::DefaultHasher::new();
        conversation.hash(&mut high);
        let mut low = std::collections::hash_map::DefaultHasher::new();
        (conversation, 1u8).hash(&mut low);
        Uuid::from_u128((u128::from(high.finish()) << 64) | u128::from(low.finish()))
    });
    Session { id, resume }
}

/// The folder of the repository attached to the project, as a git folder on this machine that the
/// rules of `context::readable_root` accept. The CLI works in a worktree of it, never in it.
pub async fn repository_root(pool: &PgPool, organization: Uuid, project: Uuid) -> Option<PathBuf> {
    if !crate::repositories::host_workspace_allowed() {
        return None;
    }
    let local: Option<String> = sqlx::query_scalar(
        "SELECT local_path FROM repositories \
         WHERE organization_id = $1 AND project_id = $2 AND local_path IS NOT NULL \
         ORDER BY updated_at DESC LIMIT 1",
    )
    .bind(organization)
    .bind(project)
    .fetch_optional(pool)
    .await
    .map_err(|error| tracing::warn!(%error, "failed to find the attached repository"))
    .ok()??;
    let allowed = std::env::var("KEPLER_WORKSPACE_ROOTS").ok();
    tokio::task::spawn_blocking(move || {
        let real = Path::new(&local?).canonicalize().ok()?;
        super::context::readable_root(&real, allowed.as_deref()).then_some(real)
    })
    .await
    .ok()?
}

/// A folder and branch name that only hold letters, digits and dashes.
fn slug(conversation: &str) -> String {
    conversation
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
        .take(36)
        .collect()
}

/// The worktree of this conversation, made on the first message. `repository` is the project's own
/// checkout; it is only read to branch from, never written.
pub async fn worktree(repository: &Path, conversation: &str) -> Result<PathBuf, String> {
    let name = slug(conversation);
    if name.is_empty() {
        return Err("This conversation has no id to name a worktree after.".into());
    }
    let base = super::super::dispatch::worktree_base()
        .ok_or("HOME is not set, so the worktree folder cannot be chosen.")?
        .join("chat");
    let folder = base.join(&name);
    if folder.join(".git").exists() {
        return Ok(folder);
    }
    tokio::fs::create_dir_all(&base)
        .await
        .map_err(|error| format!("The worktree folder could not be made: {error}"))?;
    let short: String = name.chars().take(8).collect();
    let output = tokio::process::Command::new("git")
        .arg("-C")
        .arg(repository)
        .args(["worktree", "add", "-q", "-b"])
        .arg(format!("kepler/chat-{short}"))
        .arg(&folder)
        .arg("HEAD")
        .output()
        .await
        .map_err(|error| format!("git could not start: {error}"))?;
    if !output.status.success() {
        let reason = String::from_utf8_lossy(&output.stderr);
        return Err(format!(
            "The worktree could not be made: {}",
            reason.lines().next().unwrap_or("git refused")
        ));
    }
    Ok(folder)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_conversation_keeps_one_session_and_the_first_turn_opens_it() {
        let id = "0b9d6f7e-2f2c-4c53-9a31-4a8a6a0f1c11";
        let first = session_for(id, false);
        let later = session_for(id, true);
        assert_eq!(first.id, later.id);
        assert_eq!(first.id.to_string(), id);
        assert!(!first.resume && later.resume);
        assert_eq!(
            session_for("not a uuid", false).id,
            session_for("not a uuid", true).id
        );
    }

    #[test]
    fn the_tool_settings_name_the_server_and_a_limited_set_of_tags() {
        let config: serde_json::Value = serde_json::from_str(&mcp_config(
            Path::new("/opt/kepler-mcp"),
            "http://127.0.0.1:3001",
            "kcli.t",
        ))
        .unwrap();
        let server = &config["mcpServers"]["kepler"];
        assert_eq!(server["command"], "/opt/kepler-mcp");
        assert_eq!(server["env"]["KEPLER_API_TOKEN"], "kcli.t");
        let tags = server["env"]["KEPLER_MCP_TAGS"].as_str().unwrap();
        assert!(tags.contains("runs") && tags.contains("herdr"));
        assert!(!tags.contains("billing") && !tags.contains("auth") && !tags.contains("account"));
    }

    #[test]
    fn a_worktree_name_holds_only_safe_characters() {
        assert_eq!(slug("../../etc/passwd"), "etcpasswd");
        assert_eq!(slug("ab-12 cd"), "ab-12cd");
    }
}
