//! What the Orchestrator may know about a project: its tracked paths and its own guide.
//!
//! Without this the model sees only the owner's sentence and invents file names. The text is bounded:
//! a large repository is summarised by folder, plus the paths that match the words of the request.

use std::{collections::BTreeMap, path::Path, process::Command};

use sqlx::PgPool;
use uuid::Uuid;

/// Characters of paths listed in full. Above it the tree is summarised.
const PATHS_BUDGET: usize = 18_000;
/// Characters of the project's own guide.
const GUIDE_BUDGET: usize = 6_000;
/// Paths listed because they match the request, when the tree is summarised.
const MATCHES: usize = 150;
/// The guides a repository may carry, in the order they are preferred.
const GUIDES: [&str; 3] = ["AGENTS.md", "CLAUDE.md", "README.md"];

fn head(text: &str, max: usize) -> String {
    text.chars().take(max).collect()
}

/// Folders two levels deep, with the number of tracked files under each.
fn folders(files: &[String]) -> Vec<String> {
    let mut count: BTreeMap<String, usize> = BTreeMap::new();
    for file in files {
        let parts: Vec<&str> = file.split('/').collect();
        let depth = parts.len().saturating_sub(1).min(2);
        let folder = if depth == 0 {
            file.clone()
        } else {
            format!("{}/", parts[..depth].join("/"))
        };
        *count.entry(folder).or_default() += 1;
    }
    count
        .into_iter()
        .map(|(folder, n)| {
            if folder.ends_with('/') {
                format!("{folder} ({n} files)")
            } else {
                folder
            }
        })
        .collect()
}

/// The context block appended to the Orchestrator's instructions.
pub fn compose(project: &str, files: &[String], guide: &str, request: &str) -> String {
    let mut out = format!(
        "# Project `{project}`\nThe owner opened this chat in this project: what they ask for is work here, unless they \
         name another one. Never ask which project, which folder or how it is tested. A file that exists has its path below: never write another path for it, and ask one \
         short question when you cannot tell which file is meant. A new file that the owner asks for is not \
         below: put it in the order with its new path, beside the files like it, and do not ask.\n"
    );
    let full: usize = files.iter().map(|f| f.len() + 1).sum();
    if full <= PATHS_BUDGET {
        out.push_str("\n## Tracked files\n");
        out.push_str(&files.join("\n"));
    } else {
        out.push_str("\n## Folders\n");
        out.push_str(&head(&folders(files).join("\n"), PATHS_BUDGET / 2));
        let words: Vec<String> = request
            .split(|c: char| !c.is_alphanumeric() && c != '_')
            .filter(|w| w.len() >= 4)
            .map(str::to_lowercase)
            .collect();
        // Paths that share more words with the request come first.
        let mut matches: Vec<(usize, &String)> = files
            .iter()
            .filter_map(|file| {
                let lower = file.to_lowercase();
                let hits = words.iter().filter(|w| lower.contains(w.as_str())).count();
                (hits > 0).then_some((hits, file))
            })
            .collect();
        matches.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.len().cmp(&b.1.len())));
        if !matches.is_empty() {
            out.push_str("\n\n## Files that match the request\n");
            let listed: Vec<&str> = matches
                .iter()
                .take(MATCHES)
                .map(|(_, f)| f.as_str())
                .collect();
            out.push_str(&listed.join("\n"));
        }
    }
    if !guide.trim().is_empty() {
        out.push_str("\n\n## The project's guide\n");
        out.push_str(&head(guide, GUIDE_BUDGET));
    }
    out
}

/// Tracked files and guide of the folder. A guide that links outside the folder is not read.
fn read_folder(root: &Path) -> Option<(Vec<String>, String)> {
    let listed = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["ls-files", "-z"])
        .output()
        .ok()?;
    if !listed.status.success() {
        return None;
    }
    let files = String::from_utf8_lossy(&listed.stdout)
        .split('\0')
        .filter(|f| !f.is_empty())
        .map(str::to_string)
        .collect();
    let real_root = root.canonicalize().ok()?;
    let guide = GUIDES
        .iter()
        .filter_map(|name| root.join(name).canonicalize().ok())
        .find(|path| path.starts_with(&real_root))
        .and_then(|path| std::fs::read_to_string(path).ok())
        .unwrap_or_default();
    Some((files, guide))
}

