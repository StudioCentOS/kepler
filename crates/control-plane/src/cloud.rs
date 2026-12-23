//! Cloud infrastructure surface for the Kepler control plane.
//!
//! Slice 1: read-only OVH status and configuration of the host running this
//! control plane, exactly like the existing read-only OVH routes in Glaude.
//! Slice 2: organization-scoped cloud resources, provider credentials sealed
//! in Kepler's vault (`autcir-enc:v1`, never returned in clear), read-only GCP
//! projects from the deployment environment and the deploy job history.
//! GCP, Deploys and Billing data reads stay on-demand with short cache and
//! history in the database; no background sync.

mod machines;
mod prices;

pub use machines::*;
pub use prices::PriceLine;

use std::collections::HashMap;
use std::fs;
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use axum::{
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    routing::{delete, get},
    Json, Router,
};
use base64::{
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
    Engine as _,
};
use chrono::{DateTime, Utc};
use ring::rand::SystemRandom;
use ring::rsa::KeyPair;
use ring::signature::RSA_PKCS1_SHA256;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{
    api::auth::require_auth, api::guards::require_writer, audit::audit_best_effort,
    audit::NewAudit, auth::AuthContext, error::ApiError, plugins, state::AppState,
    store_core::secrets,
};

const GOOGLE_TOKEN_URI: &str = "https://oauth2.googleapis.com/token";
const COMPUTE_BASE: &str = "https://compute.googleapis.com/compute/v1";
const BILLING_BASE: &str = "https://cloudbilling.googleapis.com/v1";
const CLOUD_PLATFORM_SCOPE: &str = "https://www.googleapis.com/auth/cloud-platform";
const GCP_CACHE_TTL: Duration = Duration::from_secs(60);

/// A session of an organization that has the Cloud plugin on.
async fn signed_in(state: &AppState, headers: &HeaderMap) -> Result<AuthContext, ApiError> {
    let context = require_auth(state, headers).await?;
    plugins::require(&state.db, context.organization.id, &plugins::CLOUD).await?;
    Ok(context)
}

/// The same, for a role that writes.
async fn writer(state: &AppState, headers: &HeaderMap) -> Result<AuthContext, ApiError> {
    let context = require_writer(state, headers).await?;
    plugins::require(&state.db, context.organization.id, &plugins::CLOUD).await?;
    Ok(context)
}

pub fn router() -> Router<AppState> {
    Router::new()
        .merge(machines::router())
        .route("/api/v1/cloud/ovh/status", get(ovh_status))
        .route("/api/v1/cloud/ovh/config", get(ovh_config))
        .route(
            "/api/v1/cloud/resources",
            get(list_resources).post(create_resource),
        )
        .route("/api/v1/cloud/resources/{id}", delete(delete_resource))
        .route(
            "/api/v1/cloud/credentials",
            get(list_credentials).post(create_credential),
        )
        .route("/api/v1/cloud/credentials/{id}", delete(delete_credential))
        .route("/api/v1/cloud/gcp/projects", get(gcp_projects))
        .route("/api/v1/cloud/gcp/instances", get(gcp_instances))
        .route("/api/v1/cloud/deploys/jobs", get(list_deploy_jobs))
}

#[derive(Clone)]
struct CachedGcpToken {
    cache_key: String,
    token: String,
    expires_at: i64,
}

type GcpInstanceCache = Arc<Mutex<HashMap<Uuid, (Instant, Vec<GcpInstance>)>>>;

#[derive(Clone, Default)]
pub struct CloudCache {
    gcp_token: Arc<Mutex<Option<CachedGcpToken>>>,
    gcp_instances: GcpInstanceCache,
}

impl CloudCache {
    /// A cached access token, only when it was minted for exactly this `cache_key` and is still fresh.
    fn cached_gcp_token(&self, cache_key: &str, now: i64) -> Option<String> {
        let guard = self
            .gcp_token
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        guard
            .as_ref()
            .filter(|cached| cached.cache_key == cache_key && now + 60 < cached.expires_at)
            .map(|cached| cached.token.clone())
    }

    fn store_gcp_token(&self, cache_key: String, token: String, expires_at: i64) {
        let mut guard = self
            .gcp_token
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        *guard = Some(CachedGcpToken {
            cache_key,
            token,
            expires_at,
        });
    }
}

/// Cache key of a minted token. The service account e-mail is not secret, so it cannot be the key by itself: another
/// organization could store a credential with the same e-mail and be handed this one's token without ever proving
/// it holds the private key. The key therefore binds the e-mail to a digest of the private key.
fn gcp_token_cache_key(client_email: &str, private_key: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(client_email.as_bytes());
    hasher.update([0]);
    hasher.update(private_key.as_bytes());
    hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// Where Google answers. The token endpoint is never read from the stored credential: its `token_uri` is
/// tenant input, and the server posts a signed assertion to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GoogleEndpoints {
    pub token: String,
    pub compute: String,
    pub billing: String,
}

impl Default for GoogleEndpoints {
    fn default() -> Self {
        Self {
            token: GOOGLE_TOKEN_URI.to_string(),
            compute: COMPUTE_BASE.to_string(),
            billing: BILLING_BASE.to_string(),
        }
    }
}

#[derive(Clone)]
pub struct CloudStore {
    pub db: PgPool,
    pub google: GoogleEndpoints,
    prices: prices::PriceList,
    cache: CloudCache,
}

impl CloudStore {
    pub fn new(db: PgPool) -> Self {
        Self {
            db,
            google: GoogleEndpoints::default(),
            prices: prices::PriceList::default(),
            cache: CloudCache::default(),
        }
    }

    fn cached_instances(&self, organization_id: Uuid) -> Option<Vec<GcpInstance>> {
        let guard = self
            .cache
            .gcp_instances
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        guard
            .get(&organization_id)
            .and_then(|(at, rows)| (at.elapsed() < GCP_CACHE_TTL).then(|| rows.clone()))
    }

    /// After a change the next list is read again.
    fn forget_instances(&self, organization_id: Uuid) {
        self.cache
            .gcp_instances
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .remove(&organization_id);
    }

    fn cache_instances(&self, organization_id: Uuid, rows: &[GcpInstance]) {
        let mut guard = self
            .cache
            .gcp_instances
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        guard.insert(organization_id, (Instant::now(), rows.to_vec()));
    }

    /// The newest sealed GCP service account JSON of an organization, unsealed.
    pub async fn latest_gcp_credential(
        &self,
        organization_id: Uuid,
    ) -> Result<Option<String>, ApiError> {
        let row: Option<(Uuid, String)> = sqlx::query_as(
            "SELECT id, sealed_secret FROM cloud_credentials
             WHERE organization_id = $1 AND provider = 'gcp'
             ORDER BY created_at DESC LIMIT 1",
        )
        .bind(organization_id)
        .fetch_optional(&self.db)
        .await
        .map_err(ApiError::internal)?;
        Ok(row.and_then(|(id, sealed)| {
            secrets::unseal_secret(&sealed, &format!("cloud_credential:{id}"))
        }))
    }

