//! The HTTP side: where the API is, how the server signs in, and one bounded call per tool.

use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Context};
use reqwest::{Method, StatusCode, Url};
use serde_json::{json, Value};
use tokio::sync::Mutex;

/// Largest response body handed back to the agent.
pub const MAX_RESPONSE_BYTES: usize = 512 * 1024;
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(30);
/// A step in the browser may wait five minutes for the yes of a person, and then happens.
const FOR_A_PERSON: Duration = Duration::from_secs(360);
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
pub const DEFAULT_URL: &str = "http://127.0.0.1:8080";

/// How the server gets a session. Never printed: `Debug` is written by hand.
#[derive(Clone)]
pub enum AuthSource {
    /// A session token the person already has (`KEPLER_API_TOKEN`).
    Token(String),
    /// Email and password, exchanged with POST /api/v1/auth/login.
    Login { email: String, password: String },
    /// The local desktop credential, exchanged with POST /api/v1/desktop/session.
    Desktop(String),
}

impl std::fmt::Debug for AuthSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            AuthSource::Token(_) => "Token([redacted])",
            AuthSource::Login { .. } => "Login([redacted])",
            AuthSource::Desktop(_) => "Desktop([redacted])",
        })
    }
}

#[derive(Debug, Clone)]
pub struct Config {
    pub base_url: Url,
    pub timeout: Duration,
    pub auth: AuthSource,
    /// Only tools whose contract tag is listed (`KEPLER_MCP_TAGS`); `None` keeps all.
    pub tags: Option<Vec<String>>,
    /// Which agent this is, for the Roadmap (`KEPLER_AGENT`).
    pub agent: Option<String>,
}

impl Config {
    /// Reads the environment. The values are kept in memory only.
    pub fn from_env() -> anyhow::Result<Self> {
        let get = |name: &str| std::env::var(name).ok().filter(|v| !v.trim().is_empty());
        let base_url =
            check_base_url(&get("KEPLER_API_URL").unwrap_or_else(|| DEFAULT_URL.into()))?;
        let timeout = match get("KEPLER_MCP_TIMEOUT_SECS") {
            Some(value) => {
                let secs: u64 = value
                    .parse()
                    .context("KEPLER_MCP_TIMEOUT_SECS must be a whole number of seconds")?;
                Duration::from_secs(secs.clamp(1, 300))
            }
            None => DEFAULT_TIMEOUT,
        };
        let auth = if let Some(token) = get("KEPLER_API_TOKEN") {
            AuthSource::Token(token)
        } else if let (Some(email), Some(password)) = (get("KEPLER_EMAIL"), get("KEPLER_PASSWORD"))
        {
            AuthSource::Login { email, password }
        } else if let Some(credential) = get("KEPLER_DESKTOP_CREDENTIAL") {
            AuthSource::Desktop(credential)
        } else {
            bail!(
                "no credential: set KEPLER_API_TOKEN, or KEPLER_EMAIL and KEPLER_PASSWORD, \
                 or KEPLER_DESKTOP_CREDENTIAL"
            );
        };
        let tags = get("KEPLER_MCP_TAGS").map(|value| {
            value
                .split(',')
                .map(|t| t.trim().to_string())
                .filter(|t| !t.is_empty())
                .collect()
        });
        Ok(Self {
            base_url,
            timeout,
            auth,
            tags,
            agent: get("KEPLER_AGENT"),
        })
    }
}

