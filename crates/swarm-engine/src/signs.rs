//! Whether a worker is waiting for its model.
//!
//! OpenCode prints a part of the answer when it is complete. A model that writes one long part prints
//! nothing for minutes, and the silence watchdog took it for a dead one. What comes from the network does
//! not tell the two apart, because tool servers talk all the time. The pieces of the answer do not either:
//! some providers hold the call of a tool until it is complete (measured on 2026-12-23: a file of 24,000
//! characters, 64 seconds without a word). What OpenCode does know is whether a request is open, and it
//! tells its plugins, so a worker gets a small one that writes it in a file.

use std::collections::BTreeMap;
use std::io;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{json, Map, Value};
use uuid::Uuid;

const SETTINGS: &str = "OPENCODE_CONFIG_CONTENT";
const FILE: &str = "KEPLER_SIGNS_FILE";
const PLUGIN: &str = include_str!("signs.js");

/// How long one request to a model may last without anything printed. A provider that died and a model that
/// repeats itself look the same as one that is writing a long file, until here.
const REQUEST_LIMIT: Duration = Duration::from_secs(600);

/// What the plugin wrote last.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Request {
    pub open: bool,
    /// How long ago it opened or closed.
    pub since: Duration,
}

/// The folder with the plugin and the file it writes. Dropping it removes the folder.
#[derive(Debug)]
pub(crate) struct Signs {
    folder: PathBuf,
}

impl Signs {
    /// Adds the plugin to the settings the worker already has. `None` when they are not a JSON object: the
    /// worker then starts as it would have, and only what it prints counts.
    pub(crate) fn listen(env: &mut BTreeMap<String, String>) -> io::Result<Option<Self>> {
        let settings = env
            .get(SETTINGS)
            .cloned()
            .or_else(|| std::env::var(SETTINGS).ok())
            .filter(|text| !text.trim().is_empty())
            .unwrap_or_else(|| "{}".to_string());
        let folder = std::env::temp_dir().join(format!("kepler-signs-{}", Uuid::new_v4().simple()));
        let Some(settings) = with_plugin(&settings, &folder.display().to_string()) else {
            return Ok(None);
        };
        std::fs::DirBuilder::new().mode(0o700).create(&folder)?;
        let signs = Self { folder };
        std::fs::write(signs.folder.join("index.js"), PLUGIN)?;
        env.insert(SETTINGS.to_string(), settings);
        env.insert(FILE.to_string(), signs.file().display().to_string());
        Ok(Some(signs))
    }

    pub(crate) fn folder(&self) -> &Path {
        &self.folder
    }

    fn file(&self) -> PathBuf {
        self.folder.join("last")
    }

    /// `None` until OpenCode started the work, and for a version of it that does not load the plugin.
    pub(crate) fn request(&self) -> Option<Request> {
        let written = std::fs::metadata(self.file()).ok()?.modified().ok()?;
        let state = std::fs::read_to_string(self.file()).ok()?;
        Some(Request {
            // Read while it is being written it is empty: a change, and the next look finds it whole.
            open: state.trim() != "closed",
            // A clock set back in the meantime reads as a change made now.
            since: written.elapsed().unwrap_or_default(),
        })
    }
}

impl Drop for Signs {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

fn with_plugin(settings: &str, plugin: &str) -> Option<String> {
    let mut settings: Map<String, Value> = serde_json::from_str(settings).ok()?;
    settings
        .entry("plugins")
        .or_insert_with(|| json!([]))
        .as_array_mut()?
        .push(json!(plugin));
    serde_json::to_string(&settings).ok()
}

/// Whether a worker is silent, `printed` after its last line. The time starts again when a request opens or
/// closes: at the end of a long one the last line is old, and the tool it asked for has yet to run.
pub(crate) fn is_silent(printed: Duration, request: Option<Request>, budget: Duration) -> bool {
    match request {
        None => printed >= budget,
        Some(Request { open, since }) => {
            let limit = if open {
                REQUEST_LIMIT.max(budget)
            } else {
                budget
            };
            printed.min(since) >= limit
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_open_request_has_ten_minutes_and_everything_else_the_budget() {
        let silent = |printed, request: Option<(bool, u64)>| {
            let request = request.map(|(open, since)| Request {
                open,
                since: Duration::from_secs(since),
            });
            is_silent(
                Duration::from_secs(printed),
                request,
                Duration::from_secs(120),
            )
        };
        assert!(!silent(119, None));
        assert!(silent(120, None));
        // A file of 48,000 characters that arrives all at once.
        assert!(!silent(130, Some((true, 130))));
        assert!(!silent(599, Some((true, 599))));
        assert!(silent(600, Some((true, 600))));
        // It has just arrived: the tool has its own time.
        assert!(!silent(130, Some((false, 0))));
        assert!(silent(250, Some((false, 120))));
    }

    #[test]
    fn the_plugin_goes_beside_what_the_worker_has() {
        let mut env = BTreeMap::from([(
            SETTINGS.to_string(),
            r#"{"mcp":{"a":1},"plugins":["mine"]}"#.to_string(),
        )]);
        let signs = Signs::listen(&mut env).expect("written").expect("json");
        let folder = signs.folder.clone();
        let settings: Value = serde_json::from_str(&env[SETTINGS]).expect("settings");
        assert_eq!(settings["mcp"]["a"], 1);
        assert_eq!(settings["plugins"], json!(["mine", folder]));
        assert!(folder.join("index.js").is_file());
        assert_eq!(signs.request(), None);
        for (state, open) in [("open", true), ("closed", false)] {
            std::fs::write(&env[FILE], state).expect("written");
            let request = signs.request().expect("a state");
            assert_eq!(request.open, open);
            assert!(request.since < Duration::from_secs(5));
        }
        drop(signs);
        assert!(!folder.exists());

        let mut broken = BTreeMap::from([(SETTINGS.to_string(), "{ // mine".to_string())]);
        assert!(Signs::listen(&mut broken).expect("nothing").is_none());
        assert_eq!(broken[SETTINGS], "{ // mine");
    }
}
