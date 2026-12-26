//! The person's own data, as one JSON document. A signed-in user can download everything Kepler
//! holds about their account: the profile, the organizations they belong to, the projects they own,
//! the cards, goals and messages they created, and the notifications and push devices tied to them.
//! Secrets stay out: no password hash, no session token hash, no push key material.

use axum::{extract::State, http::HeaderMap, routing::get, Json, Router};
use serde_json::{json, Value};
use sqlx::Row;

use crate::{error::ApiError, project_cards::auth_context, state::AppState};

pub fn router() -> Router<AppState> {
    Router::new().route("/api/v1/account/export", get(export_account))
}

/// Rows of one query as a JSON array. The query returns a single `jsonb` column named `rows`.
async fn rows(state: &AppState, sql: &str, user_id: uuid::Uuid) -> Result<Value, ApiError> {
    let row = sqlx::query(sql)
        .bind(user_id)
        .fetch_one(&state.db)
        .await
        .map_err(ApiError::internal)?;
    Ok(row
        .try_get::<Value, _>("rows")
        .unwrap_or_else(|_| json!([])))
}

#[utoipa::path(
    get,
    path = "/api/v1/account/export",
    tag = "account",
    responses(
        (status = 200, description = "Everything held about the signed-in account", body = serde_json::Value),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn export_account(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    let Ok(context) = auth_context(&state, &headers).await else {
        return Err(ApiError::unauthorized("Authentication required"));
    };
    let user_id = context.user.id;

    let profile =
        sqlx::query("SELECT to_jsonb(u) - 'password_hash' AS profile FROM users u WHERE u.id = $1")
            .bind(user_id)
            .fetch_one(&state.db)
            .await
            .map_err(ApiError::internal)?
            .try_get::<Value, _>("profile")
            .map_err(ApiError::internal)?;

    let memberships = rows(
        &state,
        "SELECT coalesce(jsonb_agg(to_jsonb(m) ORDER BY m.created_at), '[]'::jsonb) AS rows \
         FROM memberships m WHERE m.user_id = $1",
        user_id,
    )
    .await?;
    // Only when a session was opened and when it ends: the token hash would let nobody sign in, but
    // it has no use in an export either.
    let sessions = rows(
        &state,
        "SELECT coalesce(jsonb_agg(jsonb_build_object('id', s.id, 'createdAt', s.created_at, \
         'expiresAt', s.expires_at) ORDER BY s.created_at), '[]'::jsonb) AS rows \
         FROM sessions s WHERE s.user_id = $1",
        user_id,
    )
    .await?;
    let projects = rows(
        &state,
        "SELECT coalesce(jsonb_agg(to_jsonb(p) ORDER BY p.created_at), '[]'::jsonb) AS rows \
         FROM projects p WHERE p.owner_id = $1",
        user_id,
    )
    .await?;
    let cards = rows(
        &state,
        "SELECT coalesce(jsonb_agg(to_jsonb(c) ORDER BY c.created_at), '[]'::jsonb) AS rows \
         FROM project_task_cards c WHERE c.created_by = $1 OR c.assignee_user_id = $1",
        user_id,
    )
    .await?;
    let goals = rows(
        &state,
        "SELECT coalesce(jsonb_agg(to_jsonb(g) ORDER BY g.created_at), '[]'::jsonb) AS rows \
         FROM project_goals g WHERE g.created_by = $1",
        user_id,
    )
    .await?;
    // The words of the person's requests, the personal ones too.
    let requests = rows(
        &state,
        "SELECT coalesce(jsonb_agg(to_jsonb(r) ORDER BY r.card_id), '[]'::jsonb) AS rows \
         FROM card_requests r WHERE r.owner_id = $1",
        user_id,
    )
    .await?;
    let messages = rows(
        &state,
        "SELECT coalesce(jsonb_agg(to_jsonb(m) ORDER BY m.created_at), '[]'::jsonb) AS rows \
         FROM project_messages m WHERE m.created_by = $1",
        user_id,
    )
    .await?;
    let notifications = rows(
        &state,
        "SELECT coalesce(jsonb_agg(to_jsonb(n) ORDER BY n.created_at), '[]'::jsonb) AS rows \
         FROM notifications n WHERE n.assigned_user_id = $1",
        user_id,
    )
    .await?;
    // A device is listed by when it subscribed and what it was; its endpoint and keys are not.
    let push_devices = rows(
        &state,
        "SELECT coalesce(jsonb_agg(jsonb_build_object('id', d.id, 'userAgent', d.user_agent, \
         'createdAt', d.created_at) ORDER BY d.created_at), '[]'::jsonb) AS rows \
         FROM push_subscriptions d WHERE d.user_id = $1",
        user_id,
    )
    .await?;

    Ok(Json(json!({
        "exportedAt": chrono::Utc::now(),
        "account": profile,
        "memberships": memberships,
        "sessions": sessions,
        "projectsOwned": projects,
        "taskCards": cards,
        "goals": goals,
        "requests": requests,
        "messages": messages,
        "notifications": notifications,
        "pushDevices": push_devices,
    })))
}
