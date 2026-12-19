//! Web Push notifications (KEP-PUSH): standard VAPID + aes128gcm delivery with no third-party
//! messaging SDK. Only an id and a fixed short title leave the control plane; details are fetched
//! by the app after the click.

use std::sync::Arc;
use std::time::Duration;

use axum::{
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{delete, get, post},
    Json, Router,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use chrono::{DateTime, Utc};
use ring::{
    aead::{Aad, LessSafeKey, Nonce, UnboundKey, AES_128_GCM},
    agreement::{agree_ephemeral, EphemeralPrivateKey, UnparsedPublicKey, ECDH_P256},
    hmac,
    rand::SystemRandom,
    signature::{EcdsaKeyPair, KeyPair, ECDSA_P256_SHA256_FIXED_SIGNING},
};
use serde::{Deserialize, Serialize};
use sqlx::{PgPool, Row};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{
    api::{auth::node_error, guards},
    error::ApiError,
    state::AppState,
};

pub const EVENTS: [&str; 4] = [
    "run_finished",
    "run_failed",
    "needs_decision",
    "routine_limit",
];

fn event_title(event: &str) -> &'static str {
    match event {
        "run_finished" => "A run finished",
        "run_failed" => "A run failed",
        "needs_decision" => "A decision is waiting",
        "routine_limit" => "A routine hit its daily limit",
        "test" => "Kepler test notification",
        _ => "Kepler",
    }
}

pub fn event_payload(event: &str, notification_id: Uuid) -> serde_json::Value {
    serde_json::json!({
        "id": notification_id,
        "title": event_title(event),
    })
}

#[derive(Clone)]
pub struct PushService {
    inner: Arc<PushInner>,
}

struct PushInner {
    key_pair: EcdsaKeyPair,
    public_b64: String,
    subject: String,
    ephemeral: bool,
    client: reqwest::Client,
    retry_ms: u64,
}

struct ParsedVapid {
    key_pair: EcdsaKeyPair,
    public_b64: String,
}

fn parse_private_key(private_b64: &str) -> anyhow::Result<ParsedVapid> {
    let der = URL_SAFE_NO_PAD
        .decode(private_b64.trim())
        .map_err(|_| anyhow::anyhow!("KEPLER_VAPID_PRIVATE_KEY is not base64url"))?;
    let rng = SystemRandom::new();
    let key_pair = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &der, &rng)
        .map_err(|_| anyhow::anyhow!("KEPLER_VAPID_PRIVATE_KEY is not a P-256 PKCS8 key"))?;
    let public_key = key_pair.public_key().as_ref().to_vec();
    if public_key.len() != 65 || public_key.first() != Some(&0x04) {
        anyhow::bail!("VAPID public key is not an uncompressed P-256 point");
    }
    Ok(ParsedVapid {
        public_b64: URL_SAFE_NO_PAD.encode(&public_key),
        key_pair,
    })
}

fn parse_key_file(text: &str) -> anyhow::Result<Option<ParsedVapid>> {
    let mut private = None;
    for line in text.lines() {
        let line = line.trim();
        if let Some(value) = line.strip_prefix("KEPLER_VAPID_PRIVATE_KEY=") {
            private = Some(value.to_string());
        }
    }
    match private {
        Some(private) if !private.trim().is_empty() => Ok(Some(parse_private_key(&private)?)),
        _ => Ok(None),
    }
}

fn load_or_create_key_file(path: &std::path::Path) -> anyhow::Result<ParsedVapid> {
    if path.exists() {
        let text = std::fs::read_to_string(path)?;
        if let Some(keys) = parse_key_file(&text)? {
            return Ok(keys);
        }
    }
    let generated = generate_with_pkcs8()?;
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                let _ = std::fs::DirBuilder::new()
                    .recursive(true)
                    .mode(0o700)
                    .create(parent);
            }
            #[cfg(not(unix))]
            {
                let _ = std::fs::create_dir_all(parent);
            }
        }
    }
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    use std::io::Write as _;
    let mut file = options.open(path)?;
    file.write_all(format!("KEPLER_VAPID_PRIVATE_KEY={}\n", generated.private_b64).as_bytes())?;
    tracing::info!(path = %path.display(), "created VAPID key file");
    Ok(generated.parsed)
}

struct GeneratedKeys {
    private_b64: String,
    parsed: ParsedVapid,
}

