//! Work that was accepted does not stay on one machine: after it is saved on the working branch, that
//! branch is scanned for secrets and pushed.
//!
//! Only that one, never a release branch, never a new one, never forced, and nothing leaves without the scan. When any
//! step cannot be done the reason is the answer, and Kepler shows the work as not safe.

use std::path::Path;

use crate::work_branch::missing;
use crate::workspace::{git_merge_no_ff, git_output, run_command, sanitize_output};

const SCANNER: &str = "gitleaks";
/// Seconds for a step on this machine, for one over the network and for the scan.
const LOCAL: u64 = 10;
const NETWORK: u64 = 90;
const SCAN: u64 = 180;

/// Pushes the saved work of `branch`, when that is the `working` branch of the project. `Err` says in
/// words for the owner why it is still only here.
pub async fn push(root: &Path, branch: &str, working: &str) -> Result<(), String> {
    push_with(root, branch, working, SCANNER).await
}

async fn push_with(root: &Path, branch: &str, working: &str, scanner: &str) -> Result<(), String> {
    if branch != working {
        return Err(format!(
            "The project has no {working} branch, and Kepler pushes no other: {branch} is left to a person."
        ));
    }
    if git_output(root, &["remote", "get-url", "origin"], LOCAL)
        .await
        .is_err()
    {
        return Err("The project has no remote to push to.".to_string());
    }
    let heads = git_output(root, &["ls-remote", "--heads", "origin"], NETWORK)
        .await
        .map_err(|error| said("The remote did not answer", &error))?;
    let reference = format!("refs/heads/{branch}");
    let known = heads
        .lines()
        .filter_map(|line| line.split_once('\t'))
        .find(|(_, name)| *name == reference)
        .map(|(commit, _)| commit.to_string());
    // The first push of an empty remote makes the branch. In any other a missing one is a mistake in the
    // setting, or a branch somebody deleted.
    if known.is_none() && !heads.trim().is_empty() {
        return Err(missing(branch));
    }
    if let Some(known) = &known {
        git_output(root, &["fetch", "-q", "origin", &reference], NETWORK)
            .await
            .map_err(|error| said("The remote branch could not be read", &error))?;
        join(root, branch, known).await?;
    }
    let commit = git_output(root, &["rev-parse", &reference], LOCAL)
        .await
        .map_err(|error| said("The saved work could not be read", &error))?;
    let commit = commit.trim();
    if known.as_deref() == Some(commit) {
        return Ok(());
    }
    // Only what is about to leave: what the remote has is already out.
    let range = known.map_or_else(|| commit.to_string(), |known| format!("{known}..{commit}"));
    scan(root, &range, scanner).await?;
    // The commit that was scanned, by name: a later one on the branch waits for its own scan.
    let what = format!("{commit}:{reference}");
    git_output(root, &["push", "-q", "origin", &what], NETWORK)
        .await
        .map(|_| ())
        .map_err(|error| said("The remote refused the push", &error))
}

/// Brings in what others pushed. A conflict is undone and left to a person.
async fn join(root: &Path, branch: &str, known: &str) -> Result<(), String> {
    let behind = ["merge-base", "--is-ancestor", known, "HEAD"];
    if git_output(root, &behind, LOCAL).await.is_ok() {
        return Ok(());
    }
    let message = format!("Merge the remote {branch}");
    if let Err(error) = git_merge_no_ff(root, known, &message, 30).await {
        let _ = git_output(root, &["merge", "--abort"], LOCAL).await;
        return Err(said(
            "The remote has other work that does not merge by itself",
            &error,
        ));
    }
    Ok(())
}

async fn scan(root: &Path, range: &str, scanner: &str) -> Result<(), String> {
    if run_command(scanner, &["version"], root, LOCAL).await.code != 0 {
        return Err(format!(
            "{SCANNER} is not on this machine, and nothing is pushed before it looked for secrets."
        ));
    }
    // A worker could write the rule that hides its own secret.
    let rules = [
        "log",
        "--format=%h",
        range,
        "--",
        ".gitleaks.toml",
        ".gitleaksignore",
    ];
    let rules = git_output(root, &rules, LOCAL)
        .await
        .map_err(|error| said("The commits could not be read", &error))?;
    if !rules.trim().is_empty() {
        return Err(
            "The work changes the rules of the secret scan, so a person has to push it."
                .to_string(),
        );
    }
    let commits = format!("--log-opts={range}");
    let arguments = [
        "detect",
        "--source",
        ".",
        "--no-banner",
        "--redact",
        "--ignore-gitleaks-allow",
        &commits,
    ];
    match run_command(scanner, &arguments, root, SCAN).await.code {
        0 => Ok(()),
        // What it found stays out of the message, which is shown and stored.
        1 => Err(format!(
            "{SCANNER} found what looks like a secret in the work, or could not read it. Look at it here with {SCANNER} before a push."
        )),
        _ => Err(format!("{SCANNER} did not finish.")),
    }
}

