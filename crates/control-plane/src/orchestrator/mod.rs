pub mod api;
pub mod browser_executor;
mod calibration;
pub mod chat;
pub mod cut_off;
pub mod dexter;
pub mod dispatch;
pub mod manipulator;
pub mod orders;
pub mod review;
pub mod review_again;
pub(crate) mod safekeeping;
pub mod take_back;

use anyhow::{Context, Result};
use serde::Serialize;
use std::collections::HashMap;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::swarm::models::{Run, Task};
use crate::swarm::store::SwarmStore;
use crate::workflow::models::WorkflowExecution;
use crate::workflow::store::WorkflowStore;

#[derive(Debug, Serialize, ToSchema)]
pub struct OrchestrationResult {
    pub action: String,
    pub run: Run,
    pub task: Option<Task>,
    pub workflow: Option<WorkflowExecution>,
    pub scheduled_tasks: Vec<Task>,
    pub scheduled_workflows: Vec<WorkflowExecution>,
}

pub async fn orchestrate_run(
    swarm: &SwarmStore,
    workflows: &WorkflowStore,
    run_id: Uuid,
) -> Result<OrchestrationResult> {
    let run = swarm.get_run(run_id).await?.context("run not found")?;

    let tasks = swarm.list_tasks(run_id).await?;
    let workflow_history = workflows.list(run_id).await?;
    let failure_counts = failed_workflow_counts(&workflow_history);

    if let Some(task) = tasks
        .iter()
        .find(|task| {
            task.status == "escalation_required"
                && failure_counts.get(&task.id).copied().unwrap_or(0) > 0
                && !has_reassignment(&tasks, task.id)
        })
        .cloned()
    {
        let replacement_agent = alternate_agent(&tasks, &task.agent);
        let priority = adaptive_priority(&task, failure_counts.get(&task.id).copied().unwrap_or(0));

        let reassignment = swarm
            .create_task_with_priority(
                run_id,
                replacement_agent,
                format!("Reassegnazione: {}", task.title),
                Vec::new(),
                task.acceptance_criteria.clone(),
                priority,
            )
            .await?;

        let workflow = workflows
            .create(
                run_id,
                Some(reassignment.id),
                format!("task:{}", reassignment.id),
                3,
                900,
                false,
                None,
                Some(format!("{run_id}-task-{}", reassignment.id)),
            )
            .await?;

        swarm
            .update_run(run_id, "executing".into(), run.current_round)
            .await?;

        let run = swarm.get_run(run_id).await?.context("run not found")?;

        return Ok(OrchestrationResult {
            action: "task_reassigned".into(),
            run,
            task: Some(reassignment.clone()),
            workflow: Some(workflow.clone()),
            scheduled_tasks: vec![reassignment],
            scheduled_workflows: vec![workflow],
        });
    }

    if let Some(task) = tasks
        .iter()
        .find(|task| task.status == "failed" && !has_revision(&tasks, task.id))
        .cloned()
    {
        let replacement_agent = alternate_agent(&tasks, &task.agent);
        let priority = adaptive_priority(&task, failure_counts.get(&task.id).copied().unwrap_or(0));

        let revision = swarm
            .create_task_with_priority(
                run_id,
                replacement_agent,
                format!("Revisione: {}", task.title),
                Vec::new(),
                task.acceptance_criteria.clone(),
                priority,
            )
            .await?;

        let workflow = workflows
            .create(
                run_id,
                Some(revision.id),
                format!("task:{}", revision.id),
                3,
                900,
                false,
                None,
                Some(format!("{run_id}-task-{}", revision.id)),
            )
            .await?;

        swarm
            .update_run(run_id, "executing".into(), run.current_round)
            .await?;

        let run = swarm.get_run(run_id).await?.context("run not found")?;

        return Ok(OrchestrationResult {
            action: "revision_created".into(),
            run,
            task: Some(revision.clone()),
            workflow: Some(workflow.clone()),
            scheduled_tasks: vec![revision],
            scheduled_workflows: vec![workflow],
        });
    }

    let all_done = !tasks.is_empty() && tasks.iter().all(|task| task.status == "done");

    if all_done {
        swarm
            .update_run(run_id, "completed".into(), run.current_round)
            .await?;

        let workflow = workflows
            .create(
                run_id,
                None,
                format!("round:{}", run.current_round),
                3,
                900,
                false,
                None,
                Some(format!("{run_id}-completed")),
            )
            .await?;

        let run = swarm.get_run(run_id).await?.context("run not found")?;

        return Ok(OrchestrationResult {
            action: "run_completed".into(),
            run,
            task: None,
            workflow: Some(workflow),
            scheduled_tasks: Vec::new(),
            scheduled_workflows: Vec::new(),
        });
    }

    for task in tasks.iter().filter(|task| task.status == "pending") {
        let failures = failure_counts.get(&task.id).copied().unwrap_or(0);
        let adapted_priority = adaptive_priority(task, failures);

        if adapted_priority != task.priority {
            swarm.set_task_priority(task.id, adapted_priority).await?;
        }
    }

    let ready = swarm.ready_tasks(run_id, 4).await?;

    if !ready.is_empty() {
        let mut scheduled_workflows = Vec::with_capacity(ready.len());

        for task in &ready {
            let workflow = workflows
                .create(
                    run_id,
                    Some(task.id),
                    format!("task:{}", task.id),
                    3,
                    900,
                    false,
                    None,
                    Some(format!("{run_id}-task-{}", task.id)),
                )
                .await?;

            scheduled_workflows.push(workflow);
        }

        swarm
            .update_run(run_id, "executing".into(), run.current_round)
            .await?;

        let run = swarm.get_run(run_id).await?.context("run not found")?;
        let first_task = ready.first().cloned();
        let first_workflow = scheduled_workflows.first().cloned();

        return Ok(OrchestrationResult {
            action: "tasks_scheduled".into(),
            run,
            task: first_task,
            workflow: first_workflow,
            scheduled_tasks: ready,
            scheduled_workflows,
        });
    }

    if !tasks.is_empty() {
        let run = swarm.get_run(run_id).await?.context("run not found")?;

        return Ok(OrchestrationResult {
            action: "waiting_on_dependencies".into(),
            run,
            task: None,
            workflow: None,
            scheduled_tasks: Vec::new(),
            scheduled_workflows: Vec::new(),
        });
    }

    let round = run.current_round + 1;
    let planning = swarm
        .create_task_with_priority(
            run_id,
            "leader".into(),
            format!("Pianifica round {round}"),
            Vec::new(),
            "Working brief created for each worker".into(),
            0,
        )
        .await?;

    swarm.update_run(run_id, "executing".into(), round).await?;

    let workflow = workflows
        .create(
            run_id,
            Some(planning.id),
            format!("task:{}", planning.id),
            3,
            900,
            false,
            None,
            Some(format!("{run_id}-task-{}", planning.id)),
        )
        .await?;

    let run = swarm.get_run(run_id).await?.context("run not found")?;

    Ok(OrchestrationResult {
        action: "next_round_created".into(),
        run,
        task: Some(planning.clone()),
        workflow: Some(workflow.clone()),
        scheduled_tasks: vec![planning],
        scheduled_workflows: vec![workflow],
    })
}

