//! The tool list against the contract, the URL and path guards, and calls against a local fake API
//! that records what it received.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use kepler_mcp::catalog::{self, Action, EXCLUDED};
use kepler_mcp::client::check_base_url;
use kepler_mcp::server::{redact, request_segments};
use kepler_mcp::{AuthSource, Client, Config, Server};
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

fn contract_operations() -> Vec<String> {
    let doc: Value = serde_json::from_str(catalog::CONTRACT).unwrap();
    let mut ids = Vec::new();
    for (_, item) in doc["paths"].as_object().unwrap() {
        for method in ["get", "post", "put", "patch", "delete"] {
            if let Some(id) = item.get(method).and_then(|o| o["operationId"].as_str()) {
                ids.push(format!("{method} {id}"));
            }
        }
    }
    ids
}

#[test]
fn every_contract_operation_is_a_tool_except_the_credential_exchanges() {
    let tools = catalog::build(catalog::CONTRACT).unwrap();
    let ops: Vec<_> = tools
        .iter()
        .filter_map(|t| match &t.action {
            Action::Operation(op) => Some(format!(
                "{} {}",
                op.method.to_ascii_lowercase(),
                op.operation_id
            )),
            _ => None,
        })
        .collect();
    let excluded: BTreeSet<&str> = EXCLUDED.iter().map(|(id, _)| *id).collect();
    for op in contract_operations() {
        let id = op.split(' ').nth(1).unwrap();
        if excluded.contains(id) {
            assert!(!ops.contains(&op), "{op} is excluded but exposed");
        } else {
            assert!(ops.contains(&op), "{op} has no tool");
        }
    }
    assert!(tools.len() > 300, "only {} tools", tools.len());
}

