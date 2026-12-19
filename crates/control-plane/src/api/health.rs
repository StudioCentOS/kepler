use std::time::Duration;

use axum::{extract::State, http::StatusCode, response::IntoResponse, Json};
use serde::Serialize;
use utoipa::ToSchema;

use crate::state::AppState;

#[derive(Debug, Serialize, ToSchema)]
pub struct HealthResponse {
    pub status: String,
    pub service: String,
}

#[utoipa::path(
    get,
    path = "/health",
    tag = "system",
    responses(
        (status = 200, description = "Service is healthy", body = HealthResponse)
    )
)]
pub async fn health() -> Json<HealthResponse> {
    Json(HealthResponse {
        status: "ok".to_string(),
        service: "kepler-control-plane".to_string(),
    })
}

#[utoipa::path(
    get,
    path = "/ready",
    tag = "system",
    responses(
        (status = 200, description = "The service can reach its database", body = HealthResponse),
        (status = 503, description = "The database does not answer", body = HealthResponse)
    )
)]
pub async fn ready(State(state): State<AppState>) -> impl IntoResponse {
    // Liveness says the process runs; readiness says it can do its work. A database that hangs must
    // not hang the probe, so the query has its own short timeout.
    let reachable = matches!(
        tokio::time::timeout(
            Duration::from_secs(3),
            sqlx::query("SELECT 1").execute(&state.db)
        )
        .await,
        Ok(Ok(_))
    );
    let (code, status) = if reachable {
        (StatusCode::OK, "ready")
    } else {
        (StatusCode::SERVICE_UNAVAILABLE, "database unreachable")
    };
    (
        code,
        Json(HealthResponse {
            status: status.to_string(),
            service: "kepler-control-plane".to_string(),
        }),
    )
}
