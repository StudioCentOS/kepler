//! A credit that does not run out: a person writes what is left, Kepler counts what its machines cost and stops
//! everything when the part to keep is reached.
//!
//! Google writes what was spent hours later, so the bill cannot stop anything in time. The count here is our
//! own, from the prices of the list, and it holds even while this computer is off: a machine starts only when
//! all it can cost before Google stops it still fits, together with what the others can cost.

use std::collections::BTreeSet;

use axum::{
    extract::State,
    http::HeaderMap,
    routing::{get, MethodRouter},
    Json, Router,
};
use chrono::{DateTime, TimeDelta, Utc};
use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::{PgConnection, PgPool};
use utoipa::ToSchema;
use uuid::Uuid;

use super::machines::{is_name, Google, MachinePrice, MachineSpec};
use super::servers::{governor, person};
use super::{encode_segment, prices, GcpInstance};
use crate::{
    audit::{audit_best_effort, NewAudit},
    auth::AuthContext,
    error::ApiError,
    inbox::{add_notification, NewNotification},
    state::AppState,
};

/// A machine that was just asked for can be missing from the list for this long.
const PATIENCE: TimeDelta = TimeDelta::minutes(10);
/// Google counts the hours from when the machine is up, a little after we asked.
const SLACK: TimeDelta = TimeDelta::minutes(15);
/// A machine in one of these states does not run.
const STILL: &[&str] = &["TERMINATED", "STOPPED", "SUSPENDED"];

