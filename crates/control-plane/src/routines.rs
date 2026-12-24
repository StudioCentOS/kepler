//! Routines (R4c): standing prompts that start by hand, on a clock, or when a board
//! card changes state. Trigger parsing and due checks are pure ports of Node's
//! `schedule.ts`; the runner asks the Orchestrator, holds the plan for a human when
//! auto-launch is off, and otherwise dispatches through the existing orchestrator path.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use axum::{
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use chrono::{DateTime, Local, TimeZone, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{
    api::auth::node_error, error::ApiError, orchestrator::orders::validate_order,
    project_cards::CardRecord, state::AppState,
};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/routines", get(list_routines).post(create_routine))
        .route("/api/v1/routines/away", get(away_report))
        .route(
            "/api/v1/routines/{routine_id}",
            axum::routing::patch(patch_routine).delete(delete_routine),
        )
        .route(
            "/api/v1/routines/{routine_id}/run",
            post(run_routine_handler),
        )
        .route(
            "/api/v1/routines/{routine_id}/runs/{run_id}/launch",
            post(launch_run_handler),
        )
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(tag = "kind")]
pub enum RoutineTrigger {
    #[serde(rename = "manual")]
    Manual,
    #[serde(rename = "every")]
    Every { minutes: i64 },
    #[serde(rename = "daily")]
    Daily { hour: i64, minute: i64 },
    #[serde(rename = "card_failed")]
    CardFailed,
    #[serde(rename = "card_ready")]
    CardReady,
}

impl RoutineTrigger {
    pub fn kind(&self) -> &'static str {
        match self {
            RoutineTrigger::Manual => "manual",
            RoutineTrigger::Every { .. } => "every",
            RoutineTrigger::Daily { .. } => "daily",
            RoutineTrigger::CardFailed => "card_failed",
            RoutineTrigger::CardReady => "card_ready",
        }
    }
}

fn int_value(value: Option<&Value>) -> Option<i64> {
    match value {
        Some(Value::Number(number)) => number.as_i64().or_else(|| {
            number
                .as_f64()
                .filter(|f| f.fract() == 0.0)
                .map(|f| f as i64)
        }),
        _ => None,
    }
}

/// Port of Node's `parseTrigger`: unknown or out-of-range shapes are refused whole.
pub(crate) fn parse_trigger(value: Option<&Value>) -> Option<RoutineTrigger> {
    let object = value?.as_object()?;
    let kind = object.get("kind")?.as_str()?;
    match kind {
        "manual" => Some(RoutineTrigger::Manual),
        "card_failed" => Some(RoutineTrigger::CardFailed),
        "card_ready" => Some(RoutineTrigger::CardReady),
        "every" => {
            let minutes = int_value(object.get("minutes"))?;
            (15..=10080)
                .contains(&minutes)
                .then_some(RoutineTrigger::Every { minutes })
        }
        "daily" => {
            let hour = int_value(object.get("hour"))?;
            let minute = int_value(object.get("minute"))?;
            ((0..=23).contains(&hour) && (0..=59).contains(&minute))
                .then_some(RoutineTrigger::Daily { hour, minute })
        }
        _ => None,
    }
}

