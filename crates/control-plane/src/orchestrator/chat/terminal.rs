//! The coding CLIs the Orchestrator opens, reads and answers for the owner. They run in the terminals of
//! Kepler, so the owner sees the same screen in the Terminal panel and can type in it.

use std::time::Duration;

use axum::{
    extract::{Path, State},
    http::HeaderMap,
    Json,
};
use uuid::Uuid;

use super::actions::{check, project_by_name};
use crate::api::auth::require_auth;
use crate::state::AppState;
use crate::workspace::{self, CreatePtyPayload, PtyInfo, PtyInputPayload, PtyScreen};

const COLS: usize = 120;
const ROWS: usize = 36;
/// How long a CLI may take to show its first screen.
const START_LIMIT: Duration = Duration::from_secs(20);
/// A CLI at work moves something on its screen all the time; one that waits is still.
const STILL: Duration = Duration::from_millis(1500);
const SHOWN_LINES: usize = 24;

/// The program behind the name the model gives, and the words that start it with a first request.
fn command(cli: &str, prompt: Option<&str>) -> Option<String> {
    let name = cli.trim().to_lowercase();
    let (program, option) = match name.as_str() {
        "claude-code" | "claude" => ("claude", ""),
        "codex-cli" | "codex" => ("codex", ""),
        "gemini-cli" | "gemini" => ("gemini", "-i "),
        "antigravity" | "antigravity-cli" | "agy" => ("agy", "-i "),
        "opencode" | "opencode-cli" => ("opencode", "--prompt "),
        "cursor-agent" | "cursor" => ("cursor-agent", ""),
        "copilot" | "copilot-cli" => ("copilot", "-i "),
        "qwen" | "qwen-code" => ("qwen", "-i "),
        _ => return None,
    };
    let prompt = prompt.map(one_line).filter(|text| !text.is_empty());
    Some(match prompt {
        Some(text) => format!("{program} {option}'{}'", text.replace('\'', "'\\''")),
        None => program.to_string(),
    })
}

/// Text as a person types it: no key but the letters, so it cannot close a program or start another.
fn one_line(text: &str) -> String {
    let spaced: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    spaced.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn key_bytes(key: &str) -> Option<&'static str> {
    Some(match key.trim().to_lowercase().as_str() {
        "enter" => "\r",
        "esc" | "escape" => "\x1b",
        "up" => "\x1b[A",
        "down" => "\x1b[B",
        "tab" => "\t",
        "space" => " ",
        "y" => "y",
        "n" => "n",
        "ctrl+c" => "\x03",
        _ => return None,
    })
}

pub async fn start(
    state: &AppState,
    headers: &HeaderMap,
    organization_id: Uuid,
    cli: &str,
    project: &str,
    prompt: Option<&str>,
) -> Result<String, String> {
    let line =
        command(cli, prompt).ok_or_else(|| format!("Kepler does not know the CLI {cli}."))?;
    let project_id = project_by_name(state, organization_id, project).await?;
    let response = workspace::create_pty_session(
        State(state.clone()),
        headers.clone(),
        Json(CreatePtyPayload {
            project_id: Some(project_id.to_string()),
            cols: Some(COLS as f64),
            rows: Some(ROWS as f64),
        }),
    )
    .await;
    let opened = check(response).await?;
    let id: Uuid = serde_json::from_value(opened["session"]["id"].clone())
        .map_err(|error| error.to_string())?;
    type_in(state, headers, id, &format!("{line}\r")).await?;
    let started = tokio::time::Instant::now();
    loop {
        tokio::time::sleep(Duration::from_millis(400)).await;
        let screen = screen_of(state, headers, id).await?;
        let shown = !readable(&screen).is_empty();
        if screen.info.program.is_some() && shown && screen.quiet >= STILL {
            break;
        }
        // A shell with nothing in it again: the program is not here, or it ended at once.
        if !screen.info.running && screen.quiet >= STILL {
            let said = readable(&screen).join("\n");
            let _ = close(state, headers, id).await;
            return Err(format!("{cli} did not start.\n{said}"));
        }
        if started.elapsed() > START_LIMIT {
            break;
        }
    }
    Ok(format!(
        "Opened {cli} in {project}, in the Terminal panel. Terminal {}.",
        short(id)
    ))
}

