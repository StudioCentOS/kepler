//! The library: the skills and the prompts a person keeps as files, in one folder of this machine.
//!
//! The files are the only copy. The coding tools of the machine read the same folder, so a skill written
//! here works there at once, and one written there shows here. `KEPLER_LIBRARY_DIR` names the folder
//! (`skills/NAME/SKILL.md` and `prompts/**/NAME.md`); `KEPLER_PROMPTS_DIR` can keep the prompts
//! elsewhere. Without it there is no library: a shared server never shows its disk to who signs up.

use std::path::{Path, PathBuf};

use axum::{
    extract::{Query, State},
    http::HeaderMap,
    routing::{get, post},
    Json, Router,
};
use chrono::{DateTime, Utc};
use kepler_skills_engine::{parse_skill_markdown, ReviewStatus, SkillProvenance, SkillRecord};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use utoipa::{IntoParams, ToSchema};

use crate::api::guards;
use crate::auth::Role;
use crate::error::ApiError;
use crate::orchestrator::chat::model::{self, ModelConfig};
use crate::orchestrator::chat::ChatMessage;
use crate::state::AppState;

const MAX_TEXT: usize = 200_000;
/// How deep prompts are filed: `video/launch/teaser` is as far as it goes.
const PROMPT_DEPTH: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum LibraryKind {
    Skill,
    Prompt,
}

/// One file of the library, without its text.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct LibraryEntry {
    pub kind: LibraryKind,
    /// Its place in the folder: `rust`, or `video/teaser`.
    pub id: String,
    pub name: String,
    pub description: String,
    /// A skill only a person starts, by its name.
    pub by_hand: bool,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct LibraryResponse {
    pub entries: Vec<LibraryEntry>,
}

/// One file with its text.
#[derive(Debug, Serialize, ToSchema)]
pub struct LibraryDocument {
    #[serde(flatten)]
    pub entry: LibraryEntry,
    pub text: String,
    /// Names this text: a save sends it back, so it never covers a change made elsewhere.
    pub revision: String,
}

