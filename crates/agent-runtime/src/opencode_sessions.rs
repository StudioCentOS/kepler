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
use std::time::Duration;

use serde_json::Value;
use tokio::io::AsyncWriteExt;
use tokio::process::Command;

const DATABASE: &str = "OPENCODE_DB";
const LIMIT: Duration = Duration::from_secs(20);

/// Gives the agent a database that is not the one of the user. The keys saved in OpenCode are passed
/// from one to the other by OpenCode itself and are never written elsewhere. An error means the agent
/// must not start.
///
/// A login that renews itself cannot live in two places, because the first to renew it ends the other.
/// An agent whose provider uses one stays in the database of the user, as before.
pub async fn keep_apart(
    program: &str,
    model: Option<&str>,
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
    let Some(home) = set("HOME") else {
        return Ok(());
    };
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
    env.insert(DATABASE.to_string(), ours.display().to_string());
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
        let program = home.join("opencode");
        std::fs::write(
            &program,
            "#!/bin/sh\nif [ \"$2\" = export ]; then cat \"$OPENCODE_DB\"; else cat > \"$OPENCODE_DB\"; fi\n",
        )
        .expect("program");
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).expect("mode");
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
        keep_apart(&program, None, &mut env).await.expect("apart");
        assert!(env[DATABASE].contains("kepler/opencode-sessions"));

        let theirs = data.join("opencode.db");
        std::fs::write(&theirs, Value::from(saved()).to_string()).expect("saved");
        let mut env = start();
        keep_apart(&program, Some("one/m"), &mut env)
            .await
            .expect("apart");
        assert_ne!(Path::new(&env[DATABASE]), theirs);
        let ours: Value =
            serde_json::from_slice(&std::fs::read(&env[DATABASE]).expect("ours")).expect("json");
        assert_eq!(ours, json!(saved()[..1]));

        let mut env = start();
        keep_apart(&program, Some("two/m"), &mut env)
            .await
            .expect("as before");
        assert!(!env.contains_key(DATABASE));

        // An OpenCode that cannot list its keys stops the start, and says nothing of them.
        std::fs::write(&theirs, "not a list").expect("broken");
        let refused = keep_apart(&program, None, &mut start()).await;
        assert!(!refused
            .expect_err("refused")
            .to_string()
            .contains("not a list"));
        let _ = std::fs::remove_dir_all(&home);
    }
}