fn generate_with_pkcs8() -> anyhow::Result<GeneratedKeys> {
    let rng = SystemRandom::new();
    let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &rng)
        .map_err(|_| anyhow::anyhow!("could not generate VAPID P-256 key"))?;
    let key_pair = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, pkcs8.as_ref(), &rng)
        .map_err(|_| anyhow::anyhow!("could not load generated VAPID key"))?;
    let public_key = key_pair.public_key().as_ref().to_vec();
    Ok(GeneratedKeys {
        private_b64: URL_SAFE_NO_PAD.encode(pkcs8.as_ref()),
        parsed: ParsedVapid {
            public_b64: URL_SAFE_NO_PAD.encode(&public_key),
            key_pair,
        },
    })
}

impl PushService {
    pub fn new() -> anyhow::Result<Self> {
        let (parsed, ephemeral) = if let Ok(private) = std::env::var("KEPLER_VAPID_PRIVATE_KEY") {
            if private.trim().is_empty() {
                (None, false)
            } else {
                let parsed = parse_private_key(&private)?;
                if let Ok(expected) = std::env::var("KEPLER_VAPID_PUBLIC_KEY") {
                    if !expected.trim().is_empty() && expected.trim() != parsed.public_b64 {
                        anyhow::bail!(
                            "KEPLER_VAPID_PUBLIC_KEY does not match KEPLER_VAPID_PRIVATE_KEY"
                        );
                    }
                }
                (Some(parsed), false)
            }
        } else {
            (None, false)
        };
        let (parsed, ephemeral) = match parsed {
            Some(parsed) => (parsed, ephemeral),
            None => {
                if let Ok(path) = std::env::var("KEPLER_VAPID_KEY_FILE") {
                    if !path.trim().is_empty() {
                        (
                            load_or_create_key_file(std::path::Path::new(path.trim()))?,
                            false,
                        )
                    } else {
                        (generate_with_pkcs8()?.parsed, true)
                    }
                } else {
                    (generate_with_pkcs8()?.parsed, true)
                }
            }
        };
        if ephemeral {
            tracing::warn!(
                "no KEPLER_VAPID_PRIVATE_KEY or KEPLER_VAPID_KEY_FILE configured; \
                 Web Push uses an ephemeral VAPID key and subscriptions stop working after restart"
            );
        }
        let subject = std::env::var("KEPLER_VAPID_SUBJECT")
            .ok()
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| "mailto:owner@kepler.local".to_string());
        let retry_ms = std::env::var("KEPLER_PUSH_RETRY_MS")
            .ok()
            .and_then(|value| value.parse::<u64>().ok())
            .unwrap_or(250);
        // A push endpoint is a fixed URL the browser gave us; following a redirect would let it send the
        // server's request somewhere else.
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(5))
            .redirect(reqwest::redirect::Policy::none())
            .build()?;
        Ok(Self {
            inner: Arc::new(PushInner {
                key_pair: parsed.key_pair,
                public_b64: parsed.public_b64,
                subject,
                ephemeral,
                client,
                retry_ms,
            }),
        })
    }

    pub fn public_key(&self) -> String {
        self.inner.public_b64.clone()
    }

    pub fn is_ephemeral(&self) -> bool {
        self.inner.ephemeral
    }

    fn vapid_header(&self, audience: &str) -> anyhow::Result<String> {
        let header = URL_SAFE_NO_PAD.encode(br#"{"typ":"JWT","alg":"ES256"}"#);
        let now = Utc::now().timestamp();
        let claims = serde_json::json!({
            "aud": audience,
            "exp": now + 12 * 60 * 60,
            "sub": self.inner.subject,
        });
        let payload = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&claims)?);
        let signing_input = format!("{header}.{payload}");
        let rng = SystemRandom::new();
        let signature = self
            .inner
            .key_pair
            .sign(&rng, signing_input.as_bytes())
            .map_err(|_| anyhow::anyhow!("could not sign VAPID token"))?;
        let token = format!(
            "{signing_input}.{}",
            URL_SAFE_NO_PAD.encode(signature.as_ref())
        );
        Ok(format!("vapid t={token}, k={}", self.inner.public_b64))
    }

    async fn send_once(
        &self,
        endpoint: &str,
        p256dh: &str,
        auth: &str,
        payload: &serde_json::Value,
    ) -> anyhow::Result<SendOutcome> {
        let parsed = reqwest::Url::parse(endpoint)?;
        let audience = parsed.origin().ascii_serialization();
        let authorization = self.vapid_header(&audience)?;
        let plaintext = serde_json::to_vec(payload)?;
        let body = encrypt_web_push(p256dh, auth, &plaintext)?;
        let response = self
            .inner
            .client
            .post(parsed)
            .header("Authorization", authorization)
            .header("TTL", "86400")
            .header("Urgency", "normal")
            .header("Content-Encoding", "aes128gcm")
            .header("Content-Type", "application/octet-stream")
            .body(body)
            .send()
            .await;
        match response {
            Ok(response) => {
                let status = response.status().as_u16();
                if response.status().is_success() {
                    Ok(SendOutcome::Delivered)
                } else if status == 404 || status == 410 {
                    Ok(SendOutcome::Gone)
                } else if status == 429 || response.status().is_server_error() {
                    Ok(SendOutcome::Retryable)
                } else {
                    Ok(SendOutcome::Failed)
                }
            }
            Err(_) => Ok(SendOutcome::Network),
        }
    }

    async fn deliver(
        &self,
        endpoint: &str,
        p256dh: &str,
        auth: &str,
        payload: &serde_json::Value,
    ) -> anyhow::Result<SendOutcome> {
        let mut attempt = 0u32;
        loop {
            let outcome = self.send_once(endpoint, p256dh, auth, payload).await?;
            let retryable = matches!(outcome, SendOutcome::Retryable | SendOutcome::Network);
            if retryable && attempt < 2 {
                let delay = self.inner.retry_ms.saturating_mul(1u64 << attempt);
                tokio::time::sleep(Duration::from_millis(delay)).await;
                attempt += 1;
                continue;
            }
            return Ok(outcome);
        }
    }
}

