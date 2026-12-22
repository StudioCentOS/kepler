use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex as StdMutex, OnceLock};

use thiserror::Error;
use tokio::process::Command;
use uuid::Uuid;

/// Git runs on the host inside folders a worker has written to, so nothing from those folders may
/// run with it: no hooks and no filesystem monitor.
const GIT_CONFIG: [&str; 12] = [
    "-c",
    "user.name=kepler-swarm",
    "-c",
    "user.email=swarm@kepler.invalid",
    "-c",
    "commit.gpgsign=false",
    "-c",
    "core.quotePath=false",
    "-c",
    "core.hooksPath=/dev/null",
    "-c",
    "core.fsmonitor=false",
];

#[derive(Debug, Error)]
pub enum WorktreeError {
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("git {args} failed: {stderr}")]
    Git { args: String, stderr: String },
    #[error("merge conflict while merging {branch}")]
    MergeConflict { branch: String },
    #[error("unsafe worktree setup: {0}")]
    Setup(String),
}

/// Files whose paths are listed in `.worktreeinclude` (one safe repo-relative path or glob per
/// line, `#` comments) and that Git ignores are copied from the main checkout into a new worktree.
/// Nothing else that Git ignores is copied; symlinks, traversal, `.git`, oversized files and large
/// totals are refused.
const WORKTREE_INCLUDE_FILE: &str = ".worktreeinclude";
const MAX_INCLUDE_FILE_BYTES: u64 = 64 * 1024;
const MAX_INCLUDE_TOTAL_BYTES: u64 = 8 * 1024 * 1024;
const MAX_INCLUDE_FILES: usize = 200;
const MAX_SHARED_CONFIG_BYTES: u64 = 64 * 1024;

/// Shared directories configured in the main checkout as JSON in `.kepler-worktree-shared`:
///
/// ```json
/// {
///   "version": 1,
///   "directories": [
///     { "source": "node_modules", "target": "node_modules" }
///   ]
/// }
/// ```
///
/// `target` defaults to `source`. Sources must be real directories inside the repository; missing
/// sources are skipped so a committed config works before a directory exists. Targets must be
/// safe repo-relative paths inside the new worktree and absent (or already linked to the source).
/// The worktree gets a copy that shares the blocks of the disk, where the disk can do that, so what an
/// agent installs stays in its own worktree. Elsewhere it gets an absolute symlink to the main checkout's
/// directory. Nothing outside the repository can be linked.
const WORKTREE_SHARED_FILE: &str = ".kepler-worktree-shared";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorktreeSetup {
    pub included_files: Vec<String>,
    pub linked_dirs: Vec<String>,
}

/// Untracked caches that never count as work. A tracked file of the same name still does.
const CACHE_EXCLUDES: [&str; 5] = [
    "--exclude=__pycache__/",
    "--exclude=*.pyc",
    "--exclude=.pytest_cache/",
    "--exclude=.mypy_cache/",
    "--exclude=.ruff_cache/",
];

#[derive(Debug, Clone)]
pub struct Worktree {
    pub branch: String,
    pub path: PathBuf,
}

/// Two starts of the same task must not make its copy twice; different tasks do not wait.
fn path_lock(path: &Path) -> Arc<tokio::sync::Mutex<()>> {
    static LOCKS: OnceLock<StdMutex<HashMap<PathBuf, Arc<tokio::sync::Mutex<()>>>>> =
        OnceLock::new();
    let key = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let locks = LOCKS.get_or_init(|| StdMutex::new(HashMap::new()));
    let mut guard = locks
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    guard
        .entry(key)
        .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(())))
        .clone()
}

/// Gives each task its own copy of the project, a clone, so parallel agents never share files and
/// the project's checkout gets no branch and no worktree. The branch name lives in the copy only.
#[derive(Debug, Clone)]
pub struct WorktreeManager {
    repo: PathBuf,
    root: PathBuf,
    /// When set, the branch is `{prefix}/{name}` in the root itself, not `swarm/{run}/{name}`.
    flat_prefix: Option<String>,
}

impl WorktreeManager {
    pub fn new(repo: impl Into<PathBuf>, root: impl Into<PathBuf>) -> Self {
        Self {
            repo: repo.into(),
            root: root.into(),
            flat_prefix: None,
        }
    }

    /// Names branches `{prefix}/{name}`, as the orchestrator does with `work/<name>`.
    pub fn with_flat_prefix(mut self, prefix: impl Into<String>) -> Self {
        self.flat_prefix = Some(prefix.into());
        self
    }

    pub async fn create(
        &self,
        swarm_id: Uuid,
        name: &str,
        base: &str,
    ) -> Result<Worktree, WorktreeError> {
        let swarm = short_id(swarm_id);
        let slug = slugify(name);
        let (branch, path) = match &self.flat_prefix {
            Some(prefix) => (format!("{prefix}/{slug}"), self.root.join(&slug)),
            None => (
                format!("swarm/{swarm}/{slug}"),
                self.root.join(&swarm).join(&slug),
            ),
        };
        validate_branch_ref(&branch)?;
        validate_base_ref(base)?;
        if !path.starts_with(&self.root) || path == self.root {
            return Err(WorktreeError::Setup(
                "worktree path escaped its root".to_string(),
            ));
        }
        let _lock = path_lock(&path).lock_owned().await;

        // Retrying a task reuses the copy it already has: a path on the expected branch is left
        // untouched so unfinished work survives.
        if path.exists() {
            let current = git(&path, &["rev-parse", "--abbrev-ref", "HEAD"]).await?;
            if current.trim() != branch {
                return Err(WorktreeError::Setup(format!(
                    "worktree path {} exists on another branch",
                    path.display()
                )));
            }
            return Ok(Worktree { branch, path });
        }

        // The base is another task's work when it names its branch, else a revision of the project.
        let source = self
            .copy_of(base)
            .await
            .unwrap_or_else(|| self.repo.clone());
        make_task_copy(&self.repo, &source, &path, &branch, base).await?;
        Ok(Worktree { branch, path })
    }

    /// The copy that holds `branch`, when a task of this root made it.
    async fn copy_of(&self, branch: &str) -> Option<PathBuf> {
        let mut parts = branch.rsplit('/');
        let slug = parts.next()?;
        let group = parts.next()?;
        for path in [self.root.join(slug), self.root.join(group).join(slug)] {
            if !path.join(".git").is_dir() {
                continue;
            }
            if let Ok(current) = git(&path, &["rev-parse", "--abbrev-ref", "HEAD"]).await {
                if current.trim() == branch {
                    return Some(path);
                }
            }
        }
        None
    }

