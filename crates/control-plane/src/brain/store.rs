use chrono::{DateTime, Utc};
use sqlx::{PgPool, Row};
use uuid::Uuid;

use super::defense::{self, DefensePolicy};
use super::lessons::{may_learn_alone, LEARNED_BY, LET_GO_AFTER};
use super::models::{
    BrainSearchResult, Decision, Lesson, LessonEffect, OrganizationBrainEntry,
    OrganizationBrainSearchResult,
};

const DECISION_STATUSES: [&str; 4] = ["proposed", "accepted", "superseded", "rejected"];
const LESSON_STATUSES: [&str; 5] = ["draft", "pending", "verified", "rejected", "superseded"];
const ORGANIZATION_ENTRY_KINDS: [&str; 6] = [
    "policy", "standard", "decision", "lesson", "context", "runbook",
];
const ORGANIZATION_ENTRY_STATUSES: [&str; 4] = ["draft", "active", "superseded", "archived"];

const DECISION_COLUMNS: &str = "id, project_id, title, status, context, decision, consequences, alternatives, created_by, version, created_at, updated_at";
const DECISION_COLUMNS_ALIASED: &str = "d.id, d.project_id, d.title, d.status, d.context, d.decision, d.consequences, d.alternatives, d.created_by, d.version, d.created_at, d.updated_at";
const LESSON_COLUMNS: &str = "id, project_id, statement, evidence, root_cause, remediation, regression_test, status, version, reviewer, created_at, updated_at, source, rule, file_path, (SELECT count(*) FROM lesson_occurrences lo WHERE lo.lesson_id = lessons.id)::int AS occurrences, last_seen_at, approved_at";
const LESSON_COLUMNS_ALIASED: &str = "l.id, l.project_id, l.statement, l.evidence, l.root_cause, l.remediation, l.regression_test, l.status, l.version, l.reviewer, l.created_at, l.updated_at, l.source, l.rule, l.file_path, (SELECT count(*) FROM lesson_occurrences lo WHERE lo.lesson_id = l.id)::int AS occurrences, l.last_seen_at, l.approved_at";
const ORGANIZATION_ENTRY_COLUMNS: &str = "id, organization_id, project_id, kind, title, content, tags, status, version, supersedes_id, created_by, created_at, updated_at";

fn has_text(value: Option<&str>) -> bool {
    value.map(|text| !text.trim().is_empty()).unwrap_or(false)
}

/// Failures per review, or `None` when the window holds no review: an empty window is not a zero.
fn rate(failures: i32, reviews: i64) -> Option<f64> {
    (reviews > 0).then(|| f64::from(failures) / reviews as f64)
}

#[derive(Clone)]
pub struct BrainStore {
    pool: PgPool,
}

impl BrainStore {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    #[allow(clippy::too_many_arguments)] // Store boundary mirrors the persisted columns.
    pub async fn create_decision(
        &self,
        project_id: Uuid,
        mut title: String,
        mut context: String,
        mut decision: String,
        mut consequences: String,
        mut alternatives: String,
        created_by: String,
    ) -> anyhow::Result<Decision> {
        let organization_id = defense::organization_for_project(&self.pool, project_id).await;
        {
            let mut fields: Vec<&mut String> = vec![
                &mut title,
                &mut context,
                &mut decision,
                &mut consequences,
                &mut alternatives,
            ];
            defense::defend_fields(&self.pool, organization_id, None, &mut fields).await?;
        }
        let now = Utc::now();
        let record = Decision {
            id: Uuid::new_v4(),
            project_id,
            title,
            status: "proposed".into(),
            context,
            decision,
            consequences,
            alternatives,
            created_by,
            version: 1,
            created_at: now,
            updated_at: now,
        };

        sqlx::query(
            "INSERT INTO decisions (id, project_id, title, status, context, decision, consequences, alternatives, created_by, version, created_at, updated_at) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12)",
        )
        .bind(record.id)
        .bind(record.project_id)
        .bind(&record.title)
        .bind(&record.status)
        .bind(&record.context)
        .bind(&record.decision)
        .bind(&record.consequences)
        .bind(&record.alternatives)
        .bind(&record.created_by)
        .bind(record.version as i32)
        .bind(record.created_at)
        .bind(record.updated_at)
        .execute(&self.pool)
        .await?;

        Ok(record)
    }

