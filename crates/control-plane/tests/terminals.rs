//! The terminals, and the Brain beside this one, are for the person who set the server up, from the page or the
//! app, and for nobody else.
//!
//! Runs only with `KEPLER_TEST_DATABASE_URL`. It is its own test binary because it points the process at a
//! stand-in for the program that keeps the terminals.
#![cfg(unix)]

use kepler_control_plane::{api, auth_delegated, state::AppState};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use uuid::Uuid;

struct Server {
    http: reqwest::Client,
    url: String,
}

impl Server {
    async fn account(&self) -> (String, Uuid, Uuid) {
        let account = json!({
            "email": format!("terminals-{}@example.invalid", Uuid::new_v4()),
            "password": "kepler-test-pass"
        });
        let call = self.http.post(format!("{}/api/v1/auth/register", self.url));
        let made = call.json(&account).send().await.expect("register");
        let made: Value = made.json().await.expect("account");
        let id = |kind: &str| -> Uuid {
            let found = made[kind]["id"].as_str().expect("id");
            found.parse().expect("uuid")
        };
        let token = made["token"].as_str().expect("token").to_string();
        (token, id("user"), id("organization"))
    }

    /// Who the app of this computer is signed in as.
    async fn app(&self) -> (String, Uuid) {
        let call = self
            .http
            .post(format!("{}/api/v1/desktop/session", self.url));
        let call = call.header("x-kepler-desktop-credential", "terminals-app");
        let made = call.send().await.expect("desktop session");
        assert_eq!(made.status().as_u16(), 200);
        let made: Value = made.json().await.expect("session");
        let id = made["user"]["id"].as_str().expect("id");
        let token = made["token"].as_str().expect("token").to_string();
        (token, id.parse().expect("uuid"))
    }

    /// How many terminals the caller is told of, and what one of them shows, or the status of the refusal.
    async fn sees(&self, token: &str, page: bool) -> (usize, Result<String, u16>) {
        let get = |path: &str| {
            let call = self.http.get(format!("{}/api/v1{path}", self.url));
            let call = call.bearer_auth(token);
            if page {
                call.header("x-kepler-client", "1")
            } else {
                call
            }
        };
        let list = get("/terminals").send().await.expect("list");
        assert_eq!(list.status().as_u16(), 200);
        assert_eq!(list.headers()["cache-control"], "no-store");
        let list: Value = list.json().await.expect("terminals");
        let found = list["terminals"].as_array().expect("terminals").len();
        assert_eq!(list["available"], json!(found > 0));
        let beside = get("/brain/beside?q=price").send().await.expect("beside");
        assert_eq!(beside.headers()["cache-control"], "no-store");
        let beside: Value = beside.json().await.expect("notes");
        let known = beside["found"].as_array().expect("notes").len();
        assert_eq!(known > 0, found > 0, "one guard for both");
        assert_eq!(beside["name"].is_null(), found == 0);
        let day = "from=2026-03-01T00:00:00Z&to=2026-03-02T00:00:00Z";
        let past = get(&format!("/terminals/history?{day}")).send().await;
        let past = past.expect("history");
        assert_eq!(past.headers()["cache-control"], "no-store");
        let past: Value = past.json().await.expect("messages");
        assert_eq!(past["available"], json!(found > 0), "one guard for all");
        let said = past["messages"].as_array().expect("messages");
        assert_eq!(said.len(), found.min(1), "the words of agents");
        if found > 0 {
            assert_eq!(said[0]["text"], "bread is ready");
            let baker = &past["agents"][0];
            assert_eq!(baker["id"], "desk/t2");
            assert_eq!(baker["unanswered"]["events"][0]["id"], "m1");
            assert_eq!(baker["closed"]["value"], Value::Null, "not measured");
        }
        let screen = get("/terminals/screen?id=t1").send().await.expect("screen");
        assert_eq!(screen.headers()["cache-control"], "no-store");
        let status = screen.status().as_u16();
        let screen: Value = screen.json().await.expect("text");
        let text = screen["text"].as_str().map(|text| text.trim().to_string());
        (found, text.ok_or(status))
    }
}

impl Server {
    /// Says where a project lives and starts an agent there: the two answers.
    async fn starts(&self, token: &str, page: bool, project: &str, home: Value) -> (u16, u16) {
        let headed = |call: reqwest::RequestBuilder| {
            let call = call.bearer_auth(token);
            if page {
                call.header("x-kepler-client", "1")
            } else {
                call
            }
        };
        let at = format!("{}/api/v1", self.url);
        let call = headed(self.http.patch(format!("{at}/projects/{project}")));
        let call = call.json(&json!({ "home": home }));
        let homed = call.send().await.expect("home").status().as_u16();
        let call = headed(self.http.post(format!("{at}/terminals")));
        let call = call.json(&json!({ "projectId": project, "task": "--bake aubergine" }));
        (homed, call.send().await.expect("start").status().as_u16())
    }

