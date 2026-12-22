//! One copy of the shared working branch for each agent.
//!
//! A repository has one working branch, the one chosen for the project, else `dev` or its default branch, and
//! `main` holds releases. An agent does not get a worktree or a branch of its own: it gets a clone
//! of the project in a folder named after the agent, made once and reused, checked out on the
//! working branch, with the project's own `origin`. The agent commits there and pushes to the
//! working branch. The project's checkout is only read: no branch and no worktree is added to it.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex as StdMutex, OnceLock};
use std::time::Duration;

use sha2::{Digest, Sha256};
use tokio::process::Command;

use crate::work_branch::{missing, DEFAULT};

/// Git runs in a folder an agent writes to, so nothing from that folder runs with it.
const SAFE_GIT: [&str; 4] = [
    "-c",
    "core.hooksPath=/dev/null",
    "-c",
    "core.fsmonitor=false",
];

/// Network commands give up after this, and the copy is used as it is.
const FETCH_TIMEOUT: Duration = Duration::from_secs(60);
const LOCAL_TIMEOUT: Duration = Duration::from_secs(30);

/// The copy an agent works in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentCopy {
    pub path: PathBuf,
    /// The working branch the copy is on: the chosen one, else `dev`, else the default branch.
    pub branch: String,
    /// True when the copy had uncommitted changes and was left as it was.
    pub kept_local_changes: bool,
}

/// Where copies live: `KEPLER_AGENT_COPY_ROOT`, else `~/.cache/kepler/copies`.
pub fn copy_root() -> Option<PathBuf> {
    if let Some(root) = std::env::var_os("KEPLER_AGENT_COPY_ROOT") {
        return Some(PathBuf::from(root));
    }
    std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".cache/kepler/copies"))
}

/// True when `path` is a folder inside the copies root, so a stored path cannot point Kepler's git
/// commands anywhere else.
pub fn is_agent_copy(path: &Path) -> bool {
    let (Some(root), Ok(real)) = (copy_root(), std::fs::canonicalize(path)) else {
        return false;
    };
    let root = std::fs::canonicalize(&root).unwrap_or(root);
    real.starts_with(&root) && real != root
}

/// Letters, digits and dashes only, at most 48 characters.
fn slug(text: &str) -> String {
    let mut out = String::new();
    for ch in text.chars() {
        if out.len() >= 48 {
            break;
        }
        if ch.is_ascii_alphanumeric() || ch == '-' {
            out.push(ch.to_ascii_lowercase());
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    out.trim_matches('-').to_string()
}

/// One folder per project: its name, then a short hash of its real path, so two projects with the
/// same folder name never share copies.
fn project_key(repository: &Path) -> String {
    // A fixed hash: the folder must keep its name when the server is built with another Rust.
    let digest = Sha256::digest(repository.as_os_str().as_encoded_bytes());
    let short: String = digest[..4]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let name = repository
        .file_name()
        .map(|name| slug(&name.to_string_lossy()))
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "project".to_string());
    format!("{name}-{short}")
}

/// Two starts of one agent at the same moment must not clone or rebase the same folder together.
fn copy_lock(folder: &Path) -> Arc<tokio::sync::Mutex<()>> {
    type Locks = StdMutex<HashMap<PathBuf, Arc<tokio::sync::Mutex<()>>>>;
    static LOCKS: OnceLock<Locks> = OnceLock::new();
    LOCKS
        .get_or_init(Locks::default)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .entry(folder.to_path_buf())
        .or_default()
        .clone()
}

/// Clones into a folder of its own and moves it into place when it is complete, so an interrupted
/// clone is never taken for a copy.
async fn make_copy(repository: &Path, folder: &Path) -> Result<(), String> {
    let parent = folder.parent().ok_or("The copy has no parent folder.")?;
    tokio::fs::create_dir_all(parent)
        .await
        .map_err(|error| format!("The copies folder could not be made: {error}"))?;
    let partial = parent.join(format!(".partial-{}", uuid::Uuid::new_v4().simple()));
    let made = async {
        let (from, to) = (
            repository.display().to_string(),
            partial.display().to_string(),
        );
        git(parent, &["clone", "-q", &from, &to], FETCH_TIMEOUT).await?;
        // The copy pushes where the project pushes, not into the project's checkout.
        let url = git(repository, &["remote", "get-url", "origin"], LOCAL_TIMEOUT).await;
        if let Some(url) = url.ok().filter(|url| !url.is_empty()) {
            let set = ["remote", "set-url", "origin", url.as_str()];
            git(&partial, &set, LOCAL_TIMEOUT).await?;
        }
        kepler_swarm_engine::copy_identity(repository, &partial)
            .await
            .map_err(|error| error.to_string())?;
        match tokio::fs::rename(&partial, folder).await {
            Ok(()) => Ok(()),
            // Another Kepler process on this machine made the copy first: use that one.
            Err(_) if folder.join(".git").exists() => Ok(()),
            Err(error) => Err(format!("The copy could not be put in place: {error}")),
        }
    }
    .await;
    let _ = tokio::fs::remove_dir_all(&partial).await;
    made
}

async fn git(dir: &Path, args: &[&str], limit: Duration) -> Result<String, String> {
    let mut command = Command::new("git");
    command
        .arg("-C")
        .arg(dir)
        .args(SAFE_GIT)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .kill_on_drop(true);
    let output = tokio::time::timeout(limit, command.output())
        .await
        .map_err(|_| format!("git {} took too long", args.join(" ")))?
        .map_err(|error| format!("git could not start: {error}"))?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
    } else {
        let reason = String::from_utf8_lossy(&output.stderr);
        Err(format!(
            "git {} failed: {}",
            args.first().copied().unwrap_or(""),
            reason.lines().next().unwrap_or("no reason given")
        ))
    }
}

