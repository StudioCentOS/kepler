//! The Roadmap: the owner's requests as checkboxes. A row is a card of the board with what a request needs beside
//! it (`card_requests`): its first words, who follows it, what closed it. There is no second list.
//!
//! The rules are here and not on the page: an agent closes a row only with what it saw, where and on which machine;
//! a row has one follower and an agent three rows at most; the owner's tick is the owner's.

use std::collections::{HashMap, HashSet};

use axum::{
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    routing::{get, post},
    Json, Router,
};
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use sqlx::PgConnection;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{
    api::{auth, guards},
    auth::{AuthContext, Role},
    brain::defense::redact_secrets,
    error::ApiError,
    project_cards::{actor_name, next_card_key, READ_ONLY_SOURCES},
    state::AppState,
};

const AGENT_HEADER: &str = "x-kepler-agent";
/// Where the agents Kepler starts itself are.
const HERE: &str = "kepler";
const MOST_ROWS: i64 = 3;
/// The page reads again within two minutes, so a row says that its agent stopped within ten.
const SILENT_AFTER: Duration = Duration::minutes(8);
const OLD_AFTER: Duration = Duration::days(7);
const MOST_IMPORTED: usize = 5000;
const MOST_THEMES: i64 = 200;
const PERSONAL_TITLE: &str = "Personal request";

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/roadmap", get(read_roadmap).post(add_request))
        .route("/api/v1/roadmap/import", post(import_requests))
        .route("/api/v1/roadmap/alive", post(agents_alive))
        .route("/api/v1/roadmap/{card_id}/take", post(take_request))
        .route("/api/v1/roadmap/{card_id}/leave", post(leave_request))
        .route("/api/v1/roadmap/{card_id}/step", post(step_request))
        .route("/api/v1/roadmap/{card_id}/close", post(close_request))
        .route("/api/v1/roadmap/{card_id}/tick", post(tick_request))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct Proof {
    /// What was seen working.
    pub saw: String,
    /// The page, the command or the place where it was seen.
    #[serde(rename = "where", default)]
    pub place: String,
    /// The machine it was seen on.
    #[serde(default)]
    pub machine: String,
}

#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RoadmapRow {
    pub id: Uuid,
    pub key: String,
    pub project_id: Uuid,
    pub project: String,
    pub title: String,
    /// The words it was asked with. Only the person who asked reads them: empty for others and for every agent.
    pub words: String,
    /// Empty when it has none.
    pub theme: String,
    /// open, in_progress, merged, online, proved, double or dropped.
    pub state: String,
    pub closed: bool,
    pub personal: bool,
    /// `machine/agent`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub follower: Option<String>,
    /// The follower was not heard for minutes.
    pub follower_stopped: bool,
    pub waiting_for_owner: bool,
    /// What it waits for, or why it stopped.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub proof: Option<Proof>,
    /// What the card carries as checked.
    pub evidence: Vec<String>,
    /// Closed by the owner's own tick.
    pub ticked: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub closed_by: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub closed_at: Option<DateTime<Utc>>,
    /// The key of the row that holds the work.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub double_of: Option<String>,
    /// The caller may tick it and take the tick back.
    pub mine: bool,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Default, Serialize, ToSchema)]
pub struct Counted {
    pub total: usize,
    pub closed: usize,
}

