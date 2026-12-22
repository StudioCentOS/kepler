//! One process for every agent of the machine: the same JSON-RPC answers over HTTP instead of stdio.
//!
//! The process holds a session, so the port is open to this machine only, every request carries the
//! token of the person who started it, and a request sent by a web page is refused.

use std::net::SocketAddr;
use std::sync::Arc;

use anyhow::{bail, Context};
use axum::{
    extract::{DefaultBodyLimit, State},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::post,
    Json, Router,
};
use serde_json::{json, Value};

use crate::Server;

/// Shortest token accepted: a guessable one would hand the session to any local program.
pub const MIN_TOKEN_CHARS: usize = 32;
const MAX_BODY_BYTES: usize = 1024 * 1024;

struct Shared {
    server: Server,
    token: String,
}

/// The address to listen on. Only a loopback one: the session must not be reachable from a network.
pub fn check_address(raw: &str) -> anyhow::Result<SocketAddr> {
    let address: SocketAddr = raw
        .parse()
        .with_context(|| format!("--http wants an address like 127.0.0.1:18081, not {raw}"))?;
    if !address.ip().is_loopback() {
        bail!("--http listens on this machine only: use 127.0.0.1 or [::1]");
    }
    Ok(address)
}

/// `POST /mcp`: one JSON-RPC message in, one JSON answer out.
pub fn router(server: Server, token: String) -> anyhow::Result<Router> {
    if token.chars().count() < MIN_TOKEN_CHARS {
        bail!("KEPLER_MCP_HTTP_TOKEN must have at least {MIN_TOKEN_CHARS} characters");
    }
    // Any other method on the route answers 405, which tells a client there is no event stream.
    Ok(Router::new()
        .route("/mcp", post(message))
        .layer(DefaultBodyLimit::max(MAX_BODY_BYTES))
        .with_state(Arc::new(Shared { server, token })))
}

async fn message(
    State(shared): State<Arc<Shared>>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    // Agents send no Origin. A browser always does on a POST, and no page may drive Kepler.
    if headers.contains_key(header::ORIGIN) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let sent = headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .unwrap_or("");
    if !same(sent, &shared.token) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let Ok(message) = serde_json::from_slice::<Value>(&body) else {
        let error = json!({"jsonrpc": "2.0", "id": null,
            "error": {"code": -32700, "message": "parse error"}});
        return (StatusCode::BAD_REQUEST, Json(error)).into_response();
    };
    match shared.server.handle(message).await {
        Some(answer) => Json(answer).into_response(),
        None => StatusCode::ACCEPTED.into_response(),
    }
}

/// Compares every byte, so the time taken does not tell how much of the token was right.
fn same(sent: &str, token: &str) -> bool {
    sent.len() == token.len()
        && sent
            .bytes()
            .zip(token.bytes())
            .fold(0, |difference, (a, b)| difference | (a ^ b))
            == 0
}