#[derive(Debug, Deserialize, IntoParams, ToSchema)]
pub struct LibraryRef {
    pub kind: LibraryKind,
    pub id: String,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct SaveLibraryPayload {
    pub kind: LibraryKind,
    pub id: String,
    pub text: String,
    /// The text this one replaces. Absent for a new file, which never covers one that exists.
    pub revision: Option<String>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct DraftPayload {
    pub kind: LibraryKind,
    /// What it is for, in the words of the person.
    pub ask: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct DraftResponse {
    pub id: String,
    pub text: String,
}

/// Where the files are.
#[derive(Debug, Clone)]
pub struct Library {
    root: PathBuf,
    prompts: PathBuf,
}

impl Library {
    pub fn from_env() -> Option<Self> {
        let named = |name: &str| {
            std::env::var_os(name)
                .filter(|dir| !dir.is_empty())
                .map(PathBuf::from)
        };
        let root = named("KEPLER_LIBRARY_DIR")?;
        let prompts = named("KEPLER_PROMPTS_DIR").unwrap_or_else(|| root.join("prompts"));
        Some(Self { root, prompts })
    }

    pub fn at(root: PathBuf) -> Self {
        let prompts = root.join("prompts");
        Self { root, prompts }
    }

    /// The file of an id, or `None` when the id could leave the folder.
    fn file(&self, kind: LibraryKind, id: &str) -> Option<PathBuf> {
        let parts: Vec<&str> = id.split('/').collect();
        let plain = |part: &&str| {
            !part.is_empty()
                && part.len() <= 80
                && !part.starts_with('.')
                && part
                    .chars()
                    .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.' | ' '))
        };
        if !parts.iter().all(plain) {
            return None;
        }
        match kind {
            LibraryKind::Skill if parts.len() == 1 => {
                Some(self.root.join("skills").join(id).join("SKILL.md"))
            }
            LibraryKind::Prompt if parts.len() <= PROMPT_DEPTH => {
                Some(self.prompts.join(format!("{id}.md")))
            }
            _ => None,
        }
    }

    pub fn entries(&self) -> Vec<LibraryEntry> {
        let mut found: Vec<LibraryEntry> = names(&self.root.join("skills"))
            .into_iter()
            .filter_map(|id| self.read(LibraryKind::Skill, &id))
            .map(|document| document.entry)
            .collect();
        let mut prompts = Vec::new();
        prompt_ids(&self.prompts, "", 1, &mut prompts);
        found.extend(
            prompts
                .into_iter()
                .filter_map(|id| self.read(LibraryKind::Prompt, &id))
                .map(|document| document.entry),
        );
        found
    }

    pub fn read(&self, kind: LibraryKind, id: &str) -> Option<LibraryDocument> {
        let path = self.file(kind, id)?;
        let text = std::fs::read_to_string(&path).ok()?;
        let updated_at = std::fs::metadata(&path)
            .and_then(|meta| meta.modified())
            .map_or_else(|_| Utc::now(), DateTime::from);
        let last = id.rsplit('/').next().unwrap_or(id).to_string();
        let (name, description, by_hand) = match kind {
            LibraryKind::Skill => parse_skill_markdown(&text, SkillProvenance::default())
                .map(|skill| {
                    (
                        skill.name,
                        folded(&text).unwrap_or(skill.description),
                        !skill.model_invocable,
                    )
                })
                .unwrap_or((last, String::new(), false)),
            LibraryKind::Prompt => (last, first_line(&text), false),
        };
        Some(LibraryDocument {
            entry: LibraryEntry {
                kind,
                id: id.to_string(),
                name,
                description,
                by_hand,
                updated_at,
            },
            revision: revision(&text),
            text,
        })
    }

    pub fn save(&self, payload: &SaveLibraryPayload) -> Result<LibraryDocument, ApiError> {
        let path = self
            .file(payload.kind, &payload.id)
            .ok_or_else(|| ApiError::validation("Use letters, numbers and dashes in the name."))?;
        if payload.text.trim().is_empty() || payload.text.len() > MAX_TEXT {
            return Err(ApiError::validation(
                "Write something, up to 200,000 characters.",
            ));
        }
        if payload.kind == LibraryKind::Skill {
            let skill =
                parse_skill_markdown(&payload.text, SkillProvenance::default()).map_err(|_| {
                    ApiError::validation("A skill starts with its name and when to use it.")
                })?;
            if skill.description.is_empty() {
                return Err(ApiError::validation(
                    "Say when the skill is used: agents choose it by that line.",
                ));
            }
        }
        let there = std::fs::read_to_string(&path).ok();
        match (&there, &payload.revision) {
            (Some(_), None) => {
                return Err(ApiError::conflict("There is already one with this name."))
            }
            (Some(text), Some(seen)) if revision(text) != *seen => {
                return Err(ApiError::conflict(
                    "It changed somewhere else since you opened it. Open it again.",
                ));
            }
            (None, Some(_)) => return Err(ApiError::conflict("It is not there any more.")),
            _ => {}
        }
        write(&path, &payload.text).map_err(ApiError::internal)?;
        self.read(payload.kind, &payload.id)
            .ok_or_else(|| ApiError::not_found("It was not saved."))
    }

    /// Where a deleted file waits: beside the library, never inside what the tools read.
    fn trashed(&self, kind: LibraryKind, id: &str) -> PathBuf {
        let folder = match kind {
            LibraryKind::Skill => "skills",
            LibraryKind::Prompt => "prompts",
        };
        self.root
            .join(".trash")
            .join(folder)
            .join(id.replace('/', "__"))
    }

    /// The whole folder of a skill moves, with its scripts and its references.
    fn place(&self, kind: LibraryKind, id: &str) -> Option<PathBuf> {
        let file = self.file(kind, id)?;
        match kind {
            LibraryKind::Skill => file.parent().map(Path::to_path_buf),
            LibraryKind::Prompt => Some(file),
        }
    }

    pub fn delete(&self, kind: LibraryKind, id: &str) -> Result<(), ApiError> {
        let missing = || ApiError::not_found("There is no such file in the library.");
        let place = self
            .place(kind, id)
            .filter(|place| place.exists())
            .ok_or_else(missing)?;
        let trash = self.trashed(kind, id);
        if trash.exists() {
            // The older one with this name keeps its own place, so nothing is lost.
            let older = trash.with_file_name(format!(
                "{}.{}",
                id.replace('/', "__"),
                Utc::now().timestamp_millis()
            ));
            std::fs::rename(&trash, older).map_err(ApiError::internal)?;
        }
        std::fs::create_dir_all(trash.parent().unwrap_or(&self.root))
            .map_err(ApiError::internal)?;
        std::fs::rename(place, trash).map_err(ApiError::internal)
    }

    pub fn restore(&self, kind: LibraryKind, id: &str) -> Result<LibraryDocument, ApiError> {
        let missing = || ApiError::not_found("It is not in the trash.");
        let place = self.place(kind, id).ok_or_else(missing)?;
        let trash = self.trashed(kind, id);
        if !trash.exists() {
            return Err(missing());
        }
        if place.exists() {
            return Err(ApiError::conflict("There is already one with this name."));
        }
        if let Some(parent) = place.parent() {
            std::fs::create_dir_all(parent).map_err(ApiError::internal)?;
        }
        std::fs::rename(trash, place).map_err(ApiError::internal)?;
        self.read(kind, id).ok_or_else(missing)
    }

    /// The skills as agents take them. Who owns the folder put them there, so they count as read.
    pub fn skills(&self) -> Vec<SkillRecord> {
        names(&self.root.join("skills"))
            .into_iter()
            .filter_map(|id| {
                let document = self.read(LibraryKind::Skill, &id)?;
                let mut skill =
                    parse_skill_markdown(&document.text, SkillProvenance::default()).ok()?;
                // The folder is the name the owner sees and writes after `/`; the title in the file may be another.
                skill.slug = id;
                skill.description = document.entry.description;
                skill.review_status = ReviewStatus::Reviewed;
                skill.enabled = true;
                Some(skill)
            })
            .collect()
    }
}

fn revision(text: &str) -> String {
    Sha256::digest(text.as_bytes())
        .iter()
        .take(12)
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// The names in a folder that are not hidden, in order. A link to a folder counts as one.
fn names(folder: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| !name.starts_with('.'))
        .collect();
    names.sort_unstable_by_key(|name| name.to_lowercase());
    names
}

fn prompt_ids(folder: &Path, above: &str, depth: usize, found: &mut Vec<String>) {
    for name in names(folder) {
        let path = folder.join(&name);
        if path.is_dir() {
            if depth < PROMPT_DEPTH {
                prompt_ids(&path, &format!("{above}{name}/"), depth + 1, found);
            }
        } else if let Some(stem) = name.strip_suffix(".md") {
            found.push(format!("{above}{stem}"));
        }
    }
}

/// A description on several lines (`description: >`), or in quotes with marks inside (`\"`).
fn folded(text: &str) -> Option<String> {
    let mut lines = text
        .lines()
        .skip_while(|line| !line.starts_with("description:"));
    let mark = lines.next()?.trim_start_matches("description:").trim();
    if mark.starts_with('"') {
        // What YAML writes between double quotes reads the same as in JSON.
        return serde_json::from_str(mark).ok();
    }
    if !matches!(mark, ">" | "|" | ">-" | "|-" | ">+" | "|+" | "") {
        return None;
    }
    let words: Vec<&str> = lines
        .take_while(|line| line.starts_with([' ', '\t']))
        .map(str::trim)
        .collect();
    (!words.is_empty()).then(|| words.join(" "))
}

/// What a prompt is about: its first words, without the marks of a heading.
fn first_line(text: &str) -> String {
    let body = match text
        .strip_prefix("---\n")
        .and_then(|rest| rest.split_once("\n---"))
    {
        Some((_, body)) => body,
        None => text,
    };
    body.lines()
        .map(|line| line.trim_start_matches(['#', '>', '-', '*', ' ']).trim())
        .find(|line| !line.is_empty())
        .unwrap_or_default()
        .chars()
        .take(200)
        .collect()
}

/// Written beside and moved into place: a tool that reads it meanwhile never finds half a file.
fn write(path: &Path, text: &str) -> std::io::Result<()> {
    // Through a link, the file it points to changes and the link stays.
    let path = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let beside = path.with_extension("md.new");
    std::fs::write(&beside, text)?;
    std::fs::rename(beside, path)
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/library", get(list_library))
        .route(
            "/api/v1/library/entry",
            get(read_library).put(save_library).delete(delete_library),
        )
        .route("/api/v1/library/restore", post(restore_library))
        .route("/api/v1/library/draft", post(draft_library))
        .route(
            "/api/v1/library/trial",
            post(crate::library_trial::try_skill),
        )
}

/// The organization and the person that set this server up, as they were written down then. A server whose owner
/// left has none.
async fn server_owner(
    db: impl sqlx::PgExecutor<'_>,
) -> Result<(Option<uuid::Uuid>, Option<uuid::Uuid>), sqlx::Error> {
    let row = sqlx::query_as("SELECT organization_id, user_id FROM server_owner")
        .fetch_optional(db)
        .await?;
    Ok(row.unwrap_or_default())
}

/// The library, for the organization that set this Kepler up: the ones that sign up later have none.
pub(crate) async fn of(
    pool: &sqlx::PgPool,
    organization: uuid::Uuid,
) -> Result<Option<Library>, sqlx::Error> {
    let Some(library) = Library::from_env() else {
        return Ok(None);
    };
    let (host, _) = server_owner(pool).await?;
    Ok((host == Some(organization)).then_some(library))
}

/// Whether the person who set this server up makes this call, from the page or the app. A program that carries
/// the token of their session does not count, and neither does an agent.
pub(crate) async fn hosts(state: &AppState, headers: &HeaderMap) -> bool {
    let Ok(context) = guards::require_auth_context(state, headers).await else {
        return false;
    };
    let owner = (Some(context.organization.id), Some(context.user.id));
    context.role == Role::Owner
        && !crate::api::auth::is_agent(headers)
        && crate::api::session_cookie::from_own_page(headers)
        && matches!(server_owner(&state.db).await, Ok(named) if named == owner)
}

/// Whether nobody but its one member can read what is written in this organization, now or with an invitation
/// that is still open.
pub(crate) async fn has_one_reader(
    db: impl sqlx::PgExecutor<'_>,
    organization: uuid::Uuid,
) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT (SELECT count(*) FROM memberships WHERE organization_id = $1) = 1 \
           AND NOT EXISTS (SELECT 1 FROM team_invites WHERE organization_id = $1 \
             AND status = 'pending' AND expires_at > now())",
    )
    .bind(organization)
    .fetch_one(db)
    .await
}

/// The files are of who runs this machine: only an owner opens them, and an agent never does.
pub(crate) async fn open(state: &AppState, headers: &HeaderMap) -> Result<Library, ApiError> {
    let context = guards::require_auth_context(state, headers).await?;
    if context.role != Role::Owner || crate::api::auth::is_agent(headers) {
        return Err(ApiError::forbidden("Only the owner opens the library."));
    }
    let library = of(&state.db, context.organization.id)
        .await
        .map_err(ApiError::internal)?;
    library.ok_or_else(|| {
        ApiError::not_configured(
            "This Kepler has no library. Name its folder in KEPLER_LIBRARY_DIR.",
        )
    })
}

#[utoipa::path(
    get,
    path = "/api/v1/library",
    tag = "library",
    responses(
        (status = 200, description = "Every skill and prompt, without their text", body = LibraryResponse),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Not the owner", body = ApiError),
        (status = 501, description = "No library on this machine", body = ApiError)
    )
)]
pub async fn list_library(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<LibraryResponse>, ApiError> {
    let library = open(&state, &headers).await?;
    let entries = tokio::task::spawn_blocking(move || library.entries())
        .await
        .map_err(ApiError::internal)?;
    Ok(Json(LibraryResponse { entries }))
}

#[utoipa::path(
    get,
    path = "/api/v1/library/entry",
    tag = "library",
    params(LibraryRef),
    responses(
        (status = 200, description = "The file", body = LibraryDocument),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Not the owner", body = ApiError),
        (status = 404, description = "No such file", body = ApiError),
        (status = 501, description = "No library on this machine", body = ApiError)
    )
)]
pub async fn read_library(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(wanted): Query<LibraryRef>,
) -> Result<Json<LibraryDocument>, ApiError> {
    open(&state, &headers)
        .await?
        .read(wanted.kind, &wanted.id)
        .map(Json)
        .ok_or_else(|| ApiError::not_found("There is no such file in the library."))
}

