//! The defects of a product, against a made-up product that keeps the rules of decision 0046.
//!
//! Runs only with `KEPLER_TEST_DATABASE_URL`. It is its own test binary because it sets the variables of
//! the process: the keys of the products, and no model, so a plan ends at once.
#![cfg(unix)]

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use axum::{
    extract::{Path as Segments, State},
    http::{HeaderMap, StatusCode},
    routing::{get, post},
    Json, Router,
};
use chrono::{DateTime, Duration, Utc};
use kepler_control_plane::{api, auth_delegated, defects, state::AppState};
use reqwest::Method;
use serde_json::{json, Value};
use uuid::Uuid;

#[derive(Default)]
struct Made {
    list: Vec<Value>,
    /// Who has a defect: this answers 409 for the ones that are here.
    busy: Vec<String>,
    down: bool,
    /// Every call that was not a read, in order.
    said: Vec<(String, String, Value)>,
    wrong_key: usize,
}

type Product = Arc<Mutex<Made>>;

async fn listed(
    State(made): State<Product>,
    headers: HeaderMap,
) -> Result<Json<Value>, StatusCode> {
    let mut made = made.lock().expect("product");
    if headers["authorization"] != "Bearer a-key-for-the-test" {
        made.wrong_key += 1;
        return Err(StatusCode::FORBIDDEN);
    }
    if made.down {
        return Err(StatusCode::SERVICE_UNAVAILABLE);
    }
    Ok(Json(json!(made.list)))
}

async fn told(
    State(made): State<Product>,
    Segments((id, what)): Segments<(String, String)>,
    Json(body): Json<Value>,
) -> StatusCode {
    let mut made = made.lock().expect("product");
    if made.down {
        return StatusCode::SERVICE_UNAVAILABLE;
    }
    if made.busy.contains(&id) {
        return StatusCode::CONFLICT;
    }
    made.said.push((id, what, body));
    StatusCode::OK
}

async fn serve(router: Router) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let url = format!("http://{}", listener.local_addr().expect("address"));
    tokio::spawn(async move { axum::serve(listener, router).await.expect("serve") });
    url
}

struct Place {
    state: AppState,
    kepler: String,
    http: reqwest::Client,
    token: String,
    user: Uuid,
    organization: Uuid,
    project: Uuid,
    product: Product,
    address: String,
    now: DateTime<Utc>,
}

impl Place {
    async fn new(database_url: &str) -> Self {
        let state = AppState::new(database_url).await.expect("database");
        let kepler = serve(api::router(state.clone()).with_state(state.clone())).await;
        let product = Product::default();
        let address = serve(
            Router::new()
                .route("/defects", get(listed))
                .route("/defects/{id}/{what}", post(told))
                .with_state(product.clone()),
        )
        .await;
        let mut place = Self {
            state,
            kepler,
            http: reqwest::Client::new(),
            token: String::new(),
            user: Uuid::nil(),
            organization: Uuid::nil(),
            project: Uuid::nil(),
            product,
            address,
            now: Utc::now(),
        };
        let made = place.account().await;
        (place.token, place.user, place.organization) = made;
        sqlx::query(
            "INSERT INTO server_owner (organization_id, user_id) VALUES ($1, $2) \
             ON CONFLICT (id) DO UPDATE SET organization_id = $1, user_id = $2",
        )
        .bind(place.organization)
        .bind(place.user)
        .execute(&place.state.db)
        .await
        .expect("the owner of this server");
        let (status, made) = place
            .call(Method::POST, "/projects", json!({ "name": "Shop" }), true)
            .await;
        assert_eq!(status, 201, "{made}");
        place.project = id(&made["project"]);
        place
    }

    async fn account(&self) -> (String, Uuid, Uuid) {
        let account = json!({
            "email": format!("defects-{}@example.invalid", Uuid::new_v4()),
            "password": "kepler-test-pass"
        });
        let call = self
            .http
            .post(format!("{}/api/v1/auth/register", self.kepler));
        let made = call.json(&account).send().await.expect("register");
        let made: Value = made.json().await.expect("account");
        let token = made["token"].as_str().expect("token").to_string();
        (token, id(&made["user"]), id(&made["organization"]))
    }

