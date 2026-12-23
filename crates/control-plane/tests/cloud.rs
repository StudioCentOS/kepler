//! Read-only cloud infrastructure endpoints against a real PostgreSQL.
//! Runs only with `KEPLER_TEST_DATABASE_URL`; skipped otherwise.

use std::time::Duration;

use kepler_control_plane::{api, state::AppState, store_core::secrets};
use reqwest::StatusCode;
use serde_json::{json, Value};
use sqlx::PgPool;
use uuid::Uuid;

const TEST_TIMEOUT: Duration = Duration::from_secs(120);

macro_rules! guarded_test {
    ($(#[$meta:meta])* async fn $name:ident() $body:block) => {
        $(#[$meta])*
        async fn $name() {
            let name = stringify!($name);
            if tokio::time::timeout(TEST_TIMEOUT, async move $body)
                .await
                .is_err()
            {
                panic!(
                    "test {name} timed out after {} s; report: the test did not finish within the per-test timeout",
                    TEST_TIMEOUT.as_secs()
                );
            }
        }
    };
}

struct Server {
    url: String,
    http: reqwest::Client,
}

impl Server {
    async fn get(&self, path: &str, token: Option<&str>) -> (StatusCode, Value) {
        let mut request = self.http.get(format!("{}{path}", self.url));
        if let Some(token) = token {
            request = request.bearer_auth(token);
        }
        let response = request.send().await.expect("request");
        let status = response.status();
        (
            status,
            response.json().await.unwrap_or(serde_json::Value::Null),
        )
    }

    async fn post(&self, path: &str, token: Option<&str>, body: Value) -> (StatusCode, Value) {
        let mut request = self.http.post(format!("{}{path}", self.url)).json(&body);
        if let Some(token) = token {
            request = request.bearer_auth(token);
        }
        let response = request.send().await.expect("request");
        let status = response.status();
        (
            status,
            response.json().await.unwrap_or(serde_json::Value::Null),
        )
    }

    async fn del(&self, path: &str, token: &str) -> (StatusCode, Value) {
        let response = self
            .http
            .delete(format!("{}{path}", self.url))
            .bearer_auth(token)
            .send()
            .await
            .expect("request");
        let status = response.status();
        (
            status,
            response.json().await.unwrap_or(serde_json::Value::Null),
        )
    }

    async fn register(&self) -> (String, String) {
        let email = format!("cloud-{}@example.com", uuid::Uuid::new_v4());
        let response = self
            .http
            .post(format!("{}/api/v1/auth/register", self.url))
            .json(&json!({ "email": email, "password": "kepler-test-pass" }))
            .send()
            .await
            .expect("request");
        let status = response.status();
        let value: Value = response.json().await.expect("json");
        assert_eq!(status, StatusCode::CREATED, "{value}");
        let token = value["token"].as_str().expect("token").to_string();
        let (status, value) = self
            .post(
                "/api/v1/store/plugins",
                Some(&token),
                json!({ "curatedSlug": "kepler-cloud" }),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{value}");
        (token, email)
    }
}

async fn org_id_for(pool: &PgPool, email: &str) -> Uuid {
    sqlx::query_scalar(
        "SELECT organization_id FROM memberships WHERE user_id = (SELECT id FROM users WHERE email = $1) LIMIT 1",
    )
    .bind(email)
    .fetch_one(pool)
    .await
    .expect("owner organization")
}

async fn server() -> Option<Server> {
    let database_url = std::env::var("KEPLER_TEST_DATABASE_URL").ok()?;
    let state = AppState::new(&database_url).await.expect("database");
    let router = api::router(state.clone()).with_state(state.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let url = format!("http://{}", listener.local_addr().expect("address"));
    tokio::spawn(async move { axum::serve(listener, router).await.expect("serve") });
    Some(Server {
        url,
        http: reqwest::Client::new(),
    })
}

async fn db_pool() -> PgPool {
    let database_url = std::env::var("KEPLER_TEST_DATABASE_URL").expect("KEPLER_TEST_DATABASE_URL");
    PgPool::connect(&database_url).await.expect("database")
}

guarded_test! {

#[tokio::test]
async fn cloud_ovh_status_and_config_are_read_only_and_authenticated() {
    let Some(server) = server().await else {
        return;
    };
    let (token, _email) = server.register().await;

    // Missing session: the endpoints are protected by bearer auth.
    let (status, _) = server.get("/api/v1/cloud/ovh/status", None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, _) = server.get("/api/v1/cloud/ovh/config", None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    // Any authenticated organization member can read OVH state (viewers too).
    let (status, value) = server.get("/api/v1/cloud/ovh/status", Some(&token)).await;
    assert_eq!(status, StatusCode::OK);
    let state = value["status"].as_str().expect("status");
    assert!(["ok", "attention", "unwell", "unknown"].contains(&state));
    assert!(value["reasons"].is_array() && value["read_at"].is_string(), "{value}");
    for field in [
        "os", "hostname", "kernel", "uptime", "ip", "ram", "disk", "cpu",
        "services", "username",
    ] {
        assert!(
            value[field].is_object() || value[field].is_string(),
            "missing status field {field}: {value}"
        );
    }
    for service in ["docker", "ssh", "ufw", "fail2ban"] {
        assert!(
            value["services"].get(service).is_some_and(|on| on.is_boolean() || on.is_null()),
            "services.{service} is on, off or not known: {value}"
        );
    }

    let (status, value) = server.get("/api/v1/cloud/ovh/config", Some(&token)).await;
    assert_eq!(status, StatusCode::OK);
    for field in [
        "hostname", "timezone", "locale", "username", "ssh_key_path", "git_username",
        "git_email", "default_branch", "git_editor", "mirror_country",
    ] {
        assert!(
            value[field].is_string() || value[field].is_null(),
            "missing config field {field}: {value}"
        );
        assert!(value.get(field).is_some(), "{field} is said even when nobody set it: {value}");
    }
}
}

guarded_test! {
#[tokio::test]
async fn cloud_resources_rbac_isolation_and_audit() {
    let Some(server) = server().await else {
        return;
    };
    let pool = db_pool().await;
    let (token, email) = server.register().await;
    let org_id = org_id_for(&pool, &email).await;

    // Missing session: writes are protected.
    let (status, _) = server
        .post(
            "/api/v1/cloud/resources",
            None,
            json!({
                "provider": "gcp",
                "resource_type": "instance",
                "name": "kepler-vm-1",
                "project_id": "kepler-proj-1",
                "region": "europe-west1"
            }),
        )
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    let (status, value) = server
        .post(
            "/api/v1/cloud/resources",
            Some(&token),
            json!({
                "provider": "gcp",
                "resource_type": "instance",
                "name": "kepler-vm-1",
                "project_id": "kepler-proj-1",
                "region": "europe-west1"
            }),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{value}");
    let resource_id = value["resource"]["id"].as_str().expect("id").to_string();
    assert_eq!(
        value["resource"]["organization_id"].as_str().expect("org"),
        org_id.to_string(),
        "resources belong to the calling organization"
    );
    assert_eq!(value["resource"]["name"], "kepler-vm-1");
    assert_eq!(value["resource"]["status"], "unknown");
    assert_eq!(value["resource"]["region"], "europe-west1");

    // Invalid provider is rejected.
    let (status, _) = server
        .post(
            "/api/v1/cloud/resources",
            Some(&token),
            json!({
                "provider": "aws",
                "resource_type": "instance",
                "name": "bad",
            }),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    // The resource shows in the owner's list.
    let (status, value) = server.get("/api/v1/cloud/resources", Some(&token)).await;
    assert_eq!(status, StatusCode::OK);
    let ids: Vec<String> = value["resources"]
        .as_array()
        .expect("resources array")
        .iter()
        .map(|row| row["id"].as_str().expect("id").to_string())
        .collect();
    assert!(ids.contains(&resource_id));

    // Another organization cannot see it.
    let (token_b, _email_b) = server.register().await;
    let (status, value) = server.get("/api/v1/cloud/resources", Some(&token_b)).await;
    assert_eq!(status, StatusCode::OK);
    let ids_b: Vec<String> = value["resources"]
        .as_array()
        .expect("resources array")
        .iter()
        .map(|row| row["id"].as_str().expect("id").to_string())
        .collect();
    assert!(!ids_b.contains(&resource_id));

    // Deleting from another organization returns not found; deleting as owner works.
    let (status, _) = server
        .del(&format!("/api/v1/cloud/resources/{resource_id}"), &token_b)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = server.del(&format!("/api/v1/cloud/resources/{resource_id}"), &token).await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    let (status, value) = server.get("/api/v1/cloud/resources", Some(&token)).await;
    assert_eq!(status, StatusCode::OK);
    assert!(value["resources"].as_array().expect("array").is_empty());

    // Both mutations are audited for the organization.
    let created: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM audit_events WHERE organization_id = $1 AND action = 'cloud:resource:create'",
    )
    .bind(org_id)
    .fetch_one(&pool)
    .await
    .expect("create audit");
    assert!(created >= 1, "cloud:resource:create must be audited");
    let deleted: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM audit_events WHERE organization_id = $1 AND action = 'cloud:resource:delete'",
    )
    .bind(org_id)
    .fetch_one(&pool)
    .await
    .expect("delete audit");
    assert!(deleted >= 1, "cloud:resource:delete must be audited");
}
}

guarded_test! {
#[tokio::test]
async fn cloud_credentials_are_sealed_never_in_clear_and_rbac_guarded() {
    let Some(server) = server().await else {
        return;
    };
    let pool = db_pool().await;
    let (token, email) = server.register().await;
    let _org_id = org_id_for(&pool, &email).await;
    let secret = "ovh-test-secret-token-9";

    let (status, value) = server
        .post(
            "/api/v1/cloud/credentials",
            Some(&token),
            json!({
                "provider": "ovh",
                "name": "ovh-main",
                "project_id": "kepler-proj-1",
                "secret": secret
            }),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{value}");
    let cred_id = value["id"].as_str().expect("id").to_string();

    // The sealed value and the plaintext secret never leave the server.
    let body = serde_json::to_string(&value).expect("serialize");
    assert!(!body.contains(secret), "plaintext secret must not be returned");
    assert!(
        !body.contains("sealed_secret"),
        "sealed vault value must not be returned"
    );

    // Listing returns redacted summaries only.
    let (status, value) = server.get("/api/v1/cloud/credentials", Some(&token)).await;
    assert_eq!(status, StatusCode::OK);
    let list_body = serde_json::to_string(&value).expect("serialize");
    assert!(!list_body.contains(secret));
    let summaries = value.as_array().expect("credentials array");
    assert!(summaries.iter().any(|row| row["id"].as_str().expect("id") == cred_id));
    assert!(
        summaries.iter().all(|row| !row.as_object().expect("object").contains_key("sealed_secret"))
    );

    // The row is sealed in the vault and opens with the same key material.
    let sealed: String = sqlx::query_scalar(
        "SELECT sealed_secret FROM cloud_credentials WHERE id = $1",
    )
    .bind(Uuid::parse_str(&cred_id).expect("credential id"))
    .fetch_one(&pool)
    .await
    .expect("sealed row");
    assert!(sealed.starts_with("autcir-enc:v1:"));
    let opened = secrets::unseal_secret(&sealed, &format!("cloud_credential:{cred_id}"))
        .expect("unseal with the vault key");
    assert_eq!(opened, secret);

    // Duplicate provider+name is rejected.
    let (status, _) = server
        .post(
            "/api/v1/cloud/credentials",
            Some(&token),
            json!({
                "provider": "ovh",
                "name": "ovh-main",
                "secret": "another-secret"
            }),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT);

    // Demote to viewer: reads stay allowed, writes and credential changes are denied.
    sqlx::query(
        "UPDATE memberships SET role = 'viewer' WHERE user_id = (SELECT id FROM users WHERE email = $1)",
    )
    .bind(&email)
    .execute(&pool)
    .await
    .expect("demote");

    let (status, _) = server
        .post(
            "/api/v1/cloud/resources",
            Some(&token),
            json!({
                "provider": "gcp",
                "resource_type": "instance",
                "name": "viewer-vm",
            }),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let (status, _) = server
        .post(
            "/api/v1/cloud/credentials",
            Some(&token),
            json!({
                "provider": "ovh",
                "name": "viewer-cred",
                "secret": "nope"
            }),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let (status, _) = server.del(&format!("/api/v1/cloud/credentials/{cred_id}"), &token).await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // Re-reading still works for the viewer.
    let (status, _) = server.get("/api/v1/cloud/credentials", Some(&token)).await;
    assert_eq!(status, StatusCode::OK);
}
}

guarded_test! {
#[tokio::test]
async fn cloud_gcp_projects_and_deploy_jobs_are_read_only() {
    let Some(server) = server().await else {
        return;
    };
    let pool = db_pool().await;
    let (token, email) = server.register().await;
    let org_id = org_id_for(&pool, &email).await;

    // Missing session is rejected.
    let (status, _) = server.get("/api/v1/cloud/gcp/projects", None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, _) = server.get("/api/v1/cloud/deploys/jobs", None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    // GCP projects come from the deployment environment; nothing is invented when unset.
    let (status, value) = server.get("/api/v1/cloud/gcp/projects", Some(&token)).await;
    assert_eq!(status, StatusCode::OK);
    assert!(value["configured"].is_boolean());
    let projects = value["projects"].as_array().expect("projects array");
    for project in projects {
        assert!(project["project_id"].is_string());
        assert_eq!(project["source"], "environment");
    }

    // Deploy jobs start empty for a fresh organization.
    let (status, value) = server.get("/api/v1/cloud/deploys/jobs", Some(&token)).await;
    assert_eq!(status, StatusCode::OK);
    assert!(value["jobs"].as_array().expect("jobs array").is_empty());

    // Insert one job directly (the server never writes deploy jobs yet; history is read-only).
    sqlx::query(
        "INSERT INTO cloud_deploy_jobs (organization_id, project_id, provider, resource_name, action, status)
         VALUES ($1, $2, $3, $4, $5, $6)",
    )
    .bind(org_id)
    .bind(Option::<String>::None)
    .bind("gcp")
    .bind("vm-1")
    .bind("deploy")
    .bind("succeeded")
    .execute(&pool)
    .await
    .expect("insert deploy job");

    let (status, value) = server.get("/api/v1/cloud/deploys/jobs", Some(&token)).await;
    assert_eq!(status, StatusCode::OK);
    let jobs = value["jobs"].as_array().expect("jobs array");
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0]["resource_name"], "vm-1");
    assert_eq!(jobs[0]["action"], "deploy");
    assert_eq!(jobs[0]["status"], "succeeded");

    // Another organization does not see it.
    let (token_b, _email_b) = server.register().await;
    let (status, value) = server.get("/api/v1/cloud/deploys/jobs", Some(&token_b)).await;
    assert_eq!(status, StatusCode::OK);
    assert!(value["jobs"].as_array().expect("jobs array").is_empty());
}
}

guarded_test! {
#[tokio::test]
async fn cloud_gcp_instances_report_not_configured_without_credentials() {
    let Some(server) = server().await else {
        return;
    };
    let (token, _email) = server.register().await;

    let (status, _) = server.get("/api/v1/cloud/gcp/instances", None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    let (status, value) = server.get("/api/v1/cloud/gcp/instances", Some(&token)).await;
    assert_eq!(status, StatusCode::OK);
    assert!(value["configured"].is_boolean());
    assert!(value["instances"].is_array());

    // A stored GCP credential that is not a usable service account never reaches the network.
    let (status, value) = server
        .post(
            "/api/v1/cloud/credentials",
            Some(&token),
            json!({
                "provider": "gcp",
                "name": "gcp-sa",
                "secret": "{}"
            }),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{value}");
    let (status, value) = server.get("/api/v1/cloud/gcp/instances", Some(&token)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(value["configured"], true);
    assert!(
        value["instances"]
            .as_array()
            .expect("instances array")
            .is_empty()
    );
}
}
