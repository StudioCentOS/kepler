//! The Cloud plugin against a real PostgreSQL and a Google Cloud of our own, which counts what it is
//! asked to make. Runs only with `KEPLER_TEST_DATABASE_URL`; skipped otherwise.

use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::{
    extract::{Request, State},
    http::StatusCode as AxumStatus,
    response::IntoResponse,
    Json, Router,
};
use kepler_control_plane::{api, state::AppState};
use reqwest::{Method, StatusCode};
use serde_json::{json, Value};
use sqlx::PgPool;

/// The changes Google was asked for: method, path and body.
type Asked = Arc<Mutex<Vec<(String, String, Value)>>>;

async fn google(State(asked): State<Asked>, request: Request) -> impl IntoResponse {
    let (parts, body) = request.into_parts();
    let body = axum::body::to_bytes(body, 1 << 20)
        .await
        .unwrap_or_default();
    let body: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    let (path, method) = (parts.uri.path().to_string(), parts.method.to_string());
    let sku = |description: &str, usage: &str, unit: &str, nanos: i64| {
        json!({
            "description": description, "category": { "usageType": usage },
            "serviceRegions": ["europe-west4"],
            "pricingInfo": [{ "pricingExpression": { "usageUnit": unit,
                "tieredRates": [{ "unitPrice": { "units": "0", "nanos": nanos } }] } }]
        })
    };
    if path.ends_with("/queries") {
        let table = body["query"].as_str().unwrap_or_default().to_string();
        asked.lock().unwrap().push((method, path, body));
        if table.contains("_CLOSED`") {
            let refusal = json!({ "error": { "message": "Access Denied: the table" } });
            return (AxumStatus::FORBIDDEN, Json(refusal));
        }
        let row = ["EUR", "202606", "1234", "1781568000", "1781571600"];
        let cells: Vec<Value> = row.iter().map(|cell| json!({ "v": cell })).collect();
        let answer = json!({ "jobComplete": true, "rows": [{ "f": cells }] });
        return (AxumStatus::OK, Json(answer));
    }
    if path.ends_with("/aggregated/instances") {
        // What was made and not stopped or deleted since, by its own list of changes.
        let mut there: Vec<(String, &str)> = Vec::new();
        for (method, path, body) in asked.lock().unwrap().iter() {
            let last = path.rsplit('/').next().unwrap_or_default();
            let name = path.split("/instances/").nth(1).unwrap_or_default();
            let name = name.split('/').next().unwrap_or_default();
            match (method.as_str(), last) {
                ("POST", "instances") => {
                    there.push((body["name"].as_str().unwrap_or_default().into(), "RUNNING"));
                }
                ("POST", "stop" | "start") => {
                    let state = if last == "stop" {
                        "TERMINATED"
                    } else {
                        "RUNNING"
                    };
                    there
                        .iter_mut()
                        .filter(|one| one.0 == name)
                        .for_each(|one| one.1 = state);
                }
                ("DELETE", _) => there.retain(|one| one.0 != name),
                _ => {}
            }
        }
        let rows: Vec<Value> = there
            .iter()
            .map(|(name, status)| json!({ "name": name, "status": status }))
            .collect();
        let answer = json!({ "items": { "zones/europe-west4-a": { "instances": rows } } });
        return (AxumStatus::OK, Json(answer));
    }
    let answer = match path.as_str() {
        "/token" => json!({ "access_token": "for-the-test", "expires_in": 3600 }),
        "/billing/services/6F81-5844-456A/skus" => json!({ "skus": [
            sku("N1 Predefined Instance Core running in EMEA", "OnDemand", "h", 30_000_000),
            sku("N1 Predefined Instance Ram running in EMEA", "OnDemand", "GiBy.h", 4_000_000),
            sku("Nvidia Tesla T4 GPU running in EMEA", "OnDemand", "h", 350_000_000),
            sku("Balanced PD Capacity in Netherlands", "OnDemand", "GiBy.mo", 100_000_000),
        ] }),
        p if p.ends_with("/zones") => json!({ "items": [{ "name": "europe-west4-a" }] }),
        p if p.ends_with("/global/images") => json!({ "items": [{ "name": "ours-arch" }] }),
        p if p.ends_with("/machineTypes") => json!({ "items": [
            { "name": "n1-standard-8", "guestCpus": 8, "memoryMb": 30720, "isSharedCpu": false },
            { "name": "x9-unheard-of", "guestCpus": 8, "memoryMb": 30720, "isSharedCpu": false },
        ] }),
        p if p.contains("/machineTypes/") => {
            json!({ "guestCpus": 8, "memoryMb": 30720, "isSharedCpu": false })
        }
        p if p.ends_with("/acceleratorTypes") => json!({ "items": [
            { "name": "nvidia-tesla-t4", "description": "NVIDIA T4", "maximumCardsPerInstance": 4 },
        ] }),
        p if p.ends_with("/regions/europe-west4") => json!({ "quotas": [
            { "metric": "NVIDIA_T4_GPUS", "limit": 1, "usage": 0 },
            { "metric": "NETWORKS", "limit": 5, "usage": 1 },
        ] }),
        p if p.ends_with("/operations/full") => json!({ "status": "DONE",
            "error": { "errors": [{ "message": "Quota NVIDIA_T4_GPUS exceeded" }] } }),
        p if p.contains("/operations/") => json!({ "status": "DONE" }),
        p if p.contains("/instances") && method != "GET" => {
            let operation = if body["name"] == "over-quota" {
                "full"
            } else {
                "fine"
            };
            asked.lock().unwrap().push((method, path, body));
            json!({ "name": operation })
        }
        p if p.ends_with("/projects/closed-project/zones") => json!({}),
        _ => {
            let refusal = json!({ "error": { "message": "nothing here" } });
            return (AxumStatus::NOT_FOUND, Json(refusal));
        }
    };
    (AxumStatus::OK, Json(answer))
}

