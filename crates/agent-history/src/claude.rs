//! The transcripts of Claude Code: a file of JSON lines for each session, under `.claude/projects`.
//!
//! A message that arrives while the agent works is on several records: the queue, an attachment, and copies of what was
//! asked to the model. Only the record that gave it to the agent counts: a `user` one, or the attachment.

use std::{
    collections::{BTreeSet, HashMap},
    fs::File,
    io::{BufRead, BufReader, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::LazyLock,
};

use chrono::{DateTime, Utc};
use regex::{bytes, Regex};
use serde_json::Value;

use crate::{
    address, digest,
    scan::{FileCursor, Fresh, Maker},
    shell, Event, Kind,
};

/// A line without one of these says nothing here, and most of the bytes are in such lines.
static WORTH: LazyLock<bytes::Regex> = LazyLock::new(|| {
    bytes::Regex::new(
        r#""tool_use"|"tool_result"|"promptSource"|"queued_command"|"turn_duration"|<hc from="#,
    )
    .expect("fixed")
});
static FOLDER: LazyLock<bytes::Regex> =
    LazyLock::new(|| bytes::Regex::new(r#""cwd":"((?:[^"\\]|\\.)*)""#).expect("fixed"));
static TAG: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"^\s*<hc from="([^"\s]{1,80})[^"]*"[^>]*>"#).expect("fixed"));
static PASTED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"</?pasted_content[^>]*>").expect("fixed"));
static COMMIT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^\[[^\]\n]+ ([0-9a-f]{7,40})\] |^\s*[0-9a-f]{7,40}\.\.([0-9a-f]{7,40})\s")
        .expect("fixed")
});

pub(crate) fn read(maker: &Maker, fresh: &mut Fresh) {
    let mut files = Vec::new();
    let root = maker.home.join(".claude/projects");
    if root.is_dir() {
        gather(&root, &mut files, &mut fresh.problems);
    }
    files.sort();
    for path in files {
        let name = path.strip_prefix(&root).unwrap_or(&path);
        let name = name.to_string_lossy().into_owned();
        let cursor = fresh.cursors.files.remove(&name).unwrap_or_default();
        let mut reading = Reading {
            maker,
            cursor,
            events: Vec::new(),
            closed: &mut fresh.closed,
            seen: HashMap::new(),
        };
        if let Err(error) = reading.file(&path) {
            fresh
                .problems
                .push(format!("a transcript: {}", error.kind()));
        }
        fresh.events.append(&mut reading.events);
        fresh.cursors.files.insert(name, reading.cursor);
    }
    terminals(maker, fresh);
}

fn gather(folder: &Path, files: &mut Vec<PathBuf>, problems: &mut Vec<String>) {
    let entries = match std::fs::read_dir(folder) {
        Ok(entries) => entries,
        Err(error) => return problems.push(format!("a folder of transcripts: {}", error.kind())),
    };
    for entry in entries.flatten() {
        let path = entry.path();
        // A link could lead out of the folder, or around in it.
        match entry.file_type() {
            Ok(kind) if kind.is_dir() => gather(&path, files, problems),
            Ok(kind) if kind.is_file() && path.extension().is_some_and(|e| e == "jsonl") => {
                files.push(path);
            }
            _ => {}
        }
    }
}

/// Which terminal each running session is in: the program writes its process, and the process knows its terminal.
fn terminals(maker: &Maker, fresh: &mut Fresh) {
    let Ok(entries) = std::fs::read_dir(maker.home.join(".claude/sessions")) else {
        return;
    };
    for entry in entries.flatten() {
        if entry.path().extension().is_none_or(|kind| kind != "json") {
            continue;
        }
        let text = std::fs::read(entry.path()).unwrap_or_default();
        let Ok(told) = serde_json::from_slice::<Value>(&text) else {
            continue;
        };
        let (Some(pid), Some(session)) = (told["pid"].as_u64(), told["sessionId"].as_str()) else {
            continue;
        };
        let process = PathBuf::from(format!("/proc/{pid}"));
        // The number of a process that ended may be of another one now.
        let named = std::fs::read_to_string(process.join("comm")).unwrap_or_default();
        if named.trim() != "claude" {
            continue;
        }
        let around = std::fs::read(process.join("environ")).unwrap_or_default();
        let terminal = around
            .split(|byte| *byte == 0)
            .find_map(|pair| pair.strip_prefix(b"HC_TERMINAL_ID="))
            .map(|id| String::from_utf8_lossy(id).into_owned());
        if let Some(terminal) = terminal {
            let from = address(maker.machine, &terminal);
            let id = digest(&["terminal", session, &from]);
            let folder = told["cwd"].as_str().unwrap_or_default();
            let mut event = maker.event(id, Utc::now(), Kind::Terminal, (session, folder));
            event.from = Some(from);
            fresh.events.push(event);
        }
    }
}

