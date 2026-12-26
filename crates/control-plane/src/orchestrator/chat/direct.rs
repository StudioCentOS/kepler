//! A direct conversation: the CLI the owner picked is the conversation itself. It keeps one
//! CLI session per conversation, so a later message resumes where the last one stopped, and works in
//! Claude Code's copy of the project, so nothing it edits lands in the owner's own checkout.

use std::path::{Path, PathBuf};

use sqlx::PgPool;
use uuid::Uuid;

use super::claude::Session;

/// What the CLI is told on top of the Orchestrator's own instructions.
pub const DIRECT_PROMPT: &str = "# This conversation\n\
You are working inside Kepler, in your own copy of the project, on its working branch (the one \
you are on now), and you have your own tools there. The owner never picks a \
mode: you decide for each request.\n\
- A small job (one change, a fix, an answer that needs the code): do it yourself here. Edit, run the \
checks, commit only the files you changed, then `git pull --rebase` and push to the working branch at \
once; never make a branch, and push to no other. If you are on `main` or `master`, do not push: \
commit, and say that the project has no working branch chosen. Say in plain words what you changed. This overrides \"you do not write \
code\" above.\n\
- A big job, or one with parts that can go in parallel: do not do it yourself. Write the orders in the \
plan format above. Kepler makes the team, runs each order in its own copy, reviews and keeps the \
results. Say in one or two sentences what you split and why.\n\
Never do the same work yourself and also write orders for it. The owner reads you as a chat \
message: write prose and keep tool output out of it. They also see every line you write between one \
step and the next: write those too in the language of their message, never in another. Put the answer \
first. A question asked in one line gets at most three sentences, without the list of the places you \
looked in: they ask when they want more. Look where the answer is kept, and stop as soon as you have it. The `kepler` tools are there to look things up, \
such as the board and the lessons of this project. Before you change something, call `kepler_read_doctrine` with \
a word or two about the work: it holds the rules every agent here follows.";

/// The settings that connect the CLI to Kepler's own tools: the tool server, the address of this
/// server and a token that stops working with the turn.
pub fn mcp_config(
    binary: &Path,
    api_url: &str,
    token: &str,
    of_the_agent: serde_json::Map<String, serde_json::Value>,
) -> String {
    let mut config = serde_json::json!({
        "mcpServers": {
            "kepler": {
                "command": binary,
                "args": [],
                "env": {
                    "KEPLER_API_URL": api_url,
                    "KEPLER_API_TOKEN": token,
                    // Work, not administration: no sign-in, billing, accounts or webhooks. The
                    // token acts as a member, so the owner's private notes stay out of reach.
                    "KEPLER_MCP_TAGS": "orchestrator,runs,tasks,agents,projects,repositories,herdr,brain,scoped-brain,doctrine,knowledge,goals,skills,boards,swarm-boards,evidence,memories,workspace-worktrees,teamswarm"
                }
            }
        }
    });
    if let Some(servers) = config["mcpServers"].as_object_mut() {
        servers.extend(of_the_agent);
    }
    config.to_string()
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

/// The folder this conversation works in: Claude Code's one copy of the project, on the working
/// branch. `repository` is the project's own checkout; it is only read, and gets no branch.
///
/// The CLI finds a session by the folder it started in, so a conversation that began in a worktree
/// of its own, before copies existed, stays there.
pub async fn working_copy(
    repository: &Path,
    conversation: &str,
    branch: Option<&str>,
) -> Result<PathBuf, String> {
    let earlier = super::super::dispatch::worktree_base()
        .and_then(|base| earlier_worktree(&base, conversation));
    if let Some(folder) = earlier {
        return Ok(folder);
    }
    crate::agent_copy::agent_copy(repository, "claude-code", branch)
        .await
        .map(|copy| copy.path)
}

fn earlier_worktree(base: &Path, conversation: &str) -> Option<PathBuf> {
    let name: String = conversation
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
        .take(36)
        .collect();
    let folder = base.join("chat").join(&name);
    (!name.is_empty() && folder.join(".git").exists()).then_some(folder)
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
            [("kepler-notes".to_string(), serde_json::json!({}))]
                .into_iter()
                .collect(),
        ))
        .unwrap();
        assert!(config["mcpServers"]["kepler-notes"].is_object());
        let server = &config["mcpServers"]["kepler"];
        assert_eq!(server["command"], "/opt/kepler-mcp");
        assert_eq!(server["env"]["KEPLER_API_TOKEN"], "kcli.t");
        let tags = server["env"]["KEPLER_MCP_TAGS"].as_str().unwrap();
        assert!(tags.contains("runs") && tags.contains("herdr"));
        assert!(tags.contains("doctrine"));
        assert!(!tags.contains("billing") && !tags.contains("auth") && !tags.contains("account"));
    }

    #[test]
    fn a_conversation_that_began_in_a_worktree_stays_there() {
        let base = std::env::temp_dir().join(format!("kepler-chat-{}", Uuid::new_v4()));
        let folder = base.join("chat/ab-12");
        std::fs::create_dir_all(&folder).unwrap();
        assert_eq!(earlier_worktree(&base, "ab-12"), None);
        std::fs::write(folder.join(".git"), "gitdir: elsewhere").unwrap();
        assert_eq!(earlier_worktree(&base, "../ab-12"), Some(folder));
        assert_eq!(earlier_worktree(&base, "another"), None);
        assert_eq!(earlier_worktree(&base, ""), None);
        let _ = std::fs::remove_dir_all(base);
    }
}
