//! Repository study (R7): deterministic codebase analysis distilled into insights
//! that can be ingested into Central Brain Memory. Port of Node's
//! `brain/repoStudyEngine.ts` plus the store-catalog handlers, including the
//! optional Gemini deep pass (REST; no-op without `GEMINI_API_KEY`, as Node).

use std::collections::{BTreeMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};

use axum::{
    extract::{Path as AxumPath, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::{json, Value};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{
    api::auth::node_error,
    audit::NewAudit,
    auth::AuthContext,
    brain::plan_engine::redact_secrets,
    brain::scoped::{BrainScopeTarget, HumanMemoryDraft},
    error::ApiError,
    state::AppState,
    workspace,
};

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/v1/brain/repo-study",
            get(list_reports).post(create_report),
        )
        .route(
            "/api/v1/brain/repo-study/{report_id}/ingest",
            post(ingest_report),
        )
        .route(
            "/api/v1/brain/repo-study/{report_id}",
            axum::routing::delete(delete_report),
        )
}

async fn auth_or_node_error(
    state: &AppState,
    headers: &HeaderMap,
) -> Result<AuthContext, Response> {
    crate::api::auth::require_auth(state, headers)
        .await
        .map_err(|_| node_error(StatusCode::UNAUTHORIZED, "Authentication required"))
}

fn require_writer_node(role: crate::auth::Role, permission: &str) -> Result<(), Response> {
    if role.can_create_project() {
        Ok(())
    } else {
        Err(node_error(
            StatusCode::FORBIDDEN,
            format!("Insufficient role permissions ({permission} required)"),
        ))
    }
}

fn host_gate(message: &str) -> Result<(), Response> {
    if crate::repositories::host_workspace_allowed() {
        Ok(())
    } else {
        Err(node_error(StatusCode::FORBIDDEN, message.to_string()))
    }
}

fn s(value: Option<&Value>, max_chars: usize) -> String {
    match value.and_then(Value::as_str) {
        Some(text) => text.trim().chars().take(max_chars).collect(),
        None => String::new(),
    }
}

// ---------------------------------------------------------------------------
// Deterministic study engine (port of repoStudyEngine.ts)
// ---------------------------------------------------------------------------

const IGNORED_DIRS: &[&str] = &[
    "node_modules",
    ".git",
    "dist",
    "out",
    "build",
    ".next",
    ".playwright-cli",
    "coverage",
    ".nuxt",
    ".cache",
    ".kepler-worktrees",
    "__pycache__",
    "target",
    "vendor",
];

fn language_of(extension: &str) -> Option<&'static str> {
    match extension.to_lowercase().as_str() {
        ".ts" | ".tsx" => Some("TypeScript"),
        ".js" | ".jsx" | ".mjs" => Some("JavaScript"),
        ".py" => Some("Python"),
        ".go" => Some("Go"),
        ".rs" => Some("Rust"),
        ".java" => Some("Java"),
        ".kt" => Some("Kotlin"),
        ".rb" => Some("Ruby"),
        ".php" => Some("PHP"),
        ".cs" => Some("C#"),
        ".css" => Some("CSS"),
        ".scss" => Some("SCSS"),
        ".sql" => Some("SQL"),
        ".yml" | ".yaml" => Some("YAML"),
        ".sh" => Some("Shell"),
        _ => None,
    }
}

fn scan_files_bounded(root: &Path, max_files: usize) -> Vec<String> {
    let mut results: Vec<String> = Vec::new();
    let mut queue: VecDeque<PathBuf> = VecDeque::new();
    queue.push_back(root.to_path_buf());
    while let Some(dir) = queue.pop_front() {
        if results.len() >= max_files {
            break;
        }
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut entries: Vec<_> = entries.flatten().collect();
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            if results.len() >= max_files {
                break;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with(".env") {
                continue;
            }
            let path = entry.path();
            let is_dir = entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false);
            if is_dir {
                if IGNORED_DIRS.contains(&name.as_str()) {
                    continue;
                }
                queue.push_back(path);
            } else if entry
                .file_type()
                .map(|kind| kind.is_file())
                .unwrap_or(false)
            {
                if let Ok(relative) = path.strip_prefix(root) {
                    results.push(relative.to_string_lossy().replace('\\', "/"));
                }
            }
        }
    }
    results
}

fn safe_read_snippet(root: &Path, rel_path: &str, max_bytes: usize) -> Option<String> {
    let full = workspace::confine(root, rel_path, true)?;
    if !full.is_file() {
        return None;
    }
    let bytes = std::fs::read(&full).ok()?;
    let text = String::from_utf8_lossy(&bytes);
    Some(text.chars().take(max_bytes).collect())
}

#[derive(Debug, Clone)]
pub struct RawInsight {
    pub title: String,
    pub category: &'static str,
    pub summary: String,
    pub rule: String,
    pub evidence_paths: Vec<String>,
}

pub struct RawReport {
    pub repo_name: String,
    pub file_count: usize,
    pub languages: Vec<(String, i64)>,
    pub stack_signals: Vec<String>,
    pub insights: Vec<RawInsight>,
}

fn strip_ts_strict(raw: &str) -> bool {
    // Port of /"strict"\s*:\s*true/
    let lower = raw.to_lowercase();
    let mut from = 0;
    while let Some(pos) = lower[from..].find("\"strict\"") {
        let start = from + pos + "\"strict\"".len();
        let rest = lower[start..].trim_start();
        if let Some(rest) = rest.strip_prefix(':') {
            if rest.trim_start().starts_with("true") {
                return true;
            }
        }
        from = start;
    }
    false
}

async fn study_codebase_directory(root: &Path, repo_label: Option<&str>) -> RawReport {
    let root_buf = root.to_path_buf();
    let repo_label_owned = repo_label.map(str::to_string);
    tokio::task::spawn_blocking(move || study_blocking(&root_buf, repo_label_owned))
        .await
        .unwrap_or_else(|_error| RawReport {
            repo_name: repo_label.unwrap_or("repository").to_string(),
            file_count: 0,
            languages: Vec::new(),
            stack_signals: Vec::new(),
            insights: vec![RawInsight {
                title: format!(
                    "Security & Path Confinement Guardrail ({})",
                    repo_label.unwrap_or("repository")
                ),
                category: "security",
                summary: "Scanned 0 source files while skipping .env secrets and generated artifacts.".to_string(),
                rule: format!(
                    "Never hardcode credentials, commit .env files, or use unsanitized shell interpolation in {}. Parameterize all DB queries and confine filesystem/git operations to verified workspace roots.",
                    repo_label.unwrap_or("repository")
                ),
                evidence_paths: vec!["src".to_string()],
            }],
        })
}

