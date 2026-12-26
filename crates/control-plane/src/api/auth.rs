use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use axum::{
    extract::{Path, Query, State},
    http::{header, HeaderMap, HeaderValue, StatusCode},
    response::{IntoResponse, Redirect, Response},
    routing::{delete, get, post},
    Json, Router,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{
    auth::{
        AuthContext, ClaimError, InviteError, PublicUser, Role, ServiceToken, ServiceTokenContext,
        TeamInvite, RUNNER_TOKEN_PREFIX,
    },
    error::ApiError,
    state::AppState,
};

#[derive(Debug, Deserialize, ToSchema)]
pub struct RegisterPayload {
    pub email: String,
    pub password: String,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct LoginPayload {
    pub email: String,
    pub password: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct AuthResponse {
    pub user: PublicUser,
    pub organization: crate::auth::Organization,
    pub role: String,
    pub token: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct CurrentUserResponse {
    pub user: PublicUser,
    pub organization: crate::auth::Organization,
    pub role: String,
    /// Workspace teams belong to the Node store until their family moves; the Rust me
    /// route answers an empty list instead of inventing memberships.
    pub teams: Vec<Value>,
}

pub(crate) fn bearer_token(headers: &HeaderMap) -> Option<String> {
    headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .map(|value| value.to_string())
}

/// Whether an agent makes this call, with the token of its turn, and not a person.
pub(crate) fn is_agent(headers: &HeaderMap) -> bool {
    bearer_token(headers).is_some_and(|token| crate::auth_delegated::is_ours(&token))
}

pub(crate) async fn require_auth(
    state: &AppState,
    headers: &HeaderMap,
) -> Result<AuthContext, ApiError> {
    let token =
        bearer_token(headers).ok_or_else(|| ApiError::unauthorized("Missing bearer token"))?;

    state
        .auth
        .authenticate(&token)
        .await
        .map_err(ApiError::internal)?
        .ok_or_else(|| ApiError::unauthorized("Invalid or expired session"))
}

/// Resolves a runner service token from the Authorization header. `Ok(None)` means the header
/// carries no service token (a session token or nothing), so the caller falls back to session
/// auth. A token with the runner prefix that is unknown or revoked is a 401, never a fallback.
pub(crate) async fn runner_token_context(
    state: &AppState,
    headers: &HeaderMap,
) -> Result<Option<ServiceTokenContext>, ApiError> {
    let Some(token) = bearer_token(headers) else {
        return Ok(None);
    };
    if !token.starts_with(RUNNER_TOKEN_PREFIX) {
        return Ok(None);
    }
    let context = state
        .auth
        .authenticate_service_token(&token)
        .await
        .map_err(ApiError::internal)?;
    let Some(context) = context else {
        return Err(ApiError::unauthorized("Invalid or revoked service token"));
    };
    if context.role != "runner" {
        return Err(ApiError::unauthorized("Invalid service token role"));
    }
    Ok(Some(context))
}

/// `KEPLER_ALLOW_SIGNUP`: registration is open while the workspace has no users, so the first visit
/// can create the owner. Once a user exists it is closed unless the value says yes; `true`, `1`,
/// `yes` and `on` keep it open for additional organizations, while `false`, `0`, `no` and `off`
/// close it even before the first user.
pub(crate) fn signup_allowed(value: Option<&str>, claimed: bool) -> bool {
    match value.map(|v| v.trim().to_ascii_lowercase()).as_deref() {
        Some("false" | "0" | "no" | "off") => false,
        Some("true" | "1" | "yes" | "on") => true,
        _ => !claimed,
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/auth/register",
    tag = "auth",
    request_body = RegisterPayload,
    responses(
        (status = 201, description = "User registered", body = AuthResponse),
        (status = 403, description = "Registration is closed (workspace has an owner, or KEPLER_ALLOW_SIGNUP=false)", body = ApiError),
        (status = 422, description = "Validation error", body = ApiError)
    )
)]
pub async fn register(
    State(state): State<AppState>,
    Json(payload): Json<RegisterPayload>,
) -> Result<(StatusCode, Json<AuthResponse>), ApiError> {
    let claimed = state.auth.user_count().await.map_err(ApiError::internal)? > 0;
    if !signup_allowed(
        std::env::var("KEPLER_ALLOW_SIGNUP").ok().as_deref(),
        claimed,
    ) {
        return Err(ApiError::forbidden(
            "Registration is closed on this server: the workspace already has an owner (set KEPLER_ALLOW_SIGNUP=true to allow new organizations)",
        ));
    }

    // The desktop sidecar signs in as an account in this domain without a password. Whoever
    // registered that address first would share its organization.
    if is_reserved_email(&payload.email) {
        return Err(ApiError::validation("This email domain is reserved"));
    }

    let (user, organization) = state
        .auth
        .register(&payload.email, &payload.password)
        .await
        .map_err(ApiError::from_store_error)?;

    let token = state
        .auth
        .login(&payload.email, &payload.password)
        .await
        .map_err(ApiError::internal)?;

    let context = crate::auth::AuthContext {
        user,
        organization: organization.clone(),
        role: Role::Owner,
        agent: false,
    };
    let public = public_user_or_fallback(&state, &context).await?;

    Ok((
        StatusCode::CREATED,
        Json(AuthResponse {
            user: public,
            organization,
            role: Role::Owner.as_str().to_string(),
            token,
        }),
    ))
}

#[utoipa::path(
    post,
    path = "/api/v1/auth/login",
    tag = "auth",
    request_body = LoginPayload,
    responses(
        (status = 200, description = "Session created", body = AuthResponse),
        (status = 401, description = "Invalid credentials", body = ApiError)
    )
)]
pub async fn login(
    State(state): State<AppState>,
    Json(payload): Json<LoginPayload>,
) -> Result<Json<AuthResponse>, ApiError> {
    let token = state
        .auth
        .login(&payload.email, &payload.password)
        .await
        .map_err(|_| ApiError::unauthorized("Invalid credentials"))?;

    let context = state
        .auth
        .authenticate(&token)
        .await
        .map_err(ApiError::internal)?
        .ok_or_else(|| ApiError::unauthorized("Invalid credentials"))?;
    let public = public_user_or_fallback(&state, &context).await?;

    Ok(Json(AuthResponse {
        user: public,
        organization: context.organization,
        role: context.role.as_str().to_string(),
        token,
    }))
}

#[utoipa::path(
    post,
    path = "/api/v1/auth/logout",
    tag = "auth",
    responses(
        (status = 204, description = "Session revoked"),
        (status = 401, description = "Invalid session", body = ApiError)
    )
)]
pub async fn logout(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<StatusCode, ApiError> {
    let token =
        bearer_token(&headers).ok_or_else(|| ApiError::unauthorized("Missing bearer token"))?;

    let removed = state
        .auth
        .logout(&token)
        .await
        .map_err(ApiError::internal)?;

    // The browser's cookie may hold another session than the header (two tabs, two accounts). Signing
    // out ends it as well, so clearing the cookie never leaves a live session behind.
    let secure = super::session_cookie::over_https(&headers);
    if let Some(cookie) = super::session_cookie::cookie_token(&headers, secure) {
        if cookie != token {
            let _ = state.auth.logout(&cookie).await;
        }
    }

    if removed {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(ApiError::unauthorized("Invalid session"))
    }
}

#[utoipa::path(
    get,
    path = "/api/v1/auth/me",
    tag = "auth",
    responses(
        (status = 200, description = "Current user", body = CurrentUserResponse),
        (status = 401, description = "Unauthorized", body = ApiError)
    )
)]
pub async fn me(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<CurrentUserResponse>, ApiError> {
    let context = require_auth(&state, &headers).await?;
    let user = public_user_or_fallback(&state, &context).await?;

    Ok(Json(CurrentUserResponse {
        user,
        organization: context.organization,
        role: context.role.as_str().to_string(),
        teams: Vec::new(),
    }))
}

#[utoipa::path(
    post,
    path = "/api/v1/auth/session",
    tag = "auth",
    responses(
        (status = 200, description = "The signed-in session, so a reloaded page can carry on", body = AuthResponse),
        (status = 401, description = "No valid session", body = ApiError)
    )
)]
/// A reloaded browser page asks who it is signed in as. The session cookie has already been turned
/// into a bearer header by the cookie layer, so this answers exactly like the sign-in did.
pub async fn restore_session(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<AuthResponse>, ApiError> {
    let context = require_auth(&state, &headers).await?;
    let token =
        bearer_token(&headers).ok_or_else(|| ApiError::unauthorized("Missing bearer token"))?;
    let user = public_user_or_fallback(&state, &context).await?;
    Ok(Json(AuthResponse {
        user,
        organization: context.organization,
        role: context.role.as_str().to_string(),
        token,
    }))
}

/// The Command Center's public user for a resolved session, with a context-only fallback
/// for the brief moment between membership creation and the identity row being readable.
async fn public_user_or_fallback(
    state: &AppState,
    context: &AuthContext,
) -> Result<PublicUser, ApiError> {
    match state
        .auth
        .public_user(context.user.id)
        .await
        .map_err(ApiError::internal)?
    {
        Some(user) => Ok(user),
        None => Ok(PublicUser {
            id: context.user.id,
            organization_id: context.organization.id,
            email: context.user.email.clone(),
            name: String::new(),
            role: context.role.as_str().to_string(),
            team_ids: Vec::new(),
            status: "active".to_string(),
            created_at: context.user.created_at,
            created_at_camel: context.user.created_at,
            last_login_at: None,
        }),
    }
}

/// The moved Command Center auth routes answer in the Node error shape (`{ "error": … }`),
/// which is what its client reads.
pub(crate) fn node_error(status: StatusCode, message: impl Into<String>) -> Response {
    (status, Json(json!({ "error": message.into() }))).into_response()
}

async fn require_manager(state: &AppState, headers: &HeaderMap) -> Result<AuthContext, Response> {
    let context = require_auth(state, headers)
        .await
        .map_err(|_| node_error(StatusCode::UNAUTHORIZED, "Authentication required"))?;
    if !context.role.can_manage_members() {
        return Err(node_error(
            StatusCode::FORBIDDEN,
            "Insufficient role permissions (governance:write required)",
        ));
    }
    Ok(context)
}

#[utoipa::path(
    post,
    path = "/api/v1/desktop/session",
    tag = "auth",
    responses(
        (status = 200, description = "Desktop sidecar session created", body = AuthResponse),
        (status = 403, description = "Invalid desktop credential", body = ApiError)
    )
)]
pub async fn desktop_session(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<AuthResponse>, ApiError> {
    let expected = std::env::var("KEPLER_DESKTOP_CREDENTIAL").ok();
    let provided = headers
        .get("x-kepler-desktop-credential")
        .or_else(|| headers.get("x-vdo-desktop"))
        .and_then(|value| value.to_str().ok());

    match (expected.as_deref(), provided) {
        (Some(exp), Some(prov)) if !exp.is_empty() && credentials_match(exp, prov) => {}
        _ => return Err(ApiError::forbidden("Invalid desktop sidecar credential")),
    }

    let (context, token) = state
        .auth
        .issue_desktop_session()
        .await
        .map_err(ApiError::internal)?;
    let public = public_user_or_fallback(&state, &context).await?;

    Ok(Json(AuthResponse {
        user: public,
        organization: context.organization,
        role: context.role.as_str().to_string(),
        token,
    }))
}

#[derive(Debug, Serialize, ToSchema)]
pub struct NodeErrorBody {
    pub error: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct OidcProviderPublic {
    pub id: String,
    pub label: String,
    pub configured: bool,
    #[serde(rename = "issuerUrl", skip_serializing_if = "Option::is_none")]
    pub issuer_url: Option<String>,
    #[serde(rename = "clientId", skip_serializing_if = "Option::is_none")]
    pub client_id: Option<String>,
}

fn oidc_providers() -> Vec<OidcProviderPublic> {
    let env = |name: &str| std::env::var(name).ok().filter(|v| !v.trim().is_empty());
    let github = (
        env("KEPLER_GITHUB_CLIENT_ID").or_else(|| env("OIDC_GITHUB_CLIENT_ID")),
        env("KEPLER_GITHUB_CLIENT_SECRET").or_else(|| env("OIDC_GITHUB_CLIENT_SECRET")),
    );
    let google = (
        env("OIDC_GOOGLE_CLIENT_ID"),
        env("OIDC_GOOGLE_CLIENT_SECRET"),
    );
    let okta_issuer = env("OIDC_OKTA_ISSUER_URL");
    let okta = (env("OIDC_OKTA_CLIENT_ID"), env("OIDC_OKTA_CLIENT_SECRET"));
    vec![
        OidcProviderPublic {
            id: "github".to_string(),
            label: "GitHub".to_string(),
            configured: github.0.is_some() && github.1.is_some(),
            issuer_url: Some("https://github.com/login/oauth".to_string()),
            client_id: github.0,
        },
        OidcProviderPublic {
            id: "google".to_string(),
            label: "Google".to_string(),
            configured: google.0.is_some() && google.1.is_some(),
            issuer_url: Some("https://accounts.google.com".to_string()),
            client_id: google.0,
        },
        OidcProviderPublic {
            id: "okta".to_string(),
            label: "Okta Enterprise OIDC".to_string(),
            configured: okta_issuer.is_some() && okta.0.is_some() && okta.1.is_some(),
            issuer_url: okta_issuer,
            client_id: okta.0,
        },
    ]
}

#[derive(Debug, Serialize, ToSchema)]
pub struct AuthStatusResponse {
    pub claimed: bool,
    #[serde(rename = "passcodeEnabled")]
    pub passcode_enabled: bool,
    #[serde(rename = "erosConfigured")]
    pub eros_configured: bool,
    #[serde(rename = "ephemeralEncryptionKey")]
    pub ephemeral_encryption_key: bool,
    #[serde(rename = "oidcProviders")]
    pub oidc_providers: Vec<OidcProviderPublic>,
    /// False when registration is closed (workspace claimed, or KEPLER_ALLOW_SIGNUP=false), so a
    /// client can hide the form.
    #[serde(rename = "signupOpen")]
    pub signup_open: bool,
}

#[utoipa::path(
    get,
    path = "/api/v1/auth/status",
    tag = "auth",
    responses(
        (status = 200, description = "Workspace auth status", body = AuthStatusResponse)
    )
)]
pub async fn status(State(state): State<AppState>) -> Result<Json<AuthStatusResponse>, ApiError> {
    let claimed = state.auth.user_count().await.map_err(ApiError::internal)? > 0;
    let mut oidc_providers = oidc_providers();
    if state.google_auth.enabled() {
        if let Some(google) = oidc_providers
            .iter_mut()
            .find(|provider| provider.id == "google")
        {
            google.configured = true;
        }
    }
    Ok(Json(AuthStatusResponse {
        claimed,
        passcode_enabled: std::env::var("AUTCIR_ADMIN_PASSCODE")
            .is_ok_and(|value| !value.trim().is_empty()),
        eros_configured: false,
        ephemeral_encryption_key: crate::store_core::secrets::is_using_ephemeral_encryption_key(),
        oidc_providers,
        signup_open: signup_allowed(
            std::env::var("KEPLER_ALLOW_SIGNUP").ok().as_deref(),
            claimed,
        ),
    }))
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct ClaimPayload {
    pub email: String,
    pub name: String,
    pub password: String,
    #[serde(rename = "organizationName", default)]
    pub organization_name: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ClaimResponse {
    pub token: String,
    #[serde(rename = "expiresAt")]
    pub expires_at: DateTime<Utc>,
    pub user: PublicUser,
}

#[utoipa::path(
    post,
    path = "/api/v1/auth/claim",
    tag = "auth",
    request_body = ClaimPayload,
    responses(
        (status = 201, description = "Workspace claimed by its first owner", body = ClaimResponse),
        (status = 400, description = "Validation error", body = NodeErrorBody),
        (status = 409, description = "Workspace already initialized", body = NodeErrorBody)
    )
)]
pub async fn claim(State(state): State<AppState>, Json(payload): Json<ClaimPayload>) -> Response {
    let email = payload.email.trim().to_lowercase();
    if email.is_empty() || !email.contains('@') {
        return node_error(StatusCode::BAD_REQUEST, "Valid work email is required");
    }
    if payload.name.trim().len() < 2 {
        return node_error(
            StatusCode::BAD_REQUEST,
            "Full name must be at least 2 characters",
        );
    }
    if payload.password.len() < 10 {
        return node_error(
            StatusCode::BAD_REQUEST,
            "Password must be at least 10 characters",
        );
    }
    match state
        .auth
        .claim(
            &email,
            &payload.name,
            &payload.password,
            payload.organization_name.as_deref().unwrap_or(""),
        )
        .await
    {
        Ok(Ok((context, token, expires_at))) => {
            match public_user_or_fallback(&state, &context).await {
                Ok(user) => (
                    StatusCode::CREATED,
                    Json(ClaimResponse {
                        token,
                        expires_at,
                        user,
                    }),
                )
                    .into_response(),
                Err(error) => error.into_response(),
            }
        }
        Ok(Err(ClaimError::AlreadyInitialized)) => node_error(
            StatusCode::CONFLICT,
            "Workspace has already been initialized. Sign in with your account.",
        ),
        Err(error) => ApiError::internal(error).into_response(),
    }
}

