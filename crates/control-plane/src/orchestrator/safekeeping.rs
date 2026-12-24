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

/// Pushes the commit of `copy` to the remote of `project`, beside the branches, as `reference`, and says which commit it is and which
/// files it changes against the `working` branch. When the name already holds other work, `again` is
/// added to it: nothing is overwritten. The address comes from the project: the copies of workers have no
/// remote, and one that a worker wrote there is not followed.
pub(crate) async fn put_aside(
    project: &Path,
    copy: &Path,
    working: &str,
    reference: &str,
    again: &str,
) -> Result<(String, String, Vec<String>), String> {
    put_aside_with(project, copy, working, reference, again, SCANNER).await
}

async fn put_aside_with(
    project: &Path,
    copy: &Path,
    working: &str,
    reference: &str,
    again: &str,
    scanner: &str,
) -> Result<(String, String, Vec<String>), String> {
    let remote = git_output(project, &["remote", "get-url", "origin"], LOCAL)
        .await
        .map_err(|_| "The project has no remote to push to.".to_string())?;
    let remote = remote.trim();
    let listed = git_output(copy, &["ls-remote", remote], NETWORK)
        .await
        .map_err(|error| said("The remote did not answer", &error))?;
    let on_remote = |name: &str| {
        listed
            .lines()
            .filter_map(|line| line.split_once('\t'))
            .find(|(_, known)| *known == name)
            .map(|(commit, _)| commit.to_string())
    };
    let branch = format!("refs/heads/{working}");
    let tip = on_remote(&branch).ok_or_else(|| missing(working))?;
    git_output(copy, &["fetch", "-q", remote, &branch], NETWORK)
        .await
        .map_err(|error| said("The remote branch could not be read", &error))?;
    let read = |error: String| said("The repair could not be read", &error);
    let commit = git_output(copy, &["rev-parse", "HEAD"], LOCAL)
        .await
        .map_err(read)?;
    let commit = commit.trim().to_string();
    let base = git_output(copy, &["merge-base", &commit, &tip], LOCAL)
        .await
        .map_err(read)?;
    let base = base.trim();
    if base == commit {
        return Err("The repair changes nothing.".to_string());
    }
    // Both names of a file that moved.
    let changes = ["diff", "--name-only", "--no-renames", "-z", base, &commit];
    let files: Vec<String> = git_output(copy, &changes, LOCAL)
        .await
        .map_err(read)?
        .split('\0')
        .filter(|file| !file.is_empty())
        .map(str::to_string)
        .collect();
    let reference = match on_remote(reference) {
        Some(known) if known != commit => format!("{reference}{again}"),
        _ => reference.to_string(),
    };
    scan(copy, &format!("{base}..{commit}"), scanner).await?;
    let what = format!("{commit}:{reference}");
    git_output(copy, &["push", "-q", remote, &what], NETWORK)
        .await
        .map_err(|error| said("The remote refused the push", &error))?;
    Ok((commit, reference, files))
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

    #[tokio::test]
    async fn a_repair_goes_beside_the_branch_and_never_over_other_work() {
        let base = std::env::temp_dir().join(format!("kepler-aside-{}", Uuid::new_v4()));
        let (remote, work) = (base.join("remote.git"), base.join("work"));
        for folder in [&remote, &work] {
            std::fs::create_dir_all(folder).expect("folder");
        }
        git(&remote, &["init", "-q", "--bare", "-b", "dev"]);
        git(&work, &["init", "-q", "-b", "dev"]);
        git(
            &work,
            &["remote", "add", "origin", remote.to_str().expect("path")],
        );
        let start = commit(&work, "start");
        git(&work, &["push", "-q", "origin", "dev"]);
        // Like the copy of a worker: no remote of its own, or one that the worker wrote.
        let (project, work) = (work, base.join("copy"));
        let (from, to) = (
            project.to_str().expect("path"),
            work.to_str().expect("path"),
        );
        git(&base, &["clone", "-q", from, to]);
        git(&work, &["remote", "remove", "origin"]);
        let clean = |code: u8| {
            let scanner = base.join(format!("scan{code}"));
            let text = format!("#!/bin/sh\n[ \"$1\" = version ] || exit {code}\n");
            std::fs::write(&scanner, text).expect("scanner");
            std::fs::set_permissions(&scanner, std::fs::Permissions::from_mode(0o755))
                .expect("mode");
            scanner.display().to_string()
        };
        let (passes, finds) = (clean(0), clean(1));
        let name = "refs/salvataggio/kepler-a";
        let put = |scanner: String| {
            let (project, work) = (project.clone(), work.clone());
            async move { put_aside_with(&project, &work, "dev", name, "-again", &scanner).await }
        };
        assert!(put(passes.clone()).await.is_err(), "nothing changed");
        let first = commit(&work, "fix.rs");
        assert!(put(finds).await.is_err(), "a secret stays here");
        let refs = || {
            git(
                &remote,
                &["for-each-ref", "--format=%(refname) %(objectname)"],
            )
        };
        assert_eq!(refs(), format!("refs/heads/dev {start}"));

        let done = put(passes.clone()).await.expect("aside");
        assert_eq!(
            done,
            (first.clone(), name.to_string(), vec!["fix.rs".to_string()])
        );
        assert_eq!(put(passes.clone()).await, Ok(done), "twice is once");
        let second = commit(&work, "more.rs");
        git(&work, &["remote", "add", "origin", "/nowhere/remote"]);
        let done = put(passes).await.expect("aside");
        assert_eq!(done.1, format!("{name}-again"));
        assert_eq!(
            refs(),
            format!("refs/heads/dev {start}\n{name} {first}\n{name}-again {second}")
        );
        std::fs::remove_dir_all(&base).expect("clean");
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
