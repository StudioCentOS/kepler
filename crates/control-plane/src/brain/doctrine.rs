//! The organization's doctrine: its rules and lessons in one place, read by every agent (decision
//! 0029). `kepler-mcp` offers the same operation to any agent as the tool `kepler_read_doctrine`.

use axum::{
    extract::{Query, State},
    http::HeaderMap,
    routing::get,
    Json, Router,
};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::{api::guards, error::ApiError, state::AppState};

/// The most text one answer carries, so that a broad question does not fill an agent's context.
const MAX_TEXT: usize = 24_000;

#[derive(Debug, Deserialize, IntoParams, ToSchema)]
pub struct DoctrineQuery {
    /// Words to look for, such as `git push`. The answer holds each rule that has all of them.
    pub q: Option<String>,
    /// The id of one section, to read it whole.
    pub section: Option<Uuid>,
}

#[derive(Debug, Serialize, ToSchema, sqlx::FromRow)]
pub struct DoctrineSection {
    pub id: Uuid,
    /// The file the section comes from, a slash, and its heading.
    pub title: String,
    pub version: i32,
    pub characters: i32,
}

#[derive(Debug, Serialize, ToSchema, PartialEq, Eq)]
pub struct DoctrineRule {
    pub section: String,
    pub text: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct Doctrine {
    /// Every section there is, so an agent can choose what to read.
    pub sections: Vec<DoctrineSection>,
    /// The rules that match, or the section asked for.
    pub rules: Vec<DoctrineRule>,
    /// How many matching rules did not fit. Ask with more words.
    pub left_out: usize,
}

#[derive(sqlx::FromRow)]
struct Stored {
    id: Uuid,
    title: String,
    content: String,
    version: i32,
}

pub fn router() -> Router<AppState> {
    Router::new().route("/api/v1/brain/doctrine", get(read_doctrine))
}

#[utoipa::path(
    get,
    path = "/api/v1/brain/doctrine",
    tag = "doctrine",
    description = "The organization's rules and lessons. Read it before you start a piece of work: \
                   without parameters it lists the sections, with `q` it returns the rules that hold \
                   those words, with `section` one section whole.",
    params(DoctrineQuery),
    responses(
        (status = 200, description = "The sections, and the rules asked for", body = Doctrine),
        (status = 401, description = "Unauthorized", body = ApiError)
    )
)]
pub async fn read_doctrine(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<DoctrineQuery>,
) -> Result<Json<Doctrine>, ApiError> {
    let context = guards::require_auth_context(&state, &headers).await?;
    let stored: Vec<Stored> = sqlx::query_as(
        "SELECT id, title, content, version FROM scoped_brain_entries
         WHERE organization_id = $1 AND scope = 'organization' AND status = 'active'
           AND tags ? 'doctrine'
         ORDER BY created_at, title",
    )
    .bind(context.organization.id)
    .fetch_all(&state.db)
    .await
    .map_err(ApiError::internal)?;
    let words: Vec<String> = query
        .q
        .as_deref()
        .unwrap_or_default()
        .split_whitespace()
        .map(str::to_lowercase)
        .collect();
    let mut rules = Vec::new();
    for section in &stored {
        if query.section == Some(section.id) {
            rules.push(DoctrineRule {
                section: section.title.clone(),
                text: section.content.clone(),
            });
        } else if !words.is_empty() && query.section.is_none() {
            rules.extend(matching(&section.title, &section.content, &words));
        }
    }
    let (rules, left_out) = if query.section.is_some() {
        (rules, 0)
    } else {
        fit(rules)
    };
    Ok(Json(Doctrine {
        sections: stored
            .iter()
            .map(|section| DoctrineSection {
                id: section.id,
                title: section.title.clone(),
                version: section.version,
                characters: i32::try_from(section.content.chars().count()).unwrap_or(i32::MAX),
            })
            .collect(),
        rules,
        left_out,
    }))
}

/// The rules of a section that hold every word. A rule is a list item with the lines under it, a table
/// row or a paragraph.
fn matching(title: &str, content: &str, words: &[String]) -> Vec<DoctrineRule> {
    let mut blocks: Vec<String> = Vec::new();
    let mut open = false;
    for line in content.lines() {
        let starts = ["- ", "* ", "|", "#"]
            .iter()
            .any(|mark| line.starts_with(mark));
        if line.trim().is_empty() {
            open = false;
        } else if let (true, false, Some(block)) = (open, starts, blocks.last_mut()) {
            block.push('\n');
            block.push_str(line);
        } else {
            blocks.push(line.to_string());
            open = true;
        }
    }
    blocks
        .into_iter()
        .filter(|block| !block.starts_with('#'))
        .filter(|block| {
            let text = block.to_lowercase();
            words.iter().all(|word| text.contains(word.as_str()))
        })
        .map(|text| DoctrineRule {
            section: title.to_string(),
            text,
        })
        .collect()
}

fn fit(rules: Vec<DoctrineRule>) -> (Vec<DoctrineRule>, usize) {
    let total = rules.len();
    let mut used = 0;
    let kept: Vec<DoctrineRule> = rules
        .into_iter()
        .take_while(|rule| {
            used += rule.text.len();
            used <= MAX_TEXT
        })
        .collect();
    let left_out = total - kept.len();
    (kept, left_out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rule_is_returned_whole_and_only_when_it_has_every_word() {
        let text =
            "## Git\n- Push at once.\n  Never to main.\n- Pull first.\n\n| Push | the row |\n";
        let found = matching("R/Git", text, &["push".into(), "main".into()]);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].text, "- Push at once.\n  Never to main.");
        assert_eq!(matching("R/Git", text, &["push".into()]).len(), 2);
        assert!(matching("R/Git", text, &["absent".into()]).is_empty());
    }

    #[test]
    fn an_answer_has_a_limit_and_says_what_it_left_out() {
        let rule = |n: usize| DoctrineRule {
            section: "R".into(),
            text: "x".repeat(n),
        };
        let (kept, left_out) = fit(vec![rule(MAX_TEXT), rule(1), rule(1)]);
        assert_eq!((kept.len(), left_out), (1, 2));
    }
}
