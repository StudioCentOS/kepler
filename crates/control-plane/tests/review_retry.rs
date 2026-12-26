//! A reviewer that changes a file or gives no verdict is replaced by the next model, and Rust that no
//! compiler has read does not reach the working branch.
//!
//! Runs only with `KEPLER_TEST_DATABASE_URL`. It is its own test binary because it points the process
//! at a stand-in for OpenCode.
#![cfg(unix)]

use std::path::Path;
use std::process::Command;
use std::time::Duration;

use kepler_control_plane::orchestrator::{dispatch::dispatch_for_lead, orders::validate_order};
use kepler_control_plane::{api, state::AppState};
use serde_json::{json, Value};
use uuid::Uuid;

/// The worker writes the file of its order. The first reviewer edits, the second one chats, the third
/// answers.
const OPENCODE: &str = r#"#!/bin/sh
case "$*" in
*'You are the reviewer'*)
  case "$*" in
  *'-m r/edits'*) echo mine > stray.txt; echo OK;;
  *'-m r/chats'*) echo 'It looks fine to me.';;
  *'-m r/yes'*) echo OK;;
  *'total(prices, discount)'*) echo 'FAIL calc.py:6 the discount is ignored';;
  *'-m r/refuses'*) echo 'FAIL again.txt:1 the text is wrong';;
  *) echo OK;;
  esac;;
*'done bad.txt'*) echo wrong > bad.txt;;
*'done taught.txt'*) case "$*" in *'RULE-FORTY-TWO'*) echo done > taught.txt;; esac;;
*'done again.txt'*) echo done > again.txt;;
*'done trial.txt'*) echo done > trial.txt;;
*'done asked.txt'*) echo done > asked.txt;;
*'done src'*) mkdir -p src; echo '// done' > src/a.rs;;
*) echo done > notes.txt;;
esac
"#;

fn git(folder: &Path, args: &[&str]) -> String {
    let done = Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
        .args(args)
        .current_dir(folder)
        .output()
        .expect("git");
    assert!(done.status.success(), "{args:?}");
    String::from_utf8_lossy(&done.stdout).trim().to_string()
}

fn program(path: &Path, script: &str) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::write(path, script).expect("script");
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).expect("mode");
}

fn order(file: &str) -> String {
    format!(
        "---\nmodel: opencode/a/one\nkind: file\nfiles:\n- {file}\nverify: grep -rq done {file}\n---\nGOAL: the file says done.\n1. Write `{file}`.\nCHECK:\n- The file says done."
    )
}

struct Kepler {
    state: AppState,
    http: reqwest::Client,
    url: String,
    token: String,
}

impl Kepler {
    async fn post(&self, path: &str, body: Value) -> Value {
        let request = self.http.post(format!("{}{path}", self.url));
        let request = request.bearer_auth(&self.token).json(&body);
        let answer = request.send().await.expect("post");
        let status = answer.status();
        let text = answer.text().await.expect("body");
        assert!(status.is_success(), "{path}: {status} {text}");
        serde_json::from_str(&text).expect("json")
    }

    /// Asks for the review of the only order of `run` once more: the status and the text of the answer.
    async fn review_again(&self, run: Uuid) -> (u16, String) {
        let task: Uuid = sqlx::query_scalar("SELECT id FROM tasks WHERE run_id = $1")
            .bind(run)
            .fetch_one(&self.state.db)
            .await
            .expect("task");
        let url = format!("{}/api/v1/tasks/{task}/review-again", self.url);
        let answer = self.http.post(url).bearer_auth(&self.token).send().await;
        let answer = answer.expect("post");
        (answer.status().as_u16(), answer.text().await.expect("body"))
    }

