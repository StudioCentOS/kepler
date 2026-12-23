//! One line in, one JSON line out. The line comes from `SSH_ORIGINAL_COMMAND`: whatever the client
//! asked, this program runs in its place, and nothing of the line ever reaches a shell.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Stdio;
use std::thread::sleep;
use std::time::Duration;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::{disk, firewall, host_state, memory, service, systemctl, Scope};

const MAX_LINE: usize = 200;
/// A service that dies at its start is often active for a moment.
const SETTLE: Duration = Duration::from_secs(2);

/// The services a person wrote on the server. Kepler cannot name another one.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    pub services: Vec<Service>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Service {
    pub name: String,
    pub unit: String,
    #[serde(default)]
    pub scope: Scope,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Order {
    Status,
    Restart(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "refused", content = "why", rename_all = "snake_case")]
pub enum Refused {
    /// Not one of the actions, or not written as one.
    UnknownOrder,
    UnknownService,
    Settings(String),
}

#[derive(Debug, Serialize)]
#[serde(untagged)]
pub enum Answer {
    Status(Status),
    Restart(Restarted),
}

#[derive(Debug, Serialize)]
pub struct Status {
    pub read_at: DateTime<Utc>,
    pub state: &'static str,
    pub reasons: Vec<String>,
    pub disk_percent: Option<u8>,
    pub memory_percent: Option<u8>,
    pub firewall: Option<bool>,
    pub services: Vec<ServiceStatus>,
}

#[derive(Debug, Serialize)]
pub struct ServiceStatus {
    pub name: String,
    pub running: Option<bool>,
}

#[derive(Debug, Serialize)]
pub struct Restarted {
    pub restarted: String,
    /// Read after the restart. False when systemd refused it or the service stopped again.
    pub running: Option<bool>,
    pub accepted: bool,
}

impl Order {
    /// Exactly `status` or `restart NAME`, with single spaces.
    pub fn read(line: &str) -> Result<Self, Refused> {
        if line.len() > MAX_LINE {
            return Err(Refused::UnknownOrder);
        }
        match line.split(' ').collect::<Vec<_>>()[..] {
            ["status"] => Ok(Self::Status),
            ["restart", name] if plain(name) => Ok(Self::Restart(name.to_string())),
            _ => Err(Refused::UnknownOrder),
        }
    }
}

pub(crate) fn plain(name: &str) -> bool {
    name.starts_with(|first: char| first.is_ascii_alphanumeric())
        && name
            .chars()
            .all(|sign| sign.is_ascii_alphanumeric() || "-_.@".contains(sign))
}

impl Settings {
    /// Refuses a file that somebody else on the machine could rewrite.
    pub fn read(path: &Path) -> Result<Self, Refused> {
        let bad = |why: String| Refused::Settings(why);
        let mode = fs::metadata(path)
            .map_err(|error| bad(format!("cannot be read: {}", error.kind())))?
            .permissions()
            .mode();
        if mode & 0o022 != 0 {
            return Err(bad("can be written by others".to_string()));
        }
        let text = fs::read_to_string(path)
            .map_err(|error| bad(format!("cannot be read: {}", error.kind())))?;
        let settings: Self =
            serde_json::from_str(&text).map_err(|error| bad(format!("not valid: {error}")))?;
        for (at, one) in settings.services.iter().enumerate() {
            if !plain(&one.name) || !plain(&one.unit) {
                return Err(bad(format!(
                    "service {} has a name or unit that is not plain",
                    at + 1
                )));
            }
            if settings.services[..at]
                .iter()
                .any(|other| other.name == one.name)
            {
                return Err(bad(format!("{} is there twice", one.name)));
            }
        }
        Ok(settings)
    }
}

pub fn answer(line: &str, settings: &Settings) -> Result<Answer, Refused> {
    match Order::read(line)? {
        Order::Status => Ok(Answer::Status(status(settings))),
        Order::Restart(name) => {
            let found = settings.services.iter().find(|one| one.name == name);
            Ok(Answer::Restart(restart(
                found.ok_or(Refused::UnknownService)?,
            )))
        }
    }
}

fn status(settings: &Settings) -> Status {
    let services: Vec<_> = settings
        .services
        .iter()
        .map(|one| ServiceStatus {
            name: one.name.clone(),
            running: service(one.scope, &[&one.unit]),
        })
        .collect();
    let stopped: Vec<_> = services
        .iter()
        .filter(|one| one.running == Some(false))
        .map(|one| one.name.clone())
        .collect();
    let (disk_percent, firewall) = (disk(), firewall());
    let (state, reasons) = host_state(disk_percent, firewall, &stopped);
    Status {
        read_at: Utc::now(),
        state,
        reasons,
        disk_percent,
        memory_percent: memory(),
        firewall,
        services,
    }
}

fn restart(one: &Service) -> Restarted {
    let accepted = systemctl(one.scope)
        .args(["--no-ask-password", "restart", "--", &one.unit])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success());
    sleep(SETTLE);
    Restarted {
        restarted: one.name.clone(),
        running: service(one.scope, &[&one.unit]),
        accepted,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_two_orders_are_read() {
        assert_eq!(Order::read("status"), Ok(Order::Status));
        assert_eq!(
            Order::read("restart shop"),
            Ok(Order::Restart("shop".to_string()))
        );
        for line in [
            "",
            "sh",
            "Status",
            "status ",
            "status; id",
            "status\nid",
            "restart",
            "restart  shop",
            "restart shop db",
            "restart --now",
            "restart $(id)",
            "restart ../shop",
            "restart shop\n",
        ] {
            assert_eq!(Order::read(line), Err(Refused::UnknownOrder), "{line:?}");
        }
        assert!(Order::read(&format!("restart {}", "a".repeat(300))).is_err());
    }

    #[test]
    fn a_service_nobody_wrote_down_is_refused() {
        let settings = Settings { services: vec![] };
        assert_eq!(
            answer("restart sshd", &settings).err(),
            Some(Refused::UnknownService)
        );
    }
}