/// The round of whoever leads the work: the same rows, picked.
#[derive(Debug, Default, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Round {
    pub nobody_follows: Vec<Uuid>,
    pub older_than_seven_days: Vec<Uuid>,
    pub closed_today: Vec<Uuid>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct Roadmap {
    pub rows: Vec<RoadmapRow>,
    /// The personal rows the caller may not read: only how many.
    pub personal: Counted,
    pub round: Round,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoadmapQuery {
    project_id: Option<Uuid>,
    /// When the caller's day began. Without it the day is the one of UTC.
    today: Option<DateTime<Utc>>,
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct NewRequest {
    pub project_id: Uuid,
    pub title: String,
    #[serde(default)]
    pub words: String,
    #[serde(default)]
    pub theme: String,
    /// Only the owner reads it. Others see that there is one more.
    #[serde(default)]
    pub personal: bool,
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ImportedRequest {
    /// The name of the row in the register: the same one is never imported twice.
    pub reference: String,
    pub project_id: Uuid,
    pub title: String,
    #[serde(default)]
    pub words: String,
    #[serde(default)]
    pub theme: String,
    #[serde(default)]
    pub personal: bool,
    /// open, in_progress, stopped, waiting (for the owner), merged, online, proved, ticked, double or dropped.
    pub state: String,
    #[serde(default)]
    pub reason: String,
    /// `machine/agent`.
    pub follower: Option<String>,
    pub proof: Option<Proof>,
    /// The `reference` of the row that holds the work, for a double.
    pub double_of: Option<String>,
    pub created_at: Option<DateTime<Utc>>,
    pub closed_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ImportPayload {
    pub rows: Vec<ImportedRequest>,
    /// Says what would happen and writes nothing.
    #[serde(default)]
    pub dry_run: bool,
}

#[derive(Debug, Default, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ImportReport {
    pub created: usize,
    /// Already here. What Kepler holds is never written over.
    pub unchanged: usize,
    /// Called closed in the register with nothing behind it: they came in open.
    pub open_for_lack_of_proof: Vec<String>,
}

#[derive(Debug, Default, Deserialize, ToSchema)]
pub struct TakePayload {
    /// For the owner, who gives the row to an agent: `machine/agent`. An agent takes rows for itself.
    pub follower: Option<String>,
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct StepPayload {
    /// in_progress, merged, online or waiting (for the owner).
    pub state: String,
    /// What the owner has to decide, for `waiting`.
    #[serde(default)]
    pub reason: String,
}

#[derive(Debug, Default, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ClosePayload {
    pub proof: Option<Proof>,
    /// The row that holds the work, when this one is a double.
    pub double_of: Option<Uuid>,
    /// Why it will not be done. Only the owner says it.
    pub dropped: Option<String>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct TickPayload {
    pub ticked: bool,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct AlivePayload {
    /// The agents at work on the machine of the token, by name.
    #[serde(default)]
    pub agents: Vec<String>,
}

/// Who calls. `agent` is `machine/agent`: the machine comes from the token, the name from the agent.
struct Caller {
    context: AuthContext,
    machine: String,
    agent: Option<String>,
}

impl Caller {
    fn person(&self) -> bool {
        !self.context.agent
    }

    /// The person a request belongs to. A request that is not personal is also every workspace owner's.
    fn owns(&self, owner: Option<Uuid>, personal: bool) -> bool {
        self.person()
            && (owner == Some(self.context.user.id)
                || (!personal && self.context.role == Role::Owner))
    }

    fn may_write(&self) -> Result<(), ApiError> {
        if !self.context.role.can_create_project() {
            return Err(ApiError::forbidden(
                "Insufficient role permissions (tasks:write required)",
            ));
        }
        if !self.person() && self.agent.is_none() {
            return Err(ApiError::validation(format!(
                "Say which agent you are in the header {AGENT_HEADER}."
            )));
        }
        Ok(())
    }

    async fn name(&self, state: &AppState) -> String {
        match &self.agent {
            Some(agent) => agent.clone(),
            None => actor_name(state, self.context.user.id, &self.context.user.email).await,
        }
    }
}

pub(crate) fn plain_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 40
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '_' | '.'))
}

/// A machine name an agent token may carry: never the one of Kepler's own agents.
pub(crate) fn machine_name(name: &str) -> bool {
    plain_name(name) && name != HERE
}

fn full_name(name: &str) -> bool {
    name.split_once('/')
        .is_some_and(|(machine, agent)| plain_name(machine) && plain_name(agent))
}

async fn caller(state: &AppState, headers: &HeaderMap) -> Result<Caller, ApiError> {
    let token = auth::bearer_token(headers)
        .ok_or_else(|| ApiError::unauthorized("Authentication required"))?;
    let (context, machine) = match state
        .auth
        .authenticate_agent_token(&token)
        .await
        .map_err(ApiError::internal)?
    {
        Some(found) => found,
        None => (auth::require_auth(state, headers).await?, HERE.to_string()),
    };
    let name = headers
        .get(AGENT_HEADER)
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        .filter(|name| !name.is_empty());
    let agent = match name {
        Some(name) if context.agent => {
            if !plain_name(name) {
                return Err(ApiError::validation(format!(
                    "{AGENT_HEADER} is a short name in small letters, digits, dots and dashes."
                )));
            }
            Some(format!("{machine}/{name}"))
        }
        _ => None,
    };
    if let Some(agent) = &agent {
        heard(
            &state.db,
            context.organization.id,
            std::slice::from_ref(agent),
        )
        .await?;
    }
    Ok(Caller {
        context,
        machine,
        agent,
    })
}

async fn heard(db: &sqlx::PgPool, organization: Uuid, agents: &[String]) -> Result<(), ApiError> {
    sqlx::query(
        "INSERT INTO roadmap_agents (organization_id, name) SELECT DISTINCT $1::uuid, unnest($2::text[]) \
         ON CONFLICT (organization_id, name) DO UPDATE SET seen_at = now()",
    )
    .bind(organization)
    .bind(agents)
    .execute(db)
    .await
    .map_err(ApiError::internal)?;
    Ok(())
}

/// The state a row shows. The card's own state is the truth; the request adds how far the work got.
fn shown_state(
    status: &str,
    is_request: bool,
    outcome: Option<&str>,
    online: bool,
    followed: bool,
) -> &'static str {
    match (status, outcome) {
        ("done", Some("double")) => "double",
        ("done", Some("dropped")) => "dropped",
        ("done", Some(_)) => "proved",
        ("done", None) if !is_request => "proved",
        // Nothing that closes a request leaves it without an outcome: shown as the step it proves.
        ("done", None) => "merged",
        ("in_review", _) if online => "online",
        ("in_review", _) => "merged",
        ("in_progress", _) => "in_progress",
        ("blocked", _) if followed => "in_progress",
        _ => "open",
    }
}

fn silent(heard: Option<DateTime<Utc>>, now: DateTime<Utc>) -> bool {
    heard.is_none_or(|at| now - at > SILENT_AFTER)
}

/// A merged change, a green test and a message are steps. Words that say only that are not a proof.
/// It stops the lazy sentence, not a false one: the owner reads the proof.
fn only_a_step(saw: &str) -> bool {
    const STEP: &str = "a all and are branch build built check checks ci clippy commit committed completed dev \
        done finished fixed green in is it main merge merged message of ok on pass passed passes passing pr pushed \
        sent test tests the to was with";
    let left = saw
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
        .filter(|word| !STEP.split(' ').any(|step| step == word))
        .filter(|word| !word.chars().all(|c| c.is_ascii_digit()))
        .filter(|word| !(word.len() >= 7 && word.chars().all(|c| c.is_ascii_hexdigit())))
        .count();
    left < 3
}

fn text(value: &str, most: usize) -> String {
    redact_secrets(value.trim()).chars().take(most).collect()
}

fn checked_proof(proof: Option<&Proof>) -> Result<Proof, ApiError> {
    const ASK: &str = "Closing needs a proof: what you saw working (saw), where (where) and on which machine (machine).";
    let proof = proof.ok_or_else(|| ApiError::conflict(ASK))?;
    let proof = Proof {
        saw: text(&proof.saw, 1000),
        place: text(&proof.place, 300),
        machine: text(&proof.machine, 80),
    };
    if proof.saw.is_empty() || proof.place.is_empty() || proof.machine.is_empty() {
        return Err(ApiError::conflict(ASK));
    }
    if only_a_step(&proof.saw) {
        return Err(ApiError::conflict(
            "A merged change, a green test or a message is a step, not a proof. Say what you saw working.",
        ));
    }
    Ok(proof)
}

#[derive(sqlx::FromRow)]
struct Read {
    id: Uuid,
    key: String,
    project_id: Uuid,
    project: String,
    title: String,
    status: String,
    blocked_by: Option<String>,
    blocked_reason: Option<String>,
    evidence: Vec<String>,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
    goal: Option<String>,
    is_request: bool,
    owner_id: Option<Uuid>,
    words: Option<String>,
    personal: bool,
    personal_title: Option<String>,
    personal_theme: Option<String>,
    follower: Option<String>,
    heard_at: Option<DateTime<Utc>>,
    online: bool,
    outcome: Option<String>,
    closed_at: Option<DateTime<Utc>>,
    closed_by: Option<String>,
    proof_saw: Option<String>,
    proof_where: Option<String>,
    proof_machine: Option<String>,
    double_key: Option<String>,
}

const READ: &str = "SELECT c.id, c.key, c.project_id, p.name AS project, c.title, c.status, c.blocked_by, \
     c.blocked_reason, c.evidence, c.created_at, c.updated_at, g.title AS goal, \
     r.card_id IS NOT NULL AS is_request, r.owner_id, r.words, COALESCE(r.personal, false) AS personal, \
     r.personal_title, r.personal_theme, r.follower, GREATEST(a.seen_at, r.followed_at) AS heard_at, \
     COALESCE(r.online, false) AS online, r.outcome, r.closed_at, r.closed_by, r.proof_saw, r.proof_where, \
     r.proof_machine, d.key AS double_key \
     FROM project_task_cards c JOIN projects p ON p.id = c.project_id \
     LEFT JOIN card_requests r ON r.card_id = c.id \
     LEFT JOIN project_goals g ON g.id = c.goal_id \
     LEFT JOIN roadmap_agents a ON a.organization_id = c.organization_id AND a.name = r.follower \
     LEFT JOIN project_task_cards d ON d.id = r.double_of \
     WHERE c.organization_id = $1 AND ($2::uuid[] IS NULL OR c.project_id = ANY($2)) \
     AND ($3::uuid IS NULL OR c.project_id = $3) AND ($4::uuid IS NULL OR c.id = $4) \
     AND (r.card_id IS NOT NULL OR c.goal_id IS NOT NULL) ORDER BY c.created_at, c.seq";

impl Read {
    fn closed(&self) -> bool {
        self.status == "done" && (!self.is_request || self.outcome.is_some())
    }

    fn row(self, caller: &Caller, now: DateTime<Utc>) -> RoadmapRow {
        let mine = caller.owns(self.owner_id, self.personal);
        let asked_it = caller.person() && self.owner_id == Some(caller.context.user.id);
        let closed = self.closed();
        let state = shown_state(
            &self.status,
            self.is_request,
            self.outcome.as_deref(),
            self.online,
            self.follower.is_some(),
        );
        let proof = self
            .proof_saw
            .filter(|_| closed || self.outcome.is_none())
            .map(|saw| Proof {
                saw,
                place: self.proof_where.unwrap_or_default(),
                machine: self.proof_machine.unwrap_or_default(),
            });
        let (title, theme) = if self.personal {
            (
                self.personal_title.unwrap_or(self.title),
                self.personal_theme.unwrap_or_default(),
            )
        } else {
            (self.title, self.goal.unwrap_or_default())
        };
        RoadmapRow {
            id: self.id,
            key: self.key,
            project_id: self.project_id,
            project: self.project,
            title,
            words: self.words.filter(|_| asked_it).unwrap_or_default(),
            theme,
            state: state.to_string(),
            closed,
            personal: self.personal,
            follower_stopped: !closed && self.follower.is_some() && silent(self.heard_at, now),
            follower: self.follower,
            waiting_for_owner: self.status == "blocked"
                && self.blocked_by.as_deref() == Some("owner"),
            reason: self.blocked_reason.filter(|_| self.status == "blocked"),
            proof,
            evidence: self.evidence,
            ticked: closed && self.outcome.as_deref() == Some("ticked"),
            closed_by: self.closed_by.filter(|_| closed),
            closed_at: closed.then(|| self.closed_at.unwrap_or(self.updated_at)),
            double_of: self.double_key,
            mine,
            created_at: self.created_at,
        }
    }
}

async fn read(
    state: &AppState,
    caller: &Caller,
    project: Option<Uuid>,
    card: Option<Uuid>,
) -> Result<Vec<Read>, ApiError> {
    let visible = guards::visible_projects(state, &caller.context).await?;
    sqlx::query_as(READ)
        .bind(caller.context.organization.id)
        .bind(visible.ids())
        .bind(project)
        .bind(card)
        .fetch_all(&state.db)
        .await
        .map_err(ApiError::internal)
}

async fn answer(
    state: &AppState,
    caller: &Caller,
    card: Uuid,
    what: &str,
) -> Result<Json<RoadmapRow>, ApiError> {
    let found = read(state, caller, None, Some(card))
        .await?
        .pop()
        .ok_or_else(not_here)?;
    state
        .realtime
        .changed(caller.context.organization.id, Some(found.project_id), what);
    Ok(Json(found.row(caller, Utc::now())))
}

fn not_here() -> ApiError {
    ApiError::not_found("This row is not on the Roadmap")
}

#[utoipa::path(
    get,
    path = "/api/v1/roadmap",
    tag = "roadmap",
    params(
        ("projectId" = Option<Uuid>, Query, description = "Only the rows of one project"),
        ("today" = Option<String>, Query, description = "When the caller's day began, for the rows closed today")
    ),
    responses(
        (status = 200, description = "Every row the caller may read, oldest first, and the round", body = Roadmap),
        (status = 401, description = "Unauthorized", body = ApiError)
    )
)]
pub async fn read_roadmap(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<RoadmapQuery>,
) -> Result<Json<Roadmap>, ApiError> {
    let caller = caller(&state, &headers).await?;
    let now = Utc::now();
    let today = query
        .today
        .unwrap_or_else(|| now.date_naive().and_time(chrono::NaiveTime::MIN).and_utc());
    let mut map = Roadmap {
        rows: Vec::new(),
        personal: Counted::default(),
        round: Round::default(),
    };
    for found in read(&state, &caller, query.project_id, None).await? {
        if found.personal && !caller.owns(found.owner_id, true) {
            map.personal.total += 1;
            map.personal.closed += usize::from(found.closed());
            continue;
        }
        let row = found.row(&caller, now);
        if row.closed {
            if row.closed_at.is_some_and(|at| at >= today) {
                map.round.closed_today.push(row.id);
            }
        } else {
            if row.follower.is_none() || row.follower_stopped {
                map.round.nobody_follows.push(row.id);
            }
            if now - row.created_at > OLD_AFTER {
                map.round.older_than_seven_days.push(row.id);
            }
        }
        map.rows.push(row);
    }
    Ok(Json(map))
}

