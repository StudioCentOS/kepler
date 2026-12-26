//! The er0s browser of the person who owns this machine, used with one of their accounts.
//!
//! Kepler only asks it to open, read, press and write: it never sees a cookie and runs nothing in a page.
//! The list of sites goes along, and that browser stops any other document before it leaves. It also keeps
//! its own rule: what pays, sends, publishes or deletes is pressed by a person.

use std::os::unix::fs::DirBuilderExt;
use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

use base64::Engine as _;
use serde_json::{json, Value};
use tokio::process::Command;
use tokio::time::timeout;

const ANSWER: Duration = Duration::from_secs(60);

/// The program, only when whoever owns the machine named it. It opens signed in as them.
fn program() -> Option<PathBuf> {
    std::env::var_os("KEPLER_ACCOUNT_BROWSER")
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
}

/// The names of the accounts it holds; none when it is not there.
pub async fn names() -> Vec<String> {
    // `status` answers without starting the browser.
    let Ok(status) = ask("kepler", &["status"]).await else {
        return Vec::new();
    };
    serde_json::from_value(status["accounts"].clone()).unwrap_or_default()
}

/// Only a person at the machine reads the words of that program: here each reason has its own.
fn reason(code: &str) -> &'static str {
    match code {
        "owner_only" => {
            "Stopped: only a person does this, or the site is not one a person allowed."
        }
        "busy" => "Another agent is using this account. Try again in a while.",
        "network" => "The page did not open.",
        "timeout" => "The page did not finish loading.",
        "not_found" | "ambiguous" => "The control is not there any more. Read the page again.",
        "covered" => "Something covers this control.",
        "no_page" => "The browser is closed. Open a page first.",
        "unknown_account" => "The browser does not have this account any more.",
        _ => "The browser did not answer.",
    }
}

async fn ask(agent: &str, words: &[&str]) -> Result<Value, String> {
    let program = program().ok_or("The browser with the accounts is not on this machine.")?;
    let run = Command::new(program)
        .arg("--json")
        .args(words)
        .env("ER0S_AGENTE", agent)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .output();
    let output = timeout(ANSWER, run)
        .await
        .map_err(|_| "The browser did not answer in time.".to_string())?
        .map_err(|error| format!("The browser did not start: {error}"))?;
    let answer: Value = serde_json::from_slice(&output.stdout).unwrap_or(Value::Null);
    if output.status.success() {
        Ok(answer)
    } else {
        Err(reason(answer["code"].as_str().unwrap_or_default()).to_string())
    }
}

pub struct Account {
    name: String,
    agent: String,
    sites: String,
}

impl Account {
    pub fn new(name: String, organization: uuid::Uuid, sites: &[String]) -> Self {
        Self {
            name,
            agent: format!("kepler {organization}"),
            sites: sites.join(","),
        }
    }

    async fn ask(&self, words: &[&str]) -> Result<Value, String> {
        ask(&self.agent, words).await
    }

    pub async fn open(&self, url: &str) -> Result<(), String> {
        self.ask(&["open", "--siti", &self.sites, "--", &self.name, url])
            .await
            .map(|_| ())
    }

    /// `press` and `type` take the number of a control, `key` the name of a key.
    pub async fn act(&self, action: &str, words: &[&str]) -> Result<(), String> {
        let mut all = vec![action, "--", &self.name];
        all.extend(words);
        self.ask(&all).await.map(|_| ())
    }

    pub async fn read(&self) -> Result<Value, String> {
        let page = self
            .ask(&["read", "--limite", "12000", "--", &self.name])
            .await?;
        let controls: Vec<Value> = page["controls"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|control| control["disabled"] != true)
            .take(150)
            .map(|control| {
                json!({ "number": control["ref"], "kind": control["kind"], "name": control["name"],
                    "secret": control["secret"] == true })
            })
            .collect();
        Ok(
            json!({ "url": page["url"], "title": page["title"], "text": page["text"],
            "cut": page["cut"], "controls": controls }),
        )
    }

    pub async fn picture(&self) -> Option<String> {
        let folder = std::env::temp_dir().join(format!("kepler-picture-{}", uuid::Uuid::new_v4()));
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(&folder)
            .ok()?;
        let file = folder.join("page.jpg");
        let taken = match file.to_str() {
            Some(path) => self.ask(&["photo", "--", &self.name, path]).await.is_ok(),
            None => false,
        };
        let bytes = if taken {
            std::fs::read(&file).ok()
        } else {
            None
        };
        let _ = std::fs::remove_dir_all(&folder);
        bytes.map(|bytes| base64::engine::general_purpose::STANDARD.encode(bytes))
    }
}

impl Drop for Account {
    fn drop(&mut self) {
        // The account goes back to the other agents.
        let (Some(program), name, agent) = (program(), self.name.clone(), self.agent.clone())
        else {
            return;
        };
        std::thread::spawn(move || {
            let _ = std::process::Command::new(program)
                .args(["--json", "close", "--", &name])
                .env("ER0S_AGENTE", agent)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        });
    }
}
