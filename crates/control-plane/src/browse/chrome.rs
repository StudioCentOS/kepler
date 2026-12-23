//! One hidden Chrome with one page, driven over its own protocol. Everything it keeps is in memory: the
//! folder it is given holds no cookie and goes away with it.

use std::os::unix::fs::DirBuilderExt;
use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

use futures::{SinkExt, StreamExt};
use serde_json::{json, Value};
use tokio::net::TcpStream;
use tokio::process::{Child, Command};
use tokio::time::{sleep, timeout, Instant};
use tokio_tungstenite::{tungstenite::Message, MaybeTlsStream, WebSocketStream};

use super::sites::allowed;

const PROGRAMS: [&str; 5] = [
    "google-chrome-stable",
    "google-chrome",
    "chromium",
    "chromium-browser",
    "brave",
];
const ANSWER: Duration = Duration::from_secs(20);

struct Folder(PathBuf);

impl Drop for Folder {
    fn drop(&mut self) {
        // Its processes write for a moment more after the end.
        let folder = std::mem::take(&mut self.0);
        std::thread::spawn(move || {
            for _ in 0..20 {
                std::thread::sleep(Duration::from_millis(200));
                let _ = std::fs::remove_dir_all(&folder);
                if !folder.exists() {
                    return;
                }
            }
        });
    }
}

// The order matters: the program ends first, then its folder goes.
pub struct Chrome {
    child: Child,
    socket: WebSocketStream<MaybeTlsStream<TcpStream>>,
    _folder: Folder,
    session: String,
    frame: String,
    next: u64,
    sites: Vec<String>,
    /// The last address that was stopped because it is not on the list.
    stopped: Option<String>,
}

fn program() -> Option<PathBuf> {
    if let Some(chosen) = std::env::var_os("KEPLER_BROWSER").filter(|path| !path.is_empty()) {
        return Some(PathBuf::from(chosen));
    }
    let path = std::env::var_os("PATH")?;
    PROGRAMS.iter().find_map(|name| {
        std::env::split_paths(&path)
            .map(|folder| folder.join(name))
            .find(|file| file.is_file())
    })
}