    pub async fn list_decisions(
        &self,
        project_id: Uuid,
        status: Option<String>,
    ) -> anyhow::Result<Vec<Decision>> {
        let sql = format!(
            "SELECT {DECISION_COLUMNS} FROM decisions WHERE project_id = $1 AND ($2::text IS NULL OR status = $2) ORDER BY created_at DESC"
        );
        let rows = sqlx::query(&sql)
            .bind(project_id)
            .bind(status)
            .fetch_all(&self.pool)
            .await?;

        rows.into_iter().map(map_decision).collect()
    }

    pub async fn update_decision_status(
        &self,
        decision_id: Uuid,
        status: String,
    ) -> anyhow::Result<Option<Decision>> {
        if !DECISION_STATUSES.contains(&status.as_str()) {
            anyhow::bail!("invalid decision status: {status}");
        }

        let changed =
            sqlx::query("UPDATE decisions SET status = $1, updated_at = $2 WHERE id = $3")
                .bind(&status)
                .bind(Utc::now())
                .bind(decision_id)
                .execute(&self.pool)
                .await?
                .rows_affected();

        if changed == 0 {
            return Ok(None);
        }

        let sql = format!("SELECT {DECISION_COLUMNS} FROM decisions WHERE id = $1");
        let row = sqlx::query(&sql)
            .bind(decision_id)
            .fetch_optional(&self.pool)
            .await?;

        row.map(map_decision).transpose()
    }

    pub async fn create_lesson(
        &self,
        project_id: Uuid,
        mut statement: String,
        mut evidence: String,
        mut root_cause: String,
        mut remediation: String,
        mut regression_test: Option<String>,
    ) -> anyhow::Result<Lesson> {
        let organization_id = defense::organization_for_project(&self.pool, project_id).await;
        {
            let mut fields: Vec<&mut String> = vec![
                &mut statement,
                &mut evidence,
                &mut root_cause,
                &mut remediation,
            ];
            if let Some(test) = regression_test.as_mut() {
                fields.push(test);
            }
            defense::defend_fields(&self.pool, organization_id, None, &mut fields).await?;
        }
        let now = Utc::now();
        let lesson = Lesson {
            id: Uuid::new_v4(),
            project_id,
            statement,
            evidence,
            root_cause,
            remediation,
            regression_test,
            status: "draft".into(),
            version: 1,
            reviewer: None,
            created_at: now,
            updated_at: now,
            source: "manual".into(),
            rule: String::new(),
            file_path: String::new(),
            occurrences: 0,
            last_seen_at: None,
            approved_at: None,
        };

        sqlx::query(
            "INSERT INTO lessons (id, project_id, statement, evidence, root_cause, remediation, regression_test, status, version, reviewer, source, rule, file_path, last_seen_at, approved_at, created_at, updated_at) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, 'manual', '', '', NULL, NULL, $11, $12)",
        )
        .bind(lesson.id)
        .bind(lesson.project_id)
        .bind(&lesson.statement)
        .bind(&lesson.evidence)
        .bind(&lesson.root_cause)
        .bind(&lesson.remediation)
        .bind(&lesson.regression_test)
        .bind(&lesson.status)
        .bind(lesson.version as i32)
        .bind(&lesson.reviewer)
        .bind(lesson.created_at)
        .bind(lesson.updated_at)
        .execute(&self.pool)
        .await?;

        Ok(lesson)
    }

