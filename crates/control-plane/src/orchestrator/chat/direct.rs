//! A direct conversation: the CLI the owner picked is the conversation itself. It keeps one
//! worktree and one CLI session per conversation, so a later message resumes where the last one
//! stopped and nothing it edits lands in the owner's own checkout.

use std::path::{Path, PathBuf};

use sqlx::PgPool;
use uuid::Uuid;

use super::claude::Session;

/// What the CLI is told on top of its own instructions.
pub const DIRECT_PROMPT: &str =
    "You are working inside Kepler, in a git worktree made for this conversation. \
Edit files here and run what you need. Say what you changed in plain words. \
The owner reads your answer as a chat message, so write prose and keep tool output out of it.";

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
    fn a_worktree_name_holds_only_safe_characters() {
        assert_eq!(slug("../../etc/passwd"), "etcpasswd");
        assert_eq!(slug("ab-12 cd"), "ab-12cd");
    }
}