    pub async fn list_resources(
        &self,
        organization_id: Uuid,
    ) -> Result<Vec<CloudResource>, ApiError> {
        let rows = sqlx::query_as::<_, CloudResource>(
            r#"SELECT id, organization_id, project_id, provider, resource_type, name, status,
                 region, created_at, updated_at FROM cloud_resources
                 WHERE organization_id = $1 ORDER BY created_at DESC"#,
        )
        .bind(organization_id)
        .fetch_all(&self.db)
        .await
        .map_err(ApiError::internal)?;
        Ok(rows)
    }

    pub async fn delete_resource(
        &self,
        organization_id: Uuid,
        id: Uuid,
    ) -> Result<Option<CloudResource>, ApiError> {
        let row = sqlx::query_as::<_, CloudResource>(
            r#"DELETE FROM cloud_resources WHERE id = $1 AND organization_id = $2
                 RETURNING id, organization_id, project_id, provider, resource_type, name,
                 status, region, created_at, updated_at"#,
        )
        .bind(id)
        .bind(organization_id)
        .fetch_optional(&self.db)
        .await
        .map_err(ApiError::internal)?;
        Ok(row)
    }

    pub async fn list_credentials(
        &self,
        organization_id: Uuid,
    ) -> Result<Vec<CloudCredentialSummary>, ApiError> {
        let rows = sqlx::query_as::<_, CloudCredentialSummary>(
            r#"SELECT id, organization_id, project_id, provider, name, last_checked_at,
                 created_at, updated_at FROM cloud_credentials
                 WHERE organization_id = $1 ORDER BY created_at DESC"#,
        )
        .bind(organization_id)
        .fetch_all(&self.db)
        .await
        .map_err(ApiError::internal)?;
        Ok(rows)
    }

