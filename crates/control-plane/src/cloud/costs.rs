//! What the servers cost. Three kinds of figures that never mix: a price a person wrote, what Google says was
//! spent, and our own estimate of the month.
//!
//! What was spent is only in the billing export, a BigQuery table that a person turns on once. Reading it is
//! billed by Google past a free allowance, so it is read at most four times a day and kept.

use axum::{
    extract::{Path, State},
    http::HeaderMap,
    routing::{get, put},
    Json, Router,
};
use chrono::{DateTime, Months, NaiveDate, TimeDelta, Utc};
use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use utoipa::ToSchema;

use super::machines::{is_name, Google};
use super::servers::governor;
use crate::{
    api::auth::is_agent,
    audit::{audit_best_effort, NewAudit},
    auth::AuthContext,
    error::ApiError,
    state::AppState,
};

/// A question that would read more than this is refused by Google and costs nothing.
const MOST_BYTES: &str = "1000000000";
/// Google writes the export several times a day: after this long without a new row the figure is old.
const OLD_AFTER: TimeDelta = TimeDelta::days(3);
/// Fewer days than this say nothing about a month.
const ENOUGH: TimeDelta = TimeDelta::days(3);

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/cloud/costs", get(cloud_costs))
        .route(
            "/api/v1/cloud/costs/google",
            put(connect_export).delete(disconnect_export),
        )
        .route(
            "/api/v1/cloud/costs/servers/{name}",
            put(set_price).delete(remove_price),
        )
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow, ToSchema)]
pub struct FixedPrice {
    pub name: String,
    pub monthly_cents: i64,
    pub currency: String,
    /// When a person wrote it.
    pub entered_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct GoogleSpent {
    pub currency: String,
    /// What Google charged this month, credits taken off. Read, not estimated.
    pub cents: i64,
    /// The last use that the figure covers.
    pub covers_until: DateTime<Utc>,
    /// Our own estimate of the whole month. Null while there are too few days.
    pub estimate_cents: Option<i64>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct GoogleCosts {
    pub export_table: String,
    /// The month of the figures, `YYYY-MM`.
    pub month: Option<String>,
    pub spent: Vec<GoogleSpent>,
    /// When the export was last read well.
    pub read_at: Option<DateTime<Utc>>,
    /// No new row for three days.
    pub old: bool,
    /// Why the last reading failed. Older figures stay, with their dates.
    pub problem: Option<String>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct CloudCosts {
    pub servers: Vec<FixedPrice>,
    /// Null when no export is connected: that is not zero.
    pub google: Option<GoogleCosts>,
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct FixedPricePayload {
    pub monthly_cents: i64,
    /// Three capital letters, such as `EUR`.
    pub currency: String,
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct BillingExportPayload {
    /// `project.dataset.gcp_billing_export_v1_...`
    pub export_table: String,
}

/// What is kept of a reading.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Reading {
    month: String,
    spent: Vec<GoogleSpent>,
    newest_row: DateTime<Utc>,
}

/// The table goes inside the question, so only the characters of a name get there.
fn is_export(table: &str) -> bool {
    let word = |text: &str| {
        !text.is_empty()
            && text.len() <= 300
            && text.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    };
    match table.split('.').collect::<Vec<_>>()[..] {
        [project, dataset, name] => {
            is_name(project)
                && word(dataset)
                && word(name)
                && ["gcp_billing_export_v1_", "gcp_billing_export_resource_v1_"]
                    .iter()
                    .any(|start| name.starts_with(start))
        }
        _ => false,
    }
}

/// Google counts its months in the time of California.
fn question(table: &str) -> String {
    let net = "cost + IFNULL((SELECT SUM(c.amount) FROM UNNEST(credits) c), 0)";
    let month = "FORMAT_DATE('%Y%m', CURRENT_DATE('America/Los_Angeles'))";
    format!(
        "SELECT currency, {month}, \
         IF(COUNTIF(invoice.month = {month}) = 0, NULL, \
         CAST(ROUND(100 * SUM(IF(invoice.month = {month}, {net}, 0))) AS INT64)), \
         UNIX_SECONDS(MAX(usage_end_time)), UNIX_SECONDS(MAX(export_time)) \
         FROM `{table}` GROUP BY currency ORDER BY currency"
    )
}

fn month_start(month: &str) -> Option<NaiveDate> {
    NaiveDate::from_ymd_opt(
        month.get(..4)?.parse().ok()?,
        month.get(4..)?.parse().ok()?,
        1,
    )
}

fn estimate(cents: i64, month: &str, covers_until: DateTime<Utc>) -> Option<i64> {
    let start = month_start(month)?;
    let whole = start.checked_add_months(Months::new(1))? - start;
    let passed = covers_until - start.and_hms_opt(0, 0, 0)?.and_utc();
    if passed < ENOUGH || cents <= 0 {
        return None;
    }
    let share = whole.num_seconds() as f64 / passed.min(whole).num_seconds() as f64;
    Some((cents as f64 * share).round() as i64)
}

/// The answer of BigQuery. Anything that is not whole is an error, never a zero.
fn read_answer(answer: &Value) -> Result<Reading, String> {
    let strange = || "BigQuery answered something else.".to_string();
    if answer["jobComplete"] != true {
        return Err("BigQuery did not finish in time.".to_string());
    }
    let rows = answer.get("rows").and_then(Value::as_array);
    let rows = rows
        .filter(|rows| !rows.is_empty())
        .ok_or("The export has no rows yet. Google can take a day to write the first ones.")?;
    let mut reading: Option<Reading> = None;
    for row in rows {
        let cell = |at: usize| row["f"][at]["v"].as_str().ok_or_else(strange);
        let number = |at: usize| cell(at)?.parse::<i64>().map_err(|_| strange());
        let time = |at: usize| DateTime::from_timestamp(number(at)?, 0).ok_or_else(strange);
        let (month, covers_until, newest) = (cell(1)?, time(3)?, time(4)?);
        month_start(month).ok_or_else(strange)?;
        let reading = reading.get_or_insert_with(|| Reading {
            month: month.to_string(),
            spent: Vec::new(),
            newest_row: newest,
        });
        reading.newest_row = reading.newest_row.max(newest);
        // No row of this month yet: not known, which is not zero.
        if row["f"][2].get("v") == Some(&Value::Null) {
            continue;
        }
        let cents = number(2)?;
        reading.spent.push(GoogleSpent {
            currency: cell(0)?.to_string(),
            cents,
            covers_until,
            estimate_cents: estimate(cents, month, covers_until),
        });
    }
    reading.ok_or_else(strange)
}

async fn read_export(
    state: &AppState,
    context: &AuthContext,
    table: &str,
) -> Result<Reading, String> {
    let google = Google::connect(state, context.organization.id)
        .await
        .map_err(|error| error.message)?;
    let project = google
        .project
        .as_deref()
        .ok_or("The key names no project to ask from.")?;
    let address = format!("{}/projects/{project}/queries", state.cloud.google.bigquery);
    let body = json!({
        "query": question(table),
        "useLegacySql": false,
        "maximumBytesBilled": MOST_BYTES,
        "timeoutMs": 15000,
    });
    let answer = google.call(Method::POST, &address, Some(&body)).await;
    read_answer(&answer.map_err(|error| error.message)?)
}

#[derive(sqlx::FromRow)]
struct Export {
    export_table: String,
    used_up: bool,
    reading: Option<sqlx::types::Json<Reading>>,
    read_at: Option<DateTime<Utc>>,
    problem: Option<String>,
}

async fn google_costs(
    state: &AppState,
    context: &AuthContext,
) -> Result<Option<GoogleCosts>, ApiError> {
    let organization = context.organization.id;
    // Whoever gets the row back asks Google: two pages open together ask once.
    let due: Option<String> = sqlx::query_scalar(
        "UPDATE cloud_billing_exports SET tried_at = now(), reads_on = (now() AT TIME ZONE 'UTC')::date,
             reads = CASE WHEN reads_on = (now() AT TIME ZONE 'UTC')::date THEN reads + 1 ELSE 1 END
         WHERE organization_id = $1 AND export_table IS NOT NULL
           AND (tried_at IS NULL OR tried_at < now() - interval '6 hours')
           AND (reads < 4 OR reads_on IS DISTINCT FROM (now() AT TIME ZONE 'UTC')::date)
         RETURNING export_table",
    )
    .bind(organization)
    .fetch_optional(&state.db)
    .await
    .map_err(ApiError::internal)?;
    if let Some(table) = due {
        let read = read_export(state, context, &table).await;
        let problem = read.as_ref().err().cloned();
        // A table changed in the meantime does not get the figures of the one before.
        sqlx::query(
            "UPDATE cloud_billing_exports SET problem = $3, reading = COALESCE($4, reading),
                 read_at = CASE WHEN $4 IS NULL THEN read_at ELSE now() END
             WHERE organization_id = $1 AND export_table = $2",
        )
        .bind(organization)
        .bind(&table)
        .bind(problem)
        .bind(read.ok().map(sqlx::types::Json))
        .execute(&state.db)
        .await
        .map_err(ApiError::internal)?;
    }
    let kept: Option<Export> = sqlx::query_as(
        "SELECT export_table, reading, read_at, problem, tried_at IS NULL AS used_up
         FROM cloud_billing_exports WHERE organization_id = $1 AND export_table IS NOT NULL",
    )
    .bind(organization)
    .fetch_optional(&state.db)
    .await
    .map_err(ApiError::internal)?;
    Ok(kept.map(|kept| {
        let reading = kept.reading.map(|reading| reading.0);
        GoogleCosts {
            export_table: kept.export_table,
            old: reading
                .as_ref()
                .is_some_and(|reading| Utc::now() - reading.newest_row > OLD_AFTER),
            month: reading.as_ref().map(|reading| {
                let (year, month) = reading.month.split_at(4);
                format!("{year}-{month}")
            }),
            spent: reading.map(|reading| reading.spent).unwrap_or_default(),
            read_at: kept.read_at,
            problem: if kept.used_up {
                Some(
                    "It was read four times today, which is the most. It is read again tomorrow."
                        .to_string(),
                )
            } else {
                kept.problem
            },
        }
    }))
}

async fn costs(state: &AppState, context: &AuthContext) -> Result<Json<CloudCosts>, ApiError> {
    let servers = sqlx::query_as(
        "SELECT name, monthly_cents, currency, entered_at FROM cloud_fixed_prices
         WHERE organization_id = $1 ORDER BY name",
    )
    .bind(context.organization.id)
    .fetch_all(&state.db)
    .await
    .map_err(ApiError::internal)?;
    Ok(Json(CloudCosts {
        servers,
        google: google_costs(state, context).await?,
    }))
}

async fn person(state: &AppState, headers: &HeaderMap) -> Result<AuthContext, ApiError> {
    let context = governor(state, headers).await?;
    if is_agent(headers) {
        return Err(ApiError::forbidden("An agent asks: a person does it."));
    }
    Ok(context)
}

async fn write_down(state: &AppState, context: &AuthContext, action: &str, id: &str, what: Value) {
    audit_best_effort(
        &state.db,
        context.organization.id,
        NewAudit {
            actor_user_id: Some(context.user.id),
            actor_email: context.user.email.clone(),
            actor_role: context.role.as_str().to_string(),
            action: format!("cloud:costs:{action}"),
            resource_type: "cloud_costs".to_string(),
            resource_id: Some(id.to_string()),
            outcome: "success",
            details: what.to_string(),
        },
    )
    .await;
}

#[utoipa::path(
    get,
    path = "/api/v1/cloud/costs",
    tag = "cloud",
    summary = "What the servers cost: prices written by a person, and what Google says was spent",
    responses(
        (status = 200, description = "Costs", body = CloudCosts),
        (status = 401, description = "Missing or invalid session", body = crate::error::ApiError),
        (status = 403, description = "Needs owner or admin", body = crate::error::ApiError)
    )
)]
pub async fn cloud_costs(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<CloudCosts>, ApiError> {
    let context = governor(&state, &headers).await?;
    costs(&state, &context).await
}

#[utoipa::path(
    put,
    path = "/api/v1/cloud/costs/servers/{name}",
    tag = "cloud",
    params(("name" = String, Path, description = "Server name")),
    summary = "Write the fixed monthly price of a server",
    request_body = FixedPricePayload,
    responses(
        (status = 200, description = "Costs", body = CloudCosts),
        (status = 401, description = "Missing or invalid session", body = crate::error::ApiError),
        (status = 403, description = "Needs owner or admin, never an agent", body = crate::error::ApiError),
        (status = 422, description = "Not a name, a price or a currency", body = crate::error::ApiError)
    )
)]
pub async fn set_price(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(name): Path<String>,
    Json(payload): Json<FixedPricePayload>,
) -> Result<Json<CloudCosts>, ApiError> {
    let context = person(&state, &headers).await?;
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 80 || name.chars().any(char::is_control) {
        return Err(ApiError::validation("Write a name of up to 80 letters."));
    }
    if !(0..=100_000_000).contains(&payload.monthly_cents) {
        return Err(ApiError::validation(
            "The price goes from 0 to 1,000,000 a month.",
        ));
    }
    if payload.currency.len() != 3 || !payload.currency.chars().all(|c| c.is_ascii_uppercase()) {
        return Err(ApiError::validation(
            "The currency is three capital letters.",
        ));
    }
    sqlx::query(
        "INSERT INTO cloud_fixed_prices (organization_id, name, monthly_cents, currency)
         VALUES ($1, $2, $3, $4)
         ON CONFLICT (organization_id, name) DO UPDATE
         SET monthly_cents = EXCLUDED.monthly_cents, currency = EXCLUDED.currency, entered_at = now()",
    )
    .bind(context.organization.id)
    .bind(name)
    .bind(payload.monthly_cents)
    .bind(&payload.currency)
    .execute(&state.db)
    .await
    .map_err(ApiError::internal)?;
    let what = json!({ "monthly_cents": payload.monthly_cents, "currency": payload.currency });
    write_down(&state, &context, "price", name, what).await;
    costs(&state, &context).await
}

#[utoipa::path(
    delete,
    path = "/api/v1/cloud/costs/servers/{name}",
    tag = "cloud",
    params(("name" = String, Path, description = "Server name")),
    summary = "Remove the fixed monthly price of a server",
    responses(
        (status = 200, description = "Costs", body = CloudCosts),
        (status = 401, description = "Missing or invalid session", body = crate::error::ApiError),
        (status = 403, description = "Needs owner or admin, never an agent", body = crate::error::ApiError),
        (status = 404, description = "No price with this name", body = crate::error::ApiError)
    )
)]
pub async fn remove_price(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(name): Path<String>,
) -> Result<Json<CloudCosts>, ApiError> {
    let context = person(&state, &headers).await?;
    let gone =
        sqlx::query("DELETE FROM cloud_fixed_prices WHERE organization_id = $1 AND name = $2")
            .bind(context.organization.id)
            .bind(&name)
            .execute(&state.db)
            .await
            .map_err(ApiError::internal)?;
    if gone.rows_affected() == 0 {
        return Err(ApiError::not_found("No price has this name."));
    }
    write_down(&state, &context, "price_removed", &name, json!({})).await;
    costs(&state, &context).await
}

