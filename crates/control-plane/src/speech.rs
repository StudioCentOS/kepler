//! Answers read aloud by a program of the machine Kepler runs on.
//!
//! `KEPLER_SPEECH_COMMAND` names the program and its arguments, split at the spaces. It gets the text on
//! its input and writes a WAV on its output, as `piper -m voice.onnx` does. No text leaves the machine,
//! and without the variable there is no voice.

use std::{process::Stdio, time::Duration};

use axum::{extract::State, http::HeaderMap, routing::get, Json, Router};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde::{Deserialize, Serialize};
use tokio::{io::AsyncWriteExt, process::Command, sync::Mutex};
use utoipa::ToSchema;

use crate::{api::auth::require_auth, error::ApiError, state::AppState};

const LONGEST_TEXT: usize = 600;
const LONGEST_WAIT: Duration = Duration::from_secs(20);

/// One voice at a time: a voice may take a whole core.
static SPEAKING: Mutex<()> = Mutex::const_new(());

pub fn router() -> Router<AppState> {
    Router::new().route("/api/v1/speech", get(speech_status).post(speak))
}

#[derive(Debug, Serialize, ToSchema)]
pub struct SpeechStatus {
    /// Whether this machine has a voice.
    pub available: bool,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct SpeakPayload {
    /// Six hundred letters at most.
    pub text: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct SpokenText {
    /// A WAV, in base64.
    pub wav: String,
}

fn command() -> Option<Vec<String>> {
    let line = std::env::var("KEPLER_SPEECH_COMMAND").ok()?;
    let parts: Vec<String> = line.split_whitespace().map(str::to_string).collect();
    (!parts.is_empty()).then_some(parts)
}

#[utoipa::path(
    get,
    path = "/api/v1/speech",
    tag = "speech",
    responses(
        (status = 200, description = "Whether answers can be read aloud", body = SpeechStatus),
        (status = 401, description = "Missing or invalid session", body = ApiError)
    )
)]
/// Whether this machine can read an answer aloud
pub async fn speech_status(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<SpeechStatus>, ApiError> {
    require_auth(&state, &headers).await?;
    Ok(Json(SpeechStatus {
        available: command().is_some(),
    }))
}

#[utoipa::path(
    post,
    path = "/api/v1/speech",
    tag = "speech",
    request_body = SpeakPayload,
    responses(
        (status = 200, description = "The words as sound", body = SpokenText),
        (status = 400, description = "Nothing to say, or too much", body = ApiError),
        (status = 401, description = "Missing or invalid session", body = ApiError),
        (status = 409, description = "This machine has no voice", body = ApiError),
        (status = 502, description = "The voice did not answer", body = ApiError)
    )
)]
/// A short text read aloud
pub async fn speak(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<SpeakPayload>,
) -> Result<Json<SpokenText>, ApiError> {
    require_auth(&state, &headers).await?;
    let text = payload
        .text
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if text.is_empty() {
        return Err(ApiError::validation("There is nothing to say."));
    }
    if text.chars().count() > LONGEST_TEXT {
        return Err(ApiError::validation("Six hundred letters at most."));
    }
    let command = command().ok_or_else(|| ApiError::conflict("This machine has no voice."))?;
    let _turn = SPEAKING.lock().await;
    let wav = say(&command, &text).await.map_err(|reason| {
        tracing::warn!(%reason, "the voice did not answer");
        ApiError::provider("The voice did not answer.")
    })?;
    Ok(Json(SpokenText {
        wav: STANDARD.encode(wav),
    }))
}

/// The text goes in by the input and never by the arguments, so no word of it is ever an option.
async fn say(command: &[String], text: &str) -> Result<Vec<u8>, String> {
    let mut child = Command::new(&command[0])
        .args(&command[1..])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|error| format!("it did not start: {error}"))?;
    let mut input = child.stdin.take().ok_or("it has no input")?;
    let line = format!("{text}\n");
    let output = tokio::time::timeout(LONGEST_WAIT, async {
        // A program that reads nothing closes its input: its answer says what happened.
        let _ = input.write_all(line.as_bytes()).await;
        drop(input);
        child.wait_with_output().await
    })
    .await
    .map_err(|_| "it took too long".to_string())?
    .map_err(|error| error.to_string())?;
    if !output.status.success() {
        return Err(format!("it ended with {}", output.status));
    }
    if !output.stdout.starts_with(b"RIFF") {
        return Err("it did not write a WAV".to_string());
    }
    Ok(output.stdout)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shell(script: &str) -> Vec<String> {
        ["sh", "-c", script].map(str::to_string).to_vec()
    }

    #[tokio::test]
    async fn the_words_go_in_by_the_input_and_a_wav_comes_out() {
        let wav = say(&shell("printf RIFF; cat"), "--help $(id)").await;
        assert_eq!(wav.expect("wav"), b"RIFF--help $(id)\n");
    }

    #[tokio::test]
    async fn a_voice_that_fails_or_writes_something_else_is_an_error() {
        assert!(say(&shell("printf RIFF; exit 3"), "hello").await.is_err());
        assert!(say(&shell("echo sorry"), "hello").await.is_err());
        assert!(say(&["/no/such/voice".to_string()], "hello").await.is_err());
    }
}