impl Chrome {
    pub async fn open(sites: Vec<String>, cookies: Vec<Value>) -> Result<Self, String> {
        let program = program()
            .ok_or("No Chrome or Chromium on this machine. Install one, or set KEPLER_BROWSER.")?;
        let folder = std::env::temp_dir().join(format!("kepler-browser-{}", uuid::Uuid::new_v4()));
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(&folder)
            .map_err(|error| error.to_string())?;
        let folder = Folder(folder);
        let child = Command::new(program)
            .args([
                "--headless=new",
                "--remote-debugging-port=0",
                "--no-first-run",
                "--no-default-browser-check",
                "--disable-extensions",
                "--disable-sync",
                "--block-new-web-contents",
                "--mute-audio",
                "--window-size=1280,900",
            ])
            .arg(format!("--user-data-dir={}", folder.0.display()))
            .arg("about:blank")
            .env_remove("DISPLAY")
            .env_remove("WAYLAND_DISPLAY")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .map_err(|error| format!("The browser did not start: {error}"))?;
        let address = address_of(&folder.0).await?;
        let (socket, _) = timeout(ANSWER, tokio_tungstenite::connect_async(address))
            .await
            .map_err(|_| "The browser did not answer.".to_string())?
            .map_err(|error| error.to_string())?;
        let mut chrome = Self {
            child,
            socket,
            _folder: folder,
            session: String::new(),
            frame: String::new(),
            next: 0,
            sites,
            stopped: None,
        };
        let own = chrome
            .call(
                "Target.createBrowserContext",
                json!({ "disposeOnDetach": true }),
            )
            .await?["browserContextId"]
            .clone();
        chrome
            .call(
                "Browser.setDownloadBehavior",
                json!({ "behavior": "deny", "browserContextId": own }),
            )
            .await?;
        if !cookies.is_empty() {
            chrome
                .call(
                    "Storage.setCookies",
                    json!({ "cookies": cookies, "browserContextId": own }),
                )
                .await?;
        }
        let page = chrome
            .call(
                "Target.createTarget",
                json!({ "url": "about:blank", "browserContextId": own, "width": 1280, "height": 900 }),
            )
            .await?["targetId"]
            .clone();
        let session = chrome
            .call(
                "Target.attachToTarget",
                json!({ "targetId": page, "flatten": true }),
            )
            .await?;
        chrome.frame = page.as_str().unwrap_or_default().to_string();
        chrome.session = session["sessionId"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        chrome.call("Page.enable", json!({})).await?;
        chrome
            .call(
                "Fetch.enable",
                json!({ "patterns": [{ "urlPattern": "*", "resourceType": "Document" }] }),
            )
            .await?;
        Ok(chrome)
    }

    pub fn is_alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    async fn send(&mut self, method: &str, params: Value) -> Result<u64, String> {
        self.next += 1;
        let mut message = json!({ "id": self.next, "method": method, "params": params });
        if !self.session.is_empty() {
            message["sessionId"] = json!(self.session);
        }
        self.socket
            .send(Message::text(message.to_string()))
            .await
            .map_err(|error| format!("The browser closed: {error}"))?;
        Ok(self.next)
    }

    /// The next message, after answering for the page a document that wants to load: one of a site that
    /// is not on the list never leaves.
    async fn hear(&mut self) -> Result<Value, String> {
        loop {
            let message = match self.socket.next().await {
                Some(Ok(message)) => message,
                Some(Err(error)) => return Err(format!("The browser closed: {error}")),
                None => return Err("The browser closed.".to_string()),
            };
            let Message::Text(text) = message else {
                continue;
            };
            let value: Value = serde_json::from_str(&text).map_err(|error| error.to_string())?;
            if value["method"] != "Fetch.requestPaused" {
                return Ok(value);
            }
            let asked = &value["params"];
            let url = asked["request"]["url"].as_str().unwrap_or_default();
            let ours = asked["frameId"] != json!(self.frame) || allowed(url, &self.sites);
            if ours {
                self.send(
                    "Fetch.continueRequest",
                    json!({ "requestId": asked["requestId"] }),
                )
                .await?;
            } else {
                self.stopped = Some(url.chars().take(200).collect());
                self.send(
                    "Fetch.failRequest",
                    json!({ "requestId": asked["requestId"], "errorReason": "BlockedByClient" }),
                )
                .await?;
            }
        }
    }

    pub async fn call(&mut self, method: &str, params: Value) -> Result<Value, String> {
        let id = self.send(method, params).await?;
        timeout(ANSWER, async {
            loop {
                let value = self.hear().await?;
                if value["id"] != json!(id) {
                    continue;
                }
                if let Some(message) = value["error"]["message"].as_str() {
                    return Err(message.to_string());
                }
                return Ok(value["result"].clone());
            }
        })
        .await
        .map_err(|_| "The browser did not answer in time.".to_string())?
    }

    pub async fn run(&mut self, script: &str) -> Result<Value, String> {
        let answer = self
            .call(
                "Runtime.evaluate",
                json!({ "expression": script, "returnByValue": true, "awaitPromise": true }),
            )
            .await?;
        if answer["exceptionDetails"].is_object() {
            return Err("The page refused the request.".to_string());
        }
        Ok(answer["result"]["value"].clone())
    }

    /// Waits until the page has loaded and stayed so for a moment, ten seconds at most.
    pub async fn settle(&mut self) -> Result<(), String> {
        let end = Instant::now() + Duration::from_secs(10);
        let mut quiet = 0;
        while quiet < 2 && Instant::now() < end {
            // Answers what the page asks for meanwhile.
            let pause = Instant::now() + Duration::from_millis(300);
            while let Ok(message) = tokio::time::timeout_at(pause, self.hear()).await {
                message?;
            }
            let state = self.run("document.readyState").await;
            quiet = if state.is_ok_and(|state| state == "complete") {
                quiet + 1
            } else {
                0
            };
        }
        match self.stopped.take() {
            Some(url) => Err(format!(
                "Stopped: {url} is not one of the sites a person allowed."
            )),
            None => Ok(()),
        }
    }
}

async fn address_of(folder: &std::path::Path) -> Result<String, String> {
    let end = Instant::now() + ANSWER;
    while Instant::now() < end {
        if let Ok(text) = tokio::fs::read_to_string(folder.join("DevToolsActivePort")).await {
            if let Some((port, path)) = text.trim().split_once('\n') {
                return Ok(format!("ws://127.0.0.1:{port}{path}"));
            }
        }
        sleep(Duration::from_millis(100)).await;
    }
    Err("The browser did not start.".to_string())
}
