//! `kepler-desktop-control [--esegui] [--conferma] <sentence>`
//!
//! Without `--esegui` it only says what it would run. Exit codes: 0 done, 1 the command failed,
//! 2 not a direct command (ask the planner), 3 confirmation needed.

use std::process::{Command, ExitCode};

fn main() -> ExitCode {
    let mut run = false;
    let mut confirmed = false;
    let mut words = Vec::new();
    for arg in std::env::args().skip(1) {
        match arg.as_str() {
            "--esegui" if words.is_empty() => run = true,
            "--conferma" if words.is_empty() => confirmed = true,
            _ => words.push(arg),
        }
    }
    let Some(action) = kepler_desktop_control::parse(&words.join(" ")) else {
        eprintln!("non e' un comando diretto");
        return ExitCode::from(2);
    };
    let command = action.command();
    if !run {
        println!("{command:?}");
        return ExitCode::SUCCESS;
    }
    if action.needs_confirmation() && !confirmed {
        eprintln!("serve conferma: ripeti con --conferma");
        return ExitCode::from(3);
    }
    match Command::new(&command[0]).args(&command[1..]).status() {
        Ok(status) if status.success() => ExitCode::SUCCESS,
        Ok(_) | Err(_) => {
            eprintln!("comando non riuscito: {}", command[0]);
            ExitCode::FAILURE
        }
    }
}
