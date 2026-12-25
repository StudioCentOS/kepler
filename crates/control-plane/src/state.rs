use chrono::{DateTime, Utc};
use kepler_agent_runtime::AgentRuntimeManager;
use sqlx::PgPool;
use uuid::Uuid;

use crate::{
    agents::AgentStore,
    auth::AuthStore,
    automations::AutomationStore,
    brain::{BrainStore, ScopedBrainStore},
    domain::{CreateProjectRequest, Project, ProjectRecord},
    knowledge::KnowledgeStore,
    research::ResearchStore,
    skills::SkillsStore,
    swarm::SwarmStore,
    teams::TeamStore,
    tool_outputs::ToolOutputStore,
    workflow::WorkflowStore,
};

#[derive(Clone)]
pub struct AppState {
    pub db: PgPool,
    pub agents: AgentStore,
    pub runtime: AgentRuntimeManager,
    pub tool_outputs: ToolOutputStore,
    pub knowledge: KnowledgeStore,
    pub skills: SkillsStore,
    pub research: ResearchStore,
    pub automations: AutomationStore,
    pub swarm: SwarmStore,
    pub questions: crate::questions::QuestionStore,
    pub run_engines: crate::swarm::SwarmRunRegistry,
    pub live_answers: crate::orchestrator::chat::live::LiveAnswers,
    pub workflows: WorkflowStore,
    pub brain: BrainStore,
    pub scoped_brain: ScopedBrainStore,
    pub auth: AuthStore,
    pub teams: TeamStore,
    pub terminals: kepler_terminal_engine::TerminalManager,
    pub pty: crate::workspace::WebPtyRegistry,
    pub realtime: crate::realtime::RealtimeBus,
    pub github_app: crate::github_app::GithubApp,
    pub push: crate::push::PushService,
    pub google_auth: crate::google_auth::GoogleAuth,
    pub billing: crate::billing::BillingConfig,
    pub cloud: crate::cloud::CloudStore,
}

impl AppState {
    pub async fn new(database_url: &str) -> anyhow::Result<Self> {
        let pool = PgPool::connect(database_url).await?;
        sqlx::migrate!("../../migrations").run(&pool).await?;

        let agents = AgentStore::new(pool.clone());
        match agents.recover_orphaned_sessions().await {
            Ok(count) if count > 0 => {
                tracing::info!(count, "recovered orphaned agent sessions on startup");
            }
            Ok(_) => {}
            Err(error) => {
                tracing::warn!(%error, "failed to recover orphaned agent sessions");
            }
        }

        // The Orchestrator is the default agent of every organization. The row is seeded here, on
        // boot, so an organization created before the column existed gets it too; the API keeps the
        // same call on read for an organization created while the server is running.
        match agents.ensure_orchestrators().await {
            Ok(count) if count > 0 => {
                tracing::info!(count, "seeded the orchestrator for existing organizations");
            }
            Ok(_) => {}
            Err(error) => {
                tracing::warn!(%error, "failed to seed the orchestrator");
            }
        }

        // The 12 engineering verticals are agents every organization gets, same as the
        // Orchestrator above, so a project's team has a roster to draw from.
        match agents.ensure_vertical_agents_everywhere().await {
            Ok(count) if count > 0 => {
                tracing::info!(
                    count,
                    "seeded the 12 vertical agents for existing organizations"
                );
            }
            Ok(_) => {}
            Err(error) => {
                tracing::warn!(%error, "failed to seed the vertical agents");
            }
        }

        let teams = TeamStore::new(pool.clone());
        // Seed existing projects that don't have a roster yet
        let seeded_rosters = teams.seed_missing_rosters(&agents).await?;
        if seeded_rosters > 0 {
            tracing::info!(
                count = seeded_rosters,
                "seeded a team roster for existing projects"
            );
        }

        let terminals = kepler_terminal_engine::TerminalManager::new();
        let pty = crate::workspace::WebPtyRegistry::new(terminals.clone());
        let places = crate::agent_places::from_env();
        let realtime = crate::realtime::RealtimeBus::new();
        crate::agent_places::announce(&places, realtime.clone());
        pty.watch_agents(places.clone());

        Ok(Self {
            db: pool.clone(),
            terminals,
            pty,
            agents,
            runtime: AgentRuntimeManager::with_places(places),
            tool_outputs: ToolOutputStore::new(pool.clone()),
            knowledge: KnowledgeStore::new(pool.clone()),
            skills: SkillsStore::new(pool.clone()),
            research: ResearchStore::new(pool.clone()),
            automations: AutomationStore::new(pool.clone()),
            swarm: SwarmStore::new(pool.clone()),
            questions: crate::questions::QuestionStore::new(pool.clone()),
            run_engines: crate::swarm::SwarmRunRegistry::new(),
            live_answers: Default::default(),
            workflows: WorkflowStore::new(pool.clone()),
            brain: BrainStore::new(pool.clone()),
            scoped_brain: ScopedBrainStore::new(pool.clone()),
            teams,
            cloud: crate::cloud::CloudStore::new(pool.clone()),
            auth: AuthStore::new(pool),
            realtime,
            github_app: crate::github_app::GithubApp::from_env()?,
            push: crate::push::PushService::new()?,
            google_auth: crate::google_auth::GoogleAuth::from_env()?,
            billing: crate::billing::BillingConfig::from_env(),
        })
    }