#[derive(Clone)]
struct OidcStateEntry {
    provider: String,
    return_to: String,
    created: Instant,
    /// The same value sits in a cookie of the browser that started the sign-in, so only that browser
    /// can finish it. Every sign-in has one: a link that starts a flow elsewhere and hands over its
    /// result would otherwise sign a person into someone else's account.
    nonce: String,
}

#[derive(Clone)]
struct OidcLoginCode {
    token: String,
    expires_at: Instant,
    nonce: String,
}

static OIDC_STATES: OnceLock<Mutex<HashMap<String, OidcStateEntry>>> = OnceLock::new();
static OIDC_LOGIN_CODES: OnceLock<Mutex<HashMap<String, OidcLoginCode>>> = OnceLock::new();

fn oidc_states() -> &'static Mutex<HashMap<String, OidcStateEntry>> {
    OIDC_STATES.get_or_init(|| Mutex::new(HashMap::new()))
}

fn oidc_login_codes() -> &'static Mutex<HashMap<String, OidcLoginCode>> {
    OIDC_LOGIN_CODES.get_or_init(|| Mutex::new(HashMap::new()))
}

/// The cookie that ties an OIDC sign-in to the browser that began it. It is sent back on the
/// provider's redirect (a top-level navigation, so `Lax`), and it lives only as long as the code does.
/// Without it, a link carrying someone else's code would sign a person into someone else's account.
const OIDC_NONCE_COOKIE: &str = "kepler_oidc";
const OIDC_NONCE_COOKIE_SECURE: &str = "__Host-kepler_oidc";

