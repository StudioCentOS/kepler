//! Whether a skill is worth keeping: three requests it is meant for, each answered with it and without
//! it, and a judge that is not told which answer is which. Nothing is saved and no tool runs.

use std::time::Duration;

use axum::{extract::State, http::HeaderMap, Json};
use kepler_skills_engine::{parse_skill_markdown, SkillProvenance};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::error::ApiError;
use crate::orchestrator::chat::model::{self, ModelConfig};
use crate::orchestrator::chat::ChatMessage;
use crate::state::AppState;

const STEP: Duration = Duration::from_secs(90);
const WRITE_CASES: &str = "You test a skill for coding agents. Write three requests a person would really \
make that the skill is meant for: a plain one, one with a detail that makes it harder, and one where the \
usual mistake is easy to make. Each holds everything needed to answer in words, with no file to open. For \
each, say in one sentence what a good answer must contain. Do not name the skill in the requests. Answer \
with JSON alone: [{\"ask\": \"…\", \"expected\": \"…\"}]. Write in the language of the skill.";
const ANSWER: &str =
    "You are a coding agent. Say what you would do and give the result, in under 200 \
words. You have no tools here: never say that you ran something.";
const JUDGE: &str = "Two agents answered the same request. Say which answer does better what is asked for, \
judging only what a good answer must contain, never length or tone. Answer with JSON alone: \
{\"better\": \"A\" or \"B\" or \"same\", \"why\": \"what the better answer has and the other lacks, in one short sentence\"}. Write in \
the language of the request.";