#[test]
fn tool_names_are_unique_and_valid_and_schemas_resolve() {
    let tools = catalog::build(catalog::CONTRACT).unwrap();
    let mut seen = BTreeSet::new();
    for tool in &tools {
        assert!(seen.insert(tool.name.clone()), "duplicate {}", tool.name);
        assert!(tool.name.len() <= 64);
        assert!(tool
            .name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-'));
        let text = tool.input_schema.to_string();
        assert!(
            !text.contains("#/components/"),
            "{} keeps a component ref",
            tool.name
        );
        let defs = tool.input_schema.get("$defs").cloned().unwrap_or(json!({}));
        for reference in text.split("\"#/$defs/").skip(1) {
            let name = reference.split('"').next().unwrap();
            assert!(
                defs.get(name).is_some(),
                "{} misses $defs/{name}",
                tool.name
            );
        }
    }
}

#[test]
fn a_body_without_a_schema_says_which_fields_it_takes() {
    let tools = catalog::build(catalog::CONTRACT).unwrap();
    let silent: Vec<_> = tools
        .iter()
        .filter(|tool| matches!(tool.action, Action::Operation(_)))
        .filter(|tool| {
            tool.input_schema["properties"]["body"]["description"] == "JSON request body"
        })
        .filter(|tool| {
            let body = tool.input_schema["properties"]["body"].as_object();
            body.is_some_and(|body| body.len() == 1)
        })
        .map(|tool| &tool.name)
        .collect();
    assert!(silent.is_empty(), "an agent can only guess: {silent:?}");
}

#[test]
fn the_families_the_order_names_are_present() {
    let names: BTreeSet<String> = catalog::build(catalog::CONTRACT)
        .unwrap()
        .into_iter()
        .map(|t| t.name)
        .collect();
    for wanted in [
        // projects
        "kepler_list_projects",
        "kepler_create_project",
        "kepler_update_project",
        "kepler_project_get",
        "kepler_project_archive",
        // team and agents
        "kepler_get_team",
        "kepler_update_team",
        "kepler_list_members",
        // runs, tasks and swarm
        "kepler_create_run",
        "kepler_orchestrate",
        "kepler_dispatch_run",
        "kepler_stop_run",
        "kepler_list_cards",
        "kepler_retry_task",
        "kepler_list_boards_handler",
        // sessions
        "kepler_spawn_agent_session",
        "kepler_get_agent_session",
        "kepler_send_session_input",
        "kepler_interrupt_session",
        "kepler_terminate_session",
        "kepler_stream_session_output",
        "kepler_resume_plan",
        // brain
        "kepler_list_notes",
        "kepler_search_brain",
        // browser, decision 0011: inspection only
        "kepler_inspect_browser",
        "kepler_chrome_mcp_status",
        // settings
        "kepler_list_policies",
        "kepler_list_model_routes",
        "kepler_request",
    ] {
        assert!(names.contains(wanted), "missing {wanted}");
    }
    for refused in [
        "kepler_login",
        "kepler_register",
        "kepler_logout",
        "kepler_desktop_session",
        "kepler_create_service_token",
    ] {
        assert!(!names.contains(refused), "{refused} must not be a tool");
    }
}

#[test]
fn a_tag_filter_leaves_no_way_around_it() {
    let config = Config {
        base_url: check_base_url("http://127.0.0.1:1").unwrap(),
        timeout: Duration::from_secs(1),
        auth: AuthSource::Token("t".into()),
        tags: Some(vec!["doctrine".into()]),
        agent: None,
    };
    let server = Server::new(Client::new(config).unwrap()).unwrap();
    let names: Vec<_> = server.tools().iter().map(|t| t.name.as_str()).collect();
    assert_eq!(names, ["kepler_read_doctrine"]);
}

#[test]
fn plain_http_is_refused_for_a_remote_host() {
    assert!(check_base_url("http://127.0.0.1:3000").is_ok());
    assert!(check_base_url("http://localhost:8080").is_ok());
    assert!(check_base_url("http://[::1]:8080").is_ok());
    assert!(check_base_url("https://kepler.example.com").is_ok());
    assert!(check_base_url("http://kepler.example.com").is_err());
    assert!(check_base_url("http://10.0.0.5:8080").is_err());
    assert!(check_base_url("https://user:pw@kepler.example.com").is_err());
    assert!(check_base_url("file:///etc/passwd").is_err());
}

#[test]
fn free_requests_stay_inside_the_api() {
    assert!(request_segments("GET", "/api/v1/tool-outputs/search").is_ok());
    assert!(request_segments("GET", "/api/v1/auth/status").is_ok());
    assert!(request_segments("POST", "/api/v1/auth/login").is_err());
    assert!(request_segments("POST", "/api/v1/desktop/session").is_err());
    assert!(request_segments("POST", "/api/v1/cloud/gcp/machines").is_err());
    assert!(request_segments("POST", "/api/v1/cloud/servers/app-1/restart").is_err());
    assert!(request_segments("POST", "/api/v1/cloud/servers/app-1/backup").is_err());
    assert!(request_segments("DELETE", "/api/v1/cloud/gcp/machines/one").is_err());
    assert!(request_segments("POST", "/api/v1/cloud/gcp/price").is_ok());
    assert!(request_segments("POST", "/api/v1/approvals/one/decide").is_err());
    assert!(request_segments("DELETE", "/api/v1/account").is_err());
    assert!(request_segments("GET", "/api/v1/account/export").is_ok());
    assert!(request_segments("POST", "/api/v1/approvals").is_ok());
    assert!(request_segments("PUT", "/api/v1/plugins/browser").is_err());
    assert!(request_segments("PUT", "/api/v1/plugins/browser/cookies").is_err());
    assert!(request_segments("DELETE", "/api/v1/plugins/browser/cookies/a.test").is_err());
    assert!(request_segments("POST", "/api/v1/plugins/browser/step").is_ok());
    assert!(request_segments("GET", "/api/v1/../../etc").is_err());
    assert!(request_segments("GET", "/api/v1/projects?x=1").is_err());
    assert!(request_segments("GET", "/api/v1/a%2F..").is_err());
    assert!(request_segments("GET", "/health").is_err());
    assert!(request_segments("GET", "http://evil/api/v1/x").is_err());
}

#[test]
fn credentials_never_reach_the_transcript_or_debug_output() {
    let mut value = json!({"token": "abc", "user": {"password": "p", "tokens": 12}, "items": [{"apiKey": "k"}]});
    redact(&mut value);
    let text = value.to_string();
    assert!(!text.contains("abc") && !text.contains("\"p\"") && !text.contains("\"k\""));
    assert!(text.contains("12"));
    let debug = format!(
        "{:?}",
        AuthSource::Login {
            email: "a@b.c".into(),
            password: "hunter2".into()
        }
    );
    assert!(!debug.contains("hunter2") && !debug.contains("a@b.c"));
    let debug = format!("{:?}", AuthSource::Token("s3cr3t".into()));
    assert!(!debug.contains("s3cr3t"));
}

// ---------------------------------------------------------------------------------------------
// Fake API

#[derive(Clone, Debug)]
struct Seen {
    request_line: String,
    headers: String,
    body: String,
}

#[derive(Clone)]
enum Reply {
    Json(u16, Value),
    /// Accepts the connection and never answers.
    Silent,
    /// SSE that sends one event, then stays open.
    Stream,
}

type Router = Arc<dyn Fn(&Seen) -> Reply + Send + Sync>;

async fn fake_api(router: Router) -> (String, Arc<Mutex<Vec<Seen>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&seen);
    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                return;
            };
            let router = Arc::clone(&router);
            let log = Arc::clone(&log);
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut chunk = [0u8; 4096];
                let head_end = loop {
                    let n = socket.read(&mut chunk).await.unwrap_or(0);
                    if n == 0 {
                        return;
                    }
                    buf.extend_from_slice(&chunk[..n]);
                    if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                        break i + 4;
                    }
                };
                let head = String::from_utf8_lossy(&buf[..head_end]).to_string();
                let length = head
                    .lines()
                    .find_map(|l| {
                        l.to_ascii_lowercase()
                            .strip_prefix("content-length:")
                            .map(|v| v.trim().parse::<usize>().unwrap())
                    })
                    .unwrap_or(0);
                while buf.len() < head_end + length {
                    let n = socket.read(&mut chunk).await.unwrap_or(0);
                    if n == 0 {
                        break;
                    }
                    buf.extend_from_slice(&chunk[..n]);
                }
                let seen = Seen {
                    request_line: head.lines().next().unwrap_or("").to_string(),
                    headers: head.to_ascii_lowercase(),
                    body: String::from_utf8_lossy(&buf[head_end..]).to_string(),
                };
                log.lock().unwrap().push(seen.clone());
                match router(&seen) {
                    Reply::Json(status, value) => {
                        let body = value.to_string();
                        let response = format!(
                            "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                            body.len()
                        );
                        let _ = socket.write_all(response.as_bytes()).await;
                    }
                    Reply::Silent => tokio::time::sleep(Duration::from_secs(30)).await,
                    Reply::Stream => {
                        let _ = socket
                            .write_all(b"HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ntransfer-encoding: chunked\r\n\r\n")
                            .await;
                        let event = "id: 7\ndata: {\"line\":\"hello from worker\"}\n\n";
                        let _ = socket
                            .write_all(format!("{:x}\r\n{event}\r\n", event.len()).as_bytes())
                            .await;
                        tokio::time::sleep(Duration::from_secs(30)).await;
                    }
                }
            });
        }
    });
    (format!("http://{addr}"), seen)
}