fn oidc_nonce_cookie_name(secure: bool) -> &'static str {
    if secure {
        OIDC_NONCE_COOKIE_SECURE
    } else {
        OIDC_NONCE_COOKIE
    }
}

fn oidc_nonce_cookie(nonce: &str, secure: bool) -> HeaderValue {
    HeaderValue::from_str(&format!(
        "{}={nonce}; HttpOnly; SameSite=Lax; Path=/; Max-Age=600{}",
        oidc_nonce_cookie_name(secure),
        if secure { "; Secure" } else { "" }
    ))
    .expect("a nonce of hex digits is a valid header value")
}

fn clear_oidc_nonce_cookie(secure: bool) -> HeaderValue {
    HeaderValue::from_str(&format!(
        "{}=; HttpOnly; SameSite=Lax; Path=/; Max-Age=0{}",
        oidc_nonce_cookie_name(secure),
        if secure { "; Secure" } else { "" }
    ))
    .expect("a fixed cookie is a valid header value")
}

/// The nonce this browser holds, when it holds exactly one.
fn oidc_nonce_of(headers: &HeaderMap) -> Option<String> {
    let secure = super::session_cookie::over_https(headers);
    super::session_cookie::named_cookie(headers, oidc_nonce_cookie_name(secure))
}

/// How many sign-ins may be waiting for their provider. The page that starts one needs no session,
/// so the table is capped: the oldest waiting entry gives way.
const MAX_OIDC_STATES: usize = 5_000;

fn remember_oidc_state(state_token: &str, entry: OidcStateEntry) {
    let mut states = oidc_states().lock().expect("oidc states lock");
    let cutoff = Instant::now() - Duration::from_secs(600);
    states.retain(|_, entry| entry.created >= cutoff);
    while states.len() >= MAX_OIDC_STATES {
        let Some(oldest) = states
            .iter()
            .min_by_key(|(_, entry)| entry.created)
            .map(|(key, _)| key.clone())
        else {
            break;
        };
        states.remove(&oldest);
    }
    states.insert(state_token.to_string(), entry);
}

#[derive(Debug, Serialize, ToSchema)]
pub struct OidcStartResponse {
    pub ok: bool,
    pub provider: String,
    #[serde(rename = "authorizationUrl")]
    pub authorization_url: String,
    pub state: String,
}