    /// Writes one `draft` lesson per distinct failure in a failed cold review, and records the
    /// review that produced each draft.
    ///
    /// The occurrence table is keyed by `(lesson, review)`, so re-processing the same review is a
    /// no-op.
    ///
    /// The notes are untrusted: `lessons::drafts_from_review` cleans and caps them, and nothing
    /// here promotes a lesson; `prove_lessons` and a person do. A lesson learned alone whose defect
    /// keeps coming back is let go here: it takes room in every prompt and helps nobody.
    #[allow(clippy::too_many_arguments)] // The store boundary mirrors the review it records.
    pub async fn record_review_lessons(
        &self,
        project_id: Uuid,
        reviewer: &str,
        run_id: Uuid,
        task_id: Uuid,
        review_id: Uuid,
        notes: &[String],
    ) -> anyhow::Result<Vec<Lesson>> {
        let mut drafts = super::lessons::drafts_from_review(notes, reviewer, run_id, task_id);
        if let Some(organization_id) =
            defense::organization_for_project(&self.pool, project_id).await
        {
            let policy: DefensePolicy = defense::load_policy(&self.pool, organization_id).await;
            let mut summaries = Vec::new();
            for draft in drafts.iter_mut() {
                let mut fields: Vec<&mut String> = vec![
                    &mut draft.statement,
                    &mut draft.evidence,
                    &mut draft.root_cause,
                    &mut draft.remediation,
                    &mut draft.rule,
                    &mut draft.file_path,
                ];
                match defense::defend_with_policy(&policy, &mut fields) {
                    Ok(report) => summaries.extend(report.findings),
                    Err(blocked) => {
                        defense::audit_findings(
                            &self.pool,
                            Some(organization_id),
                            None,
                            "blocked",
                            blocked.summaries(),
                        )
                        .await;
                        return Err(blocked.into());
                    }
                }
            }
            if !summaries.is_empty() {
                defense::audit_findings(
                    &self.pool,
                    Some(organization_id),
                    None,
                    "redacted",
                    &summaries,
                )
                .await;
            }
        }
        let mut tx = self.pool.begin().await?;
        let mut ids = Vec::with_capacity(drafts.len());
        for draft in drafts {
            let id: Uuid = sqlx::query_scalar(
                "INSERT INTO lessons (id, project_id, statement, evidence, root_cause, remediation, regression_test, status, version, reviewer, source, rule, file_path, last_seen_at, approved_at, created_at, updated_at) \
                 VALUES ($1, $2, $3, $4, $5, $6, NULL, 'draft', 1, NULL, 'review', $7, $8, now(), NULL, now(), now()) \
                 ON CONFLICT (project_id, file_path, rule) WHERE source IN ('review', 'review_infra') \
                 DO UPDATE SET last_seen_at = now(), evidence = EXCLUDED.evidence, updated_at = now(), \
                   regression_test = CASE WHEN lessons.status = 'draft' THEN NULL ELSE lessons.regression_test END \
                 RETURNING id",
            )
            .bind(Uuid::new_v4())
            .bind(project_id)
            .bind(&draft.statement)
            .bind(&draft.evidence)
            .bind(&draft.root_cause)
            .bind(&draft.remediation)
            .bind(&draft.rule)
            .bind(&draft.file_path)
            .fetch_one(&mut *tx)
            .await?;
            sqlx::query(
                "INSERT INTO lesson_occurrences (lesson_id, task_review_id) VALUES ($1, $2) ON CONFLICT DO NOTHING",
            )
            .bind(id)
            .bind(review_id)
            .execute(&mut *tx)
            .await?;
            sqlx::query(
                "UPDATE lessons SET status = 'superseded', updated_at = now() \
                 WHERE id = $1 AND status = 'verified' AND reviewer = $2 AND $3 <= \
                   (SELECT count(*) FROM lesson_occurrences lo JOIN task_reviews tr ON tr.id = lo.task_review_id \
                    WHERE lo.lesson_id = lessons.id AND tr.created_at >= lessons.approved_at)",
            )
            .bind(id)
            .bind(LEARNED_BY)
            .bind(LET_GO_AFTER)
            .execute(&mut *tx)
            .await?;
            ids.push(id);
        }
        tx.commit().await?;

        let mut saved = Vec::with_capacity(ids.len());
        for id in ids {
            if let Some(lesson) = self.get_lesson(id).await? {
                saved.push(lesson);
            }
        }
        Ok(saved)
    }

    /// A review that passed is the proof of the drafts about the files it read: the defect was there,
    /// and a cold reader no longer finds it. The ones `may_learn_alone` allows are learned at once;
    /// the others keep the proof and wait for a person. Returns how many were learned.
    pub async fn prove_lessons(
        &self,
        project_id: Uuid,
        review_id: Uuid,
        files: &[String],
    ) -> anyhow::Result<usize> {
        let drafts: Vec<(Uuid, String, String)> = sqlx::query_as(
            "SELECT l.id, l.file_path, l.rule FROM lessons l JOIN task_reviews tr ON tr.id = $2 \
             WHERE l.project_id = $1 AND l.source = 'review' AND l.status = 'draft' \
               AND l.file_path = ANY($3) AND l.last_seen_at < tr.created_at AND tr.verdict = 'ok'",
        )
        .bind(project_id)
        .bind(review_id)
        .bind(files)
        .fetch_all(&self.pool)
        .await?;
        let mut learned = 0;
        for (id, file, rule) in drafts {
            let alone = may_learn_alone(&file, &rule);
            let changed = sqlx::query(
                "UPDATE lessons SET regression_test = $2, updated_at = now(), \
                   status = CASE WHEN $3 THEN 'verified' ELSE status END, \
                   reviewer = CASE WHEN $3 THEN $4 ELSE reviewer END, \
                   approved_at = CASE WHEN $3 THEN now() ELSE approved_at END \
                 WHERE id = $1 AND status = 'draft'",
            )
            .bind(id)
            .bind(format!(
                "A later review read {file} again and passed (review {review_id})."
            ))
            .bind(alone)
            .bind(LEARNED_BY)
            .execute(&self.pool)
            .await?;
            learned += usize::from(alone && changed.rows_affected() == 1);
        }
        Ok(learned)
    }

