use std::collections::HashMap;

use chrono::Utc;
use serde::de::DeserializeOwned;
use serde_json::Value;
use sqlx::{PgPool, Row};
use tokio::sync::broadcast;
use uuid::Uuid;

use crate::brain::defense;

use super::models::{
    memory_status_is_valid, next_memory_version, AgentNode, CompletionGate, EvidenceRecord, Memory,
    ModelPassRate, ProjectTree, Run, RunNode, SwarmEvent, Task, TaskReview,
};
use super::scheduler;

/// What one worker model did on one role, in the project and in the whole organization.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoleModelHistory {
    pub model: String,
    pub organization_tasks: u64,
    pub organization_passed: u64,
    pub project_tasks: u64,
    pub project_passed: u64,
}

const RUN_COLUMNS: &str = "id, project_id, goal, status, current_round, team_version_id, budget_reserved_cents, created_at, updated_at";
const RUN_COLUMNS_QUALIFIED: &str = "r.id, r.project_id, r.goal, r.status, r.current_round, r.team_version_id, r.budget_reserved_cents, r.created_at, r.updated_at";
const TASK_COLUMNS: &str = "id, run_id, agent, title, status, depends_on, acceptance_criteria, result_summary, created_at, updated_at, priority, \
    EXISTS(SELECT 1 FROM task_attempts a WHERE a.task_id = tasks.id) AS has_attempt, \
    EXISTS(SELECT 1 FROM task_attempts a WHERE a.task_id = tasks.id AND a.status = 'done') AS attempt_done, \
    EXISTS(SELECT 1 FROM evidence_records e WHERE e.task_id = tasks.id) AS has_evidence, \
    EXISTS(SELECT 1 FROM evidence_records e WHERE e.task_id = tasks.id AND e.passed = true) AS passing_evidence";
const MEMORY_COLUMNS: &str = "id, project_id, agent, kind, title, content, importance, status, version, reviewer, created_at, updated_at";

/// The search runs over approved memories unless the caller asks for drafts too.
/// Kept as a function so the default is tested without a database.
fn memory_search_sql(include_draft: bool) -> String {
    let status_filter = if include_draft {
        ""
    } else {
        " AND status = 'approved'"
    };

    format!(
        "SELECT {MEMORY_COLUMNS} FROM memories WHERE project_id = $1 AND (title ILIKE $2 OR content ILIKE $2){status_filter} ORDER BY importance DESC, created_at DESC"
    )
}

#[derive(Clone)]
pub struct SwarmStore {
    pool: PgPool,
    event_tx: broadcast::Sender<SwarmEvent>,
}