#[utoipa::path(
    put,
    path = "/api/v1/library/entry",
    tag = "library",
    request_body = SaveLibraryPayload,
    responses(
        (status = 200, description = "The file as saved", body = LibraryDocument),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Not the owner", body = ApiError),
        (status = 409, description = "The name is taken, or the file changed elsewhere", body = ApiError),
        (status = 422, description = "The name or the text cannot be used", body = ApiError),
        (status = 501, description = "No library on this machine", body = ApiError)
    )
)]
pub async fn save_library(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<SaveLibraryPayload>,
) -> Result<Json<LibraryDocument>, ApiError> {
    open(&state, &headers).await?.save(&payload).map(Json)
}

#[utoipa::path(
    delete,
    path = "/api/v1/library/entry",
    tag = "library",
    params(LibraryRef),
    responses(
        (status = 204, description = "In the trash, whole"),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Not the owner", body = ApiError),
        (status = 404, description = "No such file", body = ApiError),
        (status = 501, description = "No library on this machine", body = ApiError)
    )
)]
pub async fn delete_library(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(wanted): Query<LibraryRef>,
) -> Result<axum::http::StatusCode, ApiError> {
    open(&state, &headers)
        .await?
        .delete(wanted.kind, &wanted.id)?;
    Ok(axum::http::StatusCode::NO_CONTENT)
}

