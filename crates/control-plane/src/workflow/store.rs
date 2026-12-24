use chrono::{Duration, Utc};
use sqlx::{PgPool, Row};
use uuid::Uuid;

use super::models::WorkflowExecution;

const COLUMNS: &str = "id, run_id, task_id, workflow_type, status, attempt, max_attempts, timeout_seconds, next_run_at, approval_required, approved_by, last_error, idempotency_key, created_at, updated_at, approval_reason";

#[derive(Clone)]
pub struct WorkflowStore {
    pool: PgPool,
}

impl WorkflowStore {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    #[allow(clippy::too_many_arguments)] // Store boundary mirrors the persisted columns.
    pub async fn create(
        &self,
        run_id: Uuid,
        task_id: Option<Uuid>,
        workflow_type: String,
        max_attempts: u32,
        timeout_seconds: u64,
        approval_required: bool,
        approval_reason: Option<String>,
        idempotency_key: Option<String>,
    ) -> anyhow::Result<WorkflowExecution> {
        if !super::models::approval_reason_is_valid(approval_required, approval_reason.as_deref()) {
            anyhow::bail!("an approval needs a stated reason, and a reason needs an approval");
        }
        if let Some(key) = &idempotency_key {
            if let Some(existing) = self.get_by_idempotency_key(run_id, key).await? {
                return Ok(existing);
            }
        }

        let now = Utc::now();
        let workflow = WorkflowExecution {
            id: Uuid::new_v4(),
            run_id,
            task_id,
            workflow_type,
            status: "queued".into(),
            attempt: 0,
            max_attempts,
            timeout_seconds,
            next_run_at: Some(now),
            approval_required,
            approval_reason,
            approved_by: None,
            last_error: None,
            idempotency_key,
            created_at: now,
            updated_at: now,
        };

        let insert = sqlx::query(
            "INSERT INTO workflow_executions (id, run_id, task_id, workflow_type, status, attempt, max_attempts, timeout_seconds, next_run_at, approval_required, approved_by, last_error, idempotency_key, created_at, updated_at, approval_reason) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16)",
        )
        .bind(workflow.id)
        .bind(workflow.run_id)
        .bind(workflow.task_id)
        .bind(&workflow.workflow_type)
        .bind(&workflow.status)
        .bind(workflow.attempt as i32)
        .bind(workflow.max_attempts as i32)
        .bind(workflow.timeout_seconds as i32)
        .bind(workflow.next_run_at)
        .bind(workflow.approval_required)
        .bind(&workflow.approved_by)
        .bind(&workflow.last_error)
        .bind(&workflow.idempotency_key)
        .bind(workflow.created_at)
        .bind(workflow.updated_at)
        .bind(&workflow.approval_reason)
        .execute(&self.pool)
        .await;

        match insert {
            Ok(_) => Ok(workflow),
            Err(error) => {
                // Two retries raced past the lookup above. The per-run unique index picked the
                // winner; return its row instead of failing the loser.
                let lost_race = error
                    .as_database_error()
                    .is_some_and(|db| db.code().as_deref() == Some("23505"));
                if lost_race {
                    if let Some(key) = &workflow.idempotency_key {
                        if let Some(existing) = self.get_by_idempotency_key(run_id, key).await? {
                            return Ok(existing);
                        }
                    }
                }
                Err(error.into())
            }
        }
    }

    pub async fn get_by_idempotency_key(
        &self,
        run_id: Uuid,
        idempotency_key: &str,
    ) -> anyhow::Result<Option<WorkflowExecution>> {
        let sql = format!(
            "SELECT {COLUMNS} FROM workflow_executions WHERE run_id = $1 AND idempotency_key = $2"
        );
        let row = sqlx::query(&sql)
            .bind(run_id)
            .bind(idempotency_key)
            .fetch_optional(&self.pool)
            .await?;

        row.map(map_workflow).transpose()
    }

    pub async fn list(&self, run_id: Uuid) -> anyhow::Result<Vec<WorkflowExecution>> {
        let sql = format!(
            "SELECT {COLUMNS} FROM workflow_executions WHERE run_id = $1 ORDER BY created_at DESC"
        );
        let rows = sqlx::query(&sql).bind(run_id).fetch_all(&self.pool).await?;

        rows.into_iter().map(map_workflow).collect()
    }

    pub async fn get(&self, workflow_id: Uuid) -> anyhow::Result<Option<WorkflowExecution>> {
        let sql = format!("SELECT {COLUMNS} FROM workflow_executions WHERE id = $1");
        let row = sqlx::query(&sql)
            .bind(workflow_id)
            .fetch_optional(&self.pool)
            .await?;

        row.map(map_workflow).transpose()
    }

