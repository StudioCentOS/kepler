//! `kepler-voice run` is the service. Every other command talks to it, or acts on the screen.

use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;

use kepler_voice::config::Config;
use kepler_voice::hands;

#[cfg(feature = "engines")]
mod service;

const HELP: &str = "kepler-voice run                 the service
kepler-voice tap                 start listening, or stop what is going on
kepler-voice ask TEXT            a request without the microphone
kepler-voice yes | no            answer its question
kepler-voice stop                silence it and stop the work
kepler-voice mute | unmute       close or open the microphone
kepler-voice status              what it is doing, as JSON
kepler-voice watch               the same, a line at every change
kepler-voice settings FILE       join FILE to the settings: secrets and money are only added to, the rest is replaced
kepler-voice autonomy ask|auto   what runs without a yes, from the next start
kepler-voice hands ACTION        see the screen, use the mouse and the keyboard
kepler-voice try FILE.f32        recognise a sound file (16 kHz, 32-bit float)
kepler-voice say TEXT OUT.f32    write the voice to a file (24 kHz, 32-bit float)";

fn folder() -> Result<PathBuf, String> {
    std::env::var_os("XDG_RUNTIME_DIR")
        .map(|d| PathBuf::from(d).join("kepler-voice"))
        .ok_or_else(|| "XDG_RUNTIME_DIR is not set".into())
}

fn tell_service(line: &str) -> Result<String, String> {
    let mut socket = UnixStream::connect(folder()?.join("socket"))
        .map_err(|_| "the service is not running: kepler-voice run")?;
    let mut answer = String::new();
    writeln!(socket, "{line}")
        .and_then(|()| socket.shutdown(std::net::Shutdown::Write))
        .and_then(|()| socket.read_to_string(&mut answer))
        .map_err(|e| e.to_string())?;
    Ok(answer.trim().to_string())
}

/// The buttons of a question are for the owner: no click while one is open.
fn question_is_open() -> bool {
    let state = tell_service("status").ok();
    let state = state.and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok());
    state.is_some_and(|s| s["phase"] == "asking")
}

/// Prints the state at every change, until the service ends.
fn watch() -> Result<String, String> {
    let mut socket =
        UnixStream::connect(folder()?.join("socket")).map_err(|_| "the service is not running")?;
    writeln!(socket, "watch").map_err(|e| e.to_string())?;
    for line in BufReader::new(socket).lines().map_while(Result::ok) {
        println!("{line}");
    }
    Err("the service ended".into())
}

fn command(words: &[String]) -> Result<String, String> {
    let rest = words.get(1..).unwrap_or_default();
    match words.first().map(String::as_str) {
        #[cfg(feature = "engines")]
        Some("run") => service::run(folder()?).map(|()| String::new()),
        #[cfg(feature = "engines")]
        Some("try") if rest.len() == 1 => service::try_file(&rest[0]),
        #[cfg(feature = "engines")]
        Some("say") if rest.len() == 2 => service::say_to_file(&rest[0], &rest[1]),
        #[cfg(not(feature = "engines"))]
        Some("run" | "try" | "say") => Err(
            "this build has no speech models: cargo build -p kepler-voice --features vulkan".into(),
        ),
        Some("hands") if question_is_open() => Err("a question to the owner is open".into()),
        Some("hands") => hands::act(hands::parse(rest)?).map(|v| v.to_string()),
        Some("settings") if rest.len() == 1 => std::fs::read_to_string(&rest[0])
            .map_err(|e| format!("{}: {e}", rest[0]))
            .and_then(|new| Config::change(&new)),
        Some("autonomy") if matches!(rest, [one] if one == "ask" || one == "auto") => {
            Config::change(&format!(r#"{{"autonomy":"{}"}}"#, rest[0])).map(|_| {
                format!(
                    "autonomy: {}. Restart: systemctl --user restart kepler-voice",
                    rest[0]
                )
            })
        }
        Some("watch") => watch(),
        Some("ask") if !rest.is_empty() => {
            tell_service(&format!("ask {}", rest.join(" ").replace('\n', " ")))
        }
        Some(word @ ("tap" | "yes" | "no" | "stop" | "mute" | "unmute" | "status"))
            if rest.is_empty() =>
        {
            tell_service(word)
        }
        _ => Err(HELP.into()),
    }
}

fn main() {
    let words: Vec<String> = std::env::args().skip(1).collect();
    let code = match command(&words) {
        Ok(answer) => {
            if !answer.is_empty() {
                println!("{answer}");
            }
            0
        }
        Err(problem) => {
            eprintln!("{problem}");
            1
        }
    };
    let _ = std::io::stdout().flush();
    // SAFETY: nothing is left to clean up. An ordinary exit unloads the NVIDIA driver while its own threads still
    // prepare shaders, and the process dies with a segmentation fault after its work was done.
    unsafe { libc::_exit(code) }
}
