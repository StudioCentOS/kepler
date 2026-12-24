//! TeamSwarm's noticeboard, read from the machine that runs the control plane.
//!
//! TeamSwarm is a separate tool. When `KEPLER_TEAMSWARM_CMD` names its entry point, the panel asks
//! this endpoint for its state: the command runs with `--stato-json`, its JSON is checked for shape
//! and size and handed on. Nothing is written back, and nothing the tool prints reaches a client
//! unless it parsed as one JSON object.
//!
//! With `KEPLER_TEAMSWARM_CHOOSES=1` it also picks the model of an order that says `model: auto`: it
//! probes the free models and knows which ones answer today, a fixed setting does not.
//!
//! The models whose last probe got no answer are left out of the chat's menu and of the reviewers.
//!
//! The board belongs to the machine, not to an organization, so it is shown to one organization:
//! the one named by `KEPLER_TEAMSWARM_ORG`, or else the first one that was claimed on the server.

use std::{
    future::Future,
    path::{Path, PathBuf},
    process::Stdio,
    sync::Arc,
    time::{Duration, Instant},
};

use axum::{extract::State, http::HeaderMap, routing::get, Json, Router};
use chrono::Utc;
use serde::Serialize;
use serde_json::Value;
use tokio::{io::AsyncReadExt, process::Command, sync::Mutex};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{api::guards, auth::AuthContext, error::ApiError, kept::Kept, state::AppState};

/// How long one run of the tool may take.
const RUN_LIMIT: Duration = Duration::from_secs(10);
/// A busy panel asks every few seconds; the tool is run at most this often, failures included.
const KEEP: Duration = Duration::from_secs(3);
/// More than this is not a noticeboard.
const MAX_BYTES: usize = 2 * 1024 * 1024;

/// The kind of an order in the words TeamSwarm measures models with.
fn measured_as(kind: &str) -> &'static str {
    match kind.trim() {
        "agent" => "agente",
        "report" => "testo",
        "3d" => "3d",
        _ => "file",
    }
}

/// What the tool gets from the server's environment. Database and secret variables stay behind.
const PASSED_ENV: [&str; 10] = [
    "PATH",
    "HOME",
    "USER",
    "LANG",
    "LC_ALL",
    "TMPDIR",
    "XDG_RUNTIME_DIR",
    "XDG_CONFIG_HOME",
    "XDG_CACHE_HOME",
    "XDG_DATA_HOME",
];

#[derive(Debug, Serialize, ToSchema)]
pub struct TeamSwarmState {
    /// Whether this server knows where TeamSwarm is and shows it to this organization. When false
    /// the panel shows nothing about it.
    pub configured: bool,
    /// Whether the last run produced a state.
    pub ok: bool,
    /// Why it did not, in words that name no path or host.
    pub error: Option<String>,
    /// When TeamSwarm was last run, not when this request came.
    pub fetched_at: Option<String>,
    /// The noticeboard as TeamSwarm prints it: agents, tasks, messages, worktrees, gate.
    #[schema(value_type = Option<Object>)]
    pub state: Option<Value>,
}

impl TeamSwarmState {
    fn unconfigured() -> Self {
        Self {
            configured: false,
            ok: false,
            error: None,
            fetched_at: None,
            state: None,
        }
    }

    fn from_run(run: &Run) -> Self {
        match &run.result {
            Ok(value) => Self {
                configured: true,
                ok: true,
                error: None,
                fetched_at: Some(run.fetched_at.clone()),
                state: Some(value.as_ref().clone()),
            },
            Err(reason) => Self {
                configured: true,
                ok: false,
                error: Some((*reason).to_string()),
                fetched_at: Some(run.fetched_at.clone()),
                state: None,
            },
        }
    }
}

/// The last run, kept for `KEEP`.
#[derive(Clone)]
struct Run {
    at: Instant,
    fetched_at: String,
    result: Result<Arc<Value>, &'static str>,
}

pub fn router() -> Router<AppState> {
    Router::new().route("/api/v1/teamswarm/state", get(teamswarm_state))
}