/// The theme of a project, which is a goal of its board. The caller holds no other goal lock.
async fn theme(
    tx: &mut PgConnection,
    organization: Uuid,
    project: Uuid,
    person: Uuid,
    title: &str,
) -> Result<Option<Uuid>, ApiError> {
    if title.is_empty() {
        return Ok(None);
    }
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
        .bind(format!("roadmap-themes:{organization}"))
        .execute(&mut *tx)
        .await
        .map_err(ApiError::internal)?;
    let found: Option<Uuid> = sqlx::query_scalar(
        "SELECT id FROM project_goals WHERE project_id = $1 AND lower(title) = lower($2) \
         ORDER BY created_at, id LIMIT 1",
    )
    .bind(project)
    .bind(title)
    .fetch_optional(&mut *tx)
    .await
    .map_err(ApiError::internal)?;
    if found.is_some() {
        return Ok(found);
    }
    let made: Option<Uuid> = sqlx::query_scalar(
        "INSERT INTO project_goals (organization_id, project_id, title, created_by) \
         SELECT $1, $2, $3, $4 WHERE (SELECT count(*) FROM project_goals WHERE project_id = $2) < $5 \
         RETURNING id",
    )
    .bind(organization)
    .bind(project)
    .bind(title)
    .bind(person)
    .bind(MOST_THEMES)
    .fetch_optional(&mut *tx)
    .await
    .map_err(ApiError::internal)?;
    made.map(Some).ok_or_else(|| {
        ApiError::validation("This project already has as many themes as it can hold")
    })
}

struct Writing<'a> {
    organization: Uuid,
    person: Uuid,
    project: Uuid,
    title: &'a str,
    words: &'a str,
    theme: &'a str,
    personal: bool,
    reference: Option<&'a str>,
    created_at: DateTime<Utc>,
}

/// Writes a card and its request, open. A personal one puts nothing of itself on the card.
async fn write_request(tx: &mut PgConnection, new: &Writing<'_>) -> Result<Uuid, ApiError> {
    let title = text(new.title, 200);
    if title.chars().count() < 2 {
        return Err(ApiError::validation(
            "The title must be at least 2 characters",
        ));
    }
    let named = text(new.theme, 200);
    let project_key: String = sqlx::query_scalar("SELECT key FROM projects WHERE id = $1")
        .bind(new.project)
        .fetch_one(&mut *tx)
        .await
        .map_err(ApiError::internal)?;
    let goal = if new.personal {
        None
    } else {
        theme(tx, new.organization, new.project, new.person, &named).await?
    };
    let key = next_card_key(tx, new.project, &project_key)
        .await
        .map_err(ApiError::internal)?;
    let card: Uuid = sqlx::query_scalar(
        "INSERT INTO project_task_cards \
             (organization_id, project_id, key, title, status, goal_id, created_by, created_at, updated_at, position) \
         VALUES ($1, $2, $3, $4, 'todo', $5, $6, $7, $7, COALESCE((SELECT MAX(position) FROM project_task_cards \
             WHERE project_id = $2 AND parent_id IS NULL), 0) + 1024) RETURNING id",
    )
    .bind(new.organization)
    .bind(new.project)
    .bind(&key)
    .bind(if new.personal { PERSONAL_TITLE } else { &title })
    .bind(goal)
    .bind(new.person)
    .bind(new.created_at)
    .fetch_one(&mut *tx)
    .await
    .map_err(ApiError::internal)?;
    sqlx::query(
        "INSERT INTO card_requests \
             (card_id, organization_id, owner_id, reference, words, personal, personal_title, personal_theme) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
    )
    .bind(card)
    .bind(new.organization)
    .bind(new.person)
    .bind(new.reference)
    .bind(text(new.words, 8000))
    .bind(new.personal)
    .bind(new.personal.then_some(title.as_str()))
    .bind(new.personal.then_some(named.as_str()))
    .execute(&mut *tx)
    .await
    .map_err(ApiError::internal)?;
    Ok(card)
}

async fn note(
    tx: &mut PgConnection,
    card: Uuid,
    actor: &str,
    summary: &str,
) -> Result<(), ApiError> {
    sqlx::query("INSERT INTO project_card_events (card_id, actor, summary) VALUES ($1, $2, $3)")
        .bind(card)
        .bind(actor)
        .bind(summary)
        .execute(tx)
        .await
        .map_err(ApiError::internal)?;
    Ok(())
}

