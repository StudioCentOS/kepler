//! The rules of the Browser plugin against a real PostgreSQL, and against the real Chrome that
//! `KEPLER_BROWSER` names. Runs only with `KEPLER_TEST_DATABASE_URL`; skipped otherwise.

use std::time::Duration;

use axum::{
    response::{Html, Redirect},
    routing::get,
    Router,
};
use kepler_control_plane::{api, state::AppState};
use reqwest::{Method, StatusCode};
use serde_json::{json, Value};
use sqlx::PgPool;

struct World {
    url: String,
    http: reqwest::Client,
    token: String,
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

    async fn rules(&self, level: &str, sites: &[&str]) -> (StatusCode, Value) {
        let rules = json!({ "level": level, "sites": sites });
        self.call(Method::PUT, "/plugins/browser", rules).await
    }

    async fn state(&self) -> Value {
        let (status, state) = self
            .call(Method::GET, "/plugins/browser", Value::Null)
            .await;
        assert_eq!(status, StatusCode::OK, "{state}");
        state
    }

    async fn step(&self, step: Value) -> (StatusCode, Value) {
        self.call(Method::POST, "/plugins/browser/step", step).await
    }
}

async fn serve(router: Router) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let address = listener.local_addr().expect("address").to_string();
    tokio::spawn(async move { axum::serve(listener, router).await.expect("serve") });
    address
}

/// An organization of its own, with the plugin installed.
async fn world() -> Option<World> {
    let database = std::env::var("KEPLER_TEST_DATABASE_URL").ok()?;
    let state = AppState::new(&database).await.expect("database");
    let url = format!(
        "http://{}",
        serve(api::router(state.clone()).with_state(state)).await
    );
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(60))
        .build()
        .expect("client");
    let email = format!("browser-{}@example.com", uuid::Uuid::new_v4());
    let person = json!({ "email": email, "password": "kepler-test-pass" });
    let register = http
        .post(format!("{url}/api/v1/auth/register"))
        .json(&person);
    let answer = register.send().await.expect("register");
    let value: Value = answer.json().await.expect("json");
    let world = World {
        token: value["token"].as_str().expect("token").to_string(),
        url,
        http,
        pool: PgPool::connect(&database).await.expect("database"),
    };
    let (status, _) = world
        .call(Method::GET, "/plugins/browser", Value::Null)
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "off until it is installed");
    let card = json!({ "curatedSlug": "kepler-browser" });
    let (status, value) = world.call(Method::POST, "/store/plugins", card).await;
    assert!(status.is_success(), "{value}");
    Some(world)
}