    pub async fn create_credential(
        &self,
        organization_id: Uuid,
        provider: &str,
        name: &str,
        project_id: &Option<String>,
        secret: &str,
    ) -> Result<Uuid, ApiError> {
        let id = Uuid::new_v4();
        let sealed = secrets::seal_secret(secret, &format!("cloud_credential:{id}"));
        sqlx::query(
            r#"INSERT INTO cloud_credentials (id, organization_id, provider, name, project_id,
                 sealed_secret) VALUES ($1, $2, $3, $4, $5, $6)"#,
        )
        .bind(id)
        .bind(organization_id)
        .bind(provider)
        .bind(name)
        .bind(project_id)
        .bind(sealed)
        .execute(&self.db)
        .await
        .map_err(|error| {
            if error
                .to_string()
                .contains("cloud_credentials_organization_id_provider_name_key")
            {
                ApiError::conflict("A credential with this provider and name already exists")
            } else {
                ApiError::internal(error)
            }
        })?;
        Ok(id)
    }

    pub async fn delete_credential(
        &self,
        organization_id: Uuid,
        id: Uuid,
    ) -> Result<Option<(String, String)>, ApiError> {
        let row = sqlx::query_as::<_, (String, String)>(
            r#"DELETE FROM cloud_credentials WHERE id = $1 AND organization_id = $2
                 RETURNING provider, name"#,
        )
        .bind(id)
        .bind(organization_id)
        .fetch_optional(&self.db)
        .await
        .map_err(ApiError::internal)?;
        Ok(row)
    }

    pub async fn list_deploy_jobs(
        &self,
        organization_id: Uuid,
    ) -> Result<Vec<CloudDeployJob>, ApiError> {
        let rows = sqlx::query_as::<_, CloudDeployJob>(
            r#"SELECT id, organization_id, project_id, provider, resource_name, action, status,
                 created_at, updated_at FROM cloud_deploy_jobs
                 WHERE organization_id = $1 ORDER BY created_at DESC"#,
        )
        .bind(organization_id)
        .fetch_all(&self.db)
        .await
        .map_err(ApiError::internal)?;
        Ok(rows)
    }
}

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
pub struct CloudResource {
    pub id: Uuid,
    pub organization_id: Uuid,
    pub project_id: Option<String>,
    pub provider: String,
    pub resource_type: String,
    pub name: String,
    pub status: String,
    pub region: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct CreateCloudResourcePayload {
    pub provider: String,
    pub resource_type: String,
    pub name: String,
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub region: Option<String>,
    #[serde(default)]
    pub status: Option<String>,
}

fn validate_provider(provider: &str) -> Result<(), ApiError> {
    if matches!(provider, "ovh" | "gcp") {
        Ok(())
    } else {
        Err(ApiError::validation("provider must be ovh or gcp"))
    }
}

fn validate_resource_type(resource_type: &str) -> Result<(), ApiError> {
    if matches!(resource_type, "host" | "instance" | "disk" | "address") {
        Ok(())
    } else {
        Err(ApiError::validation(
            "resource_type must be host, instance, disk or address",
        ))
    }
}

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
pub struct CloudCredentialSummary {
    pub id: Uuid,
    pub organization_id: Uuid,
    pub project_id: Option<String>,
    pub provider: String,
    pub name: String,
    pub last_checked_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct CreateCloudCredentialPayload {
    pub provider: String,
    pub name: String,
    #[serde(default)]
    pub project_id: Option<String>,
    pub secret: String,
}

#[derive(Debug, Clone, Serialize, ToSchema, PartialEq, Eq)]
pub struct GcpProject {
    pub project_id: String,
    pub source: String,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct GcpProjectsResponse {
    pub configured: bool,
    pub projects: Vec<GcpProject>,
}

#[derive(Debug, Clone, Serialize, ToSchema, sqlx::FromRow)]
pub struct CloudDeployJob {
    pub id: Uuid,
    pub organization_id: Uuid,
    pub project_id: Option<String>,
    pub provider: String,
    pub resource_name: String,
    pub action: String,
    pub status: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct GcpInstance {
    pub project: String,
    pub name: String,
    pub zone: String,
    pub status: String,
    pub machine_type: String,
    pub internal_ip: Option<String>,
    pub external_ip: Option<String>,
    pub creation_timestamp: Option<String>,
    pub gpu: Option<String>,
    /// When Google stops it by itself.
    pub stops_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct GcpInstancesResponse {
    pub configured: bool,
    /// Why the list is not whole. An empty list alone would read as "no machines".
    pub problem: Option<String>,
    pub instances: Vec<GcpInstance>,
}

/// RFC 4648 base64url without padding.
fn base64url(data: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(data)
}

/// Returns the last non-empty segment of a URI path (for example the zone name
/// in `.../zones/europe-west1-b`).
fn last_segment(value: &str) -> String {
    value.rsplit('/').next().unwrap_or(value).to_string()
}

/// Percent-encodes every byte outside the unreserved set (RFC 3986).
fn encode_segment(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char);
            }
            byte => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or(0)
}

/// Decodes a PEM private key block (PKCS#1, PKCS#8 or OpenSSL "BEGIN EC PRIVATE KEY").
fn decode_pem_private_key(pem: &str) -> Option<Vec<u8>> {
    let mut body = String::new();
    for line in pem.lines() {
        let line = line.trim();
        if line.starts_with("-----") || line.is_empty() {
            continue;
        }
        body.push_str(line);
    }
    STANDARD.decode(body).ok()
}

/// Signs `message` with an RSA PKCS#1 v1.5 SHA-256 key.
fn sign_rs256(private_key_pem: &str, message: &[u8]) -> Result<Vec<u8>, String> {
    let der = decode_pem_private_key(private_key_pem)
        .ok_or_else(|| "invalid service account private key PEM".to_string())?;
    let key_pair =
        KeyPair::from_pkcs8(&der).map_err(|_| "invalid service account private key".to_string())?;
    let mut signature = vec![0u8; key_pair.public().modulus_len()];
    let rng = SystemRandom::new();
    key_pair
        .sign(&RSA_PKCS1_SHA256, &rng, message, &mut signature)
        .map_err(|_| "failed to sign service account JWT".to_string())?;
    Ok(signature)
}

/// Returns the base64url(JWT header) and base64url(JWT claims) for a Google
/// service account JWT grant, deterministic for a given instant.
fn gcp_jwt_parts(client_email: &str, token_uri: &str, now: i64) -> (String, String) {
    let header = serde_json::to_string(&json!({ "alg": "RS256", "typ": "JWT" })).unwrap();
    let claims = serde_json::to_string(&json!({
        "iss": client_email,
        "scope": CLOUD_PLATFORM_SCOPE,
        "aud": token_uri,
        "iat": now,
        "exp": now + 3600,
    }))
    .unwrap();
    (base64url(header.as_bytes()), base64url(claims.as_bytes()))
}

/// Builds the full service account JWT assertion for the Google OAuth 2.0
/// JWT bearer grant.
fn service_account_jwt(
    private_key_pem: &str,
    client_email: &str,
    token_uri: &str,
    now: i64,
) -> Result<String, String> {
    let (header, claims) = gcp_jwt_parts(client_email, token_uri, now);
    let signing_input = format!("{header}.{claims}");
    let signature = sign_rs256(private_key_pem, signing_input.as_bytes())?;
    Ok(format!("{signing_input}.{}", base64url(&signature)))
}

/// Parses a service account document given as JSON, base64(JSON) or an
/// environment lookup producing either shape. Whitespace is tolerated.
fn service_account_from_text(text: &str) -> Option<serde_json::Value> {
    if let Ok(value) = serde_json::from_str::<serde_json::Value>(text.trim()) {
        if value.is_object() {
            return Some(value);
        }
    }
    let cleaned: String = text
        .chars()
        .filter(|character| !character.is_whitespace())
        .collect();
    let decoded = STANDARD
        .decode(&cleaned)
        .or_else(|_| URL_SAFE_NO_PAD.decode(&cleaned))
        .ok()?;
    let text = String::from_utf8(decoded).ok()?;
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    value.is_object().then_some(value)
}

/// The `GOOGLE_APPLICATION_CREDENTIALS_*` deployment environment fallback.
fn service_account_from_env(lookup: &impl Fn(&str) -> Option<String>) -> Option<serde_json::Value> {
    if let Some(encoded) = lookup("GOOGLE_APPLICATION_CREDENTIALS_BASE64") {
        if !encoded.is_empty() {
            let decoded = STANDARD
                .decode(&encoded)
                .or_else(|_| URL_SAFE_NO_PAD.decode(&encoded))
                .ok()?;
            let text = String::from_utf8(decoded).ok()?;
            let value: serde_json::Value = serde_json::from_str(&text).ok()?;
            if value.is_object() {
                return Some(value);
            }
        }
    }
    let path = lookup("GOOGLE_APPLICATION_CREDENTIALS")?;
    if path.is_empty() {
        return None;
    }
    let text = fs::read_to_string(path).ok()?;
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    value.is_object().then_some(value)
}

fn env_configured_projects(lookup: &impl Fn(&str) -> Option<String>) -> Vec<String> {
    lookup("GCP_PROJECT_ID")
        .map(|value| {
            value
                .split(',')
                .map(|part| part.trim().to_string())
                .filter(|part| !part.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

/// Mints a short-lived Google access token from a service account document.
async fn gcp_service_token(
    store: &CloudStore,
    service_account: &serde_json::Value,
) -> Result<String, String> {
    let client_email = service_account
        .get("client_email")
        .and_then(|value| value.as_str())
        .filter(|value| !value.is_empty())
        .ok_or_else(|| "service account client_email missing".to_string())?;
    let token_uri = store.google.token.clone();
    let private_key = service_account
        .get("private_key")
        .and_then(|value| value.as_str())
        .filter(|value| !value.is_empty())
        .ok_or_else(|| "service account private_key missing".to_string())?
        .replace("\\n", "\n");
    let now = unix_now();
    let cache_key = gcp_token_cache_key(client_email, &private_key);
    if let Some(token) = store.cache.cached_gcp_token(&cache_key, now) {
        return Ok(token);
    }
    let assertion = service_account_jwt(&private_key, client_email, &token_uri, now)?;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|error| format!("HTTP client error: {error}"))?;
    let response = client
        .post(&token_uri)
        .form(&[
            ("grant_type", "urn:ietf:params:oauth:grant-type:jwt-bearer"),
            ("assertion", assertion.as_str()),
        ])
        .send()
        .await
        .map_err(|error| format!("service account token request failed: {error}"))?;
    let status = response.status();
    let text = response.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(format!(
            "service account token request failed: HTTP {}",
            status.as_u16()
        ));
    }
    let parsed: serde_json::Value = serde_json::from_str(&text)
        .map_err(|_| "service account token response invalid JSON".to_string())?;
    let token = parsed
        .get("access_token")
        .and_then(|value| value.as_str())
        .filter(|value| !value.is_empty())
        .ok_or_else(|| "service account token response missing access_token".to_string())?
        .to_string();
    let expires_in = parsed
        .get("expires_in")
        .and_then(|value| value.as_i64())
        .unwrap_or(3600)
        .max(1);
    let ttl = if expires_in > 120 {
        expires_in - 60
    } else {
        expires_in
    };
    store
        .cache
        .store_gcp_token(cache_key, token.clone(), now + ttl);
    Ok(token)
}

/// Extracts VM instances from one Compute Engine `aggregatedList` page.
fn parse_aggregated_instances(project: &str, value: &serde_json::Value) -> Vec<GcpInstance> {
    let mut out = Vec::new();
    let items = value.get("items").and_then(|value| value.as_object());
    let Some(items) = items else { return out };
    for (zone_key, item) in items {
        let zone = last_segment(zone_key);
        let Some(zone_instances) = item.get("instances").and_then(|value| value.as_array()) else {
            continue;
        };
        for instance in zone_instances {
            let mut internal_ip = None;
            let mut external_ip = None;
            if let Some(networks) = instance
                .get("networkInterfaces")
                .and_then(|value| value.as_array())
            {
                for network in networks {
                    if internal_ip.is_none() {
                        internal_ip = network
                            .get("networkIP")
                            .and_then(|value| value.as_str())
                            .filter(|value| !value.is_empty())
                            .map(str::to_string);
                    }
                    if external_ip.is_none() {
                        if let Some(configs) = network
                            .get("accessConfigs")
                            .and_then(|value| value.as_array())
                        {
                            for config in configs {
                                if let Some(nat) = config
                                    .get("natIP")
                                    .and_then(|value| value.as_str())
                                    .filter(|value| !value.is_empty())
                                {
                                    external_ip = Some(nat.to_string());
                                    break;
                                }
                            }
                        }
                    }
                }
            }
            let text = |at: &str| {
                let value = instance.pointer(at).and_then(|value| value.as_str());
                value.map(str::to_string)
            };
            out.push(GcpInstance {
                project: project.to_string(),
                gpu: text("/guestAccelerators/0/acceleratorType").map(|gpu| last_segment(&gpu)),
                stops_at: text("/resourceStatus/scheduling/terminationTimestamp"),
                name: instance
                    .get("name")
                    .and_then(|value| value.as_str())
                    .unwrap_or_default()
                    .to_string(),
                zone: zone.clone(),
                status: instance
                    .get("status")
                    .and_then(|value| value.as_str())
                    .unwrap_or("UNKNOWN")
                    .to_string(),
                machine_type: instance
                    .get("machineType")
                    .and_then(|value| value.as_str())
                    .map(last_segment)
                    .unwrap_or_default(),
                internal_ip,
                external_ip,
                creation_timestamp: instance
                    .get("creationTimestamp")
                    .and_then(|value| value.as_str())
                    .map(str::to_string),
            });
        }
    }
    out
}

async fn project_instances(
    client: &reqwest::Client,
    compute: &str,
    token: &str,
    project: &str,
) -> Result<Vec<GcpInstance>, String> {
    let mut out = Vec::new();
    let mut page_token: Option<String> = None;
    loop {
        let mut url = format!(
            "{compute}/projects/{}/aggregated/instances?maxResults=500",
            encode_segment(project)
        );
        if let Some(token) = &page_token {
            url.push_str("&pageToken=");
            url.push_str(&encode_segment(token));
        }
        let value: serde_json::Value = client
            .get(&url)
            .bearer_auth(token)
            .send()
            .await
            .map_err(|error| format!("instance list request failed: {error}"))?
            .error_for_status()
            .map_err(|error| {
                format!(
                    "instance list failed: HTTP {}",
                    error.status().map(|code| code.as_u16()).unwrap_or(0)
                )
            })?
            .json()
            .await
            .map_err(|error| format!("instance list response invalid JSON: {error}"))?;
        out.extend(parse_aggregated_instances(project, &value));
        page_token = value
            .get("nextPageToken")
            .and_then(|value| value.as_str())
            .filter(|value| !value.is_empty())
            .map(str::to_string);
        if page_token.is_none() {
            break;
        }
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(out)
}

#[utoipa::path(
    get,
    path = "/api/v1/cloud/gcp/instances",
    tag = "cloud",
    summary = "List the GCP VM instances visible to the calling organization",
    responses(
        (status = 200, description = "GCP VM instances", body = GcpInstancesResponse),
        (status = 401, description = "Missing or invalid session", body = crate::error::ApiError)
    )
)]
pub async fn gcp_instances(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<GcpInstancesResponse>, ApiError> {
    let context = signed_in(&state, &headers).await?;
    let store = state.cloud.clone();

    if let Some(instances) = store.cached_instances(context.organization.id) {
        return Ok(Json(GcpInstancesResponse {
            configured: true,
            problem: None,
            instances,
        }));
    }

    let credential_text = store.latest_gcp_credential(context.organization.id).await?;
    let service_account = credential_text
        .as_deref()
        .and_then(service_account_from_text)
        .or_else(|| service_account_from_env(&|key| std::env::var(key).ok()));
    let Some(service_account) = service_account else {
        return Ok(Json(GcpInstancesResponse {
            configured: false,
            problem: None,
            instances: Vec::new(),
        }));
    };

    let token = match gcp_service_token(&store, &service_account).await {
        Ok(token) => token,
        Err(error) => {
            tracing::warn!(%error, "GCP service account token request failed");
            return Ok(Json(GcpInstancesResponse {
                configured: true,
                problem: Some(format!("Google did not take the key: {error}")),
                instances: Vec::new(),
            }));
        }
    };

    let mut projects = env_configured_projects(&|key| std::env::var(key).ok());
    if projects.is_empty() {
        if let Some(project_id) = service_account
            .get("project_id")
            .and_then(|value| value.as_str())
            .filter(|value| !value.is_empty())
        {
            projects.push(project_id.to_string());
        }
    }

    let client = match reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
    {
        Ok(client) => client,
        Err(error) => {
            tracing::warn!(%error, "GCP HTTP client error");
            return Ok(Json(GcpInstancesResponse {
                configured: true,
                problem: Some("The machines could not be read".to_string()),
                instances: Vec::new(),
            }));
        }
    };

    let mut instances = Vec::new();
    let mut problem = None;
    for project in &projects {
        match project_instances(&client, &store.google.compute, &token, project).await {
            Ok(mut rows) => instances.append(&mut rows),
            Err(error) => {
                tracing::warn!(%error, project = %project, "GCP instance list failed");
                problem = Some(format!("Google did not list {project}: {error}"));
            }
        }
    }

    // A machine on its way changes from one look to the next.
    let settled = |machine: &GcpInstance| {
        matches!(
            machine.status.as_str(),
            "RUNNING" | "TERMINATED" | "SUSPENDED"
        )
    };
    if problem.is_none() && instances.iter().all(settled) {
        store.cache_instances(context.organization.id, &instances);
    }
    Ok(Json(GcpInstancesResponse {
        configured: true,
        problem,
        instances,
    }))
}

// ---------------------------------------------------------------------------
// Slice 1: read-only OVH host state (kept from the first delivery).

/// Null when the machine would not say: the firewall answers only to root.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct OvhServices {
    pub docker: Option<bool>,
    pub ssh: Option<bool>,
    pub ufw: Option<bool>,
    pub fail2ban: Option<bool>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct OvhStatus {
    /// `ok`, `attention`, `unwell`, or `unknown` when the disk could not be read.
    pub status: String,
    /// Why the status is not `ok`, in words.
    pub reasons: Vec<String>,
    pub read_at: DateTime<Utc>,
    pub os: String,
    pub hostname: String,
    pub kernel: String,
    pub uptime: String,
    pub ip: String,
    pub ram: String,
    pub disk: String,
    pub cpu: String,
    pub arch: bool,
    pub services: OvhServices,
    pub username: String,
}

/// What the environment says about the OVH server. A value nobody set is null: a made-up host name
/// or time zone reads as a fact.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct OvhConfig {
    pub hostname: Option<String>,
    pub timezone: Option<String>,
    pub locale: Option<String>,
    pub username: Option<String>,
    pub ssh_key_path: Option<String>,
    pub git_username: Option<String>,
    pub git_email: Option<String>,
    pub default_branch: Option<String>,
    pub git_editor: Option<String>,
    pub mirror_country: Option<String>,
}

#[utoipa::path(
    get,
    path = "/api/v1/cloud/ovh/status",
    tag = "cloud",
    summary = "Read-only status of the OVH host running this control plane",
    responses(
        (status = 200, description = "OVH host status", body = OvhStatus),
        (status = 401, description = "Missing or invalid session", body = crate::error::ApiError)
    )
)]
pub async fn ovh_status(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<OvhStatus>, ApiError> {
    let _context = signed_in(&state, &headers).await?;
    Ok(Json(collect_status()))
}

#[utoipa::path(
    get,
    path = "/api/v1/cloud/ovh/config",
    tag = "cloud",
    summary = "Read-only OVH configuration of this control plane",
    responses(
        (status = 200, description = "OVH configuration", body = OvhConfig),
        (status = 401, description = "Missing or invalid session", body = crate::error::ApiError)
    )
)]
pub async fn ovh_config(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<OvhConfig>, ApiError> {
    let _context = signed_in(&state, &headers).await?;
    Ok(Json(ovh_config_from(&|key| std::env::var(key).ok())))
}

/// Read a variable from the environment, falling back to a default.
fn env_or(key: &str, default: &str) -> String {
    std::env::var(key).unwrap_or_else(|_| default.to_string())
}

fn output(command: &str, args: &[&str]) -> Option<String> {
    Command::new(command)
        .args(args)
        .output()
        .ok()
        .and_then(|output| String::from_utf8(output.stdout).ok())
        .map(|text| text.trim().to_string())
}

fn shell(command: &str) -> Option<String> {
    Command::new("sh")
        .arg("-c")
        .arg(command)
        .output()
        .ok()
        .and_then(|output| String::from_utf8(output.stdout).ok())
        .map(|text| text.trim().to_string())
}

/// What `systemctl is-active` printed; nothing when systemd could not be asked.
fn unit_state(word: &str) -> Option<bool> {
    match word {
        "active" | "reloading" => Some(true),
        "inactive" | "failed" | "activating" | "deactivating" => Some(false),
        _ => None,
    }
}

/// Whether one of these units runs. The same service has another name on another distribution.
fn service_active(units: &[&str]) -> Option<bool> {
    any_active(units.iter().map(|unit| {
        output("systemctl", &["is-active", unit])
            .as_deref()
            .and_then(unit_state)
    }))
}

fn any_active(states: impl Iterator<Item = Option<bool>>) -> Option<bool> {
    let states: Vec<_> = states.collect();
    if states.contains(&Some(true)) {
        Some(true)
    } else if states.is_empty() || states.contains(&None) {
        None
    } else {
        Some(false)
    }
}

/// `ufw status` answers only to root. Its settings can prove that it is off, never that it is on.
fn firewall_active(status: Option<&str>, settings: Option<&str>) -> Option<bool> {
    let said = status.and_then(|text| {
        text.lines()
            .find_map(|line| line.strip_prefix("Status:"))
            .map(str::trim)
    });
    match said {
        Some("active") => Some(true),
        Some("inactive") => Some(false),
        _ => settings?
            .lines()
            .any(|line| line.trim() == "ENABLED=no")
            .then_some(false),
    }
}

/// The share of the root disk in use, from `df -P /`.
fn disk_percent(text: &str) -> Option<u8> {
    text.lines()
        .nth(1)?
        .split_whitespace()
        .nth(4)?
        .strip_suffix('%')?
        .parse()
        .ok()
}

/// The worst thing that is true, and every reason for it.
fn host_state(disk: Option<u8>, firewall: Option<bool>) -> (&'static str, Vec<String>) {
    let mut reasons = Vec::new();
    let mut state = "ok";
    match disk {
        None => {
            state = "unknown";
            reasons.push("The disk could not be read.".to_string());
        }
        Some(used) if used >= DISK_ATTENTION => {
            state = if used >= DISK_UNWELL {
                "unwell"
            } else {
                "attention"
            };
            reasons.push(format!("The disk is {used}% full."));
        }
        Some(_) => {}
    }
    if firewall == Some(false) {
        state = "unwell";
        reasons.push("The firewall is off.".to_string());
    }
    (state, reasons)
}

fn host_ip() -> String {
    output("hostname", &["-I"])
        .and_then(|text| text.split_whitespace().next().map(str::to_string))
        .unwrap_or_else(|| "N/A".to_string())
}

const DISK_ATTENTION: u8 = 85;
const DISK_UNWELL: u8 = 95;

/// Used/total memory and root disk, as `used/total`. The quotes inside the awk program are plain
/// `"`: a doubled backslash here once made awk fail and the panel showed empty RAM and Disk.
const RAM_COMMAND: &str = r#"free -h | awk '/^Mem:/ {print $3 "/" $2}'"#;
const DISK_COMMAND: &str = r#"df -h / | awk 'NR==2 {print $3 "/" $2}'"#;

fn collect_status() -> OvhStatus {
    let firewall = firewall_active(
        shell("LC_ALL=C ufw status 2>/dev/null").as_deref(),
        read_file("/etc/ufw/ufw.conf").as_deref(),
    );
    let disk = output("df", &["-P", "/"]).as_deref().and_then(disk_percent);
    let (status, reasons) = host_state(disk, firewall);
    OvhStatus {
        status: status.to_string(),
        reasons,
        read_at: Utc::now(),
        os: parse_os_release(&read_file("/etc/os-release"))
            .unwrap_or_else(|| "Unknown".to_string()),
        hostname: output("hostname", &[]).unwrap_or_else(|| "N/A".to_string()),
        kernel: output("uname", &["-r"]).unwrap_or_else(|| "N/A".to_string()),
        uptime: output("uptime", &["-p"]).unwrap_or_else(|| "N/A".to_string()),
        ip: host_ip(),
        ram: shell(RAM_COMMAND).unwrap_or_else(|| "N/A".to_string()),
        disk: shell(DISK_COMMAND).unwrap_or_else(|| "N/A".to_string()),
        cpu: output("nproc", &[]).unwrap_or_else(|| "N/A".to_string()),
        arch: fs::metadata("/etc/arch-release").is_ok(),
        services: OvhServices {
            docker: service_active(&["docker"]),
            ssh: service_active(&["sshd", "ssh", "ssh.socket"]),
            ufw: firewall,
            fail2ban: service_active(&["fail2ban"]),
        },
        username: env_or("OVH_USERNAME", "admin"),
    }
}

fn read_file(path: &str) -> Option<String> {
    std::fs::read_to_string(path).ok()
}

/// Parses `PRETTY_NAME="..."` from `/etc/os-release`. Testable without a host.
pub(crate) fn parse_os_release(contents: &Option<String>) -> Option<String> {
    let contents = contents.as_ref()?;
    contents
        .lines()
        .find(|line| line.starts_with("PRETTY_NAME="))
        .and_then(|line| {
            let value = line.trim_start_matches("PRETTY_NAME=").trim_matches('"');
            if value.is_empty() {
                None
            } else {
                Some(value.to_string())
            }
        })
}

fn ovh_config_from(lookup: &impl Fn(&str) -> Option<String>) -> OvhConfig {
    let set = |key: &str| lookup(key).filter(|value| !value.trim().is_empty());
    OvhConfig {
        hostname: set("OVH_HOSTNAME"),
        timezone: set("OVH_TIMEZONE"),
        locale: set("OVH_LOCALE"),
        username: set("OVH_USERNAME"),
        ssh_key_path: set("OVH_SSH_KEY_PATH"),
        git_username: set("OVH_GIT_USERNAME"),
        git_email: set("OVH_GIT_EMAIL"),
        default_branch: set("OVH_DEFAULT_BRANCH"),
        git_editor: set("OVH_GIT_EDITOR"),
        mirror_country: set("OVH_MIRROR_COUNTRY"),
    }
}

fn gcp_projects_from_env(lookup: &impl Fn(&str) -> Option<String>) -> GcpProjectsResponse {
    let configured_projects = env_configured_projects(lookup);

    GcpProjectsResponse {
        configured: !configured_projects.is_empty(),
        projects: configured_projects
            .into_iter()
            .map(|project_id| GcpProject {
                project_id,
                source: "environment".to_string(),
            })
            .collect(),
    }
}

#[utoipa::path(
    get,
    path = "/api/v1/cloud/gcp/projects",
    tag = "cloud",
    summary = "List the GCP projects configured for this control plane",
    responses(
        (status = 200, description = "Configured GCP projects", body = GcpProjectsResponse),
        (status = 401, description = "Missing or invalid session", body = crate::error::ApiError)
    )
)]
pub async fn gcp_projects(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<GcpProjectsResponse>, ApiError> {
    let _context = signed_in(&state, &headers).await?;
    Ok(Json(gcp_projects_from_env(&|key| std::env::var(key).ok())))
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct CloudResourcesResponse {
    pub resources: Vec<CloudResource>,
}

#[utoipa::path(
    get,
    path = "/api/v1/cloud/resources",
    tag = "cloud",
    summary = "List the cloud resources of the calling organization",
    responses(
        (status = 200, description = "Cloud resources", body = CloudResourcesResponse),
        (status = 401, description = "Missing or invalid session", body = crate::error::ApiError)
    )
)]
pub async fn list_resources(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<CloudResourcesResponse>, ApiError> {
    let context = signed_in(&state, &headers).await?;
    let store = state.cloud.clone();
    Ok(Json(CloudResourcesResponse {
        resources: store.list_resources(context.organization.id).await?,
    }))
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct CreateCloudResourceResponse {
    pub resource: CloudResource,
}

#[utoipa::path(
    post,
    path = "/api/v1/cloud/resources",
    tag = "cloud",
    summary = "Register one cloud resource for the calling organization",
    request_body = CreateCloudResourcePayload,
    responses(
        (status = 201, description = "Resource created", body = CreateCloudResourceResponse),
        (status = 400, description = "Invalid input", body = crate::error::ApiError),
        (status = 401, description = "Missing or invalid session", body = crate::error::ApiError),
        (status = 403, description = "Viewers have read-only access", body = crate::error::ApiError)
    )
)]
pub async fn create_resource(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<CreateCloudResourcePayload>,
) -> Result<(StatusCode, Json<CreateCloudResourceResponse>), ApiError> {
    let context = writer(&state, &headers).await?;
    validate_provider(&payload.provider)?;
    validate_resource_type(&payload.resource_type)?;
    if payload.name.trim().is_empty() || payload.name.len() > 200 {
        return Err(ApiError::validation(
            "name must be non-empty and at most 200 characters",
        ));
    }

    let row = sqlx::query_as::<_, CloudResource>(
        r#"INSERT INTO cloud_resources (organization_id, project_id, provider, resource_type,
             name, status, region)
             VALUES ($1, $2, $3, $4, $5, $6, $7)
             RETURNING id, organization_id, project_id, provider, resource_type, name,
             status, region, created_at, updated_at"#,
    )
    .bind(context.organization.id)
    .bind(&payload.project_id)
    .bind(&payload.provider)
    .bind(&payload.resource_type)
    .bind(&payload.name)
    .bind(
        payload
            .status
            .clone()
            .unwrap_or_else(|| "unknown".to_string()),
    )
    .bind(&payload.region)
    .fetch_one(&state.db)
    .await
    .map_err(ApiError::internal)?;

    let details = json!({ "provider": payload.provider, "resource_type": payload.resource_type,
        "name": payload.name, "project_id": payload.project_id, "region": payload.region,
        "status": row.status });
    audit_best_effort(
        &state.db,
        context.organization.id,
        NewAudit {
            actor_user_id: Some(context.user.id),
            actor_email: context.user.email.clone(),
            actor_role: context.role.as_str().to_string(),
            action: "cloud:resource:create".to_string(),
            resource_type: "cloud_resource".to_string(),
            resource_id: Some(row.id.to_string()),
            outcome: "success",
            details: details.to_string(),
        },
    )
    .await;

    Ok((
        StatusCode::CREATED,
        Json(CreateCloudResourceResponse { resource: row }),
    ))
}