#[utoipa::path(
    get,
    path = "/api/v1/teamswarm/state",
    tag = "teamswarm",
    responses(
        (status = 200, description = "TeamSwarm's noticeboard, or why it is not available", body = TeamSwarmState),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Forbidden", body = ApiError)
    )
)]
pub async fn teamswarm_state(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<TeamSwarmState>, ApiError> {
    // The board carries what agents say to each other: not for a viewer.
    let context = guards::require_writer(&state, &headers).await?;
    let Some(command) = std::env::var_os("KEPLER_TEAMSWARM_CMD")
        .map(PathBuf::from)
        .filter(|path| !path.as_os_str().is_empty())
    else {
        return Ok(Json(TeamSwarmState::unconfigured()));
    };
    if !shown_to(&state, &context).await? {
        return Ok(Json(TeamSwarmState::unconfigured()));
    }
    let project = std::env::var("KEPLER_TEAMSWARM_PROJECT")
        .ok()
        .filter(|name| !name.is_empty());

    static LAST: Mutex<Option<Run>> = Mutex::const_new(None);
    let run = latest(&LAST, KEEP, || async {
        run_state(&command, project.as_deref(), RUN_LIMIT).await
    })
    .await;
    Ok(Json(TeamSwarmState::from_run(&run)))
}

/// One organization sees the board: the one in `KEPLER_TEAMSWARM_ORG`, or else the first one that
/// was claimed (the operator's). A server also holds an empty default organization, so counting
/// organizations would never single one out.
async fn shown_to(state: &AppState, context: &AuthContext) -> Result<bool, ApiError> {
    if let Ok(named) = std::env::var("KEPLER_TEAMSWARM_ORG") {
        return Ok(named
            .trim()
            .parse::<Uuid>()
            .is_ok_and(|id| id == context.organization.id));
    }
    let first: Option<Uuid> = sqlx::query_scalar(
        "SELECT o.id FROM organizations o \
         WHERE EXISTS (SELECT 1 FROM memberships m WHERE m.organization_id = o.id) \
         ORDER BY o.created_at ASC, o.id ASC LIMIT 1",
    )
    .fetch_optional(&state.db)
    .await
    .map_err(ApiError::internal)?;
    Ok(first == Some(context.organization.id))
}

/// The last run when it is younger than `keep`, otherwise a new one. The lock is held while the tool
/// runs, so every request that arrives meanwhile waits for that one run instead of starting its own,
/// and a failure is kept as long as a success.
async fn latest<F, Fut>(slot: &Mutex<Option<Run>>, keep: Duration, run: F) -> Run
where
    F: FnOnce() -> Fut,
    Fut: Future<Output = Result<Value, &'static str>>,
{
    let mut last = slot.lock().await;
    if let Some(found) = last.as_ref().filter(|found| found.at.elapsed() < keep) {
        return found.clone();
    }
    let fresh = Run {
        at: Instant::now(),
        fetched_at: Utc::now().to_rfc3339(),
        result: run().await.map(Arc::new),
    };
    *last = Some(fresh.clone());
    fresh
}

/// Runs `<command> --stato-json [--progetto <name>]` and returns the one JSON object it prints.
/// A `.mjs` entry point runs under `node`. The tool sees a small part of the server's environment.
pub async fn run_state(
    command: &Path,
    project: Option<&str>,
    limit: Duration,
) -> Result<Value, &'static str> {
    let mut args = vec!["--stato-json"];
    if let Some(name) = project {
        args.extend(["--progetto", name]);
    }
    let bytes = run_tool(command, &args, limit).await?;
    let mut value: Value =
        serde_json::from_slice(&bytes).map_err(|_| "TeamSwarm did not print JSON.")?;
    if !value.is_object() || value.get("errore").is_some() {
        return Err("TeamSwarm reported a problem.");
    }
    remove_key(&mut value, "percorso");
    Ok(value)
}

