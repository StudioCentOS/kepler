//! The settings file, `~/.config/kepler/voice.json`. Every field has a default, and no secret belongs here.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::Value;

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub language: String,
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
    /// Files that no tool call may name, by the start of their name.
    pub secrets: Vec<String>,
    /// Words in the name of a server's tool that make it refused.
    pub money: Vec<String>,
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
        let mut config: Self = match std::fs::read_to_string(&path) {
            Ok(text) => {
                serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Self::default(),
            Err(e) => return Err(format!("{}: {e}", path.display())),
        };
        config.models = expand(&config.models);
        config.agent.folder = expand(&config.agent.folder);
        config.agent.instructions = config.agent.instructions.as_deref().map(expand);
        Ok(config)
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
}
