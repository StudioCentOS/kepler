//! A worker runs commands that a model wrote, with nobody watching. Without a fence it has every file of
//! the person who started Kepler: keys, other projects, Kepler itself and the rules it is checked with.
//! Inside, it sees its own copy, the project to read, the installed tools and the network.
//!
//! What it cannot reach it cannot switch off: a rule in the prompt is only a request.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use serde_json::Value;

/// `off`: workers run open. `on`: without `bwrap` no worker starts. Not set: closed where `bwrap` works.
const SETTING: &str = "KEPLER_WORKER_FENCE";
/// Files with keys that a project keeps beside its code. They are not in git, so no copy has them.
const KEYS: [&str; 5] = [
    ".env",
    ".env.local",
    ".env.development",
    ".env.production",
    ".env.test",
];

/// What the plugins of OpenCode need of its configuration folder. The rest is keys, copies of old settings
/// and the way into the OpenCode service of the owner.
const PLUGINS: [&str; 7] = [
    "node_modules",
    "package.json",
    "package-lock.json",
    "plugin",
    "plugins",
    "tool",
    "tools",
];

/// Whether the workers of this server are closed in. An error is the reason no worker may start.
pub(crate) fn wanted() -> Result<bool, String> {
    let setting = std::env::var(SETTING).unwrap_or_default();
    decide(setting.trim(), works)
}

fn decide(setting: &str, works: impl Fn() -> bool) -> Result<bool, String> {
    match setting {
        "off" => Ok(false),
        "on" if !works() => Err(format!(
            "{SETTING} is on and bwrap does not run here, so the worker did not start"
        )),
        _ => Ok(works()),
    }
}

fn works() -> bool {
    static WORKS: OnceLock<bool> = OnceLock::new();
    *WORKS.get_or_init(|| {
        let works = std::process::Command::new("bwrap")
            .args(["--unshare-all", "--share-net", "--ro-bind", "/", "/"])
            .args(["--tmpfs", "/home", "--proc", "/proc", "true"])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|status| status.success());
        if !works {
            tracing::warn!("bwrap does not run here: the workers see every file of this user");
        }
        works
    })
}

/// The folder of the project a copy was made from, as git wrote it in the copy.
fn project_of(copy: &Path) -> Option<PathBuf> {
    let link = std::fs::read_to_string(copy.join(".git")).ok()?;
    let inside = Path::new(link.trim().strip_prefix("gitdir:")?.trim());
    // `<project>/.git/worktrees/<name>`
    let git = inside.parent()?.parent()?;
    git.parent().map(Path::to_path_buf)
}

/// The files with the keys of the provider of `model`, as the settings in `folder` name them: `{file:~/key}`.
fn keys_of(folder: &Path, model: &str, home: &str) -> Vec<String> {
    fn read(value: &Value, found: &mut Vec<String>) {
        match value {
            Value::String(text) => {
                let named = text.split("{file:").skip(1);
                found.extend(named.filter_map(|rest| Some(rest.split_once('}')?.0.to_string())));
            }
            Value::Array(values) => values.iter().for_each(|value| read(value, found)),
            Value::Object(values) => values.values().for_each(|value| read(value, found)),
            _ => {}
        }
    }
    let provider = model.split('/').next().unwrap_or_default();
    let mut found = Vec::new();
    for name in ["opencode.json", "opencode.jsonc", "config.json"] {
        let settings = std::fs::read_to_string(folder.join(name))
            .ok()
            .and_then(|text| serde_json::from_str::<Value>(&text).ok());
        for list in ["provider", "providers"] {
            if let Some(settings) = settings.as_ref().and_then(|all| all.get(list)) {
                read(settings.get(provider).unwrap_or(&Value::Null), &mut found);
            }
        }
    }
    found
        .into_iter()
        .map(|path| match path.strip_prefix("~/") {
            Some(rest) => format!("{home}/{rest}"),
            None => path,
        })
        .filter(|path| Path::new(path).is_absolute())
        .collect()
}