/// The free model TeamSwarm would give this work now, as an OpenCode launch names it. `None` when it
/// is not asked to choose, when no free model answers, or when it fails: the caller keeps its own.
pub async fn choose_model(kind: &str, files: &[String]) -> Option<String> {
    if std::env::var("KEPLER_TEAMSWARM_CHOOSES").as_deref() != Ok("1") {
        return None;
    }
    let command = std::env::var_os("KEPLER_TEAMSWARM_CMD").filter(|path| !path.is_empty())?;
    match pick(Path::new(&command), kind, files, RUN_LIMIT).await {
        Ok(model) => Some(model),
        Err(reason) => {
            tracing::info!(reason, "TeamSwarm chose no model; the configured ones stay");
            None
        }
    }
}

async fn pick(
    command: &Path,
    kind: &str,
    files: &[String],
    limit: Duration,
) -> Result<String, &'static str> {
    let mut args = vec!["--scegli", measured_as(kind)];
    // A path is data: one that looks like an option is left out.
    args.extend(
        files
            .iter()
            .map(String::as_str)
            .filter(|file| !file.starts_with('-'))
            .take(20),
    );
    let bytes = run_tool(command, &args, limit).await?;
    let model = std::str::from_utf8(&bytes).unwrap_or_default().trim();
    let plain = |c: char| c.is_ascii_alphanumeric() || "/._:-".contains(c);
    if !model.contains('/') || model.starts_with('-') || !model.chars().all(plain) {
        return Err("TeamSwarm did not name a model.");
    }
    Ok(format!("opencode/{model}"))
}

/// The models whose last probe got no answer, as OpenCode names them. Empty when TeamSwarm is not set or
/// says nothing: a model is left out only on a proof.
pub async fn silent_models() -> Vec<String> {
    static LISTS: Kept<Vec<String>> = Kept::new(Duration::from_secs(300));
    let Some(command) = std::env::var_os("KEPLER_TEAMSWARM_CMD").filter(|path| !path.is_empty())
    else {
        return Vec::new();
    };
    let key = command.to_string_lossy().into_owned();
    LISTS
        .get(&key, async move {
            read_silent(Path::new(&command), RUN_LIMIT)
                .await
                .inspect_err(|reason| tracing::info!(reason, "no probe results from TeamSwarm"))
                .ok()
        })
        .await
}

async fn read_silent(command: &Path, limit: Duration) -> Result<Vec<String>, &'static str> {
    #[derive(serde::Deserialize)]
    struct Probed {
        #[serde(rename = "nonRispondono")]
        silent: Vec<String>,
    }
    let bytes = run_tool(command, &["--non-rispondono-json"], limit).await?;
    serde_json::from_slice::<Probed>(&bytes)
        .map(|probed| probed.silent)
        .map_err(|_| "TeamSwarm did not list the models.")
}

/// Runs the tool and returns what it prints. It must exit 0 within `limit`.
async fn run_tool(command: &Path, args: &[&str], limit: Duration) -> Result<Vec<u8>, &'static str> {
    let mut process = if command.extension().is_some_and(|ext| ext == "mjs") {
        let mut node = Command::new("node");
        node.arg(command);
        node
    } else {
        Command::new(command)
    };
    process.args(args);
    process.env_clear();
    for key in PASSED_ENV {
        if let Some(value) = std::env::var_os(key) {
            process.env(key, value);
        }
    }
    process
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    // A script that was just written or replaced can be briefly busy ("text file busy"): ask again.
    let mut attempts = 0;
    let mut child = loop {
        match process.spawn() {
            Ok(child) => break child,
            Err(error) if error.raw_os_error() == Some(26) && attempts < 5 => {
                attempts += 1;
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
            Err(_) => return Err("TeamSwarm could not be started."),
        }
    };
    let mut stdout = child
        .stdout
        .take()
        .ok_or("TeamSwarm could not be started.")?;

    let read = async {
        let mut bytes = Vec::new();
        // One byte past the cap tells "exactly full" from "too long".
        (&mut stdout)
            .take(MAX_BYTES as u64 + 1)
            .read_to_end(&mut bytes)
            .await
            .map_err(|_| "TeamSwarm's answer could not be read.")?;
        if bytes.len() > MAX_BYTES {
            return Err("TeamSwarm's answer is too large.");
        }
        let status = child
            .wait()
            .await
            .map_err(|_| "TeamSwarm did not finish.")?;
        if !status.success() {
            return Err("TeamSwarm stopped with an error.");
        }
        Ok(bytes)
    };
    tokio::time::timeout(limit, read)
        .await
        .map_err(|_| "TeamSwarm did not answer in time.")?
}

