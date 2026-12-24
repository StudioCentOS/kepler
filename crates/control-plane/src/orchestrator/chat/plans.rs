//! The plans of the conversations, in one list: what was asked, the orders, and how the work stands.
//!
//! A plan has no table of its own. It is the `plan` event of an answer, and the work it started is the
//! `dispatch` event of the same answer, so a plan read here and the card in the chat are one thing. A
//! deleted plan is marked in its event: it leaves the list, the conversation keeps it, and it can come
//! back.

use std::collections::HashMap;

use axum::{
    extract::{Path, Query, State},
    http::HeaderMap,
    Json,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::PgPool;
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use super::PlannedOrder;
use crate::api::guards;
use crate::error::ApiError;
use crate::orchestrator::orders::{validate_order, Order};
use crate::state::AppState;

/// How many plans the list shows, newest first.
const LISTED: i64 = 200;
/// The same bounds a launch has, so what is saved here can be started.
const MAX_ORDERS: usize = 20;
const MAX_ORDER_CHARS: usize = 8000;
/// How much of the request is shown above its plan.
const REQUEST_CHARS: i32 = 2000;

/// One worker's job of a plan that started.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PlanTask {
    pub task_id: String,
    pub title: String,
    pub status: String,
    pub summary: String,
}

/// A plan of a conversation.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ChatPlan {
    /// The answer that holds the plan.
    pub turn_id: Uuid,
    pub project_id: Option<Uuid>,
    pub conversation_id: Option<String>,
    /// What the person asked, as they wrote it.
    pub request: String,
    pub created_at: DateTime<Utc>,
    /// Every order can be started.
    pub valid: bool,
    /// Why it cannot, one line per reason.
    pub problems: Vec<String>,
    /// The text of each order.
    pub orders: Vec<String>,
    /// The run it started, when it did.
    pub run_id: Option<Uuid>,
    pub run_status: Option<String>,
    pub tasks: Vec<PlanTask>,
    pub deleted_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ChatPlansResponse {
    pub plans: Vec<ChatPlan>,
}

#[derive(Debug, Deserialize, IntoParams)]
pub struct ListPlansParams {
    /// Only the deleted ones, instead of the others.
    #[serde(default)]
    pub deleted: bool,
}

/// A change to a plan. A field that is absent stays as it is.
#[derive(Debug, Deserialize, ToSchema)]
pub struct ChatPlanPatch {
    /// `true` takes it out of the list, `false` puts it back.
    pub deleted: Option<bool>,
    /// The orders, rewritten. Refused once the plan has started.
    pub orders: Option<Vec<String>>,
}

#[derive(sqlx::FromRow)]
struct PlanRow {
    turn_id: Uuid,
    project_id: Option<Uuid>,
    conversation_id: Option<String>,
    request: Option<String>,
    created_at: DateTime<Utc>,
    plan: Value,
    dispatch: Option<Value>,
}

/// Reads one order: the order itself when it can be started, and what is shown either way.
pub(super) fn read_order(index: usize, text: String) -> (PlannedOrder, Option<Order>) {
    match validate_order(&text) {
        Ok(order) => (
            PlannedOrder {
                index,
                text,
                valid: true,
                goal: order.goal.clone(),
                files: order.files.clone(),
                violations: Vec::new(),
            },
            Some(order),
        ),
        Err(violations) => (
            PlannedOrder {
                index,
                text,
                valid: false,
                goal: String::new(),
                files: Vec::new(),
                violations: violations.into_iter().map(Into::into).collect(),
            },
            None,
        ),
    }
}

fn text_of(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_string()
}

/// The entries of an array field, or none.
fn items<'a>(value: &'a Value, field: &str) -> impl Iterator<Item = &'a Value> {
    value[field].as_array().into_iter().flatten()
}

fn run_of(dispatch: &Value) -> Option<Uuid> {
    dispatch["run_id"].as_str()?.parse().ok()
}

fn task_ids(dispatch: &Value) -> impl Iterator<Item = Uuid> + '_ {
    items(dispatch, "tasks").filter_map(|task| task["task_id"].as_str()?.parse().ok())
}