    pub async fn create_project(
        &self,
        request: CreateProjectRequest,
        organization_id: Uuid,
        owner_id: Option<Uuid>,
    ) -> anyhow::Result<Project> {
        let now = chrono::Utc::now();
        let project_id = Uuid::new_v4();
        let project = Project {
            id: project_id,
            organization_id,
            name: request.name.clone(),
            status: "active".to_string(),
            created_at: now,
            team_id: None,
            team_version: None,
        };

        // The project, its team and version 1 are written together: no project exists without a
        // team, not even between two statements.
        let mut tx = self.db.begin().await?;

        // The project row is written in the same transaction as its team and roster, so no
        // project exists without a team, not even between two statements.
        sqlx::query(
            "INSERT INTO projects (id, organization_id, name, created_at, key, description, status, environment, owner_id, updated_at) \
             VALUES ($1, $2, $3, $4, $5, $6, 'active', $7, $8, $4)",
        )
        .bind(project.id)
        .bind(project.organization_id)
        .bind(&project.name)
        .bind(project.created_at)
        .bind(request.key.as_deref().unwrap_or_default())
        .bind(request.description.as_deref().unwrap_or_default())
        .bind(request.environment.as_deref().unwrap_or("production"))
        .bind(owner_id)
        .execute(&mut *tx)
        .await?;

        // Per-project membership starts with the owner plus any requested org members;
        // unknown ids are skipped rather than failing the creation.
        let mut candidates: Vec<Uuid> = Vec::new();
        if let Some(owner) = owner_id {
            candidates.push(owner);
        }
        candidates.extend(request.member_ids.iter().copied());
        candidates.sort_unstable();
        candidates.dedup();
        if !candidates.is_empty() {
            let member_ids: Vec<Uuid> = sqlx::query_scalar(
                "SELECT user_id FROM memberships WHERE organization_id = $1 AND user_id = ANY($2)",
            )
            .bind(organization_id)
            .bind(&candidates)
            .fetch_all(&mut *tx)
            .await?;
            for user_id in member_ids {
                sqlx::query(
                    "INSERT INTO project_members (project_id, user_id) VALUES ($1, $2) \
                     ON CONFLICT DO NOTHING",
                )
                .bind(project_id)
                .bind(user_id)
                .execute(&mut *tx)
                .await?;
            }
        }

        // Create the project team structure (team + version, without roster members yet)
        let team = self
            .teams
            .create_project_team_structure(organization_id, project_id, &mut tx)
            .await?;

        // Now add the roster: Orchestrator + 12 vertical agents (within the same transaction)
        let roster = self
            .teams
            .vertical_roster(&self.agents, organization_id)
            .await?;

        // Seed the team if empty (adds orchestrator + verticals as members)
        let seeded = self
            .teams
            .seed_if_empty(
                project.id,
                &roster,
                "seed: 12 engineering verticals",
                Some(&mut tx),
            )
            .await?;
        if !seeded {
            anyhow::bail!("new project's initial team roster was not seeded");
        }

        tx.commit().await?;

        Ok(Project {
            id: project.id,
            organization_id,
            name: project.name,
            status: project.status,
            created_at: now,
            team_id: Some(team.id),
            team_version: Some(team.current_version),
        })
    }

    pub async fn list_projects(&self, organization_id: Uuid) -> anyhow::Result<Vec<Project>> {
        let projects = sqlx::query_as::<_, Project>(
            "SELECT p.id, p.organization_id, p.name, p.status, p.created_at, t.id AS team_id, t.current_version AS team_version \
             FROM projects p LEFT JOIN project_teams t ON t.project_id = p.id \
             WHERE p.organization_id = $1 ORDER BY p.created_at DESC",
        )
        .bind(organization_id)
        .fetch_all(&self.db)
        .await?;

        Ok(projects)
    }

    pub async fn list_project_records(
        &self,
        organization_id: Uuid,
    ) -> anyhow::Result<Vec<ProjectRecord>> {
        let rows = sqlx::query_as::<_, ProjectRecordRow>(&format!(
            "{PROJECT_RECORD_SELECT} WHERE p.organization_id = $1 ORDER BY p.created_at DESC"
        ))
        .bind(organization_id)
        .fetch_all(&self.db)
        .await?;
        Ok(rows.into_iter().map(ProjectRecord::from).collect())
    }