#[utoipa::path(
    post,
    path = "/api/v1/roadmap",
    tag = "roadmap",
    request_body = NewRequest,
    responses(
        (status = 201, description = "The row, open", body = RoadmapRow),
        (status = 403, description = "An agent wrote a personal row", body = ApiError),
        (status = 404, description = "No such project for the caller", body = ApiError),
        (status = 422, description = "Validation error", body = ApiError)
    )
)]
pub async fn add_request(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(new): Json<NewRequest>,
) -> Result<(StatusCode, Json<RoadmapRow>), ApiError> {
    let caller = caller(&state, &headers).await?;
    caller.may_write()?;
    if new.personal && !caller.person() {
        return Err(ApiError::forbidden(
            "Only the owner in person writes a personal row",
        ));
    }
    let visible = guards::visible_projects(&state, &caller.context).await?;
    let organization = caller.context.organization.id;
    if !in_reach(&state, organization, &visible, &[new.project_id]).await? {
        return Err(ApiError::not_found("Project not found"));
    }
    let mut tx = state.db.begin().await.map_err(ApiError::internal)?;
    let card = write_request(
        &mut tx,
        &Writing {
            organization,
            person: caller.context.user.id,
            project: new.project_id,
            title: &new.title,
            words: &new.words,
            theme: &new.theme,
            personal: new.personal,
            reference: None,
            created_at: Utc::now(),
        },
    )
    .await?;
    note(
        &mut tx,
        card,
        &caller.name(&state).await,
        "Written on the Roadmap",
    )
    .await?;
    tx.commit().await.map_err(ApiError::internal)?;
    let row = answer(&state, &caller, card, "task_created").await?;
    Ok((StatusCode::CREATED, row))
}

/// Whether every one of these projects is of the organization and open to the caller.
async fn in_reach(
    state: &AppState,
    organization: Uuid,
    visible: &guards::VisibleProjects,
    projects: &[Uuid],
) -> Result<bool, ApiError> {
    let here: Vec<Uuid> =
        sqlx::query_scalar("SELECT id FROM projects WHERE organization_id = $1 AND id = ANY($2)")
            .bind(organization)
            .bind(projects)
            .fetch_all(&state.db)
            .await
            .map_err(ApiError::internal)?;
    Ok(projects
        .iter()
        .all(|id| here.contains(id) && visible.sees(Some(*id))))
}

/// What an imported row becomes: the card's status, who blocks it, whether it is online, and its outcome.
type Placed = (
    &'static str,
    Option<&'static str>,
    bool,
    Option<&'static str>,
);

fn placed(state: &str, proven: bool) -> Option<Placed> {
    Some(match state {
        "open" => ("todo", None, false, None),
        "in_progress" => ("in_progress", None, false, None),
        "stopped" => ("blocked", Some("worker"), false, None),
        "waiting" => ("blocked", Some("owner"), false, None),
        "merged" => ("in_review", None, false, None),
        "online" => ("in_review", None, true, None),
        "proved" if proven => ("done", None, true, Some("proved")),
        "dropped" if proven => ("done", None, false, Some("dropped")),
        "ticked" => ("done", None, true, Some("ticked")),
        "double" => ("done", None, false, Some("double")),
        "proved" | "dropped" => ("todo", None, false, None),
        _ => return None,
    })
}

/// What is wrong with a register, before anything is written.
fn refused_rows(rows: &[ImportedRequest], known: &HashSet<String>) -> Option<String> {
    if rows.len() > MOST_IMPORTED {
        return Some(format!("At most {MOST_IMPORTED} rows at a time"));
    }
    let mut names = HashSet::new();
    for row in rows {
        let name = row.reference.trim();
        if name.is_empty() || name.len() > 200 {
            return Some("Every row needs its reference, at most 200 characters".into());
        }
        if !names.insert(name) {
            return Some(format!("The reference {name} is there twice"));
        }
    }
    for row in rows {
        let name = row.reference.trim();
        if placed(&row.state, true).is_none() {
            return Some(format!("{name}: the state is not one of the Roadmap"));
        }
        if text(&row.title, 200).chars().count() < 2 {
            return Some(format!("{name}: the title must be at least 2 characters"));
        }
        if row.follower.as_deref().is_some_and(|name| !full_name(name)) {
            return Some(format!("{name}: a follower is written machine/agent"));
        }
        let held_by = row.double_of.as_deref().map(str::trim);
        if (row.state == "double") != held_by.is_some() {
            return Some(format!(
                "{name}: a double, and only a double, names the row that holds the work"
            ));
        }
        if held_by
            .is_some_and(|other| other == name || !(names.contains(other) || known.contains(other)))
        {
            return Some(format!("{name}: the row that holds the work is not there"));
        }
    }
    None
}

#[utoipa::path(
    post,
    path = "/api/v1/roadmap/import",
    tag = "roadmap",
    request_body = ImportPayload,
    responses(
        (status = 200, description = "What came in. A row that is already here is left as it is", body = ImportReport),
        (status = 403, description = "Only the owner of the workspace, in person", body = ApiError),
        (status = 404, description = "A project is not there", body = ApiError),
        (status = 422, description = "A row is wrong; nothing was written", body = ApiError)
    )
)]
pub async fn import_requests(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<ImportPayload>,
) -> Result<Json<ImportReport>, ApiError> {
    let caller = caller(&state, &headers).await?;
    if !caller.person() || caller.context.role != Role::Owner {
        return Err(ApiError::forbidden(
            "Only the owner of the workspace imports a register",
        ));
    }
    let organization = caller.context.organization.id;
    let visible = guards::visible_projects(&state, &caller.context).await?;
    let projects: Vec<Uuid> = payload
        .rows
        .iter()
        .map(|row| row.project_id)
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    if !in_reach(&state, organization, &visible, &projects).await? {
        return Err(ApiError::not_found("One of the projects is not there"));
    }
    let actor = caller.name(&state).await;
    let mut tx = state.db.begin().await.map_err(ApiError::internal)?;
    // Two imports at once: the second waits and finds the rows of the first.
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
        .bind(format!("roadmap-import:{organization}"))
        .execute(&mut *tx)
        .await
        .map_err(ApiError::internal)?;
    let mut cards: HashMap<String, Uuid> = sqlx::query_as::<_, (String, Uuid)>(
        "SELECT reference, card_id FROM card_requests WHERE organization_id = $1 AND reference IS NOT NULL",
    )
    .bind(organization)
    .fetch_all(&mut *tx)
    .await
    .map_err(ApiError::internal)?
    .into_iter()
    .collect();
    let known: HashSet<String> = cards.keys().cloned().collect();
    if let Some(why) = refused_rows(&payload.rows, &known) {
        return Err(ApiError::validation(why));
    }
    let mut report = ImportReport::default();
    let mut new = Vec::new();
    for row in &payload.rows {
        let name = row.reference.trim();
        if known.contains(name) {
            report.unchanged += 1;
            continue;
        }
        let proof = row.proof.as_ref().map(|proof| Proof {
            saw: text(&proof.saw, 1000),
            place: text(&proof.place, 300),
            machine: text(&proof.machine, 80),
        });
        let proof = proof.filter(|proof| !proof.saw.is_empty());
        let Some((status, blocked_by, online, outcome)) = placed(&row.state, proof.is_some())
        else {
            continue;
        };
        if outcome.is_none() && matches!(row.state.as_str(), "proved" | "dropped") {
            report.open_for_lack_of_proof.push(name.to_string());
        }
        let created_at = row.created_at.unwrap_or_else(Utc::now);
        // The reason of a personal row cannot go on the card: it stays with its words.
        let words = if row.personal && !row.reason.trim().is_empty() {
            format!("{}\n\n{}", row.words.trim(), row.reason.trim())
        } else {
            row.words.clone()
        };
        let card = write_request(
            &mut tx,
            &Writing {
                organization,
                person: caller.context.user.id,
                project: row.project_id,
                title: &row.title,
                words: &words,
                theme: &row.theme,
                personal: row.personal,
                reference: Some(name),
                created_at,
            },
        )
        .await?;
        let closed_at = outcome.map(|_| row.closed_at.unwrap_or(created_at));
        let reason = Some(text(&row.reason, 400))
            .filter(|reason| !row.personal && blocked_by.is_some() && !reason.is_empty());
        let evidence: Vec<String> = match (&proof, outcome) {
            (Some(proof), Some("proved")) if !row.personal => vec![evidence_line(proof)],
            _ => Vec::new(),
        };
        sqlx::query(
            "UPDATE project_task_cards SET status = $2, blocked_by = $3, blocked_reason = $4, evidence = $5, \
             updated_at = COALESCE($6, updated_at) WHERE id = $1",
        )
        .bind(card)
        .bind(status)
        .bind(blocked_by)
        .bind(reason)
        .bind(&evidence)
        .bind(closed_at)
        .execute(&mut *tx)
        .await
        .map_err(ApiError::internal)?;
        sqlx::query(
            "UPDATE card_requests SET follower = $2, online = $3, outcome = $4, closed_at = $5, \
             closed_by = CASE WHEN $4::text IS NULL THEN NULL ELSE COALESCE($2, $9) END, \
             proof_saw = $6, proof_where = $7, proof_machine = $8 WHERE card_id = $1",
        )
        .bind(card)
        .bind(row.follower.as_deref().filter(|_| !row.personal))
        .bind(online)
        .bind(outcome)
        .bind(closed_at)
        .bind(proof.as_ref().map(|proof| proof.saw.as_str()))
        .bind(proof.as_ref().map(|proof| proof.place.as_str()))
        .bind(proof.as_ref().map(|proof| proof.machine.as_str()))
        .bind(&actor)
        .execute(&mut *tx)
        .await
        .map_err(ApiError::internal)?;
        note(&mut tx, card, &actor, "Imported from the register").await?;
        cards.insert(name.to_string(), card);
        new.push((card, row.double_of.as_deref()));
        report.created += 1;
    }
    for (card, held_by) in new {
        let Some(other) = held_by.and_then(|name| cards.get(name.trim())) else {
            continue;
        };
        sqlx::query("UPDATE card_requests SET double_of = $2 WHERE card_id = $1")
            .bind(card)
            .bind(other)
            .execute(&mut *tx)
            .await
            .map_err(ApiError::internal)?;
    }
    if payload.dry_run {
        tx.rollback().await.map_err(ApiError::internal)?;
        return Ok(Json(report));
    }
    tx.commit().await.map_err(ApiError::internal)?;
    if report.created > 0 {
        state
            .realtime
            .changed(organization, None, "roadmap_imported");
    }
    Ok(Json(report))
}