fn percent_encode(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                out.push(byte as char)
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

fn public_origin(headers: &HeaderMap) -> String {
    let secure = headers
        .get("x-forwarded-proto")
        .and_then(|value| value.to_str().ok())
        .is_some_and(|proto| proto.trim().eq_ignore_ascii_case("https"));
    let host = headers
        .get("x-forwarded-host")
        .and_then(|value| value.to_str().ok())
        .map(|value| value.split(',').next().unwrap_or(value).trim().to_string())
        .filter(|value| !value.is_empty())
        .or_else(|| {
            headers
                .get(header::HOST)
                .and_then(|value| value.to_str().ok())
                .map(str::to_string)
        })
        .unwrap_or_else(|| "localhost:3000".to_string());
    format!("{}://{host}", if secure { "https" } else { "http" })
}

fn oidc_redirect_uri(headers: &HeaderMap, provider: &str) -> String {
    format!(
        "{}/api/v1/auth/oidc/callback/{provider}",
        public_origin(headers)
    )
}

fn oidc_authorize_url(
    provider: &str,
    client_id: &str,
    headers: &HeaderMap,
    state: &str,
) -> Option<String> {
    let redirect_uri = oidc_redirect_uri(headers, provider);
    let (base, scope) = match provider {
        "github" => (
            "https://github.com/login/oauth/authorize",
            "read:user user:email",
        ),
        "google" => (
            "https://accounts.google.com/o/oauth2/v2/auth",
            "openid email profile",
        ),
        _ => return None,
    };
    Some(format!(
        "{base}?client_id={}&redirect_uri={}&response_type=code&scope={}&state={}",
        percent_encode(client_id),
        percent_encode(&redirect_uri),
        percent_encode(scope),
        percent_encode(state),
    ))
}

fn safe_return_to(value: Option<&str>) -> String {
    let value = value.unwrap_or("/app/").trim();
    let value = if value.is_empty() || value == "/app" {
        "/app/"
    } else {
        value
    };
    if value.starts_with('/')
        && !value.starts_with("//")
        && !value.contains('\\')
        && !value.chars().any(char::is_control)
    {
        value.to_string()
    } else {
        "/app/".to_string()
    }
}

fn redirect_with_query(return_to: &str, key: &str, value: &str) -> Response {
    let separator = if return_to.contains('?') { '&' } else { '?' };
    let location = format!("{return_to}{separator}{key}={}", percent_encode(value));
    let mut response = Redirect::to(&location).into_response();
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

/// Starts an OIDC sign-in and returns the authorize URL as JSON. Kept for clients that open the
/// provider in a new window; the browser flow uses `/api/v1/auth/oidc/login/{provider}`.
#[utoipa::path(
    get,
    path = "/api/v1/auth/oidc/start/{provider}",
    tag = "auth",
    params(("provider" = String, Path, description = "github, google or okta")),
    responses(
        (status = 200, description = "Authorization URL", body = OidcStartResponse),
        (status = 404, description = "Unsupported provider", body = NodeErrorBody),
        (status = 503, description = "Provider not configured", body = NodeErrorBody)
    )
)]
pub async fn oidc_start(headers: HeaderMap, Path(provider): Path<String>) -> Response {
    let providers = oidc_providers();
    let Some(found) = providers.iter().find(|p| p.id == provider) else {
        return node_error(StatusCode::NOT_FOUND, "Unsupported OIDC provider");
    };
    if !found.configured || found.client_id.is_none() {
        let upper = provider.to_uppercase();
        return node_error(
            StatusCode::SERVICE_UNAVAILABLE,
            format!(
                "{} is not configured on this server. Export OIDC_{upper}_CLIENT_ID and OIDC_{upper}_CLIENT_SECRET.",
                found.label
            ),
        );
    }
    let client_id = found
        .client_id
        .clone()
        .expect("configured provider has a client id");
    let state_token = Uuid::new_v4().simple().to_string();
    let nonce = Uuid::new_v4().simple().to_string();
    remember_oidc_state(
        &state_token,
        OidcStateEntry {
            provider: provider.clone(),
            return_to: "/app/".to_string(),
            created: Instant::now(),
            nonce: nonce.clone(),
        },
    );
    let Some(authorization_url) = oidc_authorize_url(&provider, &client_id, &headers, &state_token)
    else {
        return node_error(StatusCode::NOT_FOUND, "Unsupported OIDC provider");
    };
    let mut response = Json(OidcStartResponse {
        ok: true,
        provider,
        authorization_url,
        state: state_token,
    })
    .into_response();
    // The page that navigates to the provider is the browser that must come back.
    response.headers_mut().append(
        header::SET_COOKIE,
        oidc_nonce_cookie(&nonce, super::session_cookie::over_https(&headers)),
    );
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

#[derive(Debug, Deserialize)]
pub struct OidcLoginQuery {
    #[serde(default)]
    pub return_to: Option<String>,
}

#[utoipa::path(
    get,
    path = "/api/v1/auth/oidc/login/{provider}",
    tag = "auth",
    params(
        ("provider" = String, Path, description = "github"),
        ("return_to" = Option<String>, Query, description = "Same-origin path to return to")
    ),
    responses(
        (status = 303, description = "Redirect to the provider"),
        (status = 404, description = "Unsupported provider", body = NodeErrorBody),
        (status = 503, description = "Provider not configured", body = NodeErrorBody)
    )
)]
pub async fn oidc_login(
    headers: HeaderMap,
    Path(provider): Path<String>,
    Query(query): Query<OidcLoginQuery>,
) -> Response {
    let providers = oidc_providers();
    let Some(found) = providers.iter().find(|p| p.id == provider) else {
        return node_error(StatusCode::NOT_FOUND, "Unsupported OIDC provider");
    };
    let Some(client_id) = found.client_id.clone().filter(|_| found.configured) else {
        return node_error(
            StatusCode::SERVICE_UNAVAILABLE,
            format!("{} sign-in is not configured on this server.", found.label),
        );
    };
    let state_token = Uuid::new_v4().simple().to_string();
    let nonce = Uuid::new_v4().simple().to_string();
    let return_to = safe_return_to(query.return_to.as_deref());
    remember_oidc_state(
        &state_token,
        OidcStateEntry {
            provider: provider.clone(),
            return_to,
            created: Instant::now(),
            nonce: nonce.clone(),
        },
    );
    let Some(authorization_url) = oidc_authorize_url(&provider, &client_id, &headers, &state_token)
    else {
        return node_error(StatusCode::NOT_FOUND, "Unsupported browser login provider");
    };
    let mut response = Redirect::to(&authorization_url).into_response();
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response.headers_mut().append(
        header::SET_COOKIE,
        oidc_nonce_cookie(&nonce, super::session_cookie::over_https(&headers)),
    );
    response
}

#[derive(Debug, Deserialize)]
pub struct OidcCallbackQuery {
    #[serde(default)]
    pub code: Option<String>,
    #[serde(default)]
    pub state: Option<String>,
    #[serde(default)]
    pub error: Option<String>,
}

#[derive(Debug, Deserialize)]
struct GithubTokenResponse {
    #[serde(default)]
    access_token: Option<String>,
    #[serde(default)]
    error: Option<String>,
}

#[derive(Debug, Deserialize)]
struct GithubUserResponse {
    login: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    email: Option<String>,
}

#[derive(Debug, Deserialize)]
struct GithubEmailResponse {
    email: String,
    #[serde(default)]
    primary: bool,
    #[serde(default)]
    verified: bool,
}