fn server(url: &str, auth: AuthSource, timeout: Duration) -> Server {
    let config = Config {
        base_url: check_base_url(url).unwrap(),
        timeout,
        auth,
        tags: None,
        agent: None,
    };
    Server::new(Client::new(config).unwrap()).unwrap()
}

async fn call(server: &Server, name: &str, args: Value) -> Value {
    let answer = server
        .handle(json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": {"name": name, "arguments": args}}))
        .await
        .unwrap();
    answer["result"].clone()
}

fn text(result: &Value) -> String {
    result["content"][0]["text"].as_str().unwrap().to_string()
}

#[tokio::test]
async fn initialize_and_list_speak_mcp() {
    let s = server(
        "http://127.0.0.1:9",
        AuthSource::Token("t".into()),
        Duration::from_secs(1),
    );
    let init = s
        .handle(json!({"jsonrpc": "2.0", "id": 0, "method": "initialize",
            "params": {"protocolVersion": "2025-03-26", "capabilities": {}, "clientInfo": {"name": "t", "version": "0"}}}))
        .await
        .unwrap();
    assert_eq!(init["result"]["protocolVersion"], "2025-03-26");
    assert!(init["result"]["capabilities"]["tools"].is_object());
    assert!(s
        .handle(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}))
        .await
        .is_none());
    let list = s
        .handle(json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}))
        .await
        .unwrap();
    assert!(list["result"]["tools"].as_array().unwrap().len() > 300);
    let unknown = s
        .handle(
            json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "nope"}}),
        )
        .await
        .unwrap();
    assert_eq!(unknown["error"]["code"], -32602);
}