enum SendOutcome {
    Delivered,
    Gone,
    Retryable,
    Failed,
    Network,
}

impl SendOutcome {
    fn kind(&self) -> &'static str {
        match self {
            SendOutcome::Delivered => "sent",
            SendOutcome::Gone => "gone",
            SendOutcome::Retryable | SendOutcome::Network | SendOutcome::Failed => "failed",
        }
    }
}

fn hkdf_sha256(salt: &[u8], ikm: &[u8], info: &[u8], len: usize) -> anyhow::Result<Vec<u8>> {
    let salt_key = hmac::Key::new(hmac::HMAC_SHA256, salt);
    let prk = hmac::sign(&salt_key, ikm);
    let prk_key = hmac::Key::new(hmac::HMAC_SHA256, prk.as_ref());
    let mut output = Vec::new();
    let mut previous: Vec<u8> = Vec::new();
    let mut counter = 1u8;
    while output.len() < len {
        let mut data = previous.clone();
        data.extend_from_slice(info);
        data.push(counter);
        let block = hmac::sign(&prk_key, &data);
        output.extend_from_slice(block.as_ref());
        previous = block.as_ref().to_vec();
        counter = counter
            .checked_add(1)
            .ok_or_else(|| anyhow::anyhow!("HKDF output too large"))?;
    }
    output.truncate(len);
    Ok(output)
}

fn decode_b64url(value: &str, what: &str) -> anyhow::Result<Vec<u8>> {
    URL_SAFE_NO_PAD
        .decode(value.trim())
        .map_err(|_| anyhow::anyhow!("{what} is not valid base64url"))
}

/// RFC 8291 / RFC 8188 aes128gcm encryption of one Web Push payload.
pub fn encrypt_web_push(p256dh: &str, auth: &str, plaintext: &[u8]) -> anyhow::Result<Vec<u8>> {
    let ua_public = decode_b64url(p256dh, "p256dh")?;
    if ua_public.len() != 65 || ua_public.first() != Some(&0x04) {
        anyhow::bail!("p256dh must be an uncompressed P-256 public key");
    }
    let auth_secret = decode_b64url(auth, "auth")?;
    if auth_secret.len() != 16 {
        anyhow::bail!("auth must be 16 bytes");
    }
    let rng = SystemRandom::new();
    let ephemeral = EphemeralPrivateKey::generate(&ECDH_P256, &rng)
        .map_err(|_| anyhow::anyhow!("could not generate ephemeral ECDH key"))?;
    let as_public = ephemeral
        .compute_public_key()
        .map_err(|_| anyhow::anyhow!("could not compute ephemeral public key"))?
        .as_ref()
        .to_vec();
    let peer = UnparsedPublicKey::new(&ECDH_P256, ua_public.as_slice());
    let ecdh_secret = agree_ephemeral(ephemeral, &peer, |secret| secret.to_vec())
        .map_err(|_| anyhow::anyhow!("could not agree with subscription public key"))?;

    let mut auth_info = b"WebPush: info\x00".to_vec();
    auth_info.extend_from_slice(&ua_public);
    auth_info.extend_from_slice(&as_public);
    let ikm = hkdf_sha256(&auth_secret, &ecdh_secret, &auth_info, 32)?;

    let mut salt = [0u8; 16];
    ring::rand::SecureRandom::fill(&rng, &mut salt)
        .map_err(|_| anyhow::anyhow!("could not generate push salt"))?;
    let cek = hkdf_sha256(&salt, &ikm, b"Content-Encoding: aes128gcm\x00", 16)?;
    let nonce = hkdf_sha256(&salt, &ikm, b"Content-Encoding: nonce\x00", 12)?;
    let nonce_bytes: [u8; 12] = nonce
        .try_into()
        .map_err(|_| anyhow::anyhow!("nonce length"))?;
    let key = LessSafeKey::new(
        UnboundKey::new(&AES_128_GCM, &cek)
            .map_err(|_| anyhow::anyhow!("could not build AES-128-GCM key"))?,
    );
    let mut record = plaintext.to_vec();
    record.push(0x02);
    key.seal_in_place_append_tag(
        Nonce::assume_unique_for_key(nonce_bytes),
        Aad::empty(),
        &mut record,
    )
    .map_err(|_| anyhow::anyhow!("could not encrypt push payload"))?;

    let mut body = Vec::with_capacity(16 + 4 + 1 + 65 + record.len());
    body.extend_from_slice(&salt);
    body.extend_from_slice(&4096u32.to_be_bytes());
    body.push(65);
    body.extend_from_slice(&as_public);
    body.extend_from_slice(&record);
    Ok(body)
}