#[utoipa::path(
    delete,
    path = "/api/v1/cloud/resources/{id}",
    tag = "cloud",
    summary = "Remove one cloud resource of the calling organization",
    responses(
        (status = 204, description = "Resource removed"),
        (status = 401, description = "Missing or invalid session", body = crate::error::ApiError),
        (status = 403, description = "Viewers have read-only access", body = crate::error::ApiError),
        (status = 404, description = "Resource not found", body = crate::error::ApiError)
    )
)]
pub async fn delete_resource(
    Path(id): Path<Uuid>,
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<StatusCode, ApiError> {
    let context = writer(&state, &headers).await?;
    let store = state.cloud.clone();
    let removed = store.delete_resource(context.organization.id, id).await?;
    let Some(resource) = removed else {
        return Err(ApiError::not_found("Cloud resource not found"));
    };

    let details = json!({ "provider": resource.provider, "name": resource.name,
        "resource_type": resource.resource_type });
    audit_best_effort(
        &state.db,
        context.organization.id,
        NewAudit {
            actor_user_id: Some(context.user.id),
            actor_email: context.user.email.clone(),
            actor_role: context.role.as_str().to_string(),
            action: "cloud:resource:delete".to_string(),
            resource_type: "cloud_resource".to_string(),
            resource_id: Some(id.to_string()),
            outcome: "success",
            details: details.to_string(),
        },
    )
    .await;

    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(
    get,
    path = "/api/v1/cloud/credentials",
    tag = "cloud",
    summary = "List the provider credentials of the calling organization (redacted)",
    responses(
        (status = 200, description = "Credential summaries", body = Vec<CloudCredentialSummary>),
        (status = 401, description = "Missing or invalid session", body = crate::error::ApiError)
    )
)]
pub async fn list_credentials(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Vec<CloudCredentialSummary>>, ApiError> {
    let context = signed_in(&state, &headers).await?;
    let store = state.cloud.clone();
    Ok(Json(store.list_credentials(context.organization.id).await?))
}

#[utoipa::path(
    post,
    path = "/api/v1/cloud/credentials",
    tag = "cloud",
    summary = "Store one sealed provider credential for the calling organization",
    request_body = CreateCloudCredentialPayload,
    responses(
        (status = 201, description = "Credential stored", body = CloudCredentialSummary),
        (status = 400, description = "Invalid input", body = crate::error::ApiError),
        (status = 401, description = "Missing or invalid session", body = crate::error::ApiError),
        (status = 403, description = "Credentials need owner or admin", body = crate::error::ApiError),
        (status = 409, description = "Duplicate credential name", body = crate::error::ApiError)
    )
)]
pub async fn create_credential(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<CreateCloudCredentialPayload>,
) -> Result<(StatusCode, Json<CloudCredentialSummary>), ApiError> {
    let context = signed_in(&state, &headers).await?;
    if !context.role.can_manage_members() {
        return Err(ApiError::forbidden(
            "Storing credentials requires owner or admin",
        ));
    }
    validate_provider(&payload.provider)?;
    if payload.name.trim().is_empty() || payload.name.len() > 200 {
        return Err(ApiError::validation(
            "name must be non-empty and at most 200 characters",
        ));
    }
    if payload.secret.is_empty() {
        return Err(ApiError::validation("secret must not be empty"));
    }

    let store = state.cloud.clone();
    let id = store
        .create_credential(
            context.organization.id,
            &payload.provider,
            &payload.name,
            &payload.project_id,
            &payload.secret,
        )
        .await?;

    let details = json!({ "provider": payload.provider, "name": payload.name,
        "project_id": payload.project_id });
    audit_best_effort(
        &state.db,
        context.organization.id,
        NewAudit {
            actor_user_id: Some(context.user.id),
            actor_email: context.user.email.clone(),
            actor_role: context.role.as_str().to_string(),
            action: "cloud:credential:create".to_string(),
            resource_type: "cloud_credential".to_string(),
            resource_id: Some(id.to_string()),
            outcome: "success",
            details: details.to_string(),
        },
    )
    .await;

    let summary = CloudCredentialSummary {
        id,
        organization_id: context.organization.id,
        project_id: payload.project_id,
        provider: payload.provider,
        name: payload.name,
        last_checked_at: None,
        created_at: Utc::now(),
        updated_at: Utc::now(),
    };

    Ok((StatusCode::CREATED, Json(summary)))
}