#[utoipa::path(
    put,
    path = "/api/v1/cloud/costs/google",
    tag = "cloud",
    summary = "Connect the billing export of Google Cloud, and read it now",
    request_body = BillingExportPayload,
    responses(
        (status = 200, description = "Costs, with the reason when the export could not be read", body = CloudCosts),
        (status = 401, description = "Missing or invalid session", body = crate::error::ApiError),
        (status = 403, description = "Needs owner or admin, never an agent", body = crate::error::ApiError),
        (status = 422, description = "Not a table of the billing export", body = crate::error::ApiError)
    )
)]
pub async fn connect_export(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<BillingExportPayload>,
) -> Result<Json<CloudCosts>, ApiError> {
    let context = person(&state, &headers).await?;
    let table = payload.export_table.trim().replace(':', ".");
    if !is_export(&table) {
        return Err(ApiError::validation(
            "Write the whole name: project.dataset.gcp_billing_export_v1_ and the rest.",
        ));
    }
    // The figures of another table do not stay under the name of this one.
    sqlx::query(
        "INSERT INTO cloud_billing_exports AS kept (organization_id, export_table) VALUES ($1, $2)
         ON CONFLICT (organization_id) DO UPDATE SET export_table = EXCLUDED.export_table,
             tried_at = NULL, problem = NULL,
             reading = CASE WHEN kept.export_table = EXCLUDED.export_table THEN kept.reading END,
             read_at = CASE WHEN kept.export_table = EXCLUDED.export_table THEN kept.read_at END",
    )
    .bind(context.organization.id)
    .bind(&table)
    .execute(&state.db)
    .await
    .map_err(ApiError::internal)?;
    write_down(&state, &context, "export", &table, json!({})).await;
    costs(&state, &context).await
}