async fn github_identity(
    code: &str,
    redirect_uri: &str,
) -> Result<(String, Option<String>), String> {
    let env_value = |name: &str| {
        std::env::var(name)
            .ok()
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
    };
    let client_id = env_value("KEPLER_GITHUB_CLIENT_ID")
        .or_else(|| env_value("OIDC_GITHUB_CLIENT_ID"))
        .ok_or_else(|| "GitHub sign-in is not configured".to_string())?;
    let client_secret = env_value("KEPLER_GITHUB_CLIENT_SECRET")
        .or_else(|| env_value("OIDC_GITHUB_CLIENT_SECRET"))
        .ok_or_else(|| "GitHub sign-in is not configured".to_string())?;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .user_agent("kepler-control-plane")
        .build()
        .map_err(|_| "GitHub sign-in client unavailable".to_string())?;

    let token_response = client
        .post("https://github.com/login/oauth/access_token")
        .header(reqwest::header::ACCEPT, "application/json")
        .form(&[
            ("client_id", client_id.as_str()),
            ("client_secret", client_secret.as_str()),
            ("code", code),
            ("redirect_uri", redirect_uri),
        ])
        .send()
        .await
        .map_err(|_| "GitHub did not answer the token request".to_string())?;
    if !token_response.status().is_success() {
        return Err("GitHub refused the token request".to_string());
    }
    let token_body: GithubTokenResponse = token_response
        .json()
        .await
        .map_err(|_| "GitHub returned an invalid token response".to_string())?;
    if let Some(error) = token_body.error.filter(|value| !value.is_empty()) {
        return Err(format!("GitHub sign-in failed: {error}"));
    }
    let access_token = token_body
        .access_token
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| "GitHub did not return an access token".to_string())?;

    let user_response = client
        .get("https://api.github.com/user")
        .header(reqwest::header::ACCEPT, "application/vnd.github+json")
        .bearer_auth(&access_token)
        .send()
        .await
        .map_err(|_| "GitHub did not answer the profile request".to_string())?;
    if !user_response.status().is_success() {
        return Err("GitHub refused the profile request".to_string());
    }
    let user: GithubUserResponse = user_response
        .json()
        .await
        .map_err(|_| "GitHub returned an invalid profile".to_string())?;

    let mut email = None;
    if let Ok(response) = client
        .get("https://api.github.com/user/emails")
        .header(reqwest::header::ACCEPT, "application/vnd.github+json")
        .bearer_auth(&access_token)
        .send()
        .await
    {
        if response.status().is_success() {
            if let Ok(emails) = response.json::<Vec<GithubEmailResponse>>().await {
                email = emails
                    .iter()
                    .find(|item| item.primary && item.verified)
                    .or_else(|| emails.iter().find(|item| item.verified))
                    .map(|item| item.email.trim().to_string())
                    .filter(|value| value.contains('@'));
            }
        }
    }
    if email.is_none() {
        email = user
            .email
            .map(|value| value.trim().to_string())
            .filter(|value| value.contains('@'));
    }
    let Some(email) = email else {
        return Err("GitHub account has no verified email address".to_string());
    };
    let name = user
        .name
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .or(Some(user.login));
    Ok((email, name))
}