    pub async fn remove(
        &self,
        worktree: &Worktree,
        delete_branch: bool,
    ) -> Result<(), WorktreeError> {
        if worktree.path.join(".git").is_dir() {
            if !worktree.path.starts_with(&self.root) || worktree.path == self.root {
                return Err(WorktreeError::Setup(
                    "worktree path escaped its root".to_string(),
                ));
            }
            std::fs::remove_dir_all(&worktree.path)?;
            return Ok(());
        }
        // A linked worktree left by an earlier version.
        let _lock = path_lock(&self.repo).lock_owned().await;
        let path_arg = worktree.path.to_string_lossy().to_string();
        git(
            &self.repo,
            &["worktree", "remove", "--force", path_arg.as_str()],
        )
        .await?;
        if delete_branch {
            git(&self.repo, &["branch", "-D", worktree.branch.as_str()]).await?;
        }
        Ok(())
    }

    pub async fn head(&self, worktree: &Worktree) -> Result<String, WorktreeError> {
        let out = git(&worktree.path, &["rev-parse", "HEAD"]).await?;
        Ok(out.trim().to_string())
    }

    /// Stages and commits everything. Returns false when there was nothing to commit.
    pub async fn commit_all(
        &self,
        worktree: &Worktree,
        message: &str,
    ) -> Result<bool, WorktreeError> {
        git(&worktree.path, &["add", "-A"]).await?;
        let status = git(&worktree.path, &["status", "--porcelain"]).await?;
        if status.trim().is_empty() {
            return Ok(false);
        }
        git(&worktree.path, &["commit", "-q", "-m", message]).await?;
        Ok(true)
    }

    /// Stages and commits exactly the given files, never `git add -A`.
    pub async fn commit_files(
        &self,
        worktree: &Worktree,
        files: &[String],
        message: &str,
    ) -> Result<bool, WorktreeError> {
        if files.is_empty() {
            return Ok(false);
        }
        let mut args: Vec<&str> = vec!["add", "--"];
        args.extend(files.iter().map(String::as_str));
        git(&worktree.path, &args).await?;
        let status = git(&worktree.path, &["status", "--porcelain"]).await?;
        if status.trim().is_empty() {
            return Ok(false);
        }
        git(&worktree.path, &["commit", "-q", "-m", message]).await?;
        Ok(true)
    }

    /// Files the worker created, modified or deleted since the branch head, before any commit.
    pub async fn worktree_changes(
        &self,
        worktree: &Worktree,
    ) -> Result<Vec<String>, WorktreeError> {
        let tracked = git(&worktree.path, &["diff", "--name-only"]).await?;
        // An interpreter or a test runner writes these on its own: a repository that does not
        // ignore them would otherwise see every Python check as a write outside the perimeter.
        let mut args = vec!["ls-files", "--others", "--exclude-standard"];
        args.extend(CACHE_EXCLUDES);
        let untracked = git(&worktree.path, &args).await?;
        let mut files: Vec<String> = tracked
            .lines()
            .chain(untracked.lines())
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(str::to_string)
            .collect();
        files.sort();
        files.dedup();
        Ok(files)
    }

    /// Files changed between `rev` and the current HEAD.
    pub async fn changed_since(
        &self,
        worktree: &Worktree,
        rev: &str,
    ) -> Result<Vec<String>, WorktreeError> {
        let out = git(&worktree.path, &["diff", "--name-only", rev, "HEAD"]).await?;
        Ok(out
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(str::to_string)
            .collect())
    }

    /// What `to` changed since it left `from`, a revision of the project. `to` is a task's branch.
    pub async fn diff_between(&self, from: &str, to: &str) -> Result<String, WorktreeError> {
        let Some(copy) = self.copy_of(to).await else {
            return git(&self.repo, &["diff", from, to]).await;
        };
        let from = commit_of(&self.repo, from).await?;
        bring_commit(&copy, &self.repo, &from).await?;
        git(&copy, &["diff", &format!("{from}...{to}")]).await
    }

    pub async fn reset_hard(&self, worktree: &Worktree, rev: &str) -> Result<(), WorktreeError> {
        git(&worktree.path, &["reset", "--hard", "-q", rev]).await?;
        Ok(())
    }

    /// Returns the worktree to `rev` and deletes untracked files too. Used after a worker was
    /// killed: whatever it wrote before dying must not outlive it.
    pub async fn reset_clean(&self, worktree: &Worktree, rev: &str) -> Result<(), WorktreeError> {
        git(&worktree.path, &["reset", "--hard", "-q", rev]).await?;
        git(&worktree.path, &["clean", "-q", "-f", "-d"]).await?;
        Ok(())
    }

    /// Deletes the files a check left behind: a store, a report, a database. `known` is what the worktree had
    /// on top of `HEAD` before the check. What stays would read as written by the worker at its next try.
    pub async fn sweep_after_check(
        &self,
        worktree: &Worktree,
        known: &[String],
    ) -> Result<(), WorktreeError> {
        if known.is_empty() {
            git(&worktree.path, &["clean", "-q", "-f", "-d"]).await?;
            return Ok(());
        }
        let now = self.worktree_changes(worktree).await?;
        let left: Vec<&str> = now
            .iter()
            .filter(|file| !known.contains(file))
            .map(String::as_str)
            .collect();
        for some in left.chunks(200) {
            let mut args = vec!["clean", "-q", "-f", "--"];
            args.extend(some);
            git(&worktree.path, &args).await?;
        }
        Ok(())
    }

    /// Shows the files as they were at `before`. The branch keeps the work: [`Self::show_work`] brings it back.
    pub async fn show_before(
        &self,
        worktree: &Worktree,
        before: &str,
    ) -> Result<(), WorktreeError> {
        git(&worktree.path, &["checkout", "-q", "--detach", before]).await?;
        Ok(())
    }

    pub async fn show_work(&self, worktree: &Worktree) -> Result<(), WorktreeError> {
        git(&worktree.path, &["checkout", "-q", "-f", &worktree.branch]).await?;
        Ok(())
    }