// --- persistence and HTTP surface ---

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct PushConfigResponse {
    pub enabled: bool,
    #[serde(rename = "publicKey")]
    pub public_key: String,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct PushSubscriptionRecord {
    pub id: Uuid,
    pub endpoint: String,
    #[serde(rename = "userAgent")]
    pub user_agent: Option<String>,
    #[serde(rename = "createdAt")]
    pub created_at: DateTime<Utc>,
    #[serde(rename = "updatedAt")]
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct PushSubscriptionListResponse {
    pub subscriptions: Vec<PushSubscriptionRecord>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct PushKeysPayload {
    pub p256dh: String,
    pub auth: String,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct SubscribePushPayload {
    pub endpoint: String,
    pub keys: PushKeysPayload,
    #[serde(default, rename = "userAgent")]
    pub user_agent: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct PushPreferences {
    #[serde(rename = "runFinished")]
    pub run_finished: bool,
    #[serde(rename = "runFailed")]
    pub run_failed: bool,
    #[serde(rename = "needsDecision")]
    pub needs_decision: bool,
    #[serde(rename = "routineLimit")]
    pub routine_limit: bool,
}

impl Default for PushPreferences {
    fn default() -> Self {
        Self {
            run_finished: true,
            run_failed: true,
            needs_decision: true,
            routine_limit: true,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct PushPreferencesResponse {
    pub preferences: PushPreferences,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct PatchPushPreferencesPayload {
    #[serde(default, rename = "runFinished")]
    pub run_finished: Option<bool>,
    #[serde(default, rename = "runFailed")]
    pub run_failed: Option<bool>,
    #[serde(default, rename = "needsDecision")]
    pub needs_decision: Option<bool>,
    #[serde(default, rename = "routineLimit")]
    pub routine_limit: Option<bool>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct PushTestResponse {
    #[serde(rename = "notificationId")]
    pub notification_id: Uuid,
    pub sent: usize,
    pub gone: usize,
    pub failed: usize,
}

struct SubscriptionRow {
    id: Uuid,
    endpoint: String,
    p256dh: String,
    auth: String,
}

fn map_subscription(row: &sqlx::postgres::PgRow) -> anyhow::Result<PushSubscriptionRecord> {
    Ok(PushSubscriptionRecord {
        id: row.try_get("id")?,
        endpoint: row.try_get("endpoint")?,
        user_agent: row.try_get("user_agent")?,
        created_at: row.try_get("created_at")?,
        updated_at: row.try_get("updated_at")?,
    })
}

async fn load_preferences(pool: &PgPool, user_id: Uuid) -> anyhow::Result<PushPreferences> {
    let row = sqlx::query(
        "SELECT run_finished, run_failed, needs_decision, routine_limit \
         FROM push_preferences WHERE user_id = $1",
    )
    .bind(user_id)
    .fetch_optional(pool)
    .await?;
    Ok(match row {
        Some(row) => PushPreferences {
            run_finished: row.try_get("run_finished")?,
            run_failed: row.try_get("run_failed")?,
            needs_decision: row.try_get("needs_decision")?,
            routine_limit: row.try_get("routine_limit")?,
        },
        None => PushPreferences::default(),
    })
}

async fn save_preferences(
    pool: &PgPool,
    user_id: Uuid,
    patch: PatchPushPreferencesPayload,
) -> anyhow::Result<PushPreferences> {
    let current = load_preferences(pool, user_id).await?;
    let next = PushPreferences {
        run_finished: patch.run_finished.unwrap_or(current.run_finished),
        run_failed: patch.run_failed.unwrap_or(current.run_failed),
        needs_decision: patch.needs_decision.unwrap_or(current.needs_decision),
        routine_limit: patch.routine_limit.unwrap_or(current.routine_limit),
    };
    sqlx::query(
        "INSERT INTO push_preferences \
            (user_id, run_finished, run_failed, needs_decision, routine_limit, updated_at) \
         VALUES ($1, $2, $3, $4, $5, now()) \
         ON CONFLICT (user_id) DO UPDATE SET \
            run_finished = EXCLUDED.run_finished, \
            run_failed = EXCLUDED.run_failed, \
            needs_decision = EXCLUDED.needs_decision, \
            routine_limit = EXCLUDED.routine_limit, \
            updated_at = now()",
    )
    .bind(user_id)
    .bind(next.run_finished)
    .bind(next.run_failed)
    .bind(next.needs_decision)
    .bind(next.routine_limit)
    .execute(pool)
    .await?;
    Ok(next)
}

fn preference_column(event: &str) -> Option<&'static str> {
    match event {
        "run_finished" => Some("run_finished"),
        "run_failed" => Some("run_failed"),
        "needs_decision" => Some("needs_decision"),
        "routine_limit" => Some("routine_limit"),
        _ => None,
    }
}

async fn subscriptions_for_event(
    pool: &PgPool,
    organization_id: Uuid,
    event: &str,
    user_id: Option<Uuid>,
) -> anyhow::Result<Vec<SubscriptionRow>> {
    let preference = preference_column(event);
    let sql = match preference {
        Some(column) => format!(
            "SELECT s.id, s.endpoint, s.p256dh, s.auth \
             FROM push_subscriptions s \
             LEFT JOIN push_preferences p ON p.user_id = s.user_id \
             WHERE s.organization_id = $1 AND ($2::uuid IS NULL OR s.user_id = $2) \
               AND COALESCE(p.{column}, true) \
             ORDER BY s.created_at ASC"
        ),
        None => "SELECT s.id, s.endpoint, s.p256dh, s.auth \
                 FROM push_subscriptions s \
                 WHERE s.organization_id = $1 AND ($2::uuid IS NULL OR s.user_id = $2) \
                 ORDER BY s.created_at ASC"
            .to_string(),
    };
    let rows = sqlx::query(&sql)
        .bind(organization_id)
        .bind(user_id)
        .fetch_all(pool)
        .await?;
    rows.into_iter()
        .map(|row| {
            Ok(SubscriptionRow {
                id: row.try_get("id")?,
                endpoint: row.try_get("endpoint")?,
                p256dh: row.try_get("p256dh")?,
                auth: row.try_get("auth")?,
            })
        })
        .collect()
}

struct DeliverySummary {
    sent: usize,
    gone: usize,
    failed: usize,
}

async fn deliver_subscriptions(
    state: &AppState,
    organization_id: Uuid,
    event: &str,
    notification_id: Uuid,
    user_id: Option<Uuid>,
) -> anyhow::Result<DeliverySummary> {
    let subscriptions = subscriptions_for_event(&state.db, organization_id, event, user_id).await?;
    let payload = event_payload(event, notification_id);
    let mut summary = DeliverySummary {
        sent: 0,
        gone: 0,
        failed: 0,
    };
    for subscription in subscriptions {
        let outcome = state
            .push
            .deliver(
                &subscription.endpoint,
                &subscription.p256dh,
                &subscription.auth,
                &payload,
            )
            .await;
        match outcome {
            Ok(outcome) => match outcome.kind() {
                "sent" => summary.sent += 1,
                "gone" => {
                    summary.gone += 1;
                    let _ = sqlx::query("DELETE FROM push_subscriptions WHERE id = $1")
                        .bind(subscription.id)
                        .execute(&state.db)
                        .await;
                }
                _ => summary.failed += 1,
            },
            Err(error) => {
                summary.failed += 1;
                tracing::warn!(%error, subscription = %subscription.id, "push send failed");
            }
        }
    }
    Ok(summary)
}

pub(crate) async fn dispatch_event(
    state: &AppState,
    organization_id: Uuid,
    event: &'static str,
    notification_id: Uuid,
) {
    if let Err(error) =
        deliver_subscriptions(state, organization_id, event, notification_id, None).await
    {
        tracing::warn!(%error, event, "push event delivery failed");
    }
}

pub(crate) fn enqueue_for_notification(
    state: &AppState,
    organization_id: Uuid,
    kind: &str,
    entity_type: Option<&str>,
    notification_id: Uuid,
) {
    let event = match kind {
        "finished" => "run_finished",
        "failed" => "run_failed",
        "needs_you" => "needs_decision",
        "info" if entity_type == Some("routine") => "routine_limit",
        _ => return,
    };
    let state = state.clone();
    tokio::spawn(async move {
        dispatch_event(&state, organization_id, event, notification_id).await;
    });
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/push/config", get(push_config))
        .route(
            "/api/v1/push/subscriptions",
            get(list_subscriptions).post(subscribe),
        )
        .route(
            "/api/v1/push/subscriptions/{subscription_id}",
            delete(unsubscribe),
        )
        .route("/api/v1/push/test", post(send_test_push))
        .route(
            "/api/v1/push/preferences",
            get(get_preferences).patch(patch_preferences),
        )
}

#[utoipa::path(
    get,
    path = "/api/v1/push/config",
    tag = "push",
    responses(
        (status = 200, description = "Web Push public configuration", body = PushConfigResponse)
    )
)]
pub async fn push_config(State(state): State<AppState>) -> Json<PushConfigResponse> {
    Json(PushConfigResponse {
        enabled: true,
        public_key: state.push.public_key(),
    })
}

#[utoipa::path(
    get,
    path = "/api/v1/push/subscriptions",
    tag = "push",
    responses(
        (status = 200, description = "Current user's push devices", body = PushSubscriptionListResponse),
        (status = 401, description = "Unauthorized", body = ApiError)
    )
)]
pub async fn list_subscriptions(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<PushSubscriptionListResponse>, ApiError> {
    let context = guards::require_auth_context(&state, &headers).await?;
    let rows = sqlx::query(
        "SELECT id, endpoint, user_agent, created_at, updated_at \
         FROM push_subscriptions \
         WHERE organization_id = $1 AND user_id = $2 \
         ORDER BY created_at DESC",
    )
    .bind(context.organization.id)
    .bind(context.user.id)
    .fetch_all(&state.db)
    .await
    .map_err(ApiError::internal)?;
    let subscriptions = rows
        .iter()
        .map(map_subscription)
        .collect::<anyhow::Result<Vec<_>>>()
        .map_err(ApiError::internal)?;
    Ok(Json(PushSubscriptionListResponse { subscriptions }))
}

#[utoipa::path(
    post,
    path = "/api/v1/push/subscriptions",
    tag = "push",
    request_body = SubscribePushPayload,
    responses(
        (status = 201, description = "Push device subscribed", body = PushSubscriptionRecord),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 422, description = "Invalid subscription", body = ApiError)
    )
)]
pub async fn subscribe(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<SubscribePushPayload>,
) -> Response {
    let context = match guards::require_auth_context(&state, &headers).await {
        Ok(context) => context,
        Err(error) => return error.into_response(),
    };
    let endpoint = payload.endpoint.trim().to_string();
    if endpoint.is_empty() || endpoint.len() > 4096 {
        return ApiError::validation("Push endpoint is required").into_response();
    }
    if let Err(message) = crate::store_core::urls::validate_external_url(
        &endpoint,
        crate::store_core::urls::allow_private_from_env(),
    ) {
        return ApiError::validation(message).into_response();
    }
    let p256dh = payload.keys.p256dh.trim().to_string();
    let auth = payload.keys.auth.trim().to_string();
    match decode_b64url(&p256dh, "p256dh") {
        Ok(bytes) if bytes.len() == 65 && bytes.first() == Some(&0x04) => {}
        _ => return ApiError::validation("Invalid p256dh key").into_response(),
    }
    match decode_b64url(&auth, "auth") {
        Ok(bytes) if bytes.len() == 16 => {}
        _ => return ApiError::validation("Invalid auth secret").into_response(),
    }
    let user_agent = payload
        .user_agent
        .as_deref()
        .map(|value| value.trim().chars().take(200).collect::<String>())
        .filter(|value| !value.is_empty());
    let row = sqlx::query(
        "INSERT INTO push_subscriptions \
            (organization_id, user_id, endpoint, p256dh, auth, user_agent) \
         VALUES ($1, $2, $3, $4, $5, $6) \
         ON CONFLICT (user_id, endpoint) DO UPDATE SET \
            organization_id = EXCLUDED.organization_id, \
            p256dh = EXCLUDED.p256dh, \
            auth = EXCLUDED.auth, \
            user_agent = COALESCE(EXCLUDED.user_agent, push_subscriptions.user_agent), \
            updated_at = now() \
         RETURNING id, endpoint, user_agent, created_at, updated_at",
    )
    .bind(context.organization.id)
    .bind(context.user.id)
    .bind(&endpoint)
    .bind(&p256dh)
    .bind(&auth)
    .bind(&user_agent)
    .fetch_one(&state.db)
    .await;
    let row = match row {
        Ok(row) => row,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    if let Err(error) = sqlx::query(
        "INSERT INTO push_preferences (user_id) VALUES ($1) ON CONFLICT (user_id) DO NOTHING",
    )
    .bind(context.user.id)
    .execute(&state.db)
    .await
    {
        return ApiError::internal(error).into_response();
    }
    match map_subscription(&row) {
        Ok(record) => (axum::http::StatusCode::CREATED, Json(record)).into_response(),
        Err(error) => ApiError::internal(error).into_response(),
    }
}

#[utoipa::path(
    delete,
    path = "/api/v1/push/subscriptions/{subscription_id}",
    tag = "push",
    params(("subscription_id" = Uuid, Path, description = "Push subscription identifier")),
    responses(
        (status = 200, description = "Push device removed", body = crate::api::auth::OkResponse),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 404, description = "Subscription not found", body = crate::api::auth::NodeErrorBody)
    )
)]
pub async fn unsubscribe(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(subscription_id): Path<Uuid>,
) -> Response {
    let context = match guards::require_auth_context(&state, &headers).await {
        Ok(context) => context,
        Err(error) => return error.into_response(),
    };
    let changed = match sqlx::query(
        "DELETE FROM push_subscriptions \
         WHERE id = $1 AND user_id = $2 AND organization_id = $3",
    )
    .bind(subscription_id)
    .bind(context.user.id)
    .bind(context.organization.id)
    .execute(&state.db)
    .await
    {
        Ok(result) => result.rows_affected(),
        Err(error) => return ApiError::internal(error).into_response(),
    };
    if changed == 0 {
        return node_error(StatusCode::NOT_FOUND, "Subscription not found");
    }
    Json(crate::api::auth::OkResponse { ok: true }).into_response()
}

#[utoipa::path(
    get,
    path = "/api/v1/push/preferences",
    tag = "push",
    responses(
        (status = 200, description = "Web Push event preferences", body = PushPreferencesResponse),
        (status = 401, description = "Unauthorized", body = ApiError)
    )
)]
pub async fn get_preferences(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<PushPreferencesResponse>, ApiError> {
    let context = guards::require_auth_context(&state, &headers).await?;
    let preferences = load_preferences(&state.db, context.user.id)
        .await
        .map_err(ApiError::internal)?;
    Ok(Json(PushPreferencesResponse { preferences }))
}

#[utoipa::path(
    patch,
    path = "/api/v1/push/preferences",
    tag = "push",
    request_body = PatchPushPreferencesPayload,
    responses(
        (status = 200, description = "Web Push event preferences", body = PushPreferencesResponse),
        (status = 401, description = "Unauthorized", body = ApiError)
    )
)]
pub async fn patch_preferences(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<PatchPushPreferencesPayload>,
) -> Result<Json<PushPreferencesResponse>, ApiError> {
    let context = guards::require_auth_context(&state, &headers).await?;
    let preferences = save_preferences(&state.db, context.user.id, payload)
        .await
        .map_err(ApiError::internal)?;
    Ok(Json(PushPreferencesResponse { preferences }))
}

