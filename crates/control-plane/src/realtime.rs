//! The realtime event bus (SSE) and the storage telemetry readout.
//!
//! Node frames are `id:` / `event:` / `data:` blocks with JSON payloads shaped
//! `{ id, type, timestamp, scope?, detail? }`, a `connected` welcome frame per
//! subscriber and `: heartbeat <ms>` comments every 25 seconds. The Command
//! Center parser (`makeSseParser`) skips comment lines and dispatches on the
//! JSON `type`, so the Rust stream emits the same blocks and comment shape.
//!
//! The bus is a bounded Tokio broadcast channel. The Node server is a
//! single-workspace desktop process; the control plane is multi-organization,
//! so every message carries the organization it belongs to and a stream only
//! yields its own organization's frames. A receiver that falls behind the
//! ring buffer gets one `workspace:updated` resync frame (the generic reload
//! signal the client already debounces on) instead of the stream closing.

use std::{
    convert::Infallible,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
    time::Duration,
};

use axum::{
    extract::State,
    http::{header, HeaderMap, HeaderValue, StatusCode},
    response::{
        sse::{Event, Sse},
        IntoResponse, Response,
    },
    routing::get,
    Json, Router,
};
use chrono::Utc;
use futures::Stream;
use serde::Serialize;
use serde_json::{json, Value};
use tokio::sync::broadcast;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{
    api::auth::node_error, auth::AuthContext, error::ApiError,
    repositories::host_workspace_allowed, state::AppState,
};

/// Ring-buffer depth per subscriber before it is told to resync.
const BUS_CAPACITY: usize = 256;
/// Node heartbeats every 25 seconds.
const HEARTBEAT_INTERVAL: Duration = Duration::from_secs(25);

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct RealtimeEvent {
    pub id: String,
    #[serde(rename = "type")]
    pub event_type: String,
    pub timestamp: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<Value>,
}

/// One broadcast message: the frame plus the organization allowed to see it.
/// The organization never enters the frame itself.
#[derive(Debug, Clone)]
struct BusMessage {
    organization_id: Uuid,
    event: RealtimeEvent,
}

#[derive(Clone)]
pub struct RealtimeBus {
    sender: broadcast::Sender<BusMessage>,
    seq: Arc<AtomicU64>,
}

impl Default for RealtimeBus {
    fn default() -> Self {
        Self::new()
    }
}

impl RealtimeBus {
    pub fn new() -> Self {
        Self::with_capacity(BUS_CAPACITY)
    }

    fn with_capacity(capacity: usize) -> Self {
        let (sender, _) = broadcast::channel(capacity.max(1));
        Self {
            sender,
            seq: Arc::new(AtomicU64::new(0)),
        }
    }

    fn next_seq(&self) -> u64 {
        self.seq.fetch_add(1, Ordering::Relaxed) + 1
    }

    fn make_event(
        &self,
        event_type: &str,
        scope: Option<String>,
        detail: Option<Value>,
    ) -> RealtimeEvent {
        let now = Utc::now();
        RealtimeEvent {
            id: format!("evt-{}-{}", now.timestamp_millis(), self.next_seq()),
            event_type: event_type.to_string(),
            timestamp: now.format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string(),
            scope,
            detail,
        }
    }

    /// Builds the frame, hands it to every subscriber of `organization_id` and
    /// returns it. With no subscriber connected the send is a no-op in Tokio,
    /// which is the same fire-and-forget shape as Node's emit.
    pub fn publish_to(
        &self,
        organization_id: Uuid,
        event_type: &str,
        scope: Option<String>,
        detail: Option<Value>,
    ) -> RealtimeEvent {
        let event = self.make_event(event_type, scope, detail);
        let _ = self.sender.send(BusMessage {
            organization_id,
            event: event.clone(),
        });
        event
    }

    /// Tells the pages of an organization that something of a project changed, whichever project they
    /// are looking at.
    pub fn changed(&self, organization_id: Uuid, project_id: Option<Uuid>, what: &str) {
        self.publish_to(
            organization_id,
            "workspace:updated",
            project_id.map(|id| format!("project:{id}")),
            Some(json!({ "action": what, "projectId": project_id })),
        );
    }