    /// Writes what the worktree has on top of `HEAD` to a patch beside it, so work that is about to be
    /// thrown away can still be read. `None` when there is nothing.
    pub async fn keep_copy(
        &self,
        worktree: &Worktree,
        label: &str,
    ) -> Result<Option<PathBuf>, WorktreeError> {
        git(&worktree.path, &["add", "-A"]).await?;
        let patch = git(&worktree.path, &["diff", "--cached", "--binary", "HEAD"]).await?;
        git(&worktree.path, &["reset", "-q"]).await?;
        if patch.is_empty() {
            return Ok(None);
        }
        let mut name = worktree.path.file_name().unwrap_or_default().to_os_string();
        name.push(format!(".{label}.patch"));
        let file = worktree.path.with_file_name(name);
        tokio::fs::write(&file, patch).await?;
        Ok(Some(file))
    }

    /// Merges `branch` into the worktree. A conflict is aborted and reported as `MergeConflict`.
    pub async fn merge(&self, worktree: &Worktree, branch: &str) -> Result<(), WorktreeError> {
        let source = self
            .copy_of(branch)
            .await
            .unwrap_or_else(|| self.repo.clone());
        let source = source.to_string_lossy();
        git(
            &worktree.path,
            &["fetch", "-q", "--no-tags", &source, branch],
        )
        .await?;
        let message = format!("Merge {branch}");
        match git(&worktree.path, &["merge", "-m", &message, "FETCH_HEAD"]).await {
            Ok(_) => Ok(()),
            Err(WorktreeError::Git { .. }) => {
                let _ = git(&worktree.path, &["merge", "--abort"]).await;
                Err(WorktreeError::MergeConflict {
                    branch: branch.to_string(),
                })
            }
            Err(other) => Err(other),
        }
    }
}

/// The file inside a copy's `.git` that names the project it was made from.
const COPY_MARKER: &str = "kepler-project";

/// True when `path` is a copy [`make_task_copy`] made from the project at `repo`.
pub fn is_task_copy_of(repo: &Path, path: &Path) -> bool {
    let Ok(repo) = std::fs::canonicalize(repo) else {
        return false;
    };
    std::fs::read_to_string(path.join(".git").join(COPY_MARKER))
        .is_ok_and(|project| Path::new(project.trim_end_matches('\n')) == repo)
}

/// Clones `source` to `path` on `branch`, starting at `start`, for the project at `repo`. The copy
/// has no remote, so what a worker does there reaches the project only when someone merges it. A
/// branch of that name already in the project, left by an earlier version, is continued.
pub async fn make_task_copy(
    repo: &Path,
    source: &Path,
    path: &Path,
    branch: &str,
    start: &str,
) -> Result<(), WorktreeError> {
    let repo = std::fs::canonicalize(repo)?;
    let earlier = format!("refs/heads/{branch}");
    let (source, start) = match commit_of(&repo, &earlier).await {
        Ok(commit) => (repo.clone(), commit),
        Err(_) => (source.to_path_buf(), commit_of(source, start).await?),
    };
    let parent = path
        .parent()
        .ok_or_else(|| WorktreeError::Setup("the copy has no parent folder".to_string()))?;
    std::fs::create_dir_all(parent)?;
    let partial = parent.join(format!(".partial-{}", Uuid::new_v4().simple()));
    let made = async {
        let (from, to) = (source.to_string_lossy(), partial.to_string_lossy());
        git(parent, &["clone", "-q", "--no-checkout", &from, &to]).await?;
        git(&partial, &["remote", "remove", "origin"]).await?;
        bring_commit(&partial, &source, &start).await?;
        git(&partial, &["checkout", "-q", "-B", branch, &start]).await?;
        copy_identity(&repo, &partial).await?;
        std::fs::write(
            partial.join(".git").join(COPY_MARKER),
            repo.to_string_lossy().as_bytes(),
        )?;
        prepare_worktree(&repo, &partial).await?;
        std::fs::rename(&partial, path)?;
        Ok(())
    }
    .await;
    if made.is_err() {
        let _ = std::fs::remove_dir_all(&partial);
    }
    made
}

/// A clone does not carry the name and email set in the project's own configuration.
pub async fn copy_identity(repo: &Path, copy: &Path) -> Result<(), WorktreeError> {
    for key in ["user.name", "user.email"] {
        if let Ok(value) = git(repo, &["config", "--local", "--get", key]).await {
            git(copy, &["config", key, value.trim()]).await?;
        }
    }
    Ok(())
}

/// Makes sure `copy` has `commit`, fetching it from `source` when the copy is older.
pub async fn bring_commit(copy: &Path, source: &Path, commit: &str) -> Result<(), WorktreeError> {
    let object = format!("{commit}^{{commit}}");
    if git(copy, &["cat-file", "-e", &object]).await.is_ok() {
        return Ok(());
    }
    let source = source.to_string_lossy();
    git(copy, &["fetch", "-q", "--no-tags", &source, commit]).await?;
    Ok(())
}

async fn commit_of(repo: &Path, revision: &str) -> Result<String, WorktreeError> {
    let revision = format!("{revision}^{{commit}}");
    let out = git(repo, &["rev-parse", "--verify", "--quiet", &revision]).await?;
    Ok(out.trim().to_string())
}

/// Applies `.worktreeinclude` and `.kepler-worktree-shared` to a fresh worktree. Both formats
/// are repository-local and validated so nothing can write or link outside the worktree/repo.
pub async fn prepare_worktree(
    repo: &Path,
    worktree: &Path,
) -> Result<WorktreeSetup, WorktreeError> {
    let repo_canon = std::fs::canonicalize(repo)?;
    let worktree_canon = std::fs::canonicalize(worktree)?;
    let mut setup = WorktreeSetup::default();
    copy_included_files(&repo_canon, &worktree_canon, &mut setup).await?;
    link_shared_directories(&repo_canon, &worktree_canon, &mut setup)?;
    exclude_links(&worktree_canon, &setup.linked_dirs).await?;
    Ok(setup)
}