#[tokio::test]
async fn it_starts_at_look_and_opens_nothing_that_is_not_listed() {
    let Some(world) = world().await else { return };
    let state = world.state().await;
    assert_eq!(
        (&state["level"], &state["sites"]),
        (&json!("look"), &json!([]))
    );

    assert_eq!(
        world.rules("everything", &[]).await.0,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    assert_eq!(
        world.rules("look", &["file:///etc"]).await.0,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    assert_eq!(
        world.rules("look", &["Example.com"]).await.0,
        StatusCode::OK
    );
    assert_eq!(world.state().await["sites"], json!(["example.com"]));

    for url in [
        "https://example.org",
        "https://example.com.evil.org",
        "file:///etc/passwd",
    ] {
        let (status, _) = world.step(json!({ "action": "open", "url": url })).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{url}");
    }
    let (status, _) = world.step(json!({ "action": "click", "control": 1 })).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "look does not press");
}

#[tokio::test]
async fn cookies_are_counted_sealed_and_go_away_with_their_site() {
    let Some(world) = world().await else { return };
    world.rules("look", &["example.com", "example.net"]).await;
    let file = json!([
        { "name": "sid", "value": "a-very-private-word", "domain": ".example.com" },
        { "name": "other", "value": "2", "domain": "www.example.net" },
        { "name": "bank", "value": "3", "domain": "example.org" },
    ]);
    let (status, kept) = world
        .call(
            Method::PUT,
            "/plugins/browser/cookies",
            json!({ "file": file }),
        )
        .await;
    assert_eq!(
        (status, kept),
        (StatusCode::OK, json!({ "kept": 2, "left_out": 1 }))
    );

    let state = world.state().await;
    assert_eq!(state["cookies"].as_array().map(Vec::len), Some(2));
    assert!(!state.to_string().contains("a-very-private-word"));
    let sealed: Vec<Option<String>> =
        sqlx::query_scalar("SELECT sealed_cookies FROM browser_plugin")
            .fetch_all(&world.pool)
            .await
            .expect("rows");
    assert!(!sealed
        .iter()
        .flatten()
        .any(|text| text.contains("a-very-private-word")));

    world.rules("look", &["example.net"]).await;
    world.rules("look", &["example.com", "example.net"]).await;
    let left = &world.state().await["cookies"];
    assert_eq!(left, &json!([{ "site": "example.net", "count": 1 }]));
    let path = "/plugins/browser/cookies/example.net";
    world.call(Method::DELETE, path, Value::Null).await;
    assert_eq!(world.state().await["cookies"], json!([]));
}

fn number(page: &Value, name: &str) -> Value {
    let controls = page["controls"].as_array().expect("controls");
    let found = controls.iter().find(|control| control["name"] == name);
    found.unwrap_or_else(|| panic!("no {name}: {page}"))["number"].clone()
}

#[tokio::test]
async fn a_real_browser_obeys_the_level_and_the_list() {
    // A build machine has no browser, or one that its cage does not let start.
    if std::env::var_os("KEPLER_BROWSER").is_none() {
        return;
    }
    let Some(world) = world().await else { return };
    let page = "<title>Shop</title><label>Word <input id=w></label>\
        <label>Key <input type=password></label><a href='/away'>Away</a>\
        <button onclick=\"out.innerText='Hello '+w.value\">Greet</button><p id=out></p>";
    // `localhost` is not `127.0.0.1`: another site that answers.
    let away = serve(Router::new().route("/", get(|| async { Html("outside") }))).await;
    let away = format!("http://{}/", away.replace("127.0.0.1", "localhost"));
    let site = serve(
        Router::new()
            .route("/", get(move || async move { Html(page) }))
            .route("/away", get(move || async move { Redirect::to(&away) })),
    )
    .await;
    let open = json!({ "action": "open", "url": format!("http://{site}/") });

    world.rules("act", &[&site]).await;
    let (status, shop) = world.step(open.clone()).await;
    assert_eq!(status, StatusCode::OK, "{shop}");
    assert_eq!(shop["title"], "Shop");
    let word = json!({ "action": "type", "control": number(&shop, "Word"), "text": "Ada" });
    assert_eq!(world.step(word).await.0, StatusCode::OK);
    let greet = json!({ "action": "click", "control": number(&shop, "Greet") });
    let (_, greeted) = world.step(greet.clone()).await;
    assert!(
        greeted["text"]
            .as_str()
            .expect("text")
            .contains("Hello Ada"),
        "{greeted}"
    );
    let key = json!({ "action": "type", "control": number(&shop, "Key"), "text": "secret" });
    assert_eq!(world.step(key).await.0, StatusCode::FORBIDDEN);
    let (status, stopped) = world
        .step(json!({ "action": "click", "control": number(&shop, "Away") }))
        .await;
    assert_eq!(status, StatusCode::BAD_GATEWAY, "{stopped}");
    assert!(stopped["message"]
        .as_str()
        .expect("why")
        .contains("not one of the sites"));

    // `ask`: nothing happens before the yes, and a no is a no.
    world.rules("ask", &[&site]).await;
    for (answer, expected) in [
        ("rejected", StatusCode::FORBIDDEN),
        ("approved", StatusCode::OK),
    ] {
        world.step(open.clone()).await;
        let decide = async {
            loop {
                tokio::time::sleep(Duration::from_millis(200)).await;
                let changed = sqlx::query(
                    "UPDATE approvals SET status = $1 WHERE status = 'pending' AND resource = $2",
                )
                .bind(answer)
                .bind(format!("http://{site}/"))
                .execute(&world.pool)
                .await
                .expect("answer");
                if changed.rows_affected() > 0 {
                    return;
                }
            }
        };
        let ((status, after), ()) = tokio::join!(world.step(greet.clone()), decide);
        assert_eq!(status, expected, "{after}");
    }
    world.step(json!({ "action": "close" })).await;
    assert_eq!(world.state().await["open"], false);
}

/// Stands for the er0s browser: it writes down what it was asked and answers one page.
fn person_browser(folder: &std::path::Path) -> std::path::PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let program = folder.join("browser");
    let page = r#"{"url":"https://example.com/","title":"Mine","text":"signed in","cut":false,"controls":[{"ref":7,"kind":"button","name":"Search"},{"ref":8,"kind":"input","name":"Code","secret":true},{"ref":9,"kind":"button","name":"Gone","disabled":true},{"ref":10,"kind":"button","name":"Pay now"}]}"#;
    let script = format!(
        "#!/bin/sh\necho \"$ER0S_AGENTE|$*\" >> '{0}/asked'\ncase \"$*\" in\n\
         *status*) echo '{{\"on\":true,\"accounts\":[\"work\",\"home\"]}}';;\n\
         *' work 10') echo '{{\"code\":\"owner_only\",\"error\":\"x\"}}'; exit 3;;\n\
         *read*) echo '{page}';;\n*) echo '{{}}';;\nesac\n",
        folder.display()
    );
    std::fs::write(&program, script).expect("program");
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o700)).expect("mode");
    program
}

#[tokio::test]
async fn with_an_account_the_browser_of_the_person_does_the_steps() {
    let Some(world) = world().await else { return };
    let folder = std::env::temp_dir().join(format!("kepler-account-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&folder).expect("folder");
    std::env::set_var("KEPLER_ACCOUNT_BROWSER", person_browser(&folder));

    assert_eq!(world.state().await["accounts"], json!(["work", "home"]));
    let choose =
        |account: &str| json!({ "level": "act", "sites": ["example.com"], "account": account });
    let (status, _) = world
        .call(Method::PUT, "/plugins/browser", choose("nobody-here"))
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let (status, _) = world
        .call(Method::PUT, "/plugins/browser", choose("work"))
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(world.state().await["account"], "work");

    let open = |url: &str| json!({ "action": "open", "url": url });
    let (status, _) = world.step(open("https://example.org")).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "the list still rules");
    let (status, page) = world.step(open("https://example.com/")).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert_eq!(page["controls"][0]["number"], 7);
    assert_eq!(page["controls"].as_array().expect("controls").len(), 3);

    let write = json!({ "action": "type", "control": 8, "text": "1234" });
    assert_eq!(world.step(write).await.0, StatusCode::FORBIDDEN);
    let click = |number: u32| json!({ "action": "click", "control": number });
    assert_eq!(world.step(click(7)).await.0, StatusCode::OK);
    let (status, said) = world.step(click(10)).await;
    assert_eq!(status, StatusCode::BAD_GATEWAY, "a person pays");
    assert!(said.to_string().contains("only a person"), "{said}");

    let asked = std::fs::read_to_string(folder.join("asked")).expect("asked");
    assert!(
        asked.contains("open --siti example.com -- work https://example.com/"),
        "{asked}"
    );
    assert!(!asked.contains("1234"), "{asked}");
    let _ = std::fs::remove_dir_all(&folder);
}