    /// Subscribes and mints the welcome frame Node sends first, carrying the
    /// subscriber count after this client joined.
    fn subscribe(&self) -> (broadcast::Receiver<BusMessage>, RealtimeEvent) {
        let receiver = self.sender.subscribe();
        let welcome = self.make_event(
            "connected",
            None,
            Some(json!({ "connectedClients": self.sender.receiver_count() })),
        );
        (receiver, welcome)
    }

    pub(crate) fn connected_clients(&self) -> usize {
        self.sender.receiver_count()
    }
}

fn to_sse_event(event: &RealtimeEvent) -> Event {
    Event::default()
        .id(event.id.clone())
        .event(event.event_type.clone())
        .data(serde_json::to_string(event).unwrap_or_else(|_| "{}".to_string()))
}

/// Who is listening, asked again at every event: a person taken off a project stops hearing about it.
type Listener = Option<(AppState, AuthContext)>;

/// The project an event is about, when it says so.
fn project_of(event: &RealtimeEvent) -> Option<Uuid> {
    let in_scope = event
        .scope
        .as_deref()
        .and_then(|scope| scope.strip_prefix("project:"));
    let in_detail = event.detail.as_ref().and_then(|detail| {
        [detail, &detail["session"], &detail["message"]]
            .into_iter()
            .find_map(|part| part["projectId"].as_str().or(part["project_id"].as_str()))
    });
    in_scope.or(in_detail)?.parse().ok()
}

/// What this listener gets of an event: all of it when they may open its project, nothing when they
/// may not. When it names no project only that something changed, without a single identifier.
async fn heard(listener: &Listener, event: RealtimeEvent) -> Option<RealtimeEvent> {
    let Some((state, context)) = listener else {
        return Some(event);
    };
    let visible = crate::api::guards::visible_projects(state, context)
        .await
        .ok()?;
    if visible.ids().is_none() {
        return Some(event);
    }
    match project_of(&event) {
        Some(project) => visible.sees(Some(project)).then_some(event),
        None => Some(RealtimeEvent {
            scope: None,
            detail: None,
            ..event
        }),
    }
}

struct RealtimeStreamState {
    bus: RealtimeBus,
    listener: Listener,
    organization_id: Uuid,
    receiver: Option<broadcast::Receiver<BusMessage>>,
    welcome: Option<RealtimeEvent>,
}

fn realtime_stream(
    bus: RealtimeBus,
    organization_id: Uuid,
    listener: Listener,
) -> impl Stream<Item = Result<Event, Infallible>> {
    let (receiver, welcome) = bus.subscribe();
    futures::stream::unfold(
        RealtimeStreamState {
            bus,
            listener,
            organization_id,
            receiver: Some(receiver),
            welcome: Some(welcome),
        },
        |mut state| async move {
            loop {
                if let Some(welcome) = state.welcome.take() {
                    return Some((Ok(to_sse_event(&welcome)), state));
                }
                let receiver = state.receiver.as_mut()?;
                match tokio::time::timeout(HEARTBEAT_INTERVAL, receiver.recv()).await {
                    Ok(Ok(message)) => {
                        if message.organization_id != state.organization_id {
                            continue;
                        }
                        let Some(event) = heard(&state.listener, message.event).await else {
                            continue;
                        };
                        return Some((Ok(to_sse_event(&event)), state));
                    }
                    Ok(Err(broadcast::error::RecvError::Lagged(_))) => {
                        let resync = state.bus.make_event(
                            "workspace:updated",
                            Some("resync".to_string()),
                            Some(json!({
                                "resync": true,
                                "connectedClients": state.bus.connected_clients(),
                            })),
                        );
                        return Some((Ok(to_sse_event(&resync)), state));
                    }
                    Ok(Err(broadcast::error::RecvError::Closed)) => return None,
                    Err(_) => {
                        let heartbeat = Event::default()
                            .comment(format!(" heartbeat {}", Utc::now().timestamp_millis()));
                        return Some((Ok(heartbeat), state));
                    }
                }
            }
        },
    )
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/events/stream", get(stream_events))
        .route("/api/v1/storage/stats", get(storage_stats))
}