    /// Claims the oldest due workflow of one organization. The queue is shared, the claim is not.
    pub async fn claim_next(
        &self,
        organization_id: Uuid,
        visible: Option<Vec<Uuid>>,
    ) -> anyhow::Result<Option<WorkflowExecution>> {
        let claimed_id: Option<Uuid> = sqlx::query_scalar(
            "UPDATE workflow_executions SET status = 'running', attempt = attempt + 1, next_run_at = now() + make_interval(secs => timeout_seconds::double precision), updated_at = now() WHERE id = (SELECT w.id FROM workflow_executions w JOIN runs r ON r.id = w.run_id JOIN projects p ON p.id = r.project_id WHERE p.organization_id = $1 AND ($2::uuid[] IS NULL OR p.id = ANY($2)) AND w.status = 'queued' AND (w.next_run_at IS NULL OR w.next_run_at <= now()) ORDER BY w.next_run_at ASC LIMIT 1 FOR UPDATE OF w SKIP LOCKED) RETURNING id",
        )
        .bind(organization_id)
        .bind(visible)
        .fetch_optional(&self.pool)
        .await?;

        self.claimed(claimed_id).await
    }

    /// Claims one workflow by id. The caller has already checked that it may reach it.
    pub async fn claim_by_id(
        &self,
        workflow_id: Uuid,
    ) -> anyhow::Result<Option<WorkflowExecution>> {
        let claimed_id: Option<Uuid> = sqlx::query_scalar(
            "UPDATE workflow_executions SET status = 'running', attempt = attempt + 1, next_run_at = now() + make_interval(secs => timeout_seconds::double precision), updated_at = now() WHERE id = $1 AND status = 'queued' AND (next_run_at IS NULL OR next_run_at <= now()) RETURNING id",
        )
        .bind(workflow_id)
        .fetch_optional(&self.pool)
        .await?;

        self.claimed(claimed_id).await
    }

    async fn claimed(&self, claimed_id: Option<Uuid>) -> anyhow::Result<Option<WorkflowExecution>> {
        let workflow = match claimed_id {
            Some(id) => self.get(id).await?,
            None => return Ok(None),
        };

        if let Some(task_id) = workflow.as_ref().and_then(|workflow| workflow.task_id) {
            self.set_task_status(Some(task_id), "running", None).await?;
        }

        Ok(workflow)
    }

    /// Requeues the timed out workflows. `None` is the server's own sweep over every organization.
    pub async fn recover_stale(&self, organization_id: Option<Uuid>) -> anyhow::Result<u64> {
        let changed = sqlx::query(
            "UPDATE workflow_executions SET status = 'queued', next_run_at = now(), last_error = 'recovered after timeout', updated_at = now() WHERE status = 'running' AND next_run_at <= now() AND ($1::uuid IS NULL OR run_id IN (SELECT r.id FROM runs r JOIN projects p ON p.id = r.project_id WHERE p.organization_id = $1))",
        )
        .bind(organization_id)
        .execute(&self.pool)
        .await?
        .rows_affected();

        Ok(changed)
    }

    pub async fn complete(
        &self,
        workflow_id: Uuid,
        result_summary: String,
        attempt: u32,
    ) -> anyhow::Result<Option<WorkflowExecution>> {
        let Some(current) = self.get(workflow_id).await? else {
            return Ok(None);
        };

        if !can_complete(&current, attempt) {
            return Ok(None);
        }

        let status = if current.approval_required {
            "waiting_approval"
        } else {
            "completed"
        };

        let changed = sqlx::query(
            "UPDATE workflow_executions SET status = $1, last_error = NULL, updated_at = $2 WHERE id = $3 AND status = 'running' AND attempt = $4",
        )
        .bind(status)
        .bind(Utc::now())
        .bind(workflow_id)
        .bind(attempt as i32)
        .execute(&self.pool)
        .await?
        .rows_affected();

        if changed == 0 {
            return Ok(None);
        }

        if current.task_id.is_some() {
            let task_status = if current.approval_required {
                "waiting_approval"
            } else {
                "done"
            };

            self.set_task_status(current.task_id, task_status, Some(&result_summary))
                .await?;
        }

        self.get(workflow_id).await
    }