/// Keeps the links Kepler puts in a worktree out of what git sees. `node_modules/` in a `.gitignore`
/// matches a directory and not a link to one, so the link would count as work of the agent.
async fn exclude_links(worktree: &Path, links: &[String]) -> Result<(), WorktreeError> {
    if links.is_empty() {
        return Ok(());
    }
    let path = git(worktree, &["rev-parse", "--git-path", "info/exclude"]).await?;
    let path = worktree.join(path.trim());
    let mut text = std::fs::read_to_string(&path).unwrap_or_default();
    let before = text.len();
    for link in links {
        let mut rule = String::from("/");
        for ch in link.trim_start_matches("./").trim_end_matches('/').chars() {
            if matches!(ch, '*' | '?' | '[' | '\\') {
                rule.push('\\');
            }
            rule.push(ch);
        }
        if !text.lines().any(|line| line == rule) {
            if !text.is_empty() && !text.ends_with('\n') {
                text.push('\n');
            }
            text.push_str(&rule);
            text.push('\n');
        }
    }
    if text.len() > before {
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder)?;
        }
        std::fs::write(&path, text)?;
    }
    Ok(())
}

fn validate_branch_ref(branch: &str) -> Result<(), WorktreeError> {
    if branch.is_empty()
        || branch.len() > 200
        || branch.starts_with('-')
        || branch.starts_with('/')
        || branch.ends_with('/')
        || branch.ends_with('.')
        || branch.contains("..")
        || branch.contains("//")
        || branch.contains("@{")
    {
        return Err(WorktreeError::Setup(format!(
            "invalid branch name: {branch}"
        )));
    }
    for ch in branch.chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-' | '/') {
            continue;
        }
        return Err(WorktreeError::Setup(format!(
            "invalid branch name: {branch}"
        )));
    }
    for segment in branch.split('/') {
        if segment.is_empty() || segment.starts_with('.') || segment.ends_with(".lock") {
            return Err(WorktreeError::Setup(format!(
                "invalid branch name: {branch}"
            )));
        }
    }
    Ok(())
}

fn validate_base_ref(base: &str) -> Result<(), WorktreeError> {
    let trimmed = base.trim();
    if trimmed.is_empty()
        || trimmed.starts_with('-')
        || trimmed.contains("..")
        || trimmed.contains("@{")
        || trimmed.chars().any(|ch| {
            ch.is_control()
                || ch.is_whitespace()
                || matches!(ch, '~' | '^' | ':' | '?' | '*' | '[' | '\\')
        })
    {
        return Err(WorktreeError::Setup(format!(
            "invalid base reference: {base}"
        )));
    }
    Ok(())
}

fn safe_relative_path(raw: &str) -> Option<PathBuf> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.contains('\0') || trimmed.contains('\\') {
        return None;
    }
    let path = Path::new(trimmed);
    if path.is_absolute() {
        return None;
    }
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Normal(part) => {
                let name = part.to_str()?;
                if name.is_empty() || name == ".." || name.eq_ignore_ascii_case(".git") {
                    return None;
                }
                out.push(name);
            }
            Component::CurDir => continue,
            _ => return None,
        }
    }
    (!out.as_os_str().is_empty()).then_some(out)
}

fn prepare_destination(root: &Path, rel: &Path) -> Result<PathBuf, WorktreeError> {
    let root_canon = std::fs::canonicalize(root)?;
    let mut current = root_canon.clone();
    let mut parts: Vec<&std::ffi::OsStr> = rel.iter().collect();
    let file_name = parts
        .pop()
        .ok_or_else(|| WorktreeError::Setup("empty destination path".to_string()))?;
    for part in parts {
        let name = part
            .to_str()
            .ok_or_else(|| WorktreeError::Setup("non-utf8 destination path".to_string()))?;
        if name == ".." || name.eq_ignore_ascii_case(".git") {
            return Err(WorktreeError::Setup("unsafe destination path".to_string()));
        }
        current.push(name);
        match std::fs::symlink_metadata(&current) {
            Ok(meta) => {
                if meta.file_type().is_symlink() || !meta.is_dir() {
                    return Err(WorktreeError::Setup(format!(
                        "destination parent is not a directory: {}",
                        current.display()
                    )));
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                std::fs::create_dir(&current)?;
            }
            Err(error) => return Err(WorktreeError::Io(error)),
        }
    }
    let name = file_name
        .to_str()
        .ok_or_else(|| WorktreeError::Setup("non-utf8 destination path".to_string()))?;
    if name == ".." || name.eq_ignore_ascii_case(".git") {
        return Err(WorktreeError::Setup("unsafe destination path".to_string()));
    }
    current.push(name);
    let canon_parent = std::fs::canonicalize(
        current
            .parent()
            .ok_or_else(|| WorktreeError::Setup("destination has no parent".to_string()))?,
    )?;
    if !canon_parent.starts_with(&root_canon) {
        return Err(WorktreeError::Setup(
            "destination escaped worktree".to_string(),
        ));
    }
    Ok(current)
}

fn validate_include_pattern(raw: &str) -> Result<String, WorktreeError> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.contains('\0')
        || trimmed.contains('\\')
        || trimmed.starts_with('/')
    {
        return Err(WorktreeError::Setup(format!(
            "unsafe .worktreeinclude entry: {raw}"
        )));
    }
    let trimmed = trimmed.trim_end_matches('/');
    if trimmed.is_empty() {
        return Err(WorktreeError::Setup(format!(
            "unsafe .worktreeinclude entry: {raw}"
        )));
    }
    for segment in trimmed.split('/') {
        if segment.is_empty()
            || segment == ".."
            || segment == "."
            || segment.eq_ignore_ascii_case(".git")
        {
            return Err(WorktreeError::Setup(format!(
                "unsafe .worktreeinclude entry: {raw}"
            )));
        }
    }
    Ok(trimmed.to_string())
}

fn glob_segment(pattern: &str, name: &str) -> bool {
    let pat: Vec<char> = pattern.chars().collect();
    let text: Vec<char> = name.chars().collect();
    fn matches(pat: &[char], text: &[char]) -> bool {
        if pat.is_empty() {
            return text.is_empty();
        }
        match pat[0] {
            '*' => matches(&pat[1..], text) || (!text.is_empty() && matches(pat, &text[1..])),
            '?' => !text.is_empty() && matches(&pat[1..], &text[1..]),
            ch => !text.is_empty() && text[0] == ch && matches(&pat[1..], &text[1..]),
        }
    }
    matches(&pat, &text)
}

fn glob_match(pattern: &[&str], path: &[&str]) -> bool {
    if pattern.is_empty() {
        return path.is_empty();
    }
    if pattern[0] == "**" {
        return glob_match(&pattern[1..], path)
            || (!path.is_empty() && glob_match(pattern, &path[1..]));
    }
    if path.is_empty() || !glob_segment(pattern[0], path[0]) {
        return false;
    }
    glob_match(&pattern[1..], &path[1..])
}