#[utoipa::path(
    get,
    path = "/api/v1/auth/oidc/callback/{provider}",
    tag = "auth",
    params(
        ("provider" = String, Path, description = "github"),
        ("code" = Option<String>, Query, description = "Provider authorization code"),
        ("state" = Option<String>, Query, description = "OAuth state token"),
        ("error" = Option<String>, Query, description = "Provider error")
    ),
    responses(
        (status = 303, description = "Redirect back to the application"),
        (status = 400, description = "Invalid OAuth callback", body = NodeErrorBody),
        (status = 404, description = "Unsupported provider", body = NodeErrorBody)
    )
)]
pub async fn oidc_callback(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(provider): Path<String>,
    Query(query): Query<OidcCallbackQuery>,
) -> Response {
    let entry = {
        let mut states = oidc_states().lock().expect("oidc states lock");
        let cutoff = Instant::now() - Duration::from_secs(600);
        states.retain(|_, entry| entry.created >= cutoff);
        query
            .state
            .as_deref()
            .and_then(|token| states.remove(token))
    };
    let Some(entry) = entry else {
        return node_error(
            StatusCode::BAD_REQUEST,
            "The sign-in request is missing, expired or already used.",
        );
    };
    if entry.provider != provider {
        return redirect_with_query(&entry.return_to, "login_error", "state_mismatch");
    }
    // The browser that comes back must be the one that left.
    if oidc_nonce_of(&headers).as_deref() != Some(entry.nonce.as_str()) {
        return redirect_with_query(&entry.return_to, "login_error", "state_mismatch");
    }
    if query.error.is_some() {
        return redirect_with_query(&entry.return_to, "login_error", "cancelled");
    }
    let Some(code) = query.code.filter(|value| !value.trim().is_empty()) else {
        return redirect_with_query(&entry.return_to, "login_error", "missing_code");
    };
    if provider != "github" {
        return node_error(
            StatusCode::NOT_FOUND,
            "This provider does not use the browser login callback",
        );
    }
    let redirect_uri = oidc_redirect_uri(&headers, &provider);
    let (email, name) = match github_identity(&code, &redirect_uri).await {
        Ok(identity) => identity,
        Err(message) => {
            tracing::warn!(%message, "GitHub sign-in failed");
            return redirect_with_query(&entry.return_to, "login_error", "github_failed");
        }
    };
    let allow_new = state.google_auth.allows_email(&email);
    match state
        .auth
        .google_sign_in(&email, name.as_deref(), allow_new)
        .await
    {
        Ok(crate::auth::GoogleSignInOutcome::Authenticated(_, token)) => {
            let login_code = Uuid::new_v4().simple().to_string();
            {
                let mut codes = oidc_login_codes().lock().expect("oidc login codes lock");
                let now = Instant::now();
                codes.retain(|_, item| item.expires_at > now);
                codes.insert(
                    login_code.clone(),
                    OidcLoginCode {
                        token,
                        expires_at: now + Duration::from_secs(120),
                        nonce: entry.nonce.clone(),
                    },
                );
            }
            redirect_with_query(&entry.return_to, "login_code", &login_code)
        }
        Ok(crate::auth::GoogleSignInOutcome::NotAllowed) => {
            redirect_with_query(&entry.return_to, "login_error", "not_allowed")
        }
        Err(error) => {
            tracing::warn!(%error, "GitHub sign-in could not create a session");
            redirect_with_query(&entry.return_to, "login_error", "github_failed")
        }
    }
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct OidcExchangePayload {
    pub code: String,
}

#[utoipa::path(
    post,
    path = "/api/v1/auth/oidc/exchange",
    tag = "auth",
    request_body = OidcExchangePayload,
    responses(
        (status = 200, description = "Session created", body = AuthResponse),
        (status = 401, description = "Invalid or expired login code", body = NodeErrorBody)
    )
)]
pub async fn oidc_exchange(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<OidcExchangePayload>,
) -> Response {
    let code = payload.code.trim();
    let item = {
        let mut codes = oidc_login_codes().lock().expect("oidc login codes lock");
        let now = Instant::now();
        codes.retain(|_, item| item.expires_at > now);
        if code.is_empty() {
            None
        } else {
            codes.remove(code)
        }
    };
    let Some(item) = item.filter(|item| item.expires_at > Instant::now()) else {
        return node_error(StatusCode::UNAUTHORIZED, "Invalid or expired login code");
    };
    // A code that was begun in a browser is spent only by that browser. A link that carries someone
    // else's code lands here without the cookie and gets nothing.
    if oidc_nonce_of(&headers).as_deref() != Some(item.nonce.as_str()) {
        return node_error(StatusCode::UNAUTHORIZED, "Invalid or expired login code");
    }
    let context = match state.auth.authenticate(&item.token).await {
        Ok(Some(context)) => context,
        Ok(None) => return node_error(StatusCode::UNAUTHORIZED, "Invalid or expired session"),
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let user = match public_user_or_fallback(&state, &context).await {
        Ok(user) => user,
        Err(error) => return error.into_response(),
    };
    let secure = super::session_cookie::over_https(&headers);
    let session_cookie = super::session_cookie::set_cookie(&item.token, secure);
    let mut response = Json(AuthResponse {
        user,
        organization: context.organization,
        role: context.role.as_str().to_string(),
        token: item.token,
    })
    .into_response();
    // The browser proved it began the sign-in, so it keeps the session across a reload.
    {
        let headers = response.headers_mut();
        headers.append(header::SET_COOKIE, session_cookie);
        headers.append(header::SET_COOKIE, clear_oidc_nonce_cookie(secure));
        headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    }
    response
}

#[derive(Debug, Serialize, ToSchema)]
pub struct InviteListResponse {
    pub invites: Vec<TeamInvite>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct CreateInvitePayload {
    pub email: String,
    pub role: String,
    #[serde(default, alias = "ttlHours")]
    pub expires_in_hours: Option<i64>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct CreateInviteResponse {
    pub invite: TeamInvite,
    #[serde(rename = "inviteToken")]
    pub invite_token: String,
}

#[utoipa::path(
    get,
    path = "/api/v1/auth/invites",
    tag = "auth",
    responses(
        (status = 200, description = "Team invites", body = InviteListResponse),
        (status = 401, description = "Authentication required", body = NodeErrorBody),
        (status = 403, description = "Insufficient permissions", body = NodeErrorBody)
    )
)]
pub async fn list_invites(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let context = match require_manager(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    match state.auth.list_invites(context.organization.id).await {
        Ok(invites) => Json(InviteListResponse { invites }).into_response(),
        Err(error) => ApiError::internal(error).into_response(),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/auth/invites",
    tag = "auth",
    request_body = CreateInvitePayload,
    responses(
        (status = 201, description = "Invite created", body = CreateInviteResponse),
        (status = 400, description = "Validation error", body = NodeErrorBody),
        (status = 401, description = "Authentication required", body = NodeErrorBody),
        (status = 403, description = "Insufficient permissions", body = NodeErrorBody),
        (status = 409, description = "Email already exists", body = NodeErrorBody)
    )
)]
pub async fn create_invite(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<CreateInvitePayload>,
) -> Response {
    let context = match require_manager(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    let email = payload.email.trim().to_lowercase();
    if email.is_empty() || !email.contains('@') {
        return node_error(StatusCode::BAD_REQUEST, "Valid work email is required");
    }
    let role = match payload.role.as_str() {
        "admin" => Role::Admin,
        "member" => Role::Member,
        "viewer" => Role::Viewer,
        _ => {
            return node_error(
                StatusCode::BAD_REQUEST,
                "Valid non-owner role is required for team invites",
            )
        }
    };
    let existing: Option<Uuid> = match sqlx::query_scalar("SELECT id FROM users WHERE email = $1")
        .bind(&email)
        .fetch_optional(&state.db)
        .await
    {
        Ok(existing) => existing,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    if existing.is_some() {
        return node_error(
            StatusCode::CONFLICT,
            "User with this email already exists in the workspace",
        );
    }
    let ttl_hours = payload.expires_in_hours.unwrap_or(72).clamp(1, 168);
    match state
        .auth
        .create_invite(
            context.organization.id,
            context.user.id,
            &context.user.email,
            &email,
            role,
            ttl_hours,
        )
        .await
    {
        Ok((invite, invite_token)) => (
            StatusCode::CREATED,
            Json(CreateInviteResponse {
                invite,
                invite_token,
            }),
        )
            .into_response(),
        Err(error) => ApiError::internal(error).into_response(),
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct OkResponse {
    pub ok: bool,
}

#[utoipa::path(
    delete,
    path = "/api/v1/auth/invites/{invite_id}",
    tag = "auth",
    params(("invite_id" = String, Path, description = "Invite identifier")),
    responses(
        (status = 200, description = "Invite revoked", body = OkResponse),
        (status = 401, description = "Authentication required", body = NodeErrorBody),
        (status = 403, description = "Insufficient permissions", body = NodeErrorBody),
        (status = 404, description = "Invite not found", body = NodeErrorBody)
    )
)]
pub async fn revoke_invite(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(invite_id): Path<String>,
) -> Response {
    let context = match require_manager(&state, &headers).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    let Ok(invite_uuid) = invite_id.parse::<Uuid>() else {
        return node_error(StatusCode::NOT_FOUND, "Invite not found");
    };
    match state
        .auth
        .revoke_invite(context.organization.id, invite_uuid)
        .await
    {
        Ok(true) => Json(OkResponse { ok: true }).into_response(),
        Ok(false) => node_error(StatusCode::NOT_FOUND, "Invite not found"),
        Err(error) => ApiError::internal(error).into_response(),
    }
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct CreateServiceTokenPayload {
    pub name: String,
    /// `runner`, or `agent` for the agents of a machine on the Roadmap.
    #[serde(default = "default_service_token_role")]
    pub role: String,
}

fn default_service_token_role() -> String {
    "runner".to_string()
}

#[derive(Debug, Serialize, ToSchema)]
pub struct CreateServiceTokenResponse {
    pub service_token: ServiceToken,
    /// The only time the raw token is returned; the server stores its SHA-256 hash.
    pub token: String,
}

async fn require_token_manager(
    state: &AppState,
    headers: &HeaderMap,
) -> Result<AuthContext, ApiError> {
    let context = require_auth(state, headers).await?;
    if !context.role.can_manage_members() {
        return Err(ApiError::forbidden(
            "Owner or admin role required to manage service tokens",
        ));
    }
    Ok(context)
}

#[utoipa::path(
    get,
    path = "/api/v1/auth/service-tokens",
    tag = "auth",
    responses(
        (status = 200, description = "Service tokens of the caller's organization", body = Vec<ServiceToken>),
        (status = 401, description = "Authentication required", body = ApiError),
        (status = 403, description = "Insufficient permissions", body = ApiError)
    )
)]
pub async fn list_service_tokens(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Vec<ServiceToken>>, ApiError> {
    let context = require_token_manager(&state, &headers).await?;
    let tokens = state
        .auth
        .list_service_tokens(context.organization.id)
        .await
        .map_err(ApiError::internal)?;
    Ok(Json(tokens))
}

#[utoipa::path(
    post,
    path = "/api/v1/auth/service-tokens",
    tag = "auth",
    request_body = CreateServiceTokenPayload,
    responses(
        (status = 201, description = "Service token created; the raw token is returned once", body = CreateServiceTokenResponse),
        (status = 401, description = "Authentication required", body = ApiError),
        (status = 403, description = "Insufficient permissions", body = ApiError),
        (status = 422, description = "Validation error", body = ApiError)
    )
)]
pub async fn create_service_token(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<CreateServiceTokenPayload>,
) -> Result<(StatusCode, Json<CreateServiceTokenResponse>), ApiError> {
    let context = require_token_manager(&state, &headers).await?;
    let name = payload.name.trim();
    if name.is_empty() || name.len() > 120 {
        return Err(ApiError::validation(
            "Token name is required and must be at most 120 characters",
        ));
    }
    if !matches!(payload.role.as_str(), "runner" | "agent") {
        return Err(ApiError::validation(
            "Service token role must be runner or agent",
        ));
    }
    // The name of an agent token is the machine its agents are on, and it is shown as theirs.
    if payload.role == "agent" && !crate::roadmap::machine_name(name) {
        return Err(ApiError::validation(
            "An agent token has the name of its machine: small letters, digits, dots and dashes, not kepler",
        ));
    }
    let (service_token, token) = state
        .auth
        .create_service_token(
            context.organization.id,
            context.user.id,
            name,
            &payload.role,
        )
        .await
        .map_err(ApiError::internal)?;
    Ok((
        StatusCode::CREATED,
        Json(CreateServiceTokenResponse {
            service_token,
            token,
        }),
    ))
}

#[utoipa::path(
    delete,
    path = "/api/v1/auth/service-tokens/{token_id}",
    tag = "auth",
    params(("token_id" = Uuid, Path, description = "Service token identifier")),
    responses(
        (status = 204, description = "Service token revoked"),
        (status = 401, description = "Authentication required", body = ApiError),
        (status = 403, description = "Insufficient permissions", body = ApiError),
        (status = 404, description = "Service token not found", body = ApiError)
    )
)]
pub async fn revoke_service_token(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(token_id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    let context = require_token_manager(&state, &headers).await?;
    let revoked = state
        .auth
        .revoke_service_token(context.organization.id, token_id)
        .await
        .map_err(ApiError::internal)?;
    if revoked {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(ApiError::not_found("Service token not found"))
    }
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct AcceptInvitePayload {
    #[serde(default, rename = "inviteToken", alias = "invite_token")]
    pub invite_token: Option<String>,
    #[serde(default)]
    pub token: Option<String>,
    pub name: String,
    pub password: String,
}

#[utoipa::path(
    post,
    path = "/api/v1/auth/accept-invite",
    tag = "auth",
    request_body = AcceptInvitePayload,
    responses(
        (status = 201, description = "Invite accepted, account created", body = ClaimResponse),
        (status = 400, description = "Validation error", body = NodeErrorBody),
        (status = 404, description = "Invalid invite token", body = NodeErrorBody),
        (status = 409, description = "Email already exists", body = NodeErrorBody),
        (status = 410, description = "Invite expired", body = NodeErrorBody)
    )
)]
pub async fn accept_invite(
    State(state): State<AppState>,
    Json(payload): Json<AcceptInvitePayload>,
) -> Response {
    let token = payload
        .invite_token
        .filter(|value| !value.is_empty())
        .or(payload.token);
    let token =
        match token {
            Some(token) => token,
            None => return node_error(
                StatusCode::BAD_REQUEST,
                "Invite token, full name (min 2 chars), and password (min 10 chars) are required",
            ),
        };
    if payload.name.trim().len() < 2 || payload.password.len() < 10 {
        return node_error(
            StatusCode::BAD_REQUEST,
            "Invite token, full name (min 2 chars), and password (min 10 chars) are required",
        );
    }
    match state
        .auth
        .accept_invite(&token, &payload.name, &payload.password)
        .await
    {
        Ok(Ok((context, session_token, expires_at))) => {
            match public_user_or_fallback(&state, &context).await {
                Ok(user) => (
                    StatusCode::CREATED,
                    Json(ClaimResponse {
                        token: session_token,
                        expires_at,
                        user,
                    }),
                )
                    .into_response(),
                Err(error) => error.into_response(),
            }
        }
        Ok(Err(InviteError::Invalid)) => node_error(
            StatusCode::NOT_FOUND,
            "Invite token is invalid or has already been used",
        ),
        Ok(Err(InviteError::Expired)) => node_error(
            StatusCode::GONE,
            "Invite token has expired. Request a new invite from your workspace admin.",
        ),
        Ok(Err(InviteError::EmailExists)) => node_error(
            StatusCode::CONFLICT,
            "An account with this email already exists. Sign in instead.",
        ),
        Err(error) => ApiError::internal(error).into_response(),
    }
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct GoogleSignInPayload {
    #[serde(rename = "idToken", alias = "id_token")]
    pub id_token: String,
}

#[utoipa::path(
    get,
    path = "/api/v1/auth/google/config",
    tag = "auth",
    responses(
        (status = 200, description = "Public Google sign-in config", body = crate::google_auth::GoogleConfigResponse),
        (status = 404, description = "Google sign-in is disabled", body = NodeErrorBody)
    )
)]
pub async fn google_config(State(state): State<AppState>) -> Response {
    if !state.google_auth.enabled() {
        return node_error(StatusCode::NOT_FOUND, "Google sign-in is not configured");
    }
    let mut response = Json(state.google_auth.config()).into_response();
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("public, max-age=300"),
    );
    response
}