#[utoipa::path(
    delete,
    path = "/api/v1/cloud/costs/google",
    tag = "cloud",
    summary = "Forget the billing export. Nothing changes at Google",
    responses(
        (status = 200, description = "Costs", body = CloudCosts),
        (status = 401, description = "Missing or invalid session", body = crate::error::ApiError),
        (status = 403, description = "Needs owner or admin, never an agent", body = crate::error::ApiError)
    )
)]
pub async fn disconnect_export(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<CloudCosts>, ApiError> {
    let context = person(&state, &headers).await?;
    sqlx::query(
        "UPDATE cloud_billing_exports
         SET export_table = NULL, reading = NULL, read_at = NULL, tried_at = NULL, problem = NULL
         WHERE organization_id = $1",
    )
    .bind(context.organization.id)
    .execute(&state.db)
    .await
    .map_err(ApiError::internal)?;
    write_down(&state, &context, "export_removed", "google", json!({})).await;
    costs(&state, &context).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(text: &str) -> DateTime<Utc> {
        text.parse().expect("a time")
    }

    #[test]
    fn only_a_table_of_the_export_enters_the_question() {
        assert!(is_export("shop-1.bills.gcp_billing_export_v1_01AB_23CD"));
        assert!(is_export(
            "shop-1.bills.gcp_billing_export_resource_v1_01AB"
        ));
        for other in [
            "",
            "bills.gcp_billing_export_v1_01AB",
            "shop-1.bills.customers",
            "shop-1.bills.gcp_billing_export_v1_x` UNION ALL SELECT 1 --",
            "shop-1.bi`lls.gcp_billing_export_v1_x",
            "shop-1.bills.gcp_billing_export_v1_x.y",
        ] {
            assert!(!is_export(other), "{other}");
        }
    }

    #[test]
    fn an_estimate_needs_some_days_and_grows_with_what_is_left() {
        assert_eq!(estimate(1000, "202606", at("2026-06-02T00:00:00Z")), None);
        let half = at("2026-06-16T00:00:00Z");
        assert_eq!(estimate(1000, "202606", half), Some(2000));
        // The last rows of a month can come after its end.
        let after = at("2026-07-01T05:00:00Z");
        assert_eq!(estimate(1000, "202606", after), Some(1000));
        assert_eq!(estimate(0, "202606", half), None);
    }

    #[test]
    fn an_answer_that_is_not_whole_is_never_a_zero() {
        let row = |cents: Value| json!({ "f": [{ "v": "EUR" }, { "v": "202606" }, { "v": cents }, { "v": "1781568000" }, { "v": "1781571600" }] });
        let whole = json!({ "jobComplete": true, "rows": [row(json!("1234"))] });
        let reading = read_answer(&whole).expect("a reading");
        assert_eq!(reading.spent[0].cents, 1234);
        assert_eq!(reading.spent[0].estimate_cents, Some(2468));
        let early = json!({ "jobComplete": true, "rows": [row(Value::Null)] });
        let early = read_answer(&early).expect("a month that has just begun");
        assert_eq!((early.month.as_str(), early.spent.len()), ("202606", 0));
        for broken in [
            json!({}),
            json!({ "jobComplete": false }),
            json!({ "jobComplete": true }),
            json!({ "jobComplete": true, "rows": [] }),
            json!({ "jobComplete": true, "rows": [{ "f": [] }] }),
        ] {
            assert!(read_answer(&broken).is_err(), "{broken}");
        }
    }
}