pub async fn send(
    state: &AppState,
    headers: &HeaderMap,
    organization_id: Uuid,
    name: &str,
    text: &str,
) -> Result<String, String> {
    let terminal = with_agent(find(state, headers, organization_id, name).await?)?;
    type_in(state, headers, terminal.id, &one_line(text)).await?;
    // Read apart from the text, or a CLI takes the whole for a paste and waits.
    tokio::time::sleep(Duration::from_millis(200)).await;
    type_in(state, headers, terminal.id, "\r").await?;
    Ok(format!("Sent to {}.", title(&terminal)))
}

pub async fn press(
    state: &AppState,
    headers: &HeaderMap,
    organization_id: Uuid,
    name: &str,
    key: &str,
) -> Result<String, String> {
    let bytes = key_bytes(key).ok_or_else(|| format!("There is no key called {key}."))?;
    let terminal = with_agent(find(state, headers, organization_id, name).await?)?;
    type_in(state, headers, terminal.id, bytes).await?;
    Ok(format!("Pressed {key} in {}.", title(&terminal)))
}

pub async fn read(
    state: &AppState,
    headers: &HeaderMap,
    organization_id: Uuid,
    name: &str,
) -> Result<String, String> {
    let terminal = find(state, headers, organization_id, name).await?;
    let screen = screen_of(state, headers, terminal.id).await?;
    let doing = match (&screen.info.program, screen.quiet < STILL) {
        (None, _) => "has nothing running in it",
        (Some(_), true) => "is working",
        (Some(_), false) => "is waiting",
    };
    let lines = readable(&screen);
    let from = lines.len().saturating_sub(SHOWN_LINES);
    Ok(format!(
        "{} {doing}.\n{}",
        title(&screen.info),
        lines[from..].join("\n")
    ))
}

/// Waits until the program stops writing, for a minute at most. It starts to answer a moment after the
/// text arrives, so the first quiet does not count.
pub async fn settle(state: &AppState, headers: &HeaderMap, organization_id: Uuid, name: &str) {
    let Ok(terminal) = find(state, headers, organization_id, name).await else {
        return;
    };
    tokio::time::sleep(STILL * 2).await;
    for _ in 0..60 {
        match screen_of(state, headers, terminal.id).await {
            Ok(screen) if screen.quiet < STILL => tokio::time::sleep(STILL / 2).await,
            _ => return,
        }
    }
}

pub async fn stop(
    state: &AppState,
    headers: &HeaderMap,
    organization_id: Uuid,
    name: &str,
) -> Result<String, String> {
    let terminal = with_agent(find(state, headers, organization_id, name).await?)?;
    close(state, headers, terminal.id).await?;
    Ok(format!("Closed {}.", title(&terminal)))
}

fn short(id: Uuid) -> String {
    id.simple().to_string()[..8].to_string()
}

fn title(terminal: &PtyInfo) -> String {
    let program = terminal.program.as_deref().unwrap_or("The terminal");
    format!("{program} ({})", short(terminal.id))
}

/// The chat writes only to an agent. A plain shell runs what it is given, and what the model writes may
/// come from a page it read.
fn with_agent(terminal: PtyInfo) -> Result<PtyInfo, String> {
    let agent = terminal
        .program
        .as_deref()
        .is_some_and(crate::processes::is_agent);
    agent.then_some(terminal).ok_or_else(|| {
        "No coding agent runs in that terminal, so only you can use it, in the Terminal panel."
            .to_string()
    })
}

async fn type_in(
    state: &AppState,
    headers: &HeaderMap,
    id: Uuid,
    data: &str,
) -> Result<(), String> {
    let response = workspace::pty_input(
        State(state.clone()),
        headers.clone(),
        Path(id),
        Json(PtyInputPayload {
            data: Some(data.to_string()),
        }),
    )
    .await;
    check(response).await.map(|_| ())
}

async fn close(state: &AppState, headers: &HeaderMap, id: Uuid) -> Result<(), String> {
    let response = workspace::pty_close(State(state.clone()), headers.clone(), Path(id)).await;
    check(response).await.map(|_| ())
}

async fn screen_of(state: &AppState, headers: &HeaderMap, id: Uuid) -> Result<PtyScreen, String> {
    let context = require_auth(state, headers)
        .await
        .map_err(|_| "Sign in to read a terminal.".to_string())?;
    state
        .pty
        .screen(id, context.user.id, context.organization.id)
        .await
        .ok_or_else(|| "That terminal is closed.".to_string())
}

/// One of the owner's open terminals: by its id, by the project or the program in it, or the last one.
async fn find(
    state: &AppState,
    headers: &HeaderMap,
    organization_id: Uuid,
    name: &str,
) -> Result<PtyInfo, String> {
    let context = require_auth(state, headers)
        .await
        .map_err(|_| "Sign in to use a terminal.".to_string())?;
    let open = state
        .pty
        .list(context.user.id, context.organization.id)
        .await;
    let project = project_by_name(state, organization_id, name).await.ok();
    choose(open, name, project).ok_or_else(|| format!("No open terminal is called {name}."))
}

