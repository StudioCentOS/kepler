//! The sessions of OpenCode, in its SQLite file. They are read with the `sqlite3` program, which opens the file only to
//! read and lets the other program go on writing.

use std::process::Command;

use chrono::DateTime;
use serde::Deserialize;

use crate::{
    address,
    claude::{commit_in, messages, sent},
    digest,
    scan::{Fresh, Maker},
    shell, Kind,
};

#[derive(Deserialize)]
struct Row {
    /// `user`, `idle` or `tool`.
    kind: String,
    id: String,
    session: String,
    folder: Option<String>,
    changed: i64,
    at: i64,
    child: i64,
    words: Option<String>,
    tool: Option<String>,
    failed: i64,
    output: Option<String>,
}

const ROWS: &str = "
WITH fresh AS (
  SELECT m.type AS kind, m.id, m.session_id, m.time_updated AS changed, m.time_created AS at,
         CASE m.type WHEN 'user' THEN json_extract(m.data, '$.text') END AS words,
         NULL AS tool, 0 AS failed, NULL AS output
  FROM session_message m WHERE m.type IN ('user', 'idle') AND m.time_updated >= :since
  UNION ALL
  SELECT 'tool', p.message_id || ' ' || p.ordinal, p.session_id, p.time_updated, p.time_created,
         json_extract(p.data, '$.state.input.command'), json_extract(p.data, '$.name'),
         json_extract(p.data, '$.state.status') = 'error',
         substr(json_extract(p.data, '$.state.content[0].text'), -4000)
  FROM session_part p WHERE p.type = 'tool' AND p.time_updated >= :since
    AND json_extract(p.data, '$.state.status') IN ('completed', 'error')
    AND (json_extract(p.data, '$.state.status') = 'error' OR p.data LIKE '%hc send %' OR p.data LIKE '%commit%')
)
SELECT f.kind, f.id, f.session_id AS session, s.directory AS folder, f.changed, f.at,
       s.parent_id IS NOT NULL AS child, f.words, f.tool, f.failed, f.output
FROM fresh f JOIN session_v2 s ON s.id = f.session_id ORDER BY f.at, f.id;";

pub(crate) fn read(maker: &Maker, fresh: &mut Fresh) {
    let file = maker.home.join(".local/share/opencode/opencode.db");
    if !file.is_file() {
        return;
    }
    let since = fresh.cursors.rows;
    let told = Command::new("sqlite3")
        .args(["-readonly", "-json", "-cmd", ".timeout 5000", "-cmd"])
        .arg(format!(".parameter set :since {since}"))
        .arg(&file)
        .arg(ROWS)
        .output();
    let rows = match told {
        Ok(told) if told.status.success() && told.stdout.is_empty() => Vec::new(),
        Ok(told) if told.status.success() => {
            match serde_json::from_slice::<Vec<Row>>(&told.stdout) {
                Ok(rows) => rows,
                Err(_) => {
                    return fresh
                        .problems
                        .push("OpenCode: a shape that is not known".into())
                }
            }
        }
        // Its own words may quote what it read.
        Ok(_) => {
            return fresh
                .problems
                .push("OpenCode: its file was not read".into())
        }
        Err(_) => return fresh.problems.push("OpenCode: sqlite3 is not here".into()),
    };
    for row in rows {
        take(maker, fresh, row);
    }
}

fn take(maker: &Maker, fresh: &mut Fresh, row: Row) {
    // What changes in the same millisecond comes again at the next reading, with the same id.
    fresh.cursors.rows = fresh.cursors.rows.max(row.changed);
    let Some(at) = DateTime::from_timestamp_millis(row.at) else {
        return;
    };
    let folder = row.folder.unwrap_or_default();
    if !maker.allows(&folder) {
        fresh.closed.insert(row.session.clone());
    }
    let event = |part: &str, kind| {
        let id = digest(&[&row.id, part]);
        maker.event(id, at, kind, (&row.session, &folder))
    };
    let words = row.words.unwrap_or_default();
    match row.kind.as_str() {
        "user" => {
            let before = fresh.cursors.asked.insert(row.session.clone(), row.at);
            // A session with a parent is asked by the parent.
            for (part, (from, said)) in messages(&words).into_iter().enumerate() {
                let kind = match from {
                    Some(_) => Kind::Received,
                    None if row.child != 0 => continue,
                    None => Kind::Prompt,
                };
                let mut event = event(&format!("words {part}"), kind);
                event.first = before.is_none();
                event.from = from.map(|from| address(maker.machine, &from));
                maker.say(&mut event, &folder, &said);
                fresh.events.push(event);
            }
        }
        "idle" => {
            let asked = fresh.cursors.asked.get(&row.session);
            let mut event = event("turn", Kind::Turn);
            event.seconds = asked.and_then(|asked| u64::try_from((row.at - asked) / 1000).ok());
            fresh.events.push(event);
        }
        _ if row.failed != 0 => {
            let mut event = event("error", Kind::ToolError);
            event.what = row.tool;
            fresh.events.push(event);
        }
        _ => {
            if shell::commits(&words) {
                let mut event = event("commit", Kind::Commit);
                event.what = commit_in(&row.output.unwrap_or_default());
                fresh.events.push(event);
            }
            for (index, send) in shell::sends(&words).into_iter().enumerate() {
                let mut event = event(&format!("send {index}"), Kind::Sent);
                sent(maker, &mut event, &folder, send);
                fresh.events.push(event);
            }
        }
    }
}
