use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct Decision {
    pub id: Uuid,
    pub project_id: Uuid,
    pub title: String,
    pub status: String,
    pub context: String,
    pub decision: String,
    pub consequences: String,
    pub alternatives: String,
    pub created_by: String,
    pub version: u32,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct Lesson {
    pub id: Uuid,
    pub project_id: Uuid,
    pub statement: String,
    pub evidence: String,
    pub root_cause: String,
    pub remediation: String,
    pub regression_test: Option<String>,
    pub status: String,
    pub version: u32,
    pub reviewer: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    /// `manual` for a person, `review` for the recorder of a failed cold review.
    pub source: String,
    /// The normalized rule a reviewer failure states; empty for a manual lesson.
    pub rule: String,
    /// The file the rule is about; empty for a manual lesson or a review-level failure.
    pub file_path: String,
    /// How many reviews have produced this same `(file_path, rule)` since the lesson was opened.
    /// Derived from `lesson_occurrences`, so re-processing a review never counts it twice.
    pub occurrences: i32,
    pub last_seen_at: Option<DateTime<Utc>>,
    /// When the lesson was verified. The effect metric splits on this instant.
    pub approved_at: Option<DateTime<Utc>>,
}

/// Whether a lesson holds: the same rule, per review, before and after a person approved it.
///
/// This is a frequency, not proof: a fall after approval can also be regression to the mean or a
/// fix written by hand.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct LessonEffect {
    pub lesson_id: Uuid,
    pub project_id: Uuid,
    pub rule: String,
    pub file_path: String,
    pub status: String,
    pub approved_at: Option<DateTime<Utc>>,
    pub occurrences: i32,
    pub occurrences_before_approval: i32,
    pub occurrences_after_approval: i32,
    /// Every review of the project in the window, whether it touched the file or not.
    pub reviews_before_approval: i64,
    pub reviews_after_approval: i64,
    /// The reviews that actually touched the lesson's file. Empty file: zero, not scoped.
    pub file_reviews_before_approval: i64,
    pub file_reviews_after_approval: i64,
    /// `None` when no review has been recorded in the window, which is not the same as zero.
    pub failures_per_review_before: Option<f64>,
    pub failures_per_review_after: Option<f64>,
    /// The same rate over the file-scoped denominator; `None` when the file is empty or unseen.
    pub failures_per_file_review_before: Option<f64>,
    pub failures_per_file_review_after: Option<f64>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct BrainSearchResult {
    pub decisions: Vec<Decision>,
    pub lessons: Vec<Lesson>,
    /// Active entries of the project's own brain (scope `project`), the store that holds the notes.
    pub entries: Vec<super::scoped::ScopedBrainEntry>,
    /// True only when this response was ranked with pgvector embeddings.
    #[serde(rename = "semanticSearch")]
    pub semantic_search: bool,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct CreateDecisionPayload {
    pub title: String,
    pub context: String,
    pub decision: String,
    pub consequences: String,
    #[serde(default)]
    pub alternatives: String,
    pub created_by: String,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct UpdateDecisionPayload {
    pub status: String,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct CreateLessonPayload {
    pub statement: String,
    pub evidence: String,
    pub root_cause: String,
    pub remediation: String,
    pub regression_test: Option<String>,
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct UpdateLessonPayload {
    pub status: String,
    /// How to tell that the defect is gone. Needed to keep a lesson no review has proved.
    pub check: Option<String>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct OrganizationBrainEntry {
    pub id: Uuid,
    pub organization_id: Uuid,
    pub project_id: Option<Uuid>,
    pub kind: String,
    pub title: String,
    pub content: String,
    pub tags: Vec<String>,
    pub status: String,
    pub version: u32,
    pub supersedes_id: Option<Uuid>,
    pub created_by: Option<Uuid>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct CreateOrganizationBrainPayload {
    pub project_id: Option<Uuid>,
    pub kind: String,
    pub title: String,
    pub content: String,
    #[serde(default)]
    pub tags: Vec<String>,
    pub status: Option<String>,
    pub supersedes_id: Option<Uuid>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct UpdateOrganizationBrainPayload {
    pub title: Option<String>,
    pub content: Option<String>,
    pub tags: Option<Vec<String>>,
    pub status: Option<String>,
    pub supersedes_id: Option<Uuid>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct OrganizationBrainSearchResult {
    pub entries: Vec<OrganizationBrainEntry>,
    /// Active (or requested status) scoped notes in this organization whose title, body or tags
    /// match the query, excluding private owner notes.
    pub scoped_entries: Vec<super::scoped::ScopedBrainEntry>,
    pub decisions: Vec<Decision>,
    pub lessons: Vec<Lesson>,
}

#[derive(Debug, Deserialize, IntoParams, ToSchema)]
pub struct ListBrainParams {
    pub status: Option<String>,
    pub q: Option<String>,
}

#[derive(Debug, Deserialize, IntoParams, ToSchema)]
pub struct BrainSearchParams {
    pub status: Option<String>,
    pub q: Option<String>,
    /// Rank by embedding similarity when pgvector is available; otherwise fall back to full-text.
    pub semantic: Option<bool>,
}

#[derive(Debug, Deserialize, IntoParams, ToSchema)]
pub struct OrganizationBrainSearchParams {
    pub q: Option<String>,
    pub kind: Option<String>,
    pub status: Option<String>,
    pub project_id: Option<Uuid>,
}
