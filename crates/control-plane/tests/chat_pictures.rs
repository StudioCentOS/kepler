//! A picture attached to a chat message is still there after the thread is reloaded.
//!
//! Runs only with `KEPLER_TEST_DATABASE_URL`, like the other PostgreSQL tests. It is its own test
//! binary because it points the process at a model stub through environment variables.

use kepler_control_plane::{api, state::AppState};
use reqwest::StatusCode;
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use uuid::Uuid;

/// A 1x1 PNG.
const PNG: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4,
    0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0xf8, 0xff, 0xff, 0x3f,
    0x00, 0x05, 0xfe, 0x02, 0xfe, 0xa7, 0x35, 0x81, 0x84, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e,
    0x44, 0xae, 0x42, 0x60, 0x82,
];

async fn model_stub() -> u16 {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("model stub bind");
    let port = listener.local_addr().expect("address").port();
    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                break;
            };
            tokio::spawn(async move {
                let mut buffer = [0u8; 8192];
                let _ = socket.read(&mut buffer).await;
                let body =
                    "data: {\"choices\":[{\"delta\":{\"content\":\"Seen\"}}]}\n\ndata: [DONE]\n\n";
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = socket.write_all(response.as_bytes()).await;
            });
        }
    });
    port
}

async fn register(http: &reqwest::Client, url: &str) -> String {
    let response = http
        .post(format!("{url}/api/v1/auth/register"))
        .json(&json!({
            "email": format!("pictures-{}@example.invalid", Uuid::new_v4()),
            "password": "kepler-test-pass"
        }))
        .send()
        .await
        .expect("register");
    assert_eq!(response.status(), StatusCode::CREATED);
    let body: Value = response.json().await.expect("json");
    body["token"].as_str().expect("token").to_string()
}

#[tokio::test]
async fn a_picture_attached_to_a_message_is_served_back_to_its_organization_only() {
    use base64::Engine;
    let Ok(database_url) = std::env::var("KEPLER_TEST_DATABASE_URL") else {
        return;
    };
    let port = model_stub().await;
    std::env::set_var("KEPLER_MODEL_BASE_URL", format!("http://127.0.0.1:{port}"));
    std::env::set_var("KEPLER_MODEL", "test-model");

    let state = AppState::new(&database_url).await.expect("database");
    let router = api::router(state.clone()).with_state(state);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let url = format!("http://{}", listener.local_addr().expect("address"));
    tokio::spawn(async move { axum::serve(listener, router).await.expect("serve") });
    let http = reqwest::Client::new();
    let owner = register(&http, &url).await;
    let outsider = register(&http, &url).await;

    let session = format!("pictures-{}", Uuid::new_v4().simple());
    let encoded = base64::engine::general_purpose::STANDARD.encode(PNG);
    let response = http
        .post(format!("{url}/api/v1/brain/stream"))
        .bearer_auth(&owner)
        .json(&json!({
            "prompt": "What is in this picture?",
            "sessionId": session,
            "attachments": [
                { "name": "shot.png", "mimeType": "image/png", "dataBase64": encoded },
                { "name": "notes.txt", "mimeType": "text/plain", "dataBase64": "aGVsbG8=" },
                { "name": "broken.png", "mimeType": "image/png", "dataBase64": "%%%not base64%%%" }
            ]
        }))
        .send()
        .await
        .expect("stream");
    assert_eq!(response.status(), StatusCode::OK);
    let streamed = response.text().await.expect("stream body");

    // A reload reads the thread again: the user's turn names its picture and where to fetch it.
    let thread: Value = http
        .get(format!(
            "{url}/api/v1/brain/stream/sessions/{session}/turns"
        ))
        .bearer_auth(&owner)
        .send()
        .await
        .expect("thread")
        .json()
        .await
        .expect("json");
    let turns = thread["turns"].as_array().expect("turns");
    let user = turns
        .iter()
        .find(|turn| turn["role"] == "user")
        .expect("the user's turn");
    let pictures = user["attachments"].as_array().expect("attachments");
    assert_eq!(pictures.len(), 1, "one picture is kept: {user}");
    assert_eq!(pictures[0]["name"], "shot.png");
    assert_eq!(pictures[0]["mimeType"], "image/png");
    assert_eq!(pictures[0]["sizeBytes"], PNG.len());
    assert!(
        turns
            .iter()
            .filter(|turn| turn["role"] != "user")
            .all(|turn| turn.get("attachments").is_none()),
        "only the owner's turn carries pictures"
    );

    // The answer says what the model was given, live and after a reload, without its text.
    let answer = turns
        .iter()
        .find(|turn| turn["role"] == "assistant")
        .expect("the answer");
    let parts = answer["context"]["parts"].as_array().expect("parts");
    assert!(
        parts
            .iter()
            .any(|part| part["name"] == "Agent instructions" && part["chars"].as_u64() > Some(0)),
        "{answer}"
    );
    assert_eq!(answer["context"]["historyTurns"], 0, "{answer}");
    assert!(streamed.contains(r#""context":{"#), "{streamed}");
    assert!(user.get("context").is_none(), "{user}");

    let address = format!("{url}{}", pictures[0]["url"].as_str().expect("url"));
    let served = http
        .get(&address)
        .bearer_auth(&owner)
        .send()
        .await
        .expect("picture");
    assert_eq!(served.status(), StatusCode::OK);
    let headers = served.headers().clone();
    assert_eq!(headers["content-type"], "image/png");
    assert_eq!(headers["x-content-type-options"], "nosniff");
    assert!(headers["content-security-policy"]
        .to_str()
        .expect("text")
        .contains("sandbox"));
    assert_eq!(served.bytes().await.expect("bytes").as_ref(), PNG);

    // Another organization and a stranger get nothing.
    let other = http
        .get(&address)
        .bearer_auth(&outsider)
        .send()
        .await
        .expect("outsider");
    assert_eq!(other.status(), StatusCode::NOT_FOUND);
    let anonymous = http.get(&address).send().await.expect("anonymous");
    assert_eq!(anonymous.status(), StatusCode::UNAUTHORIZED);

    std::env::remove_var("KEPLER_MODEL_BASE_URL");
    std::env::remove_var("KEPLER_MODEL");
}