fn include_matches(patterns: &[(String, Vec<String>, bool)], rel: &str) -> bool {
    let path_segments: Vec<&str> = rel.split('/').collect();
    for (_, pattern_segments, is_dir) in patterns {
        if *is_dir {
            if path_segments.len() > pattern_segments.len()
                && path_segments[..pattern_segments.len()]
                    .iter()
                    .zip(pattern_segments.iter())
                    .all(|(left, right)| left == right)
            {
                return true;
            }
        } else {
            let borrowed: Vec<&str> = pattern_segments.iter().map(String::as_str).collect();
            if glob_match(&borrowed, &path_segments) {
                return true;
            }
        }
    }
    false
}

async fn copy_included_files(
    repo_canon: &Path,
    worktree_canon: &Path,
    setup: &mut WorktreeSetup,
) -> Result<(), WorktreeError> {
    let include_path = repo_canon.join(WORKTREE_INCLUDE_FILE);
    let metadata = match std::fs::symlink_metadata(&include_path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(WorktreeError::Io(error)),
    };
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        return Err(WorktreeError::Setup(
            ".worktreeinclude must be a regular file".to_string(),
        ));
    }
    if metadata.len() > MAX_INCLUDE_FILE_BYTES {
        return Err(WorktreeError::Setup(
            ".worktreeinclude is too large".to_string(),
        ));
    }
    let content = std::fs::read_to_string(&include_path)
        .map_err(|error| WorktreeError::Setup(format!("cannot read .worktreeinclude: {error}")))?;
    let mut patterns: Vec<(String, Vec<String>, bool)> = Vec::new();
    for line in content.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let pattern = validate_include_pattern(line)?;
        let segments: Vec<String> = pattern.split('/').map(str::to_string).collect();
        let has_glob = pattern.contains('*') || pattern.contains('?');
        let is_dir = !has_glob
            && std::fs::symlink_metadata(repo_canon.join(&pattern))
                .map(|meta| meta.is_dir())
                .unwrap_or(false);
        patterns.push((pattern, segments, is_dir));
    }
    if patterns.is_empty() {
        return Ok(());
    }

    let raw = git_raw(
        repo_canon,
        &[
            "ls-files",
            "-z",
            "--others",
            "--ignored",
            "--exclude-standard",
        ],
    )
    .await?;
    let mut ignored: Vec<String> = raw
        .split(|byte| *byte == 0)
        .filter(|entry| !entry.is_empty())
        .map(|entry| {
            String::from_utf8(entry.to_vec())
                .map_err(|_| WorktreeError::Setup("non-utf8 ignored path".to_string()))
        })
        .collect::<Result<Vec<_>, _>>()?;
    ignored.sort();
    ignored.dedup();

    let mut selected: Vec<(String, PathBuf)> = Vec::new();
    for rel in ignored {
        if !include_matches(&patterns, &rel) {
            continue;
        }
        let Some(safe) = safe_relative_path(&rel) else {
            return Err(WorktreeError::Setup(format!("unsafe ignored path: {rel}")));
        };
        selected.push((rel, safe));
    }
    if selected.len() > MAX_INCLUDE_FILES {
        return Err(WorktreeError::Setup(format!(
            ".worktreeinclude matched too many files ({})",
            selected.len()
        )));
    }

    let mut total_bytes: u64 = 0;
    for (rel, safe) in selected {
        let source = repo_canon.join(&safe);
        let meta = std::fs::symlink_metadata(&source)?;
        if meta.file_type().is_symlink() {
            return Err(WorktreeError::Setup(format!(
                ".worktreeinclude cannot copy a symlink: {rel}"
            )));
        }
        if !meta.is_file() {
            continue;
        }
        let source_canon = std::fs::canonicalize(&source)?;
        if !source_canon.starts_with(repo_canon) {
            return Err(WorktreeError::Setup(format!(
                ".worktreeinclude path escaped the repository: {rel}"
            )));
        }
        total_bytes = total_bytes.saturating_add(meta.len());
        if total_bytes > MAX_INCLUDE_TOTAL_BYTES {
            return Err(WorktreeError::Setup(format!(
                ".worktreeinclude exceeds the {} byte copy limit",
                MAX_INCLUDE_TOTAL_BYTES
            )));
        }
        let destination = prepare_destination(worktree_canon, &safe)?;
        match std::fs::symlink_metadata(&destination) {
            Ok(existing) => {
                if existing.file_type().is_symlink() || !existing.is_file() {
                    return Err(WorktreeError::Setup(format!(
                        ".worktreeinclude destination is not a regular file: {rel}"
                    )));
                }
                continue;
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(WorktreeError::Io(error)),
        }
        std::fs::copy(&source_canon, &destination)?;
        setup.included_files.push(rel);
    }
    Ok(())
}

/// Copies a directory without taking room on the disk. False when the disk or the system cannot.
fn clone_directory(source: &Path, destination: &Path) -> std::io::Result<bool> {
    let cloned = std::process::Command::new("cp")
        .args(["-a", "--reflink=always", "--"])
        .args([source, destination])
        .stdin(std::process::Stdio::null())
        .output()
        .is_ok_and(|output| output.status.success());
    if !cloned && destination.is_dir() {
        // It can stop half way.
        std::fs::remove_dir_all(destination)?;
    }
    Ok(cloned)
}