/// A key made for this run: none is written in the repository.
fn new_key() -> String {
    let made = Command::new("openssl")
        .args([
            "genpkey",
            "-algorithm",
            "RSA",
            "-pkeyopt",
            "rsa_keygen_bits:2048",
        ])
        .stderr(Stdio::null())
        .output()
        .expect("openssl genpkey");
    assert!(made.status.success());
    String::from_utf8(made.stdout).expect("a PEM key")
}

struct World {
    state: AppState,
    url: String,
    http: reqwest::Client,
    token: String,
    email: String,
    asked: Asked,
    pool: PgPool,
}

impl World {
    async fn call(&self, method: Method, path: &str, body: Value) -> (StatusCode, Value) {
        let request = self
            .http
            .request(method, format!("{}/api/v1{path}", self.url))
            .bearer_auth(&self.token)
            .json(&body);
        let response = request.send().await.expect("request");
        let status = response.status();
        (status, response.json().await.unwrap_or(Value::Null))
    }

    async fn install(&self) -> String {
        let card = json!({ "curatedSlug": "kepler-cloud" });
        let (status, value) = self.call(Method::POST, "/store/plugins", card).await;
        assert!(status.is_success(), "{value}");
        value["plugin"]["id"].as_str().expect("id").to_string()
    }

    async fn connect_key(&self) {
        let account = json!({
            "project_id": "kepler-proj-1", "client_email": self.email, "private_key": new_key(),
        });
        let key = json!({ "provider": "gcp", "name": "main", "secret": account.to_string() });
        let (status, value) = self.call(Method::POST, "/cloud/credentials", key).await;
        assert_eq!(status, StatusCode::CREATED, "{value}");
    }

    fn asked(&self) -> Vec<(String, String, Value)> {
        self.asked.lock().unwrap().clone()
    }