fn said(what: &str, error: &str) -> String {
    let clean = sanitize_output(error);
    let line = clean.lines().next().unwrap_or_default().trim();
    format!("{what}: {}", line.chars().take(200).collect::<String>())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;
    use uuid::Uuid;

    fn git(dir: &Path, args: &[&str]) -> String {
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
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    fn commit(dir: &Path, file: &str) -> String {
        std::fs::write(dir.join(file), file).expect("write");
        git(dir, &["add", file]);
        git(dir, &["commit", "-q", "-m", file]);
        git(dir, &["rev-parse", "HEAD"])
    }

    /// The commit a branch of the remote is on, or nothing.
    fn remote_head(remote: &Path, branch: &str) -> String {
        let name = format!("refs/heads/{branch}");
        git(remote, &["for-each-ref", "--format=%(objectname)", &name])
    }

    /// Stands in for the scanner: it answers its version, and finds something when `code` is 1.
    fn scanner(tmp: &Path, code: u8) -> String {
        let path = tmp.join(format!("scanner-{code}"));
        let script = format!("#!/bin/sh\n[ \"$1\" = version ] && exit 0\nexit {code}\n");
        std::fs::write(&path, script).expect("write");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("mode");
        path.display().to_string()
    }

    /// A project on `dev` with one commit, and an empty remote it does not know yet.
    fn project() -> (PathBuf, PathBuf, PathBuf) {
        let tmp = std::env::temp_dir().join(format!("kepler-push-{}", Uuid::new_v4()));
        let repo = tmp.join("repo");
        std::fs::create_dir_all(&repo).expect("dir");
        git(&tmp, &["init", "-q", "--bare", "remote.git"]);
        git(&repo, &["init", "-q", "-b", "dev"]);
        commit(&repo, "first");
        let remote = tmp.join("remote.git");
        (tmp, repo, remote)
    }

    #[tokio::test]
    async fn saved_work_leaves_the_machine_only_scanned_on_dev_and_never_by_force() {
        let (tmp, repo, remote) = project();
        let (clean, dirty) = (scanner(&tmp, 0), scanner(&tmp, 1));
        let url = remote.display().to_string();

        let refused = push_with(&repo, "dev", "dev", &clean).await.unwrap_err();
        assert!(refused.contains("no remote"), "{refused}");
        git(&repo, &["remote", "add", "origin", &url]);

        assert!(push_with(&repo, "main", "dev", &clean).await.is_err());
        let refused = push_with(&repo, "dev", "dev", &dirty).await.unwrap_err();
        assert!(refused.contains("looks like a secret"), "{refused}");
        let refused = push_with(&repo, "dev", "dev", "/nowhere/scanner")
            .await
            .unwrap_err();
        assert!(refused.contains("not on this machine"), "{refused}");
        assert_eq!(remote_head(&remote, "dev"), "", "nothing left unscanned");
        assert_eq!(remote_head(&remote, "main"), "");

        push_with(&repo, "dev", "dev", &clean)
            .await
            .expect("pushed");
        assert_eq!(
            remote_head(&remote, "dev"),
            git(&repo, &["rev-parse", "HEAD"])
        );

        // Somebody else pushed meanwhile: their work is kept.
        git(&tmp, &["clone", "-q", "-b", "dev", &url, "other"]);
        let other = tmp.join("other");
        let theirs = commit(&other, "theirs");
        git(&other, &["push", "-q", "origin", "dev"]);
        let ours = commit(&repo, "ours");
        push_with(&repo, "dev", "dev", &clean)
            .await
            .expect("joined and pushed");
        for commit in [&theirs, &ours] {
            git(&remote, &["merge-base", "--is-ancestor", commit, "dev"]);
        }

        // Another working branch: only that one leaves, and it is not made on the remote.
        git(&repo, &["checkout", "-q", "-b", "harness"]);
        let refused = push_with(&repo, "harness", "harness", &clean)
            .await
            .unwrap_err();
        assert_eq!(refused, missing("harness"));
        assert_eq!(remote_head(&remote, "harness"), "");
        git(&remote, &["branch", "harness", "dev"]);
        let kept = remote_head(&remote, "dev");
        let mine = commit(&repo, "mine");
        push_with(&repo, "harness", "harness", &clean)
            .await
            .expect("pushed");
        assert_eq!(remote_head(&remote, "harness"), mine);
        assert_eq!(remote_head(&remote, "dev"), kept);
        git(&repo, &["checkout", "-q", "dev"]);

        // A worker does not write the rules of the scan.
        let before = remote_head(&remote, "dev");
        commit(&repo, ".gitleaksignore");
        let refused = push_with(&repo, "dev", "dev", &clean).await.unwrap_err();
        assert!(refused.contains("rules of the secret scan"), "{refused}");
        assert_eq!(remote_head(&remote, "dev"), before);
        std::fs::remove_dir_all(&tmp).expect("clean up");
    }
}
