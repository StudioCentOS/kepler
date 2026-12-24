use std::path::PathBuf;

use axum::{
    extract::{Path as AxumPath, State},
    http::HeaderMap,
    routing::{get, patch, post},
    Json, Router,
};
use chrono::{DateTime, Utc};
use kepler_agent_adapters::GENERIC_CLI_RUNTIME;
use kepler_skills_engine::{parse_skill_markdown, SkillProvenance};
use serde::{Deserialize, Serialize};
use sqlx::{PgPool, Row};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{api::guards, error::ApiError, state::AppState};

mod cron;

pub use cron::{start_of_minute, CronSchedule};

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct AutomationRecord {
    pub id: Uuid,
    pub organization_id: Uuid,
    pub project_id: Option<Uuid>,
    pub name: String,
    pub kind: String,
    pub cron_expression: String,
    pub skill_slug: Option<String>,
    pub target_runtime: String,
    pub working_directory: Option<String>,
    pub prompt: String,
    pub enabled: bool,
    pub last_run_at: Option<DateTime<Utc>>,
    /// `running`, `noop`, `triggered` or `failed`. `running` is written when the scheduler claims
    /// the row and replaced when the order finishes; a row left `running` for long means a crash.
    pub last_status: Option<String>,
    /// What the last order found or why it did nothing. Never code: a proposal summary.
    pub last_result: Option<String>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct CreateAutomationPayload {
    pub project_id: Option<Uuid>,
    pub name: String,
    pub kind: String,
    pub cron_expression: String,
    pub skill_slug: Option<String>,
    pub target_runtime: Option<String>,
    pub working_directory: Option<String>,
    pub prompt: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct UpdateAutomationPayload {
    pub cron_expression: Option<String>,
    pub enabled: Option<bool>,
    pub prompt: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ScanLocalAgentsResponse {
    pub scanned_dirs: Vec<String>,
    pub imported_skills_count: usize,
    pub skill_slugs: Vec<String>,
}

fn default_true() -> bool {
    true
}

/// The kinds the server has an order for. `custom` still exists in the schema (`0012`) for rows
/// written before this decision: they list, and a run reports `failed` instead of pretending.
pub const SUPPORTED_KINDS: [&str; 3] = ["daily_self_evolve", "knowledge_refresh", "benchmark_loop"];

/// The daily order is a server constant, not a client string: a stored prompt edited through the
/// API cannot turn the order into something else. It asks for a proposal, never for a change.
pub const DAILY_ORDER_PROMPT: &str = "Read the project's open lesson drafts, the reviews that failed in the last 24 hours and the rules that recur. Write a proposal summary for a person. Do not change code, do not open a pull request, do not merge.";

/// How a run ended. `Noop` is a real answer: the order ran and there was nothing to propose.
/// `Failed` means the system could not honour it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunOutcome {
    Noop,
    Triggered,
    Failed,
}

impl RunOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            RunOutcome::Noop => "noop",
            RunOutcome::Triggered => "triggered",
            RunOutcome::Failed => "failed",
        }
    }
}

#[derive(Clone)]
pub struct AutomationStore {
    pool: PgPool,
}

const AUTOMATION_COLUMNS: &str = "id, organization_id, project_id, name, kind, cron_expression, skill_slug, target_runtime, working_directory, prompt, enabled, last_run_at, last_status, last_result, created_at";

impl AutomationStore {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    pub async fn ensure_default_self_evolve(&self, organization_id: Uuid) -> anyhow::Result<()> {
        let existing: Option<Uuid> = sqlx::query_scalar(
            "SELECT id FROM automations WHERE organization_id = $1 AND kind = 'daily_self_evolve' LIMIT 1",
        )
        .bind(organization_id)
        .fetch_optional(&self.pool)
        .await?;

        if existing.is_some() {
            return Ok(());
        }

