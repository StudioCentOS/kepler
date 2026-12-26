//! What the page asks of the Kepler service of this computer, over plain HTTP on the loopback.

use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;

const PATIENCE: Duration = Duration::from_secs(20);
const SILENT: &str = "The server did not answer";
const UNKNOWN: &str = "The server answered in an unknown shape";
/// More than any answer of these pages: a wrong length must not fill the memory.
const LONGEST: u64 = 16 * 1024 * 1024;

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Terminal {
    pub id: String,
    pub name: Option<String>,
    pub place: Option<String>,
    pub folder: Option<String>,
    pub status: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Terminals {
    pub writable: bool,
    pub terminals: Vec<Terminal>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Question {
    pub options: Vec<String>,
    pub mark: String,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Screen {
    pub text: String,
    pub question: Option<Question>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Project {
    pub id: String,
    pub name: String,
    pub status: String,
    pub home_machine: Option<String>,
    pub home_folder: Option<String>,
}

impl Project {
    /// An agent can start in it.
    pub fn has_home(&self) -> bool {
        self.status != "archived" && self.home_folder.as_ref().is_some_and(|f| !f.is_empty())
    }
}

/// A card of the board.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Card {
    pub id: String,
    pub key: String,
    pub title: String,
    pub project_id: String,
    pub vertical_id: Option<String>,
    pub status: String,
    pub assignee_agent_id: Option<String>,
    pub control_plane_task_id: Option<String>,
    pub worker_name: Option<String>,
    pub blocked_by: Option<String>,
    #[serde(default)]
    pub linked_run_ids: Vec<String>,
    pub updated_at: String,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Run {
    pub id: String,
    pub project_id: Option<String>,
    pub agent_id: String,
    pub status: String,
    #[serde(default)]
    pub summary: String,
    pub started_at: String,
    #[serde(default)]
    pub events: Vec<Event>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Event {
    pub timestamp: String,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Named {
    pub id: String,
    pub name: String,
}

/// What the agents of Kepler are told from. Each answer of the service fills one of these.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Work {
    pub projects: Vec<Project>,
    pub tasks: Vec<Card>,
    pub runs: Vec<Run>,
    pub agents: Vec<Named>,
    pub verticals: Vec<Named>,
}

#[derive(Deserialize)]
struct Started {
    id: String,
}

#[derive(Clone)]
pub struct Service {
    host: String,
    token: String,
}

impl Service {
    /// `KEPLER_ADDRESS` is `host:port`; `KEPLER_TOKEN` is the session of the person.
    pub fn from_env() -> Self {
        let read = |name: &str| std::env::var(name).ok().filter(|v| !v.trim().is_empty());
        Service {
            host: read("KEPLER_ADDRESS").unwrap_or_else(|| "127.0.0.1:18090".into()),
            token: read("KEPLER_TOKEN").unwrap_or_default(),
        }
    }

    pub fn terminals(&self) -> Result<Terminals, String> {
        self.read("/terminals")
    }

    pub fn work(&self) -> Result<Work, String> {
        let part = |path: &str| self.read::<Work>(path);
        Ok(Work {
            projects: part("/projects")?.projects,
            tasks: part("/tasks")?.tasks,
            runs: part("/runs")?.runs,
            agents: part("/agents")?.agents,
            verticals: part("/verticals")?.verticals,
        })
    }

    /// Starts an agent where the project lives, and says which terminal it is in.
    pub fn start(&self, project: &str, task: &str) -> Result<String, String> {
        let body = json!({ "projectId": project, "task": task });
        let answer = self.send("POST", "/terminals", &body.to_string())?;
        let started: Started = serde_json::from_slice(&answer).map_err(|_| UNKNOWN)?;
        Ok(started.id)
    }

    pub fn screen(&self, id: &str) -> Result<Screen, String> {
        self.read(&format!("/terminals/screen?id={}", escaped(id)))
    }

    pub fn write(&self, id: &str, text: &str) -> Result<(), String> {
        let body = json!({ "id": id, "text": text });
        self.send("POST", "/terminals/message", &body.to_string())
            .map(drop)
    }

    pub fn answer(&self, id: &str, mark: &str, option: usize) -> Result<(), String> {
        let body = json!({ "id": id, "mark": mark, "option": option });
        self.send("POST", "/terminals/answer", &body.to_string())
            .map(drop)
    }

    fn read<T: DeserializeOwned>(&self, path: &str) -> Result<T, String> {
        let body = self.send("GET", path, "")?;
        serde_json::from_slice(&body).map_err(|_| UNKNOWN.into())
    }

    fn send(&self, method: &str, path: &str, body: &str) -> Result<Vec<u8>, String> {
        let silent = |_| SILENT.to_string();
        let mut stream = TcpStream::connect(&self.host).map_err(silent)?;
        stream.set_read_timeout(Some(PATIENCE)).map_err(silent)?;
        // HTTP/1.0 keeps the answer in one piece: no chunks to put together.
        write!(
            stream,
            "{method} /api/v1{path} HTTP/1.0\r\nHost: {}\r\nAuthorization: Bearer {}\r\n\
             X-Kepler-Client: 1\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            self.host,
            self.token,
            body.len()
        )
        .map_err(silent)?;
        let mut answer = Vec::new();
        stream
            .take(LONGEST)
            .read_to_end(&mut answer)
            .map_err(silent)?;
        body_of(&answer)
    }
}

/// The body of an answer that went well, or the reason the server gives.
fn body_of(answer: &[u8]) -> Result<Vec<u8>, String> {
    let head = answer.windows(4).position(|w| w == b"\r\n\r\n");
    let status = answer.get(9..12).and_then(|s| std::str::from_utf8(s).ok());
    let (Some(head), Some(status)) = (head, status.and_then(|s| s.parse::<u16>().ok())) else {
        return Err(SILENT.into());
    };
    let body = &answer[head + 4..];
    if (200..300).contains(&status) {
        return Ok(body.to_vec());
    }
    let said = serde_json::from_slice::<Value>(body).ok();
    let said = said.as_ref().and_then(|v| {
        let error = &v["error"];
        error.as_str().or_else(|| error["message"].as_str())
    });
    Err(said.map_or_else(|| format!("The server answered {status}"), str::to_string))
}

/// A query value with everything but plain characters escaped.
fn escaped(value: &str) -> String {
    value.bytes().fold(String::new(), |mut out, b| {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
        out
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_with_a_machine_in_it_stays_one_value() {
        assert_eq!(escaped("far/t9 à"), "far%2Ft9%20%C3%A0");
    }

    #[test]
    fn a_refusal_tells_the_reason_of_the_server() {
        let answer = b"HTTP/1.0 409 Conflict\r\n\r\n{\"error\":{\"message\":\"It is asking something else.\"}}";
        assert_eq!(body_of(answer), Err("It is asking something else.".into()));
        assert_eq!(
            body_of(b"HTTP/1.0 502 Bad\r\n\r\n<html>"),
            Err("The server answered 502".into())
        );
        assert_eq!(body_of(b""), Err(SILENT.into()));
        assert_eq!(body_of(b"HTTP/1.0 200 OK\r\n\r\n{}"), Ok(b"{}".to_vec()));
    }
}
