//! The settings file, `~/.config/kepler/voice.json`. Every field has a default, and no secret belongs here.

use std::collections::BTreeMap;
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::Value;

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub language: String,
    /// How much runs without a yes. The owner sets it: `kepler-voice autonomy auto`.
    pub autonomy: Autonomy,
    /// Names that wake the assistant.
    pub names: Vec<String>,
    /// Folder of the models: `ear.bin`, `silero.onnx`, `kokoro-v1.0.onnx`, `voices/`,
    /// `libonnxruntime.so`, `libespeak-ng.so`, `espeak-ng-data/`.
    pub models: PathBuf,
    pub voice: String,
    /// A program that speaks in place of `voice`: a sentence on its input, raw 32-bit float audio at 24 kHz on
    /// its output. An empty sentence means "get ready". Without a program nothing said leaves this machine. The
    /// local voice speaks when it fails.
    pub voice_program: Vec<String>,
    /// The tools whose answers `voice_program` may say, by name or by server (`mcp__name`). After any other one
    /// the local voice speaks, until a new conversation.
    pub open_tools: Vec<String>,
    pub speed: f32,
    pub volume: f32,
    /// How long it keeps listening after an answer.
    pub follow_up_seconds: f32,
    /// How much silence ends a phrase.
    pub end_silence_seconds: f32,
    /// Names the recogniser should know: projects, people, products.
    pub vocabulary: String,
    /// Programs that write and read raw 32-bit float audio, one channel.
    pub microphone: Vec<String>,
    pub speaker: Vec<String>,
    /// "open <name>" runs the command.
    pub apps: BTreeMap<String, Vec<String>>,
    /// Commands of the owner that run without asking, word for word: `["/usr/bin/tool", "list"]`.
    pub safe: Vec<Vec<String>>,
    pub agent: Agent,
    /// Answers when the agent is not available: gets the request as its last argument, prints the answer.
    pub fallback: Vec<String>,
    /// Files that no tool call may name, by the start of their name. The file adds to these and to `money`: what is
    /// built in stays.
    pub secrets: Vec<String>,
    /// Words in the name of a server's tool that make it refused.
    pub money: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Autonomy {
    /// Only what is known to be safe runs without a yes.
    Ask,
    /// Also searching, opening pages, the mouse and the keyboard. See [`crate::gate::judge_in`].
    Auto,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Agent {
    pub command: String,
    pub model: String,
    pub effort: String,
    /// Its own folder. It writes there without asking, so nothing that runs by itself belongs in it.
    pub folder: PathBuf,
    /// Tool servers, in the `mcpServers` format.
    pub servers: Value,
    /// A file with what the owner wants the agent to know.
    pub instructions: Option<PathBuf>,
}

fn strings(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| (*s).to_string()).collect()
}

impl Default for Agent {
    fn default() -> Self {
        Self {
            command: "claude".into(),
            model: "sonnet".into(),
            effort: "low".into(),
            folder: "~/.local/share/kepler/voice-work".into(),
            servers: Value::Object(Default::default()),
            instructions: None,
        }
    }
}

impl Default for Config {
    fn default() -> Self {
        let raw = |program: &str, rate: &str| {
            strings(&[
                program,
                "--raw",
                "--format",
                "f32",
                "--channels",
                "1",
                "--rate",
                rate,
                "--latency",
                "32ms",
                "-",
            ])
        };
        Self {
            language: "en".into(),
            autonomy: Autonomy::Ask,
            names: strings(&["kepler"]),
            models: "~/.local/share/kepler/voice".into(),
            voice: "im_nicola".into(),
            voice_program: Vec::new(),
            open_tools: Vec::new(),
            speed: 1.0,
            volume: 1.0,
            follow_up_seconds: 6.0,
            end_silence_seconds: 0.8,
            vocabulary: String::new(),
            microphone: raw("pw-record", "16000"),
            speaker: raw("pw-play", "24000"),
            apps: BTreeMap::from([("kepler".to_string(), strings(&["kepler-desktop"]))]),
            safe: Vec::new(),
            agent: Agent::default(),
            fallback: Vec::new(),
            secrets: strings(&[
                ".ssh",
                ".env",
                "id_rsa",
                "id_ed25519",
                ".gnupg",
                "secret-tool",
                "keyring",
                "credentials",
                ".netrc",
                ".git-credentials",
                ".npmrc",
                ".pgpass",
                ".docker",
                ".aws",
                ".kube",
                "hosts.yml",
                "voice.json",
            ]),
            money: strings(&[
                "refund",
                "payment",
                "payout",
                "transfer",
                "charge",
                "invoice_pay",
                "sign_document",
            ]),
        }
    }
}

pub fn expand(path: &Path) -> PathBuf {
    match (path.strip_prefix("~"), std::env::var_os("HOME")) {
        (Ok(rest), Some(home)) => PathBuf::from(home).join(rest),
        _ => path.to_path_buf(),
    }
}

impl Config {
    pub fn file() -> PathBuf {
        std::env::var_os("KEPLER_VOICE_CONFIG").map_or_else(
            || expand(Path::new("~/.config/kepler/voice.json")),
            PathBuf::from,
        )
    }