#[utoipa::path(
    post,
    path = "/api/v1/library/restore",
    tag = "library",
    request_body = LibraryRef,
    responses(
        (status = 200, description = "Back in its place", body = LibraryDocument),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Not the owner", body = ApiError),
        (status = 404, description = "Not in the trash", body = ApiError),
        (status = 409, description = "The name is taken", body = ApiError),
        (status = 501, description = "No library on this machine", body = ApiError)
    )
)]
pub async fn restore_library(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(wanted): Json<LibraryRef>,
) -> Result<Json<LibraryDocument>, ApiError> {
    open(&state, &headers)
        .await?
        .restore(wanted.kind, &wanted.id)
        .map(Json)
}

const WRITE_SKILL: &str = "You write one skill for coding agents, as a SKILL.md file. Answer with the \
file alone, no fence around it. It starts with a head between two lines of three dashes, holding \
`name:` (two to four words in lower case joined by dashes) and `description:` (one line: what it does, \
then the situations and the words of a request that call for it). After the head: a title, the steps in \
order as short commands, what must never be done, and how to prove the result. Keep it under 80 lines. \
Invent no tool, file or address: where one is needed and you do not know it, say what to look for. Write \
in the language of the request.";
const WRITE_PROMPT: &str = "You write one reusable prompt. Answer with the prompt alone, no fence around \
it. Its first line is a heading with a name of two to five words. Then say what is delivered, for whom, \
the limits as numbers, what to avoid, and how to check the result before answering. Put what changes each \
time in double braces, like {{subject}}. Keep it under 40 lines. Write in the language of the request.";

