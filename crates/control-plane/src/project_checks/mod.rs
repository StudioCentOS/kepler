//! Checks that a plugin of the Market brings: they read the files of a project and say what is wrong in
//! them. Nothing is run and nothing is changed.

mod api_contract;
mod containers;
mod interface;
mod migrations;

use std::path::Path as FilePath;

use axum::{
    extract::{Path, State},
    http::HeaderMap,
    routing::post,
    Json, Router,
};
use serde::Serialize;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{
    api::auth::require_auth, error::ApiError, governance::can_access_project_id, state::AppState,
};

const MOST_FILES: usize = 400;
const MOST_FINDINGS: usize = 200;
const LARGEST_FILE: u64 = 4 * 1024 * 1024;

struct Check {
    plugin: &'static str,
    name: &'static str,
    /// Whether the check reads the file at this path.
    reads: fn(&str) -> bool,
    run: fn(path: &str, text: &str) -> Vec<Found>,
}

const CHECKS: &[Check] = &[
    Check {
        plugin: "openapi-rest-explorer",
        name: "OpenAPI & REST Contract Explorer",
        reads: api_contract::reads,
        run: api_contract::run,
    },
    Check {
        plugin: "sql-schema-inspector",
        name: "SQL & Drizzle Migration Inspector",
        reads: migrations::reads,
        run: migrations::run,
    },
    Check {
        plugin: "docker-compose-companion",
        name: "Docker & Container Companion",
        reads: containers::reads,
        run: containers::run,
    },
    Check {
        plugin: "aaa-ui-studio",
        name: "AAA UI Studio",
        reads: interface::reads,
        run: interface::run,
    },
];

/// Whether a plugin of the catalogue is one of these checks.
pub fn is_check(slug: &str) -> bool {
    CHECKS.iter().any(|check| check.plugin == slug)
}