    async fn jobs(&self) -> Vec<(String, String)> {
        let (_, value) = self
            .call(Method::GET, "/cloud/deploys/jobs", Value::Null)
            .await;
        let text = |job: &Value, key: &str| job[key].as_str().unwrap_or_default().to_string();
        let jobs = value["jobs"].as_array().expect("jobs");
        jobs.iter()
            .map(|job| (text(job, "action"), text(job, "status")))
            .collect()
    }
}

async fn world() -> Option<World> {
    let database = std::env::var("KEPLER_TEST_DATABASE_URL").ok()?;
    let asked = Asked::default();
    let far = Router::new().fallback(google).with_state(asked.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let far_url = format!("http://{}", listener.local_addr().expect("address"));
    tokio::spawn(async move { axum::serve(listener, far).await.expect("serve") });

    let mut state = AppState::new(&database).await.expect("database");
    state.cloud.google.token = format!("{far_url}/token");
    state.cloud.google.compute = format!("{far_url}/compute");
    state.cloud.google.bigquery = format!("{far_url}/bigquery");
    state.cloud.google.billing = format!("{far_url}/billing");
    let keeper = std::env::temp_dir().join(format!("kepler-keeper-{}.sh", uuid::Uuid::new_v4()));
    std::fs::write(&keeper, KEEPER).expect("keeper");
    state.cloud.keeper.program = keeper.display().to_string();
    state.cloud.keeper.started_by = vec!["sh".to_string()];
    let router = api::router(state.clone()).with_state(state.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let url = format!("http://{}", listener.local_addr().expect("address"));
    tokio::spawn(async move { axum::serve(listener, router).await.expect("serve") });

    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(60))
        .build()
        .expect("client");
    let email = format!("machines-{}@example.com", uuid::Uuid::new_v4());
    let person = json!({ "email": email, "password": "kepler-test-pass" });
    let register = http
        .post(format!("{url}/api/v1/auth/register"))
        .json(&person);
    let value: Value = register
        .send()
        .await
        .expect("register")
        .json()
        .await
        .expect("json");
    Some(World {
        state,
        token: value["token"].as_str().expect("token").to_string(),
        url,
        http,
        email,
        asked,
        pool: PgPool::connect(&database).await.expect("database"),
    })
}

fn machine(name: &str) -> Value {
    json!({
        "project": "kepler-proj-1", "name": name, "zone": "europe-west4-a",
        "machine_type": "n1-standard-8", "disk_gb": 146, "disk_type": "pd-balanced",
        "image": "projects/debian-cloud/global/images/family/debian-12",
        "gpu": "nvidia-tesla-t4", "stop_after_hours": 4
    })
}

/// 8 vCPU, 30 GB, one T4 and 146 GB of disk, from the list above.
const HOURLY: f64 = 0.24 + 0.12 + 0.35 + 0.02;

#[tokio::test]
async fn the_cloud_answers_only_while_its_plugin_is_on() {
    let Some(world) = world().await else { return };
    for path in [
        "/cloud/ovh/status",
        "/cloud/credentials",
        "/cloud/gcp/options",
    ] {
        let (status, value) = world.call(Method::GET, path, Value::Null).await;
        assert_eq!(
            (status, &value["code"]),
            (StatusCode::CONFLICT, &json!("plugin_off")),
            "{path}"
        );
    }
    let id = world.install().await;
    let (status, _) = world
        .call(Method::GET, "/cloud/credentials", Value::Null)
        .await;
    assert_eq!(status, StatusCode::OK);

    let plugin = format!("/store/plugins/{id}");
    world
        .call(Method::PATCH, &plugin, json!({ "enabled": false }))
        .await;
    let (status, _) = world
        .call(Method::GET, "/cloud/credentials", Value::Null)
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    world
        .call(Method::PATCH, &plugin, json!({ "enabled": true }))
        .await;
    let (status, _) = world.call(Method::DELETE, &plugin, Value::Null).await;
    assert!(status.is_success());
    let (status, _) = world
        .call(Method::GET, "/cloud/credentials", Value::Null)
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
}

#[tokio::test]
async fn a_machine_is_made_only_at_the_price_that_was_accepted() {
    let Some(world) = world().await else { return };
    world.install().await;
    let (status, _) = world
        .call(Method::POST, "/cloud/gcp/price", machine("gpu-one"))
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "no key is connected yet");
    world.connect_key().await;

    let address = "/cloud/gcp/options?zone=europe-west4-a";
    let (status, options) = world.call(Method::GET, address, Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{options}");
    let kinds = options["machine_types"].as_array().expect("machine types");
    assert_eq!(
        kinds.len(),
        1,
        "a machine without a price is not offered: {kinds:?}"
    );
    assert_eq!(options["gpus"][0]["most"], 4);
    assert_eq!(options["quotas"].as_array().map(Vec::len), Some(1));

    let (status, price) = world
        .call(Method::POST, "/cloud/gcp/price", machine("gpu-one"))
        .await;
    assert_eq!(status, StatusCode::OK, "{price}");
    let hourly = price["hourly"].as_f64().expect("hourly");
    assert!((hourly - HOURLY).abs() < 1e-6, "{price}");
    assert!((price["until_stop"].as_f64().expect("total") - 4.0 * HOURLY).abs() < 1e-6);

    let make = |name: &str, accepted: f64| {
        let mut body = machine(name);
        body["accepted_hourly"] = json!(accepted);
        body
    };
    let path = "/cloud/gcp/machines";
    let (status, _) = world.call(Method::POST, path, machine("gpu-one")).await;
    assert!(status.is_client_error(), "nobody accepted a price");
    let (status, _) = world.call(Method::POST, path, make("gpu-one", 0.10)).await;
    assert_eq!(status, StatusCode::CONFLICT);
    let mut unpriced = make("gpu-one", 99.0);
    unpriced["machine_type"] = json!("e2-standard-4");
    unpriced["gpu"] = Value::Null;
    let (status, _) = world.call(Method::POST, path, unpriced).await;
    assert_eq!(status, StatusCode::CONFLICT, "the list has no E2 here");
    assert!(world.asked().is_empty(), "Google was asked for a machine");

    let (status, made) = world
        .call(Method::POST, path, make("gpu-one", hourly))
        .await;
    assert_eq!(status, StatusCode::CREATED, "{made}");
    assert_eq!(made["status"], "succeeded");
    let asked = world.asked();
    assert_eq!(asked.len(), 1);
    assert_eq!(
        asked[0].1,
        "/compute/projects/kepler-proj-1/zones/europe-west4-a/instances"
    );
    assert_eq!(
        asked[0].2["scheduling"]["maxRunDuration"]["seconds"],
        "14400"
    );

    // Google takes the request and refuses it a moment later: the person reads why.
    let (status, refused) = world
        .call(Method::POST, path, make("over-quota", hourly))
        .await;
    assert_eq!(status, StatusCode::BAD_GATEWAY);
    assert!(refused["message"]
        .as_str()
        .expect("why")
        .contains("NVIDIA_T4_GPUS exceeded"));
    let expected = [("create", "failed"), ("create", "succeeded")];
    assert_eq!(
        world.jobs().await,
        expected.map(|(a, s)| (a.to_string(), s.to_string()))
    );
}

#[tokio::test]
async fn a_machine_is_deleted_by_name_and_only_by_who_governs() {
    let Some(world) = world().await else { return };
    world.install().await;
    world.connect_key().await;
    let place = "project=kepler-proj-1&zone=europe-west4-a";
    let stop = format!("/cloud/gcp/machines/gpu-one/stop?{place}");
    let (status, _) = world.call(Method::POST, &stop, Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    let reset = format!("/cloud/gcp/machines/gpu-one/reset?{place}");
    let (status, _) = world.call(Method::POST, &reset, Value::Null).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    let delete = |confirm: &str| format!("/cloud/gcp/machines/gpu-one?{place}&confirm={confirm}");
    let (status, _) = world
        .call(Method::DELETE, &delete("gpu-two"), Value::Null)
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(world.asked().len(), 1, "only the stop went out");
    let (status, _) = world
        .call(Method::DELETE, &delete("gpu-one"), Value::Null)
        .await;
    assert_eq!(status, StatusCode::OK);
    let asked = world.asked();
    assert_eq!(asked[1].0, "DELETE");
    assert!(asked[1].1.ends_with("/instances/gpu-one"));

    sqlx::query(
        "UPDATE memberships SET role = 'member' WHERE user_id = (SELECT id FROM users WHERE email = $1)",
    )
    .bind(&world.email)
    .execute(&world.pool)
    .await
    .expect("demote");
    for (method, path) in [(Method::POST, stop), (Method::DELETE, delete("gpu-one"))] {
        let (status, _) = world.call(method, &path, Value::Null).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
    }
    let mut body = machine("gpu-one");
    body["accepted_hourly"] = json!(9.0);
    let (status, _) = world.call(Method::POST, "/cloud/gcp/machines", body).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(world.asked().len(), 2);
}

/// In the place of the account that keeps the keys: one server that answers, one that does not.
const KEEPER: &str = r#"
case "$*" in
  list) printf 'app-1\nweb-1\n' ;;
  "status app-1") echo '{"read_at":"2026-01-01T00:00:00Z","state":"unwell","reasons":["mailer is stopped."],"disk_percent":71,"memory_percent":35,"firewall":null,"services":[{"name":"mailer","running":false}],"backup":{"made_at":"2026-01-01T00:00:00Z","proven_at":null,"newest_is_proven":false,"failed":null}}' ;;
  "backup app-1") echo '{"accepted":true}' ;;
  "backup web-1") echo '{"refused":"no_backup"}'; exit 3 ;;
  "restart app-1 mailer") echo '{"restarted":"mailer","running":true,"accepted":true}' ;;
  "restart app-1 sshd") echo '{"refused":"unknown_service"}'; exit 3 ;;
  "restart app-1 closed") exit 126 ;;
  "restart app-1 wrong") echo "Error executing command as another user: Not authorized" >&2; exit 127 ;;
  *) echo "web-1: Connection timed out" >&2; exit 1 ;;