#[tokio::test]
async fn a_call_carries_the_bearer_and_encodes_path_parameters() {
    let (url, seen) = fake_api(Arc::new(|_| {
        Reply::Json(200, json!({"id": "p1", "token": "leaked-if-shown"}))
    }))
    .await;
    let s = server(
        &url,
        AuthSource::Token("session-123".into()),
        Duration::from_secs(5),
    );
    let result = call(
        &s,
        "kepler_update_project",
        json!({"project_id": "a/../b", "body": {"name": "renamed"}}),
    )
    .await;
    assert_eq!(result["isError"], false);
    assert!(!text(&result).contains("leaked-if-shown"));
    let seen = seen.lock().unwrap();
    assert_eq!(
        seen[0].request_line,
        "PATCH /api/v1/projects/a%2F..%2Fb HTTP/1.1"
    );
    assert!(seen[0]
        .headers
        .contains("authorization: bearer session-123"));
    assert_eq!(
        serde_json::from_str::<Value>(&seen[0].body).unwrap(),
        json!({"name": "renamed"})
    );
}

#[tokio::test]
async fn archive_patches_the_status() {
    let (url, seen) = fake_api(Arc::new(|_| {
        Reply::Json(200, json!({"id": "p1", "status": "archived"}))
    }))
    .await;
    let s = server(&url, AuthSource::Token("t".into()), Duration::from_secs(5));
    let result = call(&s, "kepler_project_archive", json!({"project_id": "p1"})).await;
    assert_eq!(result["isError"], false);
    let seen = seen.lock().unwrap();
    assert_eq!(seen[0].request_line, "PATCH /api/v1/projects/p1 HTTP/1.1");
    assert_eq!(
        serde_json::from_str::<Value>(&seen[0].body).unwrap(),
        json!({"status": "archived"})
    );
}

#[tokio::test]
async fn an_http_error_is_a_tool_error_with_the_api_message() {
    let (url, _) = fake_api(Arc::new(|_| {
        Reply::Json(
            403,
            json!({"code": "forbidden", "message": "Viewer sessions are read-only"}),
        )
    }))
    .await;
    let s = server(&url, AuthSource::Token("t".into()), Duration::from_secs(5));
    let result = call(&s, "kepler_create_project", json!({"body": {"name": "x"}})).await;
    assert_eq!(result["isError"], true);
    assert!(text(&result).starts_with("HTTP 403"));
    assert!(text(&result).contains("read-only"));
}

#[tokio::test]
async fn login_happens_once_and_again_after_a_401() {
    let calls = Arc::new(Mutex::new(0u32));
    let counter = Arc::clone(&calls);
    let (url, seen) = fake_api(Arc::new(move |req| {
        if req.request_line.starts_with("POST /api/v1/auth/login") {
            let mut n = counter.lock().unwrap();
            *n += 1;
            return Reply::Json(200, json!({"token": format!("tok-{n}")}));
        }
        if req.headers.contains("bearer tok-1") && req.request_line.contains("/runs") {
            return Reply::Json(401, json!({"code": "unauthorized", "message": "expired"}));
        }
        Reply::Json(200, json!([]))
    }))
    .await;
    let s = server(
        &url,
        AuthSource::Login {
            email: "me@example.com".into(),
            password: "pw".into(),
        },
        Duration::from_secs(5),
    );
    assert_eq!(
        call(&s, "kepler_list_projects", json!({})).await["isError"],
        false
    );
    assert_eq!(
        call(&s, "kepler_list_projects", json!({})).await["isError"],
        false
    );
    assert_eq!(*calls.lock().unwrap(), 1, "the session is reused");
    assert_eq!(
        call(&s, "kepler_list_runs", json!({})).await["isError"],
        false
    );
    assert_eq!(*calls.lock().unwrap(), 2, "a 401 signs in again");
    let seen = seen.lock().unwrap();
    assert!(seen.last().unwrap().headers.contains("bearer tok-2"));
}