        let id = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO automations (id, organization_id, name, kind, cron_expression, skill_slug, target_runtime, prompt, enabled) VALUES ($1, $2, 'daily-self-evolve', 'daily_self_evolve', '0 3 * * *', 'daily-self-evolve', 'generic_cli', $3, FALSE) ON CONFLICT (organization_id, name) DO NOTHING",
        )
        .bind(id)
        .bind(organization_id)
        .bind(DAILY_ORDER_PROMPT)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn list(&self, organization_id: Uuid) -> anyhow::Result<Vec<AutomationRecord>> {
        self.ensure_default_self_evolve(organization_id).await?;
        let sql = format!(
            "SELECT {AUTOMATION_COLUMNS} FROM automations WHERE organization_id = $1 ORDER BY created_at ASC"
        );
        let rows = sqlx::query(&sql)
            .bind(organization_id)
            .fetch_all(&self.pool)
            .await?;
        rows.into_iter().map(map_automation).collect()
    }

    pub async fn get(
        &self,
        organization_id: Uuid,
        id: Uuid,
    ) -> anyhow::Result<Option<AutomationRecord>> {
        let sql = format!(
            "SELECT {AUTOMATION_COLUMNS} FROM automations WHERE id = $1 AND organization_id = $2"
        );
        let row = sqlx::query(&sql)
            .bind(id)
            .bind(organization_id)
            .fetch_optional(&self.pool)
            .await?;
        row.map(map_automation).transpose()
    }

    /// Claims the enabled rows whose cron matches this minute and that did not run in it.
    ///
    /// The `SELECT ... FOR UPDATE SKIP LOCKED` plus the conditional `UPDATE` make one run per row
    /// per minute even with two schedulers: the loser of the row lock gets zero rows affected and
    /// skips. A row that has been `running` for half an hour is considered abandoned and reclaimed.
    /// An invalid cron expression is not guessed: the row is marked `failed` and left alone.
    pub async fn claim_due(&self, now: DateTime<Utc>) -> anyhow::Result<Vec<AutomationRecord>> {
        let minute = start_of_minute(now);
        let mut tx = self.pool.begin().await?;
        let sql = format!(
            "SELECT {AUTOMATION_COLUMNS} FROM automations \
             WHERE enabled = TRUE \
               AND (last_run_at IS NULL OR last_run_at < $1) \
               AND (last_status IS DISTINCT FROM 'running' OR last_run_at < $2) \
             ORDER BY last_run_at NULLS FIRST LIMIT 25 \
             FOR UPDATE SKIP LOCKED"
        );
        let candidates = sqlx::query(&sql)
            .bind(minute)
            .bind(now - chrono::Duration::minutes(30))
            .fetch_all(&mut *tx)
            .await?;

        let mut claimed = Vec::new();
        for row in candidates {
            let auto = map_automation(row)?;
            let schedule = match CronSchedule::parse(&auto.cron_expression) {
                Ok(schedule) => schedule,
                Err(error) => {
                    tracing::warn!(automation = %auto.id, %error, "invalid cron expression");
                    sqlx::query(
                        "UPDATE automations SET last_run_at = $2, last_status = 'failed', last_result = $3 WHERE id = $1",
                    )
                    .bind(auto.id)
                    .bind(now)
                    .bind(format!("invalid cron expression: {error}"))
                    .execute(&mut *tx)
                    .await?;
                    continue;
                }
            };
            if !schedule.is_due(auto.last_run_at, now) {
                continue;
            }
            let affected = sqlx::query(
                "UPDATE automations SET last_run_at = $2, last_status = 'running', last_result = NULL \
                 WHERE id = $1 AND enabled = TRUE AND (last_run_at IS NULL OR last_run_at < $3)",
            )
            .bind(auto.id)
            .bind(now)
            .bind(minute)
            .execute(&mut *tx)
            .await?
            .rows_affected();
            if affected == 1 {
                claimed.push(auto);
            }
        }
        tx.commit().await?;
        Ok(claimed)
    }

    pub async fn mark_ran(
        &self,
        id: Uuid,
        status: &str,
        detail: Option<&str>,
    ) -> anyhow::Result<()> {
        // An on-demand run never passed through `claim_due`, so the finish is also where
        // `last_run_at` is written; for a scheduled run this only moves it by seconds.
        sqlx::query(
            "UPDATE automations SET last_run_at = $2, last_status = $3, last_result = $4 WHERE id = $1",
        )
        .bind(id)
        .bind(Utc::now())
        .bind(status)
        .bind(detail)
        .execute(&self.pool)
        .await?;
        Ok(())
    }
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/v1/automations",
            get(list_automations).post(create_automation),
        )
        .route(
            "/api/v1/automations/{automation_id}",
            patch(update_automation),
        )
        .route(
            "/api/v1/automations/{automation_id}/run",
            post(trigger_automation),
        )
        .route("/api/v1/automations/scan-local", post(scan_local_agents))
}