/// Port of Node's `isDue` (schedule.ts): every = elapsed since last run (or creation);
/// daily = today's local wall-clock time reached and not yet fired today.
pub(crate) fn is_due(
    trigger: &RoutineTrigger,
    last_run_at: Option<DateTime<Utc>>,
    created_at: DateTime<Utc>,
    now: DateTime<Utc>,
) -> bool {
    let last = last_run_at.unwrap_or(created_at);
    match trigger {
        RoutineTrigger::Every { minutes } => {
            now.signed_duration_since(last) >= chrono::Duration::minutes(*minutes)
        }
        RoutineTrigger::Daily { hour, minute } => {
            let now_local = now.with_timezone(&Local);
            let Some(today) = now_local.date_naive().and_hms_opt(
                u32::try_from(*hour).unwrap_or(0),
                u32::try_from(*minute).unwrap_or(0),
                0,
            ) else {
                return false;
            };
            let Some(today_instant) = Local
                .from_local_datetime(&today)
                .single()
                .map(|local| local.with_timezone(&Utc))
            else {
                return false;
            };
            now >= today_instant && last < today_instant
        }
        _ => false,
    }
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct RoutineRunRecord {
    pub id: Uuid,
    pub at: DateTime<Utc>,
    pub reason: String,
    pub outcome: String,
    pub detail: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub orders: Option<Vec<String>>,
    #[serde(rename = "cardKeys", skip_serializing_if = "Option::is_none")]
    pub card_keys: Option<Vec<String>>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct RoutineRecord {
    pub id: Uuid,
    #[serde(skip)]
    pub organization_id: Uuid,
    #[serde(rename = "projectId")]
    pub project_id: Uuid,
    pub name: String,
    pub prompt: String,
    pub trigger: RoutineTrigger,
    #[serde(rename = "autoLaunch")]
    pub auto_launch: bool,
    #[serde(rename = "maxLaunchesPerDay")]
    pub max_launches_per_day: i32,
    pub paused: bool,
    #[serde(rename = "createdBy")]
    pub created_by: Uuid,
    #[serde(rename = "createdAt")]
    pub created_at: DateTime<Utc>,
    #[serde(rename = "lastRunAt", skip_serializing_if = "Option::is_none")]
    pub last_run_at: Option<DateTime<Utc>>,
    pub history: Vec<RoutineRunRecord>,
}

#[derive(sqlx::FromRow)]
struct RoutineRow {
    id: Uuid,
    organization_id: Uuid,
    project_id: Uuid,
    name: String,
    prompt: String,
    trigger_kind: String,
    trigger_minutes: Option<i32>,
    trigger_hour: Option<i32>,
    trigger_minute: Option<i32>,
    auto_launch: bool,
    max_launches_per_day: i32,
    paused: bool,
    created_by: Uuid,
    last_run_at: Option<DateTime<Utc>>,
    created_at: DateTime<Utc>,
}

impl RoutineRow {
    fn trigger(&self) -> RoutineTrigger {
        match self.trigger_kind.as_str() {
            "every" => RoutineTrigger::Every {
                minutes: i64::from(self.trigger_minutes.unwrap_or(60)),
            },
            "daily" => RoutineTrigger::Daily {
                hour: i64::from(self.trigger_hour.unwrap_or(9)),
                minute: i64::from(self.trigger_minute.unwrap_or(0)),
            },
            "card_failed" => RoutineTrigger::CardFailed,
            "card_ready" => RoutineTrigger::CardReady,
            _ => RoutineTrigger::Manual,
        }
    }

    fn into_record(self, history: Vec<RoutineRunRecord>) -> RoutineRecord {
        let trigger = self.trigger();
        RoutineRecord {
            id: self.id,
            organization_id: self.organization_id,
            project_id: self.project_id,
            name: self.name,
            prompt: self.prompt,
            trigger,
            auto_launch: self.auto_launch,
            max_launches_per_day: self.max_launches_per_day,
            paused: self.paused,
            created_by: self.created_by,
            created_at: self.created_at,
            last_run_at: self.last_run_at,
            history,
        }
    }
}

#[derive(sqlx::FromRow)]
struct RunRow {
    id: Uuid,
    routine_id: Uuid,
    at: DateTime<Utc>,
    reason: String,
    outcome: String,
    detail: String,
    orders: Option<Vec<String>>,
    card_keys: Option<Vec<String>>,
}

impl From<RunRow> for RoutineRunRecord {
    fn from(row: RunRow) -> Self {
        RoutineRunRecord {
            id: row.id,
            at: row.at,
            reason: row.reason,
            outcome: row.outcome,
            detail: row.detail,
            orders: row.orders,
            card_keys: row.card_keys,
        }
    }
}

const ROUTINE_COLUMNS: &str = "id, organization_id, project_id, name, prompt, trigger_kind, \
    trigger_minutes, trigger_hour, trigger_minute, auto_launch, max_launches_per_day, paused, \
    created_by, last_run_at, created_at";

const RUN_COLUMNS: &str = "id, routine_id, at, reason, outcome, detail, orders, card_keys";

async fn load_runs(
    state: &AppState,
    routine_ids: &[Uuid],
) -> anyhow::Result<HashMap<Uuid, Vec<RoutineRunRecord>>> {
    let mut grouped: HashMap<Uuid, Vec<RoutineRunRecord>> = HashMap::new();
    if routine_ids.is_empty() {
        return Ok(grouped);
    }
    let rows = sqlx::query_as::<_, RunRow>(&format!(
        "SELECT {RUN_COLUMNS} FROM routine_runs WHERE routine_id = ANY($1) ORDER BY routine_id, seq DESC"
    ))
    .bind(routine_ids)
    .fetch_all(&state.db)
    .await?;
    for row in rows {
        let entry = grouped.entry(row.routine_id).or_default();
        if entry.len() < 30 {
            entry.push(RoutineRunRecord::from(row));
        }
    }
    Ok(grouped)
}

async fn assemble_routines(
    state: &AppState,
    rows: Vec<RoutineRow>,
) -> anyhow::Result<Vec<RoutineRecord>> {
    let ids: Vec<Uuid> = rows.iter().map(|row| row.id).collect();
    let histories = load_runs(state, &ids).await?;
    Ok(rows
        .into_iter()
        .map(|row| {
            let id = row.id;
            row.into_record(histories.get(&id).cloned().unwrap_or_default())
        })
        .collect())
}

pub(crate) async fn load_routine(
    state: &AppState,
    organization_id: Uuid,
    routine_id: Uuid,
) -> anyhow::Result<Option<RoutineRecord>> {
    let row = sqlx::query_as::<_, RoutineRow>(&format!(
        "SELECT {ROUTINE_COLUMNS} FROM routines WHERE id = $1 AND organization_id = $2"
    ))
    .bind(routine_id)
    .bind(organization_id)
    .fetch_optional(&state.db)
    .await?;
    match row {
        Some(row) => Ok(Some(assemble_routines(state, vec![row]).await?.remove(0))),
        None => Ok(None),
    }
}

pub(crate) async fn routines_for_card_trigger(
    state: &AppState,
    organization_id: Uuid,
    project_id: Uuid,
    trigger_kind: &str,
) -> anyhow::Result<Vec<RoutineRecord>> {
    let rows = sqlx::query_as::<_, RoutineRow>(&format!(
        "SELECT {ROUTINE_COLUMNS} FROM routines \
         WHERE organization_id = $1 AND project_id = $2 AND trigger_kind = $3 AND NOT paused \
         ORDER BY created_at DESC"
    ))
    .bind(organization_id)
    .bind(project_id)
    .bind(trigger_kind)
    .fetch_all(&state.db)
    .await?;
    assemble_routines(state, rows).await
}

fn str_port(value: Option<&Value>, max_chars: usize) -> String {
    match value.and_then(|v| v.as_str()) {
        Some(text) => text.trim().chars().take(max_chars).collect(),
        None => String::new(),
    }
}

async fn auth_context(
    state: &AppState,
    headers: &HeaderMap,
) -> Result<crate::auth::AuthContext, Response> {
    crate::api::auth::require_auth(state, headers)
        .await
        .map_err(|_| node_error(StatusCode::UNAUTHORIZED, "Authentication required"))
}

fn require_writer_node(role: crate::auth::Role, permission: &str) -> Result<(), Response> {
    if role.can_create_project() {
        Ok(())
    } else {
        Err(node_error(
            StatusCode::FORBIDDEN,
            format!("Insufficient role permissions ({permission} required)"),
        ))
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct RoutineListResponse {
    pub routines: Vec<RoutineRecord>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct RoutineResponse {
    pub routine: RoutineRecord,
}

#[utoipa::path(
    get,
    path = "/api/v1/routines",
    tag = "routines",
    responses(
        (status = 200, description = "Routines of the caller's organization", body = RoutineListResponse),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn list_routines(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<RoutineListResponse>, ApiError> {
    let context = crate::api::auth::require_auth(&state, &headers).await?;
    let visible = crate::api::guards::visible_projects(&state, &context).await?;
    let rows = sqlx::query_as::<_, RoutineRow>(&format!(
        "SELECT {ROUTINE_COLUMNS} FROM routines WHERE organization_id = $1 \
         AND ($2::uuid[] IS NULL OR project_id IS NULL OR project_id = ANY($2)) ORDER BY created_at DESC"
    ))
    .bind(context.organization.id)
    .bind(visible.ids())
    .fetch_all(&state.db)
    .await
    .map_err(ApiError::internal)?;
    Ok(Json(RoutineListResponse {
        routines: assemble_routines(&state, rows)
            .await
            .map_err(ApiError::internal)?,
    }))
}

#[derive(Debug, Deserialize)]
pub struct AwayQuery {
    #[serde(default)]
    pub since: Option<String>,
}

#[utoipa::path(
    get,
    path = "/api/v1/routines/away",
    tag = "routines",
    params(("since" = Option<String>, Query, description = "RFC3339 start of the away window")),
    responses(
        (status = 200, description = "Away report", body = serde_json::Value),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn away_report(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<AwayQuery>,
) -> Response {
    let context = match auth_context(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    let since_raw = query
        .since
        .as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| (Utc::now() - chrono::Duration::hours(12)).to_rfc3339());
    let since = DateTime::parse_from_rfc3339(&since_raw)
        .map(|parsed| parsed.with_timezone(&Utc))
        .unwrap_or(DateTime::<Utc>::default());

    #[derive(sqlx::FromRow)]
    struct AwayRunRow {
        routine_uuid: Uuid,
        routine_name: String,
        proj: Uuid,
        id: Uuid,
        at: DateTime<Utc>,
        reason: String,
        outcome: String,
        detail: String,
        orders: Option<Vec<String>>,
        card_keys: Option<Vec<String>>,
    }
    let visible = match crate::api::guards::visible_projects(&state, &context).await {
        Ok(visible) => visible,
        Err(error) => return error.into_response(),
    };
    let run_rows = match sqlx::query_as::<_, AwayRunRow>(
        r#"
        SELECT r.id AS routine_uuid, r.name AS routine_name, r.project_id AS proj,
               rr.id, rr.at, rr.reason, rr.outcome, rr.detail, rr.orders, rr.card_keys
        FROM routine_runs rr
        JOIN routines r ON r.id = rr.routine_id
        WHERE r.organization_id = $1 AND rr.at > $2 AND ($3::uuid[] IS NULL OR r.project_id IS NULL OR r.project_id = ANY($3))
        ORDER BY rr.at DESC
        "#,
    )
    .bind(context.organization.id)
    .bind(since)
    .bind(visible.ids())
    .fetch_all(&state.db)
    .await
    {
        Ok(rows) => rows,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let runs: Vec<serde_json::Value> = run_rows
        .into_iter()
        .map(|row| {
            serde_json::json!({
                "routineId": row.routine_uuid,
                "routineName": row.routine_name,
                "projectId": row.proj,
                "run": RoutineRunRecord {
                    id: row.id,
                    at: row.at,
                    reason: row.reason,
                    outcome: row.outcome,
                    detail: row.detail,
                    orders: row.orders,
                    card_keys: row.card_keys,
                },
            })
        })
        .collect();

    let card_rows = match sqlx::query(
        r#"
        SELECT DISTINCT ON (e.card_id) c.key, c.project_id, c.status, e.summary, e.created_at AS at
        FROM project_card_events e
        JOIN project_task_cards c ON c.id = e.card_id
        WHERE c.organization_id = $1 AND e.actor = 'Kepler' AND e.created_at > $2
          AND ($3::uuid[] IS NULL OR c.project_id IS NULL OR c.project_id = ANY($3))
        ORDER BY e.card_id, e.seq DESC
        "#,
    )
    .bind(context.organization.id)
    .bind(since)
    .bind(visible.ids())
    .fetch_all(&state.db)
    .await
    {
        Ok(rows) => rows,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    use sqlx::Row;
    let mut cards: Vec<serde_json::Value> = card_rows
        .iter()
        .map(|row| {
            serde_json::json!({
                "key": row.get::<String, _>("key"),
                "projectId": row.get::<Uuid, _>("project_id"),
                "status": row.get::<String, _>("status"),
                "summary": row.get::<String, _>("summary"),
                "at": row.get::<DateTime<Utc>, _>("at"),
            })
        })
        .collect();
    cards.sort_by(|a, b| {
        let at_a = a
            .get("at")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string();
        let at_b = b
            .get("at")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string();
        at_b.cmp(&at_a)
    });

    Json(serde_json::json!({
        "since": since_raw,
        "runs": runs,
        "cards": cards,
    }))
    .into_response()
}

#[utoipa::path(
    post,
    path = "/api/v1/routines",
    tag = "routines",
    request_body(content = serde_json::Value, description = "Fields: `projectId`, `name`, `prompt`, `trigger`, `maxLaunchesPerDay`, `autoLaunch`."),
    responses(
        (status = 201, description = "Routine created", body = RoutineResponse),
        (status = 400, description = "Validation error", body = crate::api::auth::NodeErrorBody),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "Project not found", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn create_routine(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    let context = match auth_context(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = require_writer_node(context.role, "runs:manage") {
        return response;
    }
    let project_uuid = str_port(body.get("projectId"), 64).parse::<Uuid>().ok();
    let project_exists = match project_uuid {
        Some(project_id) => match state.get_project_record(project_id).await {
            Ok(Some(project)) => {
                project.organization_id == context.organization.id
                    && crate::governance::can_access_project_id(&state, &context, Some(project_id))
                        .await
            }
            Ok(None) => false,
            Err(error) => return ApiError::internal(error).into_response(),
        },
        None => false,
    };
    if !project_exists {
        return node_error(StatusCode::NOT_FOUND, "Project not found");
    }
    let project_id = project_uuid.expect("checked above");
    let name = str_port(body.get("name"), 80);
    let prompt = str_port(body.get("prompt"), 4000);
    let trigger = parse_trigger(body.get("trigger"));
    if name.is_empty() || prompt.is_empty() || trigger.is_none() {
        return node_error(
            StatusCode::BAD_REQUEST,
            "A routine needs a name, a task and a valid trigger (every 15 minutes at least).",
        );
    }
    let trigger = trigger.expect("checked above");
    let max_launches = int_value(body.get("maxLaunchesPerDay"))
        .filter(|value| (1..=20).contains(value))
        .unwrap_or(3) as i32;
    let auto_launch = body
        .get("autoLaunch")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let (kind, minutes, hour, minute) = match &trigger {
        RoutineTrigger::Every { minutes } => ("every", Some(*minutes as i32), None, None),
        RoutineTrigger::Daily { hour, minute } => {
            ("daily", None, Some(*hour as i32), Some(*minute as i32))
        }
        other => (other.kind(), None, None, None),
    };
    let inserted = sqlx::query_as::<_, RoutineRow>(&format!(
        "INSERT INTO routines \
            (organization_id, project_id, name, prompt, trigger_kind, trigger_minutes, \
             trigger_hour, trigger_minute, auto_launch, max_launches_per_day, created_by) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11) \
         RETURNING {ROUTINE_COLUMNS}"
    ))
    .bind(context.organization.id)
    .bind(project_id)
    .bind(&name)
    .bind(&prompt)
    .bind(kind)
    .bind(minutes)
    .bind(hour)
    .bind(minute)
    .bind(auto_launch)
    .bind(max_launches)
    .bind(context.user.id)
    .fetch_one(&state.db)
    .await;
    match inserted {
        Ok(row) => (
            StatusCode::CREATED,
            Json(RoutineResponse {
                routine: row.into_record(Vec::new()),
            }),
        )
            .into_response(),
        Err(error) => ApiError::internal(error).into_response(),
    }
}

#[utoipa::path(
    patch,
    path = "/api/v1/routines/{routine_id}",
    tag = "routines",
    params(("routine_id" = Uuid, Path, description = "Routine identifier")),
    request_body(content = serde_json::Value, description = "Fields: `paused`, `autoLaunch`."),
    responses(
        (status = 200, description = "Routine updated", body = RoutineResponse),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "Routine not found", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn patch_routine(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(routine_id): Path<Uuid>,
    Json(body): Json<Value>,
) -> Response {
    let context = match auth_context(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = require_writer_node(context.role, "runs:manage") {
        return response;
    }
    let existing_opt = match load_routine(&state, context.organization.id, routine_id).await {
        Ok(row) => row,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let Some(existing) = existing_opt else {
        return node_error(StatusCode::NOT_FOUND, "Routine not found");
    };
    if !crate::governance::can_access_project_id(&state, &context, Some(existing.project_id)).await
    {
        return node_error(StatusCode::NOT_FOUND, "Routine not found");
    }
    let paused = body
        .get("paused")
        .and_then(|v| v.as_bool())
        .unwrap_or(existing.paused);
    let auto_launch = body
        .get("autoLaunch")
        .and_then(|v| v.as_bool())
        .unwrap_or(existing.auto_launch);
    let updated = sqlx::query_as::<_, RoutineRow>(&format!(
        "UPDATE routines SET paused = $3, auto_launch = $4 \
         WHERE id = $1 AND organization_id = $2 \
         RETURNING {ROUTINE_COLUMNS}"
    ))
    .bind(routine_id)
    .bind(context.organization.id)
    .bind(paused)
    .bind(auto_launch)
    .fetch_one(&state.db)
    .await;
    match updated {
        Ok(row) => {
            let rows = assemble_routines(&state, vec![row]).await;
            match rows {
                Ok(mut records) => Json(RoutineResponse {
                    routine: records.remove(0),
                })
                .into_response(),
                Err(error) => ApiError::internal(error).into_response(),
            }
        }
        Err(error) => ApiError::internal(error).into_response(),
    }
}

#[utoipa::path(
    delete,
    path = "/api/v1/routines/{routine_id}",
    tag = "routines",
    params(("routine_id" = Uuid, Path, description = "Routine identifier")),
    responses(
        (status = 200, description = "Routine deleted", body = crate::api::auth::OkResponse),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "Routine not found", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn delete_routine(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(routine_id): Path<Uuid>,
) -> Response {
    let context = match auth_context(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = require_writer_node(context.role, "runs:manage") {
        return response;
    }
    let existing = match load_routine(&state, context.organization.id, routine_id).await {
        Ok(Some(row)) => row,
        Ok(None) => return node_error(StatusCode::NOT_FOUND, "Routine not found"),
        Err(error) => return ApiError::internal(error).into_response(),
    };
    if !crate::governance::can_access_project_id(&state, &context, Some(existing.project_id)).await
    {
        return node_error(StatusCode::NOT_FOUND, "Routine not found");
    }
    match sqlx::query("DELETE FROM routines WHERE id = $1 AND organization_id = $2")
        .bind(routine_id)
        .bind(context.organization.id)
        .execute(&state.db)
        .await
    {
        Ok(result) if result.rows_affected() > 0 => {
            Json(crate::api::auth::OkResponse { ok: true }).into_response()
        }
        Ok(_) => node_error(StatusCode::NOT_FOUND, "Routine not found"),
        Err(error) => ApiError::internal(error).into_response(),
    }
}

pub struct Plan {
    pub text: String,
    pub orders: Vec<String>,
    pub rejected: Vec<String>,
}

/// The production brain behind routine runs: ask the Orchestrator, launch through the
/// existing dispatch path. Tests inject a fake by calling `run_routine` internals via
/// `run_routine_with` factories instead of this struct when a harness exists.
pub struct ControlPlaneBrain;

impl ControlPlaneBrain {
    pub async fn ask(
        &self,
        state: &AppState,
        organization_id: Uuid,
        project_id: Uuid,
        prompt: &str,
    ) -> Result<Plan, String> {
        crate::orchestrator::chat::api::ask_for_plan(state, organization_id, project_id, prompt)
            .await
    }

    pub async fn launch(
        &self,
        state: &AppState,
        routine: &RoutineRecord,
        orders: &[String],
    ) -> Result<
        (
            Uuid,
            Vec<crate::orchestrator::dispatch::DispatchedTask>,
            Vec<CardRecord>,
        ),
        String,
    > {
        launch_plan(state, routine, orders).await
    }
}

#[allow(clippy::too_many_arguments)]
async fn add_run(
    state: &AppState,
    routine_id: Uuid,
    at: DateTime<Utc>,
    reason: &str,
    outcome: &str,
    detail: &str,
    orders: Option<Vec<String>>,
    card_keys: Option<Vec<String>>,
) -> anyhow::Result<Option<RoutineRunRecord>> {
    let mut tx = state.db.begin().await?;
    let updated =
        sqlx::query("UPDATE routines SET last_run_at = $2, running_since = NULL WHERE id = $1")
            .bind(routine_id)
            .bind(at)
            .execute(&mut *tx)
            .await?;
    if updated.rows_affected() == 0 {
        tx.commit().await?;
        return Ok(None);
    }
    let row = sqlx::query_as::<_, RunRow>(
        "INSERT INTO routine_runs (routine_id, at, reason, outcome, detail, orders, card_keys) \
         VALUES ($1, $2, $3, $4, $5, $6, $7) \
         RETURNING id, routine_id, at, reason, outcome, detail, orders, card_keys",
    )
    .bind(routine_id)
    .bind(at)
    .bind(reason)
    .bind(outcome)
    .bind(detail)
    .bind(orders.as_deref())
    .bind(card_keys.as_deref())
    .fetch_one(&mut *tx)
    .await?;
    sqlx::query(
        r#"
        DELETE FROM routine_runs
        WHERE routine_id = $1
          AND id NOT IN (
              SELECT id FROM routine_runs WHERE routine_id = $1 ORDER BY seq DESC LIMIT 30
          )
        "#,
    )
    .bind(routine_id)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Some(RoutineRunRecord::from(row)))
}

async fn launches_in_last_day(state: &AppState, routine_id: Uuid, now: DateTime<Utc>) -> i64 {
    sqlx::query_scalar(
        "SELECT COUNT(*) FROM routine_runs WHERE routine_id = $1 AND outcome = 'launched' AND at >= $2",
    )
    .bind(routine_id)
    .bind(now - chrono::Duration::hours(24))
    .fetch_one(&state.db)
    .await
    .unwrap_or(0)
}

/// Shared launch core for routine runs and brain plan launches: index if stale,
/// pin the team version, create the run, dispatch the orders, record the cards.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn launch_plan_core(
    state: &AppState,
    organization_id: Uuid,
    project_id: Uuid,
    goal: &str,
    actor_id: Uuid,
    actor_name: &str,
    orders: &[String],
    routine_id: Option<Uuid>,
    defect_id: Option<Uuid>,
    // Work that passes its check and its review goes on the working branch by itself.
    save: bool,
) -> Result<
    (
        Uuid,
        Vec<crate::orchestrator::dispatch::DispatchedTask>,
        Vec<CardRecord>,
    ),
    String,
> {
    // Nothing is created for an order that cannot run: no run left waiting in the queue.
    let mut parsed_orders = Vec::with_capacity(orders.len());
    let mut failures: Vec<String> = Vec::new();
    for (index, text) in orders.iter().enumerate() {
        match validate_order(text) {
            Ok(order) => parsed_orders.push(order),
            Err(violations) => {
                for violation in violations {
                    failures.push(format!(
                        "order {}: {} ({})",
                        index + 1,
                        violation.message,
                        violation.rule
                    ));
                }
            }
        }
    }
    if !failures.is_empty() {
        return Err(failures.join(" "));
    }
    let root_row: Option<(String, String)> = sqlx::query_as(
        "SELECT full_name, local_path FROM repositories \
         WHERE organization_id = $1 AND project_id = $2 AND local_path IS NOT NULL \
         ORDER BY created_at DESC LIMIT 1",
    )
    .bind(organization_id)
    .bind(project_id)
    .fetch_optional(&state.db)
    .await
    .map_err(|error| error.to_string())?;
    let Some((full_name, root_path)) = root_row else {
        return Err("This project has no attached local folder.".to_string());
    };
    let root = PathBuf::from(&root_path);
    let head = kepler_knowledge_engine::detect_git_head(&root);
    let already_indexed = match &head {
        Some(commit) => state
            .knowledge
            .unchanged(organization_id, Some(project_id), &root_path, commit)
            .await
            .map_err(|error| error.to_string())?
            .is_some(),
        None => false,
    };
    if !already_indexed {
        let root_clone = root.clone();
        let kg = tokio::task::spawn_blocking(move || {
            kepler_knowledge_engine::index_repository(&root_clone)
        })
        .await
        .map_err(|error| error.to_string())?
        .map_err(|error| error.to_string())?;
        state
            .knowledge
            .persist_snapshot(organization_id, Some(project_id), &full_name, &kg.snapshot)
            .await
            .map_err(|error| error.to_string())?;
    }
    let version = state
        .teams
        .current_version(project_id)
        .await
        .map_err(|error| error.to_string())?
        .ok_or_else(|| {
            "This project has no team version to pin: add its team before creating a run."
                .to_string()
        })?;
    let run = state
        .swarm
        .create_run(project_id, goal.to_string(), Some(version.id))
        .await
        .map_err(|error| error.to_string())?;

    // Boxed: dispatch records outcomes that can start routines, which launch through
    // here again; the box keeps that recursion out of the future-size computation.
    let tasks = match defect_id {
        None if save => Box::pin(crate::orchestrator::dispatch::dispatch_for_lead(
            state,
            run.id,
            parsed_orders,
            None,
        ))
        .await
        .map_err(|error| error.message.clone()),
        None => Box::pin(crate::orchestrator::dispatch::dispatch_run(
            state,
            run.id,
            parsed_orders,
        ))
        .await
        .map_err(|error| error.message.clone()),
        // Written before a worker starts, and saved by itself: a repair goes beside the branch.
        Some(defect) => match crate::defects::keep::link(&state.db, defect, run.id).await {
            Ok(true) => Box::pin(crate::orchestrator::dispatch::dispatch_for_lead(
                state,
                run.id,
                parsed_orders,
                None,
            ))
            .await
            .map_err(|error| error.message.clone()),
            Ok(false) => Err("The defect no longer waits for this repair.".to_string()),
            Err(error) => Err(error.to_string()),
        },
    };
    let tasks = match tasks {
        Ok(tasks) => tasks,
        Err(message) => {
            // A launch that failed must not stay queued for ever on the Live tab.
            if let Err(error) = state
                .swarm
                .update_run(run.id, "failed".to_string(), 0)
                .await
            {
                tracing::warn!(%error, run_id = %run.id, "failed to mark the run as failed");
            }
            return Err(message);
        }
    };
    let task_refs: Vec<(Uuid, String, String)> = tasks
        .iter()
        .map(|task| (task.task_id, task.title.clone(), task.agent.clone()))
        .collect();
    let cards = crate::project_cards::record_launched_cards(
        state,
        organization_id,
        project_id,
        run.id,
        actor_id,
        actor_name,
        &task_refs,
        routine_id,
    )
    .await
    .map_err(|error| error.to_string())?;
    Ok((run.id, tasks, cards))
}

async fn launch_plan(
    state: &AppState,
    routine: &RoutineRecord,
    orders: &[String],
) -> Result<
    (
        Uuid,
        Vec<crate::orchestrator::dispatch::DispatchedTask>,
        Vec<CardRecord>,
    ),
    String,
> {
    launch_plan_core(
        state,
        routine.organization_id,
        routine.project_id,
        &routine.name.clone(),
        routine.created_by,
        &routine.name.clone(),
        orders,
        Some(routine.id),
        None,
        false,
    )
    .await
}

/// One routine execution: claim, ask, maybe launch, always record the outcome.
/// Returns None when the routine is missing or already running (no run row, Node parity).
/// Type-erased runner for spawn sites inside the dispatch call graph: a routine
/// launch dispatches again, and the erased future keeps that recursion out of the
/// opaque-type computation of `dispatch_run`.
pub(crate) fn run_routine_boxed(
    state: AppState,
    brain: Arc<ControlPlaneBrain>,
    routine_id: Uuid,
    reason: String,
    context: String,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = Option<RoutineRunRecord>> + Send>> {
    Box::pin(async move { run_routine(&state, brain, routine_id, &reason, &context).await })
}

pub async fn run_routine(
    state: &AppState,
    brain: Arc<ControlPlaneBrain>,
    routine_id: Uuid,
    reason: &str,
    context: &str,
) -> Option<RoutineRunRecord> {
    let now = Utc::now();
    let stale_before = now - chrono::Duration::minutes(30);
    let claimed = sqlx::query(
        "UPDATE routines SET running_since = $2 WHERE id = $1 \
         AND (running_since IS NULL OR running_since < $3)",
    )
    .bind(routine_id)
    .bind(now)
    .bind(stale_before)
    .execute(&state.db)
    .await
    .ok()?;
    if claimed.rows_affected() == 0 {
        return None;
    }
    let routine = load_routine_any_org(state, routine_id).await.ok()??;

    let at = Utc::now();
    let (outcome, detail, orders_store, card_keys) =
        compute_run_outcome(state, &brain, &routine, reason, context).await;
    add_run(
        state,
        routine_id,
        at,
        reason,
        outcome,
        &detail,
        orders_store,
        card_keys,
    )
    .await
    .ok()
    .flatten()
}

async fn load_routine_any_org(
    state: &AppState,
    routine_id: Uuid,
) -> anyhow::Result<Option<RoutineRecord>> {
    let row = sqlx::query_as::<_, RoutineRow>(&format!(
        "SELECT {ROUTINE_COLUMNS} FROM routines WHERE id = $1"
    ))
    .bind(routine_id)
    .fetch_optional(&state.db)
    .await?;
    match row {
        Some(row) => Ok(Some(assemble_routines(state, vec![row]).await?.remove(0))),
        None => Ok(None),
    }
}

#[allow(clippy::too_many_arguments)]
async fn compute_run_outcome(
    state: &AppState,
    brain: &ControlPlaneBrain,
    routine: &RoutineRecord,
    _reason: &str,
    context: &str,
) -> (
    &'static str,
    String,
    Option<Vec<String>>,
    Option<Vec<String>>,
) {
    let root_exists: Option<String> = sqlx::query_scalar(
        "SELECT local_path FROM repositories \
         WHERE organization_id = $1 AND project_id = $2 AND local_path IS NOT NULL \
         ORDER BY created_at DESC LIMIT 1",
    )
    .bind(routine.organization_id)
    .bind(routine.project_id)
    .fetch_optional(&state.db)
    .await
    .ok()
    .flatten();
    if root_exists.is_none() {
        return (
            "failed",
            "This project has no attached local folder.".to_string(),
            None,
            None,
        );
    }
    let request = if context.is_empty() {
        routine.prompt.clone()
    } else {
        format!("{}\n\n{context}", routine.prompt)
    };
    let mut plan = match brain
        .ask(state, routine.organization_id, routine.project_id, &request)
        .await
    {
        Ok(plan) => plan,
        Err(error) => {
            return (
                "failed",
                error.chars().take(400).collect::<String>(),
                None,
                None,
            )
        }
    };
    let mut twice_rejected = false;
    if plan.orders.is_empty() && !plan.rejected.is_empty() {
        let retry_prompt = format!(
            "{request}\n\nYour last plan was refused. Write the whole order again and fix this:\n- {}",
            plan.rejected.join("\n- ")
        );
        match brain
            .ask(
                state,
                routine.organization_id,
                routine.project_id,
                &retry_prompt,
            )
            .await
        {
            Ok(second) => {
                twice_rejected = second.orders.is_empty() && !second.rejected.is_empty();
                plan = second;
            }
            Err(error) => {
                return (
                    "failed",
                    error.chars().take(400).collect::<String>(),
                    None,
                    None,
                )
            }
        }
    }
    if twice_rejected {
        let reasons: Vec<String> = plan.rejected.iter().take(3).cloned().collect();
        return (
            "failed",
            format!(
                "The plan broke the dispatcher rules twice: {}",
                reasons.join(" ")
            ),
            None,
            None,
        );
    }
    if plan.orders.is_empty() {
        let detail = if plan.text.trim().is_empty() {
            "The Orchestrator returned no plan.".to_string()
        } else {
            plan.text.chars().take(1200).collect::<String>()
        };
        return ("question", detail, None, None);
    }
    if !routine.auto_launch {
        return (
            "planned",
            format!("{} order(s) ready for you to launch.", plan.orders.len()),
            Some(plan.orders),
            None,
        );
    }
    let launched_today = launches_in_last_day(state, routine.id, Utc::now()).await;
    if launched_today >= i64::from(routine.max_launches_per_day) {
        let detail = format!(
            "Daily limit of {} launches reached: the plan waits for you.",
            routine.max_launches_per_day
        );
        let _ = crate::inbox::add_notification(
            state,
            routine.organization_id,
            crate::inbox::NewNotification {
                source: "system",
                severity: "warning",
                kind: "info",
                title: "Routine hit its daily limit".to_string(),
                body: detail.clone(),
                project_id: Some(routine.project_id),
                task_id: None,
                session_id: None,
                approval_id: None,
                workspace_id: None,
                entity_type: Some("routine".to_string()),
                entity_id: Some(routine.id.to_string()),
                assigned_user_id: Some(routine.created_by),
                mentioned_user_ids: Vec::new(),
            },
        )
        .await;
        return ("skipped", detail, Some(plan.orders), None);
    }
    match brain.launch(state, routine, &plan.orders).await {
        Ok((_, tasks, cards)) => (
            "launched",
            format!("{} worker(s) started.", tasks.len()),
            None,
            Some(
                cards
                    .iter()
                    .map(|card| card.key.clone())
                    .collect::<Vec<String>>(),
            ),
        ),
        Err(error) => (
            "failed",
            error.chars().take(400).collect::<String>(),
            None,
            None,
        ),
    }
}

pub async fn claim_due_routines(
    state: &AppState,
    now: DateTime<Utc>,
) -> anyhow::Result<Vec<RoutineRecord>> {
    let stale_before = now - chrono::Duration::minutes(30);
    let mut tx = state.db.begin().await?;
    let rows = sqlx::query_as::<_, RoutineRow>(
        "SELECT id, organization_id, project_id, name, prompt, trigger_kind, trigger_minutes, \
         trigger_hour, trigger_minute, auto_launch, max_launches_per_day, paused, created_by, \
         last_run_at, created_at \
         FROM routines \
         WHERE NOT paused AND trigger_kind IN ('every', 'daily') \
           AND (running_since IS NULL OR running_since < $1) \
         ORDER BY last_run_at NULLS FIRST \
         LIMIT 25 \
         FOR UPDATE SKIP LOCKED",
    )
    .bind(stale_before)
    .fetch_all(&mut *tx)
    .await?;
    let mut claimed: Vec<RoutineRecord> = Vec::new();
    for row in rows {
        let record = row.into_record(Vec::new());
        if !is_due(&record.trigger, record.last_run_at, record.created_at, now) {
            continue;
        }
        let updated = sqlx::query(
            "UPDATE routines SET running_since = $2, last_run_at = $2 \
             WHERE id = $1 AND (running_since IS NULL OR running_since < $3)",
        )
        .bind(record.id)
        .bind(now)
        .bind(stale_before)
        .execute(&mut *tx)
        .await?;
        if updated.rows_affected() == 1 {
            claimed.push(record);
        }
    }
    tx.commit().await?;
    Ok(claimed)
}

#[utoipa::path(
    post,
    path = "/api/v1/routines/{routine_id}/run",
    tag = "routines",
    params(("routine_id" = Uuid, Path, description = "Routine identifier")),
    responses(
        (status = 202, description = "Run started in the background", body = serde_json::Value),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "Routine not found", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn run_routine_handler(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(routine_id): Path<Uuid>,
) -> Response {
    let context = match auth_context(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = require_writer_node(context.role, "runs:manage") {
        return response;
    }
    let owned = match load_routine(&state, context.organization.id, routine_id).await {
        Ok(row) => row,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let Some(owned) = owned else {
        return node_error(StatusCode::NOT_FOUND, "Routine not found");
    };
    if !crate::governance::can_access_project_id(&state, &context, Some(owned.project_id)).await {
        return node_error(StatusCode::NOT_FOUND, "Routine not found");
    }
    let brain = Arc::new(ControlPlaneBrain);
    let st = state.clone();
    tokio::spawn(async move {
        run_routine(&st, brain, routine_id, "by hand", "").await;
    });
    (
        StatusCode::ACCEPTED,
        Json(serde_json::json!({ "started": true })),
    )
        .into_response()
}

#[derive(Debug, Serialize, ToSchema)]
pub struct LaunchRunResponse {
    pub run: RoutineRunRecord,
}

#[utoipa::path(
    post,
    path = "/api/v1/routines/{routine_id}/runs/{run_id}/launch",
    tag = "routines",
    params(
        ("routine_id" = Uuid, Path, description = "Routine identifier"),
        ("run_id" = Uuid, Path, description = "Routine run identifier")
    ),
    responses(
        (status = 202, description = "Planned orders launched", body = LaunchRunResponse),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody),
        (status = 403, description = "Insufficient permissions", body = crate::api::auth::NodeErrorBody),
        (status = 404, description = "No plan is waiting here", body = crate::api::auth::NodeErrorBody),
        (status = 502, description = "Launch failed; orders restored", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn launch_run_handler(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((routine_id, run_id)): Path<(Uuid, Uuid)>,
) -> Response {
    let context = match auth_context(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    if let Err(response) = require_writer_node(context.role, "runs:manage") {
        return response;
    }
    let routine = match load_routine(&state, context.organization.id, routine_id).await {
        Ok(row) => row,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let Some(routine) = routine else {
        return node_error(StatusCode::NOT_FOUND, "No plan is waiting here.");
    };
    if !crate::governance::can_access_project_id(&state, &context, Some(routine.project_id)).await {
        return node_error(StatusCode::NOT_FOUND, "No plan is waiting here.");
    }
    let taken: Option<Vec<String>> = match sqlx::query_scalar(
        "UPDATE routine_runs SET orders = NULL WHERE id = $1 AND routine_id = $2 AND orders IS NOT NULL RETURNING orders",
    )
    .bind(run_id)
    .bind(routine_id)
    .fetch_optional(&state.db)
    .await
    {
        Ok(orders) => orders.flatten(),
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let Some(orders) = taken else {
        return node_error(StatusCode::NOT_FOUND, "No plan is waiting here.");
    };
    let brain = ControlPlaneBrain;
    match brain.launch(&state, &routine, &orders).await {
        Ok((_, tasks, cards)) => {
            let detail = format!("{} worker(s) started by you.", tasks.len());
            let card_keys: Vec<String> = cards.iter().map(|card| card.key.clone()).collect();
            let updated = sqlx::query_as::<_, RunRow>(
                "UPDATE routine_runs SET outcome = 'launched', detail = $3, card_keys = $4 \
                 WHERE id = $1 AND routine_id = $2 \
                 RETURNING id, routine_id, at, reason, outcome, detail, orders, card_keys",
            )
            .bind(run_id)
            .bind(routine_id)
            .bind(&detail)
            .bind(&card_keys)
            .fetch_one(&state.db)
            .await;
            match updated {
                Ok(row) => (
                    StatusCode::ACCEPTED,
                    Json(LaunchRunResponse {
                        run: RoutineRunRecord::from(row),
                    }),
                )
                    .into_response(),
                Err(error) => ApiError::internal(error).into_response(),
            }
        }
        Err(message) => {
            let _ = sqlx::query(
                "UPDATE routine_runs SET orders = $3 WHERE id = $1 AND routine_id = $2 AND orders IS NULL",
            )
            .bind(run_id)
            .bind(routine_id)
            .bind(&orders)
            .execute(&state.db)
            .await;
            node_error(StatusCode::BAD_GATEWAY, message)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trigger_parsing_mirrors_node_bounds() {
        assert_eq!(
            parse_trigger(Some(&serde_json::json!({"kind": "manual"}))),
            Some(RoutineTrigger::Manual)
        );
        assert_eq!(
            parse_trigger(Some(&serde_json::json!({"kind": "every", "minutes": 14}))),
            None
        );
        assert_eq!(
            parse_trigger(Some(&serde_json::json!({"kind": "every", "minutes": 15}))),
            Some(RoutineTrigger::Every { minutes: 15 })
        );
        assert_eq!(
            parse_trigger(Some(
                &serde_json::json!({"kind": "daily", "hour": 24, "minute": 0})
            )),
            None
        );
        assert_eq!(
            parse_trigger(Some(
                &serde_json::json!({"kind": "daily", "hour": 9, "minute": 60})
            )),
            None
        );
        assert_eq!(
            parse_trigger(Some(
                &serde_json::json!({"kind": "card_failed", "extra": 1})
            )),
            Some(RoutineTrigger::CardFailed)
        );
        assert_eq!(parse_trigger(Some(&serde_json::json!(["manual"]))), None);
    }

    #[test]
    fn due_checks_match_node_semantics() {
        let created = DateTime::parse_from_rfc3339("2026-01-01T08:00:00Z")
            .expect("ts")
            .with_timezone(&Utc);
        let every30 = RoutineTrigger::Every { minutes: 30 };
        assert!(!is_due(
            &every30,
            None,
            created,
            created + chrono::Duration::minutes(29)
        ));
        assert!(is_due(
            &every30,
            None,
            created,
            created + chrono::Duration::minutes(30)
        ));
        assert!(is_due(
            &every30,
            Some(created),
            created,
            created + chrono::Duration::minutes(31)
        ));

        let daily = RoutineTrigger::Daily {
            hour: 9,
            minute: 30,
        };
        let start_day = DateTime::parse_from_rfc3339("2026-01-01T00:00:00Z")
            .expect("ts")
            .with_timezone(&Utc);
        let morning = start_day + chrono::Duration::hours(10);
        assert!(is_due(&daily, None, start_day, morning));
        let after_fire_local = {
            let local = morning.with_timezone(&Local);
            let today = local.date_naive().and_hms_opt(9, 30, 0).expect("time");
            Local
                .from_local_datetime(&today)
                .single()
                .expect("local")
                .with_timezone(&Utc)
        };
        assert!(!is_due(&daily, Some(after_fire_local), start_day, morning));
        assert!(!is_due(
            &RoutineTrigger::Manual,
            None,
            created,
            created + chrono::Duration::days(2)
        ));
    }
}