    /// Whether the lesson holds, read from the review instants: occurrences before and after
    /// approval, and the same count per review. Two denominators are reported because "all project
    /// reviews" is diluted by work on other files, and "reviews that touched the file" is the
    /// sharper question.
    ///
    /// This is a frequency, not proof. Until the verified lessons reach a worker's mandate, a drop
    /// can be regression to the mean or a fix written by hand.
    pub async fn lesson_effect(&self, lesson_id: Uuid) -> anyhow::Result<Option<LessonEffect>> {
        let Some(lesson) = self.get_lesson(lesson_id).await? else {
            return Ok(None);
        };

        // The window starts at the review that first produced the lesson, not at the row's
        // `created_at`: the producing review must sit in the denominator too, otherwise the first
        // occurrence is counted without a review to divide it by.
        let first_seen: Option<DateTime<Utc>> = sqlx::query_scalar(
            "SELECT min(tr.created_at) FROM lesson_occurrences lo JOIN task_reviews tr ON tr.id = lo.task_review_id WHERE lo.lesson_id = $1",
        )
        .bind(lesson.id)
        .fetch_one(&self.pool)
        .await?;
        let window_start = first_seen.unwrap_or(lesson.created_at);
        let split = lesson.approved_at.unwrap_or_else(Utc::now);

        let (occurrences_before, occurrences_after): (i64, i64) = sqlx::query_as(
            "SELECT count(*) FILTER (WHERE tr.created_at < $2)::bigint, count(*) FILTER (WHERE tr.created_at >= $2)::bigint \
             FROM lesson_occurrences lo JOIN task_reviews tr ON tr.id = lo.task_review_id WHERE lo.lesson_id = $1",
        )
        .bind(lesson.id)
        .bind(split)
        .fetch_one(&self.pool)
        .await?;

        let (reviews_before, reviews_after): (i64, i64) = sqlx::query_as(
            "SELECT count(*) FILTER (WHERE tr.created_at < $3)::bigint, count(*) FILTER (WHERE tr.created_at >= $3)::bigint \
             FROM task_reviews tr JOIN runs r ON r.id = tr.run_id WHERE r.project_id = $1 AND tr.created_at >= $2",
        )
        .bind(lesson.project_id)
        .bind(window_start)
        .bind(split)
        .fetch_one(&self.pool)
        .await?;

        let (file_reviews_before, file_reviews_after): (i64, i64) = if lesson.file_path.is_empty() {
            (0, 0)
        } else {
            sqlx::query_as(
                "SELECT count(*) FILTER (WHERE tr.created_at < $4)::bigint, count(*) FILTER (WHERE tr.created_at >= $4)::bigint \
                 FROM task_reviews tr JOIN runs r ON r.id = tr.run_id \
                 WHERE r.project_id = $1 AND tr.created_at >= $2 AND tr.files ? $3",
            )
            .bind(lesson.project_id)
            .bind(window_start)
            .bind(&lesson.file_path)
            .bind(split)
            .fetch_one(&self.pool)
            .await?
        };

        let before = i32::try_from(occurrences_before).unwrap_or(i32::MAX);
        let after = i32::try_from(occurrences_after).unwrap_or(i32::MAX);
        Ok(Some(LessonEffect {
            lesson_id: lesson.id,
            project_id: lesson.project_id,
            rule: lesson.rule.clone(),
            file_path: lesson.file_path.clone(),
            status: lesson.status.clone(),
            approved_at: lesson.approved_at,
            occurrences: lesson.occurrences,
            occurrences_before_approval: before,
            occurrences_after_approval: after,
            reviews_before_approval: reviews_before,
            reviews_after_approval: reviews_after,
            file_reviews_before_approval: file_reviews_before,
            file_reviews_after_approval: file_reviews_after,
            failures_per_review_before: rate(before, reviews_before),
            failures_per_review_after: if lesson.approved_at.is_some() {
                rate(after, reviews_after)
            } else {
                None
            },
            failures_per_file_review_before: if lesson.file_path.is_empty() {
                None
            } else {
                rate(before, file_reviews_before)
            },
            failures_per_file_review_after: if lesson.approved_at.is_some()
                && !lesson.file_path.is_empty()
            {
                rate(after, file_reviews_after)
            } else {
                None
            },
        }))
    }

