pub mod auth;
pub mod fallback;
pub mod guards;
pub mod health;
pub mod projects;
pub mod session_cookie;
pub mod sign_in_guard;
pub mod team;

use std::sync::OnceLock;

use axum::{
    body::Body,
    extract::State,
    http::{header, HeaderValue, Method, Request, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{delete, get, patch},
    Router,
};

use crate::{
    agents, automations, brain, creative, error::ApiError, knowledge, orchestrator, research,
    skills, state::AppState, swarm, teams, workflow,
};

static CORS_ORIGIN: OnceLock<HeaderValue> = OnceLock::new();

fn cors_origin() -> &'static HeaderValue {
    CORS_ORIGIN.get_or_init(|| {
        std::env::var("KEPLER_CORS_ORIGIN")
            .ok()
            .and_then(|value| HeaderValue::from_str(&value).ok())
            .unwrap_or_else(|| HeaderValue::from_static("http://localhost:3000"))
    })
}

async fn cors(request: Request<Body>, next: Next) -> Response {
    if request.method() == Method::OPTIONS {
        return with_cors(StatusCode::NO_CONTENT.into_response());
    }

    with_cors(next.run(request).await)
}

/// Headers every response should carry whatever the route. The static web client sets its own first, so
/// nothing already present is replaced. An answer that does not say how long it is good is private work: no
/// browser and no proxy keeps it. HSTS is sent only when the request came in over HTTPS (the proxy
/// says so in `x-forwarded-proto`), never on plain HTTP where a browser would ignore it anyway.
async fn security_headers(request: Request<Body>, next: Next) -> Response {
    let https = request
        .headers()
        .get("x-forwarded-proto")
        .is_some_and(|value| value.as_bytes().eq_ignore_ascii_case(b"https"));
    let mut response = next.run(request).await;
    let headers = response.headers_mut();
    for (name, value) in [
        ("x-content-type-options", "nosniff"),
        ("referrer-policy", "no-referrer"),
        ("cross-origin-opener-policy", "same-origin"),
        ("cache-control", "no-store"),
    ] {
        if !headers.contains_key(name) {
            headers.insert(
                axum::http::HeaderName::from_static(name),
                HeaderValue::from_static(value),
            );
        }
    }
    if https && !headers.contains_key("strict-transport-security") {
        headers.insert(
            axum::http::HeaderName::from_static("strict-transport-security"),
            HeaderValue::from_static("max-age=31536000"),
        );
    }
    response
}

fn with_cors(mut response: Response) -> Response {
    let headers = response.headers_mut();
    headers.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, cors_origin().clone());
    headers.insert(header::VARY, HeaderValue::from_static("Origin"));
    headers.insert(
        header::ACCESS_CONTROL_ALLOW_METHODS,
        HeaderValue::from_static("GET, POST, PUT, PATCH, DELETE, OPTIONS"),
    );
    headers.insert(
        header::ACCESS_CONTROL_ALLOW_HEADERS,
        HeaderValue::from_static("authorization, content-type"),
    );
    headers.insert(
        header::ACCESS_CONTROL_MAX_AGE,
        HeaderValue::from_static("3600"),
    );
    response
}

/// POST routes that only read, plus the ones that manage the caller's own session.
fn is_open_to_viewers(method: &Method, path: &str) -> bool {
    matches!(
        path,
        "/api/v1/auth/register"
            | "/api/v1/auth/login"
            | "/api/v1/auth/google"
            | "/api/v1/auth/logout"
            | "/api/v1/auth/session"
            | "/api/v1/desktop/session"
            | "/api/v1/model-routes/resolve"
            | "/api/v1/governor/continuous/scan"
            | "/api/v1/brain/stream"
            | "/api/v1/skills/select"
            // Webhooks are pre-auth (HMAC verified in their handlers); a
            // stray viewer bearer must not turn a signed delivery into a 403.
            | "/api/v1/webhooks/github"
            | "/api/v1/webhooks/eros"
            | "/api/v1/billing/webhook"
            | "/api/v1/knowledge/impact"
            | "/api/v1/knowledge/cross-repo-impact"
    ) || path.starts_with("/api/v1/push/")
        || (path.starts_with("/api/v1/agents/") && path.ends_with("/preview"))
        || (path.starts_with("/api/v1/runs/") && path.ends_with("/orders/validate"))
        // Node's capture poll is a read (`read` permission) posted for the body.
        || (path.starts_with("/api/v1/autonomous/herdr/sessions/") && path.ends_with("/capture"))
        // Visual workflow routes carry Node's own permission words
        // (projects:write / runs:manage, both mapped to can_create_project
        // in their handlers). Letting a viewer reach the handler makes the
        // refusal spell that word, as Node's does, instead of this layer's.
        // Every such handler checks its permission before it mutates, and
        // the swarm workflow routes match none of these shapes: swarm
        // creation stays a POST on the bare path, swarm actions end in
        // claim/complete/fail/pause/resume/approve/cancel with no /runs/
        // segment, so they stay closed here.
        || (method == Method::PUT && path == "/api/v1/workflows")
        || (method == Method::POST && path == "/api/v1/workflows/propose")
        || (method == Method::POST && path == "/api/v1/workflows/validate")
        || (path.starts_with("/api/v1/workflows/")
            && (path.ends_with("/publish")
                || path.ends_with("/schedule")
                || path.ends_with("/runs")
                || path.contains("/runs/")))
        // The n8n follow-up routes follow the same rule: their handlers
        // check `integrations:write` / `runs:manage` before any mutation,
        // so a viewer reaches the handler's Node permission word.
        || (path.starts_with("/api/v1/workflows/n8n/")
            && (path.ends_with("/draft")
                || path.ends_with("/sample")
                || path.ends_with("/test")
                || path.ends_with("/publish")))
        || (path.starts_with("/api/v1/workflows/")
            && (path.ends_with("/inbound")
                || path.ends_with("/mission-grants")
                || path.contains("/mission-grants/")))
}

