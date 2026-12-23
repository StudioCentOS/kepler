//! The signs of life of a model that is writing.
//!
//! OpenCode prints a part of the answer when it is complete. A model that writes one long part prints
//! nothing for minutes, and the silence watchdog took it for a dead one. What comes from the network does
//! not tell the two apart, because tool servers talk all the time. OpenCode does know: it announces every
//! piece of the answer to its plugins, so a worker gets a small one that marks a file.
//!
//! One case stays dark: some providers hold the call of a tool until it is complete, and no piece of it
//! exists before. Measured on 2026-12-23, a file of 24,000 characters was 64 seconds without a word, so the
//! usual two minutes are enough for one twice as long.

use std::collections::BTreeMap;
use std::io;
use std::os::unix::fs::DirBuilderExt;
use std::path::PathBuf;
use std::time::Duration;

use serde_json::{json, Map, Value};
use uuid::Uuid;

const SETTINGS: &str = "OPENCODE_CONFIG_CONTENT";
const FILE: &str = "KEPLER_SIGNS_FILE";
const PLUGIN: &str = include_str!("signs.js");

/// How long a model may write without completing a part. One that repeats itself never completes any.
const WRITING_LIMIT: Duration = Duration::from_secs(600);

/// The folder with the plugin and the file it marks. Dropping it removes the folder.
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

    fn file(&self) -> PathBuf {
        self.folder.join("last")
    }

    /// How long ago the model wrote its last piece. `None` before the first one.
    pub(crate) fn since_last(&self) -> Option<Duration> {
        let written = std::fs::metadata(self.file()).ok()?.modified().ok()?;
        // A clock set back in the meantime reads as a sign given now.
        Some(written.elapsed().unwrap_or_default())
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

/// Whether a worker is silent: `printed` ago it printed its last line, `wrote` ago the model wrote its last
/// piece.
pub(crate) fn is_silent(printed: Duration, wrote: Option<Duration>, budget: Duration) -> bool {
    printed >= budget
        && (printed >= WRITING_LIMIT.max(budget) || wrote.is_none_or(|ago| ago >= budget))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_model_that_writes_is_not_silent_until_the_limit() {
        let (s, budget) = (Duration::from_secs, Duration::from_secs(120));
        assert!(!is_silent(s(119), None, budget));
        assert!(is_silent(s(120), None, budget));
        assert!(!is_silent(s(300), Some(s(1)), budget));
        assert!(is_silent(s(300), Some(s(120)), budget));
        assert!(is_silent(s(600), Some(s(1)), budget));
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
        assert_eq!(signs.since_last(), None);
        std::fs::write(&env[FILE], "1").expect("marked");
        assert!(signs.since_last().expect("a sign") < Duration::from_secs(5));
        drop(signs);
        assert!(!folder.exists());

        let mut broken = BTreeMap::from([(SETTINGS.to_string(), "{ // mine".to_string())]);
        assert!(Signs::listen(&mut broken).expect("nothing").is_none());
        assert_eq!(broken[SETTINGS], "{ // mine");
    }
}