#[tokio::test]
async fn a_silent_api_times_out() {
    let (url, _) = fake_api(Arc::new(|_| Reply::Silent)).await;
    let s = server(&url, AuthSource::Token("t".into()), Duration::from_secs(1));
    let started = Instant::now();
    let result = call(&s, "kepler_list_projects", json!({})).await;
    assert!(started.elapsed() < Duration::from_secs(5));
    assert_eq!(result["isError"], true);
    assert!(text(&result).contains("timed out"), "{}", text(&result));
}

#[tokio::test]
async fn a_stream_returns_what_arrived_within_the_window() {
    let (url, seen) = fake_api(Arc::new(|_| Reply::Stream)).await;
    let s = server(&url, AuthSource::Token("t".into()), Duration::from_secs(1));
    let started = Instant::now();
    let result = call(
        &s,
        "kepler_stream_session_output",
        json!({"session_id": "s1", "max_seconds": 1, "last_event_id": "6"}),
    )
    .await;
    assert!(started.elapsed() < Duration::from_secs(4));
    assert_eq!(result["isError"], false, "{}", text(&result));
    assert!(text(&result).contains("hello from worker"));
    assert!(seen.lock().unwrap()[0].headers.contains("last-event-id: 6"));
}

/// Serves the doctrine-only server on a free port and returns its address.
async fn over_http(token: &str) -> String {
    let config = Config {
        base_url: check_base_url("http://127.0.0.1:1").unwrap(),
        timeout: Duration::from_secs(1),
        auth: AuthSource::Token("t".into()),
        tags: Some(vec!["doctrine".into()]),
        agent: None,
    };
    let server = Server::new(Client::new(config).unwrap()).unwrap();
    let router = kepler_mcp::http::router(server, token.into()).unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/mcp", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    url
}

#[tokio::test]
async fn one_process_answers_over_http_only_to_who_has_the_token() {
    let token = "a".repeat(32);
    let url = over_http(&token).await;
    let http = reqwest::Client::new();
    let list = json!({"jsonrpc": "2.0", "id": 7, "method": "tools/list"});

    let answer = http.post(&url).bearer_auth(&token).json(&list).send().await;
    let answer: Value = answer.unwrap().json().await.unwrap();
    assert_eq!(answer["id"], 7);
    assert_eq!(answer["result"]["tools"].as_array().unwrap().len(), 1);

    let refused = http.post(&url).json(&list).send().await.unwrap();
    assert_eq!(refused.status(), 401);
    let wrong = "b".repeat(32);
    let refused = http.post(&url).bearer_auth(&wrong).json(&list).send().await;
    assert_eq!(refused.unwrap().status(), 401);

    let page = http
        .post(&url)
        .bearer_auth(&token)
        .header("Origin", "http://127.0.0.1:3000");
    assert_eq!(page.json(&list).send().await.unwrap().status(), 403);

    let note = json!({"jsonrpc": "2.0", "method": "notifications/initialized"});
    let taken = http.post(&url).bearer_auth(&token).json(&note).send().await;
    assert_eq!(taken.unwrap().status(), 202);
    let broken = http.post(&url).bearer_auth(&token).body("{").send().await;
    assert_eq!(broken.unwrap().status(), 400);
    let stream = http.get(&url).bearer_auth(&token).send().await.unwrap();
    assert_eq!(stream.status(), 405);
}

#[test]
fn http_stays_on_this_machine_and_wants_a_real_token() {
    use kepler_mcp::http::{check_address, router};
    assert!(check_address("127.0.0.1:18081").is_ok());
    assert!(check_address("[::1]:18081").is_ok());
    assert!(check_address("0.0.0.0:18081").is_err());
    assert!(check_address("192.0.2.1:18081").is_err());
    assert!(check_address("18081").is_err());
    let config = Config {
        base_url: check_base_url("http://127.0.0.1:1").unwrap(),
        timeout: Duration::from_secs(1),
        auth: AuthSource::Token("t".into()),
        tags: None,
        agent: None,
    };
    let server = Server::new(Client::new(config).unwrap()).unwrap();
    assert!(router(server, "short".into()).is_err());
}