    pub async fn list_lessons(
        &self,
        project_id: Uuid,
        status: Option<String>,
    ) -> anyhow::Result<Vec<Lesson>> {
        let sql = format!(
            "SELECT {LESSON_COLUMNS} FROM lessons WHERE project_id = $1 AND ($2::text IS NULL OR status = $2) ORDER BY created_at DESC"
        );
        let rows = sqlx::query(&sql)
            .bind(project_id)
            .bind(status)
            .fetch_all(&self.pool)
            .await?;

        rows.into_iter().map(map_lesson).collect()
    }

    pub async fn get_lesson(&self, lesson_id: Uuid) -> anyhow::Result<Option<Lesson>> {
        let sql = format!("SELECT {LESSON_COLUMNS} FROM lessons WHERE id = $1");
        let row = sqlx::query(&sql)
            .bind(lesson_id)
            .fetch_optional(&self.pool)
            .await?;

        row.map(map_lesson).transpose()
    }

    pub async fn update_lesson_status(
        &self,
        lesson_id: Uuid,
        status: String,
        reviewer: Option<String>,
        check: Option<String>,
    ) -> anyhow::Result<Option<Lesson>> {
        if !LESSON_STATUSES.contains(&status.as_str()) {
            anyhow::bail!("invalid lesson status: {status}");
        }

        let Some(existing) = self.get_lesson(lesson_id).await? else {
            return Ok(None);
        };

        if status == "verified" {
            if !matches!(existing.status.as_str(), "pending" | "draft") {
                anyhow::bail!("only a draft lesson can be verified");
            }

            if !has_text(reviewer.as_deref()) {
                anyhow::bail!("a verified lesson requires a reviewer");
            }

            if !has_text(check.as_deref()) && !has_text(existing.regression_test.as_deref()) {
                anyhow::bail!("a verified lesson requires a regression test");
            }
        }

        if status == "superseded" && existing.status != "verified" {
            anyhow::bail!("only a verified lesson can be superseded");
        }

        let now = Utc::now();
        // Approval records the instant the metric splits on; the occurrence rows are never altered.
        sqlx::query(
            "UPDATE lessons SET status = $1, reviewer = COALESCE($2, reviewer), \
             approved_at = CASE WHEN $1 = 'verified' THEN COALESCE(approved_at, $3) ELSE approved_at END, \
             regression_test = COALESCE($5, regression_test), updated_at = $3 WHERE id = $4",
        )
        .bind(&status)
        .bind(&reviewer)
        .bind(now)
        .bind(lesson_id)
        .bind(check.filter(|text| has_text(Some(text.as_str()))))
        .execute(&self.pool)
        .await?;

        self.get_lesson(lesson_id).await
    }

    pub async fn search(
        &self,
        project_id: Uuid,
        query: Option<String>,
    ) -> anyhow::Result<BrainSearchResult> {
        let pattern = format!("%{}%", query.unwrap_or_default());

        let decision_sql = format!(
            "SELECT {DECISION_COLUMNS} FROM decisions WHERE project_id = $1 AND status IN ('accepted', 'superseded') AND (title ILIKE $2 OR context ILIKE $2 OR decision ILIKE $2 OR consequences ILIKE $2) ORDER BY updated_at DESC"
        );
        let decisions = sqlx::query(&decision_sql)
            .bind(project_id)
            .bind(&pattern)
            .fetch_all(&self.pool)
            .await?
            .into_iter()
            .map(map_decision)
            .collect::<anyhow::Result<Vec<_>>>()?;

        let lesson_sql = format!(
            "SELECT {LESSON_COLUMNS} FROM lessons WHERE project_id = $1 AND status = 'verified' AND (statement ILIKE $2 OR evidence ILIKE $2 OR root_cause ILIKE $2 OR remediation ILIKE $2) ORDER BY updated_at DESC"
        );
        let lessons = sqlx::query(&lesson_sql)
            .bind(project_id)
            .bind(&pattern)
            .fetch_all(&self.pool)
            .await?
            .into_iter()
            .map(map_lesson)
            .collect::<anyhow::Result<Vec<_>>>()?;

        Ok(BrainSearchResult {
            decisions,
            lessons,
            entries: Vec::new(),
            semantic_search: false,
        })
    }