/// The branch chosen for the project, which has to be on the remote. Without a choice, `dev` when the
/// remote has it, else the remote's default branch.
async fn working_branch(copy: &Path, chosen: Option<&str>) -> Result<String, String> {
    let heads = git(
        copy,
        &["branch", "-r", "--format=%(refname:short)"],
        LOCAL_TIMEOUT,
    )
    .await?;
    let wanted = chosen.unwrap_or(DEFAULT);
    let reference = format!("origin/{wanted}");
    if heads.lines().any(|line| line.trim() == reference) {
        return Ok(wanted.to_string());
    }
    if chosen.is_some() {
        return Err(missing(wanted));
    }
    let head = git(
        copy,
        &["symbolic-ref", "--short", "refs/remotes/origin/HEAD"],
        LOCAL_TIMEOUT,
    )
    .await
    .ok();
    head.and_then(|head| head.strip_prefix("origin/").map(str::to_string))
        .filter(|branch| !branch.is_empty())
        .ok_or_else(|| "The project has no dev branch and no default branch to work on.".into())
}

/// Makes or refreshes the copy of `repository` for `agent` and returns it on the working branch.
pub async fn agent_copy(
    repository: &Path,
    agent: &str,
    chosen: Option<&str>,
) -> Result<AgentCopy, String> {
    let root = copy_root().ok_or("HOME is not set, so the copies folder cannot be chosen.")?;
    agent_copy_in(&root, repository, agent, chosen).await
}