pub fn router() -> Router<AppState> {
    Router::new().route(
        "/api/v1/projects/{project_id}/checks/{plugin}",
        post(check_project),
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum FindingLevel {
    // Something breaks, is lost or is open to others.
    Wrong,
    // It works, and has a cost that is better known before.
    Careful,
}

/// What a check says of one line.
struct Found {
    line: usize,
    level: FindingLevel,
    message: String,
}

fn wrong(line: usize, message: impl Into<String>) -> Found {
    Found {
        line,
        level: FindingLevel::Wrong,
        message: message.into(),
    }
}

fn careful(line: usize, message: impl Into<String>) -> Found {
    Found {
        line,
        level: FindingLevel::Careful,
        message: message.into(),
    }
}

/// The first line that holds `needle`, counted from one. The first line of the file when none does.
fn line_of(text: &str, needle: &str) -> usize {
    text.lines()
        .position(|line| line.contains(needle))
        .map_or(1, |index| index + 1)
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ProjectCheck {
    pub plugin: String,
    /// The files that were read.
    pub files: Vec<String>,
    /// What is wrong first, at most two hundred.
    pub findings: Vec<ProjectFinding>,
    pub total: usize,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ProjectFinding {
    pub file: String,
    pub line: usize,
    pub level: FindingLevel,
    pub message: String,
}

#[utoipa::path(
    post,
    path = "/api/v1/projects/{project_id}/checks/{plugin}",
    tag = "projects",
    params(
        ("project_id" = Uuid, Path, description = "Project identifier"),
        ("plugin" = String, Path, description = "`openapi-rest-explorer`, `sql-schema-inspector`, `docker-compose-companion` or `aaa-ui-studio`")
    ),
    responses(
        (status = 200, description = "What the check found", body = ProjectCheck),
        (status = 401, description = "Missing or invalid session", body = ApiError),
        (status = 404, description = "No such project or check", body = ApiError),
        (status = 409, description = "The plugin is off, or the project has no folder here", body = ApiError)
    )
)]
/// Reads the files of a project with the check of an installed plugin
pub async fn check_project(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((project_id, plugin)): Path<(Uuid, String)>,
) -> Result<Json<ProjectCheck>, ApiError> {
    let context = require_auth(&state, &headers).await?;
    let check = CHECKS
        .iter()
        .find(|check| check.plugin == plugin)
        .ok_or_else(|| ApiError::not_found("No such check"))?;
    if !can_access_project_id(&state, &context, Some(project_id)).await {
        return Err(ApiError::not_found("Project not found"));
    }
    crate::plugins::require(
        &state.db,
        context.organization.id,
        &crate::plugins::OwnPlugin {
            slug: check.plugin,
            name: check.name,
        },
    )
    .await?;
    let root =
        crate::workspace::resolve_root(&state, context.organization.id, Some(project_id), None)
            .await?
            .ok_or_else(|| ApiError::conflict("This project has no folder on this machine."))?;
    let paths = tracked_files(&root.path).await?;
    let result = tokio::task::spawn_blocking(move || read_all(check, &root.path, &paths))
        .await
        .map_err(ApiError::internal)?;
    Ok(Json(result))
}

/// What git keeps: a check never looks into packages, builds or files somebody left out on purpose.
async fn tracked_files(root: &FilePath) -> Result<Vec<String>, ApiError> {
    let output = tokio::process::Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["ls-files", "-z"])
        .kill_on_drop(true)
        .output()
        .await
        .map_err(ApiError::internal)?;
    if !output.status.success() {
        return Err(ApiError::conflict(
            "The folder of this project is not a git repository.",
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout)
        .split('\0')
        .filter(|path| !path.is_empty())
        .map(str::to_string)
        .collect())
}

fn read_all(check: &Check, root: &FilePath, paths: &[String]) -> ProjectCheck {
    let mut files = Vec::new();
    let mut findings = Vec::new();
    for path in paths.iter().filter(|path| (check.reads)(path)) {
        if files.len() == MOST_FILES {
            break;
        }
        let full = root.join(path);
        // A link may lead out of the project.
        let plain = std::fs::symlink_metadata(&full)
            .is_ok_and(|meta| meta.is_file() && meta.len() <= LARGEST_FILE);
        let Some(text) = plain.then(|| std::fs::read_to_string(&full).ok()).flatten() else {
            continue;
        };
        files.push(path.clone());
        findings.extend(
            (check.run)(path, &text)
                .into_iter()
                .map(|found| ProjectFinding {
                    file: path.clone(),
                    line: found.line,
                    level: found.level,
                    message: found.message,
                }),
        );
    }
    findings.sort_by(|a, b| (a.level, &a.file, a.line).cmp(&(b.level, &b.file, b.line)));
    let total = findings.len();
    findings.truncate(MOST_FINDINGS);
    ProjectCheck {
        plugin: check.plugin.to_string(),
        files,
        findings,
        total,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_check_is_a_card_that_can_be_installed() {
        use crate::store_core::{catalog::CURATED_PLUGIN_CATALOG, connected::missing_in};
        for check in CHECKS {
            let card = CURATED_PLUGIN_CATALOG
                .iter()
                .find(|item| item.slug == check.plugin)
                .unwrap_or_else(|| panic!("{} has no card", check.plugin));
            assert_eq!(card.name, check.name);
            assert_eq!(missing_in(card), None);
        }
    }

    #[test]
    fn what_is_wrong_comes_first_and_a_link_is_not_followed() {
        let root = std::env::temp_dir().join(format!("kepler-check-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&root).expect("folder");
        std::fs::write(
            root.join("Dockerfile"),
            format!("FROM node\nENV API_TOKEN={}\nUSER node\n", "abcd".repeat(4)),
        )
        .expect("file");
        std::os::unix::fs::symlink("/etc/hostname", root.join("Dockerfile.out")).expect("link");
        let paths = ["Dockerfile", "Dockerfile.out", "README.md"].map(str::to_string);
        let result = read_all(&CHECKS[2], &root, &paths);
        std::fs::remove_dir_all(&root).expect("removed");
        assert_eq!(result.files, ["Dockerfile"]);
        let seen: Vec<_> = result
            .findings
            .iter()
            .map(|found| (found.line, found.level))
            .collect();
        assert_eq!(seen, [(2, FindingLevel::Wrong), (1, FindingLevel::Careful)]);
    }
}
