//! `kepler-host SETTINGS`, the only program an SSH key of Kepler can start on a server:
//!
//! ```text
//! restrict,command="/usr/local/bin/kepler-host /etc/kepler-host.json" ssh-ed25519 AAAA...
//! ```

use std::path::PathBuf;
use std::process::ExitCode;

use kepler_host::{answer, Refused, Settings};

fn main() -> ExitCode {
    let Some(settings) = std::env::args_os().nth(1).map(PathBuf::from) else {
        eprintln!("usage: kepler-host SETTINGS, with the order in SSH_ORIGINAL_COMMAND");
        return ExitCode::from(2);
    };
    let said = std::env::var("SSH_ORIGINAL_COMMAND")
        .map_err(|_| Refused::UnknownOrder)
        .and_then(|line| answer(&line, &Settings::read(&settings)?));
    match said {
        Ok(answer) => print(&answer, ExitCode::SUCCESS),
        Err(refused) => print(&refused, ExitCode::from(3)),
    }
}

fn print(value: &impl serde::Serialize, code: ExitCode) -> ExitCode {
    match serde_json::to_string(value) {
        Ok(line) => {
            println!("{line}");
            code
        }
        Err(_) => ExitCode::FAILURE,
    }
}
