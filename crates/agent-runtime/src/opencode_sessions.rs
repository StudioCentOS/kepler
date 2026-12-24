//! OpenCode keeps every session of a user in one database, and its shared service, when it starts,
//! takes up again each session that was cut short. An agent Kepler had ended came back that way days
//! later: outside its unit, with the settings of the owner. So the sessions of Kepler's agents live in
//! a database of their own, which that service never opens.

use std::collections::BTreeMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, SystemTime};

use serde_json::Value;
use tokio::io::AsyncWriteExt;
use tokio::process::Command;

const DATABASE: &str = "OPENCODE_DB";
const LIMIT: Duration = Duration::from_secs(20);
/// A database nobody used for this long is removed: it can hold a key that was taken away since.
const KEPT: Duration = Duration::from_secs(30 * 24 * 60 * 60);

/// Gives the agent a database that is not the one of the user. The keys saved in OpenCode are passed
/// from one to the other by OpenCode itself and are never written elsewhere. An error means the agent
/// must not start.
///
/// A login that renews itself cannot live in two places, because the first to renew it ends the other.
/// An agent whose provider uses one stays in the database of the user, as before.
///
/// `resume` is the session to go on with. When it was born in another database, before a key changed or
/// before Kepler kept its own, it is brought here first.
pub async fn keep_apart(
    program: &str,
    model: Option<&str>,
    resume: Option<&str>,
    env: &mut BTreeMap<String, String>,
) -> io::Result<()> {
    let set = |name: &str| {
        env.get(name)
            .map(PathBuf::from)
            .or_else(|| std::env::var_os(name).map(PathBuf::from))
            .filter(|value| !value.as_os_str().is_empty())
    };
    if set(DATABASE).is_some() {
        return Ok(());
    }
    let home = set("HOME").ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::NotFound,
            "HOME is not set, so the agent has no place of its own for its sessions",
        )
    })?;
    let under = |name: &str, default: &str| set(name).unwrap_or_else(|| home.join(default));
    let theirs = under("XDG_DATA_HOME", ".local/share").join("opencode/opencode.db");
    let folder = under("XDG_STATE_HOME", ".local/state").join("kepler/opencode-sessions");
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&folder)?;

    // Without that database no key is saved there: an older OpenCode keeps them in a file both read.
    let saved = if theirs.is_file() {
        let export = ["auth", "export", "--standalone"];
        let text = ask(program, &export, &folder, &theirs, None).await?;
        serde_json::from_slice(&text).map_err(|_| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "OpenCode did not list its saved keys",
            )
        })?
    } else {
        Vec::new()
    };
    let Some(keys) = keys(saved, model) else {
        return Ok(());
    };
    // Named after the keys: one that was changed is not looked for in a database that has the old one.
    let mut name = DefaultHasher::new();
    let keys = Value::from(keys).to_string();
    keys.hash(&mut name);
    let ours = folder.join(format!("{:016x}.db", name.finish()));
    if keys != "[]" {
        let import = ["auth", "import", "--standalone"];
        ask(program, &import, &folder, &ours, Some(keys.as_bytes())).await?;
    }
    let mut older = databases(&folder);
    older.retain(|(path, _)| *path != ours);
    if let Some(session) = resume {
        let others = older.iter().map(|(path, _)| path.as_path());
        bring(
            program,
            session,
            &folder,
            &ours,
            others.chain([theirs.as_path()]),
        )
        .await?;
    }
    for (path, used) in &older {
        if used.elapsed().is_ok_and(|age| age > KEPT) {
            for suffix in ["", "-wal", "-shm"] {
                let _ = std::fs::remove_file(format!("{}{suffix}", path.display()));
            }
        }
    }
    env.insert(DATABASE.to_string(), ours.display().to_string());
    Ok(())
}

/// The `bwrap` arguments that show an agent the OpenCode folder of the user.
pub(crate) fn theirs_open(env: &BTreeMap<String, String>) -> Vec<String> {
    let set = |name: &str| env.get(name).cloned().or_else(|| std::env::var(name).ok());
    let data = set("XDG_DATA_HOME").filter(|value| !value.is_empty());
    let Some(data) = data.or_else(|| set("HOME").map(|home| format!("{home}/.local/share"))) else {
        return Vec::new();
    };
    let folder = format!("{data}/opencode");
    vec!["--bind-try".to_string(), folder.clone(), folder]
}