    pub async fn fail(
        &self,
        workflow_id: Uuid,
        error: String,
        attempt: u32,
    ) -> anyhow::Result<Option<WorkflowExecution>> {
        let Some(current) = self.get(workflow_id).await? else {
            return Ok(None);
        };

        if !can_fail(&current, attempt) {
            return Ok(None);
        }

        let retrying = current.attempt < current.max_attempts;
        let (status, next_run_at) = if retrying {
            (
                "queued".to_string(),
                Some(Utc::now() + Duration::seconds(retry_backoff_seconds(current.attempt))),
            )
        } else {
            ("failed".to_string(), None)
        };

        sqlx::query(
            "UPDATE workflow_executions SET status = $1, next_run_at = $2, last_error = $3, updated_at = $4 WHERE id = $5 AND attempt = $6",
        )
        .bind(&status)
        .bind(next_run_at)
        .bind(&error)
        .bind(Utc::now())
        .bind(workflow_id)
        .bind(attempt as i32)
        .execute(&self.pool)
        .await?;

        if let Some(task_id) = current.task_id {
            if retrying {
                self.set_task_status(Some(task_id), "running", Some(&error))
                    .await?;
            } else {
                let task_status = final_failure_task_status(&current.workflow_type);
                self.set_task_status(Some(task_id), task_status, Some(&error))
                    .await?;

                if !is_escalation(&current.workflow_type) {
                    self.create(
                        current.run_id,
                        Some(task_id),
                        format!("escalation:{task_id}"),
                        current.max_attempts,
                        current.timeout_seconds,
                        true,
                        Some(format!(
                            "attempt {attempt} failed: {error}; the escalation needs an owner"
                        )),
                        Some(format!("{}-escalation-{task_id}", current.run_id)),
                    )
                    .await?;
                }
            }
        }

        self.get(workflow_id).await
    }

    pub async fn pause(&self, workflow_id: Uuid) -> anyhow::Result<Option<WorkflowExecution>> {
        let current = self.get(workflow_id).await?;

        sqlx::query(
            "UPDATE workflow_executions SET status = 'paused', updated_at = $1 WHERE id = $2 AND status IN ('queued', 'running', 'waiting_approval')",
        )
        .bind(Utc::now())
        .bind(workflow_id)
        .execute(&self.pool)
        .await?;

        if let Some(task_id) = current.and_then(|workflow| workflow.task_id) {
            self.set_task_status(Some(task_id), "paused", Some("workflow paused"))
                .await?;
        }

        self.get(workflow_id).await
    }

    pub async fn resume(&self, workflow_id: Uuid) -> anyhow::Result<Option<WorkflowExecution>> {
        let current = self.get(workflow_id).await?;

        sqlx::query(
            "UPDATE workflow_executions SET status = 'queued', next_run_at = now(), updated_at = now() WHERE id = $1 AND status = 'paused'",
        )
        .bind(workflow_id)
        .execute(&self.pool)
        .await?;

        if let Some(task_id) = current.and_then(|workflow| workflow.task_id) {
            self.set_task_status(Some(task_id), "pending", Some("workflow resumed"))
                .await?;
        }

        self.get(workflow_id).await
    }

    pub async fn approve(
        &self,
        workflow_id: Uuid,
        approved_by: String,
    ) -> anyhow::Result<Option<WorkflowExecution>> {
        let current = self.get(workflow_id).await?;

        sqlx::query(
            "UPDATE workflow_executions SET status = 'completed', approved_by = $1, updated_at = $2 WHERE id = $3 AND status = 'waiting_approval'",
        )
        .bind(approved_by)
        .bind(Utc::now())
        .bind(workflow_id)
        .execute(&self.pool)
        .await?;

        if let Some(task_id) = current.and_then(|workflow| workflow.task_id) {
            self.set_task_status(Some(task_id), "done", Some("workflow approved"))
                .await?;
        }

        self.get(workflow_id).await
    }

    pub async fn cancel(&self, workflow_id: Uuid) -> anyhow::Result<Option<WorkflowExecution>> {
        let current = self.get(workflow_id).await?;

        sqlx::query(
            "UPDATE workflow_executions SET status = 'cancelled', updated_at = $1 WHERE id = $2 AND status NOT IN ('completed', 'cancelled')",
        )
        .bind(Utc::now())
        .bind(workflow_id)
        .execute(&self.pool)
        .await?;

        if let Some(task_id) = current.and_then(|workflow| workflow.task_id) {
            self.set_task_status(Some(task_id), "cancelled", Some("workflow cancelled"))
                .await?;
        }

        self.get(workflow_id).await
    }