async fn read_plans(
    pool: &PgPool,
    organization_id: Uuid,
    turn_id: Option<Uuid>,
    deleted: Option<bool>,
    projects: Option<&[Uuid]>,
) -> Result<Vec<ChatPlan>, sqlx::Error> {
    let rows: Vec<PlanRow> = sqlx::query_as(
        "SELECT t.id AS turn_id, t.project_id, t.conversation_id, e.created_at, e.payload AS plan, \
           (SELECT left(q.content, $5) FROM orchestrator_turns q \
             WHERE q.organization_id = t.organization_id AND q.conversation_id = t.conversation_id \
               AND q.role = 'user' AND q.created_at <= t.created_at \
             ORDER BY q.created_at DESC LIMIT 1) AS request, \
           (SELECT d.payload FROM orchestrator_events d \
             WHERE d.turn_id = t.id AND d.kind = 'dispatch' ORDER BY d.id DESC LIMIT 1) AS dispatch \
         FROM orchestrator_events e JOIN orchestrator_turns t ON t.id = e.turn_id \
         WHERE t.organization_id = $1 AND e.kind = 'plan' \
           AND ($2::uuid IS NULL OR t.id = $2) \
           AND ($3::boolean IS NULL OR (e.payload ? 'deleted_at') = $3) \
           AND ($4::uuid[] IS NULL OR t.project_id IS NULL OR t.project_id = ANY($4)) \
         ORDER BY e.id DESC LIMIT $6",
    )
    .bind(organization_id)
    .bind(turn_id)
    .bind(deleted)
    .bind(projects)
    .bind(REQUEST_CHARS)
    .bind(LISTED)
    .fetch_all(pool)
    .await?;

    let runs: Vec<Uuid> = rows
        .iter()
        .filter_map(|row| row.dispatch.as_ref().and_then(run_of))
        .collect();
    let run_status: HashMap<Uuid, String> = sqlx::query_as::<_, (Uuid, String)>(
        "SELECT r.id, r.status FROM runs r JOIN projects p ON p.id = r.project_id \
         WHERE p.organization_id = $1 AND r.id = ANY($2)",
    )
    .bind(organization_id)
    .bind(&runs)
    .fetch_all(pool)
    .await?
    .into_iter()
    .collect();
    let tasks: Vec<Uuid> = rows
        .iter()
        .filter_map(|row| row.dispatch.as_ref())
        .flat_map(task_ids)
        .collect();
    let task_state: HashMap<Uuid, (String, String)> =
        sqlx::query_as::<_, (Uuid, String, Option<String>)>(
            "SELECT t.id, t.status, t.result_summary FROM tasks t JOIN runs r ON r.id = t.run_id \
             JOIN projects p ON p.id = r.project_id \
             WHERE p.organization_id = $1 AND t.id = ANY($2)",
        )
        .bind(organization_id)
        .bind(&tasks)
        .fetch_all(pool)
        .await?
        .into_iter()
        .map(|(id, status, summary)| (id, (status, summary.unwrap_or_default())))
        .collect();

    Ok(rows
        .into_iter()
        .map(|row| {
            let dispatch = row.dispatch.unwrap_or(Value::Null);
            let run_id = run_of(&dispatch);
            let started = items(&dispatch, "tasks")
                .map(|task| {
                    let known = task["task_id"]
                        .as_str()
                        .and_then(|id| id.parse().ok())
                        .and_then(|id: Uuid| task_state.get(&id));
                    PlanTask {
                        task_id: text_of(&task["task_id"]),
                        title: text_of(&task["title"]),
                        status: known
                            .map_or_else(|| "pending".to_string(), |(status, _)| status.clone()),
                        summary: known
                            .map(|(_, summary)| summary.clone())
                            .unwrap_or_default(),
                    }
                })
                .collect();
            ChatPlan {
                turn_id: row.turn_id,
                project_id: row.project_id,
                conversation_id: row.conversation_id,
                request: row.request.unwrap_or_default(),
                created_at: row.created_at,
                valid: row.plan["valid"] == true,
                problems: items(&row.plan, "orders")
                    .flat_map(|order| items(order, "violations"))
                    .map(|violation| text_of(&violation["message"]))
                    .collect(),
                orders: items(&row.plan, "orders")
                    .map(|order| text_of(&order["text"]))
                    .collect(),
                run_status: run_id.and_then(|id| run_status.get(&id).cloned()),
                run_id,
                tasks: started,
                deleted_at: row.plan["deleted_at"]
                    .as_str()
                    .and_then(|at| at.parse().ok()),
            }
        })
        .collect())
}

#[utoipa::path(
    get,
    path = "/api/v1/orchestrator/plans",
    tag = "orchestrator",
    params(ListPlansParams),
    responses(
        (status = 200, description = "The plans of every project the caller can open, newest first", body = ChatPlansResponse),
        (status = 401, description = "Unauthorized", body = ApiError)
    )
)]
pub async fn list_plans(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(params): Query<ListPlansParams>,
) -> Result<Json<ChatPlansResponse>, ApiError> {
    let context = guards::require_auth_context(&state, &headers).await?;
    let visible = guards::visible_projects(&state, &context).await?;
    let plans = read_plans(
        &state.db,
        context.organization.id,
        None,
        Some(params.deleted),
        visible.ids().as_deref(),
    )
    .await
    .map_err(ApiError::internal)?;
    Ok(Json(ChatPlansResponse { plans }))
}

