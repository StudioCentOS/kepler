//! Importing a vault and the doctrine, over a real PostgreSQL and the HTTP API.
//!
//! Runs only with `KEPLER_TEST_DATABASE_URL`, like the other PostgreSQL tests.

use kepler_control_plane::{
    api,
    brain::{
        import::{self, SourceNote},
        prompt,
    },
    state::AppState,
};
use reqwest::Method;
use serde_json::{json, Value};
use uuid::Uuid;

struct Server {
    url: String,
    http: reqwest::Client,
    state: AppState,
}

impl Server {
    async fn call(&self, method: Method, path: &str, token: &str, body: Value) -> Value {
        let mut request = self.http.request(method, format!("{}{path}", self.url));
        if !token.is_empty() {
            request = request.bearer_auth(token);
        }
        if !body.is_null() {
            request = request.json(&body);
        }
        let response = request.send().await.expect("request");
        let status = response.status();
        let value: Value = response.json().await.unwrap_or(Value::Null);
        assert!(status.is_success(), "{path}: {status} {value}");
        value
    }

    /// Token, user and organization of a new owner.
    async fn register(&self) -> (String, Uuid, Uuid) {
        let email = format!("import-{}@example.invalid", Uuid::new_v4());
        let body = json!({ "email": email, "password": "kepler-test-pass" });
        let value = self
            .call(Method::POST, "/api/v1/auth/register", "", body)
            .await;
        let user: Uuid = value["user"]["id"].as_str().unwrap().parse().unwrap();
        let organization =
            sqlx::query_scalar("SELECT organization_id FROM memberships WHERE user_id = $1")
                .bind(user)
                .fetch_one(&self.state.db)
                .await
                .unwrap();
        (value["token"].as_str().unwrap().into(), user, organization)
    }

    async fn project(&self, token: &str) -> Uuid {
        let body = json!({ "name": format!("import-{}", Uuid::new_v4()) });
        let value = self
            .call(Method::POST, "/api/v1/projects", token, body)
            .await;
        value["id"].as_str().unwrap().parse().unwrap()
    }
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
    let http = reqwest::Client::new();
    Some(Server { url, http, state })
}

fn note(title: &str, content: &str) -> SourceNote {
    SourceNote {
        title: title.into(),
        content: content.into(),
        tags: Vec::new(),
    }
}

#[tokio::test]
async fn a_vault_is_copied_once_kept_private_and_updated_with_its_history() {
    let Some(server) = server().await else {
        return;
    };
    let pool = &server.state.db;
    let (token, owner, organization) = server.register().await;
    let project = server.project(&token).await;

    // A note the owner imported from the screen before is continued, not copied a second time.
    let body =
        json!({ "scope": "owner", "kind": "context", "title": "Area/One", "content": "old" });
    server
        .call(Method::POST, "/api/v1/brain/entries", &token, body)
        .await;

    let secret = ["ghp", "_", &"a1B2".repeat(9)].concat();
    let one = "---\ntags: [x]\n---\nWrite to someone@example.com, see [[Two]].\n";
    let mut notes = vec![
        note("Area/One", one),
        note("Two", &format!("token {secret} and [a link](x.md)")),
    ];
    let dry = import::import_vault(pool, organization, owner, &notes, true)
        .await
        .unwrap();
    assert_eq!((dry.created, dry.updated), (1, 1));
    let first = import::import_vault(pool, organization, owner, &notes, false)
        .await
        .unwrap();
    assert_eq!(first, dry, "a dry run writes nothing and counts the same");
    assert_eq!(
        (first.links_in_files, first.links_stored, first.redacted),
        (2, 2, 1)
    );

    let list = "/api/v1/brain/entries?scope=owner";
    let stored = server.call(Method::GET, list, &token, Value::Null).await;
    let stored = stored.as_array().unwrap();
    assert_eq!(stored.len(), 2);
    assert!(stored.iter().all(|entry| entry["status"] == "draft"));
    let copied = stored
        .iter()
        .find(|entry| entry["title"] == "Area/One")
        .unwrap();
    assert_eq!(copied["content"], one, "the owner's own text is untouched");
    assert!(!stored
        .iter()
        .any(|entry| entry.to_string().contains(&secret)));
    let versions = format!(
        "/api/v1/brain/entries/{}/versions",
        copied["id"].as_str().unwrap()
    );
    let versions = server
        .call(Method::GET, &versions, &token, Value::Null)
        .await;
    assert_eq!(versions.as_array().unwrap().len(), 2);

    let prompt = prompt::load(pool, project, None).await.unwrap_or_default();
    assert!(
        !prompt.contains("someone@example.com"),
        "no prompt has a private note"
    );

    let again = import::import_vault(pool, organization, owner, &notes, false)
        .await
        .unwrap();
    assert_eq!((again.unchanged, again.created, again.updated), (2, 0, 0));
    notes.pop();
    let fewer = import::import_vault(pool, organization, owner, &notes, false)
        .await
        .unwrap();
    assert_eq!(
        (fewer.without_file, fewer.archived),
        (1, 0),
        "never removed"
    );
}

#[tokio::test]
async fn the_doctrine_is_served_to_its_organization_and_follows_its_files() {
    let Some(server) = server().await else {
        return;
    };
    let pool = &server.state.db;
    let (token, owner, organization) = server.register().await;
    let (stranger, _, _) = server.register().await;
    let project = server.project(&token).await;

    let text = "# Rules\n- Push to dev at once.\n- Never push to main.\n# Old\n- Gone soon.\n";
    let notes = import::read_doctrine("RULES", text);
    let first = import::import_doctrine(pool, organization, owner, &notes, false)
        .await
        .unwrap();
    assert_eq!((first.created, first.archived), (2, 0));

    let path = "/api/v1/brain/doctrine";
    let index = server.call(Method::GET, path, &token, Value::Null).await;
    assert_eq!(index["sections"].as_array().unwrap().len(), 2);
    assert_eq!(index["rules"], json!([]));
    let found = server
        .call(
            Method::GET,
            &format!("{path}?q=push%20MAIN"),
            &token,
            Value::Null,
        )
        .await;
    assert_eq!(
        found["rules"],
        json!([{ "section": "RULES/Rules", "text": "- Never push to main." }])
    );
    let foreign = server.call(Method::GET, path, &stranger, Value::Null).await;
    assert_eq!(foreign["sections"], json!([]));
    let prompt = prompt::load(pool, project, None).await.unwrap_or_default();
    assert!(!prompt.contains("Never push to main"));

    let shorter = import::read_doctrine("RULES", "# Rules\n- Push to dev at once.\n");
    let second = import::import_doctrine(pool, organization, owner, &shorter, false)
        .await
        .unwrap();
    assert_eq!((second.updated, second.archived), (1, 1));
    let index = server.call(Method::GET, path, &token, Value::Null).await;
    assert_eq!(index["sections"].as_array().unwrap().len(), 1);

    // A section that returns to the file is the same entry, active again.
    let back = import::import_doctrine(pool, organization, owner, &notes, false)
        .await
        .unwrap();
    assert_eq!((back.created, back.updated), (0, 2));
}