/// As [`agent_copy`], under an explicit root.
pub async fn agent_copy_in(
    root: &Path,
    repository: &Path,
    agent: &str,
    chosen: Option<&str>,
) -> Result<AgentCopy, String> {
    let agent = slug(agent);
    if agent.is_empty() {
        return Err("The agent has no name to give its copy.".into());
    }
    let repository = std::fs::canonicalize(repository)
        .map_err(|error| format!("The project folder cannot be read: {error}"))?;
    let folder = root.join(project_key(&repository)).join(&agent);

    let lock = copy_lock(&folder);
    let _held = lock.lock().await;

    if !folder.join(".git").exists() {
        make_copy(&repository, &folder).await?;
    }

    // A failed fetch (offline, no credentials) leaves the copy as it was: the agent can still work.
    if let Err(error) = git(
        &folder,
        &["fetch", "-q", "--prune", "origin"],
        FETCH_TIMEOUT,
    )
    .await
    {
        tracing::warn!(%error, copy = %folder.display(), "could not refresh an agent copy");
    }
    let _ = git(
        &folder,
        &["remote", "set-head", "origin", "--auto"],
        FETCH_TIMEOUT,
    )
    .await;
    let branch = working_branch(&folder, chosen).await?;

    let changes = git(&folder, &["status", "--porcelain"], LOCAL_TIMEOUT).await?;
    if !changes.is_empty() {
        // Work begun before the choice would be pushed to the other branch.
        let current = git(&folder, &["branch", "--show-current"], LOCAL_TIMEOUT).await?;
        if chosen.is_some() && current != branch {
            return Err(format!(
                "The copy of this agent has changes on {current}, and the working branch is {branch}. Finish them there first: {}",
                folder.display()
            ));
        }
        return Ok(AgentCopy {
            path: folder,
            branch,
            kept_local_changes: true,
        });
    }
    let has_local = git(
        &folder,
        &[
            "rev-parse",
            "--verify",
            "-q",
            &format!("refs/heads/{branch}"),
        ],
        LOCAL_TIMEOUT,
    )
    .await
    .is_ok();
    if has_local {
        git(&folder, &["checkout", "-q", &branch], LOCAL_TIMEOUT).await?;
        let upstream = format!("origin/{branch}");
        if git(&folder, &["rebase", "-q", &upstream], LOCAL_TIMEOUT)
            .await
            .is_err()
        {
            // The agent's own commits clash with the remote: leave them for the agent to resolve.
            let _ = git(&folder, &["rebase", "--abort"], LOCAL_TIMEOUT).await;
        }
    } else {
        git(
            &folder,
            &[
                "checkout",
                "-q",
                "-b",
                &branch,
                "--track",
                &format!("origin/{branch}"),
            ],
            LOCAL_TIMEOUT,
        )
        .await?;
    }
    Ok(AgentCopy {
        path: folder,
        branch,
        kept_local_changes: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command as StdCommand;

    fn run(dir: &Path, args: &[&str]) -> String {
        let output = StdCommand::new("git")
            .arg("-C")
            .arg(dir)
            .args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@example.invalid",
                "-c",
                "commit.gpgsign=false",
                "-c",
                "init.defaultBranch=main",
            ])
            .args(args)
            .output()
            .expect("git runs");
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).trim().to_string()
    }

    /// A bare `origin` with `main` (and `dev` when asked), and the project's checkout on `main`.
    fn fixture(with_dev: bool) -> (PathBuf, PathBuf, PathBuf) {
        let base = std::env::temp_dir().join(format!("kepler-agent-copy-{}", uuid::Uuid::new_v4()));
        let origin = base.join("origin.git");
        let project = base.join("project");
        std::fs::create_dir_all(&origin).unwrap();
        run(&origin, &["init", "-q", "--bare"]);
        run(&base, &["clone", "-q", origin.to_str().unwrap(), "project"]);
        std::fs::write(project.join("README.md"), "one\n").unwrap();
        run(&project, &["add", "README.md"]);
        run(&project, &["commit", "-q", "-m", "one"]);
        run(&project, &["push", "-q", "origin", "HEAD:main"]);
        if with_dev {
            std::fs::write(project.join("dev.txt"), "dev\n").unwrap();
            run(&project, &["checkout", "-q", "-b", "dev"]);
            run(&project, &["add", "dev.txt"]);
            run(&project, &["commit", "-q", "-m", "dev"]);
            run(&project, &["push", "-q", "origin", "dev"]);
            run(&project, &["checkout", "-q", "main"]);
        }
        (base.clone(), project, base.join("copies"))
    }

    fn refs_and_worktrees(project: &Path) -> (String, String) {
        (
            run(project, &["branch", "--format=%(refname:short)"]),
            run(project, &["worktree", "list", "--porcelain"]),
        )
    }

    #[tokio::test]
    async fn an_agent_works_on_a_copy_of_dev_and_the_project_gets_no_branch_or_worktree() {
        let (base, project, copies) = fixture(true);
        let before = refs_and_worktrees(&project);

        let copy = agent_copy_in(&copies, &project, "Claude Code", None)
            .await
            .unwrap();

        assert_eq!(copy.branch, "dev");
        assert!(copy.path.join("dev.txt").exists(), "the copy is on dev");
        assert!(copy.path.ends_with("claude-code"));
        assert_eq!(refs_and_worktrees(&project), before);
        let origin = run(&copy.path, &["remote", "get-url", "origin"]);
        assert_eq!(origin, base.join("origin.git").display().to_string());
        let _ = std::fs::remove_dir_all(base);
    }

    #[tokio::test]
    async fn the_same_agent_reuses_its_copy_and_receives_new_work_from_dev() {
        let (base, project, copies) = fixture(true);
        let first = agent_copy_in(&copies, &project, "codex", None)
            .await
            .unwrap();

        run(&project, &["checkout", "-q", "dev"]);
        std::fs::write(project.join("later.txt"), "later\n").unwrap();
        run(&project, &["add", "later.txt"]);
        run(&project, &["commit", "-q", "-m", "later"]);
        run(&project, &["push", "-q", "origin", "dev"]);

        let second = agent_copy_in(&copies, &project, "codex", None)
            .await
            .unwrap();
        assert_eq!(first.path, second.path);
        assert!(second.path.join("later.txt").exists());
        let other = agent_copy_in(&copies, &project, "opencode", None)
            .await
            .unwrap();
        assert_ne!(other.path, first.path, "each agent has its own copy");
        let _ = std::fs::remove_dir_all(base);
    }

    #[tokio::test]
    async fn a_copy_with_work_in_progress_is_left_as_it_is() {
        let (base, project, copies) = fixture(true);
        let copy = agent_copy_in(&copies, &project, "codex", None)
            .await
            .unwrap();
        std::fs::write(copy.path.join("dev.txt"), "half done\n").unwrap();

        let again = agent_copy_in(&copies, &project, "codex", None)
            .await
            .unwrap();
        assert!(again.kept_local_changes);
        assert_eq!(
            std::fs::read_to_string(again.path.join("dev.txt")).unwrap(),
            "half done\n"
        );
        let _ = std::fs::remove_dir_all(base);
    }

    #[tokio::test]
    async fn a_project_without_dev_works_on_its_default_branch() {
        let (base, project, copies) = fixture(false);
        let copy = agent_copy_in(&copies, &project, "codex", None)
            .await
            .unwrap();
        assert_eq!(copy.branch, "main");
        assert!(copy.path.join("README.md").exists());
        let _ = std::fs::remove_dir_all(base);
    }

    #[tokio::test]
    async fn the_branch_chosen_for_the_project_wins_and_is_never_made() {
        let (base, project, copies) = fixture(true);
        let refused = agent_copy_in(&copies, &project, "codex", Some("harness"))
            .await
            .unwrap_err();
        assert_eq!(refused, missing("harness"));

        run(&project, &["push", "-q", "origin", "main:harness"]);
        let copy = agent_copy_in(&copies, &project, "codex", Some("harness"))
            .await
            .unwrap();
        assert_eq!(copy.branch, "harness");
        assert_eq!(run(&copy.path, &["branch", "--show-current"]), "harness");
        assert!(!copy.path.join("dev.txt").exists(), "not on dev");

        // Changes left on the old branch are not taken to the new one.
        std::fs::write(copy.path.join("README.md"), "half done\n").unwrap();
        let refused = agent_copy_in(&copies, &project, "codex", Some("dev"))
            .await
            .unwrap_err();
        assert!(refused.contains("has changes on harness"), "{refused}");
        let _ = std::fs::remove_dir_all(base);
    }

    #[tokio::test]
    async fn two_starts_at_once_share_one_complete_copy() {
        let (base, project, copies) = fixture(true);
        let (one, two) = tokio::join!(
            agent_copy_in(&copies, &project, "codex", None),
            agent_copy_in(&copies, &project, "codex", None)
        );
        let one = one.unwrap();
        assert_eq!(one, two.unwrap());
        let folders = std::fs::read_dir(one.path.parent().unwrap()).unwrap();
        assert_eq!(folders.count(), 1, "no partial clone is left behind");
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn a_project_keeps_its_folder_name_across_builds() {
        assert_eq!(
            project_key(Path::new("/srv/my project")),
            "my-project-0dab8028"
        );
    }

    #[test]
    fn names_hold_only_safe_characters() {
        assert_eq!(slug("../../etc/passwd"), "etc-passwd");
        assert_eq!(slug("Claude Code"), "claude-code");
        assert_eq!(slug("///"), "");
    }
}