/// Refuses every change made with a viewer session. Handlers still authenticate and check
/// ownership: a request without a valid session passes through to their 401.
async fn viewers_read_only(
    State(state): State<AppState>,
    request: Request<Body>,
    next: Next,
) -> Response {
    let reads = matches!(*request.method(), Method::GET | Method::HEAD);
    if !reads && !is_open_to_viewers(request.method(), request.uri().path()) {
        if let Ok(context) = auth::require_auth(&state, request.headers()).await {
            if !context.role.can_create_project() {
                return ApiError::forbidden("Viewers have read-only access").into_response();
            }
        }
    }

    next.run(request).await
}

pub fn router(state: AppState) -> Router<AppState> {
    Router::new()
        .route("/health", get(health::health))
        .route("/api/v1/health", get(health::health))
        .route("/ready", get(health::ready))
        .route("/api/v1/ready", get(health::ready))
        // Pre-auth webhook receivers sit with the health routes, ahead of
        // every authenticated merge; their HMAC check is their auth.
        .merge(crate::webhooks::router())
        .route(
            "/api/v1/billing/webhook",
            axum::routing::post(crate::billing::stripe_webhook),
        )
        .merge(swarm::api::router())
        .merge(workflow::api::router())
        .merge(brain::api::router())
        .merge(brain::beside::router())
        .merge(knowledge::router())
        .merge(crate::library::router())
        .merge(crate::terminals::router())
        .merge(crate::agent_history::router())
        .merge(crate::code_map::router())
        .merge(crate::speech::router())
        .merge(crate::project_checks::router())
        .merge(skills::router())
        .merge(research::router())
        .merge(creative::router())
        .merge(automations::router())
        .merge(orchestrator::api::router())
        .merge(crate::boards::router())
        .merge(crate::teamswarm::router())
        .merge(agents::api::router())
        .merge(agents::market::router())
        .merge(crate::audit::router())
        .merge(crate::cloud::router())
        .merge(crate::browse::router())
        .merge(team::router())
        .merge(crate::integrations::router())
        .merge(teams::api::router())
        .merge(crate::repositories::router())
        .merge(crate::workspace::router())
        .merge(crate::worktree_jobs::router())
        .merge(crate::inbox::router())
        .merge(crate::push::router())
        .merge(crate::questions::router())
        .merge(crate::github_connector::router())
        .merge(crate::github_app::router())
        .merge(crate::documents::router())
        .merge(crate::governance::router())
        .merge(crate::project_cards::router())
        .merge(crate::project_goals::router())
        .merge(crate::defects::router())
        .merge(crate::account_erase::router())
        .merge(crate::account_export::router())
        .merge(crate::project_messages::router())
        .merge(crate::production::router())
        .merge(crate::routines::router())
        .merge(crate::swarm_boards::router())
        .merge(crate::tool_outputs::router())
        .merge(crate::store_core::router())
        .merge(crate::store_core::marketplace::router())
        .merge(crate::herdr::router())
        .merge(crate::autonomous::router())
        .merge(crate::visual_workflows::router())
        .merge(crate::realtime::router())
        .merge(crate::agent_places::router())
        .merge(auth::router())
        .route("/api/v1/billing", get(crate::billing::get_billing))
        .route(
            "/api/v1/billing/checkout",
            axum::routing::post(crate::billing::create_checkout),
        )
        .route(
            "/api/v1/projects",
            get(projects::list_projects).post(projects::create_project),
        )
        .route(
            "/api/v1/projects/{project_id}",
            patch(projects::update_project).delete(projects::delete_project),
        )
        .route(
            "/api/v1/projects/{project_id}/members",
            axum::routing::post(projects::add_project_member),
        )
        .route(
            "/api/v1/projects/{project_id}/members/{user_id}",
            delete(projects::remove_project_member),
        )
        .fallback(fallback::handle)
        .layer(middleware::from_fn_with_state(
            state.clone(),
            viewers_read_only,
        ))
        // After the viewer check in request order: the cookie becomes a bearer header first.
        .layer(middleware::from_fn(session_cookie::session_cookie))
        // Outside the cookie layer, so it counts what the sign-in handlers really answered.
        .layer(middleware::from_fn_with_state(
            (
                state,
                std::sync::Arc::new(sign_in_guard::Failures::default()),
            ),
            sign_in_guard::sign_in_guard,
        ))
        .layer(middleware::from_fn(cors))
        .layer(middleware::from_fn(security_headers))
}
