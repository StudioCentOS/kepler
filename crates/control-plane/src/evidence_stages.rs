//! Evidence stages: plan not run, code reported done, test verified.
//!
//! Existing task, card and plan-task APIs expose the same three explicit fields so a client never
//! has to infer progress from a status string or free-text summary. The flags are cumulative and
//! fail closed:
//!
//! - `planNotRun`: the plan exists and no attempt or evidence has been recorded yet.
//! - `codeReportedDone`: a worker reported its code done (an attempt or evidence exists, or the
//!   task/card reached a reported-done status), whether or not tests verified it.
//! - `testVerified`: a verification/test run passed and a passing evidence record exists. A
//!   worker's prose or a status change never sets this flag.
//!
//! A later stage implies the earlier ones; an unknown state claims none.

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

pub const PLAN_NOT_RUN_LABEL: &str = "Plan not run";
pub const CODE_REPORTED_DONE_LABEL: &str = "Code reported done";
pub const TEST_VERIFIED_LABEL: &str = "Test verified";

/// The three explicit stage flags, in order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, ToSchema)]
pub struct EvidenceStages {
    /// The plan exists and nothing has run yet.
    #[serde(rename = "planNotRun")]
    pub plan_not_run: bool,
    /// A worker reported the code done; the result may still be unverified.
    #[serde(rename = "codeReportedDone")]
    pub code_reported_done: bool,
    /// A test or verification run passed and is recorded as evidence.
    #[serde(rename = "testVerified")]
    pub test_verified: bool,
}

impl EvidenceStages {
    /// Builds the flags from the final facts, keeping the stages cumulative.
    pub fn from_flags(plan_not_run: bool, code_reported_done: bool, test_verified: bool) -> Self {
        let code_reported_done = code_reported_done || test_verified;
        let plan_not_run = plan_not_run && !code_reported_done;
        Self {
            plan_not_run,
            code_reported_done,
            test_verified,
        }
    }

    /// The highest stage reached, for a one-word summary; `None` while work is running or failed
    /// before any stage was claimed.
    pub fn label(&self) -> Option<&'static str> {
        if self.test_verified {
            Some(TEST_VERIFIED_LABEL)
        } else if self.code_reported_done {
            Some(CODE_REPORTED_DONE_LABEL)
        } else if self.plan_not_run {
            Some(PLAN_NOT_RUN_LABEL)
        } else {
            None
        }
    }
}

/// In a task summary, before the reason why its green check proves nothing.
pub const UNPROVEN_MARK: &str = "; not proven: ";

/// The observed facts behind a task-shaped response.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct StageFacts {
    pub has_attempt: bool,
    pub attempt_done: bool,
    pub has_evidence: bool,
    pub passing_evidence: bool,
}

impl StageFacts {
    /// Reads the four facts for one swarm task. A missing task yields the default facts.
    pub async fn for_task(pool: &sqlx::PgPool, task_id: Option<Uuid>) -> anyhow::Result<Self> {
        let Some(task_id) = task_id else {
            return Ok(Self::default());
        };
        let row: Option<(bool, bool, bool, bool)> = sqlx::query_as(
            "SELECT \
                 EXISTS(SELECT 1 FROM task_attempts a WHERE a.task_id = $1), \
                 EXISTS(SELECT 1 FROM task_attempts a WHERE a.task_id = $1 AND a.status = 'done'), \
                 EXISTS(SELECT 1 FROM evidence_records e WHERE e.task_id = $1), \
                 EXISTS(SELECT 1 FROM evidence_records e WHERE e.task_id = $1 AND e.passed = true)",
        )
        .bind(task_id)
        .fetch_optional(pool)
        .await?;
        Ok(row
            .map(
                |(has_attempt, attempt_done, has_evidence, passing_evidence)| Self {
                    has_attempt,
                    attempt_done,
                    has_evidence,
                    passing_evidence,
                },
            )
            .unwrap_or_default())
    }
}