fn choose(open: Vec<PtyInfo>, name: &str, project: Option<Uuid>) -> Option<PtyInfo> {
    let wanted = name.trim().to_lowercase();
    let last = ["latest", "last", "current"].contains(&wanted.as_str());
    let program = command(&wanted, None);
    // The list is oldest first, and the newest is the one a person means.
    let mut found = open.into_iter().rev().filter(|terminal| {
        let id = terminal.id.simple().to_string();
        let agent = terminal.program.as_deref();
        (wanted.len() >= 8 && id.starts_with(&wanted.replace('-', "")))
            || (last && agent.is_some())
            || (project.is_some() && terminal.project_id == project)
            || (agent.is_some() && agent == program.as_deref())
    });
    let first = found.next()?;
    if first.program.is_some() {
        return Some(first);
    }
    // Before an empty shell, the terminal of the same project with something in it.
    found
        .find(|terminal| terminal.program.is_some())
        .or(Some(first))
}

/// The lines of the screen with words in them: borders and logos say nothing in a chat.
fn readable(screen: &PtyScreen) -> Vec<String> {
    draw(&screen.output, screen.rows.into(), screen.cols.into())
        .into_iter()
        .map(|line| {
            let kept: String = line
                .chars()
                .filter(|c| !('\u{2500}'..='\u{259f}').contains(c))
                .collect();
            kept.trim_end().to_string()
        })
        .filter(|line| line.chars().any(char::is_alphanumeric))
        .collect()
}

/// What a terminal shows after `output`: text, line ends and the movements of the cursor. Colours are
/// dropped. A program that draws the whole window cannot be read from its output in any other way.
fn draw(output: &str, rows: usize, cols: usize) -> Vec<String> {
    let mut cells = vec![vec![' '; cols]; rows];
    let (mut row, mut col) = (0usize, 0usize);
    let mut saved = (0, 0);
    let mut chars = output.chars().peekable();
    let feed = |cells: &mut Vec<Vec<char>>, row: &mut usize| {
        if *row + 1 < rows {
            *row += 1;
        } else {
            cells.remove(0);
            cells.push(vec![' '; cols]);
        }
    };
    while let Some(c) = chars.next() {
        match c {
            '\n' => feed(&mut cells, &mut row),
            '\r' => col = 0,
            '\u{8}' => col = col.saturating_sub(1),
            '\t' => col = (col / 8 * 8 + 8).min(cols - 1),
            '\u{1b}' => match chars.next() {
                Some('[') => {
                    let mut given = String::new();
                    let last = loop {
                        match chars.next() {
                            Some(end) if ('@'..='~').contains(&end) => break end,
                            Some(part) => given.push(part),
                            None => return lines(cells),
                        }
                    };
                    let number = |at: usize, missing: usize| {
                        let value = given.split(';').nth(at).and_then(|n| n.parse().ok());
                        value.filter(|n| *n > 0).unwrap_or(missing)
                    };
                    let erase = |cells: &mut Vec<Vec<char>>, from: usize, to: usize| {
                        for cell in from..to.min(rows * cols) {
                            cells[cell / cols][cell % cols] = ' ';
                        }
                    };
                    let here = row * cols + col.min(cols - 1);
                    match last {
                        'A' => row = row.saturating_sub(number(0, 1)),
                        'B' => row = (row + number(0, 1)).min(rows - 1),
                        'C' => col = (col + number(0, 1)).min(cols - 1),
                        'D' => col = col.saturating_sub(number(0, 1)),
                        'E' => (row, col) = ((row + number(0, 1)).min(rows - 1), 0),
                        'F' => (row, col) = (row.saturating_sub(number(0, 1)), 0),
                        'G' | '`' => col = number(0, 1).min(cols) - 1,
                        'd' => row = number(0, 1).min(rows) - 1,
                        'H' | 'f' => {
                            (row, col) = (number(0, 1).min(rows) - 1, number(1, 1).min(cols) - 1);
                        }
                        'J' => match given.as_str() {
                            "1" => erase(&mut cells, 0, here + 1),
                            "2" | "3" => erase(&mut cells, 0, rows * cols),
                            _ => erase(&mut cells, here, rows * cols),
                        },
                        'K' => match given.as_str() {
                            "1" => erase(&mut cells, row * cols, here + 1),
                            "2" => erase(&mut cells, row * cols, (row + 1) * cols),
                            _ => erase(&mut cells, here, (row + 1) * cols),
                        },
                        'X' => erase(&mut cells, here, here + number(0, 1)),
                        // The second screen, where a program draws its window.
                        'h' | 'l' if given == "?1049" || given == "?47" => {
                            erase(&mut cells, 0, rows * cols);
                            (row, col) = (0, 0);
                        }
                        's' => saved = (row, col),
                        'u' if given.is_empty() => (row, col) = saved,
                        _ => {}
                    }
                }
                // A title or a request to the terminal: up to its end mark.
                Some(']' | 'P' | '_' | '^' | 'X') => {
                    while let Some(part) = chars.next() {
                        if part == '\u{7}' || part == '\u{1b}' && chars.next_if_eq(&'\\').is_some()
                        {
                            break;
                        }
                    }
                }
                Some('(' | ')' | '#' | '%') => {
                    chars.next();
                }
                Some('7') => saved = (row, col),
                Some('8') => (row, col) = saved,
                _ => {}
            },
            c if c.is_control() => {}
            c => {
                if col >= cols {
                    col = 0;
                    feed(&mut cells, &mut row);
                }
                cells[row][col] = c;
                col += 1;
            }
        }
    }
    lines(cells)
}