fn study_blocking(root: &Path, repo_label: Option<String>) -> RawReport {
    let files = scan_files_bounded(root, 600);
    let file_set: HashSet<&str> = files.iter().map(String::as_str).collect();

    let mut lang_counts: Vec<(String, i64)> = Vec::new();
    for file in &files {
        let extension = Path::new(file)
            .extension()
            .map(|ext| format!(".{}", ext.to_string_lossy()))
            .unwrap_or_default();
        if let Some(lang) = language_of(&extension) {
            match lang_counts.iter_mut().find(|(name, _)| name == lang) {
                Some((_, count)) => *count += 1,
                None => lang_counts.push((lang.to_string(), 1)),
            }
        }
    }
    lang_counts.sort_by_key(|entry| std::cmp::Reverse(entry.1));
    let languages: Vec<(String, i64)> = lang_counts.into_iter().take(6).collect();

    let mut stack_signals: Vec<String> = Vec::new();
    let mut insights: Vec<RawInsight> = Vec::new();
    let root_basename = root
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "repository".to_string());
    let mut pkg_name = repo_label.clone().unwrap_or_else(|| root_basename.clone());

    if let Some(pkg_raw) = safe_read_snippet(root, "package.json", 12_000) {
        if let Ok(pkg) = serde_json::from_str::<Value>(&pkg_raw) {
            if repo_label.is_none() {
                if let Some(name) = pkg.get("name").and_then(Value::as_str) {
                    if !name.is_empty() {
                        pkg_name = name.to_string();
                    }
                }
            }
            let mut deps: std::collections::HashMap<String, Value> =
                std::collections::HashMap::new();
            if let Some(obj) = pkg.get("dependencies").and_then(Value::as_object) {
                deps.extend(obj.iter().map(|(k, v)| (k.clone(), v.clone())));
            }
            if let Some(obj) = pkg.get("devDependencies").and_then(Value::as_object) {
                deps.extend(obj.iter().map(|(k, v)| (k.clone(), v.clone())));
            }
            let has = |key: &str| deps.contains_key(key);
            if has("next") {
                stack_signals.push("Next.js".to_string());
            }
            if has("react") {
                stack_signals.push("React".to_string());
            }
            if has("vite") {
                stack_signals.push("Vite".to_string());
            }
            if has("express") {
                stack_signals.push("Express".to_string());
            }
            if has("electron") {
                stack_signals.push("Electron".to_string());
            }
            if has("typescript") {
                stack_signals.push("TypeScript".to_string());
            }
            if has("tailwindcss") {
                stack_signals.push("Tailwind CSS".to_string());
            }
            if has("vitest") {
                stack_signals.push("Vitest".to_string());
            } else if has("jest") {
                stack_signals.push("Jest".to_string());
            }
            if has("@google/genai") {
                stack_signals.push("Gemini SDK".to_string());
            }
            if has("prisma") {
                stack_signals.push("Prisma".to_string());
            } else if has("drizzle-orm") {
                stack_signals.push("Drizzle ORM".to_string());
            }

            let scripts: Vec<String> = pkg
                .get("scripts")
                .and_then(Value::as_object)
                .map(|scripts| {
                    scripts
                        .keys()
                        .filter(|key| {
                            let lower = key.to_lowercase();
                            ["test", "lint", "typecheck", "build", "check", "format"]
                                .iter()
                                .any(|prefix| lower.starts_with(prefix))
                        })
                        .cloned()
                        .collect()
                })
                .unwrap_or_default();
            if !scripts.is_empty() {
                insights.push(RawInsight {
                    title: format!("Verification Gate Pipeline ({pkg_name})"),
                    category: "best_practice",
                    summary: format!(
                        "Repository defines automated quality gates: {}.",
                        scripts
                            .iter()
                            .map(|script| format!("npm run {script}"))
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                    rule: format!(
                        "Before finishing any change in {pkg_name}, always run the repo verification commands ({}) and confirm zero regressions.",
                        scripts
                            .iter()
                            .take(4)
                            .map(|script| format!("npm run {script}"))
                            .collect::<Vec<_>>()
                            .join(" && ")
                    ),
                    evidence_paths: vec!["package.json".to_string()],
                });
            }
        }
    }

    let tsconfig_path = ["tsconfig.json", "tsconfig.web.json", "tsconfig.node.json"]
        .iter()
        .find(|candidate| file_set.contains(**candidate))
        .map(|candidate| candidate.to_string());
    if let Some(tsconfig_path) = tsconfig_path {
        let ts_raw = safe_read_snippet(root, &tsconfig_path, 12_000).unwrap_or_default();
        let is_strict = strip_ts_strict(&ts_raw);
        insights.push(RawInsight {
            title: format!("TypeScript Contract Discipline ({pkg_name})"),
            category: "best_practice",
            summary: if is_strict {
                format!("{tsconfig_path} enforces strict TypeScript checking across modules.")
            } else {
                format!("{tsconfig_path} found; prefer strict typing and explicit shared DTO interfaces.")
            },
            rule: format!("Maintain end-to-end TypeScript safety in {pkg_name}: avoid `any`, share API contract types cleanly, and verify with `tsc --noEmit`."),
            evidence_paths: vec![tsconfig_path],
        });
    }

    let mut top_dirs: Vec<String> = Vec::new();
    for file in &files {
        let first = file.split('/').next().unwrap_or("").to_string();
        if !first.is_empty() && !top_dirs.contains(&first) {
            top_dirs.push(first);
        }
    }
    let has_layered = files.iter().any(|f| {
        f.starts_with("src/server/")
            || f.starts_with("src/shared/")
            || f.starts_with("src/renderer/")
    });
    if has_layered {
        let layers: Vec<&str> = [
            "src/shared",
            "src/server",
            "src/renderer",
            "src/main",
            "src/preload",
        ]
        .iter()
        .filter(|layer| files.iter().any(|f| f.starts_with(&format!("{layer}/"))))
        .cloned()
        .collect();
        insights.push(RawInsight {
            title: format!("Modular Boundary Separation ({pkg_name})"),
            category: "architecture",
            summary: format!("Codebase separates concerns cleanly across {}.", layers.join(", ")),
            rule: format!("Respect module boundaries in {pkg_name}: place shared contracts in src/shared, keep privileged secrets and disk/git operations strictly in src/server, and keep UI components pure in src/renderer."),
            evidence_paths: layers.iter().take(4).map(|layer| layer.to_string()).collect(),
        });
    } else if !top_dirs.is_empty() {
        insights.push(RawInsight {
            title: format!("Top-Level Workspace Layout ({pkg_name})"),
            category: "architecture",
            summary: format!(
                "Primary repository directories: {} ({} files scanned).",
                top_dirs.iter().take(8).cloned().collect::<Vec<_>>().join(", "),
                files.len()
            ),
            rule: format!(
                "Follow existing directory conventions in {} ({}) instead of introducing duplicate parallel folder structures.",
                pkg_name,
                top_dirs.iter().take(6).cloned().collect::<Vec<_>>().join(", ")
            ),
            evidence_paths: top_dirs.iter().take(4).cloned().collect(),
        });
    }

    let test_files: Vec<&String> = files
        .iter()
        .filter(|file| {
            let lower = file.to_lowercase();
            [
                ".test.ts",
                ".test.tsx",
                ".test.js",
                ".test.jsx",
                ".spec.ts",
                ".spec.tsx",
                ".spec.js",
                ".spec.jsx",
                ".test.py",
                ".spec.py",
                ".test.go",
                ".spec.go",
            ]
            .iter()
            .any(|suffix| lower.ends_with(suffix))
        })
        .collect();
    if !test_files.is_empty() {
        stack_signals.push(format!("{} test files", test_files.len()));
        insights.push(RawInsight {
            title: format!("Automated Test Patterns ({pkg_name})"),
            category: "lesson",
            summary: format!(
                "Detected {} automated test files (e.g. {}).",
                test_files.len(),
                test_files.iter().take(3).map(|f| f.as_str()).collect::<Vec<_>>().join(", ")
            ),
            rule: format!("Mirror the existing co-located test convention in {pkg_name} by adding deterministic unit tests alongside every new pure logic module or API route."),
            evidence_paths: test_files.iter().take(4).map(|f| f.to_string()).collect(),
        });
    } else {
        insights.push(RawInsight {
            title: format!("Lesson: Add Unit Test Harness ({pkg_name})"),
            category: "lesson",
            summary: format!("No unit test files detected among {} scanned files.", files.len()),
            rule: format!("When modifying critical business logic in {pkg_name}, decouple pure functions and add focused deterministic tests to prevent regressions."),
            evidence_paths: if file_set.contains("package.json") {
                vec!["package.json".to_string()]
            } else {
                Vec::new()
            },
        });
    }

    let doc_guides: Vec<&str> = [
        "AGENTS.md",
        "CLAUDE.md",
        "CONTRIBUTING.md",
        "SECURITY.md",
        "README.md",
    ]
    .iter()
    .filter(|guide| file_set.contains(**guide))
    .cloned()
    .collect();
    if !doc_guides.is_empty() {
        let primary = doc_guides[0];
        let snippet: String = safe_read_snippet(root, primary, 1600)
            .unwrap_or_default()
            .lines()
            .map(|line| line.trim())
            .filter(|line| !line.is_empty() && !line.starts_with('#'))
            .take(3)
            .collect::<Vec<_>>()
            .join(" ")
            .chars()
            .take(240)
            .collect();
        insights.push(RawInsight {
            title: format!("Repository Conventions from {primary}"),
            category: "best_practice",
            summary: if snippet.is_empty() {
                format!("Authoritative project guidelines documented in {}.", doc_guides.join(", "))
            } else {
                snippet
            },
            rule: format!("Always honor repository conventions documented in {} before proposing architectural or workflow edits in {}.", doc_guides.join(", "), pkg_name),
            evidence_paths: doc_guides.iter().map(|guide| guide.to_string()).collect(),
        });
    }

    let has_ci = files.iter().any(|f| f.starts_with(".github/workflows/"));
    let has_docker = file_set.contains("Dockerfile") || file_set.contains("docker-compose.yml");
    if has_ci {
        stack_signals.push("GitHub Actions CI".to_string());
    }
    if has_docker {
        stack_signals.push("Docker".to_string());
    }

    insights.push(RawInsight {
        title: format!("Security & Path Confinement Guardrail ({pkg_name})"),
        category: "security",
        summary: format!("Scanned {} source files while skipping .env secrets and generated artifacts.", files.len()),
        rule: format!("Never hardcode credentials, commit .env files, or use unsanitized shell interpolation in {pkg_name}. Parameterize all DB queries and confine filesystem/git operations to verified workspace roots."),
        evidence_paths: vec![if has_ci { ".github/workflows".to_string() } else { "src".to_string() }],
    });

    // Recent git commit style via the sanitized git runner (best effort).
    if let Ok(log) = futures_block_on_git_log(root) {
        let commits: Vec<&str> = log.lines().filter(|line| !line.is_empty()).collect();
        let conventional = |message: &str| {
            let lower = message.to_lowercase();
            ["feat", "fix", "chore", "refactor", "docs", "test"]
                .iter()
                .any(|prefix| {
                    lower.starts_with(&format!("{prefix}:"))
                        || lower.starts_with(&format!("{prefix}("))
                })
        };
        if commits.iter().any(|commit| conventional(commit)) {
            stack_signals.push("Conventional Commits".to_string());
            insights.push(RawInsight {
                title: format!("Git Commit Convention ({pkg_name})"),
                category: "lesson",
                summary: format!(
                    "Recent commits follow Conventional Commits (e.g. \"{}\").",
                    commits[0].chars().take(72).collect::<String>()
                ),
                rule: format!("Format commit messages and PR titles in {pkg_name} using Conventional Commits (feat:, fix:, refactor:, test:, docs:)."),
                evidence_paths: vec![".git".to_string()],
            });
        }
    }

    let mut deduped_signals: Vec<String> = Vec::new();
    for signal in stack_signals {
        if !deduped_signals.contains(&signal) {
            deduped_signals.push(signal);
        }
    }
    RawReport {
        repo_name: pkg_name,
        file_count: files.len(),
        languages,
        stack_signals: deduped_signals,
        insights,
    }
}