struct Reading<'a> {
    maker: &'a Maker<'a>,
    cursor: FileCursor,
    events: Vec<Event>,
    closed: &'a mut BTreeSet<String>,
    /// The folders of this file, and whether their words may be kept.
    seen: HashMap<Vec<u8>, ()>,
}

impl Reading<'_> {
    fn file(&mut self, path: &Path) -> std::io::Result<()> {
        let mut file = File::open(path)?;
        let size = file.metadata()?.len();
        if size < self.cursor.at {
            // Written again from the start. What was read has the same ids, so nothing counts twice.
            self.cursor = FileCursor::default();
        }
        if size == self.cursor.at {
            return Ok(());
        }
        file.seek(SeekFrom::Start(self.cursor.at))?;
        let mut lines = BufReader::with_capacity(1 << 20, file);
        let mut line = Vec::new();
        loop {
            line.clear();
            let read = lines.read_until(b'\n', &mut line)?;
            // A line without its end is still being written: the next reading takes it whole.
            if read == 0 || line.last() != Some(&b'\n') {
                return Ok(());
            }
            self.cursor.at += read as u64;
            self.line(&line);
        }
    }

    fn line(&mut self, line: &[u8]) {
        let moved = FOLDER.captures_iter(line).any(|found| {
            let folder = &found[1];
            !self.seen.contains_key(folder) && self.seen.insert(folder.to_vec(), ()).is_none()
        });
        if !moved && !WORTH.is_match(line) {
            return;
        }
        let Ok(record) = serde_json::from_slice::<Value>(line) else {
            return;
        };
        let text = |name: &str| record[name].as_str().unwrap_or_default();
        let session = text("sessionId");
        if let Some(folder) = record["cwd"].as_str() {
            self.cursor.folder = folder.to_string();
            if !self.maker.allows(folder) {
                self.closed.insert(session.to_string());
            }
        }
        let Ok(at) = text("timestamp").parse::<DateTime<Utc>>() else {
            return;
        };
        let whole = Record {
            session,
            at,
            uuid: text("uuid"),
            side: record["isSidechain"] == true,
        };
        match text("type") {
            "assistant" => self.calls(&whole, &record["message"]["content"]),
            "user" => self.user(&whole, &record),
            "attachment" => {
                let queued = &record["attachment"];
                if queued["type"] == "queued_command"
                    && queued["commandMode"] == "prompt"
                    && queued["isMeta"] != true
                    && !whole.side
                {
                    // The same message is a `user` record in some versions, under this id.
                    let id = queued["source_uuid"].as_str().unwrap_or(whole.uuid);
                    self.words(&whole, id, &joined(&queued["prompt"]));
                }
            }
            "system" if record["subtype"] == "turn_duration" => {
                let mut event = self.event(&whole, "turn", Kind::Turn);
                event.seconds = record["durationMs"].as_u64().map(|ms| ms / 1000);
                self.events.push(event);
            }
            _ => {}
        }
    }

    fn event(&self, record: &Record, part: &str, kind: Kind) -> Event {
        // A session that goes on from another one copies its records: without the session in it, the id is the same.
        let id = digest(&[record.uuid, part]);
        let place = (record.session, self.cursor.folder.as_str());
        self.maker.event(id, record.at, kind, place)
    }

    fn calls(&mut self, record: &Record, content: &Value) {
        for call in content.as_array().into_iter().flatten() {
            let (Some(id), Some(tool)) = (call["id"].as_str(), call["name"].as_str()) else {
                continue;
            };
            self.cursor.tools.insert(id.to_string(), tool.to_string());
            let Some(command) = call["input"]["command"].as_str() else {
                continue;
            };
            if shell::commits(command) {
                self.cursor.commits.insert(id.to_string());
            }
            for (index, send) in shell::sends(command).into_iter().enumerate() {
                let part = format!("{id} {index}");
                let mut event = self.event(record, &part, Kind::Sent);
                sent(self.maker, &mut event, &self.cursor.folder, send);
                self.events.push(event);
            }
        }
    }

    fn user(&mut self, record: &Record, whole: &Value) {
        let content = &whole["message"]["content"];
        for result in content.as_array().into_iter().flatten() {
            let Some(id) = result["tool_use_id"].as_str() else {
                continue;
            };
            let tool = self.cursor.tools.remove(id);
            let commit = self.cursor.commits.remove(id);
            if result["is_error"] == true {
                let mut event = self.event(record, id, Kind::ToolError);
                event.what = tool;
                self.events.push(event);
            } else if commit {
                let mut event = self.event(record, id, Kind::Commit);
                event.what = commit_in(&joined(&result["content"]));
                self.events.push(event);
            }
        }
        let typed = whole["promptSource"].as_str();
        let typed = matches!(
            typed,
            Some("typed" | "queued" | "suggestion_accepted" | "sdk")
        );
        let words = joined(content);
        if record.side || whole["isMeta"] == true || whole["isCompactSummary"] == true {
            return;
        }
        if typed || (content.is_string() && TAG.is_match(&PASTED.replace_all(&words, ""))) {
            self.words(record, record.uuid, &words);
        }
    }

    fn words(&mut self, record: &Record, id: &str, words: &str) {
        let first = !std::mem::replace(&mut self.cursor.begun, true);
        let record = Record {
            uuid: id,
            ..*record
        };
        let folder = self.cursor.folder.clone();
        for (part, (from, said)) in messages(words).into_iter().enumerate() {
            let kind = match from {
                Some(_) => Kind::Received,
                None => Kind::Prompt,
            };
            let mut event = self.event(&record, &format!("words {part}"), kind);
            event.first = first;
            event.from = from.map(|from| address(self.maker.machine, &from));
            self.maker.say(&mut event, &folder, &said);
            self.events.push(event);
        }
    }
}