/// The project's name and its folder: the newest indexed one, else the newest one attached to it.
/// Without the second, a project that nobody indexed was planned without seeing one of its files.
async fn folder(pool: &PgPool, project_id: Uuid) -> Option<(String, String)> {
    sqlx::query_as(
        "SELECT p.name, f.path FROM projects p JOIN ( \
           SELECT root_path AS path, 0 AS rank, indexed_at AS at \
             FROM knowledge_repositories WHERE project_id = $1 \
           UNION ALL \
           SELECT local_path, 1, created_at FROM repositories \
             WHERE project_id = $1 AND local_path IS NOT NULL AND $2 \
         ) f ON TRUE WHERE p.id = $1 ORDER BY f.rank, f.at DESC LIMIT 1",
    )
    .bind(project_id)
    // A network-bound server keeps the host's disk closed, here as in the route that attaches.
    .bind(crate::repositories::host_workspace_allowed())
    .fetch_optional(pool)
    .await
    .map_err(|error| tracing::warn!(%error, "failed to find the project's folder"))
    .ok()?
}

/// What the Orchestrator knows of a project whose folder cannot be read: still which project it is.
fn compose_without_folder(project: &str) -> String {
    format!(
        "# Project `{project}`\nThe owner opened this chat in this project: what they ask for is work here, unless they \
         name another one. Never ask which project. Kepler cannot read a folder with code for it: before writing \
         orders, say so and tell them to choose the folder on the page of the project."
    )
}

/// The context of one project, or `None` when the project is not there.
pub async fn load(pool: &PgPool, project_id: Uuid, request: &str) -> Option<String> {
    if let Some((name, root)) = folder(pool, project_id).await {
        let read = tokio::task::spawn_blocking(move || read_folder(Path::new(&root))).await;
        if let Ok(Some((files, guide))) = read {
            return Some(compose(&name, &files, &guide, request));
        }
    }
    let name: Option<String> = sqlx::query_scalar("SELECT name FROM projects WHERE id = $1")
        .bind(project_id)
        .fetch_optional(pool)
        .await
        .ok()?;
    name.map(|name| compose_without_folder(&name))
}

/// Whether `root` may be handed to a model for reading. The control plane keeps any folder an owner
/// indexes, so this is the place that says no: a folder near the top of the disk, a `.git` that is a
/// link, and, when `KEPLER_WORKSPACE_ROOTS` lists folders, anything outside them.
pub(crate) fn readable_root(root: &Path, allowed_roots: Option<&str>) -> bool {
    // `/`, `/home`, `/home/someone`: too much of the machine in one rule.
    if root
        .components()
        .filter(|part| matches!(part, std::path::Component::Normal(_)))
        .count()
        < 3
    {
        return false;
    }
    let git_is_real = std::fs::symlink_metadata(root.join(".git"))
        .is_ok_and(|meta| !meta.file_type().is_symlink());
    if !git_is_real {
        return false;
    }
    match allowed_roots.map(str::trim).filter(|list| !list.is_empty()) {
        None => true,
        Some(list) => std::env::split_paths(list)
            .filter_map(|base| base.canonicalize().ok())
            .any(|base| root.starts_with(base)),
    }
}

