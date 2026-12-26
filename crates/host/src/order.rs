//! One line in, one JSON line out. The line comes from `SSH_ORIGINAL_COMMAND`: whatever the client
//! asked, this program runs in its place, and nothing of the line ever reaches a shell.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::thread::sleep;
use std::time::Duration;

use chrono::{DateTime, TimeDelta, Utc};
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
    #[serde(default)]
    pub backup: Option<Backup>,
}

/// The unit that makes a copy, and the report `scripts/server-backup.sh` leaves.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Backup {
    pub unit: String,
    #[serde(default)]
    pub scope: Scope,
    pub report: PathBuf,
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
    Backup,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "refused", content = "why", rename_all = "snake_case")]
pub enum Refused {
    /// Not one of the actions, or not written as one.
    UnknownOrder,
    UnknownService,
    /// The settings of this server name no backup.
    NoBackup,
    Settings(String),
}

#[derive(Debug, Serialize)]
#[serde(untagged)]
pub enum Answer {
    Status(Status),
    Restart(Restarted),
    Backup(BackupStarted),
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
    /// Null when the settings name no backup.
    pub backup: Option<BackupStatus>,
}

/// "Made" and "proven" are two facts: a copy nobody restored is only made.
#[derive(Debug, Default, PartialEq, Eq, Serialize)]
pub struct BackupStatus {
    pub made_at: Option<DateTime<Utc>>,
    /// When a copy was last restored and checked. It can be an older one than the newest.
    pub proven_at: Option<DateTime<Utc>>,
    pub newest_is_proven: bool,
    /// `make` or `prove`, when that step failed last. The words of the tools stay on the server.
    pub failed: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct Report {
    made_at: Option<DateTime<Utc>>,
    copy: Option<String>,
    proven_at: Option<DateTime<Utc>>,
    proven_copy: Option<String>,
    #[serde(default)]
    failed: Failures,
}

/// When each step failed last; null once it went well again.
#[derive(Debug, Default, Deserialize)]
struct Failures {
    make: Option<DateTime<Utc>>,
    prove: Option<DateTime<Utc>>,
}

#[derive(Debug, Serialize)]
pub struct BackupStarted {
    /// The copy goes on by itself: `status` says when it is made.
    pub accepted: bool,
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
    /// Exactly `status`, `backup` or `restart NAME`, with single spaces.
    pub fn read(line: &str) -> Result<Self, Refused> {
        if line.len() > MAX_LINE {
            return Err(Refused::UnknownOrder);
        }
        match line.split(' ').collect::<Vec<_>>()[..] {
            ["status"] => Ok(Self::Status),
            ["backup"] => Ok(Self::Backup),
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
        if let Some(backup) = &settings.backup {
            if !plain(&backup.unit) || !backup.report.is_absolute() {
                return Err(bad(
                    "the backup needs a plain unit and an absolute report".to_string()
                ));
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
        Order::Backup => {
            let backup = settings.backup.as_ref().ok_or(Refused::NoBackup)?;
            Ok(Answer::Backup(BackupStarted {
                accepted: systemctl(backup.scope)
                    .args(["--no-ask-password", "--no-block", "start", "--"])
                    .arg(&backup.unit)
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status()
                    .is_ok_and(|status| status.success()),
            }))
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
    let (mut state, mut reasons) = host_state(disk_percent, firewall, &stopped);
    let read_at = Utc::now();
    let backup = settings.backup.as_ref().map(|one| read_report(&one.report));
    if let Some(worry) = backup.as_ref().and_then(|one| worry(one, read_at)) {
        if state == "ok" {
            state = "attention";
        }
        reasons.push(worry.to_string());
    }
    Status {
        read_at,
        state,
        reasons,
        disk_percent,
        memory_percent: memory(),
        firewall,
        services,
        backup,
    }
}

/// A report that is missing or broken says nothing was made: never that all is well.
fn read_report(path: &Path) -> BackupStatus {
    let report: Report = fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default();
    BackupStatus {
        newest_is_proven: report.copy.is_some() && report.copy == report.proven_copy,
        made_at: report.made_at,
        proven_at: report.proven_at,
        failed: match report.failed {
            Failures { make: Some(_), .. } => Some("make".to_string()),
            Failures { prove: Some(_), .. } => Some("prove".to_string()),
            _ => None,
        },
    }
}

/// A copy is due every day and a proof every week, each with some hours of grace.
fn worry(backup: &BackupStatus, now: DateTime<Utc>) -> Option<&'static str> {
    let older = |at: Option<DateTime<Utc>>, hours| {
        at.is_none_or(|at| now.signed_duration_since(at) > TimeDelta::hours(hours))
    };
    match backup.failed.as_deref() {
        Some("prove") => Some("The last copy could not be restored."),
        Some(_) => Some("The last backup failed."),
        None if backup.made_at.is_none() => Some("No backup was ever made."),
        None if older(backup.made_at, 30) => Some("The last backup is more than a day old."),
        None if backup.proven_at.is_none() => Some("No backup was ever restored to prove it."),
        None if older(backup.proven_at, 8 * 24) => {
            Some("No backup was proven for more than a week.")
        }
        None => None,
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
    fn only_the_three_orders_are_read() {
        assert_eq!(Order::read("status"), Ok(Order::Status));
        assert_eq!(Order::read("backup"), Ok(Order::Backup));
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
            "backup shop",
            "backup ",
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
        let settings = Settings {
            services: vec![],
            backup: None,
        };
        assert_eq!(
            answer("restart sshd", &settings).err(),
            Some(Refused::UnknownService)
        );
        assert_eq!(answer("backup", &settings).err(), Some(Refused::NoBackup));
    }

    #[test]
    fn a_copy_is_well_only_when_it_is_recent_and_one_was_proven() {
        let now = Utc::now();
        let ago = |hours| Some(now - TimeDelta::hours(hours));
        let of = |made_at, proven_at| BackupStatus {
            made_at,
            proven_at,
            ..BackupStatus::default()
        };
        assert_eq!(worry(&of(ago(3), ago(50)), now), None);
        for (backup, word) in [
            (of(None, None), "ever made"),
            (of(ago(31), ago(50)), "a day old"),
            (of(ago(3), None), "ever restored"),
            (of(ago(3), ago(193)), "a week"),
        ] {
            let said = worry(&backup, now).expect("a worry");
            assert!(said.contains(word), "{said}");
        }
        for (step, word) in [("prove", "restored"), ("make", "failed")] {
            let mut backup = of(ago(3), ago(50));
            backup.failed = Some(step.to_string());
            assert!(worry(&backup, now).is_some_and(|said| said.contains(word)));
        }
    }

    #[test]
    fn a_new_copy_does_not_inherit_the_proof_and_a_missing_report_is_no_copy() {
        let path = std::env::temp_dir().join(format!("kepler-report-{}", std::process::id()));
        let write = |copy: &str| {
            let text = format!(
                r#"{{"made_at":"2026-01-02T03:00:00Z","copy":"{copy}","proven_at":"2026-01-01T04:00:00Z","proven_copy":"one","failed":{{"make":null,"prove":"2026-01-02T04:00:00Z"}}}}"#
            );
            fs::write(&path, text).unwrap();
            read_report(&path)
        };
        assert!(write("one").newest_is_proven);
        let newer = write("two");
        assert!(!newer.newest_is_proven && newer.proven_at.is_some());
        assert_eq!(newer.failed.as_deref(), Some("prove"));
        fs::remove_file(&path).unwrap();
        assert_eq!(read_report(&path), BackupStatus::default());
    }
}