fn link_shared_directories(
    repo_canon: &Path,
    worktree_canon: &Path,
    setup: &mut WorktreeSetup,
) -> Result<(), WorktreeError> {
    let config_path = repo_canon.join(WORKTREE_SHARED_FILE);
    let metadata = match std::fs::symlink_metadata(&config_path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(WorktreeError::Io(error)),
    };
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        return Err(WorktreeError::Setup(
            ".kepler-worktree-shared must be a regular file".to_string(),
        ));
    }
    if metadata.len() > MAX_SHARED_CONFIG_BYTES {
        return Err(WorktreeError::Setup(
            ".kepler-worktree-shared is too large".to_string(),
        ));
    }
    let raw = std::fs::read_to_string(&config_path).map_err(|error| {
        WorktreeError::Setup(format!("cannot read .kepler-worktree-shared: {error}"))
    })?;
    let value: serde_json::Value = serde_json::from_str(&raw).map_err(|error| {
        WorktreeError::Setup(format!("invalid .kepler-worktree-shared JSON: {error}"))
    })?;
    let directories = match value {
        serde_json::Value::Array(items) => items,
        serde_json::Value::Object(mut object) => {
            if let Some(version) = object.remove("version") {
                if version.as_u64() != Some(1) {
                    return Err(WorktreeError::Setup(
                        ".kepler-worktree-shared supports version 1".to_string(),
                    ));
                }
            }
            object
                .remove("directories")
                .unwrap_or(serde_json::Value::Array(Vec::new()))
                .as_array()
                .cloned()
                .ok_or_else(|| {
                    WorktreeError::Setup(
                        ".kepler-worktree-shared directories must be an array".to_string(),
                    )
                })?
        }
        _ => {
            return Err(WorktreeError::Setup(
                ".kepler-worktree-shared must be an object or array".to_string(),
            ))
        }
    };

    for item in directories {
        let source_raw = item
            .get("source")
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| {
                WorktreeError::Setup("shared directory entry needs a string source".to_string())
            })?;
        let target_raw = item
            .get("target")
            .and_then(serde_json::Value::as_str)
            .unwrap_or(source_raw);
        let source_rel = safe_relative_path(source_raw).ok_or_else(|| {
            WorktreeError::Setup(format!("unsafe shared directory path: {source_raw}"))
        })?;
        let target_rel = safe_relative_path(target_raw).ok_or_else(|| {
            WorktreeError::Setup(format!("unsafe shared directory target: {target_raw}"))
        })?;
        let source = repo_canon.join(&source_rel);
        let source_meta = match std::fs::symlink_metadata(&source) {
            Ok(meta) => meta,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(WorktreeError::Io(error)),
        };
        if source_meta.file_type().is_symlink() || !source_meta.is_dir() {
            return Err(WorktreeError::Setup(format!(
                "shared directory source must be a real directory: {source_raw}"
            )));
        }
        let source_canon = std::fs::canonicalize(&source)?;
        if !source_canon.starts_with(repo_canon) {
            return Err(WorktreeError::Setup(format!(
                "shared directory escaped the repository: {source_raw}"
            )));
        }
        let destination = prepare_destination(worktree_canon, &target_rel)?;
        if let Ok(existing) = std::fs::symlink_metadata(&destination) {
            if existing.file_type().is_symlink() {
                if let Ok(link_target) = std::fs::read_link(&destination) {
                    let resolved = if link_target.is_absolute() {
                        link_target
                    } else {
                        destination
                            .parent()
                            .unwrap_or(worktree_canon)
                            .join(link_target)
                    };
                    if std::fs::canonicalize(&resolved).ok().as_deref()
                        == Some(source_canon.as_path())
                    {
                        continue;
                    }
                }
            }
            return Err(WorktreeError::Setup(format!(
                "shared directory target already exists: {target_raw}"
            )));
        }
        if !clone_directory(&source_canon, &destination)? {
            #[cfg(unix)]
            std::os::unix::fs::symlink(&source_canon, &destination)?;
            #[cfg(windows)]
            std::os::windows::fs::symlink_dir(&source_canon, &destination)?;
            #[cfg(not(any(unix, windows)))]
            return Err(WorktreeError::Setup(
                "shared directory symlinks are not supported on this platform".to_string(),
            ));
        }
        setup.linked_dirs.push(target_raw.to_string());
    }
    Ok(())
}

async fn git_raw(dir: &Path, args: &[&str]) -> Result<Vec<u8>, WorktreeError> {
    let output = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(GIT_CONFIG)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .output()
        .await?;
    if output.status.success() {
        Ok(output.stdout)
    } else {
        Err(WorktreeError::Git {
            args: args.join(" "),
            stderr: String::from_utf8_lossy(&output.stderr).trim().to_string(),
        })
    }
}

/// The numbers of the lines of `file` that are new or different since `before`.
pub(crate) async fn changed_lines(
    dir: &Path,
    before: &str,
    file: &str,
) -> Result<Vec<usize>, WorktreeError> {
    let diff = git(
        dir,
        &["diff", "--no-ext-diff", "-U0", before, "HEAD", "--", file],
    )
    .await?;
    let mut lines = Vec::new();
    for hunk in diff.lines().filter(|line| line.starts_with("@@ ")) {
        let Some(added) = hunk.split(' ').find_map(|part| part.strip_prefix('+')) else {
            continue;
        };
        let (start, count) = added.split_once(',').unwrap_or((added, "1"));
        if let (Ok(start), Ok(count)) = (start.parse::<usize>(), count.parse::<usize>()) {
            lines.extend(start..start + count);
        }
    }
    Ok(lines)
}

fn short_id(id: Uuid) -> String {
    id.simple().to_string().chars().take(8).collect()
}

fn slugify(name: &str) -> String {
    let slug: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect();
    if slug.is_empty() {
        "task".to_string()
    } else {
        slug
    }
}