#[utoipa::path(
    delete,
    path = "/api/v1/cloud/credentials/{id}",
    tag = "cloud",
    summary = "Delete one sealed provider credential of the calling organization",
    responses(
        (status = 200, description = "Credential removed", body = CloudCredentialDeleted),
        (status = 401, description = "Missing or invalid session", body = crate::error::ApiError),
        (status = 403, description = "Credentials need owner or admin", body = crate::error::ApiError),
        (status = 404, description = "Credential not found", body = crate::error::ApiError)
    )
)]
pub async fn delete_credential(
    Path(id): Path<Uuid>,
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<CloudCredentialDeleted>, ApiError> {
    let context = signed_in(&state, &headers).await?;
    if !context.role.can_manage_members() {
        return Err(ApiError::forbidden(
            "Deleting credentials requires owner or admin",
        ));
    }

    let store = state.cloud.clone();
    let removed = store.delete_credential(context.organization.id, id).await?;
    let Some((provider, name)) = removed else {
        return Err(ApiError::not_found("Cloud credential not found"));
    };

    let details = json!({ "provider": provider, "name": name });
    audit_best_effort(
        &state.db,
        context.organization.id,
        NewAudit {
            actor_user_id: Some(context.user.id),
            actor_email: context.user.email.clone(),
            actor_role: context.role.as_str().to_string(),
            action: "cloud:credential:delete".to_string(),
            resource_type: "cloud_credential".to_string(),
            resource_id: Some(id.to_string()),
            outcome: "success",
            details: details.to_string(),
        },
    )
    .await;

    Ok(Json(CloudCredentialDeleted { id, provider, name }))
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct CloudCredentialDeleted {
    pub id: Uuid,
    pub provider: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct CloudDeployJobsResponse {
    pub jobs: Vec<CloudDeployJob>,
}

#[utoipa::path(
    get,
    path = "/api/v1/cloud/deploys/jobs",
    tag = "cloud",
    summary = "List the deploy job history of the calling organization",
    responses(
        (status = 200, description = "Deploy jobs", body = CloudDeployJobsResponse),
        (status = 401, description = "Missing or invalid session", body = crate::error::ApiError)
    )
)]
pub async fn list_deploy_jobs(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<CloudDeployJobsResponse>, ApiError> {
    let context = signed_in(&state, &headers).await?;
    let store = state.cloud.clone();
    Ok(Json(CloudDeployJobsResponse {
        jobs: store.list_deploy_jobs(context.organization.id).await?,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(target_os = "linux")]
    fn ram_and_disk_probes_report_used_over_total() {
        for command in [RAM_COMMAND, DISK_COMMAND] {
            let value = shell(command).unwrap_or_default();
            let (used, total) = value
                .split_once('/')
                .unwrap_or_else(|| panic!("{command:?} printed {value:?}, not used/total"));
            assert!(!used.is_empty() && !total.is_empty(), "{value:?}");
        }
    }

    #[test]
    fn a_firewall_is_on_only_when_it_says_so() {
        let on = "Status: active\n\nTo  Action  From\n";
        assert_eq!(firewall_active(Some(on), None), Some(true));
        assert_eq!(firewall_active(Some("Status: inactive"), None), Some(false));
        // Without root ufw prints nothing, and settings that enable it do not prove that it runs.
        assert_eq!(firewall_active(Some(""), Some("ENABLED=yes")), None);
        assert_eq!(
            firewall_active(Some(""), Some("# x\nENABLED=no\n")),
            Some(false)
        );
        assert_eq!(firewall_active(None, None), None);
    }

    #[test]
    fn a_service_nobody_could_ask_about_is_not_off() {
        assert_eq!(unit_state("active"), Some(true));
        assert_eq!(unit_state("failed"), Some(false));
        assert_eq!(unit_state(""), None);
        let any = |states: &[Option<bool>]| any_active(states.iter().copied());
        assert_eq!(any(&[Some(false), Some(true)]), Some(true));
        assert_eq!(any(&[Some(false), Some(false)]), Some(false));
        assert_eq!(any(&[Some(false), None]), None);
    }

    #[test]
    fn the_state_of_the_host_is_the_worst_thing_that_is_true() {
        let df = "Filesystem 1024-blocks Used Available Capacity Mounted on\n/dev/sda1 100 88 12 88% /\n";
        assert_eq!(disk_percent(df), Some(88));
        assert_eq!(disk_percent("df: error"), None);
        assert_eq!(host_state(Some(84), None), ("ok", vec![]));
        assert_eq!(host_state(Some(88), Some(true)).0, "attention");
        assert_eq!(host_state(Some(95), Some(true)).0, "unwell");
        assert_eq!(host_state(None, Some(true)).0, "unknown");
        let (state, reasons) = host_state(Some(88), Some(false));
        assert_eq!((state, reasons.len()), ("unwell", 2));
    }

    #[test]
    fn os_release_pretty_name_is_parsed() {
        let contents =
            Some("NAME=\"Arch Linux\"\nPRETTY_NAME=\"Arch Linux\"\nID=arch\n".to_string());
        assert_eq!(parse_os_release(&contents), Some("Arch Linux".to_string()));
    }

    #[test]
    fn os_release_missing_returns_none() {
        assert_eq!(parse_os_release(&None), None);
        assert_eq!(parse_os_release(&Some("ID=arch\n".to_string())), None);
    }

    #[test]
    fn ovh_config_says_what_is_set_and_nothing_else() {
        let cfg = ovh_config_from(&|key| match key {
            "OVH_HOSTNAME" => Some("kepler-node".into()),
            "OVH_USERNAME" => Some("root".into()),
            "OVH_LOCALE" => Some(" ".into()),
            _ => None,
        });
        assert_eq!(cfg.hostname.as_deref(), Some("kepler-node"));
        assert_eq!(cfg.username.as_deref(), Some("root"));
        assert_eq!(cfg.timezone, None);
        assert_eq!(cfg.locale, None);
        assert_eq!(cfg.default_branch, None);
    }

    #[test]
    fn provider_and_resource_type_validation() {
        assert!(validate_provider("ovh").is_ok());
        assert!(validate_provider("gcp").is_ok());
        assert!(validate_provider("aws").is_err());
        assert!(validate_resource_type("instance").is_ok());
        assert!(validate_resource_type("vm").is_err());
    }

    #[test]
    fn gcp_projects_report_env_or_not_configured() {
        let response = gcp_projects_from_env(&|_| None);
        assert!(!response.configured);
        assert!(response.projects.is_empty());

        let response = gcp_projects_from_env(&|key| match key {
            "GCP_PROJECT_ID" => Some("kepler-prod, kepler-stage".to_string()),
            _ => None,
        });
        assert!(response.configured);
        assert_eq!(
            response.projects,
            vec![
                GcpProject {
                    project_id: "kepler-prod".to_string(),
                    source: "environment".to_string()
                },
                GcpProject {
                    project_id: "kepler-stage".to_string(),
                    source: "environment".to_string()
                }
            ]
        );
    }

    #[test]
    fn status_collects_host_fields() {
        let status = collect_status();
        assert_eq!(status.status == "ok", status.reasons.is_empty());
        assert!(!status.hostname.is_empty());
        assert!(!status.kernel.is_empty());
        assert!(matches!(status.arch, true | false));
    }

    #[test]
    fn service_account_from_text_accepts_json_and_base64() {
        let json = r#"{"client_email":"sa@project.iam.gserviceaccount.com","private_key":"fake"}"#;
        assert!(service_account_from_text(json).is_some());
        let encoded = base64url(json.as_bytes());
        assert!(service_account_from_text(&encoded).is_some());
        assert!(service_account_from_text("not json at all").is_none());
        assert!(service_account_from_text("[1,2]").is_none());
    }

    fn base64url_decode(input: &str) -> Vec<u8> {
        URL_SAFE_NO_PAD.decode(input).expect("base64url decodes")
    }

    #[test]
    fn a_token_is_not_handed_to_a_credential_that_only_shares_the_email() {
        let cache = CloudCache::default();
        let email = "sa@project.iam.gserviceaccount.com";
        let owner = gcp_token_cache_key(email, "private key of the first organization");
        let other = gcp_token_cache_key(email, "private key of the second organization");
        assert_ne!(owner, other);
        let now = unix_now();
        cache.store_gcp_token(owner.clone(), "token-one".to_string(), now + 3600);
        assert_eq!(
            cache.cached_gcp_token(&owner, now).as_deref(),
            Some("token-one")
        );
        assert_eq!(cache.cached_gcp_token(&other, now), None);
        assert_eq!(cache.cached_gcp_token(&owner, now + 3600), None);
    }

    #[test]
    fn google_is_asked_at_google() {
        let google = GoogleEndpoints::default();
        for address in [google.token, google.compute, google.billing] {
            let host = address.strip_prefix("https://").unwrap_or_default();
            let host = host.split('/').next().unwrap_or_default();
            assert!(host.ends_with(".googleapis.com"), "{address}");
        }
    }

    #[test]
    fn a_page_token_keeps_its_signs_in_an_address() {
        assert_eq!(encode_segment("a+b/c="), "a%2Bb%2Fc%3D");
    }

    #[test]
    fn gcp_jwt_parts_are_well_formed() {
        let now = unix_now();
        let (header, claims) = gcp_jwt_parts(
            "sa@project.iam.gserviceaccount.com",
            "https://oauth2.googleapis.com/token",
            now,
        );
        let header_value: serde_json::Value =
            serde_json::from_slice(&base64url_decode(&header)).expect("header decodes");
        assert_eq!(
            header_value.get("alg").and_then(|value| value.as_str()),
            Some("RS256")
        );
        assert_eq!(
            header_value.get("typ").and_then(|value| value.as_str()),
            Some("JWT")
        );
        let claims_value: serde_json::Value =
            serde_json::from_slice(&base64url_decode(&claims)).expect("claims decode");
        assert_eq!(
            claims_value.get("iss").and_then(|value| value.as_str()),
            Some("sa@project.iam.gserviceaccount.com")
        );
        assert_eq!(
            claims_value.get("scope").and_then(|value| value.as_str()),
            Some(CLOUD_PLATFORM_SCOPE)
        );
        assert_eq!(
            claims_value.get("aud").and_then(|value| value.as_str()),
            Some("https://oauth2.googleapis.com/token")
        );
        assert_eq!(
            claims_value.get("iat").and_then(|value| value.as_i64()),
            Some(now)
        );
        assert_eq!(
            claims_value.get("exp").and_then(|value| value.as_i64()),
            Some(now + 3600)
        );
    }

    #[test]
    fn sign_rs256_rejects_invalid_key() {
        assert!(sign_rs256("not a key", b"message").is_err());
        assert!(sign_rs256("-----BEGIN PRIVATE KEY-----\nnot-base64-----\n", b"message").is_err());
    }

    #[test]
    fn parse_aggregated_instances_parses_zones() {
        let page = serde_json::json!({
            "items": {
                "zones/europe-west1-b": {
                    "instances": [
                        {
                            "name": "vm-one",
                            "status": "RUNNING",
                            "machineType": "projects/p/zones/europe-west1-b/machineTypes/n1-standard-1",
                            "networkInterfaces": [
                                {
                                    "networkIP": "10.0.0.1",
                                    "accessConfigs": [ { "natIP": "35.0.0.1" } ]
                                }
                            ],
                            "creationTimestamp": "2026-01-01T00:00:00Z"
                        },
                        {
                            "name": "vm-two",
                            "status": "TERMINATED",
                            "machineType": "projects/p/zones/europe-west1-b/machineTypes/e2-micro",
                            "networkInterfaces": [ { "networkIP": "10.0.0.2" } ]
                        }
                    ]
                },
                "zones/europe-west1-c": { "instances": [] }
            }
        });
        let instances = parse_aggregated_instances("kepler-prod", &page);
        assert_eq!(instances.len(), 2);
        assert_eq!(instances[0].name, "vm-one");
        assert_eq!(instances[0].zone, "europe-west1-b");
        assert_eq!(instances[0].status, "RUNNING");
        assert_eq!(instances[0].machine_type, "n1-standard-1");
        assert_eq!(instances[0].internal_ip.as_deref(), Some("10.0.0.1"));
        assert_eq!(instances[0].external_ip.as_deref(), Some("35.0.0.1"));
        assert_eq!(
            instances[0].creation_timestamp.as_deref(),
            Some("2026-01-01T00:00:00Z")
        );
        assert_eq!(instances[1].name, "vm-two");
        assert_eq!(instances[1].external_ip, None);
    }

    #[test]
    fn env_configured_projects_splits_and_trims() {
        let projects = env_configured_projects(&|key| match key {
            "GCP_PROJECT_ID" => Some("  kepler-prod , kepler-stage ".to_string()),
            _ => None,
        });
        assert_eq!(projects, vec!["kepler-prod", "kepler-stage"]);
    }

    #[test]
    fn env_configured_projects_absent_when_unset() {
        assert!(env_configured_projects(&|_| None).is_empty());
    }
}