    /// Waits for the end of `run` and gives back how it ended.
    async fn end(&self, run: Uuid) -> String {
        for _ in 0..400 {
            let status: String = sqlx::query_scalar("SELECT status FROM runs WHERE id = $1")
                .bind(run)
                .fetch_one(&self.state.db)
                .await
                .expect("status");
            if status == "done" || status == "failed" {
                return status;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("the run did not end");
    }

    /// An order whose only reviewer never gives a verdict, to its end.
    async fn without_verdict(&self, project: Uuid) -> Uuid {
        std::env::set_var("KEPLER_REVIEW_MODEL", "opencode/r/chats");
        let run = self.state.swarm.create_run(project, "goal".into(), None);
        let run = run.await.expect("run").id;
        let order = validate_order(&order("again.txt")).expect("order");
        dispatch_for_lead(&self.state, run, vec![order], None)
            .await
            .expect("dispatch");
        assert_eq!(self.end(run).await, "failed");
        run
    }

    /// Runs one order to its end and gives back what the thread of the run says.
    async fn run(&self, project: Uuid, file: &str) -> Vec<Value> {
        self.run_text(project, &order(file)).await
    }

    async fn run_text(&self, project: Uuid, text: &str) -> Vec<Value> {
        let run = self
            .state
            .swarm
            .create_run(project, "goal".into(), None)
            .await
            .expect("run");
        // As the lead of a project starts it: accepted work is saved and pushed.
        let order = validate_order(text).expect("order");
        dispatch_for_lead(&self.state, run.id, vec![order], None)
            .await
            .expect("dispatch");
        for _ in 0..400 {
            // The status first: what the run says is complete once it has ended.
            let status: String = sqlx::query_scalar("SELECT status FROM runs WHERE id = $1")
                .bind(run.id)
                .fetch_one(&self.state.db)
                .await
                .expect("status");
            let events: Vec<Value> =
                sqlx::query_scalar("SELECT payload FROM events WHERE run_id = $1 ORDER BY id")
                    .bind(run.id)
                    .fetch_all(&self.state.db)
                    .await
                    .expect("events");
            if status == "done" || status == "failed" {
                assert_eq!(status, "done", "{events:?}");
                return events;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("the run did not end");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_review_goes_on_with_another_model_and_unbuilt_rust_stays_here() {
    let Ok(database_url) = std::env::var("KEPLER_TEST_DATABASE_URL") else {
        return;
    };
    let folder = std::env::temp_dir().join(format!("kepler-review-{}", Uuid::new_v4()));
    let (origin, work, bin) = (
        folder.join("origin.git"),
        folder.join("work"),
        folder.join("bin"),
    );
    std::fs::create_dir_all(&work).expect("folder");
    std::fs::create_dir_all(&bin).expect("folder");
    git(
        &folder,
        &["init", "-q", "--bare", "-b", "dev", "origin.git"],
    );
    git(&work, &["init", "-q", "-b", "dev"]);
    git(&work, &["config", "user.name", "t"]);
    git(&work, &["config", "user.email", "t@example.invalid"]);
    git(&work, &["commit", "-q", "--allow-empty", "-m", "start"]);
    let remote = origin.to_string_lossy().into_owned();
    git(&work, &["remote", "add", "origin", &remote]);
    git(&work, &["push", "-q", "origin", "dev"]);

    program(&bin.join("opencode"), OPENCODE);
    program(&bin.join("gitleaks"), "#!/bin/sh\nexit 0\n");
    let path = std::env::var("PATH").expect("path");
    std::env::set_var("PATH", format!("{}:{path}", bin.display()));
    std::env::set_var(
        "KEPLER_REVIEW_MODEL",
        "opencode/r/edits,opencode/r/chats,opencode/r/clear",
    );
    // The OpenCode above is a script: it cannot list the keys saved on a machine that has the real one.
    std::env::set_var("OPENCODE_DB", folder.join("no-opencode.db"));
    std::env::set_var("KEPLER_VERIFY_SANDBOX", "off");
    // The fence of the workers hides the temp folder, where the OpenCode above lives: the real one would answer.
    std::env::set_var("KEPLER_WORKER_FENCE", "off");
    std::env::set_var("KEPLER_ALLOW_HOST_WORKSPACE", "true");
    std::env::set_var("KEPLER_AGENT_COPY_ROOT", folder.join("copies"));
    std::env::set_var("KEPLER_WORKTREE_ROOT", folder.join("worktrees"));

    let state = AppState::new(&database_url).await.expect("database");
    let router = api::router(state.clone()).with_state(state.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let url = format!("http://{}", listener.local_addr().expect("address"));
    tokio::spawn(async move { axum::serve(listener, router).await.expect("serve") });
    let mut kepler = Kepler {
        state,
        http: reqwest::Client::new(),
        url,
        token: String::new(),
    };
    let account = json!({
        "email": format!("review-{}@example.invalid", Uuid::new_v4()),
        "password": "kepler-test-pass"
    });
    let account = kepler.post("/api/v1/auth/register", account).await;
    kepler.token = account["token"].as_str().expect("token").to_string();
    let made = kepler
        .post("/api/v1/projects", json!({ "name": "Alpha" }))
        .await;
    let project = made["project"]["id"].as_str().or(made["id"].as_str());
    let project: Uuid = project.expect("project").parse().expect("id");
    sqlx::query(
        "INSERT INTO repositories (organization_id, project_id, provider, owner, name, full_name, \
         default_branch, url, local_path, sync_status) \
         VALUES ($1::uuid, $2, 'local', 'local', 'review', $3, 'dev', $4, $5, 'synced')",
    )
    .bind(account["organization"]["id"].as_str().expect("id"))
    .bind(project)
    .bind(format!("local/{}", folder.display()))
    .bind(format!("file://{}", work.display()))
    .bind(work.to_string_lossy().to_string())
    .execute(&kepler.state.db)
    .await
    .expect("repository");

    let events = kepler.run(project, "notes.txt").await;
    let changes: Vec<(&str, &str)> = events
        .iter()
        .filter(|event| event["type"] == "model_downgraded")
        .map(|event| {
            let name = |key: &str| event[key].as_str().expect("model");
            (name("from"), name("to"))
        })
        .collect();
    assert_eq!(changes, [("r/edits", "r/chats"), ("r/chats", "r/clear")]);
    let review = events.iter().find(|event| event["verdict"].is_string());
    let review = review.expect("review");
    assert_eq!(review["reviewer"], "opencode/r/clear", "{review}");
    assert_eq!(review["passed"], true, "{review}");
    let files = git(&origin, &["ls-tree", "-r", "--name-only", "dev"]);
    assert_eq!(files, "notes.txt", "the file of the reviewer went nowhere");

    // One of two orders fails: the other is saved and pushed, and nothing of the refused one goes with it.
    let run = kepler.state.swarm.create_run(project, "goal".into(), None);
    let run = run.await.expect("run");
    let mut good = order("notes.txt").replace("grep -rq done", "test -f");
    good = good.replace("the file says done", "a new line");
    let good = validate_order(&good).expect("order");
    let bad = validate_order(&order("bad.txt")).expect("order");
    git(&work, &["rm", "-q", "notes.txt"]);
    git(&work, &["commit", "-q", "-m", "again"]);
    git(&work, &["push", "-q", "origin", "dev"]);
    dispatch_for_lead(&kepler.state, run.id, vec![good, bad], None)
        .await
        .expect("dispatch");
    let mut status = String::new();
    for _ in 0..400 {
        status = sqlx::query_scalar("SELECT status FROM runs WHERE id = $1")
            .bind(run.id)
            .fetch_one(&kepler.state.db)
            .await
            .expect("status");
        if status == "failed" || status == "done" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(status, "failed", "the run still says that an order failed");
    let files = git(&origin, &["ls-tree", "-r", "--name-only", "dev"]);
    assert_eq!(files, "notes.txt", "the accepted work, and only that");

    // The worker reads the skill its order names: without it, this one writes nothing.
    let skill = "---\nname: Bottle Rules\ndescription: How a bottle is filled\nversion: 1.0.0\ncompatible_clis: [*]\n---\n\n# Bottle Rules\n\nRULE-FORTY-TWO: a bottle is filled up to the mark, never above it.\n";
    let skill = json!({ "markdown": skill, "author": "a", "license": "MIT" });
    let skill = kepler.post("/api/v1/skills/import", skill).await;
    let (id, slug) = (skill["id"].as_str(), skill["slug"].as_str());
    sqlx::query(
        "UPDATE skills_registry SET review_status = 'reviewed', enabled = TRUE WHERE id = $1::uuid",
    )
    .bind(id.expect("id"))
    .execute(&kepler.state.db)
    .await
    .expect("reviewed");
    let text = order("taught.txt").replace(
        "1. Write",
        &format!("1. Follow the skill `{}`.\n2. Write", slug.expect("slug")),
    );
    kepler.run_text(project, &text).await;
    let files = git(&origin, &["ls-tree", "-r", "--name-only", "dev"]);
    assert_eq!(
        files, "notes.txt\ntaught.txt",
        "written with the skill in hand"
    );
    let pushed = git(&origin, &["rev-parse", "dev"]);

    // An order that names Rust is refused before it starts; one that names a folder shows it at the end.
    let refused = validate_order(&order("src/a.rs")).expect_err("no compiler in the check");
    assert_eq!(refused[0].rule, "compile");
    let events = kepler.run(project, "src").await;
    let saved = events.iter().find(|event| event["saved"].is_boolean());
    let saved = saved.expect("where the work is");
    assert_eq!(saved["saved"], false, "{saved}");
    let reason = saved["reason"].as_str().expect("reason");
    assert!(reason.contains("never ran the compiler"), "{saved}");
    assert_eq!(git(&origin, &["rev-parse", "dev"]), pushed);
    assert_eq!(git(&work, &["rev-parse", "dev"]), pushed);

    // The review alone is asked again. Work that changed after its delivery is refused: with one more
    // commit, and with a file beside it.
    let run = kepler.without_verdict(project).await;
    let copy = folder
        .join("worktrees")
        .join(run.to_string())
        .join("task-again");
    let delivered = git(&copy, &["rev-parse", "HEAD"]);
    std::fs::write(copy.join("more.txt"), "more").expect("file");
    let (status, text) = kepler.review_again(run).await;
    assert_eq!(status, 409, "{text}");
    assert!(text.contains("changed after it was delivered"), "{text}");
    git(&copy, &["add", "more.txt"]);
    git(&copy, &["commit", "-q", "-m", "more"]);
    let (status, text) = kepler.review_again(run).await;
    assert_eq!(status, 409, "{text}");
    git(&copy, &["reset", "-q", "--hard", &delivered]);

    // The reviewer says no: nothing is saved, and it is not asked until it says yes.
    std::env::set_var("KEPLER_REVIEW_MODEL", "opencode/r/refuses");
    let (status, text) = kepler.review_again(run).await;
    assert_eq!(status, 202, "{text}");
    assert_eq!(kepler.end(run).await, "failed");
    assert_eq!(git(&origin, &["rev-parse", "dev"]), pushed);
    std::env::set_var("KEPLER_REVIEW_MODEL", "opencode/r/clear");
    let (status, text) = kepler.review_again(run).await;
    assert_eq!(status, 409, "{text}");

    // The reviewer says OK: the delivered work is saved and pushed, and the worker did not run again.
    let run = kepler.without_verdict(project).await;
    std::env::set_var("KEPLER_REVIEW_MODEL", "opencode/r/clear");
    let (status, text) = kepler.review_again(run).await;
    assert_eq!(status, 202, "{text}");
    assert_eq!(kepler.end(run).await, "done");
    let files = git(&origin, &["ls-tree", "-r", "--name-only", "dev"]);
    assert_eq!(files, "again.txt\nnotes.txt\ntaught.txt");
    let attempts: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM task_attempts a JOIN tasks t ON t.id = a.task_id WHERE t.run_id = $1",
    )
    .bind(run)
    .fetch_one(&kepler.state.db)
    .await
    .expect("attempts");
    assert_eq!(attempts, 1);

    // A reserve that says yes to a wrong work it was tried on does not vote: the one behind it does.
    std::env::set_var(
        "KEPLER_REVIEW_MODEL",
        "opencode/r/chats,opencode/r/yes,opencode/r/clear",
    );
    let events = kepler.run(project, "trial.txt").await;
    let review = events.iter().find(|event| event["verdict"].is_string());
    assert_eq!(
        review.expect("review")["reviewer"],
        "opencode/r/clear",
        "{events:?}"
    );
    let left = events
        .iter()
        .find(|event| event["type"] == "model_downgraded" && event["from"] == "r/yes");
    let reason = left.expect("the reserve is left out")["reason"].to_string();
    assert!(reason.contains("known works"), "{reason}");

    // An order given in a plain conversation comes home too: on 24/12 two accepted works stayed in their copy.
    std::env::set_var("KEPLER_REVIEW_MODEL", "opencode/r/clear");
    let said = format!(
        "I start it.\n\n```\n{}\n```\n\nACTION: {{\"do\":\"launch\"}}\n",
        order("asked.txt")
    );
    let said =
        json!({"type": "stream_event", "event": {"delta": {"type": "text_delta", "text": said}}});
    std::fs::write(folder.join("said"), format!("{said}\n")).expect("answer");
    let claude = format!(
        "#!/bin/sh\ncat > /dev/null\ncat '{}'\n",
        folder.join("said").display()
    );
    program(&bin.join("claude"), &claude);
    std::env::set_var("KEPLER_CLAUDE_BIN", bin.join("claude"));
    let body = json!({
        "prompt": "Write it now", "sessionId": Uuid::new_v4().simple().to_string(),
        "projectId": project, "modelId": "claude:haiku", "direct": true
    });
    let request = kepler
        .http
        .post(format!("{}/api/v1/brain/stream", kepler.url));
    let request = request.bearer_auth(&kepler.token).json(&body);
    let answer = request.send().await.expect("post");
    assert!(answer.status().is_success(), "{}", answer.status());
    let answer = answer.text().await.expect("answer");
    let mut started: Option<Uuid> = None;
    for _ in 0..100 {
        started = sqlx::query_scalar(
            "SELECT id FROM runs WHERE project_id = $1 AND goal = 'Write it now'",
        )
        .bind(project)
        .fetch_optional(&kepler.state.db)
        .await
        .expect("runs");
        if started.is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let started = started.unwrap_or_else(|| panic!("nothing started: {answer}"));
    assert_eq!(kepler.end(started).await, "done");
    let files = git(&origin, &["ls-tree", "-r", "--name-only", "dev"]);
    assert!(files.contains("asked.txt"), "{files}");

    // A computer that must not compile starts no order that compiles, until the project has a build machine.
    std::env::set_var("KEPLER_COMPILE_HERE", "off");
    let run = kepler.state.swarm.create_run(project, "goal".into(), None);
    let run = run.await.expect("run");
    let text = order("src/a.rs").replace("grep -rq done src/a.rs", "cargo check");
    let compiled = validate_order(&text).expect("order");
    let refused = dispatch_for_lead(&kepler.state, run.id, vec![compiled], None).await;
    let refused = format!("{:?}", refused.expect_err("nothing starts"));
    assert!(refused.contains("no build machine"), "{refused}");
    std::env::remove_var("KEPLER_COMPILE_HERE");

    // Only a release branch, and none chosen: Kepler does not work on it by itself.
    git(&work, &["checkout", "-q", "-b", "main"]);
    git(&work, &["push", "-q", "origin", "main"]);
    git(&origin, &["symbolic-ref", "HEAD", "refs/heads/main"]);
    git(&work, &["push", "-q", "origin", "--delete", "dev"]);
    git(&work, &["branch", "-q", "-D", "dev"]);
    let run = kepler.state.swarm.create_run(project, "goal".into(), None);
    let run = run.await.expect("run");
    let plain = validate_order(&order("notes.txt")).expect("order");
    let refused = dispatch_for_lead(&kepler.state, run.id, vec![plain], None).await;
    let refused = format!("{:?}", refused.expect_err("nothing starts"));
    assert!(
        refused.contains("is dev, and its repository has no branch with that name"),
        "{refused}"
    );

    let _ = std::fs::remove_dir_all(&folder);
}
