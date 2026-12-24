//! What the owner keeps for their own sessions stays out of a worker.
//!
//! OpenCode adds the global instruction files and the list of every skill of the machine to each
//! session. For a worker that is text it does not need, and with a free model it leaves for somebody
//! else's server on every order. The lists of instructions of its configuration files are added
//! together, so an empty one does not help: a worker gets a configuration folder of its own.

use std::collections::BTreeMap;
use std::io;
use std::os::unix::fs::{symlink, DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};
use uuid::Uuid;

const CONFIG_DIR: &str = "OPENCODE_CONFIG_DIR";
/// `CLAUDE.md` and the skills under `.claude`, which OpenCode reads too.
const WITHOUT_CLAUDE: &str = "OPENCODE_DISABLE_CLAUDE_CODE";
/// Set to `1` where the model of the workers runs on the owner's own machine.
const LET_IN: &str = "KEPLER_WORKERS_READ_OWNER_RULES";
/// The configuration files OpenCode reads in its folder.
const SETTINGS: [&str; 3] = ["opencode.json", "opencode.jsonc", "config.json"];
/// What the owner wrote for their own sessions. The rest of the folder is what plugins need.
const PERSONAL: [&str; 8] = [
    "AGENTS.md",
    "CLAUDE.md",
    "agent",
    "agents",
    "command",
    "commands",
    "skill",
    "skills",
];

/// Points an OpenCode worker at a folder without the owner's rules and skills. The `AGENTS.md` of the
/// project is read as before. An error means the worker must not start.
pub(crate) fn keep_out(env: &mut BTreeMap<String, String>) -> io::Result<()> {
    let set = |name: &str| std::env::var_os(name).filter(|value| !value.is_empty());
    if set(LET_IN).is_some_and(|value| value == "1") {
        return Ok(());
    }
    env.insert(WITHOUT_CLAUDE.to_string(), "1".to_string());
    if env.contains_key(CONFIG_DIR) || set(CONFIG_DIR).is_some() {
        return Ok(());
    }
    let Some(home) = set("HOME").map(PathBuf::from) else {
        return Ok(());
    };
    let under =
        |name: &str, default: &str| set(name).map_or_else(|| home.join(default), PathBuf::from);
    let theirs = under("XDG_CONFIG_HOME", ".config").join("opencode");
    let ours = under("XDG_STATE_HOME", ".local/state").join("kepler/opencode-worker");
    mirror(&theirs, &ours)?;
    env.insert(CONFIG_DIR.to_string(), ours.display().to_string());
    Ok(())
}

/// Writes the settings again without the rules, and links what plugins need.
fn mirror(theirs: &Path, ours: &Path) -> io::Result<()> {
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(ours)?;
    let mut written = false;
    for name in SETTINGS {
        match std::fs::read_to_string(theirs.join(name)) {
            Ok(text) => {
                let settings = without_rules(&text).ok_or_else(|| {
                    io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!("the OpenCode configuration {name} is not valid JSON"),
                    )
                })?;
                replace(&ours.join(name), &settings)?;
                written = true;
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                match std::fs::remove_file(ours.join(name)) {
                    Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
                    _ => {}
                }
            }
            Err(error) => return Err(error),
        }
    }
    if !written {
        let settings = without_rules("{}").unwrap_or_default();
        replace(&ours.join(SETTINGS[0]), &settings)?;
    }
    let Ok(entries) = std::fs::read_dir(theirs) else {
        return Ok(());
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let known = name.to_string_lossy();
        if PERSONAL.contains(&&*known) || known.starts_with("opencode.json") || known == SETTINGS[2]
        {
            continue;
        }
        match symlink(entry.path(), ours.join(&name)) {
            Err(error) if error.kind() != io::ErrorKind::AlreadyExists => return Err(error),
            _ => {}
        }
    }
    Ok(())
}

/// The file may hold the keys of the owner's providers: only they can open the copy. Workers start
/// together, so it is put in place in one move.
fn replace(path: &Path, text: &str) -> io::Result<()> {
    let draft = path.with_extension(format!("{}.tmp", Uuid::new_v4().simple()));
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&draft)?;
    io::Write::write_all(&mut file, text.as_bytes())?;
    std::fs::rename(&draft, path)
}

fn without_rules(text: &str) -> Option<String> {
    let mut settings: Map<String, Value> = serde_json::from_str(&plain(text)).ok()?;
    settings.remove("instructions");
    // The tools the owner connected act as the owner: their browser, their mail. A project names its own.
    settings.remove("mcp");
    if let Some(old) = settings
        .get_mut("permission")
        .and_then(Value::as_object_mut)
    {
        old.insert("skill".to_string(), json!("deny"));
    } else {
        let rules = settings.entry("permissions").or_insert_with(|| json!([]));
        rules
            .as_array_mut()?
            .push(json!({ "action": "skill", "resource": "*", "effect": "deny" }));
    }
    serde_json::to_string_pretty(&settings).ok()
}