fn lines(cells: Vec<Vec<char>>) -> Vec<String> {
    cells
        .into_iter()
        .map(|line| line.into_iter().collect::<String>().trim_end().to_string())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn terminal(program: Option<&str>, project: Option<Uuid>, minute: i64) -> PtyInfo {
        PtyInfo {
            id: Uuid::new_v4(),
            cwd_label: "shop".into(),
            mode: "pty".into(),
            created_at: chrono::DateTime::from_timestamp(minute * 60, 0).expect("time"),
            closed: false,
            project_id: project,
            running: program.is_some(),
            program: program.map(str::to_string),
        }
    }

    #[test]
    fn the_screen_is_what_a_person_sees_and_not_the_whole_output() {
        let output = "$ opencode\r\n\u{1b}[?1049h\u{1b}[2J\u{1b}[2;3H\u{1b}[31mAsk anything\u{1b}[0m\
                      \u{1b}]0;a title\u{7}\u{1b}[4;1HBuild  Big Pickle\u{1b}[4;1HPlan \u{1b}[4;24H\u{1b}[1K!";
        let shown = draw(output, 5, 40);
        assert_eq!(shown[1], "  Ask anything");
        assert_eq!(shown[3].trim(), "!");
        assert!(!shown.join("").contains("$ opencode"));
        assert_eq!(draw("a\r\nb\r\nc", 2, 4), ["b", "c"]);
        assert_eq!(draw("abcdef", 2, 4), ["abcd", "ef"]);
        assert_eq!(draw("half \u{1b}[3", 1, 10), ["half"]);
    }

    #[test]
    fn a_first_request_cannot_leave_its_quotes() {
        assert_eq!(command("claude-code", None).as_deref(), Some("claude"));
        assert_eq!(
            command("opencode", Some("fix it's\n; rm -rf x")).as_deref(),
            Some("opencode --prompt 'fix it'\\''s ; rm -rf x'")
        );
        assert_eq!(command("bash", None), None);
        assert_eq!(one_line("yes\u{3}\r\u{1b}[A go"), "yes [A go");
    }

    #[test]
    fn a_name_means_the_newest_terminal_with_an_agent() {
        let shop = Some(Uuid::new_v4());
        let old = terminal(Some("claude"), shop, 1);
        let new = terminal(Some("opencode"), shop, 2);
        let empty = terminal(None, shop, 3);
        let open = || vec![old.clone(), new.clone(), empty.clone()];
        let pick = |name: &str, project| choose(open(), name, project).map(|t| t.id);
        assert_eq!(pick("latest", None), Some(new.id));
        assert_eq!(pick("claude-code", None), Some(old.id));
        assert_eq!(pick("Shop", shop), Some(new.id));
        assert_eq!(pick(&short(empty.id), None), Some(empty.id));
        assert_eq!(pick("nothing", None), None);
    }

    #[test]
    fn the_chat_does_not_write_in_a_plain_shell() {
        assert!(with_agent(terminal(Some("opencode"), None, 1)).is_ok());
        assert!(with_agent(terminal(Some("vim"), None, 1)).is_err());
        assert!(with_agent(terminal(None, None, 1)).is_err());
    }
}