/// HTTPS anywhere; plain HTTP only to this machine, so a session never crosses a network in clear.
pub fn check_base_url(raw: &str) -> anyhow::Result<Url> {
    let url =
        Url::parse(raw.trim()).with_context(|| format!("KEPLER_API_URL is not a URL: {raw}"))?;
    if !url.username().is_empty() || url.password().is_some() {
        bail!("KEPLER_API_URL must not carry credentials");
    }
    if url.query().is_some() || url.fragment().is_some() {
        bail!("KEPLER_API_URL must not carry a query or a fragment");
    }
    match url.scheme() {
        "https" => {}
        "http" => {
            let host = url.host_str().unwrap_or("");
            let bare = host.trim_start_matches('[').trim_end_matches(']');
            let loopback = host.eq_ignore_ascii_case("localhost")
                || bare
                    .parse::<std::net::IpAddr>()
                    .is_ok_and(|ip| ip.is_loopback());
            if !loopback {
                bail!("KEPLER_API_URL uses http to a remote host: use https");
            }
        }
        other => bail!("KEPLER_API_URL scheme {other} is not supported"),
    }
    Ok(url)
}

/// A response reduced to what the agent sees.
#[derive(Debug)]
pub struct Reply {
    pub status: u16,
    pub ok: bool,
    pub body: String,
    pub truncated: bool,
}

pub struct Client {
    http: reqwest::Client,
    config: Config,
    session: Mutex<Option<String>>,
}

pub struct Call<'a> {
    pub method: Method,
    pub segments: Vec<String>,
    pub query: Vec<(String, String)>,
    pub body: Option<&'a Value>,
    /// Read a stream for this long, then return what arrived.
    pub stream_for: Option<Duration>,
    pub last_event_id: Option<String>,
}

impl Client {
    pub fn new(config: Config) -> anyhow::Result<Self> {
        let http = reqwest::Client::builder()
            .connect_timeout(CONNECT_TIMEOUT)
            .redirect(reqwest::redirect::Policy::none())
            .user_agent(concat!("kepler-mcp/", env!("CARGO_PKG_VERSION")))
            .build()?;
        Ok(Self {
            http,
            config,
            session: Mutex::new(None),
        })
    }

    pub fn config(&self) -> &Config {
        &self.config
    }

    /// The URL for a path made of literal segments; each one is percent-encoded on its own.
    pub fn url(&self, segments: &[String], query: &[(String, String)]) -> anyhow::Result<Url> {
        let mut url = self.config.base_url.clone();
        {
            let mut path = url
                .path_segments_mut()
                .map_err(|_| anyhow!("KEPLER_API_URL cannot be a base"))?;
            path.pop_if_empty();
            for segment in segments {
                if segment.is_empty() || segment == "." || segment == ".." {
                    bail!("invalid path segment {segment:?}");
                }
                path.push(segment);
            }
        }
        if !query.is_empty() {
            let mut pairs = url.query_pairs_mut();
            for (k, v) in query {
                pairs.append_pair(k, v);
            }
        }
        Ok(url)
    }

    async fn token(&self) -> anyhow::Result<String> {
        if let AuthSource::Token(token) = &self.config.auth {
            return Ok(token.clone());
        }
        let mut cached = self.session.lock().await;
        if let Some(token) = cached.as_ref() {
            return Ok(token.clone());
        }
        let token = self.sign_in().await?;
        *cached = Some(token.clone());
        Ok(token)
    }

    async fn sign_in(&self) -> anyhow::Result<String> {
        let segments = |p: &str| p.split('/').map(str::to_string).collect::<Vec<_>>();
        let request = match &self.config.auth {
            AuthSource::Token(token) => return Ok(token.clone()),
            AuthSource::Login { email, password } => self
                .http
                .post(self.url(&segments("api/v1/auth/login"), &[])?)
                .json(&json!({"email": email, "password": password})),
            AuthSource::Desktop(credential) => self
                .http
                .post(self.url(&segments("api/v1/desktop/session"), &[])?)
                .header("x-kepler-desktop-credential", credential),
        };
        let response = request
            .timeout(self.config.timeout)
            .send()
            .await
            .map_err(describe)?;
        let status = response.status();
        if !status.is_success() {
            // The body is an ApiError: safe to show, it never echoes the credential.
            let text = response.text().await.unwrap_or_default();
            bail!(
                "sign-in refused: HTTP {} {}",
                status.as_u16(),
                clip(&text, 300)
            );
        }
        let value: Value = response.json().await.map_err(describe)?;
        value
            .get("token")
            .and_then(Value::as_str)
            .map(str::to_string)
            .ok_or_else(|| anyhow!("sign-in answered without a token"))
    }