esac
"#;

#[tokio::test]
async fn a_server_says_its_state_and_a_restart_says_how_it_ended() {
    let Some(world) = world().await else { return };
    let (status, _) = world.call(Method::GET, "/cloud/servers", Value::Null).await;
    assert_eq!(status, StatusCode::CONFLICT, "the plugin is off");
    world.install().await;

    let (status, value) = world.call(Method::GET, "/cloud/servers", Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(value["installed"], true);
    assert_eq!(value["servers"][0]["reading"]["state"], "unwell");
    let backup = &value["servers"][0]["reading"]["backup"];
    assert_eq!(backup["newest_is_proven"], false, "made is not proven");
    assert_eq!(value["servers"][1]["reading"], Value::Null);
    let problem = value["servers"][1]["problem"].as_str().expect("why");
    assert!(problem.contains("timed out"), "{problem}");

    let restart = |service: &'static str| {
        world.call(
            Method::POST,
            "/cloud/servers/app-1/restart",
            json!({ "service": service }),
        )
    };
    let (status, value) = restart("mailer").await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(value["running"], true);
    for (service, why) in [
        ("sshd", "not in its list"),
        ("closed", "Nobody gave the password"),
        ("wrong", "was not accepted"),
    ] {
        let (status, value) = restart(service).await;
        assert_eq!(status, StatusCode::BAD_GATEWAY, "{value}");
        assert!(value.to_string().contains(why), "{value}");
    }
    let written: Vec<(String,)> = sqlx::query_as(
        "SELECT outcome FROM audit_events WHERE action = 'cloud:server:restart' \
         AND actor_email = $1 ORDER BY outcome",
    )
    .bind(&world.email)
    .fetch_all(&world.pool)
    .await
    .expect("audit");
    let written: Vec<_> = written.iter().map(|(end,)| end.as_str()).collect();
    assert_eq!(written, ["error", "error", "error", "success"]);
}