#[utoipa::path(
    get,
    path = "/api/v1/events/stream",
    tag = "events",
    responses(
        (status = 200, description = "Realtime event stream (SSE)", content_type = "text/event-stream"),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn stream_events(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let context = match crate::api::auth::require_auth(&state, &headers).await {
        Ok(context) => context,
        Err(_) => return node_error(StatusCode::UNAUTHORIZED, "Authentication required"),
    };
    let bus = state.realtime.clone();
    let organization_id = context.organization.id;
    let stream = realtime_stream(bus, organization_id, Some((state, context)));
    let mut response = Sse::new(stream).into_response();
    let response_headers = response.headers_mut();
    response_headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("no-cache, no-transform"),
    );
    response_headers.insert("x-accel-buffering", HeaderValue::from_static("no"));
    response_headers.insert(header::CONNECTION, HeaderValue::from_static("keep-alive"));
    response
}

#[derive(Debug, Serialize, ToSchema)]
pub struct StorageTelemetry {
    pub engine: String,
    #[serde(rename = "dbPath")]
    pub db_path: String,
    #[serde(rename = "auditRows")]
    pub audit_rows: i64,
    #[serde(rename = "streamTurns")]
    pub stream_turns: i64,
    pub organizations: i64,
    pub projects: i64,
    pub users: i64,
    pub tasks: i64,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct RealtimeTelemetry {
    #[serde(rename = "connectedClients")]
    pub connected_clients: usize,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct LlmTelemetry {
    #[serde(rename = "geminiConfigured")]
    pub gemini_configured: bool,
    #[serde(rename = "configuredModelRoutes")]
    pub configured_model_routes: i64,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct McpStdioPoolEntry {
    #[serde(rename = "serverId")]
    pub server_id: String,
    pub command: String,
    #[serde(rename = "toolCount")]
    pub tool_count: i64,
    #[serde(rename = "lastUsedAt")]
    pub last_used_at: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct McpStdioPoolTelemetry {
    #[serde(rename = "activeConnections")]
    pub active_connections: i64,
    #[serde(rename = "maxConnections")]
    pub max_connections: i64,
    pub entries: Vec<McpStdioPoolEntry>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct StorageStatsResponse {
    pub storage: StorageTelemetry,
    pub realtime: RealtimeTelemetry,
    pub llm: LlmTelemetry,
    #[serde(rename = "vaultKeyMode")]
    pub vault_key_mode: String,
    #[serde(rename = "mcpStdioPool")]
    pub mcp_stdio_pool: McpStdioPoolTelemetry,
    #[serde(rename = "hostWorkspaceEnabled")]
    pub host_workspace_enabled: bool,
}

/// Row counts in one round trip. `auditRows` counts the run-event register and
/// `streamTurns` the orchestrator turns: the closest Rust registers to the
/// Node SQLite tallies the panel displays next to them. The `dbPath` is a
/// fixed label, never the connection string, which carries credentials.
async fn storage_counts(state: &AppState) -> anyhow::Result<(i64, i64, i64, i64, i64, i64)> {
    let row = sqlx::query_as::<_, (i64, i64, i64, i64, i64, i64)>(
        r#"
        SELECT
            (SELECT count(*) FROM organizations),
            (SELECT count(*) FROM projects),
            (SELECT count(*) FROM users),
            (SELECT count(*) FROM tasks),
            (SELECT count(*) FROM events),
            (SELECT count(*) FROM orchestrator_turns)
        "#,
    )
    .fetch_one(&state.db)
    .await?;
    Ok(row)
}

#[utoipa::path(
    get,
    path = "/api/v1/storage/stats",
    tag = "system",
    responses(
        (status = 200, description = "Storage and runtime telemetry", body = StorageStatsResponse),
        (status = 401, description = "Unauthorized", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn storage_stats(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if crate::api::auth::require_auth(&state, &headers)
        .await
        .is_err()
    {
        return node_error(StatusCode::UNAUTHORIZED, "Authentication required");
    }
    let (organizations, projects, users, tasks, audit_rows, stream_turns) =
        match storage_counts(&state).await {
            Ok(counts) => counts,
            Err(error) => return ApiError::internal(error).into_response(),
        };
    let gemini_configured = std::env::var("GEMINI_API_KEY")
        .map(|value| !value.trim().is_empty())
        .unwrap_or(false);
    Json(StorageStatsResponse {
        storage: StorageTelemetry {
            engine: "postgres".to_string(),
            db_path: "postgres".to_string(),
            audit_rows,
            stream_turns,
            organizations,
            projects,
            users,
            tasks,
        },
        realtime: RealtimeTelemetry {
            connected_clients: state.realtime.connected_clients(),
        },
        llm: LlmTelemetry {
            gemini_configured,
            configured_model_routes: 0,
        },
        vault_key_mode: "persistent".to_string(),
        mcp_stdio_pool: McpStdioPoolTelemetry {
            active_connections: 0,
            max_connections: 0,
            entries: Vec::new(),
        },
        host_workspace_enabled: host_workspace_allowed(),
    })
    .into_response()
}

#[cfg(test)]
mod tests {
    use futures::StreamExt;

    use super::*;

    #[tokio::test]
    async fn a_lagging_receiver_resyncs_instead_of_losing_the_stream() {
        let bus = RealtimeBus::with_capacity(2);
        let organization = Uuid::new_v4();
        let mut stream = Box::pin(realtime_stream(bus.clone(), organization, None));

        let welcome = tokio::time::timeout(Duration::from_secs(2), stream.next())
            .await
            .expect("welcome arrives")
            .expect("stream stays open");
        let welcome = format!("{:?}", welcome.expect("frame"));
        assert!(welcome.contains("connected"), "{welcome}");

        // Five frames into a two-deep ring: this receiver must lag.
        for index in 0..5 {
            bus.publish_to(
                organization,
                "task:updated",
                Some(format!("lag-{index}")),
                None,
            );
        }
        let resync = tokio::time::timeout(Duration::from_secs(2), stream.next())
            .await
            .expect("a frame arrives after the lag")
            .expect("stream stays open")
            .expect("frame");
        let resync = format!("{resync:?}");
        assert!(resync.contains("workspace:updated"), "{resync}");
        assert!(resync.contains("resync"), "{resync}");

        bus.publish_to(
            organization,
            "brain:updated",
            Some("after-lag".to_string()),
            None,
        );
        let mut saw_after_lag = false;
        for _ in 0..4 {
            let frame = tokio::time::timeout(Duration::from_secs(2), stream.next())
                .await
                .expect("frames keep arriving")
                .expect("stream stays open")
                .expect("frame");
            if format!("{frame:?}").contains("after-lag") {
                saw_after_lag = true;
                break;
            }
        }
        assert!(saw_after_lag, "the stream continues after a resync");
    }

    #[tokio::test]
    async fn a_stream_only_yields_its_own_organization() {
        let bus = RealtimeBus::new();
        let mine = Uuid::new_v4();
        let theirs = Uuid::new_v4();
        let mut stream = Box::pin(realtime_stream(bus.clone(), mine, None));

        let _welcome = tokio::time::timeout(Duration::from_secs(2), stream.next())
            .await
            .expect("welcome arrives");
        bus.publish_to(theirs, "task:updated", Some("beta-scope".to_string()), None);
        bus.publish_to(mine, "task:updated", Some("alpha-scope".to_string()), None);

        let frame = tokio::time::timeout(Duration::from_secs(2), stream.next())
            .await
            .expect("the own-organization frame arrives")
            .expect("stream stays open")
            .expect("frame");
        let frame = format!("{frame:?}");
        assert!(frame.contains("alpha-scope"), "{frame}");
        assert!(!frame.contains("beta-scope"), "{frame}");
    }
}