#[utoipa::path(
    get,
    path = "/api/v1/automations",
    tag = "automations",
    responses(
        (status = 200, description = "Automations list including daily-self-evolve", body = Vec<AutomationRecord>),
        (status = 401, description = "Unauthorized", body = ApiError)
    )
)]
pub async fn list_automations(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Vec<AutomationRecord>>, ApiError> {
    let context = guards::require_auth_context(&state, &headers).await?;
    let visible = crate::api::guards::visible_projects(&state, &context).await?;
    let mut list = state
        .automations
        .list(context.organization.id)
        .await
        .map_err(ApiError::internal)?;
    list.retain(|automation| visible.sees(automation.project_id));
    Ok(Json(list))
}

#[utoipa::path(
    post,
    path = "/api/v1/automations",
    tag = "automations",
    request_body = CreateAutomationPayload,
    responses(
        (status = 200, description = "Automation created", body = AutomationRecord),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Forbidden", body = ApiError)
    )
)]
pub async fn create_automation(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<CreateAutomationPayload>,
) -> Result<Json<AutomationRecord>, ApiError> {
    let context = guards::require_auth_context(&state, &headers).await?;
    if let Some(project_id) = payload.project_id {
        guards::ensure_project_access(&state, &headers, project_id).await?;
    }
    if !context.role.can_create_project() {
        return Err(ApiError::forbidden("Viewers cannot create automations"));
    }
    if !SUPPORTED_KINDS.contains(&payload.kind.as_str()) {
        return Err(ApiError::validation(format!(
            "`{}` is not an automation kind the server can run",
            payload.kind
        )));
    }
    CronSchedule::parse(&payload.cron_expression)
        .map_err(|error| ApiError::validation(format!("invalid cron expression: {error}")))?;
    let id = Uuid::new_v4();
    let now = Utc::now();
    let runtime = payload
        .target_runtime
        .unwrap_or_else(|| GENERIC_CLI_RUNTIME.into());
    // The daily order is a server constant: a stored prompt cannot change what it does.
    let prompt = if payload.kind == "daily_self_evolve" {
        DAILY_ORDER_PROMPT.to_string()
    } else {
        payload.prompt.clone()
    };

    sqlx::query(
        "INSERT INTO automations (id, organization_id, project_id, name, kind, cron_expression, skill_slug, target_runtime, working_directory, prompt, enabled, created_at) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12)",
    )
    .bind(id)
    .bind(context.organization.id)
    .bind(payload.project_id)
    .bind(&payload.name)
    .bind(&payload.kind)
    .bind(&payload.cron_expression)
    .bind(&payload.skill_slug)
    .bind(&runtime)
    .bind(&payload.working_directory)
    .bind(&prompt)
    .bind(payload.enabled)
    .bind(now)
    .execute(&state.db)
    .await
    .map_err(ApiError::internal)?;

    let created = state
        .automations
        .get(context.organization.id, id)
        .await
        .map_err(ApiError::internal)?
        .ok_or_else(|| ApiError::internal(anyhow::anyhow!("missing created automation")))?;

    Ok(Json(created))
}

