//! The map of a repository: its folders, and which one uses which, read from the imports of the index.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use axum::{
    extract::{Path, Query, State},
    http::HeaderMap,
    routing::get,
    Json, Router,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::{
    api::auth::require_auth, error::ApiError, governance::can_access_project_id, state::AppState,
};

/// More boxes than this cannot be read at a glance.
const MOST_PARTS: usize = 14;
const MOST_FILES: usize = 60;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/repositories/{repository_id}/map", get(code_map))
        .route(
            "/api/v1/repositories/{repository_id}/map/files",
            get(code_map_files),
        )
}

#[derive(Debug, Serialize, ToSchema)]
pub struct CodeMap {
    /// Nothing while the repository has not been read.
    pub read_at: Option<DateTime<Utc>>,
    pub commit: Option<String>,
    pub files: usize,
    pub lines: i64,
    pub languages: Vec<CodeLanguage>,
    pub parts: Vec<CodePart>,
    pub links: Vec<CodeLink>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct CodeLanguage {
    pub name: String,
    pub files: usize,
}

/// A folder with what is under it, less the folders that are parts of their own.
#[derive(Debug, Serialize, ToSchema)]
pub struct CodePart {
    /// Empty for the files at the top.
    pub path: String,
    pub files: usize,
    pub lines: i64,
    pub tests: usize,
    /// Whether it holds folders, so that it has a map of its own.
    pub opens: bool,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct CodeLink {
    pub from: String,
    pub to: String,
    /// How many files of `from` import something of `to`.
    pub files: usize,
}

#[derive(Debug, Default, Deserialize, IntoParams)]
pub struct CodeMapQuery {
    /// The folder to look into. The whole repository without it.
    pub inside: Option<String>,
}

#[derive(Debug, Deserialize, IntoParams)]
pub struct CodeFilesQuery {
    /// The folder the map looks into. The whole repository without it.
    pub inside: Option<String>,
    /// A part of the map.
    pub part: Option<String>,
    /// Words of a path, or of the name of a function, a type or a table.
    pub search: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct CodeFiles {
    pub total: usize,
    /// The first ones, most used first.
    pub files: Vec<CodeFile>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct CodeFile {
    pub path: String,
    pub lines: i32,
    /// Functions, types and tables written here that answer the search, or the first ones.
    pub names: Vec<String>,
    pub uses: Vec<String>,
    pub used_by: Vec<String>,
}

struct Read {
    id: Uuid,
    commit: Option<String>,
    at: DateTime<Utc>,
    /// Path, language and lines.
    files: Vec<(String, String, i32)>,
    imports: Vec<(String, String)>,
}

/// What the index holds of a repository the caller may see; `None` while it has not been read.
async fn read(
    state: &AppState,
    headers: &HeaderMap,
    repository: Uuid,
) -> Result<Option<Read>, ApiError> {
    let context = require_auth(state, headers).await?;
    let organization = context.organization.id;
    let found: Option<(Uuid, Option<String>)> = sqlx::query_as(
        "SELECT r.project_id, r.local_path FROM repositories r JOIN projects p ON p.id = r.project_id \
         WHERE r.id = $1 AND p.organization_id = $2",
    )
    .bind(repository)
    .bind(organization)
    .fetch_optional(&state.db)
    .await
    .map_err(ApiError::internal)?;
    let Some((project, path)) = found else {
        return Err(ApiError::not_found("Repository not found"));
    };
    if !can_access_project_id(state, &context, Some(project)).await {
        return Err(ApiError::not_found("Repository not found"));
    }
    let index: Option<(Uuid, Option<String>, DateTime<Utc>)> = sqlx::query_as(
        "SELECT id, last_commit_sha, indexed_at FROM knowledge_repositories \
         WHERE organization_id = $1 AND project_id = $2 AND root_path = $3 \
         ORDER BY indexed_at DESC LIMIT 1",
    )
    .bind(organization)
    .bind(project)
    .bind(path)
    .fetch_optional(&state.db)
    .await
    .map_err(ApiError::internal)?;
    let Some((id, commit, at)) = index else {
        return Ok(None);
    };
    let files = sqlx::query_as(
        "SELECT file_path, language, end_line FROM knowledge_nodes \
         WHERE repository_id = $1 AND kind = 'file' ORDER BY file_path",
    )
    .bind(id)
    .fetch_all(&state.db)
    .await
    .map_err(ApiError::internal)?;
    let imports = sqlx::query_as(
        "SELECT DISTINCT substr(source_key, 6), substr(target_key, 6) FROM knowledge_edges \
         WHERE repository_id = $1 AND relation = 'imports' ORDER BY 1, 2",
    )
    .bind(id)
    .fetch_all(&state.db)
    .await
    .map_err(ApiError::internal)?;
    Ok(Some(Read {
        id,
        commit,
        at,
        files,
        imports,
    }))
}

/// Whether a file is under a folder. Everything is under the empty one.
fn is_under(file: &str, folder: &str) -> bool {
    folder.is_empty()
        || file
            .strip_prefix(folder)
            .is_some_and(|rest| rest.starts_with('/'))
}

/// The folders to show inside `base`: the biggest is opened, again and again, while the map stays readable.
fn parts(files: &[&str], base: &str) -> Vec<String> {
    let mut parts = BTreeSet::from([base.to_string()]);
    let mut whole = BTreeSet::new();
    loop {
        let mut sizes: BTreeMap<String, Vec<&str>> = BTreeMap::new();
        for file in files {
            sizes.entry(part_of(file, &parts)).or_default().push(file);
        }
        let open = sizes
            .iter()
            .filter(|(part, _)| !whole.contains(*part))
            .max_by_key(|(_, inside)| inside.len())
            .map(|(part, inside)| (part.clone(), inside.clone()));
        let Some((part, inside)) = open else {
            return sizes.into_keys().collect();
        };
        let start = if part.is_empty() { 0 } else { part.len() + 1 };
        let mut folders: BTreeMap<String, usize> = BTreeMap::new();
        for file in &inside {
            if let Some(end) = file[start..].find('/') {
                *folders.entry(file[..start + end].to_string()).or_default() += 1;
            }
        }
        // What the folder holds itself stays a part of its own.
        let stays = inside.iter().any(|file| !file[start..].contains('/'));
        let after = sizes.len() + folders.len() + usize::from(stays) - 1;
        if folders.is_empty() || (after > MOST_PARTS && part != base) {
            whole.insert(part);
        } else if after > MOST_PARTS {
            // Too many to show: the biggest ones, and the others stay together in the folder.
            let mut biggest: Vec<_> = folders.into_iter().collect();
            biggest.sort_by_key(|(_, files)| std::cmp::Reverse(*files));
            biggest.truncate(MOST_PARTS - 1);
            parts.extend(biggest.into_iter().map(|(folder, _)| folder));
            whole.insert(part);
        } else {
            parts.extend(folders.into_keys());
            if stays {
                whole.insert(part);
            }
        }
    }
}

fn part_of(file: &str, parts: &BTreeSet<String>) -> String {
    let mut at = file;
    while let Some((folder, _)) = at.rsplit_once('/') {
        if parts.contains(folder) {
            return folder.to_string();
        }
        at = folder;
    }
    String::new()
}

fn is_test(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or_default();
    path.split('/')
        .any(|folder| matches!(folder, "tests" | "test" | "__tests__" | "e2e"))
        || name.contains(".test.")
        || name.contains(".spec.")
        || name.starts_with("test_")
}

fn draw(read: &Read, base: &str) -> CodeMap {
    let files: Vec<_> = read
        .files
        .iter()
        .filter(|(path, ..)| is_under(path, base))
        .collect();
    let paths: Vec<&str> = files.iter().map(|(path, ..)| path.as_str()).collect();
    let shown: BTreeSet<String> = parts(&paths, base).into_iter().collect();
    let mut boxes: BTreeMap<String, CodePart> = BTreeMap::new();
    let mut languages: BTreeMap<&str, usize> = BTreeMap::new();
    for (path, language, lines) in &files {
        *languages.entry(language).or_default() += 1;
        let part = part_of(path, &shown);
        let part = boxes.entry(part.clone()).or_insert(CodePart {
            path: part,
            files: 0,
            lines: 0,
            tests: 0,
            opens: false,
        });
        part.files += 1;
        part.lines += i64::from(*lines);
        part.tests += usize::from(is_test(path));
        let own = if part.path.is_empty() {
            0
        } else {
            part.path.len() + 1
        };
        part.opens |= part.path != base && path[own..].contains('/');
    }
    let mut links: BTreeMap<(String, String), BTreeSet<&str>> = BTreeMap::new();
    let inside = |path: &str| is_under(path, base);
    for (from, to) in read
        .imports
        .iter()
        .filter(|(from, to)| inside(from) && inside(to))
    {
        let ends = (part_of(from, &shown), part_of(to, &shown));
        if ends.0 != ends.1 {
            links.entry(ends).or_default().insert(from);
        }
    }
    let mut languages: Vec<CodeLanguage> = languages
        .into_iter()
        .map(|(name, files)| CodeLanguage {
            name: name.to_string(),
            files,
        })
        .collect();
    languages.sort_by_key(|language| std::cmp::Reverse(language.files));
    CodeMap {
        read_at: Some(read.at),
        commit: read.commit.clone(),
        files: files.len(),
        lines: files.iter().map(|(.., lines)| i64::from(*lines)).sum(),
        languages,
        parts: boxes.into_values().collect(),
        links: links
            .into_iter()
            .map(|((from, to), files)| CodeLink {
                from,
                to,
                files: files.len(),
            })
            .collect(),
    }
}

#[utoipa::path(
    get,
    path = "/api/v1/repositories/{repository_id}/map",
    tag = "repositories",
    params(("repository_id" = Uuid, Path, description = "Repository identifier"), CodeMapQuery),
    summary = "The folders of a repository and which one uses which",
    responses(
        (status = 200, description = "The map, empty while the repository has not been read", body = CodeMap),
        (status = 401, description = "Missing or invalid session", body = ApiError),
        (status = 404, description = "Repository not found", body = ApiError)
    )
)]
pub async fn code_map(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(repository_id): Path<Uuid>,
    Query(query): Query<CodeMapQuery>,
) -> Result<Json<CodeMap>, ApiError> {
    let read = read(&state, &headers, repository_id).await?;
    let inside = query.inside.unwrap_or_default();
    Ok(Json(read.map(|read| draw(&read, &inside)).unwrap_or(
        CodeMap {
            read_at: None,
            commit: None,
            files: 0,
            lines: 0,
            languages: Vec::new(),
            parts: Vec::new(),
            links: Vec::new(),
        },
    )))
}

#[utoipa::path(
    get,
    path = "/api/v1/repositories/{repository_id}/map/files",
    tag = "repositories",
    params(("repository_id" = Uuid, Path, description = "Repository identifier"), CodeFilesQuery),
    summary = "Files of a repository, with what each uses and who uses it",
    responses(
        (status = 200, description = "The files", body = CodeFiles),
        (status = 401, description = "Missing or invalid session", body = ApiError),
        (status = 404, description = "Repository not found", body = ApiError)
    )
)]
pub async fn code_map_files(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(repository_id): Path<Uuid>,
    Query(query): Query<CodeFilesQuery>,
) -> Result<Json<CodeFiles>, ApiError> {
    let Some(read) = read(&state, &headers, repository_id).await? else {
        return Ok(Json(CodeFiles {
            total: 0,
            files: Vec::new(),
        }));
    };
    let names: Vec<(String, String)> = sqlx::query_as(
        "SELECT file_path, name FROM knowledge_nodes \
         WHERE repository_id = $1 AND kind <> 'file' ORDER BY file_path, start_line",
    )
    .bind(read.id)
    .fetch_all(&state.db)
    .await
    .map_err(ApiError::internal)?;
    Ok(Json(choose(&read, &names, &query)))
}