/// The panel has no use for where a worktree sits on the host, and a client should not learn it.
fn remove_key(value: &mut Value, key: &str) {
    match value {
        Value::Object(object) => {
            object.remove(key);
            for inner in object.values_mut() {
                remove_key(inner, key);
            }
        }
        Value::Array(items) => {
            for inner in items {
                remove_key(inner, key);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn script(name: &str, body: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("kepler-teamswarm-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let path = dir.join(name);
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).expect("write script");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        path
    }

    const LIMIT: Duration = Duration::from_secs(5);

    #[tokio::test]
    async fn passes_on_the_board_and_drops_host_paths() {
        let tool = script(
            "ok",
            r#"echo '{"progetto":"demo","operai":{"voci":[]},"worktrees":[{"ramo":"a","percorso":"/srv/x"}]}'"#,
        );
        let value = run_state(&tool, None, LIMIT).await.expect("a state");
        assert_eq!(value["progetto"], "demo");
        assert_eq!(value["worktrees"][0]["ramo"], "a");
        assert!(value["worktrees"][0].get("percorso").is_none());
    }

    #[tokio::test]
    async fn names_the_model_of_an_order_or_nothing() {
        let files = ["src/a.rs".to_string(), "--applica".to_string()];
        let echo = script(
            "pick",
            r#"[ "$*" = "--scegli file src/a.rs" ] && echo prov/some-model:free"#,
        );
        assert_eq!(
            pick(&echo, "file", &files, RUN_LIMIT).await.as_deref(),
            Ok("opencode/prov/some-model:free")
        );
        let none = script("none", "echo no free model >&2; exit 1");
        assert!(pick(&none, "file", &files, RUN_LIMIT).await.is_err());
        for words in ["echo 'two words/x'", "echo nomodel", "echo -- -m/x", "true"] {
            let odd = script("odd", words);
            assert!(
                pick(&odd, "file", &files, RUN_LIMIT).await.is_err(),
                "{words}"
            );
        }
    }

    #[tokio::test]
    async fn lists_the_models_that_do_not_answer_or_fails() {
        let lists = script(
            "silent",
            r#"[ "$*" = "--non-rispondono-json" ] && echo '{"nonRispondono":["a/gone","b/busy"]}'"#,
        );
        assert_eq!(
            read_silent(&lists, LIMIT).await,
            Ok(vec!["a/gone".to_string(), "b/busy".to_string()])
        );
        for words in ["echo '{}'", "echo hello", "exit 1"] {
            assert!(read_silent(&script("odd", words), LIMIT).await.is_err());
        }
    }

    #[tokio::test]
    async fn names_the_project_when_one_is_set() {
        let tool = script("arg", r#"printf '{"args":"%s"}' "$*""#);
        let value = run_state(&tool, Some("demo"), LIMIT)
            .await
            .expect("a state");
        assert_eq!(value["args"], "--stato-json --progetto demo");
    }

    #[tokio::test]
    async fn refuses_what_is_not_one_json_object() {
        let not_json = script("text", "echo hello");
        assert_eq!(
            run_state(&not_json, None, LIMIT).await.unwrap_err(),
            "TeamSwarm did not print JSON."
        );
        let array = script("array", "echo '[1,2]'");
        assert_eq!(
            run_state(&array, None, LIMIT).await.unwrap_err(),
            "TeamSwarm reported a problem."
        );
        let error = script("error", r#"echo '{"errore":"boom"}'"#);
        assert_eq!(
            run_state(&error, None, LIMIT).await.unwrap_err(),
            "TeamSwarm reported a problem."
        );
    }

    #[tokio::test]
    async fn reports_a_failing_or_missing_tool_without_its_words() {
        let failing = script("fail", "echo '/srv/secret path' >&2; exit 3");
        assert_eq!(
            run_state(&failing, None, LIMIT).await.unwrap_err(),
            "TeamSwarm stopped with an error."
        );
        let missing = PathBuf::from("/nonexistent/teamswarm");
        assert_eq!(
            run_state(&missing, None, LIMIT).await.unwrap_err(),
            "TeamSwarm could not be started."
        );
    }

    #[tokio::test]
    async fn gives_up_on_a_slow_tool() {
        let slow = script("slow", "sleep 5; echo '{}'");
        assert_eq!(
            run_state(&slow, None, Duration::from_millis(200))
                .await
                .unwrap_err(),
            "TeamSwarm did not answer in time."
        );
    }

    #[tokio::test]
    async fn refuses_an_answer_past_the_cap() {
        let big = script("big", "head -c 2200000 /dev/zero | tr '\\0' 'a'");
        assert_eq!(
            run_state(&big, None, LIMIT).await.unwrap_err(),
            "TeamSwarm's answer is too large."
        );
    }

    #[tokio::test]
    async fn the_tool_does_not_see_the_servers_secrets() {
        std::env::set_var("KEPLER_TEAMSWARM_TEST_SECRET", "hunter2");
        let tool = script(
            "env",
            r#"printf '{"seen":"%s"}' "${KEPLER_TEAMSWARM_TEST_SECRET:-nothing}""#,
        );
        let value = run_state(&tool, None, LIMIT).await.expect("a state");
        assert_eq!(value["seen"], "nothing");
    }

    #[tokio::test]
    async fn drops_host_paths_wherever_they_sit() {
        let tool = script(
            "deep",
            r#"echo '{"a":{"percorso":"/x","list":[{"percorso":"/y","keep":1}]}}'"#,
        );
        let value = run_state(&tool, None, LIMIT).await.expect("a state");
        assert!(value["a"].get("percorso").is_none());
        assert!(value["a"]["list"][0].get("percorso").is_none());
        assert_eq!(value["a"]["list"][0]["keep"], 1);
    }

    #[tokio::test]
    async fn many_requests_share_one_run_and_a_failure_is_kept_too() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let slot: Mutex<Option<Run>> = Mutex::const_new(None);
        let runs = AtomicUsize::new(0);
        let keep = Duration::from_secs(60);
        let ask = || {
            latest(&slot, keep, || async {
                runs.fetch_add(1, Ordering::SeqCst);
                tokio::time::sleep(Duration::from_millis(50)).await;
                Err("TeamSwarm stopped with an error.")
            })
        };
        let answers = tokio::join!(ask(), ask(), ask(), ask());
        assert_eq!(runs.load(Ordering::SeqCst), 1, "one run serves everyone");
        assert!(answers.0.result.is_err() && answers.3.result.is_err());
        assert_eq!(answers.0.fetched_at, answers.3.fetched_at);
        ask().await;
        assert_eq!(
            runs.load(Ordering::SeqCst),
            1,
            "a failure is not retried at once"
        );
    }

    #[tokio::test]
    async fn asks_again_once_the_answer_is_old() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let slot: Mutex<Option<Run>> = Mutex::const_new(None);
        let runs = AtomicUsize::new(0);
        let keep = Duration::from_millis(30);
        for _ in 0..2 {
            latest(&slot, keep, || async {
                runs.fetch_add(1, Ordering::SeqCst);
                Ok(serde_json::json!({}))
            })
            .await;
            tokio::time::sleep(Duration::from_millis(60)).await;
        }
        assert_eq!(runs.load(Ordering::SeqCst), 2);
    }
}