    async fn question(&self, token: &str) -> Value {
        let at = format!("{}/api/v1/terminals/screen?id=asks", self.url);
        let call = self.http.get(at).bearer_auth(token);
        let call = call.header("x-kepler-client", "1");
        let screen: Value = call
            .send()
            .await
            .expect("screen")
            .json()
            .await
            .expect("json");
        screen["question"].clone()
    }

    async fn answers(&self, token: &str, page: bool, id: &str, mark: &Value, option: usize) -> u16 {
        let at = format!("{}/api/v1/terminals/answer", self.url);
        let mut call = self.http.post(at).bearer_auth(token);
        if page {
            call = call.header("x-kepler-client", "1");
        }
        let call = call.json(&json!({ "id": id, "mark": mark, "option": option }));
        call.send().await.expect("answer").status().as_u16()
    }

    async fn writes(&self, token: &str, page: bool, id: &str, text: &str) -> u16 {
        let call = self
            .http
            .post(format!("{}/api/v1/terminals/message", self.url));
        let mut call = call.bearer_auth(token);
        if page {
            call = call.header("x-kepler-client", "1");
        }
        let call = call.json(&json!({ "id": id, "text": text }));
        call.send().await.expect("write").status().as_u16()
    }
}

#[tokio::test]
async fn only_the_owner_of_the_server_sees_the_terminals_and_only_from_the_page() {
    use std::os::unix::fs::PermissionsExt;
    let Ok(database_url) = std::env::var("KEPLER_TEST_DATABASE_URL") else {
        return;
    };
    let program = std::env::temp_dir().join(format!("kepler-terminals-{}", Uuid::new_v4()));
    let list = json!({"terminals": [{"address": "t1", "agent": "a", "status": "working"}, {"address": "asks", "agent": "a", "status": "blocked"}, {"address": "odd", "agent": "a"}, {"address": "rest", "agent": "a", "status": "done"}, {"address": "no", "agent": "a", "status": "idle"}, {"address": "slow", "agent": "a", "status": "idle"}]});
    std::fs::write(
        &program,
        format!("#!/bin/sh\ncase \"$1\" in run) printf '%s|' \"$@\" >> \"$0.typed\"; echo '{{\"address\":\"far/t9\"}}';; machine) echo '{{\"machines\":[{{\"name\":\"far\",\"state\":\"connected\",\"host\":\"x\"}}]}}';; read) case \"$*\" in *' asks') cat \"$0.asked\";; *) echo 'a private screen';; esac;; keys) printf '%s|' \"$@\" >> \"$0.typed\";; send) case \"$*\" in *' no '*) echo \"refused: $*\" >&2; exit 9;; *' slow '*) exec sleep 60;; esac; printf '%s|' \"$@\" >> \"$0.typed\";; *) echo '{list}';; esac\n"),
    )
    .expect("program");
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).expect("mode");
    std::env::set_var("KEPLER_TERMINALS", &program);
    let beside = program.with_extension("beside");
    let note = json!({"found": [{"title": "Prices", "text": "A private price"}]});
    std::fs::write(&beside, format!("#!/bin/sh\necho '{note}'\n")).expect("program");
    std::fs::set_permissions(&beside, std::fs::Permissions::from_mode(0o755)).expect("mode");
    std::env::set_var("KEPLER_BRAIN_BESIDE", format!("Shop={}", beside.display()));

    let past = program.with_extension("history");
    std::fs::create_dir(&past).expect("folder");
    std::fs::set_permissions(&past, std::fs::Permissions::from_mode(0o700)).expect("mode");
    let read = json!({"machines": {"desk": {"at": "2026-03-01T12:00:00Z"}}});
    std::fs::write(past.join("state.json"), read.to_string()).expect("state");
    std::fs::write(past.join("settings.json"), "{\"machine\": \"desk\"}").expect("settings");
    let told = json!({"id": "m1", "at": "2026-03-01T10:00:00Z", "kind": "received", "machine": "desk",
        "session": "s", "from": "far/t1", "text": "bread is ready"});
    let place = json!({"id": "p1", "at": "2026-03-01T09:00:00Z", "kind": "terminal", "machine": "desk",
        "session": "s", "from": "desk/t2"});
    std::fs::write(past.join("events.jsonl"), format!("{place}\n{told}\n")).expect("events");
    std::env::set_var("KEPLER_HISTORY", &past);

    let state = AppState::new(&database_url).await.expect("database");
    let router = api::router(state.clone()).with_state(state.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let url = format!("http://{}", listener.local_addr().expect("address"));
    tokio::spawn(async move { axum::serve(listener, router).await.expect("serve") });
    let server = Server {
        http: reqwest::Client::new(),
        url,
    };
    let (owner, person, organization) = server.account().await;
    let (other, second, _) = server.account().await;
    sqlx::query(
        "INSERT INTO server_owner (organization_id, user_id) VALUES ($1, $2) \
         ON CONFLICT (id) DO UPDATE SET organization_id = $1, user_id = $2",
    )
    .bind(organization)
    .bind(person)
    .execute(&state.db)
    .await
    .expect("the owner of this server");

    // The app and the page are one account: the app is signed in as the person the server belongs to.
    std::env::set_var("KEPLER_DESKTOP_CREDENTIAL", "terminals-app");
    let (app, who) = server.app().await;
    assert_eq!(who, person);
    assert_eq!(server.sees(&app, true).await.0, 6);
    let named = |id: Uuid| {
        sqlx::query_scalar::<_, String>("SELECT name FROM users WHERE id = $1")
            .bind(id)
            .fetch_one(&state.db)
    };
    assert_ne!(named(person).await.expect("name"), "Local");
    let role = |role: &'static str| {
        sqlx::query("UPDATE memberships SET role = $1 WHERE user_id = $2")
            .bind(role)
            .bind(person)
            .execute(&state.db)
    };
    // Who no longer owns the organization is not handed out with the credential of the computer.
    role("member").await.expect("member");
    let (_, who) = server.app().await;
    assert_ne!(who, person);
    assert_eq!(named(who).await.expect("name"), "Local");
    role("owner").await.expect("owner");

    let typed = program.with_extension("typed");
    let written = || std::fs::read_to_string(&typed).unwrap_or_default();
    // Off until it is turned on, for the owner too.
    assert_eq!(server.writes(&owner, true, "t1", "go on").await, 404);
    std::env::set_var("KEPLER_TERMINALS_WRITE", "on");
    let nothing = (0, Err(404));
    assert_eq!(
        server.sees(&owner, true).await,
        (6, Ok("a private screen".to_string()))
    );
    assert_eq!(server.sees(&owner, false).await, nothing, "a program");
    // The voice asks like this too: its tools carry the token of the owner and nothing more.
    assert_eq!(server.writes(&owner, false, "t1", "go on").await, 404);
    let now = chrono::Utc::now().timestamp();
    let agent = auth_delegated::mint(person, organization, now, 600);
    for page in [true, false] {
        assert_eq!(server.sees(&agent, page).await, nothing, "an agent");
        assert_eq!(server.writes(&agent, page, "t1", "go on").await, 404);
    }
    assert_eq!(server.sees(&other, true).await, nothing, "a stranger");
    // The same organization, first as a member and then as another owner of it.
    sqlx::query("DELETE FROM memberships WHERE user_id = $1")
        .bind(second)
        .execute(&state.db)
        .await
        .expect("left");
    for role in ["member", "owner"] {
        sqlx::query(
            "INSERT INTO memberships (organization_id, user_id, role) VALUES ($1, $2, $3) \
             ON CONFLICT (organization_id, user_id) DO UPDATE SET role = $3",
        )
        .bind(organization)
        .bind(second)
        .bind(role)
        .execute(&state.db)
        .await
        .expect("second member");
        assert_eq!(server.sees(&other, true).await, nothing, "second {role}");
        assert_eq!(server.writes(&other, true, "t1", "go on").await, 404);
    }
    assert_eq!(server.sees(&owner, true).await.0, 6);

    // What asks something, what is not known and what is a key: nothing is typed.
    assert_eq!(server.writes(&owner, true, "asks", "yes").await, 409);
    assert_eq!(server.writes(&owner, true, "odd", "go on").await, 409);
    assert_eq!(server.writes(&owner, true, "--force", "go on").await, 404);
    assert_eq!(server.writes(&owner, true, "t1", " ").await, 422);
    assert_eq!(server.writes(&owner, true, "t1", "a\u{1b}b").await, 422);
    assert_eq!(written(), "");
    assert_eq!(server.writes(&owner, true, "t1", "--force it").await, 204);
    assert_eq!(written(), "send|--if|working|--|t1|--force it|");
    assert_eq!(server.writes(&owner, true, "rest", "aubergine").await, 204);
    let rest = "send|--|rest|aubergine|";
    assert!(written().ends_with(rest), "no word for done: {}", written());
    assert_eq!(server.writes(&owner, true, "no", "aubergine").await, 409);
    assert_eq!(server.writes(&owner, true, "slow", "aubergine").await, 502);
    assert!(written().ends_with(rest), "nothing more was typed");
    let log: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT resource_id, outcome, details FROM audit_events WHERE organization_id = $1 \
         AND action = 'terminal:write' ORDER BY seq",
    )
    .bind(organization)
    .fetch_all(&state.db)
    .await
    .expect("log");
    let said = log.iter().map(|(id, how, _)| (id.as_str(), how.as_str()));
    let said: Vec<_> = said.collect();
    assert_eq!(
        said,
        [
            ("asks", "denied"),
            ("odd", "denied"),
            ("t1", "success"),
            ("rest", "success"),
            ("no", "success"),
            ("no", "error"),
            ("slow", "success"),
            ("slow", "error")
        ]
    );
    // A question is answered with a line of it, by the owner from the page, and only while it is the one they read.
    let asked = program.with_extension("asked");
    let ask = |what: &str| {
        std::fs::write(&asked, format!(" Run {what}?\n\n ❯ 1. Yes\n   2. No\n")).expect("screen")
    };
    ask("oven");
    let read = server.question(&owner).await;
    assert_eq!(read["options"], json!(["1. Yes", "2. No"]));
    let mark = &read["mark"];
    let before = written();
    for (token, page) in [(&owner, false), (&agent, true), (&other, true)] {
        assert_eq!(server.answers(token, page, "asks", mark, 1).await, 404);
    }
    assert_eq!(server.answers(&owner, true, "t1", mark, 1).await, 409);
    assert_eq!(server.answers(&owner, true, "asks", mark, 2).await, 422);
    ask("bakery");
    assert_eq!(server.answers(&owner, true, "asks", mark, 0).await, 409);
    assert_eq!(written(), before, "nothing was chosen");
    ask("oven");
    assert_eq!(server.answers(&owner, true, "asks", mark, 1).await, 204);
    assert_eq!(written()[before.len()..], *"keys|--|asks|down|enter|");
    std::fs::remove_file(&asked).expect("clean");
    // A project lives in one folder of one machine, and an agent starts there.
    let call = server.http.post(format!("{}/api/v1/projects", server.url));
    let call = call
        .bearer_auth(&owner)
        .json(&json!({ "name": "The Shop!" }));
    let made: Value = call
        .send()
        .await
        .expect("project")
        .json()
        .await
        .expect("project");
    let shop = made["project"]["id"].as_str().expect("id").to_string();
    let far = json!({ "machine": "far", "folder": "/work/shop" });
    let nowhere = json!({ "machine": "", "folder": "" });
    let before = written();
    assert_eq!(
        server.starts(&owner, true, &shop, nowhere).await,
        (200, 409)
    );
    for odd in [
        json!({ "machine": "--rm", "folder": "/work" }),
        json!({ "machine": "far", "folder": "" }),
        json!({ "machine": "far", "folder": "work" }),
        json!({ "machine": "far", "folder": "/work/../etc" }),
    ] {
        assert_eq!(server.starts(&owner, true, &shop, odd).await, (422, 409));
    }
    assert_eq!(
        server.starts(&agent, true, &shop, far.clone()).await,
        (403, 404)
    );
    assert_eq!(server.starts(&other, true, &shop, far.clone()).await.1, 404);
    assert_eq!(
        server.starts(&owner, false, &shop, far.clone()).await.1,
        404
    );
    assert_eq!(written(), before, "nobody else started anything");
    assert_eq!(server.starts(&owner, true, &shop, far).await, (200, 201));
    let ran = written()[before.len()..].to_string();
    assert!(
        ran.starts_with("run|--json|--bg|--keep|--no-parent|--name|the-shop-"),
        "{ran}"
    );
    let end = "|--cwd|/work/shop|--on|far|--|claude|--|--bake aubergine|";
    assert!(ran.ends_with(end), "{ran}");
    for (token, count) in [(&owner, 1), (&other, 0)] {
        let call = server
            .http
            .get(format!("{}/api/v1/terminals/machines", server.url));
        let call = call.bearer_auth(token).header("x-kepler-client", "1");
        let told: Value = call
            .send()
            .await
            .expect("call")
            .json()
            .await
            .expect("machines");
        assert_eq!(told["machines"].as_array().expect("machines").len(), count);
        assert!(
            told.to_string().find("host").is_none(),
            "only what the page needs"
        );
    }

    let digest = format!("{:x}", Sha256::digest(b"aubergine"));
    assert_eq!(log[3].2, format!("asked: 9 letters, sha256 {digest}"));
    assert_eq!(log[5].2, format!("refused: 9 letters, sha256 {digest}"));
    assert_eq!(
        log[7].2,
        format!("no answer in time: 9 letters, sha256 {digest}")
    );
    // The words themselves are in no column: more people read the log than the screen.
    let told: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM audit_events a WHERE to_jsonb(a)::text LIKE '%aubergine%'",
    )
    .fetch_one(&state.db)
    .await
    .expect("words");
    assert_eq!(told, 0, "the words are in the log");
    std::fs::remove_file(&typed).expect("clean");
    std::fs::remove_file(&program).expect("clean");
    std::fs::remove_file(&beside).expect("clean");
}