pub fn router() -> Router<AppState> {
    let limit: MethodRouter<AppState> = get(cloud_limit).put(set_limit).delete(remove_limit);
    Router::new().route("/api/v1/cloud/limit", limit)
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct CloudLimitPayload {
    /// What is left now, as Google shows it. The count starts again from here.
    pub credit_cents: i64,
    /// Everything stops when this much is left.
    pub keep_cents: i64,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct CloudLimit {
    pub credit_cents: i64,
    pub keep_cents: i64,
    pub currency: String,
    pub set_at: DateTime<Utc>,
    /// Our own count since then, not Google's bill. Traffic, taxes and public addresses are not in it.
    pub counted_cents: i64,
    /// The most that the machines now running can still cost before they stop by themselves.
    pub promised_cents: i64,
    /// What is left of the credit by our count.
    pub left_cents: i64,
    /// What a new machine can cost at most.
    pub free_cents: i64,
    /// When Google last said which machines run.
    pub checked_at: Option<DateTime<Utc>>,
    /// Since when everything is stopped. Null while there is credit.
    pub reached_at: Option<DateTime<Utc>>,
    pub problem: Option<String>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct CloudLimitAnswer {
    /// Null when no credit was written: then nothing is counted and nothing is stopped.
    pub limit: Option<CloudLimit>,
}

#[derive(Debug, Clone, sqlx::FromRow)]
struct Kept {
    credit_cents: i64,
    keep_cents: i64,
    currency: String,
    set_at: DateTime<Utc>,
    checked_at: Option<DateTime<Utc>>,
    reached_at: Option<DateTime<Utc>>,
    told_at: Option<DateTime<Utc>>,
    problem: Option<String>,
}

#[derive(Debug, Clone, sqlx::FromRow)]
struct Meter {
    id: Uuid,
    project: String,
    zone: String,
    name: String,
    hourly: f64,
    disk_hourly: f64,
    stop_after_hours: i32,
    running: bool,
    stops_at: DateTime<Utc>,
    spent: f64,
    counted_to: DateTime<Utc>,
    asked_at: DateTime<Utc>,
    gone_at: Option<DateTime<Utc>>,
}

fn hours(from: DateTime<Utc>, to: DateTime<Utc>) -> f64 {
    (to - from).num_milliseconds().max(0) as f64 / 3_600_000.0
}

impl Meter {
    /// What it has cost up to `now`. Between two looks a machine that ran is taken to have run until its end.
    fn spent_at(&self, now: DateTime<Utc>) -> f64 {
        if self.gone_at.is_some() {
            return self.spent;
        }
        let ran_to = if self.running {
            now.min(self.stops_at).max(self.counted_to)
        } else {
            self.counted_to
        };
        self.spent
            + hours(self.counted_to, ran_to) * self.hourly
            + hours(ran_to, now) * self.disk_hourly
    }

    fn promised_at(&self, now: DateTime<Utc>) -> f64 {
        if self.running && self.gone_at.is_none() {
            hours(now, self.stops_at) * self.hourly
        } else {
            0.0
        }
    }

    /// Google was asked and `seen` is what it lists under this name.
    fn look(&mut self, seen: Option<&GcpInstance>, now: DateTime<Utc>) {
        match seen {
            Some(one) => {
                let runs = !STILL.contains(&one.status.as_str());
                if runs {
                    // Still up after its hour: the time it ran is paid, whatever we expected.
                    self.stops_at = one
                        .stops_at
                        .as_deref()
                        .and_then(|at| DateTime::parse_from_rfc3339(at).ok())
                        .map_or(self.stops_at, |at| at.with_timezone(&Utc))
                        .max(now);
                }
                self.spent = self.spent_at(now);
                self.counted_to = now;
                // A start takes a while to show: until then the promise stays.
                self.running = runs || (self.running && now - self.asked_at < PATIENCE);
            }
            None if now - self.asked_at < PATIENCE => {}
            None => {
                self.spent = self.spent_at(now);
                self.counted_to = now;
                self.running = false;
                self.gone_at = Some(now);
            }
        }
    }
}

/// Up, so that a count is never kinder than what was spent.
fn cents(amount: f64) -> i64 {
    (amount * 100.0 - 1e-6).ceil() as i64
}

fn answer(kept: Kept, meters: &[Meter], now: DateTime<Utc>) -> CloudLimit {
    let counted = cents(meters.iter().map(|one| one.spent_at(now)).sum());
    let promised = cents(meters.iter().map(|one| one.promised_at(now)).sum());
    let left = kept.credit_cents - counted;
    CloudLimit {
        counted_cents: counted,
        promised_cents: promised,
        left_cents: left,
        free_cents: if kept.reached_at.is_some() {
            0
        } else {
            (left - kept.keep_cents - promised).max(0)
        },
        credit_cents: kept.credit_cents,
        keep_cents: kept.keep_cents,
        currency: kept.currency,
        set_at: kept.set_at,
        checked_at: kept.checked_at,
        reached_at: kept.reached_at,
        problem: kept.problem,
    }
}

const LIMIT: &str =
    "SELECT credit_cents, keep_cents, currency, set_at, checked_at, reached_at, told_at, problem
    FROM cloud_limits WHERE organization_id = $1";

async fn meters(db: &mut PgConnection, organization: Uuid) -> Result<Vec<Meter>, ApiError> {
    sqlx::query_as(
        "SELECT id, project, zone, name, hourly, disk_hourly, stop_after_hours, running, stops_at, spent,
             counted_to, asked_at, gone_at FROM cloud_meters WHERE organization_id = $1 ORDER BY name",
    )
    .bind(organization)
    .fetch_all(db)
    .await
    .map_err(ApiError::internal)
}

async fn limit_of(db: &PgPool, organization: Uuid) -> Result<Json<CloudLimitAnswer>, ApiError> {
    let mut db = db.acquire().await.map_err(ApiError::internal)?;
    let kept: Option<Kept> = sqlx::query_as(LIMIT)
        .bind(organization)
        .fetch_optional(&mut *db)
        .await
        .map_err(ApiError::internal)?;
    let limit = match kept {
        Some(kept) => Some(answer(
            kept,
            &meters(&mut db, organization).await?,
            Utc::now(),
        )),
        None => None,
    };
    Ok(Json(CloudLimitAnswer { limit }))
}

fn fits(limit: &CloudLimit, most: f64) -> Result<(), ApiError> {
    if limit.reached_at.is_some() {
        return Err(ApiError::conflict(
            "The credit is down to the part to keep: nothing starts until a person writes a new one.",
        ));
    }
    if cents(most) > limit.free_cents {
        return Err(ApiError::conflict(format!(
            "It can cost {:.2} {currency} before it stops, and only {:.2} {currency} are free. Fewer hours, or a smaller machine.",
            cents(most) as f64 / 100.0,
            limit.free_cents as f64 / 100.0,
            currency = limit.currency,
        )));
    }
    Ok(())
}

/// Puts a new machine on the count before Google is asked for it. Two requests together wait for each other.
pub(super) async fn reserve(
    state: &AppState,
    organization: Uuid,
    spec: &MachineSpec,
    price: &MachinePrice,
) -> Result<(), ApiError> {
    let mut held = state.db.begin().await.map_err(ApiError::internal)?;
    let kept: Option<Kept> = sqlx::query_as(&format!("{LIMIT} FOR UPDATE"))
        .bind(organization)
        .fetch_optional(&mut *held)
        .await
        .map_err(ApiError::internal)?;
    let Some(kept) = kept else { return Ok(()) };
    let Some(stop) = spec.stop_after_hours else {
        return Err(ApiError::validation(
            "With a limited credit every machine needs an hour to stop at.",
        ));
    };
    let now = Utc::now();
    let stops_at = now + TimeDelta::hours(i64::from(stop)) + SLACK;
    let limit = answer(kept, &meters(&mut held, organization).await?, now);
    fits(&limit, hours(now, stops_at) * price.hourly)?;
    let disk: f64 = price
        .lines
        .iter()
        .filter(|line| prices::is_disk(line))
        .map(|line| line.hourly)
        .sum();
    let made = sqlx::query(
        "INSERT INTO cloud_meters (organization_id, project, zone, name, hourly, disk_hourly, stop_after_hours,
             running, stops_at, counted_to, asked_at) VALUES ($1, $2, $3, $4, $5, $6, $7, true, $8, $9, $9)
         ON CONFLICT (organization_id, project, zone, name) WHERE gone_at IS NULL DO NOTHING",
    )
    .bind(organization)
    .bind(&spec.project)
    .bind(&spec.zone)
    .bind(&spec.name)
    .bind(price.hourly)
    .bind(disk)
    .bind(i32::try_from(stop).map_err(ApiError::internal)?)
    .bind(stops_at)
    .bind(now)
    .execute(&mut *held)
    .await
    .map_err(ApiError::internal)?;
    if made.rows_affected() == 0 {
        return Err(ApiError::conflict(
            "A machine with this name is on the count already. Take another name.",
        ));
    }
    held.commit().await.map_err(ApiError::internal)
}

/// The same for a machine that is started again: its hours begin from zero.
pub(super) async fn reserve_start(
    state: &AppState,
    organization: Uuid,
    project: &str,
    zone: &str,
    name: &str,
) -> Result<(), ApiError> {
    let mut held = state.db.begin().await.map_err(ApiError::internal)?;
    let kept: Option<Kept> = sqlx::query_as(&format!("{LIMIT} FOR UPDATE"))
        .bind(organization)
        .fetch_optional(&mut *held)
        .await
        .map_err(ApiError::internal)?;
    let Some(kept) = kept else { return Ok(()) };
    let now = Utc::now();
    let mut all = meters(&mut held, organization).await?;
    let Some(at) = all.iter().position(|one| {
        one.gone_at.is_none() && one.project == project && one.zone == zone && one.name == name
    }) else {
        return Err(ApiError::conflict(
            "Kepler does not know what this machine costs, so with a limited credit it does not start it.",
        ));
    };
    let one = &mut all[at];
    one.spent = one.spent_at(now);
    one.counted_to = now;
    // Its old promise is replaced, not added to.
    one.running = false;
    let stops_at = now + TimeDelta::hours(i64::from(one.stop_after_hours)) + SLACK;
    let (id, spent, most) = (one.id, one.spent, hours(now, stops_at) * one.hourly);
    fits(&answer(kept, &all, now), most)?;
    sqlx::query(
        "UPDATE cloud_meters SET running = true, stops_at = $2, spent = $3, counted_to = $4, asked_at = $4
         WHERE id = $1",
    )
    .bind(id)
    .bind(stops_at)
    .bind(spent)
    .bind(now)
    .execute(&mut *held)
    .await
    .map_err(ApiError::internal)?;
    held.commit().await.map_err(ApiError::internal)
}

/// One look at every organization with a credit. Runs from the loop of the server, plugin on or off: a machine
/// goes on costing when a page is hidden.
pub async fn round(state: &AppState) -> anyhow::Result<()> {
    let due: Vec<Uuid> = sqlx::query_scalar(
        "SELECT organization_id FROM cloud_limits
         WHERE tried_at IS NULL OR tried_at < now() - interval '50 seconds'",
    )
    .fetch_all(&state.db)
    .await?;
    for organization in due {
        if let Err(error) = watch(state, organization).await {
            tracing::warn!(error = %error.message, "a cloud credit was not looked at");
        }
    }
    Ok(())
}

pub async fn watch(state: &AppState, organization: Uuid) -> Result<(), ApiError> {
    let mut held = state.db.begin().await.map_err(ApiError::internal)?;
    // Kepler can run twice on one database: whoever holds the row does the work.
    let kept: Option<Kept> = sqlx::query_as(&format!("{LIMIT} FOR UPDATE SKIP LOCKED"))
        .bind(organization)
        .fetch_optional(&mut *held)
        .await
        .map_err(ApiError::internal)?;
    let Some(kept) = kept else { return Ok(()) };
    let mut all = meters(&mut held, organization).await?;
    // What a person has to look at, apart from Google not answering for a moment.
    let mut serious = BTreeSet::new();
    let mut problems = BTreeSet::new();
    let mut listed = Vec::new();
    let google = match Google::connect(state, organization).await {
        Ok(google) => Some(google),
        Err(error) => {
            problems.insert(error.message);
            None
        }
    };
    if let Some(google) = &google {
        let mut projects: BTreeSet<String> = all
            .iter()
            .filter(|one| one.gone_at.is_none())
            .map(|one| one.project.clone())
            .collect();
        projects.extend(google.project.clone());
        for project in projects {
            match google.instances(&project).await {
                Ok(found) => {
                    // Asked before the clock is read: what is counted is never short.
                    let now = Utc::now();
                    for one in all
                        .iter_mut()
                        .filter(|one| one.gone_at.is_none() && one.project == project)
                    {
                        let seen = found
                            .iter()
                            .find(|seen| seen.name == one.name && seen.zone == one.zone);
                        one.look(seen, now);
                    }
                    listed.extend(found);
                }
                Err(error) => {
                    problems.insert(error);
                }
            }
        }
    }
    let running: Vec<&GcpInstance> = listed
        .iter()
        .filter(|one| !STILL.contains(&one.status.as_str()))
        .collect();
    let unknown: Vec<&str> = running
        .iter()
        .filter(|seen| {
            !all.iter().any(|one| {
                one.gone_at.is_none()
                    && one.name == seen.name
                    && one.zone == seen.zone
                    && one.project == seen.project
            })
        })
        .map(|seen| seen.name.as_str())
        .collect();
    if !unknown.is_empty() {
        serious.insert(format!(
            "Not on the count, because Kepler did not make them: {}.",
            unknown.join(", ")
        ));
    }
    let limit = answer(kept.clone(), &all, Utc::now());
    let reached = kept.reached_at.is_some() || limit.left_cents <= limit.keep_cents;
    if reached {
        // Every minute until none runs: a stop that did not arrive is asked again.
        if let Some(google) = &google {
            for one in running
                .iter()
                .filter(|one| one.status != "STOPPING" && is_name(&one.name) && is_name(&one.zone))
            {
                let address = format!(
                    "{}/instances/{}/stop",
                    google.zone_address(&one.project, &one.zone),
                    encode_segment(&one.name)
                );
                if let Err(error) = google.call(Method::POST, &address, None).await {
                    serious.insert(format!("{} did not stop: {}", one.name, error.message));
                }
            }
            state.cloud.forget_instances(organization);
        }
    }
    for one in &all {
        sqlx::query(
            "UPDATE cloud_meters SET running = $2, stops_at = $3, spent = $4, counted_to = $5, gone_at = $6
             WHERE id = $1",
        )
        .bind(one.id)
        .bind(one.running)
        .bind(one.stops_at)
        .bind(one.spent)
        .bind(one.counted_to)
        .bind(one.gone_at)
        .execute(&mut *held)
        .await
        .map_err(ApiError::internal)?;
    }
    let asked = problems.is_empty();
    let loud = !serious.is_empty();
    let all_of_them: Vec<String> = serious.into_iter().chain(problems).collect();
    let problem = (!all_of_them.is_empty()).then(|| all_of_them.join(" "));
    sqlx::query(
        "UPDATE cloud_limits SET tried_at = now(), problem = $2,
             checked_at = CASE WHEN $3 THEN now() ELSE checked_at END,
             reached_at = CASE WHEN $4 THEN COALESCE(reached_at, now()) END
         WHERE organization_id = $1",
    )
    .bind(organization)
    .bind(&problem)
    .bind(asked)
    .bind(reached)
    .execute(&mut *held)
    .await
    .map_err(ApiError::internal)?;
    held.commit().await.map_err(ApiError::internal)?;
    let left = format!("{:.2} {}", limit.left_cents as f64 / 100.0, limit.currency);
    if reached && kept.told_at.is_none() {
        let names: Vec<&str> = running.iter().map(|one| one.name.as_str()).collect();
        let stopped = if names.is_empty() {
            "No machine was running.".to_string()
        } else {
            format!("Kepler asked Google to stop: {}.", names.join(", "))
        };
        let told = tell(
            state,
            organization,
            "critical",
            format!("Cloud credit: {left} left, everything is being stopped"),
            format!("{stopped} The disks of stopped machines still cost: delete the machines that are not needed."),
        )
        .await;
        if told {
            sqlx::query("UPDATE cloud_limits SET told_at = now() WHERE organization_id = $1")
                .bind(organization)
                .execute(&state.db)
                .await
                .map_err(ApiError::internal)?;
        }
    } else if loud && problem != kept.problem {
        tell(
            state,
            organization,
            "warning",
            format!("Cloud credit: the count needs a look, {left} left"),
            problem.unwrap_or_default(),
        )
        .await;
    }
    Ok(())
}

async fn tell(
    state: &AppState,
    organization: Uuid,
    severity: &'static str,
    title: String,
    body: String,
) -> bool {
    let told = add_notification(
        state,
        organization,
        NewNotification {
            source: "system",
            severity,
            kind: "needs_you",
            title,
            body,
            project_id: None,
            task_id: None,
            session_id: None,
            approval_id: None,
            workspace_id: None,
            entity_type: Some("cloud_limit".to_string()),
            entity_id: None,
            assigned_user_id: None,
            mentioned_user_ids: Vec::new(),
        },
    )
    .await;
    if let Err(error) = &told {
        tracing::warn!(%error, "a cloud credit warning was not written");
    }
    told.is_ok()
}

async fn write_down(
    state: &AppState,
    context: &AuthContext,
    action: &str,
    what: serde_json::Value,
) {
    audit_best_effort(
        &state.db,
        context.organization.id,
        NewAudit {
            actor_user_id: Some(context.user.id),
            actor_email: context.user.email.clone(),
            actor_role: context.role.as_str().to_string(),
            action: format!("cloud:limit:{action}"),
            resource_type: "cloud_limit".to_string(),
            resource_id: None,
            outcome: "success",
            details: what.to_string(),
        },
    )
    .await;
}

#[utoipa::path(
    get,
    path = "/api/v1/cloud/limit",
    tag = "cloud",
    summary = "What is left of the cloud credit, by our own count",
    responses(
        (status = 200, description = "The limit, or null", body = CloudLimitAnswer),
        (status = 401, description = "Missing or invalid session", body = crate::error::ApiError),
        (status = 403, description = "Needs owner or admin", body = crate::error::ApiError)
    )
)]
pub async fn cloud_limit(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<CloudLimitAnswer>, ApiError> {
    let context = governor(&state, &headers).await?;
    limit_of(&state.db, context.organization.id).await
}

#[utoipa::path(
    put,
    path = "/api/v1/cloud/limit",
    tag = "cloud",
    summary = "Write what is left of the credit and what to keep; the count starts again",
    request_body = CloudLimitPayload,
    responses(
        (status = 200, description = "The limit", body = CloudLimitAnswer),
        (status = 401, description = "Missing or invalid session", body = crate::error::ApiError),
        (status = 403, description = "Needs owner or admin, never an agent", body = crate::error::ApiError),
        (status = 422, description = "Not a credit", body = crate::error::ApiError)
    )
)]
pub async fn set_limit(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<CloudLimitPayload>,
) -> Result<Json<CloudLimitAnswer>, ApiError> {
    let context = person(&state, &headers).await?;
    let CloudLimitPayload {
        credit_cents,
        keep_cents,
    } = payload;
    if !(1..=10_000_000).contains(&credit_cents) || !(0..credit_cents).contains(&keep_cents) {
        return Err(ApiError::validation(
            "The credit goes up to 100,000, and what to keep is less than it.",
        ));
    }
    let organization = context.organization.id;
    let mut held = state.db.begin().await.map_err(ApiError::internal)?;
    sqlx::query(
        "INSERT INTO cloud_limits (organization_id, credit_cents, keep_cents, currency) VALUES ($1, $2, $3, $4)
         ON CONFLICT (organization_id) DO UPDATE SET credit_cents = EXCLUDED.credit_cents,
             keep_cents = EXCLUDED.keep_cents, currency = EXCLUDED.currency, set_at = now(), tried_at = NULL,
             reached_at = NULL, told_at = NULL, problem = NULL",
    )
    .bind(organization)
    .bind(credit_cents)
    .bind(keep_cents)
    .bind(prices::CURRENCY)
    .execute(&mut *held)
    .await
    .map_err(ApiError::internal)?;
    // What was spent before is already off the figure the person wrote.
    sqlx::query("DELETE FROM cloud_meters WHERE organization_id = $1 AND gone_at IS NOT NULL")
        .bind(organization)
        .execute(&mut *held)
        .await
        .map_err(ApiError::internal)?;
    sqlx::query("UPDATE cloud_meters SET spent = 0, counted_to = now() WHERE organization_id = $1")
        .bind(organization)
        .execute(&mut *held)
        .await
        .map_err(ApiError::internal)?;
    held.commit().await.map_err(ApiError::internal)?;
    let what = json!({ "credit_cents": credit_cents, "keep_cents": keep_cents });
    write_down(&state, &context, "set", what).await;
    limit_of(&state.db, organization).await
}