    /// Defaults without a file. A file that does not parse is an error: a typo must not turn a refusal off.
    pub fn load() -> Result<Self, String> {
        let path = Self::file();
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => "{}".into(),
            Err(e) => return Err(format!("{}: {e}", path.display())),
        };
        Self::read(&text).map_err(|e| format!("{}: {e}", path.display()))
    }

    fn read(text: &str) -> Result<Self, String> {
        let mut config: Self = serde_json::from_str(text).map_err(|e| e.to_string())?;
        let built_in = Self::default();
        add(&mut config.secrets, built_in.secrets);
        add(&mut config.money, built_in.money);
        config.models = expand(&config.models);
        config.agent.folder = expand(&config.agent.folder);
        config.agent.instructions = config.agent.instructions.as_deref().map(expand);
        Ok(config)
    }

    /// What holds the agent back, for the log at every start: a guard that was taken away shows there.
    pub fn guards(&self) -> String {
        format!(
            "autonomy {:?}, agent {}, work folder {}, {} names of secrets, refused in a server's tool: {}, own commands without asking: {}, fallback: {}, voice: {}",
            self.autonomy,
            self.agent.command,
            self.agent.folder.display(),
            self.secrets.len(),
            self.money.join(" "),
            self.safe.len(),
            if self.fallback.is_empty() { "none" } else { "set" },
            self.voice_program.first().map_or_else(
                || "of this machine".to_string(),
                |program| format!("{program}, tools it may tell of: {}", self.open_tools.join(" "))
            ),
        )
    }

    /// Puts `new` into the settings that are there. What `new` does not say stays, `secrets` and `money` are only
    /// added to, and every other setting it names is replaced: `safe`, `open_tools`, `voice_program` and the agent too.
    pub fn change(new: &str) -> Result<String, String> {
        let path = Self::file();
        let old = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => "{}".into(),
            Err(e) => return Err(format!("{}: {e}", path.display())),
        };
        let (text, config) = joined(&old, new)?;
        let whole = |e: std::io::Error| format!("{}: {e}", path.display());
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder).map_err(whole)?;
        }
        let beside = path.with_extension(format!("json.{}", std::process::id()));
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&beside)
            .map_err(whole)?;
        file.write_all(text.as_bytes()).map_err(whole)?;
        std::fs::rename(&beside, &path).map_err(whole)?;
        Ok(config.guards())
    }
}

fn add(list: &mut Vec<String>, more: Vec<String>) {
    for one in more {
        if !list.contains(&one) {
            list.push(one);
        }
    }
}

fn joined(old: &str, new: &str) -> Result<(String, Config), String> {
    let mut all: Value = serde_json::from_str(old).map_err(|e| e.to_string())?;
    let new: Value = serde_json::from_str(new).map_err(|e| e.to_string())?;
    if !all.is_object() || !new.is_object() {
        return Err("the settings are an object".into());
    }
    join(&mut all, new, true);
    let text = serde_json::to_string_pretty(&all).map_err(|e| e.to_string())?;
    let config = Config::read(&text)?;
    Ok((text, config))
}

fn join(old: &mut Value, new: Value, top: bool) {
    let (Value::Object(old), Value::Object(new)) = (old, new) else {
        return;
    };
    for (key, value) in new {
        let guard = top && (key == "secrets" || key == "money");
        match (old.entry(key).or_insert(Value::Null), value) {
            (there @ Value::Object(_), value @ Value::Object(_)) => join(there, value, false),
            (Value::Array(there), Value::Array(more)) if guard => {
                for one in more {
                    if !there.contains(&one) {
                        there.push(one);
                    }
                }
            }
            (there, value) => *there = value,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_short_file_keeps_the_other_defaults_and_a_typo_is_refused() {
        let config: Config =
            serde_json::from_str(r#"{"language":"it","agent":{"model":"opus"}}"#).unwrap();
        assert_eq!(
            (config.language.as_str(), config.agent.model.as_str()),
            ("it", "opus")
        );
        assert_eq!(config.agent.command, "claude");
        assert!(config.secrets.contains(&".ssh".to_string()));
        assert!(serde_json::from_str::<Config>(r#"{"secret":[]}"#).is_err());
    }

    #[test]
    fn settings_are_joined_and_no_refusal_is_lost() {
        let old = r#"{"names":["eros"],"agent":{"command":"/opt/held","model":"opus"},
            "secrets":["curl"],"money":["mail"]}"#;
        let new = r#"{"vocabulary":"Kepler","agent":{"model":"sonnet"},"secrets":["wget"]}"#;
        let (text, config) = joined(old, new).unwrap();
        assert_eq!(config.names, ["eros"]);
        assert_eq!(config.vocabulary, "Kepler");
        assert_eq!(config.agent.command, "/opt/held");
        assert_eq!(config.agent.model, "sonnet");
        for name in ["curl", "wget", ".ssh", ".netrc"] {
            assert!(config.secrets.iter().any(|s| s == name), "{name}");
        }
        for word in ["mail", "payment"] {
            assert!(config.money.iter().any(|w| w == word), "{word}");
            assert!(config.guards().contains(word), "{word}");
        }
        assert!(config.guards().contains("/opt/held"));
        assert_eq!(joined(&text, new).unwrap().0, text);
        // An empty list in the file takes nothing away either.
        let bare = Config::read(r#"{"secrets":[],"money":[]}"#).unwrap();
        assert!(bare.secrets.contains(&".ssh".to_string()));
        assert!(bare.money.contains(&"payment".to_string()));
        assert!(joined(old, r#"{"secret":[]}"#).is_err());
        assert!(joined(old, "[]").is_err());
    }
}