    #[allow(clippy::too_many_arguments)] // Store boundary mirrors the persisted columns.
    pub async fn create_organization_entry(
        &self,
        organization_id: Uuid,
        project_id: Option<Uuid>,
        kind: String,
        mut title: String,
        mut content: String,
        mut tags: Vec<String>,
        status: Option<String>,
        supersedes_id: Option<Uuid>,
        created_by: Uuid,
    ) -> anyhow::Result<OrganizationBrainEntry> {
        let status = status.unwrap_or_else(|| "draft".into());

        if !ORGANIZATION_ENTRY_KINDS.contains(&kind.as_str()) {
            anyhow::bail!("invalid organization brain entry kind: {kind}");
        }

        if !ORGANIZATION_ENTRY_STATUSES.contains(&status.as_str()) {
            anyhow::bail!("invalid organization brain entry status: {status}");
        }

        if let Some(supersedes_id) = supersedes_id {
            let existing_organization: Option<Uuid> = sqlx::query_scalar(
                "SELECT organization_id FROM organization_brain_entries WHERE id = $1",
            )
            .bind(supersedes_id)
            .fetch_optional(&self.pool)
            .await?;

            if existing_organization != Some(organization_id) {
                anyhow::bail!("superseded entry must belong to the same organization");
            }
        }

        {
            let mut fields: Vec<&mut String> = vec![&mut title, &mut content];
            for tag in tags.iter_mut() {
                fields.push(tag);
            }
            defense::defend_fields(
                &self.pool,
                Some(organization_id),
                Some(created_by),
                &mut fields,
            )
            .await?;
        }
        let now = Utc::now();
        let entry = OrganizationBrainEntry {
            id: Uuid::new_v4(),
            organization_id,
            project_id,
            kind,
            title,
            content,
            tags,
            status,
            version: 1,
            supersedes_id,
            created_by: Some(created_by),
            created_at: now,
            updated_at: now,
        };

        let mut transaction = self.pool.begin().await?;

        sqlx::query(
            "INSERT INTO organization_brain_entries (id, organization_id, project_id, kind, title, content, tags, status, version, supersedes_id, created_by, created_at, updated_at) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13)",
        )
        .bind(entry.id)
        .bind(entry.organization_id)
        .bind(entry.project_id)
        .bind(&entry.kind)
        .bind(&entry.title)
        .bind(&entry.content)
        .bind(serde_json::to_value(&entry.tags)?)
        .bind(&entry.status)
        .bind(entry.version as i32)
        .bind(entry.supersedes_id)
        .bind(entry.created_by)
        .bind(entry.created_at)
        .bind(entry.updated_at)
        .execute(&mut *transaction)
        .await?;

        sqlx::query(
            "INSERT INTO organization_brain_entry_versions (entry_id, version, title, content, tags, status, created_by, created_at) VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
        )
        .bind(entry.id)
        .bind(entry.version as i32)
        .bind(&entry.title)
        .bind(&entry.content)
        .bind(serde_json::to_value(&entry.tags)?)
        .bind(&entry.status)
        .bind(entry.created_by)
        .bind(entry.created_at)
        .execute(&mut *transaction)
        .await?;

        transaction.commit().await?;

        Ok(entry)
    }

    pub async fn get_organization_entry(
        &self,
        entry_id: Uuid,
    ) -> anyhow::Result<Option<OrganizationBrainEntry>> {
        let sql = format!(
            "SELECT {ORGANIZATION_ENTRY_COLUMNS} FROM organization_brain_entries WHERE id = $1"
        );
        let row = sqlx::query(&sql)
            .bind(entry_id)
            .fetch_optional(&self.pool)
            .await?;

        row.map(map_organization_entry).transpose()
    }

    pub async fn list_organization_entries(
        &self,
        organization_id: Uuid,
        kind: Option<String>,
        status: Option<String>,
        project_id: Option<Uuid>,
    ) -> anyhow::Result<Vec<OrganizationBrainEntry>> {
        let sql = format!(
            "SELECT {ORGANIZATION_ENTRY_COLUMNS} FROM organization_brain_entries WHERE organization_id = $1 AND ($2::text IS NULL OR kind = $2) AND ($3::text IS NULL OR status = $3) AND ($4::uuid IS NULL OR project_id = $4 OR project_id IS NULL) ORDER BY updated_at DESC"
        );
        let rows = sqlx::query(&sql)
            .bind(organization_id)
            .bind(kind)
            .bind(status)
            .bind(project_id)
            .fetch_all(&self.pool)
            .await?;

        rows.into_iter().map(map_organization_entry).collect()
    }