/// The answer as a file: without the fence a model puts around it, named by its own head.
fn drafted(kind: LibraryKind, answer: &str) -> Option<DraftResponse> {
    // Some models think aloud first; the file is what follows.
    let answer = answer.rsplit("</think>").next().unwrap_or(answer).trim();
    let text = match answer.strip_prefix("```") {
        Some(fenced) => fenced
            .split_once('\n')
            .map_or("", |(_, body)| body)
            .trim_end()
            .trim_end_matches("```")
            .trim(),
        None => answer,
    };
    let name = match kind {
        LibraryKind::Skill => {
            let skill = parse_skill_markdown(text, SkillProvenance::default()).ok()?;
            if skill.description.is_empty() {
                return None;
            }
            skill.name
        }
        LibraryKind::Prompt => first_line(text),
    };
    let id = name
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .take(6)
        .collect::<Vec<_>>()
        .join("-");
    (!id.is_empty()).then(|| DraftResponse {
        id,
        text: format!("{text}\n"),
    })
}

#[utoipa::path(
    post,
    path = "/api/v1/library/draft",
    tag = "library",
    request_body = DraftPayload,
    responses(
        (status = 200, description = "A first version, not saved", body = DraftResponse),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Not the owner", body = ApiError),
        (status = 422, description = "Nothing was asked", body = ApiError),
        (status = 501, description = "No library, or no model", body = ApiError),
        (status = 502, description = "The model did not write it", body = ApiError)
    )
)]
pub async fn draft_library(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<DraftPayload>,
) -> Result<Json<DraftResponse>, ApiError> {
    open(&state, &headers).await?;
    let ask = payload.ask.trim();
    if ask.is_empty() || ask.chars().count() > 8000 {
        return Err(ApiError::validation("Say in a few words what it is for."));
    }
    let config = ModelConfig::from_env().ok_or_else(|| {
        ApiError::not_configured("No model is set to write it. You can write it by hand.")
    })?;
    let rules = match payload.kind {
        LibraryKind::Skill => WRITE_SKILL,
        LibraryKind::Prompt => WRITE_PROMPT,
    };
    let asked = [ChatMessage::text("user", ask)];
    let answer = tokio::time::timeout(
        std::time::Duration::from_secs(150),
        model::complete(&config, rules, &asked),
    )
    .await
    .map_err(|_| ApiError::provider("The model took too long. Try again, or write it by hand."))?
    .map_err(ApiError::provider)?;
    drafted(payload.kind, &answer).map(Json).ok_or_else(|| {
        ApiError::provider("The model did not write a file that can be used. Try again.")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const RUST: &str =
        "---\nname: rust\ndescription: Write Rust that compiles.\n---\n# Rust\nRun the tests.\n";

    fn library() -> Library {
        let root = std::env::temp_dir().join(format!("kepler-library-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(root.join("skills/rust/references")).unwrap();
        std::fs::write(root.join("skills/rust/SKILL.md"), RUST).unwrap();
        std::fs::write(root.join("skills/rust/references/more.md"), "more").unwrap();
        std::fs::create_dir_all(root.join("prompts/video")).unwrap();
        std::fs::write(
            root.join("prompts/video/teaser.md"),
            "# A teaser\nTen seconds.",
        )
        .unwrap();
        Library::at(root)
    }

    fn save(id: &str, text: &str, revision: Option<String>) -> SaveLibraryPayload {
        SaveLibraryPayload {
            kind: LibraryKind::Skill,
            id: id.into(),
            text: text.into(),
            revision,
        }
    }

    #[test]
    fn it_lists_the_files_of_the_folder() {
        let entries = library().entries();
        let seen: Vec<_> = entries
            .iter()
            .map(|entry| (entry.id.as_str(), entry.description.as_str()))
            .collect();
        assert_eq!(
            seen,
            [
                ("rust", "Write Rust that compiles."),
                ("video/teaser", "A teaser")
            ]
        );
    }

    #[test]
    fn a_skill_is_called_by_its_folder_and_not_by_its_title() {
        let library = library();
        let folder = library.root.join("skills/my-review");
        std::fs::create_dir_all(&folder).unwrap();
        let text = "---\nname: review\ndescription: Reads a change.\n---\n\nRead every line.\n";
        std::fs::write(folder.join("SKILL.md"), text).unwrap();
        let skills = library.skills();
        assert!(skills.iter().any(|skill| skill.slug == "my-review"));
        assert!(skills.iter().all(|skill| skill.slug != "review"));
    }

    #[test]
    fn an_id_never_leaves_the_folder() {
        let library = library();
        for id in ["..", "../x", "a/b", ".git", "", "/etc", "a\\b", "a\0b"] {
            assert!(library.file(LibraryKind::Skill, id).is_none(), "{id:?}");
        }
        for id in ["../x", "a/../b", "a/b/c/d", "/etc/passwd", "a//b"] {
            assert!(library.file(LibraryKind::Prompt, id).is_none(), "{id:?}");
        }
    }

    #[test]
    fn a_save_never_covers_what_it_has_not_seen() {
        let library = library();
        assert_eq!(
            library.save(&save("rust", RUST, None)).unwrap_err().code,
            "conflict"
        );
        let seen = library.read(LibraryKind::Skill, "rust").unwrap().revision;
        let better = RUST.replace("Run the tests.", "Run every test.");
        assert!(library
            .save(&save("rust", &better, Some(seen.clone())))
            .is_ok());
        let late = library.save(&save("rust", RUST, Some(seen))).unwrap_err();
        assert_eq!(late.code, "conflict");
        assert_eq!(
            library.read(LibraryKind::Skill, "rust").unwrap().text,
            better
        );
    }

    #[test]
    fn a_skill_says_when_it_is_used() {
        let refused = library().save(&save("new", "---\nname: new\n---\nDo it.", None));
        assert_eq!(refused.unwrap_err().code, "validation_error");
    }

    #[test]
    fn a_deleted_skill_comes_back_whole() {
        let library = library();
        library.delete(LibraryKind::Skill, "rust").unwrap();
        assert!(library.skills().is_empty());
        library.restore(LibraryKind::Skill, "rust").unwrap();
        let more = library.root.join("skills/rust/references/more.md");
        assert_eq!(std::fs::read_to_string(more).unwrap(), "more");
        // Deleted twice under the same name, neither is lost.
        library.delete(LibraryKind::Skill, "rust").unwrap();
        library.save(&save("rust", RUST, None)).unwrap();
        library.delete(LibraryKind::Skill, "rust").unwrap();
        assert_eq!(names(&library.root.join(".trash/skills")).len(), 2);
    }

    #[test]
    fn a_description_on_several_lines_is_read_whole() {
        let text =
            "---\nname: x\ndescription: >\n  First part\n  and the rest.\nversion: 1\n---\nbody";
        assert_eq!(folded(text).as_deref(), Some("First part and the rest."));
        assert_eq!(folded(RUST), None);
        let quoted = "---\nname: a\ndescription: \"Say \\\"go\\\" first.\"\n---\n";
        assert_eq!(folded(quoted).as_deref(), Some("Say \"go\" first."));
    }

    #[test]
    fn a_draft_is_a_file_with_a_name() {
        let fenced = format!("<think>hm</think>\n```markdown\n{RUST}```");
        let draft = drafted(LibraryKind::Skill, &fenced).unwrap();
        assert_eq!((draft.id.as_str(), draft.text.as_str()), ("rust", RUST));
        assert!(drafted(LibraryKind::Skill, "Sure, here is an idea.").is_none());
        let prompt = drafted(
            LibraryKind::Prompt,
            "# Launch post, short\nWrite about {{subject}}.",
        );
        assert_eq!(prompt.unwrap().id, "launch-post-short");
    }

    /// Needs PostgreSQL. Nothing it writes is kept.
    #[tokio::test]
    async fn who_set_the_server_up_is_written_down_and_nobody_takes_their_place() {
        let Ok(url) = std::env::var("KEPLER_TEST_DATABASE_URL") else {
            return;
        };
        let pool = sqlx::PgPool::connect(&url).await.expect("test database");
        sqlx::migrate!("../../migrations")
            .run(&pool)
            .await
            .expect("migrations");
        let mut tx = pool.begin().await.expect("transaction");
        sqlx::query("DELETE FROM server_owner")
            .execute(&mut *tx)
            .await
            .expect("a new server");
        let mut people = Vec::new();
        for (name, date) in [("First", "2020-01-01"), ("Older by date", "1970-01-01")] {
            let (organization, person): (uuid::Uuid, uuid::Uuid) = sqlx::query_as(
                "WITH o AS (INSERT INTO organizations (name, created_at) VALUES ($1, $2::text::timestamptz) RETURNING id), \
                 u AS (INSERT INTO users (email, password_hash) VALUES (gen_random_uuid() || '@example.invalid', '!') RETURNING id) \
                 SELECT o.id, u.id FROM o, u",
            )
            .bind(name)
            .bind(date)
            .fetch_one(&mut *tx)
            .await
            .expect("workspace");
            sqlx::query(
                "INSERT INTO memberships (organization_id, user_id, role) VALUES ($1, $2, 'owner')",
            )
            .bind(organization)
            .bind(person)
            .execute(&mut *tx)
            .await
            .expect("owner");
            people.push((Some(organization), Some(person)));
            assert_eq!(server_owner(&mut *tx).await.expect("read"), people[0]);
        }
        sqlx::query("DELETE FROM organizations WHERE id = $1")
            .bind(people[0].0)
            .execute(&mut *tx)
            .await
            .expect("the first leaves");
        sqlx::query("DELETE FROM users WHERE id = $1")
            .bind(people[0].1)
            .execute(&mut *tx)
            .await
            .expect("the first leaves");
        assert_eq!(server_owner(&mut *tx).await.expect("read"), (None, None));
        // Another owner arrives while the server has people on it.
        sqlx::query("UPDATE memberships SET role = 'member' WHERE user_id = $1")
            .bind(people[1].1)
            .execute(&mut *tx)
            .await
            .expect("member");
        sqlx::query(
            "WITH u AS (INSERT INTO users (email, password_hash) VALUES (gen_random_uuid() || '@example.invalid', '!') RETURNING id) \
             INSERT INTO memberships (organization_id, user_id, role) SELECT $1, u.id, 'owner' FROM u",
        )
        .bind(people[1].0)
        .execute(&mut *tx)
        .await
        .expect("third");
        assert_eq!(server_owner(&mut *tx).await.expect("read"), (None, None));
    }
}
