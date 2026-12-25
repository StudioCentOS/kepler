//! Machines on Google Cloud: what can be made, what it costs, making it, and its life after.
//!
//! A machine costs money, so the price is read again when it is made and has to be the one the person
//! accepted. Only an owner or an admin gets here, with a key stored by their organization: the key of the
//! deployment environment reads, and never spends.

use std::time::Duration;

use axum::{
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    routing::{delete, get, post},
    Json, Router,
};
use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use super::{
    encode_segment, gcp_service_token, limit, prices, project_instances, service_account_from_text,
    signed_in, GcpInstance,
};
use crate::{
    audit::{audit_best_effort, NewAudit},
    auth::AuthContext,
    error::ApiError,
    state::AppState,
};

const COMFYUI: &str = include_str!("comfyui-arch.sh");
/// Google stops a machine by itself after this long at the most: 120 days.
const MOST_HOURS: u32 = 2880;
/// How long an answer waits for Google to say how it went. After that the job goes on being followed.
const PATIENCE: usize = 20;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/cloud/gcp/options", get(machine_options))
        .route("/api/v1/cloud/gcp/price", post(machine_price))
        .route("/api/v1/cloud/gcp/machines", post(create_machine))
        .route("/api/v1/cloud/gcp/machines/{name}", delete(delete_machine))
        .route(
            "/api/v1/cloud/gcp/machines/{name}/{action}",
            post(change_machine),
        )
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct MachineSpec {
    pub project: String,
    pub name: String,
    pub zone: String,
    pub machine_type: String,
    /// `projects/<project>/global/images/family/<family>`, or one image by name.
    pub image: String,
    pub disk_gb: u32,
    pub disk_type: String,
    #[serde(default)]
    pub gpu: Option<String>,
    #[serde(default)]
    pub gpu_count: Option<u32>,
    /// Cheaper, and Google can stop it at any time.
    #[serde(default)]
    pub spot: bool,
    /// Google stops the machine after these hours.
    #[serde(default)]
    pub stop_after_hours: Option<u32>,
    #[serde(default)]
    pub public_address: bool,
    #[serde(default)]
    pub ssh_key: Option<String>,
    /// A ready setup, from the `profiles` of the options.
    #[serde(default)]
    pub profile: Option<String>,
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct CreateMachinePayload {
    #[serde(flatten)]
    pub machine: MachineSpec,
    /// The hourly price the person saw and accepted.
    pub accepted_hourly: f64,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct MachinePrice {
    pub currency: String,
    pub hourly: f64,
    pub monthly: f64,
    /// The most it can cost before it stops by itself, disk included.
    pub until_stop: Option<f64>,
    pub lines: Vec<prices::PriceLine>,
    pub not_counted: Vec<String>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct MachineProfile {
    pub id: String,
    pub name: String,
    pub description: String,
    pub machine_type: String,
    pub gpu: String,
    pub disk_gb: u32,
    pub disk_type: String,
    pub image: String,
    pub port: u16,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct MachineType {
    pub name: String,
    pub cpus: u32,
    pub memory_gb: f64,
    /// The GPU that comes with it: this machine takes no other.
    pub gpu: Option<String>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct MachineGpu {
    pub name: String,
    pub label: String,
    pub most: u32,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct MachineQuota {
    pub metric: String,
    pub used: f64,
    pub limit: f64,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct MachineImage {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct MachineOptions {
    pub project: String,
    pub zones: Vec<String>,
    pub images: Vec<MachineImage>,
    pub profiles: Vec<MachineProfile>,
    /// Empty until a zone is chosen, like the two after it.
    pub machine_types: Vec<MachineType>,
    pub gpus: Vec<MachineGpu>,
    pub quotas: Vec<MachineQuota>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct MachineChange {
    pub name: String,
    pub project: String,
    pub zone: String,
    /// `succeeded`, or `running` while Google is still at it.
    pub status: String,
    /// How to reach what a profile starts.
    pub open_with: Option<String>,
}

#[derive(Debug, Clone, Deserialize, IntoParams)]
pub struct OptionsQuery {
    /// The project of the key when absent.
    pub project: Option<String>,
    pub zone: Option<String>,
}

#[derive(Debug, Clone, Deserialize, IntoParams)]
pub struct PlaceQuery {
    pub project: String,
    pub zone: String,
}

#[derive(Debug, Clone, Deserialize, IntoParams)]
pub struct DeleteQuery {
    pub project: String,
    pub zone: String,
    /// The name of the machine, written again by the person who deletes it.
    pub confirm: String,
}

fn profiles() -> Vec<MachineProfile> {
    vec![MachineProfile {
        id: "comfyui-wan22".to_string(),
        name: "ComfyUI and Wan 2.2 5B".to_string(),
        description: "Images and video: Arch Linux, NVIDIA driver, ComfyUI and the Wan 2.2 5B models, reached only through SSH.".to_string(),
        machine_type: "n1-standard-8".to_string(),
        gpu: "nvidia-tesla-t4".to_string(),
        disk_gb: 150,
        disk_type: "pd-balanced".to_string(),
        image: "projects/arch-linux-gce/global/images/family/arch".to_string(),
        port: 8188,
    }]
}

fn public_images() -> Vec<MachineImage> {
    [
        (
            "Debian 12",
            "projects/debian-cloud/global/images/family/debian-12",
        ),
        (
            "Ubuntu 24.04 LTS",
            "projects/ubuntu-os-cloud/global/images/family/ubuntu-2404-lts-amd64",
        ),
        (
            "Arch Linux",
            "projects/arch-linux-gce/global/images/family/arch",
        ),
    ]
    .into_iter()
    .map(|(name, id)| MachineImage {
        id: id.to_string(),
        name: name.to_string(),
    })
    .collect()
}

/// The names Google accepts for machines, projects, zones and types: they also go into addresses.
pub(super) fn is_name(text: &str) -> bool {
    text.len() <= 63
        && text.starts_with(|first: char| first.is_ascii_lowercase())
        && !text.ends_with('-')
        && text
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

fn is_image(text: &str) -> bool {
    let parts: Vec<&str> = text.split('/').collect();
    match parts.as_slice() {
        ["projects", project, "global", "images", image]
        | ["projects", project, "global", "images", "family", image] => {
            is_name(project) && is_name(image)
        }
        _ => false,
    }
}

fn region_of(zone: &str) -> &str {
    zone.rsplit_once('-').map_or(zone, |(region, _)| region)
}

fn check(spec: &MachineSpec) -> Result<(), ApiError> {
    let wrong = |message: &str| Err(ApiError::validation(message));
    if !is_name(&spec.name) {
        return wrong("The name takes small letters, digits and dashes, and starts with a letter.");
    }
    if !is_name(&spec.project) || !is_name(&spec.zone) || !is_name(&spec.machine_type) {
        return wrong("The project, the zone or the machine type is not a name of Google Cloud.");
    }
    if !is_image(&spec.image) {
        return wrong("The image has to be projects/<project>/global/images/<name>.");
    }
    if !(10..=4096).contains(&spec.disk_gb) {
        return wrong("The disk goes from 10 to 4096 GB.");
    }
    if !prices::knows_disk(&spec.disk_type) {
        return wrong("The disk has to be pd-standard, pd-balanced or pd-ssd.");
    }
    if !(1..=8).contains(&spec.gpu_count.unwrap_or(1)) {
        return wrong("A machine takes from 1 to 8 GPUs.");
    }
    if let Some(gpu) = &spec.gpu {
        if !prices::knows_gpu(gpu) {
            return wrong("Kepler does not know how Google prices this GPU.");
        }
        if prices::family(&spec.machine_type) != "n1" {
            return wrong(
                "Google adds a GPU only to N1 machines. The others have theirs built in.",
            );
        }
    }
    if spec
        .stop_after_hours
        .is_some_and(|hours| !(1..=MOST_HOURS).contains(&hours))
    {
        return wrong("The machine can stop by itself after 1 to 2880 hours.");
    }
    if let Some(key) = &spec.ssh_key {
        let known = ["ssh-ed25519 ", "ssh-rsa ", "ecdsa-sha2-", "sk-ssh-"];
        if key.len() > 2000
            || key.chars().any(char::is_control)
            || !known.iter().any(|start| key.starts_with(start))
        {
            return wrong("The SSH key has to be one line of a public key.");
        }
    }
    let known = profiles();
    match &spec.profile {
        Some(id) if !known.iter().any(|profile| profile.id == *id) => {
            wrong("Kepler has no ready setup with this name.")
        }
        // Its script installs Arch packages.
        Some(_) if !spec.image.contains("arch") => wrong("This setup needs an Arch Linux image."),
        _ => Ok(()),
    }
}

/// The machine as Google wants it.
fn resource(spec: &MachineSpec) -> Value {
    let zone = &spec.zone;
    let mut network = json!({ "network": "global/networks/default" });
    if spec.public_address {
        network["accessConfigs"] = json!([{ "name": "External NAT", "type": "ONE_TO_ONE_NAT" }]);
    }
    let mut machine = json!({
        "name": spec.name,
        "machineType": format!("zones/{zone}/machineTypes/{}", spec.machine_type),
        "disks": [{
            "boot": true,
            "autoDelete": true,
            "initializeParams": {
                "sourceImage": spec.image,
                "diskSizeGb": spec.disk_gb.to_string(),
                "diskType": format!("zones/{zone}/diskTypes/{}", spec.disk_type),
            }
        }],
        "networkInterfaces": [network],
        "labels": { "made-by": "kepler" },
    });
    if let Some(gpu) = &spec.gpu {
        machine["guestAccelerators"] = json!([{
            "acceleratorCount": spec.gpu_count.unwrap_or(1),
            "acceleratorType": format!("zones/{zone}/acceleratorTypes/{gpu}"),
        }]);
    }
    let mut scheduling = Map::new();
    // A machine with a GPU cannot move to another host while it runs.
    let has_gpu = spec.gpu.is_some() || matches!(prices::family(&spec.machine_type), "a2" | "g2");
    if has_gpu || spec.spot {
        scheduling.insert("onHostMaintenance".into(), json!("TERMINATE"));
        scheduling.insert("automaticRestart".into(), json!(!spec.spot));
    }
    if spec.spot {
        scheduling.insert("provisioningModel".into(), json!("SPOT"));
    }
    if let Some(hours) = spec.stop_after_hours {
        let seconds = (u64::from(hours) * 3600).to_string();
        scheduling.insert("maxRunDuration".into(), json!({ "seconds": seconds }));
    }
    if spec.spot || spec.stop_after_hours.is_some() {
        scheduling.insert("instanceTerminationAction".into(), json!("STOP"));
    }
    if !scheduling.is_empty() {
        machine["scheduling"] = Value::Object(scheduling);
    }
    let mut metadata = Vec::new();
    if let Some(key) = &spec.ssh_key {
        metadata.push(json!({ "key": "ssh-keys", "value": format!("kepler:{key}") }));
    }
    if spec.profile.is_some() {
        metadata.push(json!({ "key": "startup-script", "value": COMFYUI }));
    }
    if !metadata.is_empty() {
        machine["metadata"] = json!({ "items": metadata });
    }
    machine
}

/// Google Cloud with the key of one organization.
#[derive(Clone)]
pub(super) struct Google {
    client: reqwest::Client,
    token: String,
    compute: String,
    billing: String,
    pub(super) project: Option<String>,
}

impl Google {
    pub(super) async fn connect(state: &AppState, organization_id: Uuid) -> Result<Self, ApiError> {
        let store = &state.cloud;
        let text = store.latest_gcp_credential(organization_id).await?;
        let account = text
            .as_deref()
            .and_then(service_account_from_text)
            .ok_or_else(|| {
                ApiError::conflict("Connect the key of a Google Cloud service account first.")
            })?;
        let token = gcp_service_token(store, &account)
            .await
            .map_err(|error| ApiError::provider(format!("Google refused the key: {error}")))?;
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(20))
            .build()
            .map_err(ApiError::internal)?;
        let project = account.get("project_id").and_then(Value::as_str);
        Ok(Self {
            client,
            token,
            compute: store.google.compute.clone(),
            billing: store.google.billing.clone(),
            project: project.filter(|id| is_name(id)).map(str::to_string),
        })
    }

    pub(super) async fn call(
        &self,
        method: Method,
        address: &str,
        body: Option<&Value>,
    ) -> Result<Value, ApiError> {
        let mut request = self
            .client
            .request(method, address)
            .bearer_auth(&self.token);
        if let Some(body) = body {
            request = request.json(body);
        }
        let response = request.send().await.map_err(|error| {
            ApiError::provider(format!(
                "Google Cloud did not answer: {}",
                error.without_url()
            ))
        })?;
        let status = response.status();
        let answer: Value = response.json().await.unwrap_or(Value::Null);
        if status.is_success() {
            return Ok(answer);
        }
        let reason = answer
            .pointer("/error/message")
            .and_then(Value::as_str)
            .unwrap_or("no reason given");
        Err(ApiError::provider(format!(
            "Google Cloud refused ({}): {reason}",
            status.as_u16()
        )))
    }

    fn project_address(&self, project: &str) -> String {
        format!("{}/projects/{}", self.compute, encode_segment(project))
    }

    pub(super) fn zone_address(&self, project: &str, zone: &str) -> String {
        format!(
            "{}/zones/{}",
            self.project_address(project),
            encode_segment(zone)
        )
    }

    pub(super) async fn instances(&self, project: &str) -> Result<Vec<GcpInstance>, String> {
        project_instances(&self.client, &self.compute, &self.token, project).await
    }

    /// Every item of a list that comes in pages.
    async fn all(&self, address: &str) -> Result<Vec<Value>, ApiError> {
        let mut items = Vec::new();
        let mut next: Option<String> = None;
        loop {
            let mut page = format!("{address}?maxResults=500");
            if let Some(token) = &next {
                page.push_str(&format!("&pageToken={}", encode_segment(token)));
            }
            let mut answer = self.call(Method::GET, &page, None).await?;
            if let Some(Value::Array(rows)) = answer.get_mut("items").map(Value::take) {
                items.extend(rows);
            }
            next = next_page(&answer);
            if next.is_none() {
                return Ok(items);
            }
        }
    }

    async fn prices(
        &self,
        kept: &prices::PriceList,
    ) -> Result<std::sync::Arc<Vec<prices::Price>>, ApiError> {
        if let Some(list) = kept.kept() {
            return Ok(list);
        }
        let address = prices::list_address(&self.billing);
        let mut list = Vec::new();
        let mut next: Option<String> = None;
        loop {
            let page = match &next {
                Some(token) => format!("{address}&pageToken={}", encode_segment(token)),
                None => address.clone(),
            };
            let answer = self.call(Method::GET, &page, None).await?;
            list.extend(prices::read_page(&answer));
            next = next_page(&answer);
            if next.is_none() {
                return Ok(kept.keep(list));
            }
        }
    }

    async fn price(
        &self,
        kept: &prices::PriceList,
        spec: &MachineSpec,
    ) -> Result<MachinePrice, ApiError> {
        let address = format!(
            "{}/machineTypes/{}",
            self.zone_address(&spec.project, &spec.zone),
            encode_segment(&spec.machine_type)
        );
        let kind = self.call(Method::GET, &address, None).await?;
        let built_in = built_in_gpu(&kind);
        let gpu = match (&spec.gpu, &built_in) {
            (Some(gpu), _) => Some((gpu.as_str(), spec.gpu_count.unwrap_or(1))),
            (None, Some((gpu, count))) => Some((gpu.as_str(), *count)),
            (None, None) => None,
        };
        let list = self.prices(kept).await?;
        let number = |key: &str| kind.get(key).and_then(Value::as_f64);
        let (Some(cpus), Some(memory)) = (number("guestCpus"), number("memoryMb")) else {
            return Err(ApiError::provider(
                "Google Cloud did not say how big this machine is.",
            ));
        };
        let lines = prices::price(
            &list,
            &prices::Order {
                machine_type: &spec.machine_type,
                cpus,
                memory_gb: memory / 1024.0,
                shared: kind.get("isSharedCpu") == Some(&Value::Bool(true)),
                gpu,
                disk_type: &spec.disk_type,
                disk_gb: spec.disk_gb,
                region: region_of(&spec.zone),
                spot: spec.spot,
            },
        )
        .map_err(ApiError::conflict)?;
        let hourly: f64 = lines.iter().map(|line| line.hourly).sum();
        let mut not_counted = vec![
            "traffic that leaves Google".to_string(),
            "taxes".to_string(),
        ];
        if spec.public_address {
            not_counted.insert(0, "the public address".to_string());
        }
        Ok(MachinePrice {
            currency: prices::CURRENCY.to_string(),
            hourly,
            monthly: hourly * prices::HOURS_IN_A_MONTH,
            until_stop: spec.stop_after_hours.map(|hours| hourly * f64::from(hours)),
            lines,
            not_counted,
        })
    }

    /// `None` while Google is still at it, then how it went.
    async fn outcome(
        &self,
        project: &str,
        zone: &str,
        operation: &str,
    ) -> Result<Option<Result<(), String>>, ApiError> {
        let address = format!(
            "{}/operations/{}",
            self.zone_address(project, zone),
            encode_segment(operation)
        );
        let answer = self.call(Method::GET, &address, None).await?;
        if answer.get("status").and_then(Value::as_str) != Some("DONE") {
            return Ok(None);
        }
        let reason = answer.pointer("/error/errors/0/message");
        Ok(Some(match (answer.get("error"), reason) {
            (None, _) => Ok(()),
            (_, Some(Value::String(reason))) => Err(reason.clone()),
            _ => Err("Google gave no reason".to_string()),
        }))
    }
}

fn next_page(answer: &Value) -> Option<String> {
    let token = answer.get("nextPageToken").and_then(Value::as_str)?;
    (!token.is_empty()).then(|| token.to_string())
}

fn built_in_gpu(kind: &Value) -> Option<(String, u32)> {
    let gpu = kind.pointer("/accelerators/0")?;
    let name = gpu.get("guestAcceleratorType")?.as_str()?;
    let count = gpu.get("guestAcceleratorCount")?.as_u64()?;
    Some((name.to_string(), u32::try_from(count).ok()?))
}

async fn spender(state: &AppState, headers: &HeaderMap) -> Result<AuthContext, ApiError> {
    let context = signed_in(state, headers).await?;
    if context.role.can_manage_members() {
        Ok(context)
    } else {
        Err(ApiError::forbidden(
            "A machine costs money: only an owner or an admin can change one.",
        ))
    }
}

fn check_place(name: &str, project: &str, zone: &str) -> Result<(), ApiError> {
    if is_name(name) && is_name(project) && is_name(zone) {
        Ok(())
    } else {
        Err(ApiError::validation(
            "The machine, the project or the zone is not a name of Google Cloud.",
        ))
    }
}

/// Sends one change to Google and follows it: the reason of a refusal, such as a quota that is used up,
/// comes after the request has been accepted.
struct Change<'a> {
    action: &'static str,
    name: &'a str,
    project: &'a str,
    zone: &'a str,
}

impl Change<'_> {
    async fn send(
        &self,
        state: &AppState,
        context: &AuthContext,
        google: Google,
        request: (Method, String, Option<Value>),
        details: Value,
    ) -> Result<String, ApiError> {
        let organization_id = context.organization.id;
        let job: Uuid = sqlx::query_scalar(
            "INSERT INTO cloud_deploy_jobs (organization_id, project_id, provider, resource_name, action, status) \
             VALUES ($1, $2, 'gcp', $3, $4, 'running') RETURNING id",
        )
        .bind(organization_id)
        .bind(self.project)
        .bind(self.name)
        .bind(self.action)
        .fetch_one(&state.db)
        .await
        .map_err(ApiError::internal)?;
        let (method, address, body) = request;
        let sent = google.call(method, &address, body.as_ref()).await;
        state.cloud.forget_instances(organization_id);
        let sent = match sent {
            Ok(answer) => answer,
            Err(error) => {
                self.close(state, context, job, Err(&error.message), details)
                    .await;
                return Err(error);
            }
        };
        let operation = sent.get("name").and_then(Value::as_str).unwrap_or_default();
        for _ in 0..PATIENCE {
            match google.outcome(self.project, self.zone, operation).await {
                Ok(Some(Ok(()))) => {
                    state.cloud.forget_instances(organization_id);
                    self.close(state, context, job, Ok(()), details).await;
                    return Ok("succeeded".to_string());
                }
                Ok(Some(Err(reason))) => {
                    self.close(state, context, job, Err(&reason), details).await;
                    return Err(ApiError::provider(format!(
                        "Google Cloud did not do it: {reason}"
                    )));
                }
                // An answer that does not come is not a refusal: the machine may be there.
                Ok(None) | Err(_) => tokio::time::sleep(Duration::from_secs(1)).await,
            }
        }
        self.follow(state, context, google, job, operation.to_string(), details);
        Ok("running".to_string())
    }

    fn follow(
        &self,
        state: &AppState,
        context: &AuthContext,
        google: Google,
        job: Uuid,
        operation: String,
        details: Value,
    ) {
        let (state, context) = (state.clone(), context.clone());
        let (action, name) = (self.action, self.name.to_string());
        let (project, zone) = (self.project.to_string(), self.zone.to_string());
        tokio::spawn(async move {
            let change = Change {
                action,
                name: &name,
                project: &project,
                zone: &zone,
            };
            for _ in 0..60 {
                tokio::time::sleep(Duration::from_secs(10)).await;
                if let Ok(Some(end)) = google.outcome(&project, &zone, &operation).await {
                    let end = end.as_ref().map(|_| ()).map_err(String::as_str);
                    state.cloud.forget_instances(context.organization.id);
                    change.close(&state, &context, job, end, details).await;
                    return;
                }
            }
        });
    }

    async fn close(
        &self,
        state: &AppState,
        context: &AuthContext,
        job: Uuid,
        end: Result<(), &str>,
        mut details: Value,
    ) {
        let status = if end.is_ok() { "succeeded" } else { "failed" };
        let written = sqlx::query(
            "UPDATE cloud_deploy_jobs SET status = $2, updated_at = now() WHERE id = $1",
        )
        .bind(job)
        .bind(status)
        .execute(&state.db)
        .await;
        if let Err(error) = written {
            tracing::warn!(%error, "a cloud job was not closed");
        }
        if let Err(reason) = end {
            details["reason"] = json!(reason);
        }
        details["project"] = json!(self.project);
        details["zone"] = json!(self.zone);
        audit_best_effort(
            &state.db,
            context.organization.id,
            NewAudit {
                actor_user_id: Some(context.user.id),
                actor_email: context.user.email.clone(),
                actor_role: context.role.as_str().to_string(),
                action: format!("cloud:machine:{}", self.action),
                resource_type: "cloud_machine".to_string(),
                resource_id: Some(self.name.to_string()),
                outcome: if end.is_ok() { "success" } else { "error" },
                details: details.to_string(),
            },
        )
        .await;
    }
}

#[utoipa::path(
    get,
    path = "/api/v1/cloud/gcp/options",
    tag = "cloud",
    params(OptionsQuery),
    summary = "What a Google Cloud machine can be made of, in a project and a zone",
    responses(
        (status = 200, description = "Zones, images, machine types, GPUs and quotas", body = MachineOptions),
        (status = 401, description = "Missing or invalid session", body = crate::error::ApiError),
        (status = 409, description = "The plugin is off, or no key is connected", body = crate::error::ApiError),
        (status = 502, description = "Google Cloud refused", body = crate::error::ApiError)
    )
)]
pub async fn machine_options(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<OptionsQuery>,
) -> Result<Json<MachineOptions>, ApiError> {
    let context = signed_in(&state, &headers).await?;
    let google = Google::connect(&state, context.organization.id).await?;
    let project = query.project.or_else(|| google.project.clone());
    let project = project
        .filter(|id| is_name(id))
        .ok_or_else(|| ApiError::validation("Say which Google Cloud project."))?;
    let name = |row: &Value| Some(row.get("name")?.as_str()?.to_string());
    let base = google.project_address(&project);
    let (zones, own) = tokio::try_join!(
        async { google.all(&format!("{base}/zones")).await },
        async { google.all(&format!("{base}/global/images")).await },
    )?;
    let mut zones: Vec<String> = zones.iter().filter_map(name).collect();
    zones.sort();
    let mut images = public_images();
    images.extend(own.iter().filter_map(name).map(|image| MachineImage {
        id: format!("projects/{project}/global/images/{image}"),
        name: image,
    }));
    let mut options = MachineOptions {
        project: project.clone(),
        zones,
        images,
        profiles: profiles(),
        machine_types: Vec::new(),
        gpus: Vec::new(),
        quotas: Vec::new(),
    };
    let Some(zone) = query.zone.filter(|zone| !zone.is_empty()) else {
        return Ok(Json(options));
    };
    if !is_name(&zone) {
        return Err(ApiError::validation("This is not a zone of Google Cloud."));
    }
    let place = google.zone_address(&project, &zone);
    let region = format!("{base}/regions/{}", encode_segment(region_of(&zone)));
    let (kinds, gpus, region) = tokio::try_join!(
        async { google.all(&format!("{place}/machineTypes")).await },
        async { google.all(&format!("{place}/acceleratorTypes")).await },
        google.call(Method::GET, &region, None),
    )?;
    options.machine_types = kinds
        .iter()
        .filter_map(|kind| {
            let name = name(kind)?;
            let shared = kind.get("isSharedCpu") == Some(&Value::Bool(true));
            let gpu = built_in_gpu(kind).map(|(gpu, _)| gpu);
            let known = prices::knows_machine(&name, shared)
                && gpu.as_deref().is_none_or(prices::knows_gpu);
            known.then_some(MachineType {
                name,
                cpus: u32::try_from(kind.get("guestCpus")?.as_u64()?).ok()?,
                memory_gb: kind.get("memoryMb")?.as_f64()? / 1024.0,
                gpu,
            })
        })
        .collect();
    options
        .machine_types
        .sort_by(|a, b| (prices::family(&a.name), a.cpus).cmp(&(prices::family(&b.name), b.cpus)));
    options.gpus = gpus
        .iter()
        .filter_map(|gpu| {
            let name = name(gpu).filter(|name| prices::knows_gpu(name))?;
            let label = gpu.get("description").and_then(Value::as_str);
            let most = gpu.get("maximumCardsPerInstance").and_then(Value::as_u64);
            Some(MachineGpu {
                label: label.unwrap_or(&name).to_string(),
                most: most.and_then(|most| u32::try_from(most).ok()).unwrap_or(1),
                name,
            })
        })
        .collect();
    let quotas = region.get("quotas").and_then(Value::as_array);
    options.quotas = quotas
        .into_iter()
        .flatten()
        .filter_map(|quota| {
            let metric = quota.get("metric")?.as_str()?;
            let shown = metric == "CPUS" || metric.contains("GPUS");
            let limit = quota.get("limit")?.as_f64()?;
            (shown && !metric.contains("COMMITTED")).then(|| MachineQuota {
                metric: metric.to_string(),
                used: quota.get("usage").and_then(Value::as_f64).unwrap_or(0.0),
                limit,
            })
        })
        .collect();
    Ok(Json(options))
}

#[utoipa::path(
    post,
    path = "/api/v1/cloud/gcp/price",
    tag = "cloud",
    summary = "What a machine would cost, from Google's price list. Nothing is made",
    request_body = MachineSpec,
    responses(
        (status = 200, description = "The price, line by line", body = MachinePrice),
        (status = 401, description = "Missing or invalid session", body = crate::error::ApiError),
        (status = 409, description = "The plugin is off, no key is connected, or the list has no price", body = crate::error::ApiError),
        (status = 422, description = "Invalid machine", body = crate::error::ApiError),
        (status = 502, description = "Google Cloud refused", body = crate::error::ApiError)
    )
)]
pub async fn machine_price(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(spec): Json<MachineSpec>,
) -> Result<Json<MachinePrice>, ApiError> {
    let context = signed_in(&state, &headers).await?;
    check(&spec)?;
    let google = Google::connect(&state, context.organization.id).await?;
    Ok(Json(google.price(&state.cloud.prices, &spec).await?))
}

#[utoipa::path(
    post,
    path = "/api/v1/cloud/gcp/machines",
    tag = "cloud",
    summary = "Make a Google Cloud machine at the price the person accepted",
    request_body = CreateMachinePayload,
    responses(
        (status = 201, description = "The machine is there, or on its way", body = MachineChange),
        (status = 401, description = "Missing or invalid session", body = crate::error::ApiError),
        (status = 403, description = "Needs owner or admin", body = crate::error::ApiError),
        (status = 409, description = "The price is not the accepted one, or there is none", body = crate::error::ApiError),
        (status = 422, description = "Invalid machine", body = crate::error::ApiError),
        (status = 502, description = "Google Cloud refused", body = crate::error::ApiError)
    )
)]
pub async fn create_machine(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<CreateMachinePayload>,
) -> Result<(StatusCode, Json<MachineChange>), ApiError> {
    let context = spender(&state, &headers).await?;
    let spec = payload.machine;
    check(&spec)?;
    let google = Google::connect(&state, context.organization.id).await?;
    let price = google.price(&state.cloud.prices, &spec).await?;
    // Less than the last figure shown on the page. NaN is not an acceptance either.
    let accepted = price.hourly <= payload.accepted_hourly + 0.00005;
    if !accepted {
        return Err(ApiError::conflict(format!(
            "The price is {:.4} {} an hour, not the one that was accepted. Look at it again.",
            price.hourly, price.currency
        )));
    }
    limit::reserve(&state, context.organization.id, &spec, &price).await?;
    let address = format!(
        "{}/instances",
        google.zone_address(&spec.project, &spec.zone)
    );
    let details = json!({
        "machine_type": spec.machine_type,
        "gpu": spec.gpu,
        "hourly": price.hourly,
        "currency": price.currency,
        "stop_after_hours": spec.stop_after_hours,
    });
    let change = Change {
        action: "create",
        name: &spec.name,
        project: &spec.project,
        zone: &spec.zone,
    };
    let request = (Method::POST, address, Some(resource(&spec)));
    let status = change
        .send(&state, &context, google, request, details)
        .await?;
    let open_with = profiles()
        .into_iter()
        .find(|profile| Some(&profile.id) == spec.profile.as_ref())
        .map(|profile| {
            format!(
                "gcloud compute ssh {} --project={} --zone={} -- -L {port}:127.0.0.1:{port}",
                spec.name,
                spec.project,
                spec.zone,
                port = profile.port
            )
        });
    Ok((
        StatusCode::CREATED,
        Json(MachineChange {
            name: spec.name,
            project: spec.project,
            zone: spec.zone,
            status,
            open_with,
        }),
    ))
}

#[utoipa::path(
    post,
    path = "/api/v1/cloud/gcp/machines/{name}/{action}",
    tag = "cloud",
    params(
        ("name" = String, Path, description = "Machine name"),
        ("action" = String, Path, description = "start or stop"),
        PlaceQuery
    ),
    summary = "Start or stop a Google Cloud machine",
    responses(
        (status = 200, description = "Done, or on its way", body = MachineChange),
        (status = 401, description = "Missing or invalid session", body = crate::error::ApiError),
        (status = 403, description = "Needs owner or admin", body = crate::error::ApiError),
        (status = 422, description = "Invalid action or name", body = crate::error::ApiError),
        (status = 502, description = "Google Cloud refused", body = crate::error::ApiError)
    )
)]
pub async fn change_machine(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((name, action)): Path<(String, String)>,
    Query(place): Query<PlaceQuery>,
) -> Result<Json<MachineChange>, ApiError> {
    let context = spender(&state, &headers).await?;
    let action = match action.as_str() {
        "start" => "start",
        "stop" => "stop",
        _ => return Err(ApiError::validation("The action is start or stop.")),
    };
    check_place(&name, &place.project, &place.zone)?;
    if action == "start" {
        let organization = context.organization.id;
        limit::reserve_start(&state, organization, &place.project, &place.zone, &name).await?;
    }
    let google = Google::connect(&state, context.organization.id).await?;
    let address = format!(
        "{}/instances/{}/{action}",
        google.zone_address(&place.project, &place.zone),
        encode_segment(&name)
    );
    finish(
        &state,
        &context,
        google,
        action,
        name,
        place,
        (Method::POST, address, None),
    )
    .await
}