#[tokio::test]
async fn a_backup_starts_where_it_is_set_up_and_is_written_down() {
    let Some(world) = world().await else { return };
    world.install().await;
    let (status, value) = world
        .call(Method::POST, "/cloud/servers/app-1/backup", Value::Null)
        .await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(value["accepted"], true);
    let (status, value) = world
        .call(Method::POST, "/cloud/servers/web-1/backup", Value::Null)
        .await;
    assert_eq!(status, StatusCode::BAD_GATEWAY, "{value}");
    assert!(value.to_string().contains("no backup is set up"), "{value}");
    let written: Vec<(String,)> = sqlx::query_as(
        "SELECT outcome FROM audit_events WHERE action = 'cloud:server:backup' \
         AND actor_email = $1 ORDER BY outcome",
    )
    .bind(&world.email)
    .fetch_all(&world.pool)
    .await
    .expect("audit");
    let written: Vec<_> = written.iter().map(|(end,)| end.as_str()).collect();
    assert_eq!(written, ["error", "success"]);
}

#[tokio::test]
async fn costs_are_written_by_a_person_or_read_from_the_bill_and_never_guessed() {
    let Some(world) = world().await else { return };
    world.install().await;
    let get = || world.call(Method::GET, "/cloud/costs", Value::Null);
    let (status, costs) = get().await;
    assert_eq!(status, StatusCode::OK, "{costs}");
    assert_eq!(costs, json!({ "servers": [], "google": null }));

    let price = |cents: i64, currency: &'static str| {
        let body = json!({ "monthly_cents": cents, "currency": currency });
        world.call(Method::PUT, "/cloud/costs/servers/app-1", body)
    };
    for (cents, currency) in [(-1, "EUR"), (100, "eur"), (100, "EURO")] {
        assert_eq!(
            price(cents, currency).await.0,
            StatusCode::UNPROCESSABLE_ENTITY
        );
    }
    price(1500, "EUR").await;
    let (_, costs) = price(1299, "EUR").await;
    assert_eq!(costs["servers"].as_array().map(Vec::len), Some(1));
    assert_eq!(costs["servers"][0]["monthly_cents"], 1299);

    let connect = |name: &'static str| {
        let table = format!("kepler-proj-1.bills.{name}");
        let body = json!({ "export_table": table });
        world.call(Method::PUT, "/cloud/costs/google", body)
    };
    let (status, _) = connect("customers").await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let (_, costs) = connect("gcp_billing_export_v1_01AB").await;
    let google = &costs["google"];
    assert!(google["problem"]
        .as_str()
        .is_some_and(|why| why.contains("Connect the key")));
    assert_eq!(google["spent"], json!([]), "unknown is not zero");

    world.connect_key().await;
    let (_, costs) = connect("gcp_billing_export_v1_01AB").await;
    let google = &costs["google"];
    assert_eq!(google["problem"], Value::Null, "{costs}");
    assert_eq!(google["month"], "2026-06");
    assert_eq!(google["spent"][0]["cents"], 1234);
    assert_eq!(google["spent"][0]["estimate_cents"], 2468);
    assert_eq!(google["old"], true, "its last row is from June");
    let asked = world.asked();
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].1, "/bigquery/projects/kepler-proj-1/queries");
    assert_eq!(asked[0].2["useLegacySql"], false);
    assert_eq!(asked[0].2["maximumBytesBilled"], "1000000000");
    get().await;
    get().await;
    assert_eq!(world.asked().len(), 1, "the bill was read again too soon");

    // A reading that fails keeps the older figure and says why.
    sqlx::query(
        "UPDATE cloud_billing_exports SET tried_at = NULL,
             export_table = 'kepler-proj-1.bills.gcp_billing_export_v1_CLOSED'
         WHERE organization_id = (SELECT m.organization_id FROM memberships m
             JOIN users u ON u.id = m.user_id WHERE u.email = $1)",
    )
    .bind(&world.email)
    .execute(&world.pool)
    .await
    .expect("another table");
    let (_, costs) = get().await;
    assert_eq!(costs["google"]["spent"][0]["cents"], 1234);
    let problem = costs["google"]["problem"].as_str().expect("why");
    assert!(problem.contains("Access Denied"), "{problem}");
    // A table that a person changes does not inherit it.
    let (_, costs) = connect("gcp_billing_export_v1_OTHER_CLOSED").await;
    assert_eq!(costs["google"]["spent"], json!([]));

    // Four readings are the most of a day, also after the export was disconnected.
    let asked = world.asked().len();
    let path = "/cloud/costs/google";
    let (_, costs) = world.call(Method::DELETE, path, Value::Null).await;
    assert_eq!(costs["google"], Value::Null);
    let (_, costs) = connect("gcp_billing_export_v1_01AB").await;
    let problem = costs["google"]["problem"].as_str().expect("why");
    assert!(problem.contains("four times"), "{problem}");
    assert_eq!(world.asked().len(), asked, "a fifth reading was paid");

    // An agent changes nothing, another organization sees nothing, and a member is refused.
    let body = json!({ "monthly_cents": 1, "currency": "EUR" });
    let (user, organization): (uuid::Uuid, uuid::Uuid) = sqlx::query_as(
        "SELECT u.id, m.organization_id FROM users u JOIN memberships m ON m.user_id = u.id
         WHERE u.email = $1",
    )
    .bind(&world.email)
    .fetch_one(&world.pool)
    .await
    .expect("ids");
    let now = chrono::Utc::now().timestamp();
    let agent = kepler_control_plane::auth_delegated::mint(user, organization, now, 600);
    for (method, path) in [
        (Method::PUT, "/cloud/costs/servers/app-1"),
        (Method::DELETE, "/cloud/costs/servers/app-1"),
        (Method::DELETE, "/cloud/costs/google"),
    ] {
        let address = format!("{}/api/v1{path}", world.url);
        let request = world.http.request(method, address).bearer_auth(&agent);
        let answer = request.json(&body).send().await.expect("request");
        assert_eq!(answer.status(), StatusCode::FORBIDDEN, "{path}");
        let why = answer.text().await.expect("why");
        assert!(why.contains("a person does it"), "{path}: {why}");
    }
    let other = self::world().await.expect("another organization");
    other.install().await;
    let (_, costs) = other.call(Method::GET, "/cloud/costs", Value::Null).await;
    assert_eq!(costs, json!({ "servers": [], "google": null }));

    let path = "/cloud/costs/servers/app-1";
    let (status, costs) = world.call(Method::DELETE, path, Value::Null).await;
    assert_eq!((status, &costs["servers"]), (StatusCode::OK, &json!([])));
    let (status, _) = world.call(Method::DELETE, path, Value::Null).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    sqlx::query(
        "UPDATE memberships SET role = 'member' WHERE user_id = (SELECT id FROM users WHERE email = $1)",
    )
    .bind(&world.email)
    .execute(&world.pool)
    .await
    .expect("demote");
    assert_eq!(get().await.0, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn a_credit_never_runs_out() {
    let Some(world) = world().await else { return };
    world.install().await;
    world.connect_key().await;
    let organization: uuid::Uuid = sqlx::query_scalar(
        "SELECT m.organization_id FROM memberships m JOIN users u ON u.id = m.user_id WHERE u.email = $1",
    )
    .bind(&world.email)
    .fetch_one(&world.pool)
    .await
    .expect("organization");
    let make = |name: &str, hours: Option<u32>| {
        let mut body = machine(name);
        body["accepted_hourly"] = json!(HOURLY);
        body["stop_after_hours"] = json!(hours);
        world.call(Method::POST, "/cloud/gcp/machines", body)
    };
    let get = || world.call(Method::GET, "/cloud/limit", Value::Null);
    let set = |credit: i64, keep: i64| {
        let body = json!({ "credit_cents": credit, "keep_cents": keep });
        world.call(Method::PUT, "/cloud/limit", body)
    };
    let look = || async {
        sqlx::query("UPDATE cloud_limits SET tried_at = NULL WHERE organization_id = $1")
            .bind(organization)
            .execute(&world.pool)
            .await
            .expect("due");
        let looked = kepler_control_plane::cloud::watch(&world.state, organization).await;
        looked.expect("a look");
    };
    let earlier = |hours: i32| {
        sqlx::query(
            "UPDATE cloud_meters SET counted_to = counted_to - make_interval(hours => $2),
                 asked_at = asked_at - make_interval(hours => $2) WHERE organization_id = $1",
        )
        .bind(organization)
        .bind(hours)
        .execute(&world.pool)
    };
    assert_eq!(get().await.1, json!({ "limit": null }));
    assert_eq!(set(1000, 1000).await.0, StatusCode::UNPROCESSABLE_ENTITY);

    // 10 to keep and 7 to spend: one machine of four hours fits twice, not three times.
    let (status, value) = set(1700, 1000).await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(value["limit"]["free_cents"], 700);
    let (status, _) = make("no-end", None).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    // Two together, one place: only one of them gets it.
    let (one, two) = tokio::join!(make("first", Some(6)), make("second", Some(6)));
    let mut answers = [one.0, two.0];
    answers.sort();
    assert_eq!(answers, [StatusCode::CREATED, StatusCode::CONFLICT]);
    let made = || {
        world
            .asked()
            .iter()
            .filter(|(_, path, _)| path.ends_with("/instances"))
            .count()
    };
    assert_eq!(
        made(),
        1,
        "Google was asked for a machine that does not fit"
    );
    look().await;
    let (_, value) = get().await;
    let limit = &value["limit"];
    assert_eq!(limit["problem"], Value::Null, "{value}");
    assert_eq!(limit["reached_at"], Value::Null);
    assert!(limit["promised_cents"].as_i64().unwrap() > 400, "{value}");

    // Ten hours nobody looked, and Google says it still runs: 7.30 are gone, and it is stopped.
    earlier(10).await.expect("earlier");
    look().await;
    let (_, value) = get().await;
    let limit = &value["limit"];
    assert!(limit["reached_at"].is_string(), "{value}");
    assert!(limit["left_cents"].as_i64().unwrap() <= 1000, "{value}");
    assert_eq!(limit["free_cents"], 0);
    let stops = || {
        world
            .asked()
            .iter()
            .filter(|(_, path, _)| path.ends_with("/stop"))
            .count()
    };
    assert_eq!(stops(), 1);
    let told = || {
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM notifications WHERE organization_id = $1 AND severity = 'critical'",
        )
        .bind(organization)
        .fetch_one(&world.pool)
    };
    look().await;
    assert_eq!(stops(), 1, "a stopped machine is stopped again");
    assert_eq!(told().await.expect("told"), 1, "said once");
    let name = if one.0 == StatusCode::CREATED {
        "first"
    } else {
        "second"
    };
    let start =
        format!("/cloud/gcp/machines/{name}/start?project=kepler-proj-1&zone=europe-west4-a");
    assert_eq!(
        world.call(Method::POST, &start, Value::Null).await.0,
        StatusCode::CONFLICT
    );
    assert_eq!(make("third", Some(1)).await.0, StatusCode::CONFLICT);

    // A person writes what Google shows now: it starts again, within the new figure.
    set(2000, 1000).await;
    let (status, value) = world.call(Method::POST, &start, Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{value}");
    // Without a credit nothing is counted.
    let (_, value) = world
        .call(Method::DELETE, "/cloud/limit", Value::Null)
        .await;
    assert_eq!(value, json!({ "limit": null }));
    look().await;
    assert_eq!(stops(), 1);
}