    pub async fn get_project_record(
        &self,
        project_id: Uuid,
    ) -> anyhow::Result<Option<ProjectRecord>> {
        let row = sqlx::query_as::<_, ProjectRecordRow>(&format!(
            "{PROJECT_RECORD_SELECT} WHERE p.id = $1"
        ))
        .bind(project_id)
        .fetch_optional(&self.db)
        .await?;
        Ok(row.map(ProjectRecord::from))
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn update_project_record(
        &self,
        project_id: Uuid,
        name: Option<&str>,
        description: Option<&str>,
        status: Option<&str>,
        environment: Option<&str>,
        work_branch: Option<&str>,
        build_host: Option<&str>,
        home: Option<(&str, &str)>,
        private: Option<bool>,
    ) -> anyhow::Result<ProjectRecord> {
        sqlx::query(
            "UPDATE projects SET name = COALESCE($2, name), description = COALESCE($3, description), \
             status = COALESCE($4, status), environment = COALESCE($5, environment), \
             work_branch = CASE WHEN $6::text IS NULL THEN work_branch ELSE NULLIF($6, '') END, \
             build_host = CASE WHEN $7::text IS NULL THEN build_host ELSE NULLIF($7, '') END, \
             private = COALESCE($8, private), \
             home_machine = CASE WHEN $10::text IS NULL THEN home_machine ELSE NULLIF($9, '') END, \
             home_folder = CASE WHEN $10::text IS NULL THEN home_folder ELSE NULLIF($10, '') END, \
             updated_at = now() \
             WHERE id = $1",
        )
        .bind(project_id)
        .bind(name)
        .bind(description)
        .bind(status)
        .bind(environment)
        .bind(work_branch)
        .bind(build_host)
        .bind(private)
        .bind(home.map(|(machine, _)| machine))
        .bind(home.map(|(_, folder)| folder))
        .execute(&self.db)
        .await?;
        self.get_project_record(project_id)
            .await?
            .ok_or_else(|| anyhow::anyhow!("project disappeared during update"))
    }

    pub async fn delete_project(&self, project_id: Uuid) -> anyhow::Result<bool> {
        let result = sqlx::query("DELETE FROM projects WHERE id = $1")
            .bind(project_id)
            .execute(&self.db)
            .await?;
        Ok(result.rows_affected() > 0)
    }

    pub async fn add_project_member(
        &self,
        project_id: Uuid,
        user_id: Uuid,
    ) -> anyhow::Result<ProjectRecord> {
        sqlx::query(
            "INSERT INTO project_members (project_id, user_id) VALUES ($1, $2) \
             ON CONFLICT DO NOTHING",
        )
        .bind(project_id)
        .bind(user_id)
        .execute(&self.db)
        .await?;
        sqlx::query("UPDATE projects SET updated_at = now() WHERE id = $1")
            .bind(project_id)
            .execute(&self.db)
            .await?;
        self.get_project_record(project_id)
            .await?
            .ok_or_else(|| anyhow::anyhow!("project disappeared during member add"))
    }

    pub async fn remove_project_member(
        &self,
        project_id: Uuid,
        user_id: Uuid,
    ) -> anyhow::Result<ProjectRecord> {
        sqlx::query("DELETE FROM project_members WHERE project_id = $1 AND user_id = $2")
            .bind(project_id)
            .bind(user_id)
            .execute(&self.db)
            .await?;
        sqlx::query("UPDATE projects SET updated_at = now() WHERE id = $1")
            .bind(project_id)
            .execute(&self.db)
            .await?;
        self.get_project_record(project_id)
            .await?
            .ok_or_else(|| anyhow::anyhow!("project disappeared during member remove"))
    }
}

const PROJECT_RECORD_SELECT: &str = r#"
    SELECT p.id, p.organization_id, p.key, p.name, p.description, p.status, p.environment,
           p.work_branch, p.build_host, p.home_machine, p.home_folder, p.private,
           p.owner_id, p.created_at, p.updated_at,
           COALESCE((SELECT array_agg(pm.user_id ORDER BY pm.created_at)
                     FROM project_members pm WHERE pm.project_id = p.id), '{}') AS member_ids
    FROM projects p"#;

#[derive(sqlx::FromRow)]
struct ProjectRecordRow {
    id: Uuid,
    organization_id: Uuid,
    key: String,
    name: String,
    description: String,
    status: String,
    environment: String,
    work_branch: Option<String>,
    build_host: Option<String>,
    home_machine: Option<String>,
    home_folder: Option<String>,
    private: bool,
    owner_id: Option<Uuid>,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
    member_ids: Vec<Uuid>,
}

impl From<ProjectRecordRow> for ProjectRecord {
    fn from(row: ProjectRecordRow) -> Self {
        ProjectRecord {
            id: row.id,
            organization_id: row.organization_id,
            key: row.key,
            name: row.name,
            description: row.description,
            status: row.status,
            environment: row.environment,
            work_branch: row.work_branch,
            build_host: row.build_host,
            home_machine: row.home_machine,
            home_folder: row.home_folder,
            private: row.private,
            owner_id: row.owner_id,
            member_ids: row.member_ids,
            created_at: row.created_at,
            updated_at: row.updated_at,
        }
    }
}