    #[allow(clippy::too_many_arguments)] // Store boundary mirrors the persisted columns.
    pub async fn update_organization_entry(
        &self,
        entry_id: Uuid,
        title: Option<String>,
        content: Option<String>,
        tags: Option<Vec<String>>,
        status: Option<String>,
        supersedes_id: Option<Uuid>,
        updated_by: Uuid,
    ) -> anyhow::Result<Option<OrganizationBrainEntry>> {
        let Some(current) = self.get_organization_entry(entry_id).await? else {
            return Ok(None);
        };

        if let Some(status) = &status {
            if !ORGANIZATION_ENTRY_STATUSES.contains(&status.as_str()) {
                anyhow::bail!("invalid organization brain entry status: {status}");
            }
        }

        if let Some(supersedes_id) = supersedes_id {
            if supersedes_id == entry_id {
                anyhow::bail!("an entry cannot supersede itself");
            }

            let existing_organization: Option<Uuid> = sqlx::query_scalar(
                "SELECT organization_id FROM organization_brain_entries WHERE id = $1",
            )
            .bind(supersedes_id)
            .fetch_optional(&self.pool)
            .await?;

            if existing_organization != Some(current.organization_id) {
                anyhow::bail!("superseded entry must belong to the same organization");
            }
        }

        let next_version = current.version + 1;
        let mut next_title = title.unwrap_or_else(|| current.title.clone());
        let mut next_content = content.unwrap_or_else(|| current.content.clone());
        let mut next_tags = tags.unwrap_or_else(|| current.tags.clone());
        {
            let mut fields: Vec<&mut String> = vec![&mut next_title, &mut next_content];
            for tag in next_tags.iter_mut() {
                fields.push(tag);
            }
            defense::defend_fields(
                &self.pool,
                Some(current.organization_id),
                Some(updated_by),
                &mut fields,
            )
            .await?;
        }
        let next_status = status.unwrap_or_else(|| current.status.clone());
        let next_supersedes_id = supersedes_id.or(current.supersedes_id);
        let now = Utc::now();

        let mut transaction = self.pool.begin().await?;

        sqlx::query(
            "UPDATE organization_brain_entries SET title = $1, content = $2, tags = $3, status = $4, version = $5, supersedes_id = $6, updated_at = $7 WHERE id = $8",
        )
        .bind(&next_title)
        .bind(&next_content)
        .bind(serde_json::to_value(&next_tags)?)
        .bind(&next_status)
        .bind(next_version as i32)
        .bind(next_supersedes_id)
        .bind(now)
        .bind(entry_id)
        .execute(&mut *transaction)
        .await?;

        sqlx::query(
            "INSERT INTO organization_brain_entry_versions (entry_id, version, title, content, tags, status, created_by, created_at) VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
        )
        .bind(entry_id)
        .bind(next_version as i32)
        .bind(&next_title)
        .bind(&next_content)
        .bind(serde_json::to_value(&next_tags)?)
        .bind(&next_status)
        .bind(updated_by)
        .bind(now)
        .execute(&mut *transaction)
        .await?;

        transaction.commit().await?;

        self.get_organization_entry(entry_id).await
    }

    pub async fn delete_organization_entry(&self, entry_id: Uuid) -> anyhow::Result<bool> {
        let changed = sqlx::query("DELETE FROM organization_brain_entries WHERE id = $1")
            .bind(entry_id)
            .execute(&self.pool)
            .await?
            .rows_affected();

        Ok(changed > 0)
    }