#[utoipa::path(
    post,
    path = "/api/v1/push/test",
    tag = "push",
    responses(
        (status = 200, description = "Test push sent", body = PushTestResponse),
        (status = 401, description = "Unauthorized", body = ApiError)
    )
)]
pub async fn send_test_push(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let context = match guards::require_auth_context(&state, &headers).await {
        Ok(context) => context,
        Err(error) => return error.into_response(),
    };
    let notification = match crate::inbox::add_notification(
        &state,
        context.organization.id,
        crate::inbox::NewNotification {
            source: "system",
            severity: "info",
            kind: "info",
            title: "Kepler test notification".to_string(),
            body: "Sent from the Push notifications panel.".to_string(),
            project_id: None,
            task_id: None,
            session_id: None,
            approval_id: None,
            workspace_id: None,
            entity_type: Some("push_test".to_string()),
            entity_id: None,
            assigned_user_id: Some(context.user.id),
            mentioned_user_ids: Vec::new(),
        },
    )
    .await
    {
        Ok(notification) => notification,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    let summary = match deliver_subscriptions(
        &state,
        context.organization.id,
        "test",
        notification.id,
        Some(context.user.id),
    )
    .await
    {
        Ok(summary) => summary,
        Err(error) => return ApiError::internal(error).into_response(),
    };
    Json(PushTestResponse {
        notification_id: notification.id,
        sent: summary.sent,
        gone: summary.gone,
        failed: summary.failed,
    })
    .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn event_payload_carries_only_id_and_a_fixed_title() {
        let id = Uuid::new_v4();
        let payload = event_payload("run_finished", id);
        assert_eq!(payload["id"], id.to_string());
        assert_eq!(payload["title"], "A run finished");
        assert_eq!(payload.as_object().expect("object").len(), 2);
    }

    #[test]
    fn generated_vapid_private_key_loads_the_same_public_key() {
        let generated = generate_with_pkcs8().expect("vapid");
        let parsed = parse_private_key(&generated.private_b64).expect("parse");
        assert_eq!(generated.parsed.public_b64, parsed.public_b64);
        let bytes = decode_b64url(&parsed.public_b64, "public").expect("decode");
        assert_eq!(bytes.len(), 65);
        assert_eq!(bytes[0], 0x04);
    }

    #[test]
    fn web_push_encryption_round_trips_with_the_subscription_key() {
        let rng = SystemRandom::new();
        let ua_private = EphemeralPrivateKey::generate(&ECDH_P256, &rng).expect("ua key");
        let ua_public = ua_private
            .compute_public_key()
            .expect("public")
            .as_ref()
            .to_vec();
        let mut auth = [0u8; 16];
        ring::rand::SecureRandom::fill(&rng, &mut auth).expect("auth");
        let p256dh_b64 = URL_SAFE_NO_PAD.encode(&ua_public);
        let auth_b64 = URL_SAFE_NO_PAD.encode(auth);
        let plaintext =
            br#"{"id":"00000000-0000-0000-0000-000000000001","title":"A run finished"}"#;
        let body = encrypt_web_push(&p256dh_b64, &auth_b64, plaintext).expect("encrypt");
        assert_eq!(&body[20..21], &[65]);
        let salt = &body[0..16];
        let as_public = &body[21..86];
        let mut record = body[86..].to_vec();
        let peer = UnparsedPublicKey::new(&ECDH_P256, as_public);
        let shared = agree_ephemeral(ua_private, &peer, |secret| secret.to_vec()).expect("agree");
        let mut auth_info = b"WebPush: info\x00".to_vec();
        auth_info.extend_from_slice(&ua_public);
        auth_info.extend_from_slice(as_public);
        let ikm = hkdf_sha256(&auth, &shared, &auth_info, 32).expect("ikm");
        let cek = hkdf_sha256(salt, &ikm, b"Content-Encoding: aes128gcm\x00", 16).expect("cek");
        let nonce = hkdf_sha256(salt, &ikm, b"Content-Encoding: nonce\x00", 12).expect("nonce");
        let nonce_bytes: [u8; 12] = nonce.try_into().expect("nonce bytes");
        let key = LessSafeKey::new(UnboundKey::new(&AES_128_GCM, &cek).expect("key"));
        let plain = key
            .open_in_place(
                Nonce::assume_unique_for_key(nonce_bytes),
                Aad::empty(),
                &mut record,
            )
            .expect("decrypt");
        assert_eq!(&plain[..plain.len() - 1], plaintext);
        assert_eq!(plain[plain.len() - 1], 0x02);
    }

    #[test]
    fn hkdf_matches_rfc5869_vector() {
        let ikm = [0x0bu8; 22];
        let salt: Vec<u8> = (0x00u8..=0x0c).collect();
        let info: Vec<u8> = (0xf0u8..=0xf9).collect();
        let out = hkdf_sha256(&salt, &ikm, &info, 42).expect("hkdf");
        assert_eq!(
            out,
            vec![
                0x3c, 0xb2, 0x5f, 0x25, 0xfa, 0xac, 0xd5, 0x7a, 0x90, 0x43, 0x4f, 0x64, 0xd0, 0x36,
                0x2f, 0x2a, 0x2d, 0x2d, 0x0a, 0x90, 0xcf, 0x1a, 0x5a, 0x4c, 0x5d, 0xb0, 0x2d, 0x56,
                0xec, 0xc4, 0xc5, 0xbf, 0x34, 0x00, 0x72, 0x08, 0xd5, 0xb8, 0x87, 0x18, 0x58, 0x65,
            ]
        );
    }
}
