//! The working branch of a project: where its agents start, and where accepted work is saved and
//! pushed. It is a setting of the project. Without one it is `dev`, and never the branch that happens
//! to be open or the default one of the remote: that can be the branch of the releases.
//!
//! Kepler never makes this branch on the remote. A project whose branch is missing does not start,
//! so nobody finds out in the evening, when the work is already done.

use std::path::Path;

use sqlx::PgPool;
use uuid::Uuid;

use crate::workspace::{git_output, sanitize_output};

/// The working branch of a project that has not chosen one.
pub const DEFAULT: &str = "dev";
const LOCAL: u64 = 10;
const NETWORK: u64 = 20;

/// The branch chosen for the project. A database that does not answer is an error and not "none":
/// the work would go to another branch.
pub async fn chosen(pool: &PgPool, project: Uuid) -> Result<Option<String>, String> {
    sqlx::query_scalar::<_, Option<String>>("SELECT work_branch FROM projects WHERE id = $1")
        .bind(project)
        .fetch_optional(pool)
        .await
        .map(Option::flatten)
        .map_err(|error| {
            tracing::error!(%error, %project, "the working branch of a project could not be read");
            "The working branch of the project could not be read.".to_string()
        })
}

/// Why `name` cannot be a working branch, in words for the owner.
pub fn refusal(name: &str) -> Option<&'static str> {
    if matches!(name.to_ascii_lowercase().as_str(), "main" | "master") {
        return Some("main and master hold releases: Kepler never works on them by itself.");
    }
    let plain = name.len() <= 120
        && name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '/' | '-'))
        && name.split('/').all(|part| {
            !part.is_empty() && !part.starts_with(['.', '-']) && !part.ends_with(['.', '-'])
        })
        && !name.contains("..")
        && !name.ends_with(".lock")
        && name != "HEAD";
    (!plain).then_some("This is not a branch name Kepler can use.")
}

/// Looks, before any work starts, that it can be saved: the chosen branch is on the remote and the
/// folder of the project is on it. A project with no remote needs only the second.
pub async fn ready(root: &Path, branch: &str) -> Result<(), String> {
    if git_output(root, &["remote", "get-url", "origin"], LOCAL)
        .await
        .is_ok()
    {
        // Asked now: what this machine remembers of the remote can be a branch deleted long ago.
        let heads = git_output(root, &["ls-remote", "--heads", "origin"], NETWORK)
            .await
            .map_err(|error| {
                let clean = sanitize_output(&error);
                let line: String = clean
                    .lines()
                    .next()
                    .unwrap_or_default()
                    .chars()
                    .take(200)
                    .collect();
                format!("The working branch is {branch}, and the remote did not answer: {line}")
            })?;
        // The first push of an empty remote makes the branch.
        if !heads.trim().is_empty() && !has_branch(&heads, branch) {
            return Err(missing(branch));
        }
    }
    let current = git_output(root, &["symbolic-ref", "--short", "-q", "HEAD"], LOCAL)
        .await
        .unwrap_or_default();
    match current.trim() {
        current if current == branch => Ok(()),
        "" => Err(format!(
            "The project's folder is on no branch and its working branch is {branch}. Switch it to {branch}, then start again."
        )),
        current => Err(format!(
            "The project's folder is on {current} and its working branch is {branch}. Switch it to {branch}, then start again."
        )),
    }
}

/// Whether the answer of `git ls-remote` has this branch.
pub fn has_branch(heads: &str, branch: &str) -> bool {
    let reference = format!("refs/heads/{branch}");
    heads
        .lines()
        .filter_map(|line| line.split_once('\t'))
        .any(|(_, name)| name == reference)
}

pub fn missing(branch: &str) -> String {
    format!(
        "The working branch of the project is {branch}, and its repository has no branch with that name. Kepler does not create it: write the one to use in Settings, Projects."
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn git(dir: &Path, args: &[&str]) {
        let out = std::process::Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
            .args(args)
            .output()
            .expect("git runs");
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    #[test]
    fn a_release_branch_and_a_broken_name_are_refused() {
        for name in ["dev", "harness", "team/next", "v2.x"] {
            assert_eq!(refusal(name), None, "{name}");
        }
        for name in [
            "main", "Master", "HEAD", "", "-f", "a b", "a..b", "a:b", "/a", "a/", "a.lock", "+dev",
        ] {
            assert!(refusal(name).is_some(), "{name}");
        }
    }

    #[tokio::test]
    async fn a_project_starts_only_when_its_branch_is_on_the_remote_and_in_the_folder() {
        let tmp = std::env::temp_dir().join(format!("kepler-branch-{}", Uuid::new_v4()));
        let repo = tmp.join("repo");
        std::fs::create_dir_all(&repo).expect("dir");
        git(&tmp, &["init", "-q", "--bare", "remote.git"]);
        git(&repo, &["init", "-q", "-b", "harness"]);
        git(&repo, &["commit", "-q", "--allow-empty", "-m", "first"]);
        // No remote: the folder is all there is.
        ready(&repo, "harness").await.expect("no remote");

        let url = tmp.join("remote.git").display().to_string();
        git(&repo, &["remote", "add", "origin", &url]);
        ready(&repo, "harness").await.expect("an empty remote");
        git(&repo, &["push", "-q", "origin", "harness:main"]);
        let refused = ready(&repo, "harness").await.unwrap_err();
        assert!(refused.contains("no branch with that name"), "{refused}");
        git(&repo, &["push", "-q", "origin", "harness"]);
        ready(&repo, "harness").await.expect("on the remote");

        // A memory of a branch that the remote no longer has is not the branch.
        git(&repo, &["update-ref", "refs/remotes/origin/dev", "HEAD"]);
        assert_eq!(ready(&repo, "dev").await.unwrap_err(), missing("dev"));

        git(&repo, &["push", "-q", "origin", "harness:next"]);
        let refused = ready(&repo, "next").await.unwrap_err();
        assert!(refused.contains("is on harness"), "{refused}");

        git(&repo, &["remote", "set-url", "origin", "/nowhere/remote"]);
        let refused = ready(&repo, "harness").await.unwrap_err();
        assert!(refused.contains("did not answer"), "{refused}");
        std::fs::remove_dir_all(&tmp).expect("clean up");
    }
}