/// The databases of Kepler's agents with the time each was last written, the newest first.
fn databases(folder: &Path) -> Vec<(PathBuf, SystemTime)> {
    let mut found: Vec<_> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|end| end == "db"))
        .filter_map(|path| {
            let written = |path: &Path| std::fs::metadata(path).and_then(|meta| meta.modified());
            // What was written last is in the log beside it until OpenCode folds it in.
            let log = written(Path::new(&format!("{}-wal", path.display())));
            let used = written(&path)
                .ok()?
                .max(log.unwrap_or(SystemTime::UNIX_EPOCH));
            Some((path, used))
        })
        .collect();
    found.sort_by_key(|(_, used)| std::cmp::Reverse(*used));
    found
}

/// Copies a session into `ours` from the first database that has it. One that is nowhere is left to
/// OpenCode, which says so itself.
async fn bring(
    program: &str,
    session: &str,
    folder: &Path,
    ours: &Path,
    others: impl Iterator<Item = &Path>,
) -> io::Result<()> {
    let export = ["session", "export", "--standalone", session];
    if ours.is_file() && ask(program, &export, folder, ours, None).await.is_ok() {
        return Ok(());
    }
    for other in others.filter(|other| other.is_file()) {
        let Ok(text) = ask(program, &export, folder, other, None).await else {
            continue;
        };
        // The folder is only of this user, and the file goes as soon as it is read.
        let file = folder.join(format!("{}.json", uuid::Uuid::new_v4()));
        std::fs::write(&file, text)?;
        let path = file.display().to_string();
        let import = ["session", "import", "--standalone", path.as_str()];
        let done = ask(program, &import, folder, ours, None).await;
        let _ = std::fs::remove_file(&file);
        return done.map(|_| ());
    }
    Ok(())
}

/// The saved keys that can be in two places. `None` when the provider of `model` needs a login that
/// cannot; without a model, any provider could be the one.
fn keys(saved: Vec<Value>, model: Option<&str>) -> Option<Vec<Value>> {
    let provider = model.and_then(|model| model.split('/').next());
    let (keys, logins): (Vec<Value>, Vec<Value>) = saved
        .into_iter()
        .partition(|entry| entry["value"]["type"] == "key");
    let needed = |login: &Value| {
        provider.is_none_or(|provider| login["integrationID"].as_str() == Some(provider))
    };
    (!logins.iter().any(needed)).then_some(keys)
}