#[utoipa::path(
    delete,
    path = "/api/v1/cloud/limit",
    tag = "cloud",
    summary = "Stop counting the credit: nothing is stopped any more",
    responses(
        (status = 200, description = "No limit", body = CloudLimitAnswer),
        (status = 401, description = "Missing or invalid session", body = crate::error::ApiError),
        (status = 403, description = "Needs owner or admin, never an agent", body = crate::error::ApiError)
    )
)]
pub async fn remove_limit(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<CloudLimitAnswer>, ApiError> {
    let context = person(&state, &headers).await?;
    let mut held = state.db.begin().await.map_err(ApiError::internal)?;
    for table in ["cloud_limits", "cloud_meters"] {
        sqlx::query(&format!("DELETE FROM {table} WHERE organization_id = $1"))
            .bind(context.organization.id)
            .execute(&mut *held)
            .await
            .map_err(ApiError::internal)?;
    }
    held.commit().await.map_err(ApiError::internal)?;
    write_down(&state, &context, "removed", json!({})).await;
    limit_of(&state.db, context.organization.id).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(minutes: i64) -> DateTime<Utc> {
        DateTime::from_timestamp(1_800_000_000 + minutes * 60, 0).unwrap()
    }

    fn meter() -> Meter {
        Meter {
            id: Uuid::nil(),
            project: "p".into(),
            zone: "z-a".into(),
            name: "one".into(),
            hourly: 1.0,
            disk_hourly: 0.1,
            stop_after_hours: 4,
            running: true,
            stops_at: at(240),
            spent: 0.0,
            counted_to: at(0),
            asked_at: at(0),
            gone_at: None,
        }
    }

    fn seen(status: &str) -> GcpInstance {
        GcpInstance {
            project: "p".into(),
            name: "one".into(),
            zone: "z-a".into(),
            status: status.into(),
            machine_type: "e2-medium".into(),
            gpu: None,
            internal_ip: None,
            external_ip: None,
            creation_timestamp: None,
            stops_at: None,
        }
    }

    #[test]
    fn nobody_looking_counts_the_whole_run_and_then_the_disk() {
        assert!((meter().spent_at(at(60)) - 1.0).abs() < 1e-9);
        assert!((meter().spent_at(at(300)) - 4.1).abs() < 1e-9);
        assert!((meter().promised_at(at(60)) - 3.0).abs() < 1e-9);
        assert_eq!(meter().promised_at(at(300)), 0.0);
    }

    #[test]
    fn a_machine_up_after_its_hour_is_paid_in_full() {
        let mut one = meter();
        one.look(Some(&seen("RUNNING")), at(300));
        assert!((one.spent - 5.0).abs() < 1e-9);
    }

    #[test]
    fn a_stopped_machine_promises_nothing_and_pays_its_disk() {
        let mut one = meter();
        one.look(Some(&seen("TERMINATED")), at(60));
        assert!(!one.running && one.promised_at(at(60)) == 0.0);
        assert!((one.spent_at(at(120)) - 1.1).abs() < 1e-9);
    }

    #[test]
    fn a_machine_not_listed_yet_keeps_its_promise_and_then_is_gone() {
        let mut one = meter();
        one.look(None, at(5));
        assert!(one.gone_at.is_none() && one.running);
        one.look(Some(&seen("TERMINATED")), at(5));
        assert!(one.running, "a start that does not show yet");
        one.look(None, at(30));
        assert_eq!(one.gone_at, Some(at(30)));
        assert_eq!(one.spent_at(at(3000)), one.spent);
    }

    #[test]
    fn what_can_still_be_spent_is_never_free() {
        let kept = Kept {
            credit_cents: 2000,
            keep_cents: 1000,
            currency: "EUR".into(),
            set_at: at(0),
            checked_at: None,
            reached_at: None,
            told_at: None,
            problem: None,
        };
        let limit = answer(kept.clone(), &[meter()], at(60));
        assert_eq!(
            (
                limit.counted_cents,
                limit.promised_cents,
                limit.left_cents,
                limit.free_cents
            ),
            (100, 300, 1900, 600)
        );
        assert!(fits(&limit, 6.0).is_ok());
        assert!(fits(&limit, 6.01).is_err());
        let over = answer(
            Kept {
                reached_at: Some(at(1)),
                ..kept
            },
            &[],
            at(60),
        );
        assert_eq!(over.free_cents, 0);
        assert!(fits(&over, 0.0).is_err());
    }
}