fn evidence_line(proof: &Proof) -> String {
    let mut line = proof.saw.clone();
    for part in [&proof.place, &proof.machine] {
        if !part.is_empty() {
            line.push_str(" · ");
            line.push_str(part);
        }
    }
    line.chars().take(500).collect()
}

#[utoipa::path(
    post,
    path = "/api/v1/roadmap/alive",
    tag = "roadmap",
    request_body = AlivePayload,
    responses(
        (status = 200, description = "Heard", body = crate::api::auth::OkResponse),
        (status = 403, description = "Only an agent, or its machine", body = ApiError),
        (status = 422, description = "A name is not valid", body = ApiError)
    )
)]
pub async fn agents_alive(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<AlivePayload>,
) -> Result<Json<crate::api::auth::OkResponse>, ApiError> {
    let caller = caller(&state, &headers).await?;
    if caller.person() {
        return Err(ApiError::forbidden("Only an agent says that it is alive"));
    }
    if payload.agents.len() > 200 || !payload.agents.iter().all(|name| plain_name(name)) {
        return Err(ApiError::validation(
            "The names of the agents are not valid",
        ));
    }
    let names: Vec<String> = payload
        .agents
        .iter()
        .map(|name| format!("{}/{name}", caller.machine))
        .collect();
    heard(&state.db, caller.context.organization.id, &names).await?;
    Ok(Json(crate::api::auth::OkResponse { ok: true }))
}

#[derive(sqlx::FromRow)]
struct Held {
    key: String,
    status: String,
    source_provider: Option<String>,
    owner_id: Uuid,
    personal: bool,
    follower: Option<String>,
    followed_at: Option<DateTime<Utc>>,
    outcome: Option<String>,
}

impl Held {
    /// Another agent has it and was heard.
    async fn live_follower(
        &self,
        tx: &mut PgConnection,
        organization: Uuid,
    ) -> Result<Option<&str>, ApiError> {
        let Some(follower) = self.follower.as_deref() else {
            return Ok(None);
        };
        let seen: Option<DateTime<Utc>> = sqlx::query_scalar(
            "SELECT seen_at FROM roadmap_agents WHERE organization_id = $1 AND name = $2",
        )
        .bind(organization)
        .bind(follower)
        .fetch_optional(tx)
        .await
        .map_err(ApiError::internal)?;
        Ok((!silent(seen.max(self.followed_at), Utc::now())).then_some(follower))
    }

    /// A card another part of Kepler moved to done, with nothing that closes the request, is still open here.
    fn done(&self) -> bool {
        self.status == "done" && self.outcome.is_some()
    }
}

/// The row, held until the transaction ends. A personal row is not there for anybody but its owner.
async fn hold(
    state: &AppState,
    tx: &mut PgConnection,
    caller: &Caller,
    card: Uuid,
) -> Result<Held, ApiError> {
    let organization = caller.context.organization.id;
    // The card first, as on the board: two changes of one row wait for each other here.
    let open: Option<(Uuid, Uuid)> = sqlx::query_as(
        "SELECT project_id, created_by FROM project_task_cards c WHERE id = $1 AND organization_id = $2 \
         AND (goal_id IS NOT NULL OR EXISTS (SELECT 1 FROM card_requests r WHERE r.card_id = c.id)) FOR UPDATE",
    )
    .bind(card)
    .bind(organization)
    .fetch_optional(&mut *tx)
    .await
    .map_err(ApiError::internal)?;
    let (project, author) = open.ok_or_else(not_here)?;
    if !guards::visible_projects(state, &caller.context)
        .await?
        .sees(Some(project))
    {
        return Err(not_here());
    }
    // A card of the board that was never asked here, with a theme: from now on it is a request too. What the board
    // had already closed stays closed, with what it had: it is not the owner's tick.
    sqlx::query(
        "INSERT INTO card_requests (card_id, organization_id, owner_id, outcome, closed_at, proof_saw) \
         SELECT id, organization_id, $2, CASE WHEN status = 'done' THEN 'proved' END, \
             CASE WHEN status = 'done' THEN updated_at END, CASE WHEN status = 'done' THEN \
                 COALESCE(NULLIF(array_to_string(evidence, ' · '), ''), 'Closed on the board') END \
         FROM project_task_cards WHERE id = $1 ON CONFLICT (card_id) DO NOTHING",
    )
    .bind(card)
    .bind(author)
    .execute(&mut *tx)
    .await
    .map_err(ApiError::internal)?;
    let held: Held = sqlx::query_as(
        "SELECT c.key, c.status, c.source_provider, r.owner_id, r.personal, \
             r.follower, r.followed_at, r.outcome \
         FROM project_task_cards c JOIN card_requests r ON r.card_id = c.id WHERE c.id = $1",
    )
    .bind(card)
    .fetch_one(&mut *tx)
    .await
    .map_err(ApiError::internal)?;
    if held.personal && !caller.owns(Some(held.owner_id), true) {
        return Err(not_here());
    }
    if held
        .source_provider
        .as_deref()
        .is_some_and(|provider| READ_ONLY_SOURCES.contains(&provider))
    {
        return Err(ApiError::conflict(
            "This work lives in another product. Open it there to change it.",
        ));
    }
    Ok(held)
}