    async fn call_as(
        &self,
        token: &str,
        method: Method,
        path: &str,
        body: Value,
        page: bool,
    ) -> (u16, Value) {
        let mut call = self
            .http
            .request(method, format!("{}/api/v1{path}", self.kepler))
            .bearer_auth(token);
        if page {
            call = call.header("x-kepler-client", "1");
        }
        if !body.is_null() {
            call = call.json(&body);
        }
        let answer = call.send().await.expect("call");
        let status = answer.status().as_u16();
        (status, answer.json().await.unwrap_or(Value::Null))
    }

    async fn call(&self, method: Method, path: &str, body: Value, page: bool) -> (u16, Value) {
        self.call_as(&self.token, method, path, body, page).await
    }

    fn source(&self, enabled: bool) -> Value {
        json!({ "address": self.address, "keyVariable": "KEPLER_DEFECTS_KEY_TEST", "enabled": enabled })
    }

    async fn switch(&self, enabled: bool) {
        let path = format!("/projects/{}/defect-source", self.project);
        let (status, said) = self
            .call(Method::PUT, &path, self.source(enabled), true)
            .await;
        assert_eq!(status, 200, "{said}");
        assert_eq!(said["keySet"], true);
    }

    /// The round of a later moment, and the end of the plan it may have started.
    async fn round_after(&mut self, minutes: i64) {
        self.now += Duration::minutes(minutes);
        defects::round(&self.state, self.now).await.expect("round");
        for _ in 0..200 {
            if !self
                .states()
                .await
                .values()
                .any(|state| state == "planning")
            {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        panic!("the plan did not end");
    }

    async fn defects(&self) -> Value {
        let path = format!("/projects/{}/defects", self.project);
        self.call(Method::GET, &path, Value::Null, false).await.1
    }

    async fn states(&self) -> BTreeMap<String, String> {
        let rows: Vec<(String, String)> = sqlx::query_as(
            "SELECT defect_id::text, state FROM product_defects WHERE project_id = $1",
        )
        .bind(self.project)
        .fetch_all(&self.state.db)
        .await
        .expect("defects");
        rows.into_iter().collect()
    }

    /// Puts a defect where work leaves it, without an agent.
    async fn put(&self, defect: &str, state: &str, commit: Option<&str>) {
        sqlx::query(
            "UPDATE product_defects SET state = $3, commit_id = $4, owes = NULL, reason = NULL, \
             next_try_at = NULL, taken_until = $5 WHERE project_id = $1 AND defect_id = $2::uuid",
        )
        .bind(self.project)
        .bind(defect)
        .bind(state)
        .bind(commit)
        .bind(self.now + Duration::hours(1))
        .execute(&self.state.db)
        .await
        .expect("defect");
    }

    fn said(&self) -> Vec<(String, String, Value)> {
        std::mem::take(&mut self.product.lock().expect("product").said)
    }
}

fn id(value: &Value) -> Uuid {
    value["id"].as_str().expect("id").parse().expect("uuid")
}

fn fault(id: &str, kind: &str) -> Value {
    json!({
        "id": id, "kind": kind, "subject": "mail-reader.service", "error_code": "timeout",
        "version": "1.4.0", "times": 3, "since": "2026-12-24T09:00:00Z"
    })
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
        .args(args)
        .output()
        .expect("git runs");
    assert!(out.status.success(), "git {args:?}");
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// A remote with a `dev` branch and the folder of the project on it.
fn repository() -> PathBuf {
    let base = std::env::temp_dir().join(format!("kepler-defects-{}", Uuid::new_v4()));
    let (remote, work) = (base.join("remote.git"), base.join("work"));
    std::fs::create_dir_all(&remote).expect("folder");
    git(&remote, &["init", "-q", "--bare", "-b", "dev"]);
    std::fs::create_dir_all(&work).expect("folder");
    git(&work, &["init", "-q", "-b", "dev"]);
    git(
        &work,
        &["remote", "add", "origin", remote.to_str().expect("path")],
    );
    git(&work, &["commit", "-q", "--allow-empty", "-m", "start"]);
    git(&work, &["push", "-q", "origin", "dev"]);
    work
}

const A: &str = "7f8b0a52-2f0f-4d8e-9d25-0a3a51f1c001";
const B: &str = "7f8b0a52-2f0f-4d8e-9d25-0a3a51f1c002";

/// One test: the owner of the server is one row, and two tests would take it from each other.
#[tokio::test]
async fn a_defect_is_taken_once_told_once_and_left_to_people_when_it_must_be() {
    let Some(database_url) = std::env::var("KEPLER_TEST_DATABASE_URL").ok() else {
        return;
    };
    std::env::set_var("KEPLER_DEFECTS_KEY_TEST", "a-key-for-the-test");
    // No model can answer: the plan ends as an error, which is all this test needs of it.
    std::env::set_var("KEPLER_MODEL_BASE_URL", "http://127.0.0.1:9");
    std::env::set_var("KEPLER_MODEL", "nobody");
    let mut place = Place::new(&database_url).await;

    // Only the person who set the server up, from the page. The secrets of the server have no address.
    let path = format!("/projects/{}/defect-source", place.project);
    let agent = auth_delegated::mint(place.user, place.organization, Utc::now().timestamp(), 600);
    for (token, page) in [(&agent, true), (&place.token, false)] {
        let body = place.source(true);
        let (status, _) = place.call_as(token, Method::PUT, &path, body, page).await;
        assert_eq!(status, 403);
    }
    for (name, value) in [
        ("keyVariable", "KEPLER_ENCRYPTION_KEY"),
        ("address", "http://product.example"),
    ] {
        let mut body = place.source(true);
        body[name] = json!(value);
        assert_eq!(place.call(Method::PUT, &path, body, true).await.0, 422);
    }

    // Off: nobody is asked.
    place.product.lock().expect("product").list = vec![
        fault(A, "service_down"),
        fault(B, "customer_message"),
        json!({ "id": "../accounts", "kind": "service_down" }),
    ];
    place.switch(false).await;
    place.round_after(2).await;
    assert!(place.states().await.is_empty());

    // The product's own agent has it: Kepler does not start.
    place.switch(true).await;
    place.product.lock().expect("product").busy = vec![A.to_string()];
    place.round_after(2).await;
    assert_eq!(place.states().await[A], "new");
    assert_eq!(place.said(), []);

    // Free again an hour later: taken once. The kind that is not on the list waits for a person.
    place.product.lock().expect("product").busy.clear();
    place.round_after(61).await;
    let states = place.states().await;
    assert_eq!(
        (states[A].as_str(), states[B].as_str()),
        ("released", "person")
    );
    assert_eq!(states.len(), 2);
    let said = place.said();
    assert_eq!(said.len(), 1, "{said:?}");
    assert_eq!((said[0].0.as_str(), said[0].1.as_str()), (A, "taken"));

    // The product is down: the message waits, and the work is not repeated.
    place.product.lock().expect("product").down = true;
    place.round_after(2).await;
    let source = place.defects().await["source"].clone();
    assert!(
        source["problem"]
            .as_str()
            .is_some_and(|why| why.contains("503")),
        "{source}"
    );
    place.product.lock().expect("product").down = false;
    place.round_after(6).await;
    let released = (
        A.to_string(),
        "released_back".to_string(),
        json!({ "reason": "stopped" }),
    );
    assert_eq!(place.said(), [released]);
    // Still on the list, and not tried again until a person says so.
    place.round_after(2).await;
    place.round_after(120).await;
    assert_eq!(place.said(), []);

    // A repair waits for the branch, whatever its author says.
    let work = repository();
    sqlx::query(
        "INSERT INTO repositories (id, organization_id, project_id, provider, owner, name, full_name, \
           url, local_path) VALUES ($1, $2, $3, 'local', 'local', 'shop', 'shop', '', $4)",
    )
    .bind(Uuid::new_v4())
    .bind(place.organization)
    .bind(place.project)
    .bind(work.to_str())
    .execute(&place.state.db)
    .await
    .expect("repository");
    git(&work, &["commit", "-q", "--allow-empty", "-m", "repair"]);
    let commit = git(&work, &["rev-parse", "HEAD"]);
    place.put(A, "saved", Some(&commit)).await;
    place.round_after(2).await;
    assert_eq!(place.said(), [], "it is only on this machine");
    git(&work, &["push", "-q", "origin", "dev"]);
    place.round_after(6).await;
    let said = place.said();
    assert_eq!(said.len(), 1, "{said:?}");
    assert_eq!(
        (said[0].1.as_str(), &said[0].2["commit"]),
        ("repaired", &json!(commit))
    );

    // Repaired, not released, and the fault is still there: no second repair.
    for minutes in [2, 90] {
        place.round_after(minutes).await;
    }
    assert_eq!(place.states().await[A], "repaired");
    assert_eq!(place.said(), []);
    let project = place.project;
    let start = |defect: &Value| {
        let id = defect["id"].as_str().expect("id");
        format!("/projects/{project}/defects/{id}/start")
    };
    let list = place.defects().await;
    let find = |state: &str| {
        let all = list["defects"].as_array().expect("defects");
        all.iter()
            .find(|one| one["state"] == state)
            .expect("defect")
            .clone()
    };
    assert_eq!(
        place
            .call(Method::POST, &start(&find("repaired")), Value::Null, true)
            .await
            .0,
        409
    );

    // Work goes on for longer than its hour, then the product gives the defect to somebody else.
    place
        .put(A, "saved", Some("0000000000000000000000000000000000000000"))
        .await;
    place.round_after(40).await;
    assert_eq!(
        place.said().iter().filter(|one| one.1 == "taken").count(),
        1
    );
    place.product.lock().expect("product").busy = vec![A.to_string()];
    place.round_after(40).await;
    assert_eq!(place.states().await[A], "lost");
    place.product.lock().expect("product").busy.clear();

    // A person starts what waited for one, and an agent cannot.
    let waiting = start(&find("person"));
    let as_agent = place.call_as(&agent, Method::POST, &waiting, Value::Null, true);
    assert_eq!(as_agent.await.0, 403);
    assert_eq!(
        place
            .call(Method::POST, &waiting, Value::Null, true)
            .await
            .0,
        204
    );
    place.round_after(2).await;
    assert_eq!(place.states().await[B], "released");

    // The run of a defect that started again is still a repair: its work never becomes ordinary work.
    let old: Uuid = sqlx::query_scalar(
        "INSERT INTO runs (id, project_id, goal, status) VALUES ($1, $2, 'repair', 'failed') RETURNING id",
    )
    .bind(Uuid::new_v4())
    .bind(place.project)
    .fetch_one(&place.state.db)
    .await
    .expect("run");
    let again = place.defects().await;
    let again = again["defects"]
        .as_array()
        .and_then(|all| all.iter().find(|one| one["state"] == "released"))
        .map(id)
        .expect("released");
    place.put(B, "planning", None).await;
    let linked = defects::keep::link(&place.state.db, again, old).await;
    assert!(linked.expect("link"));
    let late = defects::keep::link(&place.state.db, again, Uuid::nil()).await;
    assert!(late.is_err(), "a run that is not there");
    place.put(B, "person", None).await;
    let path = format!("/projects/{}/defects/{again}/start", place.project);
    assert_eq!(
        place.call(Method::POST, &path, Value::Null, true).await.0,
        204
    );
    let of_run = defects::keep::of_run(&place.state.db, old).await;
    assert_eq!(of_run.expect("read"), Some(again));

    // A repaired defect that the product refuses is not repaired.
    place.said();
    place.put(A, "saved", Some(&commit)).await;
    place.product.lock().expect("product").busy = vec![A.to_string()];
    place.round_after(6).await;
    assert_eq!(place.states().await[A], "lost");
    assert_eq!(place.product.lock().expect("product").wrong_key, 0);
    std::fs::remove_dir_all(work.parent().expect("base")).expect("clean");
}