#[utoipa::path(
    patch,
    path = "/api/v1/automations/{automation_id}",
    tag = "automations",
    params(("automation_id" = Uuid, Path, description = "Automation identifier")),
    request_body = UpdateAutomationPayload,
    responses(
        (status = 200, description = "Automation updated", body = AutomationRecord),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Forbidden", body = ApiError),
        (status = 422, description = "Automation not found", body = ApiError)
    )
)]
pub async fn update_automation(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(automation_id): AxumPath<Uuid>,
    Json(payload): Json<UpdateAutomationPayload>,
) -> Result<Json<AutomationRecord>, ApiError> {
    let context = guards::require_auth_context(&state, &headers).await?;
    if !context.role.can_create_project() {
        return Err(ApiError::forbidden("Viewers cannot update automations"));
    }

    let existing = state
        .automations
        .get(context.organization.id, automation_id)
        .await
        .map_err(ApiError::internal)?
        .ok_or_else(|| ApiError::validation("Automation not found"))?;
    if !crate::governance::can_access_project_id(&state, &context, existing.project_id).await {
        return Err(ApiError::validation("Automation not found"));
    }
    if existing.kind == "daily_self_evolve" && payload.prompt.is_some() {
        return Err(ApiError::validation(
            "The daily order is fixed by the server and its prompt cannot be edited",
        ));
    }
    if let Some(expression) = payload.cron_expression.as_deref() {
        CronSchedule::parse(expression)
            .map_err(|error| ApiError::validation(format!("invalid cron expression: {error}")))?;
    }

    let affected = sqlx::query(
        "UPDATE automations SET cron_expression = COALESCE($3, cron_expression), enabled = COALESCE($4, enabled), prompt = COALESCE($5, prompt) WHERE id = $1 AND organization_id = $2",
    )
    .bind(automation_id)
    .bind(context.organization.id)
    .bind(payload.cron_expression)
    .bind(payload.enabled)
    .bind(payload.prompt)
    .execute(&state.db)
    .await
    .map_err(ApiError::internal)?
    .rows_affected();

    if affected == 0 {
        return Err(ApiError::validation("Automation not found"));
    }

    let updated = state
        .automations
        .get(context.organization.id, automation_id)
        .await
        .map_err(ApiError::internal)?
        .ok_or_else(|| ApiError::validation("Automation not found"))?;
    Ok(Json(updated))
}

#[utoipa::path(
    post,
    path = "/api/v1/automations/{automation_id}/run",
    tag = "automations",
    params(("automation_id" = Uuid, Path, description = "Automation identifier")),
    responses(
        (status = 200, description = "The run finished; `last_status` is `noop`, `triggered` or `failed` and `last_result` says why", body = AutomationRecord),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Forbidden", body = ApiError),
        (status = 422, description = "Automation not found", body = ApiError)
    )
)]
pub async fn trigger_automation(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(automation_id): AxumPath<Uuid>,
) -> Result<Json<AutomationRecord>, ApiError> {
    let context = guards::require_auth_context(&state, &headers).await?;
    if !context.role.can_create_project() {
        return Err(ApiError::forbidden("Viewers cannot trigger automations"));
    }

    let auto = state
        .automations
        .get(context.organization.id, automation_id)
        .await
        .map_err(ApiError::internal)?
        .ok_or_else(|| ApiError::validation("Automation not found"))?;

    if !crate::governance::can_access_project_id(&state, &context, auto.project_id).await {
        return Err(ApiError::validation("Automation not found"));
    }
    execute_automation(&state, &auto).await;

    let updated = state
        .automations
        .get(context.organization.id, automation_id)
        .await
        .map_err(ApiError::internal)?
        .ok_or_else(|| ApiError::validation("Automation not found"))?;
    Ok(Json(updated))
}