fn futures_block_on_git_log(root: &Path) -> Result<String, String> {
    let mut command = std::process::Command::new("git");
    command
        .args(["log", "-n", "5", "--pretty=format:%s"])
        .current_dir(root);
    command.env_clear();
    match std::env::var("PATH") {
        Ok(path) if !path.is_empty() => {
            command.env("PATH", path);
        }
        _ => {
            command.env("PATH", "/usr/local/bin:/usr/bin:/bin");
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        command.env("HOME", home);
    }
    command.env("LANG", "C");
    command.env("GIT_TERMINAL_PROMPT", "0");
    let output = command.output().map_err(|error| error.to_string())?;
    if !output.status.success() {
        return Err("git log failed".to_string());
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

#[derive(Debug, Clone, Serialize, serde::Deserialize, ToSchema)]
pub struct RepoStudyInsightRecord {
    pub id: String,
    pub category: String,
    pub title: String,
    pub detail: String,
    #[serde(rename = "evidencePaths")]
    pub evidence_paths: Vec<String>,
    pub confidence: f64,
    #[serde(rename = "ingestedMemoryId", skip_serializing_if = "Option::is_none")]
    pub ingested_memory_id: Option<Uuid>,
}

#[derive(Debug, Clone, Serialize, serde::Deserialize, ToSchema)]
pub struct RepoStudyReportRecord {
    pub id: String,
    #[serde(rename = "projectId", skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    #[serde(rename = "repositoryId", skip_serializing_if = "Option::is_none")]
    pub repository_id: Option<String>,
    #[serde(rename = "repoLabel")]
    pub repo_label: String,
    #[serde(rename = "sourceUrl", skip_serializing_if = "Option::is_none")]
    pub source_url: Option<String>,
    #[serde(rename = "rootDir")]
    pub root_dir: String,
    #[serde(rename = "scannedFiles")]
    pub scanned_files: i64,
    pub languages: BTreeMap<String, i64>,
    #[serde(rename = "stackSignals")]
    pub stack_signals: Vec<String>,
    pub insights: Vec<RepoStudyInsightRecord>,
    #[serde(rename = "aiSummary", skip_serializing_if = "Option::is_none")]
    pub ai_summary: Option<String>,
    #[serde(rename = "createdAt")]
    pub created_at: DateTime<Utc>,
    #[serde(rename = "createdBy")]
    pub created_by: String,
}

fn memory_type_for_category(category: &str) -> &'static str {
    match category {
        "best_practice" => "best_practice",
        "lesson" => "lesson_learned",
        "security" => "security_guardrail",
        _ => "architecture",
    }
}

fn dedupe_insights<'a>(
    insights: impl Iterator<Item = &'a RepoStudyInsightRecord>,
    existing_titles: &HashSet<String>,
) -> Vec<&'a RepoStudyInsightRecord> {
    let mut seen: HashSet<String> = existing_titles
        .iter()
        .map(|title| title.trim().to_lowercase())
        .collect();
    let mut out = Vec::new();
    for insight in insights {
        let key = insight.title.trim().to_lowercase();
        if key.is_empty() || seen.contains(&key) {
            continue;
        }
        seen.insert(key);
        out.push(insight);
    }
    out
}

