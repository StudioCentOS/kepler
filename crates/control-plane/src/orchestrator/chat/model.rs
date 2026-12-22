//! The one model endpoint the Orchestrator speaks.
//!
//! It is configured, never hardcoded: `KEPLER_MODEL_BASE_URL`, `KEPLER_MODEL` and an optional
//! `KEPLER_MODEL_API_KEY`. The protocol is OpenAI chat-completions with `stream: true`, so the same
//! code works against OpenVidia on loopback, a gateway, or any compatible provider. Without the
//! configuration there is no model, and the caller says so instead of inventing an answer.

use std::sync::OnceLock;
use std::time::Duration;

use futures::stream::{Stream, StreamExt};
use serde_json::Value;

use super::ChatMessage;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const ERROR_BODY_LIMIT: usize = 400;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelConfig {
    /// The base URL, without a trailing slash. `/chat/completions` is appended.
    pub base_url: String,
    pub model: String,
    pub api_key: Option<String>,
}

impl ModelConfig {
    /// Reads the environment. Both the base URL and the model are required: half a configuration is
    /// no configuration, and a half-configured endpoint would fail on every turn.
    pub fn from_env() -> Option<Self> {
        Self::from_parts(
            std::env::var("KEPLER_MODEL_BASE_URL").ok(),
            std::env::var("KEPLER_MODEL").ok(),
            std::env::var("KEPLER_MODEL_API_KEY").ok(),
        )
    }

    pub fn from_parts(
        base_url: Option<String>,
        model: Option<String>,
        api_key: Option<String>,
    ) -> Option<Self> {
        let base_url = base_url?.trim().trim_end_matches('/').to_string();
        let model = model?.trim().to_string();
        if base_url.is_empty() || model.is_empty() {
            return None;
        }
        let api_key = api_key
            .map(|key| key.trim().to_string())
            .filter(|key| !key.is_empty());
        Some(Self {
            base_url,
            model,
            api_key,
        })
    }

    pub fn chat_completions_url(&self) -> String {
        format!("{}/chat/completions", self.base_url)
    }
}

fn client() -> &'static reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .connect_timeout(CONNECT_TIMEOUT)
            .build()
            .unwrap_or_default()
    })
}

/// Sends one request. An endpoint with no free place answers 429 and has not started the work, so
/// the same request is sent again after each of these waits, unless it asks for a longer one.
async fn post(config: &ModelConfig, body: &Value) -> Result<reqwest::Response, String> {
    let mut waits = [1, 3, 8, 20].into_iter();
    loop {
        let mut request = client().post(config.chat_completions_url()).json(body);
        if let Some(key) = &config.api_key {
            request = request.bearer_auth(key);
        }
        let response = request
            .send()
            .await
            .map_err(|error| format!("the model endpoint is unreachable: {error}"))?;
        let status = response.status();
        if status.is_success() {
            return Ok(response);
        }
        if status == reqwest::StatusCode::TOO_MANY_REQUESTS {
            let asked: Option<u64> = response
                .headers()
                .get(reqwest::header::RETRY_AFTER)
                .and_then(|value| value.to_str().ok())
                .and_then(|value| value.trim().parse().ok());
            let wait = waits.next().map(|wait| asked.unwrap_or(0).max(wait));
            if let Some(wait) = wait.filter(|wait| *wait <= 20) {
                tokio::time::sleep(Duration::from_secs(wait)).await;
                continue;
            }
        }
        let body = response.text().await.unwrap_or_default();
        let body = truncate(&body, ERROR_BODY_LIMIT);
        return Err(format!("the model endpoint answered {status}: {body}"));
    }
}

/// Opens the streamed completion. The request is sent here, so a rejected call is an error before
/// any token; the returned stream yields the text deltas as they arrive.
pub async fn open_stream(
    config: &ModelConfig,
    system_prompt: &str,
    history: &[ChatMessage],
) -> Result<impl Stream<Item = Result<String, String>>, String> {
    let mut messages = Vec::with_capacity(history.len() + 1);
    messages.push(serde_json::json!({"role": "system", "content": system_prompt}));
    for message in history {
        messages.push(serde_json::json!({
            "role": message.role,
            "content": message.content,
        }));
    }

    let body = serde_json::json!({
        "model": config.model,
        "stream": true,
        "messages": messages,
    });

    let response = post(config, &body).await?;
    Ok(parse_sse(response.bytes_stream()))
}