#[utoipa::path(
    delete,
    path = "/api/v1/cloud/gcp/machines/{name}",
    tag = "cloud",
    params(("name" = String, Path, description = "Machine name"), DeleteQuery),
    summary = "Delete a Google Cloud machine and its boot disk",
    responses(
        (status = 200, description = "Deleted, or on its way", body = MachineChange),
        (status = 401, description = "Missing or invalid session", body = crate::error::ApiError),
        (status = 403, description = "Needs owner or admin", body = crate::error::ApiError),
        (status = 422, description = "The name was not written again", body = crate::error::ApiError),
        (status = 502, description = "Google Cloud refused", body = crate::error::ApiError)
    )
)]
pub async fn delete_machine(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(name): Path<String>,
    Query(query): Query<DeleteQuery>,
) -> Result<Json<MachineChange>, ApiError> {
    let context = spender(&state, &headers).await?;
    check_place(&name, &query.project, &query.zone)?;
    if query.confirm != name {
        return Err(ApiError::validation(
            "Write the name of the machine to delete it.",
        ));
    }
    let google = Google::connect(&state, context.organization.id).await?;
    let address = format!(
        "{}/instances/{}",
        google.zone_address(&query.project, &query.zone),
        encode_segment(&name)
    );
    let place = PlaceQuery {
        project: query.project,
        zone: query.zone,
    };
    finish(
        &state,
        &context,
        google,
        "delete",
        name,
        place,
        (Method::DELETE, address, None),
    )
    .await
}