async fn git(dir: &Path, args: &[&str]) -> Result<String, WorktreeError> {
    let output = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(GIT_CONFIG)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .output()
        .await?;

    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).to_string())
    } else {
        Err(WorktreeError::Git {
            args: args.join(" "),
            stderr: String::from_utf8_lossy(&output.stderr).trim().to_string(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{git_stdout, init_repo, unique_dir};

    #[test]
    fn slugs_are_safe_for_branch_and_directory_names() {
        assert_eq!(slugify("task-a_1"), "task-a_1");
        assert_eq!(slugify("../etc/passwd"), "---etc-passwd");
        assert_eq!(slugify(""), "task");
    }

    #[tokio::test]
    async fn interpreter_caches_are_not_the_workers_changes() {
        let repo = init_repo();
        let root = unique_dir("worktrees");
        let manager = WorktreeManager::new(&repo, &root);
        let tree = manager
            .create(Uuid::new_v4(), "task-cache", "HEAD")
            .await
            .expect("create");

        std::fs::create_dir_all(tree.path.join("pkg/__pycache__")).expect("cache dir");
        std::fs::write(tree.path.join("pkg/__pycache__/calc.cpython-314.pyc"), "x").expect("pyc");
        std::fs::create_dir_all(tree.path.join(".pytest_cache")).expect("pytest dir");
        std::fs::write(tree.path.join(".pytest_cache/README.md"), "x").expect("pytest");
        std::fs::write(tree.path.join("pkg/calc.py"), "x = 1\n").expect("source");

        assert_eq!(
            manager.worktree_changes(&tree).await.expect("changes"),
            vec!["pkg/calc.py".to_string()]
        );

        let _ = std::fs::remove_dir_all(&repo);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn commits_diffs_and_merges_worktrees() {
        let repo = init_repo();
        let root = unique_dir("worktrees");
        let manager = WorktreeManager::new(&repo, &root);
        let swarm = Uuid::new_v4();

        let a = manager
            .create(swarm, "task-a", "HEAD")
            .await
            .expect("create a");
        let before = manager.head(&a).await.expect("head");
        std::fs::write(a.path.join("a.txt"), "alpha\n").expect("write a");
        assert!(manager.commit_all(&a, "a").await.expect("commit a"));
        assert!(!manager.commit_all(&a, "again").await.expect("empty commit"));
        assert_eq!(
            manager.changed_since(&a, &before).await.expect("diff"),
            vec!["a.txt".to_string()]
        );

        let b = manager
            .create(swarm, "task-b", "HEAD")
            .await
            .expect("create b");
        manager.merge(&b, &a.branch).await.expect("merge a into b");
        assert!(b.path.join("a.txt").exists());

        manager.remove(&b, true).await.expect("remove b");
        manager.remove(&a, true).await.expect("remove a");

        let _ = std::fs::remove_dir_all(&repo);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn flat_prefix_names_the_branch_work_and_commits_only_named_files() {
        let repo = init_repo();
        let root = unique_dir("worktrees");
        let manager = WorktreeManager::new(&repo, &root).with_flat_prefix("work");
        let swarm = Uuid::new_v4();

        let tree = manager
            .create(swarm, "greet", "HEAD")
            .await
            .expect("create");
        assert_eq!(tree.branch, "work/greet");

        std::fs::write(tree.path.join("wanted.txt"), "wanted\n").expect("write wanted");
        std::fs::write(tree.path.join("unwanted.txt"), "unwanted\n").expect("write unwanted");
        let changed = manager.worktree_changes(&tree).await.expect("changes");
        assert_eq!(
            changed,
            vec!["unwanted.txt".to_string(), "wanted.txt".to_string()]
        );

        let committed = manager
            .commit_files(&tree, &["wanted.txt".to_string()], "only wanted")
            .await
            .expect("commit");
        assert!(committed);
        let status = git(&tree.path, &["status", "--porcelain"])
            .await
            .expect("status");
        assert!(
            status.contains("?? unwanted.txt"),
            "unwanted file must stay out"
        );
        let shown = git(&tree.path, &["show", "--name-only", "--format=", "HEAD"])
            .await
            .expect("show");
        assert_eq!(shown.trim(), "wanted.txt");

        manager.remove(&tree, true).await.expect("remove");
        let _ = std::fs::remove_dir_all(&repo);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn copies_only_listed_gitignored_files_and_links_shared_directories() {
        let repo = init_repo();
        std::fs::write(
            repo.join(".gitignore"),
            ".env.local\nconfig/local.json\nsecret.txt\nshared-cache/\n",
        )
        .expect("gitignore");
        std::fs::create_dir_all(repo.join("config")).expect("config dir");
        std::fs::write(repo.join("config/local.json"), "{}\n").expect("config local");
        std::fs::write(repo.join(".env.local"), "LOCAL=1\n").expect("env local");
        std::fs::write(repo.join("secret.txt"), "do not copy\n").expect("secret");
        std::fs::write(
            repo.join(".worktreeinclude"),
            "# local-only files\nconfig/local.json\n.env.local\n",
        )
        .expect("include list");
        std::fs::create_dir_all(repo.join("shared-cache/nested")).expect("shared dir");
        std::fs::write(repo.join("shared-cache/nested/data.txt"), "shared\n").expect("shared file");
        std::fs::write(
            repo.join(".kepler-worktree-shared"),
            r#"{"version":1,"directories":[{"source":"shared-cache","target":"cache-link"}]}"#,
        )
        .expect("shared config");
        git_stdout(
            &repo,
            &[
                "add",
                ".gitignore",
                ".worktreeinclude",
                ".kepler-worktree-shared",
            ],
        );
        git_stdout(&repo, &["commit", "-q", "-m", "setup"]);

        let root = unique_dir("worktrees");
        let manager = WorktreeManager::new(&repo, &root);
        let tree = manager
            .create(Uuid::new_v4(), "includes", "HEAD")
            .await
            .expect("create");

        assert_eq!(
            std::fs::read_to_string(tree.path.join("config/local.json")).expect("copied config"),
            "{}\n"
        );
        assert_eq!(
            std::fs::read_to_string(tree.path.join(".env.local")).expect("copied env"),
            "LOCAL=1\n"
        );
        assert!(
            !tree.path.join("secret.txt").exists(),
            "unlisted ignored file must not be copied"
        );
        let link = tree.path.join("cache-link");
        let linked = std::fs::symlink_metadata(&link).expect("metadata");
        assert_eq!(
            std::fs::read_to_string(link.join("nested/data.txt")).expect("shared content"),
            "shared\n"
        );
        // What an agent writes there reaches the project only where the disk cannot make a copy.
        let probe = root.join("probe");
        let can_copy = clone_directory(&repo.join("shared-cache"), &probe).expect("probe");
        assert_eq!(linked.file_type().is_symlink(), !can_copy);
        std::fs::write(link.join("nested/data.txt"), "installed\n").expect("install");
        let project = std::fs::read_to_string(repo.join("shared-cache/nested/data.txt"));
        assert_eq!(project.expect("project") == "shared\n", can_copy);
        // The link is not work of the agent, also when `.gitignore` only names the directory.
        assert_eq!(
            manager.worktree_changes(&tree).await.expect("changes"),
            Vec::<String>::new()
        );

        manager.remove(&tree, true).await.expect("remove");
        let _ = std::fs::remove_dir_all(&repo);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn refuses_unsafe_include_paths_and_size_limits() {
        let repo = init_repo();
        std::fs::write(repo.join(".gitignore"), "*.bin\n").expect("gitignore");
        std::fs::write(repo.join("big.bin"), vec![b'x'; 64]).expect("big");
        std::fs::write(repo.join(".worktreeinclude"), "../outside\n").expect("unsafe include");
        let root = unique_dir("worktrees");
        let manager = WorktreeManager::new(&repo, &root).with_flat_prefix("work");
        let error = manager
            .create(Uuid::new_v4(), "unsafe", "HEAD")
            .await
            .expect_err("unsafe include must fail");
        assert!(matches!(error, WorktreeError::Setup(_)), "{error}");
        assert_eq!(
            std::fs::read_dir(&root).expect("root").count(),
            0,
            "a failed setup leaves no half-made copy"
        );

        std::fs::write(repo.join(".worktreeinclude"), "*.bin\n").expect("include glob");
        let tree = manager
            .create(Uuid::new_v4(), "small", "HEAD")
            .await
            .expect("small ignored file copies");
        assert!(tree.path.join("big.bin").exists());
        let _ = std::fs::remove_dir_all(&tree.path);

        let huge = std::fs::File::create(repo.join("huge.bin")).expect("huge file");
        huge.set_len(MAX_INCLUDE_TOTAL_BYTES + 1)
            .expect("sparse size");
        let error = manager
            .create(Uuid::new_v4(), "huge", "HEAD")
            .await
            .expect_err("size limit must fail");
        assert!(matches!(error, WorktreeError::Setup(_)), "{error}");
        let _ = std::fs::remove_file(repo.join("huge.bin"));

        let _ = std::fs::remove_dir_all(&repo);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn retry_reuses_existing_worktree_and_branch() {
        let repo = init_repo();
        let root = unique_dir("worktrees");
        let manager = WorktreeManager::new(&repo, &root).with_flat_prefix("work");
        let swarm = Uuid::new_v4();
        let first = manager
            .create(swarm, "retry-me", "HEAD")
            .await
            .expect("create");
        std::fs::write(first.path.join("partial.txt"), "keep\n").expect("partial work");
        let second = manager
            .create(swarm, "retry-me", "HEAD")
            .await
            .expect("reuse");
        assert_eq!(first.branch, second.branch);
        assert_eq!(first.path, second.path);
        assert_eq!(
            std::fs::read_to_string(second.path.join("partial.txt")).expect("partial kept"),
            "keep\n"
        );

        let _ = std::fs::remove_dir_all(&repo);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 8)]
    async fn concurrent_worktree_creates_and_removes_do_not_race() {
        let repo = init_repo();
        let root = unique_dir("worktrees");
        let manager = WorktreeManager::new(&repo, &root);
        let swarm = Uuid::new_v4();
        let mut set = tokio::task::JoinSet::new();
        for index in 0..16 {
            let manager = manager.clone();
            set.spawn(async move {
                manager
                    .create(swarm, &format!("task-{index}"), "HEAD")
                    .await
                    .expect("concurrent create")
            });
        }
        let mut trees = Vec::new();
        while let Some(tree) = set.join_next().await {
            trees.push(tree.expect("join"));
        }
        assert_eq!(trees.len(), 16);
        for tree in trees {
            manager.remove(&tree, true).await.expect("remove");
        }
        let _ = std::fs::remove_dir_all(&repo);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn a_task_leaves_no_branch_or_worktree_in_the_project_and_keeps_its_identity() {
        let repo = init_repo();
        git_stdout(&repo, &["config", "user.name", "Project Owner"]);
        let before = git_stdout(&repo, &["for-each-ref"]);
        let root = unique_dir("worktrees");
        let work = WorktreeManager::new(&repo, &root).with_flat_prefix("work/ab");
        let run = Uuid::new_v4();
        let tree = work.create(run, "task-a", "HEAD").await.expect("create");
        std::fs::write(tree.path.join("a.txt"), "alpha\n").expect("write");
        work.commit_all(&tree, "a").await.expect("commit");

        assert!(tree.path.join(".git").is_dir(), "a clone, not a worktree");
        assert_eq!(git_stdout(&repo, &["for-each-ref"]), before);
        assert_eq!(git_stdout(&repo, &["worktree", "list"]).lines().count(), 1);
        assert_eq!(git_stdout(&tree.path, &["remote"]).trim(), "");
        assert_eq!(
            git_stdout(&tree.path, &["config", "--local", "user.name"]).trim(),
            "Project Owner"
        );
        assert!(is_task_copy_of(&repo, &tree.path));
        assert!(!is_task_copy_of(&root, &tree.path));

        // The project moves on: the review still sees only what the task changed.
        std::fs::write(repo.join("later.txt"), "later\n").expect("later");
        git_stdout(&repo, &["add", "later.txt"]);
        git_stdout(&repo, &["commit", "-q", "-m", "later"]);
        let diff = work.diff_between("HEAD", &tree.branch).await.expect("diff");
        assert!(
            diff.contains("a.txt") && !diff.contains("later.txt"),
            "{diff}"
        );

        // A reviewer of the same run starts from the task's work.
        let review = WorktreeManager::new(&repo, &root).with_flat_prefix("review/ab");
        let seen = review
            .create(run, "task-review-a", &tree.branch)
            .await
            .expect("review copy");
        assert!(seen.path.join("a.txt").exists());

        let _ = std::fs::remove_dir_all(&repo);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn reports_merge_conflicts_and_leaves_the_worktree_clean() {
        let repo = init_repo();
        let root = unique_dir("worktrees");
        let manager = WorktreeManager::new(&repo, &root);
        let swarm = Uuid::new_v4();

        let left = manager
            .create(swarm, "left", "HEAD")
            .await
            .expect("create left");
        let right = manager
            .create(swarm, "right", "HEAD")
            .await
            .expect("create right");
        std::fs::write(left.path.join("README.md"), "left\n").expect("write left");
        std::fs::write(right.path.join("README.md"), "right\n").expect("write right");
        manager
            .commit_all(&left, "left")
            .await
            .expect("commit left");
        manager
            .commit_all(&right, "right")
            .await
            .expect("commit right");

        let error = manager
            .merge(&left, &right.branch)
            .await
            .expect_err("must conflict");
        assert!(matches!(error, WorktreeError::MergeConflict { .. }));

        let status = git(&left.path, &["status", "--porcelain"])
            .await
            .expect("status");
        assert!(status.trim().is_empty(), "worktree must be clean: {status}");

        let _ = std::fs::remove_dir_all(&repo);
        let _ = std::fs::remove_dir_all(&root);
    }
}