/// One whole answer without streaming, for callers that need a single bounded reply
/// (the decider questions in [`super::super::manipulator`]). Same endpoint, same
/// configuration rules as [`open_stream`]; an answer without message content is an error.
pub async fn complete(
    config: &ModelConfig,
    system_prompt: &str,
    history: &[ChatMessage],
) -> Result<String, String> {
    let mut messages = Vec::with_capacity(history.len() + 1);
    messages.push(serde_json::json!({"role": "system", "content": system_prompt}));
    for message in history {
        messages.push(serde_json::json!({
            "role": message.role,
            "content": message.content,
        }));
    }

    let body = serde_json::json!({
        "model": config.model,
        "stream": false,
        "messages": messages,
    });

    let response = post(config, &body).await?;
    let value: Value = response
        .json()
        .await
        .map_err(|error| format!("the model endpoint answered unreadable JSON: {error}"))?;
    completion_text(&value)
        .ok_or_else(|| "the model endpoint answered without message content".to_string())
}

/// The answer text of a non-streamed completion, when the shape carries one.
fn completion_text(value: &Value) -> Option<String> {
    value["choices"][0]["message"]["content"]
        .as_str()
        .map(str::to_string)
}

fn truncate(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text.to_string();
    }
    let mut out: String = text.chars().take(limit).collect();
    out.push('…');
    out
}

/// Parses `text/event-stream` chat-completions chunks. Only `choices[0].delta.content` is a token;
/// `[DONE]` ends the stream. A malformed line is skipped instead of breaking the turn: providers
/// send comments and usage frames that carry no text.
fn parse_sse<S, B, E>(stream: S) -> impl Stream<Item = Result<String, String>>
where
    S: Stream<Item = Result<B, E>> + Send + 'static,
    B: AsRef<[u8]> + Send + 'static,
    E: std::fmt::Display,
{
    struct State<S> {
        stream: std::pin::Pin<Box<S>>,
        buffer: String,
        eof: bool,
    }

    let state = State {
        stream: Box::pin(stream),
        buffer: String::new(),
        eof: false,
    };

    futures::stream::unfold(state, |mut state| async move {
        loop {
            if let Some(position) = state.buffer.find('\n') {
                let line = state.buffer[..position].trim_end_matches('\r').to_string();
                state.buffer.drain(..=position);
                if line.trim().is_empty() {
                    continue;
                }
                match data_line(&line) {
                    Some("[DONE]") => return None,
                    Some(text) => {
                        if let Some(token) = delta_text(text) {
                            return Some((Ok(token), state));
                        }
                    }
                    None => {}
                }
                continue;
            }

            if state.eof {
                return None;
            }

            match state.stream.next().await {
                Some(Ok(chunk)) => {
                    state
                        .buffer
                        .push_str(&String::from_utf8_lossy(chunk.as_ref()));
                }
                Some(Err(error)) => {
                    state.eof = true;
                    return Some((Err(format!("the model stream broke: {error}")), state));
                }
                None => {
                    state.eof = true;
                    // A final line without a newline still counts.
                    if !state.buffer.is_empty() {
                        state.buffer.push('\n');
                    }
                }
            }
        }
    })
}

fn data_line(line: &str) -> Option<&str> {
    line.trim_start().strip_prefix("data:").map(str::trim)
}

