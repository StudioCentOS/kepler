//! Project goals: an outcome a project works toward. Task cards link to a goal with `goalId`, and a
//! goal reports how many of its cards are done, so a board can show progress instead of a flat list.
//! A goal belongs to one project; deleting it leaves its cards in place.

use axum::{
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::get,
    Json, Router,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{
    api::auth::node_error,
    error::ApiError,
    project_cards::{auth_context, opt_str_port, require_writer_node, str_port},
    state::AppState,
};

/// A project holds this many goals at most, so a runaway client cannot fill a board.
const MAX_GOALS_PER_PROJECT: i64 = 200;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/goals", get(list_goals).post(create_goal))
        .route(
            "/api/v1/goals/{goal_id}",
            axum::routing::patch(patch_goal).delete(delete_goal),
        )
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow, ToSchema)]
pub struct GoalRecord {
    pub id: Uuid,
    #[serde(rename = "projectId")]
    pub project_id: Uuid,
    pub title: String,
    pub description: String,
    /// `open`, `done` or `dropped`.
    pub status: String,
    #[serde(rename = "dueDate", skip_serializing_if = "Option::is_none")]
    pub due_date: Option<String>,
    /// Cards linked to the goal.
    #[serde(rename = "cardCount")]
    pub card_count: i64,
    /// Linked cards whose status is `done`.
    #[serde(rename = "doneCount")]
    pub done_count: i64,
    #[serde(rename = "createdAt")]
    pub created_at: DateTime<Utc>,
    #[serde(rename = "updatedAt")]
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct GoalListResponse {
    pub goals: Vec<GoalRecord>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct GoalResponse {
    pub goal: GoalRecord,
}

#[derive(Debug, Deserialize)]
pub struct GoalQuery {
    #[serde(rename = "projectId")]
    project_id: Option<Uuid>,
}

const GOAL_SELECT: &str = "SELECT g.id, g.project_id, g.title, g.description, g.status, g.due_date, \
     (SELECT count(*) FROM project_task_cards c WHERE c.goal_id = g.id) AS card_count, \
     (SELECT count(*) FROM project_task_cards c WHERE c.goal_id = g.id AND c.status = 'done') AS done_count, \
     g.created_at, g.updated_at FROM project_goals g";

async fn load_goal(
    state: &AppState,
    organization_id: Uuid,
    goal_id: Uuid,
) -> Result<Option<GoalRecord>, sqlx::Error> {
    sqlx::query_as::<_, GoalRecord>(&format!(
        "{GOAL_SELECT} WHERE g.id = $1 AND g.organization_id = $2"
    ))
    .bind(goal_id)
    .bind(organization_id)
    .fetch_optional(&state.db)
    .await
}

/// The goal id when `raw` names a goal of this project in this organization, so a card can never
/// point at another project's goal.
pub(crate) async fn goal_of_project(
    db: &sqlx::PgPool,
    organization_id: Uuid,
    project_id: Uuid,
    raw: &str,
) -> Result<Option<Uuid>, sqlx::Error> {
    let Ok(goal_id) = raw.trim().parse::<Uuid>() else {
        return Ok(None);
    };
    sqlx::query_scalar(
        "SELECT id FROM project_goals WHERE id = $1 AND project_id = $2 AND organization_id = $3",
    )
    .bind(goal_id)
    .bind(project_id)
    .bind(organization_id)
    .fetch_optional(db)
    .await
}

fn valid_status(value: &str) -> bool {
    matches!(value, "open" | "done" | "dropped")
}

#[utoipa::path(
    get,
    path = "/api/v1/goals",
    tag = "goals",
    params(("projectId" = Option<String>, Query, description = "Only the goals of this project")),
    responses(
        (status = 200, description = "Goals with their card progress, oldest first", body = GoalListResponse),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn list_goals(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<GoalQuery>,
) -> Result<Json<GoalListResponse>, ApiError> {
    let Ok(context) = auth_context(&state, &headers).await else {
        return Err(ApiError::unauthorized("Authentication required"));
    };
    let visible = crate::api::guards::visible_projects(&state, &context).await?;
    let goals = sqlx::query_as::<_, GoalRecord>(&format!(
        "{GOAL_SELECT} WHERE g.organization_id = $1 AND ($2::uuid IS NULL OR g.project_id = $2) \
         AND ($3::uuid[] IS NULL OR g.project_id IS NULL OR g.project_id = ANY($3)) \
         ORDER BY g.created_at, g.id"
    ))
    .bind(context.organization.id)
    .bind(query.project_id)
    .bind(visible.ids())
    .fetch_all(&state.db)
    .await
    .map_err(ApiError::internal)?;
    Ok(Json(GoalListResponse { goals }))
}

#[utoipa::path(
    post,
    path = "/api/v1/goals",
    tag = "goals",
    request_body(content = serde_json::Value, description = "Fields: `title`, `projectId`, `description`, `dueDate`."),
    responses(
        (status = 201, description = "Goal created", body = GoalResponse),
        (status = 400, description = "Validation error", body = crate::api::auth::NodeErrorBody),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn create_goal(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    let context = match auth_context(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = require_writer_node(context.role, "goals:write") {
        return response;
    }
    let title = str_port(body.get("title"), 200);
    if title.chars().count() < 2 {
        return node_error(
            StatusCode::BAD_REQUEST,
            "Goal title must be at least 2 characters",
        );
    }
    let Some(project_id) = str_port(body.get("projectId"), 64).parse::<Uuid>().ok() else {
        return node_error(StatusCode::BAD_REQUEST, "Valid projectId is required");
    };
    let in_organization: Option<Uuid> =
        match sqlx::query_scalar("SELECT id FROM projects WHERE id = $1 AND organization_id = $2")
            .bind(project_id)
            .bind(context.organization.id)
            .fetch_optional(&state.db)
            .await
        {
            Ok(found) => found,
            Err(error) => return ApiError::internal(error).into_response(),
        };
    if in_organization.is_none()
        || !crate::governance::can_access_project_id(&state, &context, Some(project_id)).await
    {
        return node_error(StatusCode::BAD_REQUEST, "Valid projectId is required");
    }
    let existing: i64 =
        match sqlx::query_scalar("SELECT count(*) FROM project_goals WHERE project_id = $1")
            .bind(project_id)
            .fetch_one(&state.db)
            .await
        {
            Ok(count) => count,
            Err(error) => return ApiError::internal(error).into_response(),
        };
    if existing >= MAX_GOALS_PER_PROJECT {
        return node_error(StatusCode::BAD_REQUEST, "This project has too many goals");
    }
    let description = str_port(body.get("description"), 4000);
    let due_date = opt_str_port(body.get("dueDate"), 40);
    let goal_id: Uuid = match sqlx::query_scalar(
        "INSERT INTO project_goals (organization_id, project_id, title, description, due_date, created_by) \
         VALUES ($1, $2, $3, $4, $5, $6) RETURNING id",
    )
    .bind(context.organization.id)
    .bind(project_id)
    .bind(&title)
    .bind(&description)
    .bind(due_date.as_deref())
    .bind(context.user.id)
    .fetch_one(&state.db)
    .await
    {
        Ok(id) => id,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    match load_goal(&state, context.organization.id, goal_id).await {
        Ok(Some(goal)) => (StatusCode::CREATED, Json(GoalResponse { goal })).into_response(),
        Ok(None) => node_error(StatusCode::NOT_FOUND, "Goal not found"),
        Err(error) => ApiError::internal(error).into_response(),
    }
}

#[utoipa::path(
    patch,
    path = "/api/v1/goals/{goal_id}",
    tag = "goals",
    params(("goal_id" = String, Path, description = "Goal identifier")),
    request_body(content = serde_json::Value, description = "Fields: `title`, `description`, `status`, `dueDate`."),
    responses(
        (status = 200, description = "Goal updated", body = GoalResponse),
        (status = 400, description = "Validation error", body = crate::api::auth::NodeErrorBody),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "Goal not found", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn patch_goal(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(goal_id): Path<String>,
    Json(body): Json<Value>,
) -> Response {
    let context = match auth_context(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = require_writer_node(context.role, "goals:write") {
        return response;
    }
    let Ok(goal_uuid) = goal_id.parse::<Uuid>() else {
        return node_error(StatusCode::NOT_FOUND, "Goal not found");
    };
    let current = match load_goal(&state, context.organization.id, goal_uuid).await {
        Ok(Some(goal)) => goal,
        Ok(None) => return node_error(StatusCode::NOT_FOUND, "Goal not found"),
        Err(error) => return ApiError::internal(error).into_response(),
    };
    if !crate::governance::can_access_project_id(&state, &context, Some(current.project_id)).await {
        return node_error(StatusCode::NOT_FOUND, "Goal not found");
    }
    let presence = |key: &str| body.as_object().is_some_and(|map| map.contains_key(key));
    let title = if presence("title") {
        let next = str_port(body.get("title"), 200);
        if next.chars().count() < 2 {
            return node_error(
                StatusCode::BAD_REQUEST,
                "Goal title must be at least 2 characters",
            );
        }
        next
    } else {
        current.title.clone()
    };
    let description = if presence("description") {
        str_port(body.get("description"), 4000)
    } else {
        current.description.clone()
    };
    let status = if presence("status") {
        let next = str_port(body.get("status"), 20);
        if !valid_status(&next) {
            return node_error(
                StatusCode::BAD_REQUEST,
                "Goal status must be open, done or dropped",
            );
        }
        next
    } else {
        current.status.clone()
    };
    let due_date = if presence("dueDate") {
        opt_str_port(body.get("dueDate"), 40)
    } else {
        current.due_date.clone()
    };
    if let Err(error) = sqlx::query(
        "UPDATE project_goals SET title = $2, description = $3, status = $4, due_date = $5, \
         updated_at = now() WHERE id = $1 AND organization_id = $6",
    )
    .bind(goal_uuid)
    .bind(&title)
    .bind(&description)
    .bind(&status)
    .bind(due_date.as_deref())
    .bind(context.organization.id)
    .execute(&state.db)
    .await
    {
        return ApiError::internal(error).into_response();
    }
    match load_goal(&state, context.organization.id, goal_uuid).await {
        Ok(Some(goal)) => Json(GoalResponse { goal }).into_response(),
        Ok(None) => node_error(StatusCode::NOT_FOUND, "Goal not found"),
        Err(error) => ApiError::internal(error).into_response(),
    }
}

#[utoipa::path(
    delete,
    path = "/api/v1/goals/{goal_id}",
    tag = "goals",
    params(("goal_id" = String, Path, description = "Goal identifier")),
    responses(
        (status = 200, description = "Goal deleted; its cards stay, without a goal", body = crate::api::auth::OkResponse),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "Goal not found", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn delete_goal(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(goal_id): Path<String>,
) -> Response {
    let context = match auth_context(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = require_writer_node(context.role, "goals:write") {
        return response;
    }
    let Ok(goal_uuid) = goal_id.parse::<Uuid>() else {
        return node_error(StatusCode::NOT_FOUND, "Goal not found");
    };
    let current = match load_goal(&state, context.organization.id, goal_uuid).await {
        Ok(Some(goal)) => goal,
        Ok(None) => return node_error(StatusCode::NOT_FOUND, "Goal not found"),
        Err(error) => return ApiError::internal(error).into_response(),
    };
    if !crate::governance::can_access_project_id(&state, &context, Some(current.project_id)).await {
        return node_error(StatusCode::NOT_FOUND, "Goal not found");
    }
    match sqlx::query("DELETE FROM project_goals WHERE id = $1 AND organization_id = $2")
        .bind(goal_uuid)
        .bind(context.organization.id)
        .execute(&state.db)
        .await
    {
        Ok(result) if result.rows_affected() == 0 => {
            node_error(StatusCode::NOT_FOUND, "Goal not found")
        }
        Ok(_) => Json(crate::api::auth::OkResponse { ok: true }).into_response(),
        Err(error) => ApiError::internal(error).into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs only with `KEPLER_TEST_DATABASE_URL`, like the other PostgreSQL cases.
    #[tokio::test]
    async fn a_card_only_links_to_a_goal_of_its_own_project_and_survives_the_goal() {
        let Ok(url) = std::env::var("KEPLER_TEST_DATABASE_URL") else {
            eprintln!("KEPLER_TEST_DATABASE_URL is unset: skipping the goals case");
            return;
        };
        let pool = sqlx::PgPool::connect(&url).await.expect("test database");
        sqlx::migrate!("../../migrations")
            .run(&pool)
            .await
            .expect("migrations");
        let (organization, first, second) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        let user: Uuid = sqlx::query_scalar(
            "INSERT INTO users (email, password_hash) VALUES ($1, 'x') RETURNING id",
        )
        .bind(format!("goals-{organization}@example.test"))
        .fetch_one(&pool)
        .await
        .expect("user");
        sqlx::query("INSERT INTO organizations (id, name) VALUES ($1, 'goals')")
            .bind(organization)
            .execute(&pool)
            .await
            .expect("organization");
        for (id, key) in [(first, "goalsa"), (second, "goalsb")] {
            sqlx::query(
                "INSERT INTO projects (id, organization_id, name, key) VALUES ($1, $2, $3, $3)",
            )
            .bind(id)
            .bind(organization)
            .bind(key)
            .execute(&pool)
            .await
            .expect("project");
        }
        let goal: Uuid = sqlx::query_scalar(
            "INSERT INTO project_goals (organization_id, project_id, title, created_by) \
             VALUES ($1, $2, 'Ship the beta', $3) RETURNING id",
        )
        .bind(organization)
        .bind(first)
        .bind(user)
        .fetch_one(&pool)
        .await
        .expect("goal");

        // The goal is found from its own project and from no other.
        let raw = goal.to_string();
        assert_eq!(
            goal_of_project(&pool, organization, first, &raw)
                .await
                .expect("lookup"),
            Some(goal)
        );
        assert_eq!(
            goal_of_project(&pool, organization, second, &raw)
                .await
                .expect("lookup"),
            None
        );
        assert_eq!(
            goal_of_project(&pool, Uuid::new_v4(), first, &raw)
                .await
                .expect("lookup"),
            None
        );
        assert_eq!(
            goal_of_project(&pool, organization, first, "not-a-uuid")
                .await
                .expect("lookup"),
            None
        );

        // Two cards, one done: the goal reports one of two.
        for (key, status) in [("GOALSA-1", "done"), ("GOALSA-2", "todo")] {
            sqlx::query(
                "INSERT INTO project_task_cards (organization_id, project_id, key, title, status, created_by, goal_id) \
                 VALUES ($1, $2, $3, 'card', $4, $5, $6)",
            )
            .bind(organization)
            .bind(first)
            .bind(key)
            .bind(status)
            .bind(user)
            .bind(goal)
            .execute(&pool)
            .await
            .expect("card");
        }
        let (cards, done): (i64, i64) = sqlx::query_as(&format!(
            "SELECT card_count, done_count FROM ({GOAL_SELECT} WHERE g.id = $1) q"
        ))
        .bind(goal)
        .fetch_one(&pool)
        .await
        .expect("counts");
        assert_eq!((cards, done), (2, 1));

        // Deleting the goal keeps both cards, now without a goal.
        sqlx::query("DELETE FROM project_goals WHERE id = $1")
            .bind(goal)
            .execute(&pool)
            .await
            .expect("delete goal");
        let kept: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM project_task_cards WHERE project_id = $1 AND goal_id IS NULL",
        )
        .bind(first)
        .fetch_one(&pool)
        .await
        .expect("kept");
        assert_eq!(kept, 2);

        sqlx::query("DELETE FROM project_task_cards WHERE organization_id = $1")
            .bind(organization)
            .execute(&pool)
            .await
            .expect("cleanup cards");
        sqlx::query("DELETE FROM projects WHERE organization_id = $1")
            .bind(organization)
            .execute(&pool)
            .await
            .expect("cleanup projects");
        sqlx::query("DELETE FROM organizations WHERE id = $1")
            .bind(organization)
            .execute(&pool)
            .await
            .expect("cleanup organization");
        sqlx::query("DELETE FROM users WHERE id = $1")
            .bind(user)
            .execute(&pool)
            .await
            .expect("cleanup user");
    }
}