#[utoipa::path(
    post,
    path = "/api/v1/roadmap/{card_id}/take",
    tag = "roadmap",
    params(("card_id" = Uuid, Path, description = "The row")),
    request_body = TakePayload,
    responses(
        (status = 200, description = "The row, followed by the agent", body = RoadmapRow),
        (status = 404, description = "No such row for the caller", body = ApiError),
        (status = 409, description = "Another agent has it, it is closed, or the agent has three rows", body = ApiError)
    )
)]
pub async fn take_request(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(card): Path<Uuid>,
    Json(payload): Json<TakePayload>,
) -> Result<Json<RoadmapRow>, ApiError> {
    let caller = caller(&state, &headers).await?;
    caller.may_write()?;
    let organization = caller.context.organization.id;
    let agent = match (&caller.agent, payload.follower.as_deref().map(str::trim)) {
        (Some(agent), None) => agent.clone(),
        (Some(agent), Some(asked)) if asked == agent => agent.clone(),
        (Some(_), Some(_)) => {
            return Err(ApiError::forbidden("An agent takes a row only for itself"))
        }
        (None, Some(asked)) if full_name(asked) => asked.to_string(),
        (None, _) => {
            return Err(ApiError::validation(
                "Say which agent follows it, as machine/agent",
            ))
        }
    };
    let mut tx = state.db.begin().await.map_err(ApiError::internal)?;
    // The rows of one agent are counted one take at a time.
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
        .bind(format!("roadmap-agent:{organization}:{agent}"))
        .execute(&mut *tx)
        .await
        .map_err(ApiError::internal)?;
    let held = hold(&state, &mut tx, &caller, card).await?;
    if caller.person() && !caller.owns(Some(held.owner_id), held.personal) {
        return Err(ApiError::forbidden(
            "Only the owner gives a row to an agent",
        ));
    }
    if held.personal {
        return Err(ApiError::conflict("A personal row has no agent"));
    }
    if held.done() {
        return Err(ApiError::conflict(format!("{} is closed", held.key)));
    }
    if held.follower.as_deref() == Some(agent.as_str()) {
        drop(tx);
        return answer(&state, &caller, card, "task_updated").await;
    }
    if let Some(other) = held.live_follower(&mut tx, organization).await? {
        return Err(ApiError::conflict(format!(
            "{} already follows {}",
            other, held.key
        )));
    }
    let has: Vec<String> = sqlx::query_scalar(
        "SELECT c.key FROM card_requests r JOIN project_task_cards c ON c.id = r.card_id \
         WHERE r.organization_id = $1 AND r.follower = $2 AND NOT (c.status = 'done' AND r.outcome IS NOT NULL) ORDER BY r.followed_at, c.seq",
    )
    .bind(organization)
    .bind(&agent)
    .fetch_all(&mut *tx)
    .await
    .map_err(ApiError::internal)?;
    if has.len() as i64 >= MOST_ROWS {
        return Err(ApiError::conflict(format!(
            "{agent} already follows {}, and {MOST_ROWS} rows are the most: {}. Close or leave one first.",
            has.len(),
            has.join(", ")
        )));
    }
    sqlx::query("UPDATE card_requests SET follower = $2, followed_at = now() WHERE card_id = $1")
        .bind(card)
        .bind(&agent)
        .execute(&mut *tx)
        .await
        .map_err(ApiError::internal)?;
    // What waits for the owner goes on waiting, and work already merged stays merged.
    sqlx::query(
        "UPDATE project_task_cards SET status = 'in_progress', blocked_by = NULL, blocked_reason = NULL, \
         updated_at = now() WHERE id = $1 AND (status IN ('backlog', 'todo') \
             OR (status = 'blocked' AND blocked_by IS DISTINCT FROM 'owner'))",
    )
    .bind(card)
    .execute(&mut *tx)
    .await
    .map_err(ApiError::internal)?;
    let told = match &held.follower {
        Some(before) => format!("{agent} follows it. {before} had stopped"),
        None => format!("{agent} follows it"),
    };
    note(&mut tx, card, &caller.name(&state).await, &told).await?;
    tx.commit().await.map_err(ApiError::internal)?;
    answer(&state, &caller, card, "task_updated").await
}

/// An agent changes the rows it follows; the owner every row of theirs.
fn hand_on(caller: &Caller, held: &Held) -> Result<(), ApiError> {
    if caller.owns(Some(held.owner_id), held.personal)
        || (caller.agent.is_some() && caller.agent == held.follower)
    {
        return Ok(());
    }
    Err(ApiError::conflict(match &held.follower {
        Some(other) => format!("{other} follows {}. Take it first.", held.key),
        None => format!("Nobody follows {}. Take it first.", held.key),
    }))
}

#[utoipa::path(
    post,
    path = "/api/v1/roadmap/{card_id}/leave",
    tag = "roadmap",
    params(("card_id" = Uuid, Path, description = "The row")),
    responses(
        (status = 200, description = "The row, followed by nobody", body = RoadmapRow),
        (status = 404, description = "No such row for the caller", body = ApiError),
        (status = 409, description = "Another agent follows it, or it is closed", body = ApiError)
    )
)]
pub async fn leave_request(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(card): Path<Uuid>,
) -> Result<Json<RoadmapRow>, ApiError> {
    let caller = caller(&state, &headers).await?;
    caller.may_write()?;
    let mut tx = state.db.begin().await.map_err(ApiError::internal)?;
    let held = hold(&state, &mut tx, &caller, card).await?;
    hand_on(&caller, &held)?;
    if held.done() {
        return Err(ApiError::conflict(format!("{} is closed", held.key)));
    }
    sqlx::query("UPDATE card_requests SET follower = NULL, followed_at = NULL WHERE card_id = $1")
        .bind(card)
        .execute(&mut *tx)
        .await
        .map_err(ApiError::internal)?;
    sqlx::query(
        "UPDATE project_task_cards SET status = CASE WHEN status = 'in_progress' THEN 'todo' ELSE status END, \
         updated_at = now() WHERE id = $1",
    )
    .bind(card)
    .execute(&mut *tx)
    .await
    .map_err(ApiError::internal)?;
    note(
        &mut tx,
        card,
        &caller.name(&state).await,
        "Nobody follows it now",
    )
    .await?;
    tx.commit().await.map_err(ApiError::internal)?;
    answer(&state, &caller, card, "task_updated").await
}