    /// One call, signed with the session. A 401 with an exchanged session signs in again once.
    pub async fn call(&self, call: &Call<'_>) -> anyhow::Result<Reply> {
        let first = self.send(call).await?;
        if first.status == StatusCode::UNAUTHORIZED.as_u16()
            && !matches!(self.config.auth, AuthSource::Token(_))
        {
            *self.session.lock().await = None;
            return self.send(call).await;
        }
        Ok(first)
    }

    async fn send(&self, call: &Call<'_>) -> anyhow::Result<Reply> {
        let token = self.token().await?;
        let url = self.url(&call.segments, &call.query)?;
        let total = match call.stream_for {
            Some(window) => window + CONNECT_TIMEOUT + Duration::from_secs(5),
            None if waits_for_a_person(&call.segments) => self.config.timeout.max(FOR_A_PERSON),
            None => self.config.timeout,
        };
        let mut request = self
            .http
            .request(call.method.clone(), url)
            .bearer_auth(&token)
            .timeout(total);
        if let Some(body) = call.body {
            request = request.json(body);
        }
        if let Some(id) = &call.last_event_id {
            request = request.header("last-event-id", id);
        }
        if let Some(agent) = &self.config.agent {
            request = request.header("x-kepler-agent", agent);
        }
        let started = Instant::now();
        let mut response = request.send().await.map_err(describe)?;
        let status = response.status();
        log_call(&call.method, &call.segments, status.as_u16(), started);

        let mut bytes = Vec::new();
        let mut truncated = false;
        let deadline = call
            .stream_for
            .filter(|_| status.is_success())
            .map(|window| tokio::time::Instant::now() + window);
        loop {
            let next = match deadline {
                Some(deadline) => match tokio::time::timeout_at(deadline, response.chunk()).await {
                    Ok(chunk) => chunk,
                    Err(_) => break,
                },
                None => response.chunk().await,
            };
            let Some(chunk) = next.map_err(describe)? else {
                break;
            };
            if bytes.len() + chunk.len() > MAX_RESPONSE_BYTES {
                bytes.extend_from_slice(&chunk[..MAX_RESPONSE_BYTES - bytes.len()]);
                truncated = true;
                break;
            }
            bytes.extend_from_slice(&chunk);
        }
        Ok(Reply {
            status: status.as_u16(),
            ok: status.is_success(),
            body: String::from_utf8_lossy(&bytes).into_owned(),
            truncated,
        })
    }
}

fn describe(error: reqwest::Error) -> anyhow::Error {
    // reqwest errors carry the URL, never headers; drop the URL anyway to keep logs short.
    let error = error.without_url();
    if error.is_timeout() {
        anyhow!("Kepler API timed out: {error}")
    } else if error.is_connect() {
        anyhow!("Kepler API unreachable: {error}")
    } else {
        anyhow!("Kepler API call failed: {error}")
    }
}

fn log_call(method: &Method, segments: &[String], status: u16, started: Instant) {
    eprintln!(
        "kepler-mcp: {method} /{} -> {status} ({} ms)",
        segments.join("/"),
        started.elapsed().as_millis()
    );
}

pub fn clip(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_string();
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &text[..end])
}
fn waits_for_a_person<S: AsRef<str>>(segments: &[S]) -> bool {
    let end: Vec<&str> = segments.iter().rev().take(2).map(AsRef::as_ref).collect();
    end == ["step", "browser"]
}

#[cfg(test)]
mod tests {
    use super::waits_for_a_person;

    #[test]
    fn only_a_step_in_the_browser_waits_for_a_person() {
        let is = |path: &str| waits_for_a_person(&path.split('/').collect::<Vec<_>>());
        assert!(is("api/v1/plugins/browser/step"));
        assert!(!is("api/v1/plugins/browser"));
        assert!(!is("api/v1/projects"));
    }
}