/// The `bwrap` arguments around a worker of `copy`, up to its program. `env` is what the worker gets,
/// `signs` the folder where its plugin writes, and `model` the only one whose key it can read.
pub(crate) fn around(
    copy: &Path,
    env: &BTreeMap<String, String>,
    signs: Option<&Path>,
    model: Option<&str>,
) -> Vec<String> {
    let set = |name: &str| {
        env.get(name)
            .cloned()
            .or_else(|| std::env::var(name).ok())
            .filter(|value| !value.is_empty())
    };
    let home = set("HOME").unwrap_or_else(|| "/root".to_string());
    let state = set("XDG_STATE_HOME").unwrap_or_else(|| format!("{home}/.local/state"));
    let mut args = crate::engine::hidden_host(&home);
    let mut show = |how: &str, path: &str| {
        args.extend([how.to_string(), path.to_string(), path.to_string()]);
    };
    // The names of the internet are looked up through here; the rest of `/run` is sockets that obey.
    show("--ro-bind-try", "/run/systemd/resolve");
    for tool in [".local/bin", ".opencode/bin"] {
        show("--ro-bind-try", &format!("{home}/{tool}"));
    }
    let settings = set("XDG_CONFIG_HOME").unwrap_or_else(|| format!("{home}/.config"));
    for name in PLUGINS {
        show("--ro-bind-try", &format!("{settings}/opencode/{name}"));
    }
    // Read-only, the git of the project too: Kepler commits the work, and a hook written there would run
    // later outside the fence.
    if let Some(project) = project_of(copy) {
        show("--ro-bind-try", &project.to_string_lossy());
        for name in KEYS {
            let file = project.join(name);
            if file.is_file() {
                let file = file.to_string_lossy().into_owned();
                args.extend(["--ro-bind".to_string(), "/dev/null".to_string(), file]);
            }
        }
    }
    let mut show = |how: &str, path: &str| {
        args.extend([how.to_string(), path.to_string(), path.to_string()]);
    };
    for name in ["OPENCODE_CONFIG_DIR", "RUSTC"] {
        if let Some(path) = set(name) {
            show("--ro-bind-try", &path);
        }
    }
    if let (Some(folder), Some(model)) = (set("OPENCODE_CONFIG_DIR"), model) {
        for key in keys_of(Path::new(&folder), model, &home) {
            show("--ro-bind-try", &key);
        }
    }
    show("--ro-bind-try", &format!("{state}/kepler/no-rustc"));
    show("--bind-try", &format!("{state}/kepler/opencode-sessions"));
    if let Some(board) = set("KEPLER_SWARM_DIR") {
        show("--bind-try", &board);
    }
    if let Some(signs) = signs {
        show("--bind", &signs.to_string_lossy());
    }
    let copy = copy.to_string_lossy();
    show("--bind", &copy);
    show("--ro-bind-try", &format!("{copy}/.git"));
    // What it downloads for itself is thrown away: the sessions of the owner load plugins from there.
    let cache = set("XDG_CACHE_HOME").unwrap_or_else(|| format!("{home}/.cache"));
    let cache = format!("{cache}/opencode");
    if Path::new(&cache).is_dir() {
        args.extend(["--overlay-src", &cache, "--tmp-overlay", &cache].map(str::to_string));
    }
    args.extend(["--unsetenv", "DBUS_SESSION_BUS_ADDRESS"].map(str::to_string));
    args.extend(["--unsetenv", "SSH_AUTH_SOCK"].map(str::to_string));
    args.extend(["--share-net", "--new-session", "--chdir", &copy].map(str::to_string));
    args
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_setting_decides_and_on_never_falls_back_to_open() {
        assert_eq!(decide("off", || true), Ok(false));
        assert_eq!(decide("", || true), Ok(true));
        assert_eq!(decide("", || false), Ok(false));
        assert_eq!(decide("on", || true), Ok(true));
        assert!(decide("on", || false)
            .unwrap_err()
            .contains("did not start"));
    }

    #[test]
    fn a_worker_writes_in_its_copy_and_reaches_nothing_that_checks_it() {
        if !works() {
            return;
        }
        let base = std::env::temp_dir().join(format!("kepler-fence-{}", uuid::Uuid::new_v4()));
        let home = base.join("home");
        let project = home.join("shop");
        let copy = home.join("copies/task");
        for folder in [&project, &copy, &home.join(".ssh"), &home.join("other")] {
            std::fs::create_dir_all(folder).expect("folder");
        }
        std::fs::write(home.join(".ssh/id"), "key").expect("key");
        std::fs::write(home.join("other/secret"), "x").expect("secret");
        let (keys, ours) = (home.join(".config/opencode/keys"), home.join("ours"));
        std::fs::create_dir_all(&keys).expect("keys");
        std::fs::create_dir_all(&ours).expect("ours");
        std::fs::write(keys.join("one"), "1").expect("one");
        std::fs::write(keys.join("two"), "2").expect("two");
        let settings = r#"{"provider": {
            "one": {"options": {"apiKey": "{file:~/.config/opencode/keys/one}"}},
            "two": {"options": {"apiKey": "{file:~/.config/opencode/keys/two}"}}
        }}"#;
        std::fs::write(ours.join("opencode.json"), settings).expect("settings");
        std::fs::write(project.join(".env"), "TOKEN=1").expect("env");
        std::fs::write(project.join("shop.py"), "x = 1").expect("code");
        let git = project.join(".git/worktrees/task");
        std::fs::create_dir_all(&git).expect("git");
        std::fs::create_dir_all(project.join(".git/hooks")).expect("hooks");
        std::fs::write(copy.join(".git"), format!("gitdir: {}\n", git.display())).expect("link");

        let env = BTreeMap::from([
            ("HOME".to_string(), home.display().to_string()),
            (
                "OPENCODE_CONFIG_DIR".to_string(),
                ours.display().to_string(),
            ),
            (
                "XDG_CONFIG_HOME".to_string(),
                home.join(".config").display().to_string(),
            ),
            (
                "XDG_STATE_HOME".to_string(),
                home.join("state").display().to_string(),
            ),
            (
                "XDG_CACHE_HOME".to_string(),
                home.join("cache").display().to_string(),
            ),
        ]);
        let script = format!(
            "test ! -e {h}/.ssh || exit 11; test ! -e {h}/other || exit 12; \
             test ! -s {p}/.env || exit 13; test -s {p}/shop.py || exit 14; \
             (echo x > {p}/.git/hooks/post-commit) 2>/dev/null && exit 15; \
             (echo x > {c}/.git) 2>/dev/null && exit 16; \
             test ! -e /run/user || exit 17; test -z \"$DBUS_SESSION_BUS_ADDRESS\" || exit 18; \
             test -s {h}/.config/opencode/keys/one || exit 19; \
             test ! -e {h}/.config/opencode/keys/two || exit 20; \
             echo made > {c}/made",
            h = home.display(),
            p = project.display(),
            c = copy.display(),
        );
        let status = std::process::Command::new("bwrap")
            .args(around(&copy, &env, None, Some("one/model")))
            .args(["--", "sh", "-c", &script])
            .status()
            .expect("bwrap");
        assert_eq!(
            status.code(),
            Some(0),
            "the worker reached what it must not"
        );
        assert!(copy.join("made").is_file(), "its copy is writable");
        std::fs::remove_dir_all(base).expect("clean");
    }
}
