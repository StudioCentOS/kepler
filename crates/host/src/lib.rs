//! What a server says about itself, and the few actions Kepler may ask of it.
//!
//! A fact that could not be read is `None`, never "off" and never "well".

pub mod keys;
mod order;

pub use order::{answer, Answer, Order, Refused, Settings};

use std::fs;
use std::os::unix::fs::MetadataExt;
use std::process::{Command, Stdio};

use serde::Deserialize;

const DISK_ATTENTION: u8 = 85;
const DISK_UNWELL: u8 = 95;

/// What `systemctl is-active` printed; nothing when systemd could not be asked.
pub fn unit_state(word: &str) -> Option<bool> {
    match word {
        "active" | "reloading" => Some(true),
        "inactive" | "failed" | "activating" | "deactivating" => Some(false),
        _ => None,
    }
}

/// Whose systemd holds a unit: the machine's, or the one of the account that asks.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Scope {
    #[default]
    System,
    User,
}

pub(crate) fn systemctl(scope: Scope) -> Command {
    let mut command = Command::new("systemctl");
    command.stdin(Stdio::null());
    if scope == Scope::User {
        command.arg("--user");
        // A forced command has no login session, and systemctl looks for the bus here.
        if std::env::var_os("XDG_RUNTIME_DIR").is_none() {
            if let Ok(own) = fs::metadata("/proc/self") {
                command.env("XDG_RUNTIME_DIR", format!("/run/user/{}", own.uid()));
            }
        }
    }
    command
}

/// Whether one of these units runs. The same service has another name on another distribution.
pub fn service(scope: Scope, units: &[&str]) -> Option<bool> {
    any_active(units.iter().map(|unit| {
        printed(systemctl(scope).args(["is-active", "--", unit]))
            .as_deref()
            .and_then(unit_state)
    }))
}

pub fn firewall() -> Option<bool> {
    firewall_active(
        printed(Command::new("ufw").arg("status").env("LC_ALL", "C")).as_deref(),
        fs::read_to_string("/etc/ufw/ufw.conf").ok().as_deref(),
    )
}

pub fn disk() -> Option<u8> {
    printed(Command::new("df").args(["-P", "/"]))
        .as_deref()
        .and_then(disk_percent)
}

/// The share of the memory in use, from `/proc/meminfo`.
pub fn memory() -> Option<u8> {
    memory_percent(&fs::read_to_string("/proc/meminfo").ok()?)
}

fn memory_percent(text: &str) -> Option<u8> {
    let of = |name: &str| -> Option<u64> {
        let line = text.lines().find_map(|line| line.strip_prefix(name))?;
        line.split_whitespace().next()?.parse().ok()
    };
    let (total, free) = (of("MemTotal:")?, of("MemAvailable:")?);
    u8::try_from(total.checked_sub(free)? * 100 / total.max(1)).ok()
}

fn printed(command: &mut Command) -> Option<String> {
    let output = command.output().ok()?;
    Some(String::from_utf8(output.stdout).ok()?.trim().to_string())
}

fn any_active(states: impl Iterator<Item = Option<bool>>) -> Option<bool> {
    let states: Vec<_> = states.collect();
    if states.contains(&Some(true)) {
        Some(true)
    } else if states.is_empty() || states.contains(&None) {
        None
    } else {
        Some(false)
    }
}

/// `ufw status` answers only to root. Its settings can prove that it is off, never that it is on.
fn firewall_active(status: Option<&str>, settings: Option<&str>) -> Option<bool> {
    let said = status.and_then(|text| {
        text.lines()
            .find_map(|line| line.strip_prefix("Status:"))
            .map(str::trim)
    });
    match said {
        Some("active") => Some(true),
        Some("inactive") => Some(false),
        _ => settings?
            .lines()
            .any(|line| line.trim() == "ENABLED=no")
            .then_some(false),
    }
}

/// The share of the root disk in use, from `df -P /`.
fn disk_percent(text: &str) -> Option<u8> {
    text.lines()
        .nth(1)?
        .split_whitespace()
        .nth(4)?
        .strip_suffix('%')?
        .parse()
        .ok()
}

/// The worst thing that is true, and every reason for it.
pub fn host_state(
    disk: Option<u8>,
    firewall: Option<bool>,
    stopped: &[String],
) -> (&'static str, Vec<String>) {
    let mut reasons = Vec::new();
    let mut state = "ok";
    match disk {
        None => {
            state = "unknown";
            reasons.push("The disk could not be read.".to_string());
        }
        Some(used) if used >= DISK_ATTENTION => {
            state = if used >= DISK_UNWELL {
                "unwell"
            } else {
                "attention"
            };
            reasons.push(format!("The disk is {used}% full."));
        }
        Some(_) => {}
    }
    if firewall == Some(false) {
        state = "unwell";
        reasons.push("The firewall is off.".to_string());
    }
    for name in stopped {
        state = "unwell";
        reasons.push(format!("{name} is stopped."));
    }
    (state, reasons)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_firewall_is_on_only_when_it_says_so() {
        let on = "Status: active\n\nTo  Action  From\n";
        assert_eq!(firewall_active(Some(on), None), Some(true));
        assert_eq!(firewall_active(Some("Status: inactive"), None), Some(false));
        // Without root ufw prints nothing, and settings that enable it do not prove that it runs.
        assert_eq!(firewall_active(Some(""), Some("ENABLED=yes")), None);
        assert_eq!(
            firewall_active(Some(""), Some("# x\nENABLED=no\n")),
            Some(false)
        );
        assert_eq!(firewall_active(None, None), None);
    }

    #[test]
    fn a_service_nobody_could_ask_about_is_not_off() {
        assert_eq!(unit_state("active"), Some(true));
        assert_eq!(unit_state("failed"), Some(false));
        assert_eq!(unit_state(""), None);
        let any = |states: &[Option<bool>]| any_active(states.iter().copied());
        assert_eq!(any(&[Some(false), Some(true)]), Some(true));
        assert_eq!(any(&[Some(false), Some(false)]), Some(false));
        assert_eq!(any(&[Some(false), None]), None);
    }

    #[test]
    fn the_state_of_the_host_is_the_worst_thing_that_is_true() {
        let df = "Filesystem 1024-blocks Used Available Capacity Mounted on\n/dev/sda1 100 88 12 88% /\n";
        assert_eq!(disk_percent(df), Some(88));
        assert_eq!(disk_percent("df: error"), None);
        assert_eq!(host_state(Some(84), None, &[]), ("ok", vec![]));
        assert_eq!(host_state(Some(88), Some(true), &[]).0, "attention");
        assert_eq!(host_state(Some(95), Some(true), &[]).0, "unwell");
        assert_eq!(host_state(None, Some(true), &[]).0, "unknown");
        let (state, reasons) = host_state(Some(88), Some(false), &[]);
        assert_eq!((state, reasons.len()), ("unwell", 2));
    }

    #[test]
    fn a_stopped_service_makes_the_server_unwell_and_is_named() {
        let (state, reasons) = host_state(Some(10), None, &["shop".to_string()]);
        assert_eq!(state, "unwell");
        assert_eq!(reasons, ["shop is stopped."]);
    }

    #[test]
    fn memory_in_use_is_what_is_not_available() {
        let text = "MemTotal:  1000 kB\nMemFree:  10 kB\nMemAvailable:  250 kB\n";
        assert_eq!(memory_percent(text), Some(75));
        assert_eq!(memory_percent("MemTotal: 1000 kB"), None);
    }
}