#[utoipa::path(
    post,
    path = "/api/v1/automations/scan-local",
    tag = "automations",
    responses(
        (status = 200, description = "Local ~/.agents skills imported into registry", body = ScanLocalAgentsResponse),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Forbidden", body = ApiError)
    )
)]
pub async fn scan_local_agents(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<ScanLocalAgentsResponse>, ApiError> {
    let context = guards::require_auth_context(&state, &headers).await?;
    if !context.role.can_create_project() {
        return Err(ApiError::forbidden("Viewers cannot scan local ~/.agents"));
    }

    let mut dirs = Vec::new();
    if let Ok(home) = std::env::var("HOME") {
        let home_skills = PathBuf::from(home).join(".agents").join("skills");
        if home_skills.is_dir() {
            dirs.push(home_skills);
        }
    }

    let mut slugs = Vec::new();
    let mut scanned_dirs = Vec::new();

    for dir in dirs {
        scanned_dirs.push(dir.display().to_string());
        if let Ok(entries) = std::fs::read_dir(&dir) {
            for entry in entries.flatten() {
                let skill_md = entry.path().join("SKILL.md");
                if skill_md.is_file() {
                    if let Ok(content) = std::fs::read_to_string(&skill_md) {
                        if let Ok(record) = parse_skill_markdown(
                            &content,
                            SkillProvenance {
                                author: "local-agents".into(),
                                license: "local".into(),
                                source_repo: Some(skill_md.display().to_string()),
                                source_commit: None,
                            },
                        ) {
                            if state
                                .skills
                                .upsert_skill(context.organization.id, &record)
                                .await
                                .is_ok()
                            {
                                slugs.push(record.slug);
                            }
                        }
                    }
                }
            }
        }
    }

    Ok(Json(ScanLocalAgentsResponse {
        scanned_dirs,
        imported_skills_count: slugs.len(),
        skill_slugs: slugs,
    }))
}

/// Runs the order registered for the record's kind and records what actually happened.
///
/// The old implementation ran `sh -c 'echo …'` for every kind and wrote `triggered`, so a row that
/// did nothing looked like it had evolved something. Here a kind without an order is `failed`, a
/// daily order with nothing to report is `noop`, and the daily order with drafts or failed reviews
/// is `triggered` because it produced a real proposal summary. It never writes code.
pub async fn execute_automation(state: &AppState, auto: &AutomationRecord) -> RunOutcome {
    let (outcome, detail) = run_order(&state.db, auto.organization_id, &auto.kind).await;
    if outcome == RunOutcome::Failed {
        tracing::warn!(automation = %auto.id, kind = %auto.kind, %detail, "automation failed");
    }
    if let Err(error) = state
        .automations
        .mark_ran(auto.id, outcome.as_str(), Some(&detail))
        .await
    {
        tracing::warn!(%error, automation = %auto.id, "failed to record the automation outcome");
    }
    outcome
}

/// The orders the server knows, by kind. Pure enough to test against a database without the HTTP
/// state: a kind with no order cannot silently succeed.
pub async fn run_order(pool: &PgPool, organization_id: Uuid, kind: &str) -> (RunOutcome, String) {
    match kind {
        "daily_self_evolve" => daily_self_evolve_report(pool, organization_id).await,
        _ => (
            RunOutcome::Failed,
            format!("no order is registered for kind `{kind}`"),
        ),
    }
}

/// The daily order, read-only: it counts open review drafts, the rules that came back, and the
/// reviews that failed in the last day, and writes that sentence as the result. It proposes a rule;
/// it does not change code, a lesson's status or a merge.
async fn daily_self_evolve_report(pool: &PgPool, organization_id: Uuid) -> (RunOutcome, String) {
    let drafts: Result<(i64, i64), sqlx::Error> = sqlx::query_as(
        "SELECT count(*)::bigint, count(*) FILTER (WHERE (SELECT count(*) FROM lesson_occurrences lo WHERE lo.lesson_id = l.id) >= 2)::bigint \
         FROM lessons l JOIN projects p ON p.id = l.project_id \
         WHERE p.organization_id = $1 AND l.status = 'draft' AND l.source = 'review'",
    )
    .bind(organization_id)
    .fetch_one(pool)
    .await;

    let (drafts, recurring) = match drafts {
        Ok(counts) => counts,
        Err(error) => {
            return (
                RunOutcome::Failed,
                format!("could not read the drafts: {error}"),
            )
        }
    };

    let failed_reviews: Result<i64, sqlx::Error> = sqlx::query_scalar(
        "SELECT count(*)::bigint FROM task_reviews tr \
         JOIN runs r ON r.id = tr.run_id JOIN projects p ON p.id = r.project_id \
         WHERE p.organization_id = $1 AND tr.verdict = 'fail' AND tr.created_at >= now() - interval '24 hours'",
    )
    .bind(organization_id)
    .fetch_one(pool)
    .await;

    let failed_reviews = match failed_reviews {
        Ok(count) => count,
        Err(error) => {
            return (
                RunOutcome::Failed,
                format!("could not read the failed reviews: {error}"),
            )
        }
    };

    if drafts == 0 && failed_reviews == 0 {
        return (
            RunOutcome::Noop,
            "nothing to propose: no open draft and no failed review in the last 24 hours".into(),
        );
    }

    (
        RunOutcome::Triggered,
        format!(
            "{drafts} open draft(s), {recurring} rule(s) seen more than once, {failed_reviews} failed review(s) in 24h. A rule reaches an agent when a later review proves it or a person keeps it; this order changes nothing."
        ),
    )
}

fn map_automation(row: sqlx::postgres::PgRow) -> anyhow::Result<AutomationRecord> {
    Ok(AutomationRecord {
        id: row.try_get(0)?,
        organization_id: row.try_get(1)?,
        project_id: row.try_get(2)?,
        name: row.try_get(3)?,
        kind: row.try_get(4)?,
        cron_expression: row.try_get(5)?,
        skill_slug: row.try_get(6)?,
        target_runtime: row.try_get(7)?,
        working_directory: row.try_get(8)?,
        prompt: row.try_get(9)?,
        enabled: row.try_get(10)?,
        last_run_at: row.try_get(11)?,
        last_status: row.try_get(12)?,
        last_result: row.try_get(13)?,
        created_at: row.try_get(14)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn at(hour: u32, minute: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 14, hour, minute, 0).unwrap()
    }

    /// The one case that needs PostgreSQL: the cron decides what is due, the claim lets a row run
    /// once per minute, and the daily order answers `noop` or `triggered` from the real tables.
    ///
    /// It runs only when `KEPLER_TEST_DATABASE_URL` points at a throwaway database, so the ordinary
    /// suite stays database-free.
    #[tokio::test]
    async fn a_row_runs_once_per_matching_minute_and_reports_what_it_found() {
        let Ok(url) = std::env::var("KEPLER_TEST_DATABASE_URL") else {
            eprintln!("KEPLER_TEST_DATABASE_URL is unset: skipping the PostgreSQL automation case");
            return;
        };
        let pool = sqlx::PgPool::connect(&url).await.expect("test database");
        sqlx::migrate!("../../migrations")
            .run(&pool)
            .await
            .expect("migrations");
        let store = AutomationStore::new(pool.clone());

        let organization = Uuid::new_v4();
        let project = Uuid::new_v4();
        let run_id = Uuid::new_v4();
        let task_id = Uuid::new_v4();
        sqlx::query("INSERT INTO organizations (id, name) VALUES ($1, $2)")
            .bind(organization)
            .bind("automation-test")
            .execute(&pool)
            .await
            .expect("organization");
        sqlx::query("INSERT INTO projects (id, name, organization_id) VALUES ($1, $2, $3)")
            .bind(project)
            .bind("automation-test")
            .bind(organization)
            .execute(&pool)
            .await
            .expect("project");
        sqlx::query(
            "INSERT INTO runs (id, project_id, goal, status) VALUES ($1, $2, 'test', 'executing')",
        )
        .bind(run_id)
        .bind(project)
        .execute(&pool)
        .await
        .expect("run");
        sqlx::query("INSERT INTO tasks (id, run_id, agent, title, status, acceptance_criteria) VALUES ($1, $2, 'agent', 'test', 'running', 'test')")
            .bind(task_id)
            .bind(run_id)
            .execute(&pool)
            .await
            .expect("task");

        store
            .ensure_default_self_evolve(organization)
            .await
            .expect("seed");
        let auto = store
            .list(organization)
            .await
            .expect("list")
            .into_iter()
            .find(|a| a.kind == "daily_self_evolve")
            .expect("seeded row");
        assert!(!auto.enabled, "the stub order seeds disabled");
        assert_eq!(
            auto.prompt, DAILY_ORDER_PROMPT,
            "the prompt is a server constant"
        );
        assert!(store.claim_due(at(3, 0)).await.expect("claim").is_empty());

        sqlx::query("UPDATE automations SET enabled = TRUE, last_run_at = NULL WHERE id = $1")
            .bind(auto.id)
            .execute(&pool)
            .await
            .expect("enable");

        assert!(
            store.claim_due(at(3, 1)).await.expect("claim").is_empty(),
            "the cron is 0 3 * * *: 03:01 is not a matching minute"
        );
        let claimed = store.claim_due(at(3, 0)).await.expect("claim");
        assert_eq!(claimed.len(), 1, "03:00 is the matching minute");
        assert!(
            store.claim_due(at(3, 0)).await.expect("claim").is_empty(),
            "a second tick in the same minute must not claim the row again"
        );

        let (outcome, detail) = run_order(&pool, organization, "daily_self_evolve").await;
        assert_eq!(outcome, RunOutcome::Noop, "{detail}");
        store
            .mark_ran(auto.id, outcome.as_str(), Some(&detail))
            .await
            .expect("mark");

        // One review draft, seen twice, is something to propose.
        let review_id = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO task_reviews (id, organization_id, task_id, run_id, reviewer, verdict, notes, files) VALUES ($1, $2, $3, $4, 'reviewer', 'fail', 'src/a.rs:1 x', '[]')",
        )
        .bind(review_id)
        .bind(organization)
        .bind(task_id)
        .bind(run_id)
        .execute(&pool)
        .await
        .expect("review");
        let lesson_id = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO lessons (id, project_id, statement, evidence, root_cause, remediation, status, source, rule, file_path) VALUES ($1, $2, 'statement', 'evidence', 'cause', 'fix', 'draft', 'review', 'x', 'src/a.rs')",
        )
        .bind(lesson_id)
        .bind(project)
        .execute(&pool)
        .await
        .expect("lesson");
        sqlx::query(
            "INSERT INTO lesson_occurrences (lesson_id, task_review_id) VALUES ($1, $2) ON CONFLICT DO NOTHING",
        )
        .bind(lesson_id)
        .bind(review_id)
        .execute(&pool)
        .await
        .expect("occurrence");
        let review_two = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO task_reviews (id, organization_id, task_id, run_id, reviewer, verdict, notes, files) VALUES ($1, $2, $3, $4, 'reviewer', 'fail', 'src/a.rs:1 x', '[]')",
        )
        .bind(review_two)
        .bind(organization)
        .bind(task_id)
        .bind(run_id)
        .execute(&pool)
        .await
        .expect("second review");
        sqlx::query(
            "INSERT INTO lesson_occurrences (lesson_id, task_review_id) VALUES ($1, $2) ON CONFLICT DO NOTHING",
        )
        .bind(lesson_id)
        .bind(review_two)
        .execute(&pool)
        .await
        .expect("second occurrence");

        let (outcome, detail) = run_order(&pool, organization, "daily_self_evolve").await;
        assert_eq!(outcome, RunOutcome::Triggered, "{detail}");
        assert!(detail.contains("1 open draft(s)"), "{detail}");
        assert!(detail.contains("1 rule(s) seen more than once"), "{detail}");

        let (outcome, detail) = run_order(&pool, organization, "custom").await;
        assert_eq!(outcome, RunOutcome::Failed);
        assert!(detail.contains("no order is registered"), "{detail}");

        // An on-demand run never passes through claim_due: the finish must still write last_run_at.
        let on_demand = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO automations (id, organization_id, name, kind, cron_expression, target_runtime, prompt, enabled) VALUES ($1, $2, 'on-demand', 'knowledge_refresh', '0 3 * * *', 'generic_cli', 'x', FALSE)",
        )
        .bind(on_demand)
        .bind(organization)
        .execute(&pool)
        .await
        .expect("on-demand row");
        let (outcome, detail) = run_order(&pool, organization, "knowledge_refresh").await;
        store
            .mark_ran(on_demand, outcome.as_str(), Some(&detail))
            .await
            .expect("mark on demand");
        let row = store
            .get(organization, on_demand)
            .await
            .expect("get")
            .expect("row");
        assert_eq!(row.last_status.as_deref(), Some("failed"));
        assert!(
            row.last_run_at.is_some(),
            "an on-demand run records its instant"
        );
        assert_eq!(row.last_result.as_deref(), Some(detail.as_str()));

        sqlx::query("DELETE FROM automations WHERE organization_id = $1")
            .bind(organization)
            .execute(&pool)
            .await
            .expect("cleanup automations");
        sqlx::query("DELETE FROM lessons WHERE project_id = $1")
            .bind(project)
            .execute(&pool)
            .await
            .expect("cleanup lessons");
        sqlx::query("DELETE FROM task_reviews WHERE run_id = $1")
            .bind(run_id)
            .execute(&pool)
            .await
            .expect("cleanup reviews");
        sqlx::query("DELETE FROM tasks WHERE run_id = $1")
            .bind(run_id)
            .execute(&pool)
            .await
            .expect("cleanup tasks");
        sqlx::query("DELETE FROM runs WHERE id = $1")
            .bind(run_id)
            .execute(&pool)
            .await
            .expect("cleanup run");
        sqlx::query("DELETE FROM projects WHERE id = $1")
            .bind(project)
            .execute(&pool)
            .await
            .expect("cleanup project");
        sqlx::query("DELETE FROM organizations WHERE id = $1")
            .bind(organization)
            .execute(&pool)
            .await
            .expect("cleanup organization");
    }
}
