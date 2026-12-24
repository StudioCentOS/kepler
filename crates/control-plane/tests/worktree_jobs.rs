//! Durable worktree creation jobs and failed-task retry reuse over HTTP and PostgreSQL, with real
//! temporary git repositories. Runs only with `KEPLER_TEST_DATABASE_URL`.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::LazyLock;
use std::time::Duration;

use kepler_control_plane::{api, state::AppState};
use reqwest::{Method, StatusCode};
use serde_json::{json, Value};
use tokio::sync::Mutex;
use uuid::Uuid;

static ENV_LOCK: LazyLock<Mutex<()>> = LazyLock::new(|| Mutex::new(()));

struct Server {
    url: String,
    state: AppState,
    http: reqwest::Client,
}

struct Account {
    organization_id: Uuid,
    token: String,
}

impl Server {
    async fn call(
        &self,
        method: Method,
        path: &str,
        token: Option<&str>,
        body: Value,
    ) -> (StatusCode, Value) {
        let mut request = self.http.request(method, format!("{}{path}", self.url));
        if let Some(token) = token {
            request = request.bearer_auth(token);
        }
        if !body.is_null() {
            request = request.json(&body);
        }
        let response = request.send().await.expect("request");
        let status = response.status();
        (status, response.json().await.unwrap_or(Value::Null))
    }