async fn finish(
    state: &AppState,
    context: &AuthContext,
    google: Google,
    action: &'static str,
    name: String,
    place: PlaceQuery,
    request: (Method, String, Option<Value>),
) -> Result<Json<MachineChange>, ApiError> {
    let change = Change {
        action,
        name: &name,
        project: &place.project,
        zone: &place.zone,
    };
    let status = change
        .send(state, context, google, request, json!({}))
        .await?;
    Ok(Json(MachineChange {
        name,
        project: place.project,
        zone: place.zone,
        status,
        open_with: None,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec() -> MachineSpec {
        serde_json::from_value(json!({
            "project": "kepler-proj-1", "name": "gpu-one", "zone": "europe-west4-a",
            "machine_type": "n1-standard-8", "disk_gb": 150, "disk_type": "pd-balanced",
            "image": "projects/arch-linux-gce/global/images/family/arch",
            "gpu": "nvidia-tesla-t4", "stop_after_hours": 4, "profile": "comfyui-wan22"
        }))
        .unwrap()
    }

    #[test]
    fn a_machine_with_a_gpu_stops_by_itself_and_is_closed_to_the_internet() {
        let machine = resource(&spec());
        assert_eq!(machine["scheduling"]["maxRunDuration"]["seconds"], "14400");
        assert_eq!(machine["scheduling"]["instanceTerminationAction"], "STOP");
        assert_eq!(machine["scheduling"]["onHostMaintenance"], "TERMINATE");
        assert_eq!(
            machine["guestAccelerators"][0]["acceleratorType"],
            "zones/europe-west4-a/acceleratorTypes/nvidia-tesla-t4"
        );
        assert_eq!(machine["networkInterfaces"][0].get("accessConfigs"), None);
        assert!(COMFYUI.contains("--listen 127.0.0.1"));
    }

    #[test]
    fn a_plain_machine_has_no_schedule() {
        let plain = MachineSpec {
            gpu: None,
            stop_after_hours: None,
            profile: None,
            ..spec()
        };
        assert_eq!(resource(&plain).get("scheduling"), None);
        assert_eq!(resource(&plain).get("metadata"), None);
    }

    #[test]
    fn what_would_leave_its_place_in_an_address_is_refused() {
        assert!(check(&spec()).is_ok());
        for (field, value) in [
            ("name", "../other"),
            ("zone", "europe-west4-a/instances"),
            ("project", "p?alt=media"),
            ("image", "https://elsewhere.example/image"),
            ("gpu", "made-up"),
            ("machine_type", "e2-standard-4"),
            ("ssh_key", "ssh-ed25519 AAAA\nroot:ssh-rsa BBBB"),
            ("profile", "made-up"),
        ] {
            let mut raw = json!({
                "project": "kepler-proj-1", "name": "gpu-one", "zone": "europe-west4-a",
                "machine_type": "n1-standard-8", "disk_gb": 150, "disk_type": "pd-balanced",
                "image": "projects/arch-linux-gce/global/images/family/arch",
                "gpu": "nvidia-tesla-t4"
            });
            raw[field] = json!(value);
            let spec: MachineSpec = serde_json::from_value(raw).unwrap();
            assert!(check(&spec).is_err(), "{field} = {value}");
        }
    }
}