fn choose(read: &Read, names: &[(String, String)], query: &CodeFilesQuery) -> CodeFiles {
    let mut written: HashMap<&str, Vec<&str>> = HashMap::new();
    for (path, name) in names {
        written.entry(path).or_default().push(name);
    }
    let mut uses: HashMap<&str, Vec<&str>> = HashMap::new();
    let mut used_by: HashMap<&str, Vec<&str>> = HashMap::new();
    for (from, to) in &read.imports {
        uses.entry(from).or_default().push(to);
        used_by.entry(to).or_default().push(from);
    }
    let base = query.inside.as_deref().unwrap_or_default();
    let paths: Vec<&str> = read
        .files
        .iter()
        .map(|(path, ..)| path.as_str())
        .filter(|path| is_under(path, base))
        .collect();
    let shown: BTreeSet<String> = parts(&paths, base).into_iter().collect();
    let search = query.search.as_deref().unwrap_or_default().to_lowercase();
    let words: Vec<&str> = search.split_whitespace().collect();
    let asked = |text: &str| {
        let text = text.to_lowercase();
        words.iter().all(|word| text.contains(word))
    };
    let of = |lists: &HashMap<&str, Vec<&str>>, path: &str| -> Vec<String> {
        let list = lists.get(path).map(Vec::as_slice).unwrap_or_default();
        list.iter().map(|text| (*text).to_string()).collect()
    };
    let mut files: Vec<CodeFile> = read
        .files
        .iter()
        .filter(|(path, ..)| {
            let part = query.part.as_ref();
            is_under(path, base) && part.is_none_or(|part| part_of(path, &shown) == *part)
        })
        .filter_map(|(path, _, lines)| {
            let mut own = of(&written, path);
            if !words.is_empty() && !asked(path) {
                own.retain(|name| asked(name));
                if own.is_empty() {
                    return None;
                }
            }
            own.dedup();
            own.truncate(12);
            Some(CodeFile {
                path: path.clone(),
                lines: *lines,
                names: own,
                uses: of(&uses, path),
                used_by: of(&used_by, path),
            })
        })
        .collect();
    files.sort_by_key(|file| std::cmp::Reverse(file.used_by.len()));
    let total = files.len();
    files.truncate(MOST_FILES);
    CodeFiles { total, files }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Read {
        let file = |path: &str| (path.to_string(), "rust".to_string(), 10);
        let import = |from: &str, to: &str| (from.to_string(), to.to_string());
        Read {
            id: Uuid::nil(),
            commit: None,
            at: Utc::now(),
            files: [
                "build.rs",
                "web/app.ts",
                "web/app.test.ts",
                "crates/api/src/lib.rs",
                "crates/api/src/auth.rs",
                "crates/store/src/lib.rs",
            ]
            .map(file)
            .to_vec(),
            imports: vec![
                import("crates/api/src/lib.rs", "crates/store/src/lib.rs"),
                import("crates/api/src/auth.rs", "crates/store/src/lib.rs"),
                import("crates/api/src/lib.rs", "crates/api/src/auth.rs"),
            ],
        }
    }

    #[test]
    fn the_map_opens_the_big_folders_and_counts_who_uses_whom() {
        let map = draw(&sample(), "");
        let names: Vec<&str> = map.parts.iter().map(|part| part.path.as_str()).collect();
        assert_eq!(names, ["", "crates/api/src", "crates/store/src", "web"]);
        let web = map.parts.last().expect("web");
        assert_eq!((web.files, web.tests, web.lines), (2, 1, 20));
        assert_eq!(map.links.len(), 1, "an import inside a part is not a link");
        let link = &map.links[0];
        assert_eq!(
            (link.from.as_str(), link.to.as_str(), link.files),
            ("crates/api/src", "crates/store/src", 2)
        );
    }

    #[test]
    fn a_wide_repository_stays_readable() {
        let files: Vec<String> = (0..400)
            .map(|n| format!("top/{}/{}/file{n}.py", n % 9, n % 40))
            .collect();
        let paths: Vec<&str> = files.iter().map(String::as_str).collect();
        let shown = parts(&paths, "");
        assert!((9..=MOST_PARTS).contains(&shown.len()), "{shown:?}");
    }

    #[test]
    fn a_folder_has_a_map_of_its_own_and_too_many_folders_leave_the_small_ones_together() {
        let file = |path: String| (path, "rust".to_string(), 10);
        let mut read = sample();
        for n in 0..30 {
            read.files.push(file(format!("crates/c{n}/src/lib.rs")));
            read.files.push(file(format!("crates/c{n}/tests/{n}.rs")));
        }
        for n in 0..5 {
            read.files.push(file(format!("crates/c29/src/deep/{n}.rs")));
        }
        let whole = draw(&read, "");
        let crates = whole.parts.iter().find(|part| part.path == "crates");
        assert!(crates.expect("crates").opens);
        assert!(whole
            .parts
            .iter()
            .all(|part| part.path != "web" || !part.opens));

        let map = draw(&read, "crates");
        assert_eq!(map.parts.len(), MOST_PARTS);
        assert_eq!(map.files, 68, "only what is in the folder");
        assert_eq!(map.parts[0].path, "crates");
        assert!(!map.parts[0].opens, "it is the folder that is open");
        assert!(map
            .parts
            .iter()
            .any(|part| part.path == "crates/c29" && part.opens));
        assert_eq!(map.links.len(), 1);
    }

    #[test]
    fn files_are_found_by_part_by_path_and_by_what_they_write() {
        let read = sample();
        let names = vec![(
            "crates/store/src/lib.rs".to_string(),
            "SaveEverything".to_string(),
        )];
        let ask = |part: Option<&str>, search: &str| {
            let query = CodeFilesQuery {
                inside: None,
                part: part.map(str::to_string),
                search: Some(search.to_string()),
            };
            choose(&read, &names, &query)
        };
        let found = ask(None, "saveevery");
        assert_eq!(found.total, 1);
        assert_eq!(found.files[0].names, ["SaveEverything"]);
        assert_eq!(found.files[0].used_by.len(), 2);
        assert_eq!(ask(Some("web"), "").total, 2);
        assert_eq!(ask(Some("web"), "test").total, 1);
        assert_eq!(ask(None, "nothing here").total, 0);
    }
}