fn failed_workflow_counts(workflows: &[WorkflowExecution]) -> HashMap<Uuid, u32> {
    let mut counts = HashMap::new();

    for workflow in workflows {
        if workflow.status == "failed" {
            if let Some(task_id) = workflow.task_id {
                *counts.entry(task_id).or_insert(0) += 1;
            }
        }
    }

    counts
}

fn adaptive_priority(task: &Task, failure_count: u32) -> i32 {
    task.priority + 10 * failure_count as i32
}

fn alternate_agent(tasks: &[Task], failed_agent: &str) -> String {
    let mut candidates: Vec<String> = tasks
        .iter()
        .map(|task| task.agent.clone())
        .filter(|agent| agent != failed_agent)
        .collect();

    candidates.sort();
    candidates.dedup();

    candidates
        .first()
        .cloned()
        .unwrap_or_else(|| failed_agent.to_string())
}

fn has_revision(tasks: &[Task], failed_task_id: Uuid) -> bool {
    let failed_task = tasks
        .iter()
        .find(|task| task.id == failed_task_id)
        .map(|task| task.title.clone())
        .unwrap_or_default();

    tasks
        .iter()
        .any(|task| task.title == format!("Revisione: {failed_task}"))
}

fn has_reassignment(tasks: &[Task], escalated_task_id: Uuid) -> bool {
    let escalated_task = tasks
        .iter()
        .find(|task| task.id == escalated_task_id)
        .map(|task| task.title.clone())
        .unwrap_or_default();

    tasks
        .iter()
        .any(|task| task.title == format!("Reassegnazione: {escalated_task}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workflow::models::WorkflowExecution;

    fn task(id: Uuid, agent: &str, status: &str, priority: i32) -> Task {
        Task {
            id,
            run_id: Uuid::new_v4(),
            agent: agent.into(),
            title: "Implement feature".into(),
            status: status.into(),
            depends_on: Vec::new(),
            acceptance_criteria: "tests pass".into(),
            result_summary: None,
            created_at: chrono::Utc::now(),
            updated_at: chrono::Utc::now(),
            priority,
            plan_not_run: status == "pending",
            code_reported_done: false,
            test_verified: false,
        }
    }

    fn workflow(task_id: Option<Uuid>, status: &str) -> WorkflowExecution {
        let now = chrono::Utc::now();
        WorkflowExecution {
            id: Uuid::new_v4(),
            run_id: Uuid::new_v4(),
            task_id,
            workflow_type: "task:1".into(),
            status: status.into(),
            attempt: 1,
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
    fn counts_only_failed_workflows() {
        let task_id = Uuid::new_v4();
        let workflows = vec![
            workflow(Some(task_id), "failed"),
            workflow(Some(task_id), "completed"),
            workflow(None, "failed"),
        ];

        let counts = failed_workflow_counts(&workflows);

        assert_eq!(counts.get(&task_id), Some(&1));
    }

    #[test]
    fn failure_count_increases_priority() {
        let task = task(Uuid::new_v4(), "backend", "pending", 5);

        assert_eq!(adaptive_priority(&task, 0), 5);
        assert_eq!(adaptive_priority(&task, 2), 25);
    }

    #[test]
    fn selects_alternate_agent() {
        let backend = task(Uuid::new_v4(), "backend", "failed", 0);
        let frontend = task(Uuid::new_v4(), "frontend", "pending", 0);

        assert_eq!(alternate_agent(&[backend, frontend], "backend"), "frontend");
    }

    #[test]
    fn falls_back_to_same_agent_without_alternative() {
        let backend = task(Uuid::new_v4(), "backend", "failed", 0);

        assert_eq!(alternate_agent(&[backend], "backend"), "backend");
    }

    #[test]
    fn detects_existing_revision() {
        let failed = task(Uuid::new_v4(), "backend", "failed", 0);
        let mut revision = task(Uuid::new_v4(), "frontend", "pending", 0);
        revision.title = format!("Revisione: {}", failed.title);
        let failed_id = failed.id;

        assert!(has_revision(&[failed, revision], failed_id));
    }

    #[test]
    fn detects_existing_reassignment() {
        let escalated = task(Uuid::new_v4(), "backend", "escalation_required", 0);
        let mut reassignment = task(Uuid::new_v4(), "frontend", "pending", 0);
        reassignment.title = format!("Reassegnazione: {}", escalated.title);
        let escalated_id = escalated.id;

        assert!(has_reassignment(&[escalated, reassignment], escalated_id));
    }
}