impl SwarmStore {
    pub fn new(pool: PgPool) -> Self {
        let (event_tx, _) = broadcast::channel(1024);
        Self { pool, event_tx }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<SwarmEvent> {
        self.event_tx.subscribe()
    }

    /// Creates a run with the team version it pins. The caller resolves the project's current
    /// version first; `None` is only possible for a project created before teams existed.
    pub async fn create_run(
        &self,
        project_id: Uuid,
        goal: String,
        team_version_id: Option<Uuid>,
    ) -> anyhow::Result<Run> {
        let now = Utc::now();
        let run = Run {
            id: Uuid::new_v4(),
            project_id,
            goal,
            status: "queued".into(),
            current_round: 1,
            team_version_id,
            budget_reserved_cents: 0,
            created_at: now,
            updated_at: now,
        };

        sqlx::query(
            "INSERT INTO runs (id, project_id, goal, status, current_round, team_version_id, budget_reserved_cents, created_at, updated_at) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
        )
        .bind(run.id)
        .bind(run.project_id)
        .bind(&run.goal)
        .bind(&run.status)
        .bind(run.current_round as i32)
        .bind(run.team_version_id)
        .bind(run.budget_reserved_cents)
        .bind(run.created_at)
        .bind(run.updated_at)
        .execute(&self.pool)
        .await?;

        Ok(run)
    }

    pub async fn list_runs(&self, project_id: Uuid) -> anyhow::Result<Vec<Run>> {
        let sql = format!(
            "SELECT {RUN_COLUMNS} FROM runs WHERE project_id = $1 ORDER BY created_at DESC"
        );
        let rows = sqlx::query(&sql)
            .bind(project_id)
            .fetch_all(&self.pool)
            .await?;

        rows.into_iter().map(map_run).collect()
    }

    /// Every run the caller may see across the organization, newest first. Privileged roles see
    /// all projects; everyone else sees projects they own or belong to.
    pub async fn list_visible_runs(
        &self,
        organization_id: Uuid,
        user_id: Uuid,
        privileged: bool,
    ) -> anyhow::Result<Vec<Run>> {
        let sql = format!(
            "SELECT {RUN_COLUMNS_QUALIFIED} FROM runs r JOIN projects p ON p.id = r.project_id \
             WHERE p.organization_id = $1 AND ($2::bool OR p.owner_id = $3 \
             OR EXISTS (SELECT 1 FROM project_members pm WHERE pm.project_id = p.id AND pm.user_id = $3)) \
             ORDER BY r.created_at DESC"
        );
        let rows = sqlx::query(&sql)
            .bind(organization_id)
            .bind(privileged)
            .bind(user_id)
            .fetch_all(&self.pool)
            .await?;
        rows.into_iter().map(map_run).collect()
    }

    pub async fn get_run(&self, run_id: Uuid) -> anyhow::Result<Option<Run>> {
        let sql = format!("SELECT {RUN_COLUMNS} FROM runs WHERE id = $1");
        let row = sqlx::query(&sql)
            .bind(run_id)
            .fetch_optional(&self.pool)
            .await?;

        row.map(map_run).transpose()
    }

    pub async fn update_run(
        &self,
        run_id: Uuid,
        status: String,
        current_round: u32,
    ) -> anyhow::Result<Option<Run>> {
        let changed = sqlx::query(
            "UPDATE runs SET status = $1, current_round = $2, updated_at = $3 WHERE id = $4",
        )
        .bind(&status)
        .bind(current_round as i32)
        .bind(Utc::now())
        .bind(run_id)
        .execute(&self.pool)
        .await?
        .rows_affected();

        if changed == 0 {
            return Ok(None);
        }

        self.get_run(run_id).await
    }

    pub async fn create_task(
        &self,
        run_id: Uuid,
        agent: String,
        title: String,
        depends_on: Vec<Uuid>,
        acceptance_criteria: String,
    ) -> anyhow::Result<Task> {
        self.create_task_with_priority(run_id, agent, title, depends_on, acceptance_criteria, 0)
            .await
    }

    pub async fn create_task_with_priority(
        &self,
        run_id: Uuid,
        agent: String,
        title: String,
        depends_on: Vec<Uuid>,
        acceptance_criteria: String,
        priority: i32,
    ) -> anyhow::Result<Task> {
        let now = Utc::now();
        let stages = crate::evidence_stages::task_stages(
            "pending",
            None,
            crate::evidence_stages::StageFacts::default(),
        );
        let task = Task {
            id: Uuid::new_v4(),
            run_id,
            agent,
            title,
            status: "pending".into(),
            depends_on,
            acceptance_criteria,
            result_summary: None,
            created_at: now,
            updated_at: now,
            priority,
            plan_not_run: stages.plan_not_run,
            code_reported_done: stages.code_reported_done,
            test_verified: stages.test_verified,
        };

        let existing = self.list_tasks(run_id).await?;
        scheduler::validate_task_graph(&existing, &task)?;

        sqlx::query(
            "INSERT INTO tasks (id, run_id, agent, title, status, depends_on, acceptance_criteria, result_summary, created_at, updated_at, priority) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)",
        )
        .bind(task.id)
        .bind(task.run_id)
        .bind(&task.agent)
        .bind(&task.title)
        .bind(&task.status)
        .bind(serde_json::to_value(&task.depends_on)?)
        .bind(&task.acceptance_criteria)
        .bind(&task.result_summary)
        .bind(task.created_at)
        .bind(task.updated_at)
        .bind(task.priority)
        .execute(&self.pool)
        .await?;

        Ok(task)
    }

    pub async fn list_tasks(&self, run_id: Uuid) -> anyhow::Result<Vec<Task>> {
        let sql =
            format!("SELECT {TASK_COLUMNS} FROM tasks WHERE run_id = $1 ORDER BY created_at ASC");
        let rows = sqlx::query(&sql).bind(run_id).fetch_all(&self.pool).await?;

        rows.into_iter().map(map_task).collect()
    }

    pub async fn get_task(&self, task_id: Uuid) -> anyhow::Result<Option<Task>> {
        let sql = format!("SELECT {TASK_COLUMNS} FROM tasks WHERE id = $1");
        let row = sqlx::query(&sql)
            .bind(task_id)
            .fetch_optional(&self.pool)
            .await?;

        row.map(map_task).transpose()
    }

    pub async fn ready_tasks(
        &self,
        run_id: Uuid,
        max_concurrency: usize,
    ) -> anyhow::Result<Vec<Task>> {
        let tasks = self.list_tasks(run_id).await?;

        Ok(scheduler::ready_tasks(&tasks, max_concurrency))
    }

    pub async fn set_task_priority(
        &self,
        task_id: Uuid,
        priority: i32,
    ) -> anyhow::Result<Option<Task>> {
        let changed = sqlx::query("UPDATE tasks SET priority = $1, updated_at = $2 WHERE id = $3")
            .bind(priority)
            .bind(Utc::now())
            .bind(task_id)
            .execute(&self.pool)
            .await?
            .rows_affected();

        if changed == 0 {
            return Ok(None);
        }

        self.get_task(task_id).await
    }

    pub async fn update_task(
        &self,
        task_id: Uuid,
        status: String,
        result_summary: Option<String>,
    ) -> anyhow::Result<Option<Task>> {
        if status == "done" {
            let gate = self.completion_gate(task_id).await?;
            if !gate.passing_evidence {
                anyhow::bail!("cannot mark task done without passing evidence");
            }
            if !gate.latest_review_ok {
                anyhow::bail!("cannot mark task done without an OK review");
            }
        }

        let changed = sqlx::query(
            "UPDATE tasks SET status = $1, result_summary = $2, updated_at = $3 WHERE id = $4",
        )
        .bind(&status)
        .bind(&result_summary)
        .bind(Utc::now())
        .bind(task_id)
        .execute(&self.pool)
        .await?
        .rows_affected();

        if changed == 0 {
            return Ok(None);
        }

        self.get_task(task_id).await
    }

    pub async fn add_memory(
        &self,
        project_id: Uuid,
        mut agent: String,
        mut kind: String,
        mut title: String,
        mut content: String,
        importance: u8,
    ) -> anyhow::Result<Memory> {
        let organization_id = defense::organization_for_project(&self.pool, project_id).await;
        {
            let mut fields: Vec<&mut String> =
                vec![&mut agent, &mut kind, &mut title, &mut content];
            defense::defend_fields(&self.pool, organization_id, None, &mut fields).await?;
        }
        let now = Utc::now();
        let memory = Memory {
            id: Uuid::new_v4(),
            project_id,
            agent,
            kind,
            title,
            content,
            importance,
            status: "draft".into(),
            version: 1,
            reviewer: None,
            created_at: now,
            updated_at: now,
        };

        // A memory written by the API is unverified text: it starts as a draft, at version 1,
        // with no reviewer. Only a governance change moves it to approved.
        sqlx::query(
            "INSERT INTO memories (id, project_id, agent, kind, title, content, importance, status, version, reviewer, created_at, updated_at) VALUES ($1, $2, $3, $4, $5, $6, $7, 'draft', 1, NULL, $8, $8)",
        )
        .bind(memory.id)
        .bind(memory.project_id)
        .bind(&memory.agent)
        .bind(&memory.kind)
        .bind(&memory.title)
        .bind(&memory.content)
        .bind(memory.importance as i32)
        .bind(now)
        .execute(&self.pool)
        .await?;

        Ok(memory)
    }

    pub async fn search_memories(
        &self,
        project_id: Uuid,
        query: Option<String>,
        include_draft: bool,
    ) -> anyhow::Result<Vec<Memory>> {
        let pattern = format!("%{}%", query.unwrap_or_default());
        let sql = memory_search_sql(include_draft);
        let rows = sqlx::query(&sql)
            .bind(project_id)
            .bind(pattern)
            .fetch_all(&self.pool)
            .await?;

        rows.into_iter().map(map_memory).collect()
    }

    /// Sets the governance of one memory that belongs to `project_id`.
    /// Returns `Ok(None)` when no such row exists in that project, and an error for a bad status.
    pub async fn update_memory_governance(
        &self,
        project_id: Uuid,
        memory_id: Uuid,
        status: String,
        reviewer: Option<String>,
    ) -> anyhow::Result<Option<Memory>> {
        if !memory_status_is_valid(&status) {
            anyhow::bail!("invalid memory status: {status}");
        }

        let current: Option<i32> =
            sqlx::query_scalar("SELECT version FROM memories WHERE id = $1 AND project_id = $2")
                .bind(memory_id)
                .bind(project_id)
                .fetch_optional(&self.pool)
                .await?;

        let Some(current) = current else {
            return Ok(None);
        };

        sqlx::query(
            "UPDATE memories SET status = $1, reviewer = $2, version = $3, updated_at = $4 WHERE id = $5 AND project_id = $6",
        )
        .bind(&status)
        .bind(&reviewer)
        .bind(next_memory_version(current))
        .bind(Utc::now())
        .bind(memory_id)
        .bind(project_id)
        .execute(&self.pool)
        .await?;

        self.get_memory(project_id, memory_id).await
    }

    pub async fn get_memory(
        &self,
        project_id: Uuid,
        memory_id: Uuid,
    ) -> anyhow::Result<Option<Memory>> {
        let sql =
            format!("SELECT {MEMORY_COLUMNS} FROM memories WHERE id = $1 AND project_id = $2");
        let row = sqlx::query(&sql)
            .bind(memory_id)
            .bind(project_id)
            .fetch_optional(&self.pool)
            .await?;

        row.map(map_memory).transpose()
    }

    pub async fn append_event(
        &self,
        run_id: Uuid,
        agent: String,
        kind: String,
        payload: Value,
    ) -> anyhow::Result<SwarmEvent> {
        let created_at = Utc::now();

        let id: i64 = sqlx::query_scalar(
            "INSERT INTO events (run_id, agent, kind, payload, created_at) VALUES ($1, $2, $3, $4, $5) RETURNING id",
        )
        .bind(run_id)
        .bind(&agent)
        .bind(&kind)
        .bind(&payload)
        .bind(created_at)
        .fetch_one(&self.pool)
        .await?;

        let event = SwarmEvent {
            id: id as u64,
            run_id,
            agent,
            kind,
            payload,
            created_at,
        };

        let _ = self.event_tx.send(event.clone());
        Ok(event)
    }

    pub async fn events_since(&self, run_id: Uuid, since: u64) -> anyhow::Result<Vec<SwarmEvent>> {
        let rows = sqlx::query(
            "SELECT id, run_id, agent, kind, payload, created_at FROM events WHERE run_id = $1 AND id > $2 ORDER BY id ASC",
        )
        .bind(run_id)
        .bind(since as i64)
        .fetch_all(&self.pool)
        .await?;

        rows.into_iter().map(map_event).collect()
    }

    /// All events of several runs in one query, grouped by run and oldest first.
    pub async fn events_by_run(
        &self,
        run_ids: &[Uuid],
    ) -> anyhow::Result<HashMap<Uuid, Vec<SwarmEvent>>> {
        let mut grouped: HashMap<Uuid, Vec<SwarmEvent>> = HashMap::new();
        if run_ids.is_empty() {
            return Ok(grouped);
        }
        let rows = sqlx::query(
            "SELECT id, run_id, agent, kind, payload, created_at FROM events WHERE run_id = ANY($1) ORDER BY id ASC",
        )
        .bind(run_ids)
        .fetch_all(&self.pool)
        .await?;
        for row in rows {
            let event = map_event(row)?;
            grouped.entry(event.run_id).or_default().push(event);
        }
        Ok(grouped)
    }

    #[allow(clippy::too_many_arguments)] // Store boundary mirrors the persisted columns.
    /// Reads the two facts that decide whether a task may be marked done: any passing evidence,
    /// and the verdict of the latest review.
    pub async fn completion_gate(&self, task_id: Uuid) -> anyhow::Result<CompletionGate> {
        let row: (bool, Option<String>) = sqlx::query_as(
            "SELECT EXISTS(SELECT 1 FROM evidence_records WHERE task_id = $1 AND passed = true), \
                    (SELECT verdict FROM task_reviews WHERE task_id = $1 ORDER BY created_at DESC LIMIT 1)",
        )
        .bind(task_id)
        .fetch_one(&self.pool)
        .await?;
        Ok(CompletionGate {
            passing_evidence: row.0,
            latest_review_ok: row.1.as_deref() == Some("ok"),
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn create_review(
        &self,
        organization_id: Uuid,
        task_id: Uuid,
        run_id: Uuid,
        reviewer: String,
        reviewer_member_id: Option<Uuid>,
        verdict: String,
        score: Option<i64>,
        reviewer_model: Option<String>,
        notes: String,
        files: Vec<String>,
    ) -> anyhow::Result<TaskReview> {
        let review = TaskReview {
            id: Uuid::new_v4(),
            task_id,
            run_id,
            reviewer,
            reviewer_member_id,
            verdict,
            score,
            reviewer_model,
            notes,
            files,
            created_at: Utc::now(),
        };
        let files = serde_json::to_value(&review.files)?;
        sqlx::query(
            "INSERT INTO task_reviews (id, organization_id, task_id, run_id, reviewer, reviewer_member_id, verdict, score, reviewer_model, notes, files, created_at) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12)",
        )
        .bind(review.id)
        .bind(organization_id)
        .bind(review.task_id)
        .bind(review.run_id)
        .bind(&review.reviewer)
        .bind(review.reviewer_member_id)
        .bind(&review.verdict)
        .bind(review.score)
        .bind(&review.reviewer_model)
        .bind(&review.notes)
        .bind(&files)
        .bind(review.created_at)
        .execute(&self.pool)
        .await?;
        Ok(review)
    }

    /// Stores the outcome of one finished task for worker model routing. The project and
    /// organization come from the task's run, so callers cannot cross a project boundary here.
    #[allow(clippy::too_many_arguments)]
    pub async fn record_task_outcome(
        &self,
        task_id: Uuid,
        worker_model: &str,
        attempts: i32,
        verify_exit_code: Option<i32>,
        verify_passed: bool,
        passed_first_attempt: bool,
        seconds: f64,
        cost_usd: Option<f64>,
        role: &str,
    ) -> anyhow::Result<()> {
        sqlx::query(
            "INSERT INTO task_model_outcomes \
             (id, organization_id, project_id, run_id, task_id, worker_model, attempts, verify_exit_code, verify_passed, passed_first_attempt, seconds, cost_usd, role, created_at) \
             SELECT $1, p.organization_id, r.project_id, r.id, t.id, $2, $3, $4, $5, $6, $7, $8, $10, now() \
             FROM tasks t JOIN runs r ON r.id = t.run_id JOIN projects p ON p.id = r.project_id \
             WHERE t.id = $9 \
             ON CONFLICT (task_id) DO UPDATE SET \
               worker_model = EXCLUDED.worker_model, attempts = EXCLUDED.attempts, \
               verify_exit_code = EXCLUDED.verify_exit_code, verify_passed = EXCLUDED.verify_passed, \
               passed_first_attempt = EXCLUDED.passed_first_attempt, seconds = EXCLUDED.seconds, \
               cost_usd = EXCLUDED.cost_usd, role = EXCLUDED.role, created_at = EXCLUDED.created_at",
        )
        .bind(Uuid::new_v4())
        .bind(worker_model)
        .bind(attempts)
        .bind(verify_exit_code)
        .bind(verify_passed)
        .bind(passed_first_attempt)
        .bind(seconds)
        .bind(cost_usd)
        .bind(task_id)
        .bind(role)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// First-attempt history of every worker model for one role, counted twice: inside the project
    /// and across the whole organization. The router decides which of the two it trusts.
    pub async fn role_model_history(
        &self,
        organization_id: Uuid,
        project_id: Uuid,
        role: &str,
    ) -> anyhow::Result<Vec<RoleModelHistory>> {
        let rows = sqlx::query(
            "SELECT worker_model, \
                    COUNT(*)::bigint, \
                    COUNT(*) FILTER (WHERE passed_first_attempt)::bigint, \
                    COUNT(*) FILTER (WHERE project_id = $2)::bigint, \
                    COUNT(*) FILTER (WHERE project_id = $2 AND passed_first_attempt)::bigint \
             FROM task_model_outcomes \
             WHERE organization_id = $1 AND role = $3 \
             GROUP BY worker_model \
             ORDER BY worker_model",
        )
        .bind(organization_id)
        .bind(project_id)
        .bind(role)
        .fetch_all(&self.pool)
        .await?;
        let mut history = Vec::with_capacity(rows.len());
        for row in rows {
            history.push(RoleModelHistory {
                model: row.try_get(0)?,
                organization_tasks: row.try_get::<i64, _>(1)?.max(0) as u64,
                organization_passed: row.try_get::<i64, _>(2)?.max(0) as u64,
                project_tasks: row.try_get::<i64, _>(3)?.max(0) as u64,
                project_passed: row.try_get::<i64, _>(4)?.max(0) as u64,
            });
        }
        Ok(history)
    }

    /// Pass rate per worker model for one project, ordered by model name.
    pub async fn project_model_stats(
        &self,
        project_id: Uuid,
    ) -> anyhow::Result<Vec<ModelPassRate>> {
        let rows = sqlx::query(
            "SELECT worker_model, \
                    COUNT(*)::bigint, \
                    COUNT(*) FILTER (WHERE passed_first_attempt)::bigint, \
                    COUNT(*) FILTER (WHERE verify_passed)::bigint, \
                    AVG(attempts)::float8, \
                    COALESCE(SUM(seconds), 0)::float8, \
                    AVG(seconds)::float8, \
                    SUM(cost_usd)::float8 \
             FROM task_model_outcomes \
             WHERE project_id = $1 \
             GROUP BY worker_model \
             ORDER BY worker_model",
        )
        .bind(project_id)
        .fetch_all(&self.pool)
        .await?;
        let mut stats = Vec::with_capacity(rows.len());
        for row in rows {
            let tasks: i64 = row.try_get(1)?;
            let passed_first_attempt: i64 = row.try_get(2)?;
            let tasks = tasks.max(0) as u64;
            let passed_first_attempt = passed_first_attempt.max(0) as u64;
            stats.push(ModelPassRate {
                model: row.try_get(0)?,
                tasks,
                passed_first_attempt,
                pass_rate: if tasks == 0 {
                    0.0
                } else {
                    passed_first_attempt as f64 / tasks as f64
                },
                verify_passed: row.try_get::<i64, _>(3)?.max(0) as u64,
                average_attempts: row.try_get(4)?,
                total_seconds: row.try_get(5)?,
                average_seconds: row.try_get(6)?,
                total_cost_usd: row.try_get(7)?,
            });
        }
        Ok(stats)
    }

    pub async fn list_reviews(&self, task_id: Uuid) -> anyhow::Result<Vec<TaskReview>> {
        let rows = sqlx::query(
            "SELECT id, task_id, run_id, reviewer, reviewer_member_id, verdict, score::bigint, reviewer_model, notes, files, created_at FROM task_reviews WHERE task_id = $1 ORDER BY created_at DESC",
        )
        .bind(task_id)
        .fetch_all(&self.pool)
        .await?;
        rows.into_iter()
            .map(|row| {
                let files: serde_json::Value = row.try_get(9)?;
                Ok(TaskReview {
                    id: row.try_get(0)?,
                    task_id: row.try_get(1)?,
                    run_id: row.try_get(2)?,
                    reviewer: row.try_get(3)?,
                    reviewer_member_id: row.try_get(4)?,
                    verdict: row.try_get(5)?,
                    score: row.try_get(6)?,
                    reviewer_model: row.try_get(7)?,
                    notes: row.try_get(8)?,
                    files: serde_json::from_value(files)?,
                    created_at: row.try_get(10)?,
                })
            })
            .collect()
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn create_evidence(
        &self,
        task_id: Uuid,
        run_id: Uuid,
        commit_sha: String,
        commands: Vec<String>,
        exit_codes: Vec<i32>,
        test_report: String,
        artifact_url: Option<String>,
        passed: bool,
    ) -> anyhow::Result<EvidenceRecord> {
        let evidence = EvidenceRecord {
            id: Uuid::new_v4(),
            task_id,
            run_id,
            commit_sha,
            commands,
            exit_codes,
            test_report,
            artifact_url,
            passed,
            created_at: Utc::now(),
        };

        sqlx::query(
            "INSERT INTO evidence_records (id, task_id, run_id, commit_sha, commands, exit_codes, test_report, artifact_url, passed, created_at) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)",
        )
        .bind(evidence.id)
        .bind(evidence.task_id)
        .bind(evidence.run_id)
        .bind(&evidence.commit_sha)
        .bind(serde_json::to_value(&evidence.commands)?)
        .bind(serde_json::to_value(&evidence.exit_codes)?)
        .bind(&evidence.test_report)
        .bind(&evidence.artifact_url)
        .bind(evidence.passed)
        .bind(evidence.created_at)
        .execute(&self.pool)
        .await?;

        Ok(evidence)
    }

    pub async fn list_evidence(&self, task_id: Uuid) -> anyhow::Result<Vec<EvidenceRecord>> {
        let rows = sqlx::query(
            "SELECT id, task_id, run_id, commit_sha, commands, exit_codes, test_report, artifact_url, passed, created_at FROM evidence_records WHERE task_id = $1 ORDER BY created_at DESC",
        )
        .bind(task_id)
        .fetch_all(&self.pool)
        .await?;

        rows.into_iter().map(map_evidence).collect()
    }

    pub async fn project_tree(&self, project_id: Uuid) -> anyhow::Result<ProjectTree> {
        let runs = self.list_runs(project_id).await?;

        let memory_count =
            sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM memories WHERE project_id = $1")
                .bind(project_id)
                .fetch_one(&self.pool)
                .await?;

        let mut run_nodes = Vec::new();

        for run in runs {
            let tasks = self.list_tasks(run.id).await?;
            let mut agents: Vec<AgentNode> = Vec::new();

            for task in tasks {
                if let Some(node) = agents.iter_mut().find(|node| node.agent == task.agent) {
                    node.tasks.push(task);
                } else {
                    agents.push(AgentNode {
                        agent: task.agent.clone(),
                        tasks: vec![task],
                    });
                }
            }

            let event_count =
                sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM events WHERE run_id = $1")
                    .bind(run.id)
                    .fetch_one(&self.pool)
                    .await?;

            run_nodes.push(RunNode {
                event_count: event_count as usize,
                memory_count: memory_count as usize,
                run,
                agents,
            });
        }

        Ok(ProjectTree {
            project_id,
            runs: run_nodes,
        })
    }
}

fn json_value<T: DeserializeOwned>(value: Value) -> anyhow::Result<T> {
    Ok(serde_json::from_value(value)?)
}

fn map_run(row: sqlx::postgres::PgRow) -> anyhow::Result<Run> {
    Ok(Run {
        id: row.try_get(0)?,
        project_id: row.try_get(1)?,
        goal: row.try_get(2)?,
        status: row.try_get(3)?,
        current_round: row.try_get::<i32, _>(4)? as u32,
        team_version_id: row.try_get(5)?,
        budget_reserved_cents: row.try_get(6)?,
        created_at: row.try_get(7)?,
        updated_at: row.try_get(8)?,
    })
}

fn map_task(row: sqlx::postgres::PgRow) -> anyhow::Result<Task> {
    let status: String = row.try_get(4)?;
    let result_summary: Option<String> = row.try_get(7)?;
    let facts = crate::evidence_stages::StageFacts {
        has_attempt: row.try_get(11)?,
        attempt_done: row.try_get(12)?,
        has_evidence: row.try_get(13)?,
        passing_evidence: row.try_get(14)?,
    };
    let stages = crate::evidence_stages::task_stages(&status, result_summary.as_deref(), facts);
    Ok(Task {
        id: row.try_get(0)?,
        run_id: row.try_get(1)?,
        agent: row.try_get(2)?,
        title: row.try_get(3)?,
        status,
        depends_on: json_value(row.try_get(5)?)?,
        acceptance_criteria: row.try_get(6)?,
        result_summary,
        created_at: row.try_get(8)?,
        updated_at: row.try_get(9)?,
        priority: row.try_get(10)?,
        plan_not_run: stages.plan_not_run,
        code_reported_done: stages.code_reported_done,
        test_verified: stages.test_verified,
    })
}

fn map_memory(row: sqlx::postgres::PgRow) -> anyhow::Result<Memory> {
    Ok(Memory {
        id: row.try_get(0)?,
        project_id: row.try_get(1)?,
        agent: row.try_get(2)?,
        kind: row.try_get(3)?,
        title: row.try_get(4)?,
        content: row.try_get(5)?,
        importance: row.try_get::<i32, _>(6)? as u8,
        status: row.try_get(7)?,
        version: row.try_get(8)?,
        reviewer: row.try_get(9)?,
        created_at: row.try_get(10)?,
        updated_at: row.try_get(11)?,
    })
}

fn map_event(row: sqlx::postgres::PgRow) -> anyhow::Result<SwarmEvent> {
    Ok(SwarmEvent {
        id: row.try_get::<i64, _>(0)? as u64,
        run_id: row.try_get(1)?,
        agent: row.try_get(2)?,
        kind: row.try_get(3)?,
        payload: row.try_get(4)?,
        created_at: row.try_get(5)?,
    })
}

fn map_evidence(row: sqlx::postgres::PgRow) -> anyhow::Result<EvidenceRecord> {
    Ok(EvidenceRecord {
        id: row.try_get(0)?,
        task_id: row.try_get(1)?,
        run_id: row.try_get(2)?,
        commit_sha: row.try_get(3)?,
        commands: json_value(row.try_get(4)?)?,
        exit_codes: json_value(row.try_get(5)?)?,
        test_report: row.try_get(6)?,
        artifact_url: row.try_get(7)?,
        passed: row.try_get(8)?,
        created_at: row.try_get(9)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    // The store functions themselves need Postgres; these tests cover the parts that decide
    // what the database query means, so the governance rules are checked without a database.

    #[test]
    fn draft_memories_are_excluded_by_default() {
        let sql = memory_search_sql(false);
        assert!(
            sql.contains("status = 'approved'"),
            "the default search must filter to approved memories: {sql}"
        );
    }

    #[test]
    fn include_draft_drops_the_status_filter() {
        let sql = memory_search_sql(true);
        assert!(
            !sql.contains("status = "),
            "include_draft must not filter by status: {sql}"
        );
    }

    #[test]
    fn the_search_keeps_importance_then_created_at_ordering() {
        let sql = memory_search_sql(false);
        assert!(sql.contains("ORDER BY importance DESC, created_at DESC"));
    }

    #[test]
    fn the_search_selects_the_governance_columns() {
        let sql = memory_search_sql(false);
        for column in ["status", "version", "reviewer", "updated_at"] {
            assert!(sql.contains(column), "missing column {column}: {sql}");
        }
    }
}