#[utoipa::path(
    post,
    path = "/api/v1/roadmap/{card_id}/step",
    tag = "roadmap",
    params(("card_id" = Uuid, Path, description = "The row")),
    request_body = StepPayload,
    responses(
        (status = 200, description = "The row, a step further. No step closes it", body = RoadmapRow),
        (status = 404, description = "No such row for the caller", body = ApiError),
        (status = 409, description = "The caller does not follow it, or it is closed", body = ApiError),
        (status = 422, description = "Not a step", body = ApiError)
    )
)]
pub async fn step_request(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(card): Path<Uuid>,
    Json(payload): Json<StepPayload>,
) -> Result<Json<RoadmapRow>, ApiError> {
    let caller = caller(&state, &headers).await?;
    caller.may_write()?;
    let reason = text(&payload.reason, 400);
    let (status, blocked_by, online, told) = match payload.state.as_str() {
        "in_progress" => ("in_progress", None, false, "In progress"),
        "merged" => ("in_review", None, false, "Merged"),
        "online" => ("in_review", None, true, "Online"),
        "waiting" if !reason.is_empty() => ("blocked", Some("owner"), false, "Waits for the owner"),
        "waiting" => {
            return Err(ApiError::validation(
                "Say in reason what the owner has to decide",
            ))
        }
        _ => {
            return Err(ApiError::validation(
                "A step is in_progress, merged, online or waiting. Closing has its own call, with a proof.",
            ))
        }
    };
    let mut tx = state.db.begin().await.map_err(ApiError::internal)?;
    let held = hold(&state, &mut tx, &caller, card).await?;
    hand_on(&caller, &held)?;
    if held.done() {
        return Err(ApiError::conflict(format!("{} is closed", held.key)));
    }
    sqlx::query(
        "UPDATE project_task_cards SET status = $2, blocked_by = $3, blocked_reason = $4, updated_at = now() \
         WHERE id = $1",
    )
    .bind(card)
    .bind(status)
    .bind(blocked_by)
    // The board shows the reason, so a personal one keeps it off the card.
    .bind(blocked_by.and((!held.personal).then_some(reason.as_str())))
    .execute(&mut *tx)
    .await
    .map_err(ApiError::internal)?;
    sqlx::query("UPDATE card_requests SET online = $2 WHERE card_id = $1")
        .bind(card)
        .bind(online)
        .execute(&mut *tx)
        .await
        .map_err(ApiError::internal)?;
    note(&mut tx, card, &caller.name(&state).await, told).await?;
    tx.commit().await.map_err(ApiError::internal)?;
    answer(&state, &caller, card, "task_updated").await
}

/// The row that holds the work of a double.
async fn holder(
    state: &AppState,
    tx: &mut PgConnection,
    caller: &Caller,
    card: Uuid,
    other: Uuid,
    personal: bool,
) -> Result<String, ApiError> {
    if other == card {
        return Err(ApiError::validation("A row is not a double of itself"));
    }
    type Kept = (String, Uuid, Option<String>, bool, Option<Uuid>);
    let found: Option<Kept> = sqlx::query_as(
        "SELECT c.key, c.project_id, r.outcome, COALESCE(r.personal, false), r.owner_id \
         FROM project_task_cards c LEFT JOIN card_requests r ON r.card_id = c.id \
         WHERE c.id = $1 AND c.organization_id = $2 AND (r.card_id IS NOT NULL OR c.goal_id IS NOT NULL)",
    )
    .bind(other)
    .bind(caller.context.organization.id)
    .fetch_optional(tx)
    .await
    .map_err(ApiError::internal)?;
    let missing = || ApiError::not_found("The row that holds the work is not on the Roadmap");
    let (key, project, outcome, other_personal, owner) = found.ok_or_else(missing)?;
    let visible = guards::visible_projects(state, &caller.context).await?;
    if !visible.sees(Some(project)) || (other_personal && !caller.owns(owner, true)) {
        return Err(missing());
    }
    if other_personal && !personal {
        return Err(ApiError::conflict(
            "A row others can read is not a double of a personal one",
        ));
    }
    if outcome.as_deref() == Some("double") {
        return Err(ApiError::conflict(format!(
            "{key} is a double itself. Name the row that holds the work."
        )));
    }
    Ok(key)
}

#[utoipa::path(
    post,
    path = "/api/v1/roadmap/{card_id}/close",
    tag = "roadmap",
    params(("card_id" = Uuid, Path, description = "The row")),
    request_body(content = ClosePayload, description = "One of: `proof` (saw, where, machine), `doubleOf`, `dropped`."),
    responses(
        (status = 200, description = "The row, closed", body = RoadmapRow),
        (status = 404, description = "No such row for the caller", body = ApiError),
        (status = 409, description = "No proof, already closed, or another agent has it", body = ApiError)
    )
)]
pub async fn close_request(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(card): Path<Uuid>,
    Json(payload): Json<ClosePayload>,
) -> Result<Json<RoadmapRow>, ApiError> {
    let caller = caller(&state, &headers).await?;
    caller.may_write()?;
    let organization = caller.context.organization.id;
    let actor = caller.name(&state).await;
    let mut tx = state.db.begin().await.map_err(ApiError::internal)?;
    // Two rows closed each into the other at the same moment would both be lost.
    if payload.double_of.is_some() {
        sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
            .bind(format!("roadmap-doubles:{organization}"))
            .execute(&mut *tx)
            .await
            .map_err(ApiError::internal)?;
    }
    let held = hold(&state, &mut tx, &caller, card).await?;
    if held.done() {
        return Err(ApiError::conflict(format!("{} is closed", held.key)));
    }
    if !caller.owns(Some(held.owner_id), held.personal) && caller.agent != held.follower {
        if let Some(other) = held.live_follower(&mut tx, organization).await? {
            return Err(ApiError::conflict(format!("{other} follows {}", held.key)));
        }
    }
    let (outcome, proof, told) = match (payload.double_of, payload.dropped.as_deref()) {
        (Some(_), Some(_)) => {
            return Err(ApiError::validation(
                "A row is a double or dropped, not both",
            ))
        }
        (Some(other), None) => {
            let key = holder(&state, &mut tx, &caller, card, other, held.personal).await?;
            // What was a double of this one is now a double of the row that holds the work.
            sqlx::query("UPDATE card_requests SET double_of = $2 WHERE double_of = $1")
                .bind(card)
                .bind(other)
                .execute(&mut *tx)
                .await
                .map_err(ApiError::internal)?;
            ("double", None, format!("Closed: a double of {key}"))
        }
        (None, Some(why)) => {
            if !caller.owns(Some(held.owner_id), held.personal) {
                return Err(ApiError::forbidden(
                    "Only the owner drops a request. Ask with the step waiting.",
                ));
            }
            let why = text(why, 1000);
            if why.chars().count() < 10 {
                return Err(ApiError::conflict("Say in dropped why it will not be done"));
            }
            let proof = Proof {
                saw: why,
                place: String::new(),
                machine: String::new(),
            };
            ("dropped", Some(proof), "Dropped".to_string())
        }
        (None, None) => (
            "proved",
            Some(checked_proof(payload.proof.as_ref())?),
            "Closed with a proof".to_string(),
        ),
    };
    let line = proof
        .as_ref()
        .filter(|_| outcome == "proved" && !held.personal)
        .map(evidence_line);
    sqlx::query(
        "UPDATE project_task_cards SET status = 'done', blocked_by = NULL, blocked_reason = NULL, \
         evidence = CASE WHEN $2::text IS NULL THEN evidence ELSE array_append(evidence, $2) END, \
         updated_at = now() WHERE id = $1",
    )
    .bind(card)
    .bind(line)
    .execute(&mut *tx)
    .await
    .map_err(ApiError::internal)?;
    sqlx::query(
        "UPDATE card_requests SET outcome = $2, closed_at = now(), closed_by = $3, proof_saw = COALESCE($4, proof_saw), \
         proof_where = COALESCE($5, proof_where), proof_machine = COALESCE($6, proof_machine), double_of = $7 WHERE card_id = $1",
    )
    .bind(card)
    .bind(outcome)
    .bind(&actor)
    .bind(proof.as_ref().map(|proof| proof.saw.as_str()))
    .bind(proof.as_ref().map(|proof| proof.place.as_str()))
    .bind(proof.as_ref().map(|proof| proof.machine.as_str()))
    .bind(payload.double_of)
    .execute(&mut *tx)
    .await
    .map_err(ApiError::internal)?;
    note(&mut tx, card, &actor, &told).await?;
    tx.commit().await.map_err(ApiError::internal)?;
    answer(&state, &caller, card, "task_updated").await
}