/// JSON with comments and commas before a closing bracket, as OpenCode accepts it, without them.
fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text.chars().peekable();
    let mut quoted = false;
    while let Some(letter) = rest.next() {
        match letter {
            '\\' if quoted => {
                out.push(letter);
                out.extend(rest.next());
            }
            '"' => {
                quoted = !quoted;
                out.push(letter);
            }
            '/' if !quoted && rest.peek() == Some(&'/') => {
                while rest.next_if(|next| *next != '\n').is_some() {}
            }
            '/' if !quoted && rest.peek() == Some(&'*') => {
                rest.next();
                let mut last = ' ';
                for next in rest.by_ref() {
                    if last == '*' && next == '/' {
                        break;
                    }
                    last = next;
                }
            }
            '}' | ']' if !quoted => {
                let kept = out.trim_end().len();
                if out[..kept].ends_with(',') {
                    out.truncate(kept - 1);
                }
                out.push(letter);
            }
            _ => out.push(letter),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn the_rules_go_and_the_providers_stay() {
        let text = r#"{
            // the owner's own rules
            "instructions": ["~/rules.md",],
            "mcp": { "servers": { "browser": { "type": "local", "command": ["browser"] } } },
            "provider": { "a": { "options": { "baseURL": "http://localhost:1/v1" } } }, /* one */
            "permissions": [{ "action": "shell", "resource": "rm *", "effect": "deny" }],
        }"#;
        let kept: Value = serde_json::from_str(&without_rules(text).expect("settings")).unwrap();
        assert!(kept.get("instructions").is_none());
        assert!(kept.get("mcp").is_none());
        assert_eq!(
            kept["provider"]["a"]["options"]["baseURL"],
            "http://localhost:1/v1"
        );
        assert_eq!(kept["permissions"][0]["action"], "shell");
        assert_eq!(kept["permissions"][1]["action"], "skill");
        assert_eq!(kept["permissions"][1]["effect"], "deny");
        let old: Value =
            serde_json::from_str(&without_rules(r#"{"permission":{"edit":"ask"}}"#).unwrap())
                .unwrap();
        assert_eq!(old["permission"], json!({"edit": "ask", "skill": "deny"}));
        assert!(without_rules("{ broken").is_none());
    }

    #[test]
    fn a_worker_folder_has_the_settings_and_the_plugins_and_nothing_personal() {
        let root = std::env::temp_dir().join(format!("kepler-owner-{}", Uuid::new_v4()));
        let (theirs, ours) = (root.join("theirs"), root.join("ours"));
        for folder in ["skills/mine", "agents", "plugins"] {
            std::fs::create_dir_all(theirs.join(folder)).expect("folder");
        }
        std::fs::write(theirs.join("AGENTS.md"), "my rules").expect("rules");
        std::fs::write(theirs.join("opencode.json.before"), "{}").expect("old");
        std::fs::write(
            theirs.join("opencode.json"),
            r#"{"model":"a/b","instructions":["x"]}"#,
        )
        .expect("settings");
        // Twice: the second worker finds the folder of the first.
        mirror(&theirs, &ours).expect("first");
        mirror(&theirs, &ours).expect("second");
        let mut names: Vec<String> = std::fs::read_dir(&ours)
            .expect("folder")
            .map(|entry| entry.expect("entry").file_name().into_string().unwrap())
            .collect();
        names.sort();
        assert_eq!(names, ["opencode.json", "plugins"]);
        let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&ours), 0o700);
        assert_eq!(mode(&ours.join("opencode.json")), 0o600);
        let text = std::fs::read_to_string(ours.join("opencode.json")).unwrap();
        assert!(text.contains("a/b") && !text.contains("instructions"));

        std::fs::write(theirs.join("opencode.json"), "{ broken").expect("settings");
        assert!(mirror(&theirs, &ours).is_err());
        std::fs::remove_dir_all(&root).expect("removed");
    }

    #[test]
    fn a_folder_chosen_by_hand_is_kept() {
        let mut env = BTreeMap::from([(CONFIG_DIR.to_string(), "/chosen".to_string())]);
        keep_out(&mut env).expect("nothing to write");
        assert_eq!(env[CONFIG_DIR], "/chosen");
        assert_eq!(env[WITHOUT_CLAUDE], "1");
    }
}