async fn ask(
    program: &str,
    args: &[&str],
    folder: &Path,
    database: &Path,
    input: Option<&[u8]>,
) -> io::Result<Vec<u8>> {
    let mut child = Command::new(program)
        .args(args)
        .current_dir(folder)
        .env(DATABASE, database)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()?;
    let mut stdin = child.stdin.take();
    if let (Some(stdin), Some(input)) = (stdin.as_mut(), input) {
        stdin.write_all(input).await?;
    }
    drop(stdin);
    let done = tokio::time::timeout(LIMIT, child.wait_with_output())
        .await
        .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "OpenCode did not answer"))??;
    // What it printed can hold a key, so only its exit code is told.
    if !done.status.success() {
        let what = format!("`opencode {}` ended with {}", args.join(" "), done.status);
        return Err(io::Error::other(what));
    }
    Ok(done.stdout)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::os::unix::fs::PermissionsExt;

    fn saved() -> Vec<Value> {
        vec![
            json!({ "id": "a", "integrationID": "one", "value": { "type": "key", "key": "k" } }),
            json!({ "id": "b", "integrationID": "two", "value": { "type": "oauth", "refresh": "r" } }),
        ]
    }

    /// Writes a program for a test. Another process makes the file: a test that starts one of its own
    /// meanwhile would inherit it open for writing, and running it would fail with "Text file busy".
    fn stand_in(home: &Path, script: &str) -> PathBuf {
        let (text, program) = (home.join("opencode.sh"), home.join("opencode"));
        std::fs::write(&text, script).expect("text");
        std::fs::set_permissions(&text, std::fs::Permissions::from_mode(0o755)).expect("mode");
        let copied = std::process::Command::new("cp")
            .arg("-p")
            .args([&text, &program])
            .status();
        assert!(copied.expect("cp").success());
        program
    }

    #[test]
    fn a_login_that_renews_itself_is_never_copied() {
        let copied = keys(saved(), Some("one/m")).expect("keys");
        assert_eq!(copied, saved()[..1]);
        assert_eq!(keys(saved(), Some("two/m")), None);
        assert_eq!(keys(saved(), None), None);
        assert_eq!(keys(vec![], None), Some(vec![]));
    }

    /// A stand-in for OpenCode: `export` prints what the database holds, `import` writes it.
    #[tokio::test]
    async fn an_agent_gets_the_keys_and_not_the_database_of_the_user() {
        let home = std::env::temp_dir().join(format!("kepler-sessions-{}", uuid::Uuid::new_v4()));
        let data = home.join("data/opencode");
        std::fs::create_dir_all(&data).expect("folder");
        let program = stand_in(
            &home,
            "#!/bin/sh\nif [ \"$2\" = export ]; then cat \"$OPENCODE_DB\"; else cat > \"$OPENCODE_DB\"; fi\n",
        );
        let program = program.display().to_string();
        let start = || {
            let place = |name: &str| home.join(name).display().to_string();
            BTreeMap::from([
                ("HOME".to_string(), place("")),
                ("XDG_DATA_HOME".to_string(), place("data")),
                ("XDG_STATE_HOME".to_string(), place("state")),
            ])
        };

        // Nothing saved yet: a database of its own all the same.
        let mut env = start();
        keep_apart(&program, None, None, &mut env)
            .await
            .expect("apart");
        assert!(env[DATABASE].contains("kepler/opencode-sessions"));

        let theirs = data.join("opencode.db");
        std::fs::write(&theirs, Value::from(saved()).to_string()).expect("saved");
        let mut env = start();
        keep_apart(&program, Some("one/m"), None, &mut env)
            .await
            .expect("apart");
        assert_ne!(Path::new(&env[DATABASE]), theirs);
        let ours: Value =
            serde_json::from_slice(&std::fs::read(&env[DATABASE]).expect("ours")).expect("json");
        assert_eq!(ours, json!(saved()[..1]));

        let mut env = start();
        keep_apart(&program, Some("two/m"), None, &mut env)
            .await
            .expect("as before");
        assert!(!env.contains_key(DATABASE));

        // An OpenCode that cannot list its keys stops the start, and says nothing of them.
        std::fs::write(&theirs, "not a list").expect("broken");
        let refused = keep_apart(&program, None, None, &mut start()).await;
        assert!(!refused
            .expect_err("refused")
            .to_string()
            .contains("not a list"));
        let _ = std::fs::remove_dir_all(&home);
    }

    /// A stand-in whose databases are lists of lines: `key …` for a key, `ses …` for a session.
    #[tokio::test]
    async fn a_session_born_before_a_key_changed_is_resumed() {
        let home = std::env::temp_dir().join(format!("kepler-resume-{}", uuid::Uuid::new_v4()));
        let data = home.join("data/opencode");
        std::fs::create_dir_all(&data).expect("folder");
        let program = stand_in(
            &home,
            "#!/bin/sh\ncase \"$1 $2\" in\n\
             'auth export') cat \"$OPENCODE_DB\" ;;\n\
             'auth import') cat > /dev/null; touch \"$OPENCODE_DB\" ;;\n\
             'session export') grep -x \"ses $4\" \"$OPENCODE_DB\" ;;\n\
             'session import') cat \"$4\" >> \"$OPENCODE_DB\" ;;\nesac\n",
        );
        let program = program.display().to_string();
        let theirs = data.join("opencode.db");
        let start = async |key: &str, resume: Option<&str>| {
            let entry = json!([{ "id": "a", "integrationID": "one", "value": { "type": "key", "key": key } }]);
            std::fs::write(&theirs, entry.to_string()).expect("saved");
            let mut env = BTreeMap::from([
                ("HOME".to_string(), home.display().to_string()),
                (
                    "XDG_DATA_HOME".to_string(),
                    home.join("data").display().to_string(),
                ),
                (
                    "XDG_STATE_HOME".to_string(),
                    home.join("state").display().to_string(),
                ),
            ]);
            keep_apart(&program, Some("one/m"), resume, &mut env)
                .await
                .expect("apart");
            PathBuf::from(&env[DATABASE])
        };
        let first = start("old", None).await;
        std::fs::write(&first, "ses born-first\n").expect("session");
        let second = start("new", Some("born-first")).await;
        assert_ne!(first, second);
        assert_eq!(
            std::fs::read_to_string(&second).expect("db"),
            "ses born-first\n"
        );
        // Once is enough, and nothing is left beside the databases.
        start("new", Some("born-first")).await;
        assert_eq!(
            std::fs::read_to_string(&second).expect("db"),
            "ses born-first\n"
        );
        let folder = second.parent().expect("folder");
        assert_eq!(std::fs::read_dir(folder).expect("folder").count(), 2);

        // A database left alone for longer than a month goes, with the keys it may hold.
        let long_ago = SystemTime::now() - KEPT - Duration::from_secs(60);
        std::fs::File::options()
            .write(true)
            .open(&first)
            .and_then(|file| file.set_modified(long_ago))
            .expect("old");
        start("new", None).await;
        assert!(!first.exists() && second.exists());
        let _ = std::fs::remove_dir_all(&home);
    }
}
