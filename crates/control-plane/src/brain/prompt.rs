//! The approved Brain notes, verified lessons and fresh mental models an agent reads before it
//! works.
//!
//! Only `active` notes and `verified` project lessons (plus active organization lessons) are
//! included: a draft is a proposal that no agent follows yet.
//! Fresh active mental models share the same total character budget.

use chrono::{DateTime, SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use utoipa::ToSchema;
use uuid::Uuid;

use super::{defense, lessons::sanitize};

/// Characters of notes, models and lessons added to one prompt.
const BUDGET: usize = 6_000;
/// Characters kept from one note, so a long one cannot crowd out the others.
const NOTE_BUDGET: usize = 1_200;
/// Characters reserved for verified lessons when any exist.
const LESSON_TOTAL: usize = 2_000;
/// Characters kept from one lesson.
const LESSON_BUDGET: usize = 500;
/// Most lessons loaded for one prompt.
const LESSON_LIMIT: usize = 12;

#[derive(Debug, sqlx::FromRow)]
pub struct Note {
    pub scope: String,
    pub kind: String,
    pub title: String,
    pub content: String,
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct MentalModelNote {
    pub scope: String,
    pub name: String,
    pub content: String,
    pub version: i32,
    pub last_refreshed_at: DateTime<Utc>,
}

#[derive(Debug, Clone)]
pub struct PromptLesson {
    /// `project` or `organization`.
    pub scope: String,
    /// Source and provenance (reviewer, file, approval instant, store).
    pub provenance: String,
    pub title: String,
    pub body: String,
}

#[derive(sqlx::FromRow)]
struct ProjectLessonRow {
    statement: String,
    source: String,
    file_path: String,
    reviewer: Option<String>,
    remediation: String,
    regression_test: Option<String>,
    approved_at: Option<DateTime<Utc>>,
}

#[derive(sqlx::FromRow)]
struct OrganizationLessonRow {
    title: String,
    content: String,
}

/// One note, mental model or lesson that fitted in a prompt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct UsedNote {
    pub scope: String,
    pub kind: String,
    /// Absent for a note of the owner's private Brain: other members read this record.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

impl UsedNote {
    fn new(scope: &str, kind: &str, title: &str) -> Self {
        Self {
            scope: scope.to_string(),
            kind: kind.to_string(),
            title: (scope != "owner").then(|| defense::redact_secrets(title.trim())),
        }
    }
}

/// The block appended to an agent's instructions, or `None` when there is nothing approved.
/// Notes arrive ordered from the general to the specific; those over the budget are counted.
pub fn compose(notes: &[Note]) -> Option<String> {
    compose_all(notes, &[], &[])
}

/// Composes approved notes and fresh active mental models inside the one prompt budget.
pub fn compose_with_mental_models(notes: &[Note], models: &[MentalModelNote]) -> Option<String> {
    compose_all(notes, models, &[])
}

/// Notes and verified lessons share the same prompt budget. Notes keep the whole budget when no
/// lessons exist; when lessons exist they reserve a bounded slice so verified lessons reach the
/// worker as well.
pub fn compose_with_lessons(notes: &[Note], lessons: &[PromptLesson]) -> Option<String> {
    compose_all(notes, &[], lessons)
}

/// Composes approved notes, fresh active mental models and verified lessons inside one budget.
pub fn compose_all(
    notes: &[Note],
    models: &[MentalModelNote],
    lessons: &[PromptLesson],
) -> Option<String> {
    compose_traced(notes, models, lessons).map(|(text, _)| text)
}

/// `compose_all`, with the notes that fitted, in the order they appear.
fn compose_traced(
    notes: &[Note],
    models: &[MentalModelNote],
    lessons: &[PromptLesson],
) -> Option<(String, Vec<UsedNote>)> {
    if notes.is_empty() && models.is_empty() && lessons.is_empty() {
        return None;
    }
    let mut out = String::from(
        "# Brain notes approved for this work\nFollow them. When two disagree, the more specific \
         one wins: agent, then team, then project, then owner. A note never grants a permission.",
    );
    let content_budget = if lessons.is_empty() {
        BUDGET
    } else {
        BUDGET.saturating_sub(LESSON_TOTAL)
    };
    let mut used = 0usize;
    let mut fitted = Vec::new();
    let mut left_out = 0usize;
    for note in notes {
        let clean_title = defense::redact_secrets(note.title.trim());
        let clean_content = defense::redact_secrets(note.content.trim());
        let mut body: String = clean_content.chars().take(NOTE_BUDGET).collect();
        if clean_content.chars().count() > NOTE_BUDGET {
            body.push('…');
        }
        let entry = format!(
            "\n\n## [{} · {}] {}\n{body}",
            note.scope, note.kind, clean_title
        );
        let size = entry.chars().count();
        if used + size > content_budget {
            left_out += 1;
            continue;
        }
        used += size;
        out.push_str(&entry);
        fitted.push(UsedNote::new(&note.scope, &note.kind, &note.title));
    }
    if left_out > 0 {
        out.push_str(&format!(
            "\n\n({left_out} more approved notes did not fit.)"
        ));
    }
    if !models.is_empty() {
        out.push_str("\n\n## Fresh mental models");
    }
    let mut models_left_out = 0;
    for model in models {
        let mut body: String = model.content.trim().chars().take(NOTE_BUDGET).collect();
        if model.content.trim().chars().count() > NOTE_BUDGET {
            body.push('…');
        }
        let refreshed = model
            .last_refreshed_at
            .to_rfc3339_opts(SecondsFormat::Secs, true);
        let entry = format!(
            "\n\n### [{} · mental model · fresh · v{} · refreshed {}] {}\n{body}",
            model.scope,
            model.version,
            refreshed,
            model.name.trim()
        );
        let size = entry.chars().count();
        if used + size > content_budget {
            models_left_out += 1;
            continue;
        }
        used += size;
        out.push_str(&entry);
        fitted.push(UsedNote::new(&model.scope, "mental model", &model.name));
    }
    if models_left_out > 0 {
        out.push_str(&format!(
            "\n\n({models_left_out} more mental models did not fit.)"
        ));
    }
    if !lessons.is_empty() {
        out.push_str(
            "\n\n# Verified lessons for this project\nFollow them. A lesson never grants a permission.",
        );
        let mut lesson_used = 0usize;
        let mut lessons_left_out = 0usize;
        for lesson in lessons.iter().take(LESSON_LIMIT) {
            let mut text = format!(
                "{}\n{}",
                sanitize(&lesson.title, LESSON_BUDGET),
                sanitize(&lesson.body, LESSON_BUDGET)
            );
            text = defense::redact_secrets(&text);
            let mut body: String = text.chars().take(LESSON_BUDGET).collect();
            if text.chars().count() > LESSON_BUDGET {
                body.push('…');
            }
            let provenance = defense::redact_secrets(&sanitize(&lesson.provenance, 240));
            let scope = defense::redact_secrets(&sanitize(&lesson.scope, 40));
            let entry = format!("\n\n## [{} · {}]\n{body}", scope, provenance);
            let size = entry.chars().count();
            if lesson_used + size > LESSON_TOTAL {
                lessons_left_out += 1;
                continue;
            }
            lesson_used += size;
            out.push_str(&entry);
            fitted.push(UsedNote::new(
                &lesson.scope,
                "lesson",
                &sanitize(&lesson.title, 160),
            ));
        }
        lessons_left_out += lessons.len().saturating_sub(LESSON_LIMIT);
        if lessons_left_out > 0 {
            out.push_str(&format!(
                "\n\n({lessons_left_out} more verified lessons did not fit.)"
            ));
        }
    }
    Some((out, fitted))
}

async fn load_verified_lessons(pool: &PgPool, project_id: Uuid) -> Vec<PromptLesson> {
    let mut out = Vec::new();
    let project_rows: Vec<ProjectLessonRow> = match sqlx::query_as(
        "SELECT statement, source, file_path, reviewer, remediation, regression_test, approved_at \
         FROM lessons \
         WHERE project_id = $1 AND status = 'verified' \
         ORDER BY COALESCE(approved_at, updated_at) DESC, id \
         LIMIT 20",
    )
    .bind(project_id)
    .fetch_all(pool)
    .await
    {
        Ok(rows) => rows,
        Err(error) => {
            tracing::warn!(%error, "failed to read the verified Brain lessons");
            Vec::new()
        }
    };
    for row in project_rows {
        let mut provenance_parts = vec![format!("source={}", row.source)];
        if !row.file_path.trim().is_empty() {
            provenance_parts.push(format!("file={}", row.file_path.trim()));
        }
        if let Some(reviewer) = row
            .reviewer
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty())
        {
            provenance_parts.push(format!("reviewer={reviewer}"));
        }
        if let Some(approved_at) = row.approved_at {
            provenance_parts.push(format!("approved={}", approved_at.format("%Y-%m-%d")));
        }
        let mut body = row.remediation;
        if let Some(regression_test) = row.regression_test.filter(|v| !v.trim().is_empty()) {
            body.push_str(&format!("\nCheck: {regression_test}"));
        }
        out.push(PromptLesson {
            scope: "project".to_string(),
            provenance: provenance_parts.join(" · "),
            title: row.statement,
            body,
        });
    }

    // Organization-level and organization-wide lessons live in organization_brain_entries.
    let org_rows: Vec<OrganizationLessonRow> = match sqlx::query_as(
        "SELECT title, content FROM organization_brain_entries \
         WHERE organization_id = (SELECT organization_id FROM projects WHERE id = $1) \
           AND kind = 'lesson' AND status = 'active' \
           AND (project_id IS NULL OR project_id = $1) \
         ORDER BY updated_at DESC, id \
         LIMIT 20",
    )
    .bind(project_id)
    .fetch_all(pool)
    .await
    {
        Ok(rows) => rows,
        Err(error) => {
            tracing::warn!(%error, "failed to read the organization Brain lessons");
            Vec::new()
        }
    };
    for row in org_rows {
        out.push(PromptLesson {
            scope: "organization".to_string(),
            provenance: "source=organization_brain".to_string(),
            title: row.title,
            body: row.content,
        });
    }
    out
}

/// Owner, project and team notes of the project, plus the agent's own when one is named, fresh
/// active mental models in the same scope, and the verified lessons applicable to the project.
/// The doctrine is not here: it is too long for a prompt and an agent reads the part it needs with
/// `kepler_read_doctrine`. A read failure is logged and leaves the prompt as it was: it must not stop the work.
pub async fn load(pool: &PgPool, project_id: Uuid, agent_id: Option<Uuid>) -> Option<String> {
    load_traced(pool, project_id, agent_id)
        .await
        .map(|(text, _)| text)
}

/// `load`, with the notes that fitted in the prompt.
pub async fn load_traced(
    pool: &PgPool,
    project_id: Uuid,
    agent_id: Option<Uuid>,
) -> Option<(String, Vec<UsedNote>)> {
    let notes: Vec<Note> = sqlx::query_as(
        "SELECT scope, kind, title, content FROM scoped_brain_entries \
         WHERE organization_id = (SELECT organization_id FROM projects WHERE id = $1) \
           AND status = 'active' \
           AND NOT (tags ? 'doctrine') \
           AND (scope = 'organization' \
             OR scope = 'owner' \
             OR (scope = 'project' AND project_id = $1) \
             OR (scope = 'team' AND team_id = (SELECT id FROM project_teams WHERE project_id = $1)) \
             OR (scope = 'agent' AND agent_id = $2)) \
         ORDER BY array_position(ARRAY['organization', 'owner', 'project', 'team', 'agent'], scope), \
                  updated_at DESC, id \
         LIMIT 100",
    )
    .bind(project_id)
    .bind(agent_id)
    .fetch_all(pool)
    .await
    .map_err(|error| tracing::warn!(%error, "failed to read the Brain notes"))
    .ok()?;
    let lessons = load_verified_lessons(pool, project_id).await;
    let organization_id: Option<Uuid> =
        sqlx::query_scalar("SELECT organization_id FROM projects WHERE id = $1")
            .bind(project_id)
            .fetch_optional(pool)
            .await
            .ok()
            .flatten();
    let Some(organization_id) = organization_id else {
        return compose_traced(&notes, &[], &lessons);
    };
    let visibility = crate::brain::recall::RecallVisibility {
        privileged: false,
        accessible: std::collections::HashSet::new(),
    };
    let watermark = match crate::brain::recall::memory_watermark(
        pool,
        organization_id,
        Some(project_id),
        agent_id,
        &visibility,
    )
    .await
    {
        Ok(watermark) => watermark,
        Err(error) => {
            tracing::warn!(%error, "failed to read the Brain memory watermark");
            return compose_traced(&notes, &[], &lessons);
        }
    };
    let models: Vec<MentalModelNote> = match sqlx::query_as(
        "SELECT scope, name, content, version, last_refreshed_at \
         FROM brain_mental_models m \
         WHERE m.organization_id = $4 \
           AND m.status = 'active' \
           AND (m.scope = 'organization' \
             OR m.scope = 'owner' \
             OR (m.scope = 'project' AND m.project_id = $1) \
             OR (m.scope = 'team' AND m.team_id = (SELECT id FROM project_teams WHERE project_id = $1)) \
             OR (m.scope = 'agent' AND m.agent_id = $2)) \
           AND ($3::timestamptz IS NULL \
                OR (m.last_memory_seen_at IS NOT NULL AND m.last_memory_seen_at >= $3::timestamptz)) \
         ORDER BY array_position(ARRAY['organization', 'owner', 'project', 'team', 'agent'], m.scope), \
                  m.last_refreshed_at DESC, m.id \
         LIMIT 20",
    )
    .bind(project_id)
    .bind(agent_id)
    .bind(watermark)
    .bind(organization_id)
    .fetch_all(pool)
    .await
    {
        Ok(models) => models,
        Err(error) => {
            tracing::warn!(%error, "failed to read the Brain mental models");
            Vec::new()
        }
    };
    compose_traced(&notes, &models, &lessons)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(scope: &str, title: &str, content: &str) -> Note {
        Note {
            scope: scope.to_string(),
            kind: "standard".to_string(),
            title: title.to_string(),
            content: content.to_string(),
        }
    }

    fn lesson(scope: &str, provenance: &str, title: &str, body: &str) -> PromptLesson {
        PromptLesson {
            scope: scope.to_string(),
            provenance: provenance.to_string(),
            title: title.to_string(),
            body: body.to_string(),
        }
    }

    #[test]
    fn nothing_approved_adds_nothing() {
        assert!(compose(&[]).is_none());
        assert!(compose_with_lessons(&[], &[]).is_none());
    }

    #[test]
    fn the_trace_names_what_fitted_and_hides_the_titles_of_private_notes() {
        let mut notes = vec![
            note("owner", "Private title", "body"),
            note("project", "Shared title", "body"),
        ];
        notes.extend((0..8).map(|i| note("agent", &format!("big {i}"), &"x".repeat(3_000))));
        let lessons = vec![lesson("project", "source=review", "A lesson", "body")];
        let (text, used) = compose_traced(&notes, &[], &lessons).expect("block");
        assert!(text.contains("Private title"));
        assert_eq!(used[0].title, None);
        assert_eq!(used[1].title.as_deref(), Some("Shared title"));
        assert_eq!(used.last().expect("lesson").kind, "lesson");
        for i in 0..8 {
            let title = format!("big {i}");
            assert_eq!(
                text.contains(&title),
                used.iter().any(|n| n.title.as_deref() == Some(&title)),
                "{title}"
            );
        }
        assert!(used.len() < notes.len() + lessons.len());
    }

    #[test]
    fn a_long_note_is_cut_and_the_overflow_is_counted() {
        let notes: Vec<Note> = (0..8)
            .map(|i| note("project", &format!("n{i}"), &"x".repeat(3_000)))
            .collect();
        let text = compose(&notes).expect("block");
        assert!(text.contains("] n0\n") && text.contains('…'));
        assert!(text.contains("more approved notes did not fit"));
        assert!(text.chars().count() < BUDGET + 500);
    }

    #[test]
    fn mental_models_share_the_prompt_budget_and_show_freshness() {
        let notes = vec![note("project", "rule", "body")];
        let model = MentalModelNote {
            scope: "project".to_string(),
            name: "Service map".to_string(),
            content: "The API calls the worker.".to_string(),
            version: 2,
            last_refreshed_at: DateTime::parse_from_rfc3339("2026-12-17T10:00:00Z")
                .expect("timestamp")
                .with_timezone(&Utc),
        };
        let text = compose_with_mental_models(&notes, &[model]).expect("block");
        assert!(text.contains("Fresh mental models"));
        assert!(text.contains("Service map"));
        assert!(text.contains("mental model · fresh · v2"));
        assert!(text.chars().count() <= BUDGET + 100);
    }

    #[test]
    fn verified_lesson_reaches_the_prompt_with_provenance_and_is_sanitized() {
        let lessons = vec![lesson(
            "project",
            "source=review · file=src/a.rs · reviewer=ciro · approved=2026-12-17",
            "Cold review flagged src/a.rs: unwrap on a missing lease",
            "Use Question mark instead. Secret sk-abcdefghijklmnopqrstuvwx must not leak.\u{1b}",
        )];
        let text = compose_with_lessons(&[], &lessons).expect("block");
        assert!(text.contains("Verified lessons for this project"), "{text}");
        assert!(text.contains("source=review"), "{text}");
        assert!(text.contains("file=src/a.rs"), "{text}");
        assert!(text.contains("unwrap on a missing lease"), "{text}");
        assert!(!text.contains("sk-abcdefghijklmnopqrstuvwx"), "{text}");
        assert!(text.contains("[REDACTED_API_KEY]"), "{text}");
        assert!(!text.contains('\u{1b}'), "control characters are stripped");
    }

    #[test]
    fn read_time_defense_redacts_a_legacy_secret_in_a_note() {
        let notes = vec![note(
            "project",
            "rule",
            "token ghp_1234567890abcdef stays out of prompts",
        )];
        let text = compose(&notes).expect("block");
        assert!(!text.contains("ghp_1234567890abcdef"), "{text}");
        assert!(text.contains("[REDACTED_GITHUB_TOKEN]"), "{text}");
    }

    #[test]
    fn lessons_stay_inside_the_existing_prompt_budget() {
        let notes: Vec<Note> = (0..8)
            .map(|i| note("project", &format!("n{i}"), &"x".repeat(3_000)))
            .collect();
        let lessons: Vec<PromptLesson> = (0..20)
            .map(|i| {
                lesson(
                    "project",
                    "source=review",
                    &format!("lesson {i}"),
                    &"y".repeat(800),
                )
            })
            .collect();
        let text = compose_with_lessons(&notes, &lessons).expect("block");
        assert!(
            text.chars().count() < BUDGET + 900,
            "{}",
            text.chars().count()
        );
        assert!(text.contains("lesson 0"), "a verified lesson still fits");
        assert!(
            text.contains("more verified lessons did not fit")
                || text.contains("more approved notes")
        );
    }

    /// Needs PostgreSQL: `KEPLER_TEST_DATABASE_URL` pointing at a throwaway database.
    #[tokio::test]
    async fn only_active_notes_of_this_project_reach_the_prompt() {
        let Ok(url) = std::env::var("KEPLER_TEST_DATABASE_URL") else {
            eprintln!("KEPLER_TEST_DATABASE_URL is unset: skipping the PostgreSQL note case");
            return;
        };
        let pool = sqlx::PgPool::connect(&url).await.expect("test database");
        sqlx::migrate!("../../migrations")
            .run(&pool)
            .await
            .expect("migrations");

        let organization = Uuid::new_v4();
        let project = Uuid::new_v4();
        let other = Uuid::new_v4();
        let user = Uuid::new_v4();
        sqlx::query("INSERT INTO organizations (id, name) VALUES ($1, $2)")
            .bind(organization)
            .bind("brain-prompt-test")
            .execute(&pool)
            .await
            .expect("organization");
        sqlx::query("INSERT INTO users (id, email, password_hash) VALUES ($1, $2, 'x')")
            .bind(user)
            .bind(format!("{user}@example.invalid"))
            .execute(&pool)
            .await
            .expect("user");
        for id in [project, other] {
            sqlx::query("INSERT INTO projects (id, name, organization_id) VALUES ($1, $2, $3)")
                .bind(id)
                .bind(format!("brain-prompt-{id}"))
                .bind(organization)
                .execute(&pool)
                .await
                .expect("project");
        }
        for (scope, owner, target, title, status) in [
            ("owner", Some(user), None, "owner rule", "active"),
            ("project", None, Some(project), "project rule", "active"),
            ("project", None, Some(project), "still a draft", "draft"),
            ("project", None, Some(other), "other project", "active"),
        ] {
            sqlx::query(
                "INSERT INTO scoped_brain_entries (id, organization_id, scope, owner_user_id, \
                 project_id, kind, title, content, status, created_by, updated_by) \
                 VALUES ($1, $2, $3, $4, $5, 'standard', $6, 'body', $7, $8, $8)",
            )
            .bind(Uuid::new_v4())
            .bind(organization)
            .bind(scope)
            .bind(owner)
            .bind(target)
            .bind(title)
            .bind(status)
            .bind(user)
            .execute(&pool)
            .await
            .expect("note");
        }

        let text = load(&pool, project, None).await.expect("block");
        let owner = text.find("owner rule").expect("owner note");
        assert!(owner < text.find("project rule").expect("project note"));
        assert!(!text.contains("still a draft"));
        assert!(!text.contains("other project"));
    }

    /// Needs PostgreSQL: verified lessons of the project and active organization lessons reach
    /// the prompt, while drafts, pending and rejected lessons do not.
    #[tokio::test]
    async fn verified_lessons_reach_the_prompt_and_drafts_do_not() {
        let Ok(url) = std::env::var("KEPLER_TEST_DATABASE_URL") else {
            eprintln!(
                "KEPLER_TEST_DATABASE_URL is unset: skipping the PostgreSQL lesson prompt case"
            );
            return;
        };
        let pool = sqlx::PgPool::connect(&url).await.expect("test database");
        sqlx::migrate!("../../migrations")
            .run(&pool)
            .await
            .expect("migrations");

        let organization = Uuid::new_v4();
        let project = Uuid::new_v4();
        sqlx::query("INSERT INTO organizations (id, name) VALUES ($1, $2)")
            .bind(organization)
            .bind("brain-prompt-lessons-test")
            .execute(&pool)
            .await
            .expect("organization");
        sqlx::query("INSERT INTO projects (id, name, organization_id) VALUES ($1, $2, $3)")
            .bind(project)
            .bind("brain-prompt-lessons-test")
            .bind(organization)
            .execute(&pool)
            .await
            .expect("project");
        for (status, statement) in [
            ("verified", "VERIFIED-LESSON-MARKER"),
            ("draft", "DRAFT-LESSON-MARKER"),
            ("pending", "PENDING-LESSON-MARKER"),
            ("rejected", "REJECTED-LESSON-MARKER"),
        ] {
            sqlx::query(
                "INSERT INTO lessons (id, project_id, statement, evidence, root_cause, remediation, \
                 regression_test, status, version, reviewer, source, rule, file_path, approved_at, \
                 created_at, updated_at) \
                 VALUES ($1, $2, $3, 'ev', 'cause', 'fix it', 'cargo test', $4, 1, \
                         CASE WHEN $4 = 'verified' THEN 'ciro' ELSE NULL END, 'manual', '', '', \
                         CASE WHEN $4 = 'verified' THEN now() ELSE NULL END, now(), now())",
            )
            .bind(Uuid::new_v4())
            .bind(project)
            .bind(statement)
            .bind(status)
            .execute(&pool)
            .await
            .expect("lesson");
        }
        for (status, title) in [
            ("active", "ORG-LESSON-MARKER"),
            ("draft", "ORG-DRAFT-LESSON-MARKER"),
            ("archived", "ORG-ARCHIVED-LESSON-MARKER"),
        ] {
            sqlx::query(
                "INSERT INTO organization_brain_entries (id, organization_id, project_id, kind, \
                 title, content, tags, status, version) \
                 VALUES ($1, $2, NULL, 'lesson', $3, 'org body', '[]'::jsonb, $4, 1)",
            )
            .bind(Uuid::new_v4())
            .bind(organization)
            .bind(title)
            .bind(status)
            .execute(&pool)
            .await
            .expect("organization lesson");
        }

        let text = load(&pool, project, None).await.expect("block");
        assert!(text.contains("VERIFIED-LESSON-MARKER"), "{text}");
        assert!(
            text.contains("source=review") || text.contains("source=manual"),
            "{text}"
        );
        assert!(text.contains("ORG-LESSON-MARKER"), "{text}");
        assert!(text.contains("organization"), "{text}");
        for absent in [
            "DRAFT-LESSON-MARKER",
            "PENDING-LESSON-MARKER",
            "REJECTED-LESSON-MARKER",
            "ORG-DRAFT-LESSON-MARKER",
            "ORG-ARCHIVED-LESSON-MARKER",
        ] {
            assert!(
                !text.contains(absent),
                "{absent} must not reach the prompt: {text}"
            );
        }
    }
}
