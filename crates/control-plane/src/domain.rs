use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, sqlx::FromRow)]
pub struct Project {
    pub id: Uuid,
    pub organization_id: Uuid,
    pub name: String,
    pub status: String,
    pub created_at: DateTime<Utc>,
    /// The owning team, present for every project created since migration 0017.
    #[serde(default)]
    pub team_id: Option<Uuid>,
    /// The team's current version, present for every project created since migration 0017.
    #[serde(default)]
    pub team_version: Option<i32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct CreateProjectRequest {
    pub name: String,
    /// Short uppercase handle, derived by the handler the way Node derives it when absent.
    #[serde(default)]
    pub key: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub environment: Option<String>,
    #[serde(default)]
    pub member_ids: Vec<Uuid>,
}

/// The project shape the Command Center renders (its `Project` type). The Rust API shape
/// stays `Project` above; list and create responses carry both during the transition.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct ProjectRecord {
    pub id: Uuid,
    #[serde(rename = "organizationId")]
    pub organization_id: Uuid,
    pub key: String,
    pub name: String,
    pub description: String,
    pub status: String,
    pub environment: String,
    /// The branch where accepted work is saved and pushed. Nothing means `dev`, where there is one.
    #[serde(rename = "workBranch")]
    pub work_branch: Option<String>,
    /// The machine where checks that compile Rust run, as `ssh` names it. Nothing means this computer.
    #[serde(rename = "buildHost")]
    pub build_host: Option<String>,
    /// The machine where its folder is, as the program of the terminals names it. Nothing means this computer.
    #[serde(rename = "homeMachine")]
    pub home_machine: Option<String>,
    /// The folder where an agent in a terminal starts. Nothing means it was not said.
    #[serde(rename = "homeFolder")]
    pub home_folder: Option<String>,
    /// The owner's alone: no agent and no other person sees it.
    pub private: bool,
    #[serde(rename = "ownerId")]
    pub owner_id: Option<Uuid>,
    #[serde(rename = "memberIds")]
    pub member_ids: Vec<Uuid>,
    #[serde(rename = "createdAt")]
    pub created_at: DateTime<Utc>,
    #[serde(rename = "updatedAt")]
    pub updated_at: DateTime<Utc>,
}