/// Stages for a swarm task row.
pub fn task_stages(
    status: &str,
    result_summary: Option<&str>,
    facts: StageFacts,
) -> EvidenceStages {
    let summary = result_summary.unwrap_or("").trim();
    let test_verified = facts.passing_evidence && !summary.contains(UNPROVEN_MARK);
    let code_reported_done = facts.has_evidence
        || facts.attempt_done
        || summary.starts_with("succeeded;")
        || matches!(status, "done" | "in_review");
    let plan_not_run = matches!(status, "pending" | "queued" | "todo" | "backlog")
        && !facts.has_attempt
        && !facts.has_evidence
        && summary.is_empty();
    EvidenceStages::from_flags(plan_not_run, code_reported_done, test_verified)
}

/// Stages for a project task card row. A linked control-plane task supplies the observed facts;
/// an unlinked card only has its own status, so it can claim code reported done but never tests
/// verified.
pub fn card_stages(card_status: &str, linked_task: bool, facts: StageFacts) -> EvidenceStages {
    let test_verified = linked_task && facts.passing_evidence;
    let code_reported_done = if linked_task {
        facts.has_evidence || facts.attempt_done || matches!(card_status, "in_review" | "done")
    } else {
        matches!(card_status, "in_review" | "done")
    };
    let plan_not_run = matches!(card_status, "pending" | "queued" | "todo" | "backlog")
        && !(linked_task && (facts.has_attempt || facts.has_evidence));
    EvidenceStages::from_flags(plan_not_run, code_reported_done, test_verified)
}

/// Stages for a just-dispatched task: its plan has run, and no result has been reported yet.
pub fn dispatched_stages() -> EvidenceStages {
    EvidenceStages::from_flags(false, false, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_planned_task_that_has_not_run_is_only_plan_not_run() {
        let stages = task_stages("pending", None, StageFacts::default());
        assert_eq!(
            stages,
            EvidenceStages {
                plan_not_run: true,
                code_reported_done: false,
                test_verified: false,
            }
        );
        assert_eq!(stages.label(), Some(PLAN_NOT_RUN_LABEL));
    }

    #[test]
    fn a_worker_report_without_passing_tests_advances_only_to_code_reported_done() {
        let reported = StageFacts {
            has_attempt: true,
            attempt_done: true,
            has_evidence: true,
            passing_evidence: false,
        };
        let stages = task_stages("running", Some("succeeded; exit_code=Some(0)"), reported);
        assert!(!stages.plan_not_run);
        assert!(stages.code_reported_done);
        assert!(!stages.test_verified);
        assert_eq!(stages.label(), Some(CODE_REPORTED_DONE_LABEL));
    }

    #[test]
    fn a_green_check_that_proves_nothing_does_not_verify_the_work() {
        let facts = StageFacts {
            has_evidence: true,
            passing_evidence: true,
            ..StageFacts::default()
        };
        let summary = format!("succeeded; exit_code=Some(0){UNPROVEN_MARK}no test");
        let stages = task_stages("done", Some(&summary), facts);
        assert!(stages.code_reported_done);
        assert!(!stages.test_verified);
    }

    #[test]
    fn only_passing_evidence_sets_test_verified_and_implies_the_earlier_stages() {
        let passing = StageFacts {
            has_attempt: true,
            attempt_done: true,
            has_evidence: true,
            passing_evidence: true,
        };
        let stages = task_stages("done", Some("succeeded; exit_code=Some(0)"), passing);
        assert!(!stages.plan_not_run);
        assert!(stages.code_reported_done);
        assert!(stages.test_verified);
        assert_eq!(stages.label(), Some(TEST_VERIFIED_LABEL));
    }

    #[test]
    fn a_card_with_no_linked_task_cannot_claim_verified_tests() {
        let done = card_stages("done", false, StageFacts::default());
        assert!(!done.plan_not_run);
        assert!(done.code_reported_done);
        assert!(!done.test_verified);

        let todo = card_stages("todo", false, StageFacts::default());
        assert!(todo.plan_not_run);
        assert!(!todo.code_reported_done);
        assert!(!todo.test_verified);
    }

    #[test]
    fn an_unrecognized_state_claims_no_stage() {
        let stages = task_stages("mystery", None, StageFacts::default());
        assert_eq!(stages, EvidenceStages::default());
        assert_eq!(stages.label(), None);
    }

    #[test]
    fn cumulative_flags_never_leave_a_later_stage_without_the_earlier_one() {
        let stages = EvidenceStages::from_flags(true, false, true);
        assert!(!stages.plan_not_run);
        assert!(stages.code_reported_done);
        assert!(stages.test_verified);
    }
}