#[utoipa::path(
    patch,
    path = "/api/v1/orchestrator/plans/{turn_id}",
    tag = "orchestrator",
    params(("turn_id" = Uuid, Path, description = "The answer that holds the plan")),
    request_body = ChatPlanPatch,
    responses(
        (status = 200, description = "The plan after the change", body = ChatPlan),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "The role cannot change plans", body = ApiError),
        (status = 404, description = "No such plan", body = ApiError),
        (status = 409, description = "The plan has started: its orders stay as they are", body = ApiError),
        (status = 422, description = "Not 1 to 20 orders of a readable length", body = ApiError)
    )
)]
pub async fn update_plan(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(turn_id): Path<Uuid>,
    Json(patch): Json<ChatPlanPatch>,
) -> Result<Json<ChatPlan>, ApiError> {
    let context = guards::require_auth_context(&state, &headers).await?;
    let visible = guards::visible_projects(&state, &context).await?;
    let ids = visible.ids();
    let organization_id = context.organization.id;
    let read = || {
        read_plans(
            &state.db,
            organization_id,
            Some(turn_id),
            None,
            ids.as_deref(),
        )
    };
    let not_found = || ApiError::not_found("There is no such plan.");
    let plan = read()
        .await
        .map_err(ApiError::internal)?
        .pop()
        .ok_or_else(not_found)?;
    if !context.role.can_create_project() {
        return Err(ApiError::forbidden("Viewers have read-only access"));
    }

    if let Some(orders) = patch.orders {
        let readable =
            |text: &String| !text.trim().is_empty() && text.chars().count() <= MAX_ORDER_CHARS;
        if orders.is_empty() || orders.len() > MAX_ORDERS || !orders.iter().all(readable) {
            return Err(ApiError::validation(
                "A plan has 1 to 20 orders, none of them empty.",
            ));
        }
        let planned: Vec<PlannedOrder> = orders
            .into_iter()
            .enumerate()
            .map(|(index, text)| read_order(index + 1, text).0)
            .collect();
        let change = json!({
            "valid": planned.iter().all(|order| order.valid),
            "orders": planned,
        });
        // Asked in the same statement: a launch may have started it in the meantime.
        let changed = sqlx::query(
            "UPDATE orchestrator_events e SET payload = e.payload || $2 \
             WHERE e.turn_id = $1 AND e.kind = 'plan' AND NOT EXISTS \
               (SELECT 1 FROM orchestrator_events d WHERE d.turn_id = $1 AND d.kind = 'dispatch')",
        )
        .bind(plan.turn_id)
        .bind(change)
        .execute(&state.db)
        .await
        .map_err(ApiError::internal)?;
        if changed.rows_affected() == 0 {
            return Err(ApiError::conflict(
                "This plan has started: its orders cannot change.",
            ));
        }
    }
    if let Some(deleted) = patch.deleted {
        sqlx::query(
            "UPDATE orchestrator_events SET payload = CASE WHEN $2 \
               THEN payload || jsonb_build_object('deleted_at', $3::text) \
               ELSE payload - 'deleted_at' END \
             WHERE turn_id = $1 AND kind = 'plan'",
        )
        .bind(plan.turn_id)
        .bind(deleted)
        .bind(Utc::now().to_rfc3339())
        .execute(&state.db)
        .await
        .map_err(ApiError::internal)?;
    }
    let plan = read()
        .await
        .map_err(ApiError::internal)?
        .pop()
        .ok_or_else(not_found)?;
    Ok(Json(plan))
}

/// Ties a launch pressed by a person to the plan it came from, so the plan reads as started in the
/// chat and in the list, also after the window closes. A plan of another project is left alone.
pub async fn record_launch(
    pool: &PgPool,
    organization_id: Uuid,
    project_id: Uuid,
    turn_id: Uuid,
    run_id: Uuid,
    tasks: &[(Uuid, String, String)],
) -> Result<(), sqlx::Error> {
    let tasks: Vec<Value> = tasks
        .iter()
        .map(|(id, title, agent)| json!({ "task_id": id, "title": title, "agent": agent }))
        .collect();
    sqlx::query(
        "INSERT INTO orchestrator_events (turn_id, kind, payload) \
         SELECT t.id, 'dispatch', $4 FROM orchestrator_turns t \
         WHERE t.id = $1 AND t.organization_id = $2 AND (t.project_id = $3 OR t.project_id IS NULL) \
           AND EXISTS (SELECT 1 FROM orchestrator_events e WHERE e.turn_id = t.id AND e.kind = 'plan')",
    )
    .bind(turn_id)
    .bind(organization_id)
    .bind(project_id)
    .bind(json!({ "turn_id": turn_id, "run_id": run_id, "tasks": tasks }))
    .execute(pool)
    .await?;
    Ok(())
}