#[utoipa::path(
    post,
    path = "/api/v1/auth/google",
    tag = "auth",
    request_body = GoogleSignInPayload,
    responses(
        (status = 200, description = "Google session created", body = AuthResponse),
        (status = 401, description = "Invalid Google token", body = NodeErrorBody),
        (status = 403, description = "Email not allowed", body = NodeErrorBody),
        (status = 404, description = "Google sign-in is disabled", body = NodeErrorBody),
        (status = 422, description = "Validation error", body = NodeErrorBody)
    )
)]
pub async fn google_sign_in(
    State(state): State<AppState>,
    Json(payload): Json<GoogleSignInPayload>,
) -> Response {
    if !state.google_auth.enabled() {
        return node_error(StatusCode::NOT_FOUND, "Google sign-in is not configured");
    }
    let identity = match state.google_auth.verify_token(&payload.id_token).await {
        Ok(identity) => identity,
        Err(crate::google_auth::GoogleAuthError::Invalid(_)) => {
            return node_error(StatusCode::UNAUTHORIZED, "Invalid Google token");
        }
        Err(crate::google_auth::GoogleAuthError::Upstream(_)) => {
            return node_error(
                StatusCode::SERVICE_UNAVAILABLE,
                "Google public keys are unavailable",
            );
        }
    };
    let allow_new = state.google_auth.allows_email(&identity.email);
    match state
        .auth
        .google_sign_in(&identity.email, identity.name.as_deref(), allow_new)
        .await
    {
        Ok(crate::auth::GoogleSignInOutcome::Authenticated(context, token)) => {
            let user = match public_user_or_fallback(&state, &context).await {
                Ok(user) => user,
                Err(error) => return error.into_response(),
            };
            Json(AuthResponse {
                user,
                organization: context.organization,
                role: context.role.as_str().to_string(),
                token,
            })
            .into_response()
        }
        Ok(crate::auth::GoogleSignInOutcome::NotAllowed) => node_error(
            StatusCode::FORBIDDEN,
            "This Google account is not allowed for this workspace",
        ),
        Err(error) => ApiError::from_store_error(error).into_response(),
    }
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/auth/register", post(register))
        .route("/api/v1/auth/login", post(login))
        .route("/api/v1/auth/logout", post(logout))
        .route("/api/v1/auth/me", get(me))
        .route("/api/v1/auth/session", post(restore_session))
        .route("/api/v1/auth/status", get(status))
        .route("/api/v1/auth/claim", post(claim))
        .route("/api/v1/auth/google", post(google_sign_in))
        .route("/api/v1/auth/google/config", get(google_config))
        .route("/api/v1/auth/oidc/start/{provider}", get(oidc_start))
        .route("/api/v1/auth/oidc/login/{provider}", get(oidc_login))
        .route("/api/v1/auth/oidc/callback/{provider}", get(oidc_callback))
        .route("/api/v1/auth/oidc/exchange", post(oidc_exchange))
        .route(
            "/api/v1/auth/invites",
            get(list_invites).post(create_invite),
        )
        .route("/api/v1/auth/invites/{invite_id}", delete(revoke_invite))
        .route("/api/v1/auth/accept-invite", post(accept_invite))
        .route("/api/v1/desktop/session", post(desktop_session))
        .route(
            "/api/v1/auth/service-tokens",
            get(list_service_tokens).post(create_service_token),
        )
        .route(
            "/api/v1/auth/service-tokens/{token_id}",
            delete(revoke_service_token),
        )
}

fn is_reserved_email(email: &str) -> bool {
    email.trim().to_lowercase().ends_with("@kepler.local")
}

