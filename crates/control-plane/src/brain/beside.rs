//! A Brain that lives elsewhere, asked and never copied.
//!
//! `KEPLER_BRAIN_BESIDE` is `name=program`: the name the page shows, and a program that gets the question as its
//! last argument and prints `{"found": [{"title", "text", "when"}]}`. A company keeps its own Brain, with its
//! customers in it. Kepler shows what it answers to the person who set the server up, on the page, and keeps none of
//! it: it is in no table, no prompt and no log.

use axum::{
    extract::{Query, State},
    http::HeaderMap,
    routing::get,
    Json, Router,
};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

use crate::{error::ApiError, state::AppState, terminals};

const MOST: usize = 20;
const LONGEST: usize = 4_000;
const QUESTION: usize = 300;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct BesideNote {
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub text: String,
    /// When it was written, as that Brain says it.
    #[serde(default)]
    pub when: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct BesideAnswer {
    /// The name of the other Brain, when there is one for who asks.
    pub name: Option<String>,
    /// Why it did not answer.
    pub problem: Option<String>,
    pub found: Vec<BesideNote>,
}

#[derive(Debug, Deserialize, IntoParams)]
pub struct BesideQuestion {
    pub q: String,
}

#[derive(Deserialize)]
struct Printed {
    found: Vec<BesideNote>,
}

async fn ask(program: &str, question: &str) -> Result<Vec<BesideNote>, ApiError> {
    let question: String = question.chars().take(QUESTION).collect();
    // A space in front, so that no question is an option of the program.
    let text = terminals::run(program, &[&format!(" {question}")]).await?;
    let printed: Printed = terminals::printed(&text)?;
    let cut = |text: String, most: usize| text.chars().take(most).collect::<String>();
    Ok(printed
        .found
        .into_iter()
        .take(MOST)
        .map(|note| BesideNote {
            title: cut(note.title, 200),
            text: cut(note.text, LONGEST),
            when: note.when.map(|when| cut(when, 40)),
        })
        .collect())
}

/// What the Brain beside this one knows.
#[utoipa::path(
    get,
    path = "/api/v1/brain/beside",
    tag = "brain",
    params(BesideQuestion),
    responses(
        (status = 200, description = "Its notes, or no name when there is none for who asks", body = BesideAnswer),
        (status = 401, description = "Not signed in"),
    ),
    security(("bearer_token" = []))
)]
pub async fn ask_beside(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(question): Query<BesideQuestion>,
) -> Result<Json<BesideAnswer>, ApiError> {
    let set = terminals::for_the_owner(&state, &headers, "KEPLER_BRAIN_BESIDE").await?;
    let Some((name, program)) = set.as_deref().and_then(|set| set.split_once('=')) else {
        return Ok(Json(BesideAnswer {
            name: None,
            problem: None,
            found: Vec::new(),
        }));
    };
    let question = question.q.trim();
    let answer = if question.is_empty() {
        Ok(Vec::new())
    } else {
        ask(program, question).await
    };
    // The name goes with the problem too, so the page can say who does not answer.
    let (found, problem) = match answer {
        Ok(found) => (found, None),
        Err(error) => (Vec::new(), Some(error.message)),
    };
    Ok(Json(BesideAnswer {
        name: Some(name.to_string()),
        problem,
        found,
    }))
}

pub fn router() -> Router<AppState> {
    Router::new().route("/api/v1/brain/beside", get(ask_beside))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn an_answer_of_another_shape_is_never_quoted() {
        for text in [
            r#"{"found": "a customer"}"#,
            r#"{"found": [{"title": 1, "a customer": 2}, "a customer"]}"#,
        ] {
            let error = terminals::printed::<Printed>(text).err().expect("refused");
            assert!(!error.message.contains("customer"), "{}", error.message);
            assert!(error.message.contains("line 1"), "{}", error.message);
        }
    }

    #[tokio::test]
    async fn the_question_is_never_an_option_and_a_long_answer_is_cut() {
        let file = std::env::temp_dir().join(format!("kepler-beside-{}", uuid::Uuid::new_v4()));
        let long = "x".repeat(LONGEST + 9);
        std::fs::write(
            &file,
            format!("#!/bin/sh\necho \"{{\\\"found\\\":[{{\\\"title\\\":\\\"$#:$1\\\",\\\"text\\\":\\\"{long}\\\"}}]}}\"\n"),
        )
        .expect("program");
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).expect("mode");
        let found = ask(file.to_str().expect("path"), "--help me").await;
        let found = found.expect("found");
        assert_eq!(found[0].title, "1: --help me");
        assert_eq!(found[0].text.len(), LONGEST);
        std::fs::remove_file(&file).expect("clean");
    }
}