#[derive(Clone, Copy)]
struct Record<'a> {
    session: &'a str,
    uuid: &'a str,
    at: DateTime<Utc>,
    side: bool,
}

pub(crate) fn sent(maker: &Maker, event: &mut Event, folder: &str, send: shell::Send) {
    let machine = send.via.as_deref().unwrap_or(maker.machine);
    event.to = send.to.map(|to| address(machine, &to));
    if let Some(words) = send.text {
        maker.say(event, folder, &words);
    }
}

pub(crate) fn commit_in(output: &str) -> Option<String> {
    let found = COMMIT.captures_iter(output).last()?;
    let commit = found.get(1).or_else(|| found.get(2))?;
    Some(commit.as_str().to_string())
}

fn joined(content: &Value) -> String {
    match content {
        Value::String(text) => text.clone(),
        Value::Array(parts) => {
            let parts = parts.iter().filter(|part| part["type"] == "text");
            let parts: Vec<&str> = parts.filter_map(|part| part["text"].as_str()).collect();
            parts.join("\n")
        }
        _ => String::new(),
    }
}

/// What a session was told, each with the terminal it came from. Notes of the program itself are nobody's words.
pub(crate) fn messages(words: &str) -> Vec<(Option<String>, String)> {
    let words = PASTED.replace_all(words, "");
    let mut rest = words.trim();
    let mut found = Vec::new();
    while let Some(tag) = TAG.captures(rest) {
        let body = &rest[tag[0].len()..];
        // The end is the last one before another message begins: the words may quote a tag.
        let ends = body.match_indices("</hc>").map(|(at, _)| at);
        let ends = ends.filter(|at| {
            let after = body[at + 5..].trim_start();
            after.is_empty() || TAG.is_match(after)
        });
        let end = ends
            .min()
            .or_else(|| body.rfind("</hc>"))
            .unwrap_or(body.len());
        found.push((Some(tag[1].to_string()), body[..end].trim().to_string()));
        rest = body.get(end + 5..).unwrap_or_default().trim();
    }
    const NOTES: [&str; 5] = [
        "<",
        "[Request interrupted",
        "This session is being continued",
        "Base directory for this skill",
        "Caveat:",
    ];
    if !rest.is_empty() && !NOTES.iter().any(|note| rest.starts_with(note)) {
        found.push((None, rest.to_string()));
    }
    found
}