/// Compares the desktop credential without leaking where it differs.
///
/// Both sides are hashed first: the digests have a fixed length, so the loop runs the same number of
/// times whatever the caller sent, and a shorter or longer header cannot short-circuit the compare.
/// The caller still has to reject an empty credential; this only makes the equality silent.
fn credentials_match(expected: &str, provided: &str) -> bool {
    use sha2::{Digest, Sha256};
    let expected = Sha256::digest(expected.as_bytes());
    let provided = Sha256::digest(provided.as_bytes());
    let mut difference = 0u8;
    for (left, right) in expected.iter().zip(provided.iter()) {
        difference |= left ^ right;
    }
    difference == 0
}

#[cfg(test)]
mod tests {
    use super::credentials_match;

    #[test]
    fn the_desktop_credential_is_compared_by_value_not_by_length() {
        assert!(credentials_match("kepler-credential", "kepler-credential"));
        assert!(!credentials_match("kepler-credential", "kepler-credentiaX"));
        assert!(!credentials_match("kepler-credential", "kepler"));
        assert!(!credentials_match("kepler", "kepler-credential"));
        assert!(!credentials_match("", "kepler"));
    }
}

#[cfg(test)]
mod signup_tests {
    use super::signup_allowed;

    #[test]
    fn registration_is_open_until_the_first_owner_and_explicit_settings_win() {
        assert!(signup_allowed(None, false));
        assert!(signup_allowed(Some(""), false));
        assert!(signup_allowed(Some("true"), false));
        assert!(!signup_allowed(None, true));
        assert!(!signup_allowed(Some(""), true));
        assert!(signup_allowed(Some("true"), true));
        assert!(signup_allowed(Some(" 1 "), true));
        for closed in ["false", "FALSE", " 0 ", "no", "Off"] {
            assert!(!signup_allowed(Some(closed), false), "{closed}");
            assert!(!signup_allowed(Some(closed), true), "{closed}");
        }
    }
}

#[cfg(test)]
mod return_to_tests {
    use super::{redirect_with_query, safe_return_to};
    use axum::http::{header, StatusCode};

    #[test]
    fn return_to_stays_on_the_same_origin_and_app_path() {
        assert_eq!(safe_return_to(None), "/app/");
        assert_eq!(safe_return_to(Some("/app/")), "/app/");
        assert_eq!(safe_return_to(Some("/app")), "/app/");
        assert_eq!(safe_return_to(Some("/app/doc?x=1")), "/app/doc?x=1");
        for bad in [
            "https://evil.example/",
            "//evil.example/",
            "/\\evil",
            "/app\nInjected",
            "",
        ] {
            assert_eq!(safe_return_to(Some(bad)), "/app/", "{bad:?}");
        }
    }

    #[test]
    fn redirect_with_query_keeps_existing_query_and_encodes_values() {
        let response = redirect_with_query("/app/?tab=login", "login_code", "a/b&c");
        assert_eq!(response.status(), StatusCode::SEE_OTHER);
        let location = response.headers().get(header::LOCATION).expect("location");
        assert_eq!(location, "/app/?tab=login&login_code=a%2Fb%26c");
    }
}

#[cfg(test)]
mod oidc_nonce_tests {
    use super::*;

    fn headers_with(cookie: &str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(
            header::COOKIE,
            HeaderValue::from_str(cookie).expect("cookie"),
        );
        headers
    }

    #[test]
    fn the_nonce_cookie_cannot_be_read_by_scripts_and_travels_on_the_provider_redirect() {
        let value = oidc_nonce_cookie("abc123", false);
        let text = value.to_str().expect("text");
        assert!(text.starts_with("kepler_oidc=abc123;"), "{text}");
        for part in ["HttpOnly", "SameSite=Lax", "Path=/", "Max-Age=600"] {
            assert!(text.contains(part), "{part} in {text}");
        }
        assert!(!text.contains("Secure"));
        let secure = oidc_nonce_cookie("abc123", true);
        let text = secure.to_str().expect("text");
        assert!(text.starts_with("__Host-kepler_oidc=abc123;"), "{text}");
        assert!(text.contains("; Secure"));
    }

    #[test]
    fn two_nonce_cookies_mean_none() {
        assert_eq!(
            oidc_nonce_of(&headers_with("kepler_oidc=abc")).as_deref(),
            Some("abc")
        );
        assert_eq!(
            oidc_nonce_of(&headers_with("kepler_oidc=abc; kepler_oidc=def")),
            None
        );
        assert_eq!(oidc_nonce_of(&headers_with("theme=dark")), None);
    }

    /// The exchange runs through the real router. It needs PostgreSQL, like the other database cases.
    #[tokio::test]
    async fn a_code_begun_in_a_browser_is_spent_only_by_that_browser() {
        let Ok(url) = std::env::var("KEPLER_TEST_DATABASE_URL") else {
            eprintln!("KEPLER_TEST_DATABASE_URL is unset: skipping the OIDC exchange case");
            return;
        };
        let state = crate::state::AppState::new(&url).await.expect("database");
        let email = format!("oidc-{}@example.invalid", Uuid::new_v4());
        state
            .auth
            .register(&email, "kepler-test-pass")
            .await
            .expect("register");
        let token = state
            .auth
            .login(&email, "kepler-test-pass")
            .await
            .expect("login");
        let router = crate::api::router(state.clone()).with_state(state);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let base = format!("http://{}", listener.local_addr().expect("address"));
        tokio::spawn(async move { axum::serve(listener, router).await.expect("serve") });

        let mint = |code: &str, nonce: &str| {
            oidc_login_codes().lock().expect("codes").insert(
                code.to_string(),
                OidcLoginCode {
                    token: token.clone(),
                    expires_at: Instant::now() + Duration::from_secs(60),
                    nonce: nonce.to_string(),
                },
            );
        };
        let exchange = |code: &str, cookie: Option<&str>| {
            let mut request = reqwest::Client::new()
                .post(format!("{base}/api/v1/auth/oidc/exchange"))
                .json(&json!({ "code": code }));
            if let Some(cookie) = cookie {
                request = request.header("cookie", cookie);
            }
            request.send()
        };
        let cookies = |response: &reqwest::Response| -> Vec<String> {
            response
                .headers()
                .get_all("set-cookie")
                .iter()
                .filter_map(|value| value.to_str().ok().map(str::to_string))
                .collect()
        };
        let tag = Uuid::new_v4().simple().to_string();

        // A link that carries someone else's code: no cookie, no session, and the code is spent.
        let stolen = format!("stolen-{tag}");
        mint(&stolen, "noncea");
        let response = exchange(&stolen, None).await.expect("exchange");
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        assert!(cookies(&response).is_empty());
        let again = exchange(&stolen, Some("kepler_oidc=noncea"))
            .await
            .expect("exchange");
        assert_eq!(again.status(), StatusCode::UNAUTHORIZED, "the code is gone");

        // Another browser's cookie does not do either.
        let wrong = format!("wrong-{tag}");
        mint(&wrong, "noncea");
        let response = exchange(&wrong, Some("kepler_oidc=nonceb"))
            .await
            .expect("exchange");
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);

        // The browser that began the sign-in gets the session and the cookie that keeps it.
        let own = format!("own-{tag}");
        mint(&own, "noncea");
        let response = exchange(&own, Some("kepler_oidc=noncea"))
            .await
            .expect("exchange");
        assert_eq!(response.status(), StatusCode::OK);
        let set = cookies(&response);
        assert!(
            set.iter()
                .any(|line| line.starts_with(&format!("kepler_session={token};"))),
            "{set:?}"
        );
        assert!(
            set.iter()
                .any(|line| line.starts_with("kepler_oidc=;") && line.contains("Max-Age=0")),
            "the nonce is cleared: {set:?}"
        );
    }
}
