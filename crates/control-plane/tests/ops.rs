//! What an operator relies on: readiness that tells the truth about the database, and the headers every
//! response carries. Runs only with KEPLER_TEST_DATABASE_URL.

use kepler_control_plane::{api, state::AppState};
use reqwest::StatusCode;

async fn start(database_url: &str) -> String {
    let state = AppState::new(database_url).await.expect("database");
    let router = api::router(state.clone()).with_state(state);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let url = format!("http://{}", listener.local_addr().expect("address"));
    tokio::spawn(async move { axum::serve(listener, router).await.expect("serve") });
    url
}

#[tokio::test]
async fn ready_checks_the_database_and_every_response_carries_the_headers() {
    let Ok(database_url) = std::env::var("KEPLER_TEST_DATABASE_URL") else {
        eprintln!("skipping: KEPLER_TEST_DATABASE_URL is not set");
        return;
    };
    let url = start(&database_url).await;
    let http = reqwest::Client::new();

    for path in ["/ready", "/api/v1/ready"] {
        let response = http.get(format!("{url}{path}")).send().await.unwrap();
        assert_eq!(response.status(), StatusCode::OK, "{path}");
        let body: serde_json::Value = response.json().await.unwrap();
        assert_eq!(body["status"], "ready");
    }

    // The headers ride on routes of every kind: a health check, a 401 and a 404.
    for path in ["/health", "/api/v1/projects", "/api/v1/no-such-route"] {
        let response = http.get(format!("{url}{path}")).send().await.unwrap();
        let headers = response.headers();
        assert_eq!(headers["x-content-type-options"], "nosniff", "{path}");
        assert_eq!(headers["referrer-policy"], "no-referrer", "{path}");
        assert_eq!(headers["cache-control"], "no-store", "{path}");
        assert_eq!(
            headers["cross-origin-opener-policy"], "same-origin",
            "{path}"
        );
        assert!(
            !headers.contains_key("strict-transport-security"),
            "plain HTTP must not claim HSTS: {path}"
        );
    }

    // Behind the TLS proxy the request says it was HTTPS, and then HSTS is sent.
    let secure = http
        .get(format!("{url}/health"))
        .header("x-forwarded-proto", "https")
        .send()
        .await
        .unwrap();
    assert_eq!(
        secure.headers()["strict-transport-security"],
        "max-age=31536000"
    );
}
