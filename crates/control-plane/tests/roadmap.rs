//! The Roadmap over HTTP against PostgreSQL: an agent closes a row only with a proof, a row has one follower and an
//! agent three rows, a personal row is only a number for others, and a register comes in once.
//! Every request here is invented. Runs only with KEPLER_TEST_DATABASE_URL.

use kepler_control_plane::{api, state::AppState};
use reqwest::{Method, StatusCode};
use serde_json::{json, Value};
use uuid::Uuid;

struct Desk {
    url: String,
    http: reqwest::Client,
    state: AppState,
    organization: Uuid,
    owner: String,
    project: String,
}

/// An agent: the token of its machine and its name.
#[derive(Clone)]
struct Agent(String, &'static str);

impl Desk {
    async fn open() -> Option<Desk> {
        let database = std::env::var("KEPLER_TEST_DATABASE_URL").ok()?;
        let state = AppState::new(&database).await.expect("database");
        let router = api::router(state.clone()).with_state(state.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let url = format!("http://{}", listener.local_addr().expect("address"));
        tokio::spawn(async move { axum::serve(listener, router).await.expect("serve") });
        let mut desk = Desk {
            url,
            http: reqwest::Client::new(),
            state,
            organization: Uuid::nil(),
            owner: String::new(),
            project: String::new(),
        };
        let (_, made) = desk.sign("register", &login()).await;
        desk.organization = made["organization"]["id"]
            .as_str()
            .and_then(|id| id.parse().ok())
            .expect("organization");
        desk.owner = text(&made["token"]);
        let (status, project) = desk
            .own(Method::POST, "/projects", json!({ "name": "Bakery" }))
            .await;
        assert_eq!(status, StatusCode::CREATED, "{project}");
        desk.project = text(&project["project"]["id"]);
        Some(desk)
    }

    async fn sign(&self, path: &str, login: &Value) -> (StatusCode, Value) {
        self.call(
            "",
            None,
            Method::POST,
            &format!("/auth/{path}"),
            login.clone(),
        )
        .await
    }

    /// Another person of the same organization.
    async fn colleague(&self, role: &str) -> String {
        let login = login();
        let (_, made) = self.sign("register", &login).await;
        sqlx::query(
            "UPDATE memberships SET organization_id = $1, role = $2 WHERE user_id = $3::uuid",
        )
        .bind(self.organization)
        .bind(role)
        .bind(text(&made["user"]["id"]))
        .execute(&self.state.db)
        .await
        .expect("same organization");
        text(&self.sign("login", &login).await.1["token"])
    }

    async fn call(
        &self,
        token: &str,
        agent: Option<&str>,
        method: Method,
        path: &str,
        body: Value,
    ) -> (StatusCode, Value) {
        let mut request = self
            .http
            .request(method, format!("{}/api/v1{path}", self.url))
            .bearer_auth(token);
        if let Some(agent) = agent {
            request = request.header("x-kepler-agent", agent);
        }
        if !body.is_null() {
            request = request.json(&body);
        }
        let response = request.send().await.expect("request");
        let status = response.status();
        (status, response.json().await.unwrap_or(Value::Null))
    }

    async fn own(&self, method: Method, path: &str, body: Value) -> (StatusCode, Value) {
        self.call(&self.owner, None, method, path, body).await
    }

    async fn agent(&self, machine: &str, name: &'static str) -> Agent {
        let (status, made) = self
            .own(
                Method::POST,
                "/auth/service-tokens",
                json!({ "name": machine, "role": "agent" }),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{made}");
        Agent(text(&made["token"]), name)
    }

    async fn ask(&self, agent: &Agent, row: &str, call: &str, body: Value) -> (StatusCode, Value) {
        let path = format!("/roadmap/{row}/{call}");
        self.call(&agent.0, Some(agent.1), Method::POST, &path, body)
            .await
    }

    async fn row(&self, title: &str, personal: bool) -> String {
        let (status, made) = self
            .own(
                Method::POST,
                "/roadmap",
                json!({ "projectId": self.project, "title": title, "words": format!("please: {title}"),
                    "theme": "Oven", "personal": personal }),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{made}");
        text(&made["id"])
    }

    async fn roadmap(&self, token: &str) -> Value {
        let (status, map) = self
            .call(token, None, Method::GET, "/roadmap", Value::Null)
            .await;
        assert_eq!(status, StatusCode::OK, "{map}");
        map
    }

    async fn silence(&self, agent: &str) {
        sqlx::query(
            "UPDATE roadmap_agents SET seen_at = now() - interval '10 minutes' \
             WHERE organization_id = $1 AND name = $2",
        )
        .bind(self.organization)
        .bind(agent)
        .execute(&self.state.db)
        .await
        .expect("silence");
        sqlx::query(
            "UPDATE card_requests SET followed_at = now() - interval '10 minutes' \
             WHERE organization_id = $1 AND follower = $2",
        )
        .bind(self.organization)
        .bind(agent)
        .execute(&self.state.db)
        .await
        .expect("silence");
    }
}

fn login() -> Value {
    json!({ "email": format!("roadmap-{}@example.com", Uuid::new_v4()), "password": "kepler-test-pass" })
}

fn text(value: &Value) -> String {
    value.as_str().expect("text").to_string()
}

fn seen() -> Value {
    json!({ "proof": { "saw": "Opened the page, added a loaf and saw it in the list",
        "where": "the bread page", "machine": "desk" } })
}

#[tokio::test]
async fn an_agent_closes_only_with_a_proof_and_the_server_says_so() {
    let Some(desk) = Desk::open().await else {
        return;
    };
    let agent = desk.agent("desk", "baker").await;
    let row = desk.row("Show the bread", false).await;
    assert_eq!(
        desk.ask(&agent, &row, "take", json!({})).await.0,
        StatusCode::OK
    );
    for poor in [
        json!({}),
        json!({ "proof": { "saw": "Opened the page and saw the bread" } }),
        json!({ "proof": { "saw": "All tests passed, merged", "where": "the pull request", "machine": "desk" } }),
    ] {
        let (status, why) = desk.ask(&agent, &row, "close", poor).await;
        assert_eq!(status, StatusCode::CONFLICT, "{why}");
        assert!(why.to_string().contains("proof"), "{why}");
    }
    // The board is the same data: it is not a way around, and neither is the tick nor the owner's word.
    let card = format!("/tasks/{row}");
    let kcli = kepler_control_plane::auth_delegated::mint(
        sqlx::query_scalar("SELECT owner_id FROM card_requests WHERE card_id = $1::uuid")
            .bind(&row)
            .fetch_one(&desk.state.db)
            .await
            .expect("owner"),
        desk.organization,
        chrono::Utc::now().timestamp(),
        600,
    );
    let (status, why) = desk
        .call(
            &kcli,
            None,
            Method::PATCH,
            &card,
            json!({ "status": "done", "addEvidence": "all is well" }),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{why}");
    let (status, _) = desk
        .call(&kcli, None, Method::DELETE, &card, Value::Null)
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    let (status, _) = desk
        .ask(&agent, &row, "tick", json!({ "ticked": true }))
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = desk
        .ask(
            &agent,
            &row,
            "close",
            json!({ "dropped": "Nobody eats bread any more" }),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    // The token of a machine opens the Roadmap and nothing else.
    let (status, _) = desk
        .call(&agent.0, Some(agent.1), Method::GET, "/tasks", Value::Null)
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    let (_, step) = desk
        .ask(&agent, &row, "step", json!({ "state": "merged" }))
        .await;
    assert_eq!(
        (&step["state"], &step["closed"]),
        (&json!("merged"), &json!(false))
    );
    let (_, step) = desk
        .ask(&agent, &row, "step", json!({ "state": "online" }))
        .await;
    assert_eq!(step["state"], json!("online"));
    let (status, done) = desk.ask(&agent, &row, "close", seen()).await;
    assert_eq!(status, StatusCode::OK, "{done}");
    assert_eq!(done["state"], json!("proved"));
    assert_eq!(done["proof"], seen()["proof"]);
    assert_eq!(done["closedBy"], json!("desk/baker"));
    assert_eq!(done["ticked"], json!(false));
    let (_, on_board) = desk.own(Method::GET, &card, Value::Null).await;
    assert_eq!(on_board["status"], json!("done"));
}

#[tokio::test]
async fn a_card_another_part_of_kepler_moved_to_done_is_still_open() {
    let Some(desk) = Desk::open().await else {
        return;
    };
    let agent = desk.agent("desk", "baker").await;
    let row = desk.row("Show the bread", false).await;
    sqlx::query("UPDATE project_task_cards SET status = 'done' WHERE id = $1::uuid")
        .bind(&row)
        .execute(&desk.state.db)
        .await
        .expect("moved");
    let map = desk.roadmap(&desk.owner).await;
    assert_eq!(map["rows"][0]["closed"], json!(false), "{map}");
    let (status, told) = desk.ask(&agent, &row, "take", json!({})).await;
    assert_eq!(status, StatusCode::OK, "{told}");
    let (status, told) = desk.ask(&agent, &row, "close", seen()).await;
    assert_eq!(status, StatusCode::OK, "{told}");
    assert_eq!(told["closed"], json!(true));
}

#[tokio::test]
async fn two_agents_on_two_machines_take_the_same_row_and_one_gets_it() {
    let Some(desk) = Desk::open().await else {
        return;
    };
    let near = desk.agent("desk", "baker").await;
    let far = desk.agent("server", "baker").await;
    for round in 0..10 {
        let row = desk.row(&format!("Loaf number {round}"), false).await;
        let (one, two) = tokio::join!(
            desk.ask(&near, &row, "take", json!({})),
            desk.ask(&far, &row, "take", json!({})),
        );
        let ((won, got), (lost, told)) = if one.0 == StatusCode::OK {
            (one, two)
        } else {
            (two, one)
        };
        assert_eq!(
            (won, lost),
            (StatusCode::OK, StatusCode::CONFLICT),
            "{told}"
        );
        let follower = text(&got["follower"]);
        assert!(text(&told["message"]).contains(&follower), "{told}");
        // Each round starts with free hands.
        let winner = if follower.starts_with("desk/") {
            &near
        } else {
            &far
        };
        let (status, _) = desk.ask(winner, &row, "close", seen()).await;
        assert_eq!(status, StatusCode::OK);
    }
}

#[tokio::test]
async fn an_agent_keeps_three_rows_even_when_it_asks_for_all_at_once() {
    let Some(desk) = Desk::open().await else {
        return;
    };
    let agent = desk.agent("desk", "baker").await;
    let mut rows = Vec::new();
    for number in 0..5 {
        rows.push(desk.row(&format!("Loaf number {number}"), false).await);
    }
    let (a, b, c, d, e) = tokio::join!(
        desk.ask(&agent, &rows[0], "take", json!({})),
        desk.ask(&agent, &rows[1], "take", json!({})),
        desk.ask(&agent, &rows[2], "take", json!({})),
        desk.ask(&agent, &rows[3], "take", json!({})),
        desk.ask(&agent, &rows[4], "take", json!({})),
    );
    let all = [a, b, c, d, e];
    let taken = all
        .iter()
        .filter(|(status, _)| *status == StatusCode::OK)
        .count();
    assert_eq!(taken, 3);
    let (_, why) = all
        .iter()
        .find(|(status, _)| *status == StatusCode::CONFLICT)
        .expect("refused");
    assert!(
        text(&why["message"]).contains("3 rows are the most"),
        "{why}"
    );
    let mine = text(
        &all.iter()
            .find(|(status, _)| *status == StatusCode::OK)
            .expect("taken")
            .1["id"],
    );
    let (status, _) = desk.ask(&agent, &mine, "leave", Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    let free = &rows[all
        .iter()
        .position(|(status, _)| *status == StatusCode::CONFLICT)
        .expect("one")];
    let (status, told) = desk.ask(&agent, free, "take", json!({})).await;
    assert_eq!(status, StatusCode::OK, "{told}");
}

#[tokio::test]
async fn a_row_says_that_its_agent_stopped_and_another_goes_on() {
    let Some(desk) = Desk::open().await else {
        return;
    };
    let first = desk.agent("desk", "baker").await;
    let second = desk.agent("server", "miller").await;
    let row = desk.row("Grind the flour", false).await;
    desk.ask(&first, &row, "take", json!({})).await;
    let map = desk.roadmap(&desk.owner).await;
    assert_eq!(map["rows"][0]["followerStopped"], json!(false));
    assert_eq!(map["round"]["nobodyFollows"], json!([]));

    desk.silence("desk/baker").await;
    let map = desk.roadmap(&desk.owner).await;
    assert_eq!(map["rows"][0]["followerStopped"], json!(true), "{map}");
    assert_eq!(map["round"]["nobodyFollows"], json!([row]));
    // Its machine says that it is alive, and only for its own agents.
    let alive = json!({ "agents": ["baker"] });
    for (agent, stopped) in [(&second, true), (&first, false)] {
        let (status, _) = desk
            .call(
                &agent.0,
                None,
                Method::POST,
                "/roadmap/alive",
                alive.clone(),
            )
            .await;
        assert_eq!(status, StatusCode::OK);
        let map = desk.roadmap(&desk.owner).await;
        assert_eq!(map["rows"][0]["followerStopped"], json!(stopped));
    }
    desk.silence("desk/baker").await;
    let (status, got) = desk.ask(&second, &row, "take", json!({})).await;
    assert_eq!(status, StatusCode::OK, "{got}");
    assert_eq!(got["follower"], json!("server/miller"));
    let (status, _) = desk
        .ask(&first, &row, "step", json!({ "state": "merged" }))
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
}

#[tokio::test]
async fn a_double_is_closed_into_the_row_that_holds_the_work() {
    let Some(desk) = Desk::open().await else {
        return;
    };
    let agent = desk.agent("desk", "baker").await;
    let work = desk.row("Bake at seven", false).await;
    let same = desk.row("Bake at 7", false).await;
    let again = desk.row("Seven is when to bake", false).await;
    let into = |row: &str| json!({ "doubleOf": row });
    let (status, closed) = desk.ask(&agent, &again, "close", into(&same)).await;
    assert_eq!(status, StatusCode::OK, "{closed}");
    let (status, _) = desk.ask(&agent, &same, "close", into(&again)).await;
    assert_eq!(status, StatusCode::CONFLICT, "a double holds no work");
    let (status, closed) = desk.ask(&agent, &same, "close", into(&work)).await;
    assert_eq!(status, StatusCode::OK, "{closed}");
    let map = desk.roadmap(&desk.owner).await;
    let rows = map["rows"].as_array().expect("rows");
    assert_eq!(rows.len(), 3, "nothing is deleted");
    let key = &rows[0]["key"];
    for row in &rows[1..] {
        assert_eq!((&row["state"], &row["doubleOf"]), (&json!("double"), key));
    }
}

#[tokio::test]
async fn a_personal_row_is_only_a_number_for_everybody_else() {
    let Some(desk) = Desk::open().await else {
        return;
    };
    let agent = desk.agent("desk", "baker").await;
    let colleague = desk.colleague("owner").await;
    let row = desk.row("Buy a present", true).await;
    desk.row("Bake at seven", false).await;
    let map = desk.roadmap(&desk.owner).await;
    assert!(map.to_string().contains("please: Bake at seven"));
    assert!(map.to_string().contains("Buy a present"));
    assert_eq!(map["personal"]["total"], json!(0));

    for token in [&agent.0, &colleague] {
        let map = desk.roadmap(token).await;
        assert!(!map.to_string().contains("present"), "{map}");
        assert!(!map.to_string().contains(&row), "{map}");
        // Of a row they can read they see the title, not the words the owner typed.
        assert!(!map.to_string().contains("please:"), "{map}");
        assert_eq!(map["rows"].as_array().map(Vec::len), Some(1));
        assert_eq!(map["personal"], json!({ "total": 1, "closed": 0 }));
    }
    let card = format!("/tasks/{row}");
    let tick = format!("/roadmap/{row}/tick");
    for (method, path, body) in [
        (Method::GET, card.as_str(), Value::Null),
        (Method::PATCH, card.as_str(), json!({ "status": "done" })),
        (Method::DELETE, card.as_str(), Value::Null),
        (Method::POST, tick.as_str(), json!({ "ticked": true })),
    ] {
        let (status, told) = desk.call(&colleague, None, method, path, body).await;
        assert!(status.is_client_error(), "{path}: {status} {told}");
        assert!(!told.to_string().contains("present"), "{told}");
    }
    for call in ["take", "close"] {
        let (status, _) = desk.ask(&agent, &row, call, json!({})).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{call}");
    }
    let (_, board) = desk
        .call(&colleague, None, Method::GET, "/tasks", Value::Null)
        .await;
    assert!(!board.to_string().contains(&row), "{board}");
    // What the rest of Kepler reads has nothing of it, not even for a part that forgets the rule.
    let (status, _) = desk
        .own(Method::POST, &tick, json!({ "ticked": true }))
        .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = desk
        .own(
            Method::PATCH,
            &card,
            json!({ "title": "Buy a present now" }),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    let kept: String = sqlx::query_scalar(
        "SELECT to_jsonb(c)::text || COALESCE((SELECT string_agg(e.summary, ' ') \
             FROM project_card_events e WHERE e.card_id = c.id), '') \
         FROM project_task_cards c WHERE c.id = $1::uuid",
    )
    .bind(&row)
    .fetch_one(&desk.state.db)
    .await
    .expect("card");
    assert!(
        !kept.contains("present") && !kept.contains("Oven"),
        "{kept}"
    );
}

#[tokio::test]
async fn the_owner_ticks_a_box_and_takes_the_tick_back() {
    let Some(desk) = Desk::open().await else {
        return;
    };
    let member = desk.colleague("admin").await;
    let row = desk.row("Paint the door", false).await;
    let path = format!("/roadmap/{row}/tick");
    let (status, _) = desk
        .call(
            &member,
            None,
            Method::POST,
            &path,
            json!({ "ticked": true }),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, ticked) = desk
        .own(Method::POST, &path, json!({ "ticked": true }))
        .await;
    assert_eq!(status, StatusCode::OK, "{ticked}");
    assert_eq!(
        (&ticked["ticked"], &ticked["closed"]),
        (&json!(true), &json!(true))
    );
    assert!(ticked["closedAt"].is_string() && ticked["closedBy"].is_string());
    let map = desk.roadmap(&desk.owner).await;
    assert_eq!(map["round"]["closedToday"], json!([row]));
    let (_, back) = desk
        .own(Method::POST, &path, json!({ "ticked": false }))
        .await;
    assert_eq!(
        (&back["state"], &back["closed"]),
        (&json!("open"), &json!(false))
    );
    assert!(back["closedAt"].is_null());
    // The same tick from the board.
    let (status, _) = desk
        .own(
            Method::PATCH,
            &format!("/tasks/{row}"),
            json!({ "status": "done" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let map = desk.roadmap(&desk.owner).await;
    assert_eq!(map["rows"][0]["ticked"], json!(true), "{map}");
}

#[tokio::test]
async fn a_register_of_four_hundred_rows_comes_in_once() {
    let Some(desk) = Desk::open().await else {
        return;
    };
    let states = [
        "open",
        "in_progress",
        "stopped",
        "waiting",
        "merged",
        "online",
        "proved",
        "dropped",
    ];
    let mut rows: Vec<Value> = (0..400)
        .map(|number| {
            let state = states[number % states.len()];
            let mut row = json!({
                "reference": format!("r{number}"), "projectId": desk.project, "state": state,
                "title": format!("Loaf number {number}"), "words": format!("bake loaf {number}"),
                "theme": format!("Shelf {}", number % 12), "personal": number % 50 == 1,
                "createdAt": "2026-11-02T08:00:00Z",
            });
            if matches!(state, "proved" | "dropped") {
                row["proof"] = json!({ "saw": format!("Loaf {number} was on the shelf") });
                row["closedAt"] = json!("2026-11-03T08:00:00Z");
            }
            if state == "in_progress" {
                row["follower"] = json!("desk/baker");
            }
            row
        })
        .collect();
    rows[8]["state"] = json!("double");
    rows[8]["doubleOf"] = json!("r399");
    rows[6]["proof"] = Value::Null;
    let send = |rows: &[Value], dry: bool| json!({ "rows": rows, "dryRun": dry });

    let agent = desk.agent("desk", "baker").await;
    let (status, _) = desk
        .call(
            &agent.0,
            Some("baker"),
            Method::POST,
            "/roadmap/import",
            send(&rows, false),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let mut wrong = rows.clone();
    wrong[399]["state"] = json!("finished");
    let (status, _) = desk
        .own(Method::POST, "/roadmap/import", send(&wrong, false))
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let expected = json!({ "created": 400, "unchanged": 0, "openForLackOfProof": ["r6"] });
    let (_, dry) = desk
        .own(Method::POST, "/roadmap/import", send(&rows, true))
        .await;
    assert_eq!(dry, expected);
    let empty = desk.roadmap(&desk.owner).await;
    assert_eq!(empty["rows"], json!([]), "nothing was written until now");

    // Two at once: the second finds the rows of the first.
    let (one, two) = tokio::join!(
        desk.own(Method::POST, "/roadmap/import", send(&rows, false)),
        desk.own(Method::POST, "/roadmap/import", send(&rows, false)),
    );
    let again = json!({ "created": 0, "unchanged": 400, "openForLackOfProof": [] });
    assert!(
        (one.1 == expected && two.1 == again) || (two.1 == expected && one.1 == again),
        "{} {}",
        one.1,
        two.1
    );
    let before = desk.roadmap(&desk.owner).await;
    assert_eq!(before["rows"].as_array().map(Vec::len), Some(400));
    // A row that went on in Kepler is not brought back by the file.
    let first = text(&before["rows"][0]["id"]);
    desk.own(
        Method::POST,
        &format!("/roadmap/{first}/tick"),
        json!({ "ticked": true }),
    )
    .await;
    let ahead = desk.roadmap(&desk.owner).await;
    let (_, third) = desk
        .own(Method::POST, "/roadmap/import", send(&rows, false))
        .await;
    assert_eq!(third, again);
    assert_eq!(desk.roadmap(&desk.owner).await, ahead);

    let find = |reference: &str| {
        let title = format!("Loaf number {}", &reference[1..]);
        ahead["rows"]
            .as_array()
            .expect("rows")
            .iter()
            .find(|row| row["title"] == json!(title))
            .cloned()
            .expect("row")
    };
    assert_eq!(find("r5")["state"], json!("online"));
    assert_eq!(find("r3")["waitingForOwner"], json!(true));
    assert_eq!(find("r8")["doubleOf"], find("r399")["key"]);
    assert_eq!(find("r14")["closedAt"], json!("2026-11-03T08:00:00Z"));
    let (_, goals) = desk.own(Method::GET, "/goals", Value::Null).await;
    assert_eq!(goals["goals"].as_array().map(Vec::len), Some(12));
}