    pub async fn search_organization_brain(
        &self,
        organization_id: Uuid,
        query: Option<String>,
        kind: Option<String>,
        status: Option<String>,
        project_id: Option<Uuid>,
    ) -> anyhow::Result<OrganizationBrainSearchResult> {
        let pattern = format!("%{}%", query.unwrap_or_default());
        let status = status.unwrap_or_else(|| "active".into());

        let entry_sql = format!(
            "SELECT {ORGANIZATION_ENTRY_COLUMNS} FROM organization_brain_entries WHERE organization_id = $1 AND ($2::text IS NULL OR kind = $2) AND status = $3 AND ($4::uuid IS NULL OR project_id = $4 OR project_id IS NULL) AND (title ILIKE $5 OR content ILIKE $5 OR tags::text ILIKE $5) ORDER BY updated_at DESC"
        );
        let entries = sqlx::query(&entry_sql)
            .bind(organization_id)
            .bind(kind)
            .bind(&status)
            .bind(project_id)
            .bind(&pattern)
            .fetch_all(&self.pool)
            .await?
            .into_iter()
            .map(map_organization_entry)
            .collect::<anyhow::Result<Vec<_>>>()?;

        let decision_sql = format!(
            "SELECT {DECISION_COLUMNS_ALIASED} FROM decisions d JOIN projects p ON p.id = d.project_id WHERE p.organization_id = $1 AND d.status IN ('accepted', 'superseded') AND (d.title ILIKE $2 OR d.context ILIKE $2 OR d.decision ILIKE $2 OR d.consequences ILIKE $2) ORDER BY d.updated_at DESC"
        );
        let decisions = sqlx::query(&decision_sql)
            .bind(organization_id)
            .bind(&pattern)
            .fetch_all(&self.pool)
            .await?
            .into_iter()
            .map(map_decision)
            .collect::<anyhow::Result<Vec<_>>>()?;

        let lesson_sql = format!(
            "SELECT {LESSON_COLUMNS_ALIASED} FROM lessons l JOIN projects p ON p.id = l.project_id WHERE p.organization_id = $1 AND l.status = 'verified' AND (l.statement ILIKE $2 OR l.evidence ILIKE $2 OR l.root_cause ILIKE $2 OR l.remediation ILIKE $2) ORDER BY l.updated_at DESC"
        );
        let lessons = sqlx::query(&lesson_sql)
            .bind(organization_id)
            .bind(&pattern)
            .fetch_all(&self.pool)
            .await?
            .into_iter()
            .map(map_lesson)
            .collect::<anyhow::Result<Vec<_>>>()?;

        Ok(OrganizationBrainSearchResult {
            entries,
            scoped_entries: Vec::new(),
            decisions,
            lessons,
        })
    }
}

fn map_decision(row: sqlx::postgres::PgRow) -> anyhow::Result<Decision> {
    Ok(Decision {
        id: row.try_get(0)?,
        project_id: row.try_get(1)?,
        title: row.try_get(2)?,
        status: row.try_get(3)?,
        context: row.try_get(4)?,
        decision: row.try_get(5)?,
        consequences: row.try_get(6)?,
        alternatives: row.try_get(7)?,
        created_by: row.try_get(8)?,
        version: row.try_get::<i32, _>(9)? as u32,
        created_at: row.try_get(10)?,
        updated_at: row.try_get(11)?,
    })
}

fn map_lesson(row: sqlx::postgres::PgRow) -> anyhow::Result<Lesson> {
    Ok(Lesson {
        id: row.try_get(0)?,
        project_id: row.try_get(1)?,
        statement: row.try_get(2)?,
        evidence: row.try_get(3)?,
        root_cause: row.try_get(4)?,
        remediation: row.try_get(5)?,
        regression_test: row.try_get(6)?,
        status: row.try_get(7)?,
        version: row.try_get::<i32, _>(8)? as u32,
        reviewer: row.try_get(9)?,
        created_at: row.try_get(10)?,
        updated_at: row.try_get(11)?,
        source: row.try_get(12)?,
        rule: row.try_get(13)?,
        file_path: row.try_get(14)?,
        occurrences: row.try_get(15)?,
        last_seen_at: row.try_get(16)?,
        approved_at: row.try_get(17)?,
    })
}

fn map_organization_entry(row: sqlx::postgres::PgRow) -> anyhow::Result<OrganizationBrainEntry> {
    let tags: serde_json::Value = row.try_get(6)?;

    Ok(OrganizationBrainEntry {
        id: row.try_get(0)?,
        organization_id: row.try_get(1)?,
        project_id: row.try_get(2)?,
        kind: row.try_get(3)?,
        title: row.try_get(4)?,
        content: row.try_get(5)?,
        tags: serde_json::from_value(tags)?,
        status: row.try_get(7)?,
        version: row.try_get::<i32, _>(8)? as u32,
        supersedes_id: row.try_get(9)?,
        created_by: row.try_get(10)?,
        created_at: row.try_get(11)?,
        updated_at: row.try_get(12)?,
    })
}