async fn run_deep_study(
    repo_label: &str,
    languages: &BTreeMap<String, i64>,
    stack_signals: &[String],
    deterministic: &[RepoStudyInsightRecord],
) -> (Option<String>, Vec<RepoStudyInsightRecord>) {
    let api_key = match std::env::var("GEMINI_API_KEY") {
        Ok(value) if !value.trim().is_empty() => value.trim().to_string(),
        _ => return (None, Vec::new()),
    };
    let language_json = serde_json::to_string(languages).unwrap_or_default();
    let mut prompt_lines = vec![
        format!("You are a Principal Software Architect analyzing repository \"{repo_label}\"."),
        format!("Detected languages (file counts): {language_json}"),
        format!(
            "Detected stack signals: {}",
            if stack_signals.is_empty() {
                "none".to_string()
            } else {
                stack_signals.join(", ")
            }
        ),
        "Existing deterministic findings:".to_string(),
    ];
    for insight in deterministic {
        prompt_lines.push(format!(
            "- [{}] {}: {}",
            insight.category, insight.title, insight.detail
        ));
    }
    prompt_lines.push(String::new());
    prompt_lines.push("Return strictly valid JSON with shape:".to_string());
    prompt_lines.push("{".to_string());
    prompt_lines.push(
        "  \"summary\": \"2-sentence crisp architectural assessment for developers\",".to_string(),
    );
    prompt_lines.push("  \"insights\": [".to_string());
    prompt_lines.push("    { \"category\": \"best_practice\" | \"architecture\" | \"lesson\" | \"security\", \"title\": \"concise rule title\", \"detail\": \"actionable engineering rule or lesson learned\" }".to_string());
    prompt_lines.push("  ]".to_string());
    prompt_lines.push("}".to_string());
    prompt_lines.push("Provide 3 high-signal, non-redundant developer best practices or lessons tailored to this stack.".to_string());
    let prompt = prompt_lines.join("\n");

    let client = match reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(60))
        .build()
    {
        Ok(client) => client,
        Err(_) => return (None, Vec::new()),
    };
    let response = client
        .post("https://generativelanguage.googleapis.com/v1beta/models/gemini-4-hydrogen:generateContent")
        .header("x-goog-api-key", &api_key)
        .header("User-Agent", "aistudio-build")
        .json(&json!({
            "contents": [{ "parts": [{ "text": prompt }] }],
            "generationConfig": { "responseMimeType": "application/json" },
        }))
        .send()
        .await;
    let Ok(response) = response else {
        return (None, Vec::new());
    };
    if !response.status().is_success() {
        return (None, Vec::new());
    }
    let Ok(payload) = response.json::<Value>().await else {
        return (None, Vec::new());
    };
    let raw_text = payload
        .get("candidates")
        .and_then(Value::as_array)
        .and_then(|items| items.first())
        .and_then(|candidate| candidate.get("content"))
        .and_then(|content| content.get("parts"))
        .and_then(Value::as_array)
        .and_then(|parts| parts.first())
        .and_then(|part| part.get("text"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    if raw_text.is_empty() {
        return (None, Vec::new());
    }
    let Ok(parsed) = serde_json::from_str::<Value>(&raw_text) else {
        return (None, Vec::new());
    };
    let mut extras: Vec<RepoStudyInsightRecord> = Vec::new();
    if let Some(items) = parsed.get("insights").and_then(Value::as_array) {
        for item in items.iter().take(5) {
            let title: String = item
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .chars()
                .take(160)
                .collect();
            let detail: String = item
                .get("detail")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .chars()
                .take(900)
                .collect();
            if title.chars().count() < 4 || detail.chars().count() < 8 {
                continue;
            }
            let category = match item.get("category").and_then(Value::as_str) {
                Some(value @ ("best_practice" | "architecture" | "lesson" | "security")) => {
                    value.to_string()
                }
                _ => "best_practice".to_string(),
            };
            extras.push(RepoStudyInsightRecord {
                id: format!(
                    "ins-{}",
                    Uuid::new_v4()
                        .simple()
                        .to_string()
                        .chars()
                        .take(8)
                        .collect::<String>()
                ),
                category,
                title,
                detail,
                evidence_paths: Vec::new(),
                confidence: 0.85,
                ingested_memory_id: None,
            });
        }
    }
    let summary = parsed
        .get("summary")
        .and_then(Value::as_str)
        .map(|text| text.trim().chars().take(600).collect::<String>())
        .filter(|text| !text.is_empty());
    (summary, extras)
}

async fn insert_report(
    state: &AppState,
    organization_id: Uuid,
    report: &RepoStudyReportRecord,
) -> anyhow::Result<()> {
    let document = serde_json::to_value(report)?;
    sqlx::query(
        "INSERT INTO repo_study_reports (organization_id, id, project_id, repository_id, document, created_at) \
         VALUES ($1, $2, $3, $4, $5, $6) \
         ON CONFLICT (organization_id, id) DO UPDATE SET document = EXCLUDED.document",
    )
    .bind(organization_id)
    .bind(&report.id)
    .bind(
        report
            .project_id
            .as_deref()
            .and_then(|raw| raw.parse::<Uuid>().ok()),
    )
    .bind(
        report
            .repository_id
            .as_deref()
            .and_then(|raw| raw.parse::<Uuid>().ok()),
    )
    .bind(document)
    .bind(report.created_at)
    .execute(&state.db)
    .await?;
    // Node caps the in-memory list at 10 reports.
    sqlx::query(
        "DELETE FROM repo_study_reports WHERE organization_id = $1 AND id NOT IN \
            (SELECT id FROM repo_study_reports WHERE organization_id = $1 \
             ORDER BY created_at DESC LIMIT 10)",
    )
    .bind(organization_id)
    .execute(&state.db)
    .await?;
    Ok(())
}

async fn load_report(
    state: &AppState,
    organization_id: Uuid,
    visible: Option<Vec<Uuid>>,
    report_id: &str,
) -> anyhow::Result<Option<RepoStudyReportRecord>> {
    let row: Option<Value> = sqlx::query_scalar(
        "SELECT document FROM repo_study_reports WHERE organization_id = $1 AND id = $2 \
         AND ($3::uuid[] IS NULL OR project_id IS NULL OR project_id = ANY($3))",
    )
    .bind(organization_id)
    .bind(report_id)
    .bind(visible)
    .fetch_optional(&state.db)
    .await?;
    match row {
        Some(document) => Ok(serde_json::from_value(document).ok()),
        None => Ok(None),
    }
}

async fn ingest_insights(
    state: &AppState,
    context: &AuthContext,
    report: &mut RepoStudyReportRecord,
    candidates: Vec<RepoStudyInsightRecord>,
) -> Vec<crate::brain::memory::MemoryEntryRecord> {
    let org = context.organization.id;
    let existing_titles: HashSet<String> = state
        .scoped_brain
        .list_human_memories(org, true)
        .await
        .unwrap_or_default()
        .iter()
        .map(|row| row.title.clone())
        .collect();
    let unique: Vec<&RepoStudyInsightRecord> = dedupe_insights(candidates.iter(), &existing_titles);
    let project_uuid = report
        .project_id
        .as_deref()
        .and_then(|raw| raw.parse::<Uuid>().ok());
    let repository_uuid = report
        .repository_id
        .as_deref()
        .and_then(|raw| raw.parse::<Uuid>().ok());
    let target = match project_uuid {
        Some(pid) => BrainScopeTarget {
            scope: "project".to_string(),
            owner_user_id: None,
            team_id: None,
            project_id: Some(pid),
            agent_id: None,
        },
        None => BrainScopeTarget {
            scope: "organization".to_string(),
            owner_user_id: None,
            team_id: None,
            project_id: None,
            agent_id: None,
        },
    };
    let mut ingested: Vec<crate::brain::memory::MemoryEntryRecord> = Vec::new();
    for insight in unique {
        let content = if insight.evidence_paths.is_empty() {
            redact_secrets(&insight.detail)
        } else {
            redact_secrets(&format!(
                "{}\nEvidence: {}",
                insight.detail,
                insight.evidence_paths.join(", ")
            ))
        };
        let vertical = insight
            .evidence_paths
            .first()
            .map(|_| match insight.category.as_str() {
                "security" => "v04-security",
                "architecture" => "v01-architecture",
                _ => "v11-documentation",
            })
            .map(str::to_string);
        let created = state
            .scoped_brain
            .create_human_memory(
                org,
                &target,
                HumanMemoryDraft {
                    kind: "context".to_string(),
                    memory_type: memory_type_for_category(&insight.category).to_string(),
                    title: insight.title.clone(),
                    content,
                    repository_id: if project_uuid.is_some() {
                        repository_uuid
                    } else {
                        None
                    },
                    vertical,
                    source: format!("repo_study:{}", report.repo_label),
                    author_name: context.user.email.clone(),
                    confidence: insight.confidence,
                    evidence_refs: insight.evidence_paths.clone(),
                    approved_decision: false,
                    fact_type: "world".to_string(),
                    actor_id: context.user.id,
                },
            )
            .await;
        if let Ok(row) = created {
            let record = crate::brain::memory::MemoryEntryRecord::from(row);
            if let Some(slot) = report
                .insights
                .iter_mut()
                .find(|item| item.id == insight.id)
            {
                slot.ingested_memory_id = Some(record.id);
            }
            ingested.push(record);
        }
    }
    ingested
}

#[derive(Debug, Serialize, ToSchema)]
pub struct RepoStudyListResponse {
    pub reports: Vec<RepoStudyReportRecord>,
}

#[utoipa::path(
    get,
    path = "/api/v1/brain/repo-study",
    tag = "brain",
    responses(
        (status = 200, description = "Repo study reports", body = RepoStudyListResponse),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn list_reports(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    let visible = match crate::api::guards::visible_projects(&state, &context).await {
        Ok(visible) => visible,
        Err(error) => return error.into_response(),
    };
    let rows: Vec<Value> = sqlx::query_scalar(
        "SELECT document FROM repo_study_reports WHERE organization_id = $1 AND ($2::uuid[] IS NULL OR project_id IS NULL OR project_id = ANY($2)) \
         ORDER BY created_at DESC LIMIT 10",
    )
    .bind(context.organization.id)
    .bind(visible.ids())
    .fetch_all(&state.db)
    .await
    .unwrap_or_default();
    let reports: Vec<RepoStudyReportRecord> = rows
        .into_iter()
        .filter_map(|document| serde_json::from_value(document).ok())
        .collect();
    Json(RepoStudyListResponse { reports }).into_response()
}

#[derive(Debug, Serialize, ToSchema)]
pub struct CreateRepoStudyResponse {
    pub report: RepoStudyReportRecord,
    #[serde(rename = "ingestedMemories")]
    pub ingested_memories: Vec<crate::brain::memory::MemoryEntryRecord>,
}

#[utoipa::path(
    post,
    path = "/api/v1/brain/repo-study",
    tag = "brain",
    request_body(content = serde_json::Value, description = "Fields: `projectId`, `repositoryId`, `githubUrl`, `autoIngestToBrain`, `deepAiAnalysis`."),
    responses(
        (status = 201, description = "Repo studied", body = CreateRepoStudyResponse),
        (status = 400, description = "Validation error", body = crate::api::auth::NodeErrorBody),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "Repository not found", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn create_report(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = require_writer_node(context.role, "docs:write") {
        return response;
    }
    let org = context.organization.id;
    let project_raw = {
        let text = s(body.get("projectId"), 64);
        if text.is_empty() {
            None
        } else {
            Some(text)
        }
    };
    let repository_raw = {
        let text = s(body.get("repositoryId"), 64);
        if text.is_empty() {
            None
        } else {
            Some(text)
        }
    };
    let github_url = {
        let text = s(body.get("githubUrl"), 260);
        if text.is_empty() {
            None
        } else {
            Some(text)
        }
    };
    let auto_ingest = body
        .get("autoIngestToBrain")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let deep = body
        .get("deepAiAnalysis")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    let project_uuid = project_raw
        .as_deref()
        .and_then(|raw| raw.parse::<Uuid>().ok());
    if !crate::governance::can_access_project_id(&state, &context, project_uuid).await {
        return node_error(StatusCode::NOT_FOUND, "Project not found");
    }
    let visible = match crate::api::guards::visible_projects(&state, &context).await {
        Ok(visible) => visible,
        Err(error) => return error.into_response(),
    };

    let target_dir: PathBuf;
    let repo_label: String;
    let mut resolved_repo_id: Option<String> = repository_raw.clone();
    let mut source_url: Option<String> = github_url.clone();
    let mut resolved_project_uuid: Option<Uuid> = project_uuid;

    if let Some(url) = &github_url {
        if let Err(response) =
            host_gate("Cloning repositories is disabled on this server instance.")
        {
            return response;
        }
        let checked = match workspace::validate_git_clone_url(url) {
            Ok(checked) => checked,
            Err(message) => return node_error(StatusCode::BAD_REQUEST, message),
        };
        let base = match workspace::clones_root() {
            Ok(base) => base,
            Err(message) => return node_error(StatusCode::BAD_REQUEST, message),
        };
        let folder: String = format!("{}--{}", checked.owner, checked.repo_name)
            .chars()
            .map(|ch| {
                if ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-') {
                    ch
                } else {
                    '-'
                }
            })
            .collect();
        let target = base.join(&folder);
        if !target.starts_with(&base) || target == base {
            return node_error(
                StatusCode::BAD_REQUEST,
                "Clone destination escaped confined workspace root.",
            );
        }
        if !target.exists() {
            let target_text = target.display().to_string();
            if let Err(error) = workspace::git_output(
                &base,
                &[
                    "clone",
                    "--depth",
                    "1",
                    "--",
                    &checked.clone_url,
                    &target_text,
                ],
                45,
            )
            .await
            {
                return node_error(
                    StatusCode::BAD_REQUEST,
                    error.chars().take(240).collect::<String>(),
                );
            }
        }
        let branch = workspace::git_output(&target, &["rev-parse", "--abbrev-ref", "HEAD"], 3)
            .await
            .unwrap_or_else(|_| "main".to_string());
        let default_branch = branch.trim().to_string();
        target_dir = target.clone();
        repo_label = checked.full_name.clone();
        source_url = Some(format!("https://github.com/{}", checked.full_name));

        // Attach to the requested project, else the org's first project (Node order).
        let attach_project: Option<(Uuid, String)> = match project_uuid {
            Some(pid) => sqlx::query_as::<_, (Uuid, String)>(
                "SELECT id, key FROM projects WHERE organization_id = $1 AND id = $2",
            )
            .bind(org)
            .bind(pid)
            .fetch_optional(&state.db)
            .await
            .unwrap_or(None),
            None => sqlx::query_as::<_, (Uuid, String)>(
                "SELECT id, key FROM projects WHERE organization_id = $1 AND ($2::uuid[] IS NULL OR id = ANY($2)) ORDER BY created_at ASC LIMIT 1",
            )
            .bind(org)
            .bind(visible.ids())
            .fetch_optional(&state.db)
            .await
            .unwrap_or(None),
        };
        if let Some((attach_pid, project_key)) = attach_project {
            let target_text = target.display().to_string();
            let existing: Option<Uuid> = sqlx::query_scalar(
                "SELECT id FROM repositories WHERE organization_id = $1 AND project_id = $2 \
                 AND (local_path = $3 OR full_name = $4) ORDER BY created_at DESC LIMIT 1",
            )
            .bind(org)
            .bind(attach_pid)
            .bind(&target_text)
            .bind(&checked.full_name)
            .fetch_optional(&state.db)
            .await
            .unwrap_or(None);
            let repo_uuid = match existing {
                Some(id) => id,
                None => {
                    let new_id = Uuid::new_v4();
                    let _ = sqlx::query(
                        "INSERT INTO repositories \
                            (id, organization_id, project_id, provider, owner, name, full_name, \
                             default_branch, visibility, url, local_path, sync_status, last_synced_at) \
                         VALUES ($1, $2, $3, 'github', $4, $5, $6, $7, 'public', $8, $9, 'synced', now()) \
                         ON CONFLICT (organization_id, lower(full_name)) DO NOTHING",
                    )
                    .bind(new_id)
                    .bind(org)
                    .bind(attach_pid)
                    .bind(&checked.owner)
                    .bind(&checked.repo_name)
                    .bind(&checked.full_name)
                    .bind(if default_branch.is_empty() {
                        "main".to_string()
                    } else {
                        default_branch.clone()
                    })
                    .bind(format!("https://github.com/{}", checked.full_name))
                    .bind(&target_text)
                    .execute(&state.db)
                    .await;
                    new_id
                }
            };
            resolved_repo_id = Some(repo_uuid.to_string());
            resolved_project_uuid = Some(attach_pid);
            let _ = project_key;
        }
    } else if let Some(raw_repo) = &repository_raw {
        let repo_uuid = raw_repo.parse::<Uuid>().ok();
        let repo_row: Option<(Option<String>, String, String)> = match repo_uuid {
            Some(uuid) => sqlx::query_as(
                "SELECT local_path, full_name, url FROM repositories \
                 WHERE organization_id = $1 AND id = $2 AND ($3::uuid[] IS NULL OR project_id IS NULL OR project_id = ANY($3))",
            )
            .bind(org)
            .bind(uuid)
            .bind(visible.ids())
            .fetch_optional(&state.db)
            .await
            .unwrap_or(None),
            None => None,
        };
        let Some((local_path, full_name, url)) = repo_row else {
            return node_error(StatusCode::NOT_FOUND, "Selected repository not found");
        };
        if let Some(path) = &local_path {
            if Path::new(path).exists() {
                target_dir = PathBuf::from(path);
                repo_label = full_name;
                source_url = Some(url);
            } else if crate::repositories::host_workspace_allowed() {
                target_dir = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
                repo_label = if full_name.is_empty() {
                    target_dir
                        .file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_else(|| "repository".to_string())
                } else {
                    full_name
                };
            } else {
                return node_error(
                    StatusCode::BAD_REQUEST,
                    "Selected repository has no local checkout available to study.",
                );
            }
        } else if crate::repositories::host_workspace_allowed() {
            target_dir = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
            repo_label = full_name;
        } else {
            return node_error(
                StatusCode::BAD_REQUEST,
                "Selected repository has no local checkout available to study.",
            );
        }
    } else {
        let attached: Option<(Uuid, String, String, String)> = sqlx::query_as(
            "SELECT id, local_path, full_name, url FROM repositories \
             WHERE organization_id = $1 AND local_path IS NOT NULL \
               AND ($2::uuid IS NULL OR project_id = $2) \
               AND ($3::uuid[] IS NULL OR project_id IS NULL OR project_id = ANY($3)) \
             ORDER BY created_at DESC LIMIT 1",
        )
        .bind(org)
        .bind(project_uuid)
        .bind(visible.ids())
        .fetch_optional(&state.db)
        .await
        .unwrap_or(None);
        let attached = attached.filter(|(_, path, _, _)| Path::new(path).exists());
        if let Some((repo_uuid, path, full_name, url)) = attached {
            target_dir = PathBuf::from(path);
            repo_label = full_name;
            resolved_repo_id = Some(repo_uuid.to_string());
            source_url = Some(url);
        } else if crate::repositories::host_workspace_allowed() {
            target_dir = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
            repo_label = target_dir
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| "local/workspace".to_string());
        } else {
            return node_error(
                StatusCode::BAD_REQUEST,
                "Attach a workspace repository or provide a GitHub URL to study.",
            );
        }
    }

    let raw_report = study_codebase_directory(&target_dir, Some(&repo_label)).await;
    let language_map: BTreeMap<String, i64> = raw_report
        .languages
        .iter()
        .map(|(language, files)| (language.clone(), *files))
        .collect();
    let mut insights: Vec<RepoStudyInsightRecord> = raw_report
        .insights
        .iter()
        .map(|insight| RepoStudyInsightRecord {
            id: format!(
                "ins-{}",
                Uuid::new_v4()
                    .simple()
                    .to_string()
                    .chars()
                    .take(8)
                    .collect::<String>()
            ),
            category: insight.category.to_string(),
            title: insight.title.clone(),
            detail: if insight.rule.is_empty() {
                insight.summary.clone()
            } else {
                format!("{} — {}", insight.summary, insight.rule)
            },
            evidence_paths: insight.evidence_paths.clone(),
            confidence: 0.9,
            ingested_memory_id: None,
        })
        .collect();

    let mut ai_summary: Option<String> = None;
    if deep {
        let (summary, extras) = run_deep_study(
            &raw_report.repo_name,
            &language_map,
            &raw_report.stack_signals,
            &insights,
        )
        .await;
        ai_summary = summary;
        let existing: HashSet<String> = insights
            .iter()
            .map(|insight| insight.title.to_lowercase())
            .collect();
        for extra in extras {
            if !existing.contains(&extra.title.to_lowercase()) {
                insights.push(extra);
            }
        }
    }

    let now = Utc::now();
    let root_dir = target_dir
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut report = RepoStudyReportRecord {
        id: format!(
            "study-{}",
            Uuid::new_v4()
                .simple()
                .to_string()
                .chars()
                .take(8)
                .collect::<String>()
        ),
        project_id: project_raw
            .clone()
            .or_else(|| resolved_project_uuid.map(|id| id.to_string())),
        repository_id: resolved_repo_id.clone(),
        repo_label: raw_report.repo_name.clone(),
        source_url,
        root_dir,
        scanned_files: raw_report.file_count as i64,
        languages: language_map,
        stack_signals: raw_report.stack_signals.clone(),
        insights,
        ai_summary,
        created_at: now,
        created_by: context.user.email.clone(),
    };

    let mut ingested_memories: Vec<crate::brain::memory::MemoryEntryRecord> = Vec::new();
    if auto_ingest {
        let candidates: Vec<RepoStudyInsightRecord> = report
            .insights
            .iter()
            .filter(|insight| insight.ingested_memory_id.is_none())
            .cloned()
            .collect();
        // Keep the report's project/repo ids aligned with the ingest mapping.
        if report.project_id.is_none() {
            report.project_id = project_raw.clone();
        }
        ingested_memories = ingest_insights(&state, &context, &mut report, candidates).await;
    }

    if let Err(error) = insert_report(&state, org, &report).await {
        return ApiError::internal(error).into_response();
    }
    let ingested_count = ingested_memories.len();
    crate::audit::audit_best_effort(
        &state.db,
        org,
        NewAudit {
            actor_user_id: Some(context.user.id),
            actor_email: context.user.email.clone(),
            actor_role: context.role.as_str().to_string(),
            action: "brain:repo_study".to_string(),
            resource_type: "repo_study".to_string(),
            resource_id: Some(report.id.clone()),
            outcome: "success",
            details: format!(
                "Studied \"{}\" ({} files, {} insights, {} ingested to Brain)",
                report.repo_label,
                report.scanned_files,
                report.insights.len(),
                ingested_count
            ),
        },
    )
    .await;
    (
        StatusCode::CREATED,
        Json(CreateRepoStudyResponse {
            report,
            ingested_memories,
        }),
    )
        .into_response()
}

#[derive(Debug, Serialize, ToSchema)]
pub struct IngestRepoStudyResponse {
    pub report: RepoStudyReportRecord,
    #[serde(rename = "ingestedMemories")]
    pub ingested_memories: Vec<crate::brain::memory::MemoryEntryRecord>,
}

#[utoipa::path(
    post,
    path = "/api/v1/brain/repo-study/{report_id}/ingest",
    tag = "brain",
    params(("report_id" = String, Path, description = "Repo study report identifier")),
    request_body(content = serde_json::Value, description = "Fields: `insightIds`."),
    responses(
        (status = 200, description = "Insights ingested", body = IngestRepoStudyResponse),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "Report not found", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn ingest_report(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(report_id): AxumPath<String>,
    Json(body): Json<Value>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = require_writer_node(context.role, "docs:write") {
        return response;
    }
    let org = context.organization.id;
    let report_id = report_id.trim().chars().take(80).collect::<String>();
    let visible = match crate::api::guards::visible_projects(&state, &context).await {
        Ok(visible) => visible,
        Err(error) => return error.into_response(),
    };
    let mut report = match load_report(&state, org, visible.ids(), &report_id).await {
        Ok(report) => report,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let Some(report) = report.as_mut() else {
        return node_error(StatusCode::NOT_FOUND, "Repo study report not found");
    };
    let selected: Option<HashSet<String>> =
        body.get("insightIds")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(Value::as_str)
                    .map(|text| text.trim().chars().take(80).collect::<String>())
                    .filter(|text| !text.is_empty())
                    .take(40)
                    .collect()
            });
    let candidates: Vec<RepoStudyInsightRecord> = report
        .insights
        .iter()
        .filter(|insight| {
            insight.ingested_memory_id.is_none()
                && selected
                    .as_ref()
                    .map(|ids| ids.contains(&insight.id))
                    .unwrap_or(true)
        })
        .cloned()
        .collect();
    let ingested = ingest_insights(&state, &context, report, candidates).await;
    if let Err(error) = insert_report(&state, org, report).await {
        return ApiError::internal(error).into_response();
    }
    let ingested_count = ingested.len();
    crate::audit::audit_best_effort(
        &state.db,
        org,
        NewAudit {
            actor_user_id: Some(context.user.id),
            actor_email: context.user.email.clone(),
            actor_role: context.role.as_str().to_string(),
            action: "brain:repo_study_ingest".to_string(),
            resource_type: "repo_study".to_string(),
            resource_id: Some(report.id.clone()),
            outcome: "success",
            details: format!(
                "Ingested {ingested_count} insight(s) from \"{}\" into Central Brain Memory",
                report.repo_label
            ),
        },
    )
    .await;
    Json(IngestRepoStudyResponse {
        report: report.clone(),
        ingested_memories: ingested,
    })
    .into_response()
}

#[utoipa::path(
    delete,
    path = "/api/v1/brain/repo-study/{report_id}",
    tag = "brain",
    params(("report_id" = String, Path, description = "Repo study report identifier")),
    responses(
        (status = 200, description = "Report deleted", body = crate::api::auth::OkResponse),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "Report not found", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn delete_report(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(report_id): AxumPath<String>,
) -> Response {
    let context = match auth_or_node_error(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = require_writer_node(context.role, "docs:write") {
        return response;
    }
    let report_id = report_id.trim().chars().take(80).collect::<String>();
    let visible = match crate::api::guards::visible_projects(&state, &context).await {
        Ok(visible) => visible,
        Err(error) => return error.into_response(),
    };
    let deleted =
        sqlx::query("DELETE FROM repo_study_reports WHERE organization_id = $1 AND id = $2 AND ($3::uuid[] IS NULL OR project_id IS NULL OR project_id = ANY($3))")
            .bind(context.organization.id)
            .bind(&report_id)
            .bind(visible.ids())
            .execute(&state.db)
            .await;
    match deleted {
        Ok(result) if result.rows_affected() > 0 => {
            Json(crate::api::auth::OkResponse { ok: true }).into_response()
        }
        Ok(_) => node_error(StatusCode::NOT_FOUND, "Repo study report not found"),
        Err(error) => ApiError::internal(error).into_response(),
    }
}