/// The project's folder with every link resolved, when it is a git folder on this machine that
/// `readable_root` accepts. This is the one place the model may read from.
pub async fn root(pool: &PgPool, project_id: Uuid) -> Option<std::path::PathBuf> {
    // A network-bound server keeps the host's disk closed, as every other host route does.
    if !crate::repositories::host_workspace_allowed() {
        return None;
    }
    let (_, root) = folder(pool, project_id).await?;
    let allowed = std::env::var("KEPLER_WORKSPACE_ROOTS").ok();
    tokio::task::spawn_blocking(move || {
        let real = Path::new(&root).canonicalize().ok()?;
        readable_root(&real, allowed.as_deref()).then_some(real)
    })
    .await
    .ok()?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_file_is_no_reason_to_ask() {
        let block = compose("shop", &["shop.py".into()], "", "add coupon.py");
        assert!(block.contains("shop.py") && block.contains("A new file that the owner asks for"));
        assert!(!block.contains("Use only paths"));
    }

    #[test]
    fn a_chat_opened_in_a_project_says_the_work_is_there() {
        let block = compose("shop", &["shop.py".into()], "", "add coupon.py");
        assert!(block.contains("opened this chat in this project"));
        assert!(block.contains("Never ask which project"));
    }

    #[test]
    fn a_project_without_a_readable_folder_is_still_named() {
        let block = compose_without_folder("shop");
        assert!(block.contains("`shop`") && block.contains("Never ask which project"));
        assert!(block.contains("choose the folder"));
    }

    #[test]
    fn a_small_project_is_listed_file_by_file_with_its_guide() {
        let files = vec!["calc.py".to_string(), "README.md".to_string()];
        let text = compose(
            "demo",
            &files,
            "Run the tests with pytest.",
            "add a function",
        );
        assert!(text.contains("calc.py") && text.contains("pytest"));
    }

    #[test]
    fn a_large_project_is_summarised_and_keeps_the_matching_paths() {
        let mut files: Vec<String> = (0..3000)
            .map(|i| format!("crates/bulk/src/module_{i}.rs"))
            .collect();
        files.push("scripts/serve.sh".to_string());
        let guide = "g".repeat(20_000);
        let text = compose("big", &files, &guide, "where does serve start?");
        assert!(text.contains("crates/bulk/ (3000 files)"));
        assert!(text.contains("scripts/serve.sh"));
        assert!(!text.contains("module_2999.rs"));
        assert!(
            text.len() < PATHS_BUDGET + GUIDE_BUDGET + 1_000,
            "{}",
            text.len()
        );
    }

    #[test]
    fn a_folder_near_the_top_of_the_disk_is_never_readable() {
        let tmp = std::env::temp_dir().join(format!("kepler-root-{}", Uuid::new_v4()));
        let deep = tmp.join("a").join("b");
        std::fs::create_dir_all(deep.join(".git")).expect("git dir");
        assert!(readable_root(&deep, None));
        assert!(!readable_root(Path::new("/"), None));
        assert!(!readable_root(Path::new("/home"), None));
        assert!(!readable_root(Path::new("/home/someone"), None));
        std::fs::remove_dir_all(&tmp).expect("cleanup");
    }

    #[test]
    fn a_git_link_does_not_make_a_folder_readable() {
        let tmp = std::env::temp_dir().join(format!("kepler-root-{}", Uuid::new_v4()));
        let deep = tmp.join("a").join("b");
        std::fs::create_dir_all(&deep).expect("dir");
        std::fs::create_dir_all(tmp.join("elsewhere")).expect("target");
        #[cfg(unix)]
        std::os::unix::fs::symlink(tmp.join("elsewhere"), deep.join(".git")).expect("link");
        #[cfg(unix)]
        assert!(!readable_root(&deep, None));
        std::fs::remove_dir_all(&tmp).expect("cleanup");
    }

    #[test]
    fn the_configured_roots_limit_where_a_project_may_be_read() {
        let tmp = std::env::temp_dir().join(format!("kepler-root-{}", Uuid::new_v4()));
        let inside = tmp.join("work").join("one");
        let outside = tmp.join("other").join("two");
        std::fs::create_dir_all(inside.join(".git")).expect("inside");
        std::fs::create_dir_all(outside.join(".git")).expect("outside");
        let list = tmp.join("work").display().to_string();
        let inside = inside.canonicalize().expect("canonical");
        let outside = outside.canonicalize().expect("canonical");
        assert!(readable_root(&inside, Some(&list)));
        assert!(!readable_root(&outside, Some(&list)));
        assert!(
            readable_root(&outside, Some("  ")),
            "an empty list limits nothing"
        );
        std::fs::remove_dir_all(&tmp).expect("cleanup");
    }
}