fn delta_text(data: &str) -> Option<String> {
    let value: Value = serde_json::from_str(data).ok()?;
    let text = value["choices"][0]["delta"]["content"].as_str()?;
    if text.is_empty() {
        return None;
    }
    Some(text.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn half_a_configuration_is_no_configuration() {
        assert!(ModelConfig::from_parts(None, Some("m".into()), None).is_none());
        assert!(ModelConfig::from_parts(Some("http://x".into()), None, None).is_none());
        assert!(ModelConfig::from_parts(Some("  ".into()), Some("m".into()), None).is_none());

        let config = ModelConfig::from_parts(
            Some("http://127.0.0.1:1919/v1/".into()),
            Some(" test-model ".into()),
            Some("  ".into()),
        )
        .expect("a complete configuration");
        assert_eq!(config.base_url, "http://127.0.0.1:1919/v1");
        assert_eq!(config.model, "test-model");
        assert!(config.api_key.is_none(), "an empty key is no key");
        assert_eq!(
            config.chat_completions_url(),
            "http://127.0.0.1:1919/v1/chat/completions"
        );
    }

    #[tokio::test]
    async fn a_busy_endpoint_is_asked_again_and_a_spent_quota_is_not() {
        use axum::http::{header::RETRY_AFTER, StatusCode};
        use axum::response::IntoResponse;
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;

        for (retry_after, answered, calls) in [("0", true, 2), ("3600", false, 1)] {
            let seen = Arc::new(AtomicUsize::new(0));
            let counter = seen.clone();
            let app = axum::Router::new().route(
                "/chat/completions",
                axum::routing::post(move || {
                    let first = counter.fetch_add(1, Ordering::SeqCst) == 0;
                    async move {
                        if first {
                            let wait = [(RETRY_AFTER, retry_after)];
                            return (StatusCode::TOO_MANY_REQUESTS, wait, "busy").into_response();
                        }
                        axum::Json(serde_json::json!({
                            "choices": [{ "message": { "content": "here" } }]
                        }))
                        .into_response()
                    }
                }),
            );
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
                .await
                .expect("port");
            let base = format!("http://{}", listener.local_addr().expect("address"));
            tokio::spawn(async move { axum::serve(listener, app).await });
            let config =
                ModelConfig::from_parts(Some(base), Some("m".into()), None).expect("configuration");
            let answer = complete(&config, "", &[]).await;
            assert_eq!(answer.is_ok(), answered, "{answer:?}");
            assert_eq!(seen.load(Ordering::SeqCst), calls);
        }
    }

    #[tokio::test]
    async fn reads_tokens_and_stops_at_done() {
        let chunks: Vec<Result<&'static [u8], std::io::Error>> = vec![
            Ok(b"data: {\"choices\":[{\"delta\":{\"content\":\"Ciao\"}}]}\n\n".as_ref()),
            Ok(b": keep-alive\n\n" as &[u8]),
            Ok(b"data: {\"choices\":[{\"delta\":{\"content\":\" mondo\"}}]}\n\n"),
            Ok(b"data: [DONE]\n\n"),
        ];
        let stream = parse_sse(futures::stream::iter(chunks));
        futures::pin_mut!(stream);
        assert_eq!(stream.next().await.unwrap().unwrap(), "Ciao");
        assert_eq!(stream.next().await.unwrap().unwrap(), " mondo");
        assert!(stream.next().await.is_none(), "DONE ends the stream");
    }

    #[tokio::test]
    async fn a_final_line_without_a_newline_is_not_lost() {
        let chunks: Vec<Result<&'static [u8], std::io::Error>> = vec![Ok(
            b"data: {\"choices\":[{\"delta\":{\"content\":\"fine\"}}]}" as &[u8],
        )];
        let stream = parse_sse(futures::stream::iter(chunks));
        futures::pin_mut!(stream);
        assert_eq!(stream.next().await.unwrap().unwrap(), "fine");
        assert!(stream.next().await.is_none());
    }

    #[test]
    fn completion_text_reads_the_message_content() {
        let value: Value =
            serde_json::from_str(r#"{"choices":[{"message":{"content":"yes"}}]}"#).expect("json");
        assert_eq!(completion_text(&value).as_deref(), Some("yes"));
        let streamed_shape: Value =
            serde_json::from_str(r#"{"choices":[{"delta":{"content":"ye"}}]}"#).expect("json");
        assert_eq!(completion_text(&streamed_shape), None);
    }
}