/// Writes the owner's tick beside the card, or takes away what closed it.
async fn write_tick(
    tx: &mut PgConnection,
    card: Uuid,
    ticked: bool,
    actor: &str,
) -> Result<(), ApiError> {
    sqlx::query(
        "UPDATE card_requests SET outcome = CASE WHEN $2 THEN 'ticked' END, closed_at = CASE WHEN $2 THEN now() END, \
         closed_by = CASE WHEN $2 THEN $3 END, proof_saw = CASE WHEN outcome IS DISTINCT FROM 'dropped' THEN proof_saw END, \
         double_of = NULL WHERE card_id = $1",
    )
    .bind(card)
    .bind(ticked)
    .bind(actor)
    .execute(tx)
    .await
    .map_err(ApiError::internal)?;
    Ok(())
}

#[utoipa::path(
    post,
    path = "/api/v1/roadmap/{card_id}/tick",
    tag = "roadmap",
    params(("card_id" = Uuid, Path, description = "The row")),
    request_body = TickPayload,
    responses(
        (status = 200, description = "The row, closed by the owner or open again", body = RoadmapRow),
        (status = 403, description = "Only the owner in person ticks a box", body = ApiError),
        (status = 404, description = "No such row for the caller", body = ApiError)
    )
)]
pub async fn tick_request(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(card): Path<Uuid>,
    Json(payload): Json<TickPayload>,
) -> Result<Json<RoadmapRow>, ApiError> {
    let caller = caller(&state, &headers).await?;
    let mut tx = state.db.begin().await.map_err(ApiError::internal)?;
    let held = hold(&state, &mut tx, &caller, card).await?;
    if !caller.owns(Some(held.owner_id), held.personal) {
        return Err(ApiError::forbidden(
            "Only the owner ticks a box. An agent closes a row with a proof.",
        ));
    }
    let closed = held.done();
    if closed != payload.ticked {
        let actor = caller.name(&state).await;
        sqlx::query(
            "UPDATE project_task_cards SET status = CASE WHEN $2 THEN 'done' WHEN $3 THEN 'in_progress' \
             ELSE 'todo' END, blocked_by = NULL, blocked_reason = NULL, updated_at = now() WHERE id = $1",
        )
        .bind(card)
        .bind(payload.ticked)
        .bind(held.follower.is_some())
        .execute(&mut *tx)
        .await
        .map_err(ApiError::internal)?;
        write_tick(&mut tx, card, payload.ticked, &actor).await?;
        let told = if payload.ticked {
            "Ticked by the owner"
        } else {
            "Open again: the owner took the tick back"
        };
        note(&mut tx, card, &actor, told).await?;
    }
    tx.commit().await.map_err(ApiError::internal)?;
    answer(&state, &caller, card, "task_updated").await
}

/// Whether a card is somebody else's personal request, for the calls of the board.
pub(crate) async fn hidden_from(
    db: &sqlx::PgPool,
    context: &AuthContext,
    card: Uuid,
) -> Result<bool, ApiError> {
    sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM card_requests WHERE card_id = $1 AND personal AND ($3 OR owner_id <> $2))",
    )
    .bind(card)
    .bind(context.user.id)
    .bind(context.agent)
    .fetch_one(db)
    .await
    .map_err(ApiError::internal)
}

/// The same rules for a card changed on the board, inside its transaction: only the owner opens or closes a
/// request there, and the words of a personal one never go on the card.
pub(crate) async fn board_change(
    tx: &mut PgConnection,
    context: &AuthContext,
    card: Uuid,
    (from, to): (&str, &str),
    writes_words: bool,
    actor: &str,
) -> Result<(), ApiError> {
    let request: Option<(Uuid, bool)> =
        sqlx::query_as("SELECT owner_id, personal FROM card_requests WHERE card_id = $1")
            .bind(card)
            .fetch_optional(&mut *tx)
            .await
            .map_err(ApiError::internal)?;
    let Some((owner, personal)) = request else {
        return Ok(());
    };
    let owns =
        !context.agent && (owner == context.user.id || (!personal && context.role == Role::Owner));
    if personal && !owns {
        return Err(ApiError::not_found("Task not found"));
    }
    if personal && writes_words {
        return Err(ApiError::conflict(
            "The board is read by others. A personal request changes on the Roadmap.",
        ));
    }
    if (from == "done") == (to == "done") {
        return Ok(());
    }
    if !owns {
        return Err(ApiError::conflict(
            "This card is a request of the owner. Close it on the Roadmap with a proof: what you saw, where, on which machine.",
        ));
    }
    write_tick(tx, card, to == "done", actor).await
}

/// A request is closed, never deleted, unless its owner deletes it: the card itself and all that is under it.
pub(crate) async fn may_delete(
    tx: &mut PgConnection,
    context: &AuthContext,
    card: Uuid,
) -> Result<(), ApiError> {
    let kept: bool = sqlx::query_scalar(
        "WITH RECURSIVE below(id) AS (SELECT $1::uuid UNION \
             SELECT c.id FROM project_task_cards c JOIN below b ON c.parent_id = b.id) \
         SELECT EXISTS (SELECT 1 FROM card_requests r JOIN below b ON b.id = r.card_id \
             WHERE $3 OR (r.owner_id <> $2 AND (r.personal OR NOT $4)))",
    )
    .bind(card)
    .bind(context.user.id)
    .bind(context.agent)
    .bind(context.role == Role::Owner)
    .fetch_one(tx)
    .await
    .map_err(ApiError::internal)?;
    if kept {
        return Err(ApiError::conflict(
            "A request of the owner is closed on the Roadmap, never deleted.",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn proof(saw: &str) -> Proof {
        Proof {
            saw: saw.into(),
            place: "the board page".into(),
            machine: "desk".into(),
        }
    }

    #[test]
    fn a_step_is_not_a_proof() {
        for saw in [
            "merged",
            "All tests passed, merged in 4f2a91c",
            "PR 12 merged on main, CI green",
            "Message sent",
        ] {
            assert!(checked_proof(Some(&proof(saw))).is_err(), "{saw}");
        }
        let seen = proof("Opened the page, added a loaf and saw it in the list");
        assert_eq!(checked_proof(Some(&seen)).expect("a proof"), seen);
    }

    #[test]
    fn a_proof_says_where_and_on_which_machine() {
        assert!(checked_proof(None).is_err());
        let seen = proof("Opened the page and saw the loaf in the list");
        for part in ["place", "machine"] {
            let mut without = seen.clone();
            match part {
                "place" => without.place = "  ".into(),
                _ => without.machine = String::new(),
            }
            let why = checked_proof(Some(&without)).expect_err(part);
            assert!(why.message.contains("which machine"), "{}", why.message);
        }
    }

    #[test]
    fn a_row_shows_how_far_the_work_got() {
        let shown = |status, outcome, online| shown_state(status, true, outcome, online, true);
        assert_eq!(shown("todo", None, false), "open");
        assert_eq!(shown("in_progress", None, false), "in_progress");
        assert_eq!(shown("in_review", None, false), "merged");
        assert_eq!(shown("in_review", None, true), "online");
        assert_eq!(shown("done", Some("proved"), true), "proved");
        assert_eq!(shown("done", Some("double"), false), "double");
        assert_eq!(shown("done", None, true), "merged", "closed by nobody");
        assert_eq!(shown_state("done", false, None, false, false), "proved");
    }

    #[test]
    fn an_agent_not_heard_for_ten_minutes_has_stopped() {
        let now = Utc::now();
        assert!(!silent(Some(now - Duration::minutes(5)), now));
        assert!(silent(Some(now - Duration::minutes(10)), now));
        assert!(silent(None, now));
    }

    #[test]
    fn a_name_cannot_pass_for_another_machine() {
        assert!(plain_name("t6"));
        assert!(!plain_name("desk/t6"));
        assert!(!plain_name("T6"));
        assert!(full_name("desk/t6"));
        assert!(!full_name("t6"));
        assert!(!machine_name(HERE));
    }
}