    async fn set_task_status(
        &self,
        task_id: Option<Uuid>,
        status: &str,
        result_summary: Option<&str>,
    ) -> anyhow::Result<()> {
        let Some(task_id) = task_id else {
            return Ok(());
        };

        sqlx::query(
            "UPDATE tasks SET status = $1, result_summary = COALESCE($2, result_summary), updated_at = now() WHERE id = $3",
        )
        .bind(status)
        .bind(result_summary)
        .bind(task_id)
        .execute(&self.pool)
        .await?;

        Ok(())
    }
}

fn can_complete(workflow: &WorkflowExecution, attempt: u32) -> bool {
    workflow.status == "running" && workflow.attempt == attempt
}

fn can_fail(workflow: &WorkflowExecution, attempt: u32) -> bool {
    workflow.status == "running" && workflow.attempt == attempt
}

fn retry_backoff_seconds(attempt: u32) -> i64 {
    30i64 * 2i64.pow(attempt.min(6))
}

fn is_escalation(workflow_type: &str) -> bool {
    workflow_type.starts_with("escalation:")
}

fn final_failure_task_status(workflow_type: &str) -> &'static str {
    if is_escalation(workflow_type) {
        "failed"
    } else {
        "escalation_required"
    }
}

fn map_workflow(row: sqlx::postgres::PgRow) -> anyhow::Result<WorkflowExecution> {
    Ok(WorkflowExecution {
        id: row.try_get(0)?,
        run_id: row.try_get(1)?,
        task_id: row.try_get(2)?,
        workflow_type: row.try_get(3)?,
        status: row.try_get(4)?,
        attempt: row.try_get::<i32, _>(5)? as u32,
        max_attempts: row.try_get::<i32, _>(6)? as u32,
        timeout_seconds: row.try_get::<i32, _>(7)? as u64,
        next_run_at: row.try_get(8)?,
        approval_required: row.try_get(9)?,
        approved_by: row.try_get(10)?,
        last_error: row.try_get(11)?,
        idempotency_key: row.try_get(12)?,
        created_at: row.try_get(13)?,
        updated_at: row.try_get(14)?,
        approval_reason: row.try_get(15)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn workflow(status: &str, attempt: u32) -> WorkflowExecution {
        let now = Utc::now();
        WorkflowExecution {
            id: Uuid::nil(),
            run_id: Uuid::nil(),
            task_id: None,
            workflow_type: "task:00000000-0000-0000-0000-000000000000".into(),
            status: status.into(),
            attempt,
            max_attempts: 3,
            timeout_seconds: 900,
            next_run_at: Some(now),
            approval_required: false,
            approval_reason: None,
            approved_by: None,
            last_error: None,
            idempotency_key: None,
            created_at: now,
            updated_at: now,
        }
    }

    #[test]
    fn stale_attempt_cannot_complete_workflow() {
        let workflow = workflow("running", 2);
        assert!(!can_complete(&workflow, 1));
    }

    #[test]
    fn stale_attempt_cannot_fail_workflow() {
        let workflow = workflow("running", 2);
        assert!(!can_fail(&workflow, 1));
    }

    #[test]
    fn completed_workflow_cannot_complete_again() {
        let workflow = workflow("completed", 1);
        assert!(!can_complete(&workflow, 1));
    }

    #[test]
    fn failed_workflow_cannot_fail_again() {
        let workflow = workflow("failed", 1);
        assert!(!can_fail(&workflow, 1));
    }

    #[test]
    fn current_running_attempt_can_complete() {
        let workflow = workflow("running", 1);
        assert!(can_complete(&workflow, 1));
    }

    #[test]
    fn current_running_attempt_can_fail() {
        let workflow = workflow("running", 1);
        assert!(can_fail(&workflow, 1));
    }

    #[test]
    fn workflow_timestamps_are_preserved() {
        let workflow = workflow("running", 1);
        assert_eq!(workflow.created_at, workflow.updated_at);
    }

    #[test]
    fn retry_backoff_grows_exponentially() {
        assert_eq!(retry_backoff_seconds(0), 30);
        assert_eq!(retry_backoff_seconds(1), 60);
        assert_eq!(retry_backoff_seconds(2), 120);
        assert_eq!(retry_backoff_seconds(10), 1920);
    }

    #[test]
    fn normal_task_failure_requires_escalation() {
        assert_eq!(
            final_failure_task_status("task:00000000-0000-0000-0000-000000000000"),
            "escalation_required"
        );
    }

    #[test]
    fn escalation_failure_marks_task_failed() {
        assert_eq!(
            final_failure_task_status("escalation:00000000-0000-0000-0000-000000000000"),
            "failed"
        );
    }
}