#[derive(Debug, Deserialize, ToSchema)]
pub struct TrialPayload {
    /// The whole SKILL.md, saved or not.
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum TrialVerdict {
    Better,
    Same,
    Worse,
    // The model gave no answer that can be read.
    Unknown,
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TrialCase {
    pub ask: String,
    /// What a good answer must contain.
    pub expected: String,
    pub with_skill: String,
    pub without: String,
    pub verdict: TrialVerdict,
    pub why: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct TrialResponse {
    pub cases: Vec<TrialCase>,
}

#[derive(Debug, Deserialize, PartialEq)]
struct Case {
    ask: String,
    expected: String,
}

#[derive(Debug, Deserialize)]
struct Judged {
    better: String,
    #[serde(default)]
    why: String,
}

/// The JSON inside what a model says: after its thoughts, without the fence or the words around it.
fn json_of<T: serde::de::DeserializeOwned>(answer: &str, open: char, close: char) -> Option<T> {
    let answer = answer.rsplit("</think>").next().unwrap_or(answer);
    let (from, to) = (answer.find(open)?, answer.rfind(close)?);
    serde_json::from_str(answer.get(from..=to)?).ok()
}

/// What the judge said. Its sentence can break the JSON with a quote; the letter is read all the same.
fn judged(answer: &str) -> Option<Judged> {
    json_of(answer, '{', '}').or_else(|| {
        let (_, rest) = answer.split_once("\"better\"")?;
        let better = rest.split('"').nth(1)?.to_string();
        Some(Judged {
            better,
            why: String::new(),
        })
    })
}

/// The skill's answer is A in the even cases and B in the odd ones, so a judge that likes one letter
/// does not decide.
fn verdict(better: &str, case: usize) -> TrialVerdict {
    let ours = if case % 2 == 0 { "A" } else { "B" };
    match better.trim().to_ascii_uppercase().as_str() {
        "SAME" => TrialVerdict::Same,
        letter @ ("A" | "B") if letter == ours => TrialVerdict::Better,
        "A" | "B" => TrialVerdict::Worse,
        _ => TrialVerdict::Unknown,
    }
}

async fn ask(config: &ModelConfig, system: &str, request: &str) -> Result<String, String> {
    let asked = [ChatMessage::text("user", request)];
    tokio::time::timeout(STEP, model::complete(config, system, &asked))
        .await
        .map_err(|_| "The model took too long.".to_string())?
        .map(|answer| {
            let said = answer.rsplit("</think>").next().unwrap_or(&answer);
            said.trim().to_string()
        })
}

async fn try_case(config: &ModelConfig, skill: &str, number: usize, case: Case) -> TrialCase {
    let taught = format!("{ANSWER}\n\nFollow this skill:\n\n{skill}");
    let (with_skill, without) = tokio::join!(
        ask(config, &taught, &case.ask),
        ask(config, ANSWER, &case.ask)
    );
    let mut tried = TrialCase {
        ask: case.ask,
        expected: case.expected,
        with_skill: String::new(),
        without: String::new(),
        verdict: TrialVerdict::Unknown,
        why: String::new(),
    };
    match (with_skill, without) {
        (Ok(with_skill), Ok(without)) => (tried.with_skill, tried.without) = (with_skill, without),
        (Err(why), _) | (_, Err(why)) => {
            tried.why = why;
            return tried;
        }
    }
    let (a, b) = if number % 2 == 0 {
        (&tried.with_skill, &tried.without)
    } else {
        (&tried.without, &tried.with_skill)
    };
    let question = format!(
        "Request:\n{}\n\nA good answer must contain:\n{}\n\n--- Answer A\n{a}\n\n--- Answer B\n{b}",
        tried.ask, tried.expected
    );
    match ask(config, JUDGE, &question).await {
        Ok(answer) => match judged(&answer) {
            Some(judged) => {
                tried.verdict = verdict(&judged.better, number);
                tried.why = judged.why;
            }
            None => tried.why = "The judge gave no answer that can be read.".to_string(),
        },
        Err(why) => tried.why = why,
    }
    tried
}

#[utoipa::path(
    post,
    path = "/api/v1/library/trial",
    tag = "library",
    request_body = TrialPayload,
    responses(
        (status = 200, description = "Three requests, answered with the skill and without it", body = TrialResponse),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Not the owner", body = ApiError),
        (status = 422, description = "Not a skill", body = ApiError),
        (status = 501, description = "No library, or no model", body = ApiError),
        (status = 502, description = "The model did not write the requests", body = ApiError)
    )
)]
pub async fn try_skill(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<TrialPayload>,
) -> Result<Json<TrialResponse>, ApiError> {
    crate::library::open(&state, &headers).await?;
    let skill = payload.text.trim();
    let named = parse_skill_markdown(skill, SkillProvenance::default())
        .is_ok_and(|skill| !skill.description.is_empty());
    if !named || skill.chars().count() > 60_000 {
        return Err(ApiError::validation(
            "A skill starts with its name and what it is for.",
        ));
    }
    let config = ModelConfig::from_env()
        .ok_or_else(|| ApiError::not_configured("No model is set to try it with."))?;
    let written = ask(&config, WRITE_CASES, skill)
        .await
        .map_err(ApiError::provider)?;
    let cases = json_of::<Vec<Case>>(&written, '[', ']').unwrap_or_default();
    let Ok([first, second, third]) = <[Case; 3]>::try_from(cases) else {
        return Err(ApiError::provider(
            "The model did not write three requests. Try again.",
        ));
    };
    let (first, second, third) = tokio::join!(
        try_case(&config, skill, 0, first),
        try_case(&config, skill, 1, second),
        try_case(&config, skill, 2, third)
    );
    Ok(Json(TrialResponse {
        cases: vec![first, second, third],
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_judge_does_not_know_which_answer_had_the_skill() {
        assert_eq!(verdict("A", 0), TrialVerdict::Better);
        assert_eq!(verdict("A", 1), TrialVerdict::Worse);
        assert_eq!(verdict("b", 1), TrialVerdict::Better);
        assert_eq!(verdict("same", 1), TrialVerdict::Same);
        assert_eq!(verdict("both", 0), TrialVerdict::Unknown);
        let broken = r#"{"better": "B", "why": "A" has no tests"}"#;
        assert_eq!(judged(broken).expect("the letter").better, "B");
        assert!(judged("I cannot say").is_none());
    }

    #[test]
    fn the_cases_are_read_out_of_what_a_model_says() {
        let said = "<think>[no]</think>Here:\n```json\n[{\"ask\": \"Ship it\", \"expected\": \"Tests first\"}]\n```";
        let cases: Vec<Case> = json_of(said, '[', ']').expect("cases");
        assert_eq!(cases[0].ask, "Ship it");
        assert!(json_of::<Vec<Case>>("I cannot", '[', ']').is_none());
        assert!(json_of::<Vec<Case>>("] [", '[', ']').is_none());
    }
}
