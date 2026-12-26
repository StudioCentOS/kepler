//! The agents at work on this machine and the line of those that wait, over all the projects.

use std::collections::HashSet;
use std::time::Duration;

use axum::{
    extract::State,
    http::HeaderMap,
    response::{IntoResponse, Response},
    routing::get,
    Json, Router,
};
use chrono::{DateTime, Utc};
use kepler_agent_runtime::places::{AgentAtWork, AgentPlaces};
use serde::Serialize;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{api::guards, realtime::RealtimeBus, state::AppState};

/// How many agents work together when `KEPLER_MAX_AGENTS` does not say.
const MAX_AGENTS: usize = 3;

pub fn from_env() -> AgentPlaces {
    AgentPlaces::new(limit(std::env::var("KEPLER_MAX_AGENTS").ok().as_deref()))
}

fn limit(value: Option<&str>) -> usize {
    value
        .and_then(|value| value.trim().parse().ok())
        .filter(|limit| *limit > 0)
        .unwrap_or(MAX_AGENTS)
}

/// Why an agent that cannot wait in the line is refused now.
pub fn refusal(places: &AgentPlaces) -> Option<String> {
    let view = places.view();
    (view.working.len() >= view.limit || !view.waiting.is_empty()).then(|| full(view.limit))
}

pub fn full(limit: usize) -> String {
    if limit == 1 {
        return "1 agent is already at work on this machine. Try again when one ends.".to_string();
    }
    format!("{limit} agents are already at work on this machine. Try again when one ends.")
}

/// Tells the open pages when an agent starts, ends or joins the line. A burst is one event.
pub fn announce(places: &AgentPlaces, bus: RealtimeBus) {
    let (places, mut changed) = (places.clone(), places.subscribe());
    tokio::spawn(async move {
        let mut told = HashSet::new();
        while changed.changed().await.is_ok() {
            tokio::time::sleep(Duration::from_millis(200)).await;
            changed.borrow_and_update();
            let view = places.view();
            let now: HashSet<Uuid> = view
                .working
                .iter()
                .chain(&view.waiting)
                .filter_map(|agent| agent.organization_id)
                .collect();
            // Also the one whose last agent just ended.
            for organization in told.union(&now) {
                bus.changed(*organization, None, "agents_changed");
            }
            told = now;
        }
    });
}

#[derive(Debug, Serialize, ToSchema)]
pub struct AgentPlaceRecord {
    /// `chat`, `worker`, `review`, `session` or `terminal`.
    pub kind: String,
    pub label: String,
    #[serde(rename = "projectId", skip_serializing_if = "Option::is_none")]
    pub project_id: Option<Uuid>,
    /// The conversation or the terminal it belongs to.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reference: Option<String>,
    /// Since when it works, or waits.
    pub since: DateTime<Utc>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct AgentPlacesResponse {
    /// How many agents may work together on this machine.
    pub limit: i64,
    /// How many are at work, those of other organizations included.
    pub busy: i64,
    pub working: Vec<AgentPlaceRecord>,
    /// The line, first to start first.
    pub waiting: Vec<AgentPlaceRecord>,
}

fn records(agents: Vec<AgentAtWork>, organization_id: Uuid) -> Vec<AgentPlaceRecord> {
    agents
        .into_iter()
        .filter(|agent| agent.organization_id == Some(organization_id))
        .map(|agent| AgentPlaceRecord {
            kind: agent.kind.as_str().to_string(),
            label: agent.label,
            project_id: agent.project_id,
            reference: agent.reference,
            since: agent.since,
        })
        .collect()
}

pub fn router() -> Router<AppState> {
    Router::new().route("/api/v1/agent-places", get(list_agent_places))
}

#[utoipa::path(
    get,
    path = "/api/v1/agent-places",
    tag = "agents",
    responses(
        (status = 200, description = "Agents at work and in line, of every project", body = AgentPlacesResponse),
        (status = 401, description = "Unauthorized", body = crate::error::ApiError)
    )
)]
pub async fn list_agent_places(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let context = match guards::require_auth_context(&state, &headers).await {
        Ok(context) => context,
        Err(error) => return error.into_response(),
    };
    let visible = match crate::api::guards::visible_projects(&state, &context).await {
        Ok(visible) => visible,
        Err(error) => return error.into_response(),
    };
    let mine = |agents| {
        let mut list = records(agents, context.organization.id);
        list.retain(|agent| visible.sees(agent.project_id));
        list
    };
    let view = state.runtime.places().view();
    Json(AgentPlacesResponse {
        limit: i64::try_from(view.limit).unwrap_or(i64::MAX),
        busy: view.working.len() as i64,
        working: mine(view.working),
        waiting: mine(view.waiting),
    })
    .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use kepler_agent_runtime::places::AgentKind;

    #[test]
    fn three_agents_unless_the_machine_says_otherwise() {
        assert_eq!(limit(None), 3);
        assert_eq!(limit(Some("5")), 5);
        assert_eq!(limit(Some("0")), 3);
        assert_eq!(limit(Some("many")), 3);
    }

    #[test]
    fn an_organization_reads_only_its_own_agents() {
        let mine = Uuid::new_v4();
        let agent = |organization| AgentAtWork::new(AgentKind::Chat, "x").of(organization, None);
        let seen = records(vec![agent(mine), agent(Uuid::new_v4())], mine);
        assert_eq!(seen.len(), 1);
    }

    #[test]
    fn full_refusal_uses_agent_singular_for_limit_one() {
        assert_eq!(
            full(1),
            "1 agent is already at work on this machine. Try again when one ends."
        );
        assert_eq!(
            full(3),
            "3 agents are already at work on this machine. Try again when one ends."
        );
    }
}