    async fn register(&self) -> Account {
        let email = format!("worktree-jobs-{}@example.com", Uuid::new_v4());
        let (status, value) = self
            .call(
                Method::POST,
                "/api/v1/auth/register",
                None,
                json!({ "email": email, "password": "kepler-test-pass" }),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{value}");
        Account {
            organization_id: text(&value["organization"]["id"])
                .parse()
                .expect("organization id"),
            token: text(&value["token"]),
        }
    }

    async fn project(&self, who: &Account, name: &str) -> Uuid {
        let (status, value) = self
            .call(
                Method::POST,
                "/api/v1/projects",
                Some(&who.token),
                json!({ "name": name }),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{value}");
        text(&value["project"]["id"]).parse().expect("project id")
    }

    async fn repository(&self, who: &Account, project: Uuid, local_path: &Path) -> Uuid {
        let id = Uuid::new_v4();
        let full_name = format!("local/repo-{}", &id.simple().to_string()[..8]);
        sqlx::query(
            "INSERT INTO repositories \
                (id, organization_id, project_id, provider, owner, name, full_name, url, local_path) \
             VALUES ($1, $2, $3, 'local', 'local', $4, $5, $6, $7)",
        )
        .bind(id)
        .bind(who.organization_id)
        .bind(project)
        .bind(&full_name)
        .bind(&full_name)
        .bind(format!("file://{}", local_path.display()))
        .bind(local_path.display().to_string())
        .execute(&self.state.db)
        .await
        .expect("repository row");
        id
    }

    async fn wait_job(&self, who: &Account, job_id: &str) -> Value {
        for _ in 0..100 {
            let (status, value) = self
                .call(
                    Method::GET,
                    &format!("/api/v1/workspace/worktrees/jobs/{job_id}"),
                    Some(&who.token),
                    Value::Null,
                )
                .await;
            assert_eq!(status, StatusCode::OK, "{value}");
            let state = value["status"].as_str().unwrap_or_default();
            if matches!(state, "ready" | "failed" | "cancelled") {
                return value;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("worktree job {job_id} did not finish");
    }
}

fn text(value: &Value) -> String {
    value
        .as_str()
        .unwrap_or_else(|| panic!("not a string: {value}"))
        .to_string()
}

fn git(dir: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args([
            "-c",
            "user.name=test",
            "-c",
            "user.email=test@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "-c",
            "core.hooksPath=/dev/null",
        ])
        .args(args)
        .output()
        .expect("run git");
    assert!(
        output.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).to_string()
}

fn temp_repo(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("kepler-{label}-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&dir).expect("temp repo");
    git(&dir, &["init", "-q"]);
    std::fs::write(
        dir.join(".gitignore"),
        "local.env\nsecret.ignored\nshared-cache/\n",
    )
    .expect("gitignore");
    std::fs::write(
        dir.join(".worktreeinclude"),
        "# copy only this ignored file\nlocal.env\n",
    )
    .expect("include");
    std::fs::create_dir_all(dir.join("shared-cache/nested")).expect("shared dir");
    std::fs::write(dir.join("shared-cache/nested/data.txt"), "shared\n").expect("shared data");
    std::fs::write(
        dir.join(".kepler-worktree-shared"),
        r#"{"version":1,"directories":[{"source":"shared-cache","target":"cache-link"}]}"#,
    )
    .expect("shared config");
    std::fs::write(dir.join("README.md"), "seed\n").expect("seed");
    git(&dir, &["add", "-A"]);
    git(&dir, &["commit", "-q", "-m", "seed"]);
    std::fs::write(dir.join("local.env"), "LOCAL=1\n").expect("local env");
    std::fs::write(dir.join("secret.ignored"), "SECRET=no\n").expect("secret");
    dir
}

fn worktree_count(repo: &Path) -> usize {
    git(repo, &["worktree", "list", "--porcelain"])
        .lines()
        .filter(|line| line.starts_with("worktree "))
        .count()
}

async fn server() -> Option<Server> {
    let database_url = std::env::var("KEPLER_TEST_DATABASE_URL").ok()?;
    let state = AppState::new(&database_url).await.expect("database");
    let router = api::router(state.clone()).with_state(state.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let url = format!("http://{}", listener.local_addr().expect("address"));
    tokio::spawn(async move { axum::serve(listener, router).await.expect("serve") });
    Some(Server {
        url,
        state,
        http: reqwest::Client::new(),
    })
}

#[tokio::test]
async fn worktree_jobs_are_durable_scoped_and_copy_worktree_setup() {
    let _guard = ENV_LOCK.lock().await;
    std::env::set_var("KEPLER_ALLOW_HOST_WORKSPACE", "true");
    let Some(server) = server().await else {
        return;
    };
    let owner = server.register().await;
    let other = server.register().await;
    let project = server.project(&owner, "Worktree Jobs").await;
    let repo = temp_repo("worktree-jobs");
    server.repository(&owner, project, &repo).await;

    let (status, job) = server
        .call(
            Method::POST,
            "/api/v1/workspace/worktrees/jobs",
            Some(&owner.token),
            json!({ "branch": "feat/background", "projectId": project.to_string() }),
        )
        .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{job}");
    let job_id = text(&job["id"]);
    assert_eq!(job["status"], json!("queued"));
    let ready = server.wait_job(&owner, &job_id).await;
    assert_eq!(ready["status"], json!("ready"), "{ready}");
    assert_eq!(ready["branch"], json!("kepler/feat/background"));
    let path = PathBuf::from(text(&ready["path"]));
    assert!(path.starts_with(repo.join(".kepler-worktrees")));
    assert_eq!(
        std::fs::read_to_string(path.join("local.env")).expect("included file"),
        "LOCAL=1\n"
    );
    assert!(!path.join("secret.ignored").exists());
    let link = path.join("cache-link");
    // A disk that clones a folder gives each worktree its own; any other one gives a link to the same.
    let linked = std::fs::symlink_metadata(&link)
        .expect("shared folder")
        .file_type()
        .is_symlink();
    let own = link
        .canonicalize()
        .expect("shared folder")
        .starts_with(&path);
    assert_ne!(
        linked, own,
        "a link to the shared folder, or a copy of its own"
    );
    assert_eq!(
        std::fs::read_to_string(link.join("nested/data.txt")).expect("shared content"),
        "shared\n"
    );

    // Duplicate branch and option-like branch names are refused.
    let (status, _) = server
        .call(
            Method::POST,
            "/api/v1/workspace/worktrees/jobs",
            Some(&owner.token),
            json!({ "branch": "feat/background", "projectId": project.to_string() }),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    let (status, _) = server
        .call(
            Method::POST,
            "/api/v1/workspace/worktrees/jobs",
            Some(&owner.token),
            json!({ "branch": "--upload-pack=touch", "projectId": project.to_string() }),
        )
        .await;
    assert!(status.is_client_error(), "{status}");

    // Tenant isolation on get and list.
    let (status, _) = server
        .call(
            Method::GET,
            &format!("/api/v1/workspace/worktrees/jobs/{job_id}"),
            Some(&other.token),
            Value::Null,
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, listed) = server
        .call(
            Method::GET,
            "/api/v1/workspace/worktrees/jobs",
            Some(&owner.token),
            Value::Null,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{listed}");
    assert!(listed["jobs"]
        .as_array()
        .expect("jobs array")
        .iter()
        .any(|item| item["id"] == json!(job_id)));
    let (status, listed) = server
        .call(
            Method::GET,
            "/api/v1/workspace/worktrees/jobs",
            Some(&other.token),
            Value::Null,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{listed}");
    assert!(listed["jobs"].as_array().expect("jobs array").is_empty());

    // Existing synchronous endpoint stays compatible; background flag opts into a job.
    let (status, sync) = server
        .call(
            Method::POST,
            "/api/v1/workspace/worktrees",
            Some(&owner.token),
            json!({ "branch": "feat/sync", "projectId": project.to_string() }),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{sync}");
    assert!(PathBuf::from(text(&sync["worktree"]["path"])).exists());
    let (status, bg) = server
        .call(
            Method::POST,
            "/api/v1/workspace/worktrees",
            Some(&owner.token),
            json!({ "branch": "feat/via-flag", "projectId": project.to_string(), "background": true }),
        )
        .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{bg}");
    let ready = server.wait_job(&owner, &text(&bg["id"])).await;
    assert_eq!(ready["status"], json!("ready"), "{ready}");

    // A queued durable job can be cancelled without touching branches.
    let queued_id = Uuid::new_v4();
    let cancel_path = repo.join(".kepler-worktrees/feat--cancel");
    sqlx::query(
        "INSERT INTO worktree_jobs \
            (id, organization_id, project_id, kind, branch, path, status, created_by) \
         VALUES ($1, $2, $3, 'workspace', 'kepler/feat/cancel', $4, 'queued', \
            (SELECT id FROM users LIMIT 1))",
    )
    .bind(queued_id)
    .bind(owner.organization_id)
    .bind(project)
    .bind(cancel_path.display().to_string())
    .execute(&server.state.db)
    .await
    .expect("queued job");
    let (status, cancelled) = server
        .call(
            Method::POST,
            &format!("/api/v1/workspace/worktrees/jobs/{queued_id}/cancel"),
            Some(&owner.token),
            Value::Null,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{cancelled}");
    assert_eq!(cancelled["status"], json!("cancelled"));
    assert!(!cancel_path.exists());
    let (status, _) = server
        .call(
            Method::POST,
            &format!("/api/v1/workspace/worktrees/jobs/{job_id}/cancel"),
            Some(&owner.token),
            Value::Null,
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT);

    let _ = std::fs::remove_dir_all(&repo);
}

#[tokio::test]
async fn retrying_a_failed_task_reuses_the_existing_worktree_and_branch() {
    let _guard = ENV_LOCK.lock().await;
    std::env::set_var("KEPLER_ALLOW_HOST_WORKSPACE", "true");
    let Some(server) = server().await else {
        return;
    };
    let owner = server.register().await;
    let other = server.register().await;
    let project = server.project(&owner, "Worktree Retry").await;
    let repo = temp_repo("worktree-retry");
    server.repository(&owner, project, &repo).await;

    let (status, run) = server
        .call(
            Method::POST,
            "/api/v1/runs",
            Some(&owner.token),
            json!({ "project_id": project, "goal": "Retry test" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{run}");
    let run_id = text(&run["id"]);
    let (status, task) = server
        .call(
            Method::POST,
            &format!("/api/v1/runs/{run_id}/tasks"),
            Some(&owner.token),
            json!({ "agent": "coder", "title": "Fix", "acceptance_criteria": "passes" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{task}");
    let task_id = text(&task["id"]);

    let (status, job) = server
        .call(
            Method::POST,
            "/api/v1/workspace/worktrees/jobs",
            Some(&owner.token),
            json!({
                "branch": "feat/retry",
                "projectId": project.to_string(),
                "taskId": task_id
            }),
        )
        .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{job}");
    let ready = server.wait_job(&owner, &text(&job["id"])).await;
    assert_eq!(ready["status"], json!("ready"), "{ready}");
    let branch = text(&ready["branch"]);
    let path = text(&ready["path"]);
    assert!(Path::new(&path).exists());
    let before = worktree_count(&repo);

    let (status, _) = server
        .call(
            Method::PATCH,
            &format!("/api/v1/tasks/{task_id}"),
            Some(&owner.token),
            json!({ "status": "failed", "result_summary": "worker crashed" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK);

    let (status, retried) = server
        .call(
            Method::POST,
            &format!("/api/v1/tasks/{task_id}/retry"),
            Some(&owner.token),
            Value::Null,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{retried}");
    assert_eq!(retried["reused"], json!(true));
    assert_eq!(retried["branch"], json!(branch));
    assert_eq!(retried["path"], json!(path));
    assert_eq!(retried["task"]["status"], json!("pending"));
    assert_eq!(retried["retry"]["attempt"], json!(1));
    assert_eq!(retried["worktreeJob"]["reused"], json!(true));
    assert_eq!(worktree_count(&repo), before, "no second worktree created");
    let branches = git(&repo, &["branch", "--list", &branch]);
    assert!(
        branches.trim().is_empty(),
        "the branch lives in the task's copy, not in the project: {branches}"
    );
    let in_copy = git(Path::new(&path), &["branch", "--show-current"]);
    assert_eq!(in_copy.trim(), branch);

    // Another organization cannot retry the task or see its retry rows.
    let (status, _) = server
        .call(
            Method::POST,
            &format!("/api/v1/tasks/{task_id}/retry"),
            Some(&other.token),
            Value::Null,
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    // Retrying a second time after another failure still reuses the same worktree.
    let (status, _) = server
        .call(
            Method::PATCH,
            &format!("/api/v1/tasks/{task_id}"),
            Some(&owner.token),
            json!({ "status": "failed", "result_summary": "again" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let (status, second) = server
        .call(
            Method::POST,
            &format!("/api/v1/tasks/{task_id}/retry"),
            Some(&owner.token),
            Value::Null,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{second}");
    assert_eq!(second["reused"], json!(true));
    assert_eq!(second["branch"], json!(branch));
    assert_eq!(second["path"], json!(path));
    assert_eq!(second["retry"]["attempt"], json!(2));
    assert_eq!(worktree_count(&repo), before);
    let retries: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM task_retries WHERE task_id = $1")
        .bind(Uuid::parse_str(&task_id).expect("task uuid"))
        .fetch_one(&server.state.db)
        .await
        .expect("retry count");
    assert_eq!(retries, 2);

    // If the copy disappeared, retry makes a new one under a new name: the old row keeps its own.
    std::fs::remove_dir_all(&path).expect("remove the copy");
    let (status, _) = server
        .call(
            Method::PATCH,
            &format!("/api/v1/tasks/{task_id}"),
            Some(&owner.token),
            json!({ "status": "failed", "result_summary": "path gone" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let (status, third) = server
        .call(
            Method::POST,
            &format!("/api/v1/tasks/{task_id}/retry"),
            Some(&owner.token),
            Value::Null,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{third}");
    assert_eq!(third["reused"], json!(false), "it is a new copy");
    let job_id = text(&third["worktreeJob"]["id"]);
    let job = server.wait_job(&owner, &job_id).await;
    assert_eq!(job["status"], json!("ready"), "{job}");
    let (new_branch, new_path) = (text(&third["branch"]), text(&third["path"]));
    assert_ne!((&new_branch, &new_path), (&branch, &path));
    let in_copy = git(Path::new(&new_path), &["branch", "--show-current"]);
    assert_eq!(in_copy.trim(), new_branch);
    assert_eq!(git(&repo, &["branch", "--list"]).lines().count(), 1);

    let _ = std::fs::remove_dir_all(&repo);
}

#[tokio::test]
async fn worktree_jobs_follow_the_members_of_the_project() {
    let _guard = ENV_LOCK.lock().await;
    std::env::set_var("KEPLER_ALLOW_HOST_WORKSPACE", "true");
    let Some(server) = server().await else {
        return;
    };
    let owner = server.register().await;
    let project = server.project(&owner, "Members Only").await;
    let job_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO worktree_jobs \
            (id, organization_id, project_id, kind, branch, path, status) \
         VALUES ($1, $2, $3, 'workspace', 'kepler/feat/members', '/srv/none', 'queued')",
    )
    .bind(job_id)
    .bind(owner.organization_id)
    .bind(project)
    .execute(&server.state.db)
    .await
    .expect("job row");

    // Somebody of the same organization, moved there from their own.
    let email = format!("worktree-member-{}@example.com", Uuid::new_v4());
    let login = json!({ "email": email, "password": "kepler-test-pass" });
    let (status, made) = server
        .call(Method::POST, "/api/v1/auth/register", None, login.clone())
        .await;
    assert_eq!(status, StatusCode::CREATED, "{made}");
    let user: Uuid = text(&made["user"]["id"]).parse().expect("user id");
    sqlx::query("UPDATE memberships SET organization_id = $1, role = 'member' WHERE user_id = $2")
        .bind(owner.organization_id)
        .bind(user)
        .execute(&server.state.db)
        .await
        .expect("same organization");
    let (status, session) = server
        .call(Method::POST, "/api/v1/auth/login", None, login)
        .await;
    assert_eq!(status, StatusCode::OK, "{session}");
    let token = text(&session["token"]);

    let every = "/api/v1/workspace/worktrees/jobs".to_string();
    let of_project = format!("{every}?projectId={project}");
    let single = format!("{every}/{job_id}");
    let cancel = format!("{single}/cancel");
    let (server, token) = (&server, token.as_str());
    let get = move |path: String| async move {
        server
            .call(Method::GET, &path, Some(token), Value::Null)
            .await
    };

    let (status, listed) = get(every.clone()).await;
    assert_eq!(status, StatusCode::OK, "{listed}");
    assert_eq!(listed["jobs"], json!([]));
    assert!(get(of_project.clone()).await.0.is_client_error());
    assert_eq!(get(single.clone()).await.0, StatusCode::NOT_FOUND);
    let (status, _) = server
        .call(Method::POST, &cancel, Some(token), Value::Null)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = server
        .call(
            Method::POST,
            &every,
            Some(token),
            json!({ "branch": "feat/members", "projectId": project.to_string() }),
        )
        .await;
    assert!(status.is_client_error(), "{status}");

    sqlx::query("INSERT INTO project_members (project_id, user_id) VALUES ($1, $2)")
        .bind(project)
        .bind(user)
        .execute(&server.state.db)
        .await
        .expect("project member");
    for path in [every, of_project] {
        let (status, listed) = get(path).await;
        assert_eq!(status, StatusCode::OK, "{listed}");
        assert_eq!(listed["jobs"][0]["id"], json!(job_id));
    }
    assert_eq!(get(single).await.0, StatusCode::OK);
    let (status, cancelled) = server
        .call(Method::POST, &cancel, Some(token), Value::Null)
        .await;
    assert_eq!(status, StatusCode::OK, "{cancelled}");
}
