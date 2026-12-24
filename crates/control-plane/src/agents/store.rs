use std::collections::BTreeMap;

use chrono::Utc;
use serde::de::DeserializeOwned;
use serde_json::Value;
use sqlx::{PgPool, Row};
use uuid::Uuid;

use super::models::{
    AgentProfilePatch, AgentRegistration, AgentSessionEventRecord, AgentSessionRecord,
    DEFAULT_MAX_CONCURRENT_RUNS, DEFAULT_MAX_COST_PER_RUN_USD, ORCHESTRATOR_NAME,
    ORCHESTRATOR_RUNTIME, ORCHESTRATOR_SLUG, ORCHESTRATOR_SYSTEM_PROMPT, VERTICAL_AGENTS,
    VERTICAL_AGENT_RUNTIME, VERTICAL_PROMPTS,
};

/// The job description of a vertical, empty for a slug that has none.
fn vertical_prompt(slug: &str) -> &'static str {
    VERTICAL_PROMPTS
        .iter()
        .find(|(known, _)| *known == slug)
        .map_or("", |(_, prompt)| *prompt)
}

const COLUMNS: &str = "id, organization_id, project_id, name, slug, system_prompt, runtime, command, args, env, allowed_tools, disallowed_tools, model, enabled, assigned_vertical_ids, assigned_skill_slugs, assigned_mcp_server_ids, assigned_plugin_ids, preferred_cli_id, max_concurrent_runs, max_cost_per_run_usd, project_permissions, created_at, updated_at";
const SESSION_COLUMNS: &str = "id, organization_id, project_id, run_id, task_id, agent_registration_id, runtime, program, args, working_directory, status, pid, native_session_id, exit_code, created_at, ended_at, last_heartbeat_at";

#[derive(Clone)]
pub struct AgentStore {
    pool: PgPool,
}

impl AgentStore {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    #[allow(clippy::too_many_arguments)] // Store boundary mirrors the persisted columns.
    pub async fn create(
        &self,
        organization_id: Uuid,
        project_id: Option<Uuid>,
        name: String,
        runtime: String,
        command: String,
        args: Vec<String>,
        env: BTreeMap<String, String>,
        allowed_tools: Vec<String>,
        disallowed_tools: Vec<String>,
        model: Option<String>,
        enabled: bool,
    ) -> anyhow::Result<AgentRegistration> {
        let now = Utc::now();
        let agent = AgentRegistration {
            id: Uuid::new_v4(),
            organization_id,
            project_id,
            name,
            slug: None,
            system_prompt: String::new(),
            runtime,
            command,
            args,
            env,
            allowed_tools,
            disallowed_tools,
            model,
            enabled,
            assigned_vertical_ids: Vec::new(),
            assigned_skill_slugs: Vec::new(),
            assigned_mcp_server_ids: Vec::new(),
            assigned_plugin_ids: Vec::new(),
            preferred_cli_id: None,
            max_concurrent_runs: DEFAULT_MAX_CONCURRENT_RUNS,
            max_cost_per_run_usd: DEFAULT_MAX_COST_PER_RUN_USD,
            project_permissions: Vec::new(),
            created_at: now,
            updated_at: now,
        };

        sqlx::query(
            "INSERT INTO agent_registrations (id, organization_id, project_id, name, slug, system_prompt, runtime, command, args, env, allowed_tools, disallowed_tools, model, enabled, created_at, updated_at) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16)",
        )
        .bind(agent.id)
        .bind(agent.organization_id)
        .bind(agent.project_id)
        .bind(&agent.name)
        .bind(&agent.slug)
        .bind(&agent.system_prompt)
        .bind(&agent.runtime)
        .bind(&agent.command)
        .bind(serde_json::to_value(&agent.args)?)
        .bind(serde_json::to_value(&agent.env)?)
        .bind(serde_json::to_value(&agent.allowed_tools)?)
        .bind(serde_json::to_value(&agent.disallowed_tools)?)
        .bind(&agent.model)
        .bind(agent.enabled)
        .bind(agent.created_at)
        .bind(agent.updated_at)
        .execute(&self.pool)
        .await?;

        Ok(agent)
    }

    /// Gives a new registration its catalog slug and its job description.
    pub async fn describe(
        &self,
        agent: AgentRegistration,
        slug: Option<String>,
        system_prompt: String,
    ) -> anyhow::Result<AgentRegistration> {
        sqlx::query("UPDATE agent_registrations SET slug = $2, system_prompt = $3 WHERE id = $1")
            .bind(agent.id)
            .bind(&slug)
            .bind(&system_prompt)
            .execute(&self.pool)
            .await?;
        Ok(AgentRegistration {
            slug,
            system_prompt,
            ..agent
        })
    }

    pub async fn set_instructions(&self, agent_id: Uuid, text: &str) -> anyhow::Result<()> {
        sqlx::query(
            "UPDATE agent_registrations SET system_prompt = $2, updated_at = now() WHERE id = $1",
        )
        .bind(agent_id)
        .bind(text)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Lists organization-wide agents together with agents explicitly assigned to a project.
    /// Organization-wide registrations (project_id IS NULL) are the seeded vertical pool from
    /// which project teams are composed; excluding them makes the team builder appear empty.
    pub async fn list(
        &self,
        organization_id: Uuid,
        project_id: Option<Uuid>,
    ) -> anyhow::Result<Vec<AgentRegistration>> {
        let sql = format!(
            "SELECT {COLUMNS} FROM agent_registrations WHERE organization_id = $1 AND ($2::uuid IS NULL OR project_id = $2 OR project_id IS NULL) ORDER BY name ASC"
        );
        let rows = sqlx::query(&sql)
            .bind(organization_id)
            .bind(project_id)
            .fetch_all(&self.pool)
            .await?;

        rows.into_iter().map(map_agent).collect()
    }

    pub async fn get(&self, agent_id: Uuid) -> anyhow::Result<Option<AgentRegistration>> {
        let sql = format!("SELECT {COLUMNS} FROM agent_registrations WHERE id = $1");
        let row = sqlx::query(&sql)
            .bind(agent_id)
            .fetch_optional(&self.pool)
            .await?;

        row.map(map_agent).transpose()
    }

    pub async fn get_by_slug(
        &self,
        organization_id: Uuid,
        slug: &str,
    ) -> anyhow::Result<Option<AgentRegistration>> {
        let sql = format!(
            "SELECT {COLUMNS} FROM agent_registrations WHERE organization_id = $1 AND slug = $2"
        );
        let row = sqlx::query(&sql)
            .bind(organization_id)
            .bind(slug)
            .fetch_optional(&self.pool)
            .await?;

        row.map(map_agent).transpose()
    }

    /// Seeding belongs to organizations someone can sign in to. A fresh database carries the
    /// legacy "Default Organization" row from migration 0003 with no memberships; giving it agents
    /// copied the whole roster into an unreachable tenant.
    pub async fn organization_has_users(&self, organization_id: Uuid) -> anyhow::Result<bool> {
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM memberships WHERE organization_id = $1)")
            .bind(organization_id)
            .fetch_one(&self.pool)
            .await
            .map_err(Into::into)
    }

    /// Creates the Orchestrator row for one organization if it is missing, and returns it.
    ///
    /// Idempotent: the partial unique index on `(organization_id, slug)` makes a concurrent second
    /// insert a no-op instead of a duplicate default agent. A row that already holds the reserved
    /// name `Orchestrator` without the slug was created before this seed existed, and it is adopted:
    /// the name belongs to the default agent, so the row is the one.
    pub async fn ensure_orchestrator(
        &self,
        organization_id: Uuid,
    ) -> anyhow::Result<AgentRegistration> {
        if !self.organization_has_users(organization_id).await? {
            anyhow::bail!("cannot seed agents for an organization without users");
        }
        let now = Utc::now();
        sqlx::query(
            "INSERT INTO agent_registrations (id, organization_id, project_id, name, slug, system_prompt, runtime, command, args, env, allowed_tools, disallowed_tools, model, enabled, created_at, updated_at)
             SELECT $1, $2, NULL, $3, $4, $5, $6, '', '[]'::jsonb, '{}'::jsonb, '[]'::jsonb, '[]'::jsonb, NULL, true, $7, $7
             WHERE EXISTS (SELECT 1 FROM memberships WHERE organization_id = $2)
             ON CONFLICT DO NOTHING",
        )
        .bind(Uuid::new_v4())
        .bind(organization_id)
        .bind(ORCHESTRATOR_NAME)
        .bind(ORCHESTRATOR_SLUG)
        .bind(ORCHESTRATOR_SYSTEM_PROMPT)
        .bind(ORCHESTRATOR_RUNTIME)
        .bind(now)
        .execute(&self.pool)
        .await?;

        // The Orchestrator's prompt is the product's, not the owner's: when it changes in the code,
        // the rows that already exist learn it instead of keeping an old copy forever.
        sqlx::query(
            "UPDATE agent_registrations
             SET system_prompt = $3, updated_at = $5
             WHERE organization_id = $1 AND slug = $2 AND system_prompt IS DISTINCT FROM $3",
        )
        .bind(organization_id)
        .bind(ORCHESTRATOR_SLUG)
        .bind(ORCHESTRATOR_SYSTEM_PROMPT)
        .bind(ORCHESTRATOR_RUNTIME)
        .bind(now)
        .execute(&self.pool)
        .await?;

        if let Some(existing) = self.get_by_slug(organization_id, ORCHESTRATOR_SLUG).await? {
            return Ok(existing);
        }

        sqlx::query(
            "UPDATE agent_registrations
             SET slug = $2, system_prompt = $3, runtime = $4, updated_at = $5
             WHERE organization_id = $1 AND name = $6 AND slug IS NULL",
        )
        .bind(organization_id)
        .bind(ORCHESTRATOR_SLUG)
        .bind(ORCHESTRATOR_SYSTEM_PROMPT)
        .bind(ORCHESTRATOR_RUNTIME)
        .bind(now)
        .bind(ORCHESTRATOR_NAME)
        .execute(&self.pool)
        .await?;

        self.get_by_slug(organization_id, ORCHESTRATOR_SLUG)
            .await?
            .ok_or_else(|| {
                anyhow::anyhow!("the orchestrator row was not readable after the insert")
            })
    }

    /// Backfills every organization created before the Orchestrator existed. Returns how many rows
    /// it created, so the boot log says whether it changed anything. One organization that cannot be
    /// seeded is logged and does not stop the others.
    pub async fn ensure_orchestrators(&self) -> anyhow::Result<u64> {
        let organizations = sqlx::query_scalar::<_, Uuid>(
            "SELECT o.id FROM organizations o
             WHERE EXISTS (
                 SELECT 1 FROM memberships m WHERE m.organization_id = o.id
             )
             AND NOT EXISTS (
                 SELECT 1 FROM agent_registrations a
                 WHERE a.organization_id = o.id AND a.slug = $1
             )",
        )
        .bind(ORCHESTRATOR_SLUG)
        .fetch_all(&self.pool)
        .await?;

        let mut created = 0;
        for organization_id in organizations {
            let before = self.get_by_slug(organization_id, ORCHESTRATOR_SLUG).await?;
            match self.ensure_orchestrator(organization_id).await {
                Ok(_) => {
                    if before.is_none() {
                        created += 1;
                    }
                }
                Err(error) => {
                    tracing::warn!(%organization_id, %error, "failed to seed one organization's orchestrator");
                }
            }
        }
        Ok(created)
    }

    /// Creates the 12 vertical agents for one organization, for every slug in `VERTICAL_AGENTS`
    /// that is missing, and returns the full set in the constant's order. Idempotent: the partial
    /// unique index on `(organization_id, slug)` makes a concurrent second insert a no-op instead
    /// of a duplicate row.
    pub async fn ensure_vertical_agents(
        &self,
        organization_id: Uuid,
    ) -> anyhow::Result<Vec<AgentRegistration>> {
        if !self.organization_has_users(organization_id).await? {
            return Ok(Vec::new());
        }
        let now = Utc::now();
        for (slug, name, _role) in VERTICAL_AGENTS {
            sqlx::query(
                "INSERT INTO agent_registrations (id, organization_id, project_id, name, slug, system_prompt, runtime, command, args, env, allowed_tools, disallowed_tools, model, enabled, created_at, updated_at)
                 SELECT $1, $2, NULL, $3, $4, $7, $5, $5, '[]'::jsonb, '{}'::jsonb, '[]'::jsonb, '[]'::jsonb, NULL, true, $6, $6
                 WHERE EXISTS (SELECT 1 FROM memberships WHERE organization_id = $2)
                 ON CONFLICT DO NOTHING",
            )
            .bind(Uuid::new_v4())
            .bind(organization_id)
            .bind(name)
            .bind(slug)
            .bind(VERTICAL_AGENT_RUNTIME)
            .bind(now)
            .bind(vertical_prompt(slug))
            .execute(&self.pool)
            .await?;
            // Rows seeded before the verticals had a job description get it now.
            sqlx::query(
                "UPDATE agent_registrations SET system_prompt = $3, updated_at = $4 \
                 WHERE organization_id = $1 AND slug = $2 AND system_prompt = ''",
            )
            .bind(organization_id)
            .bind(slug)
            .bind(vertical_prompt(slug))
            .bind(now)
            .execute(&self.pool)
            .await?;
        }

        let mut out = Vec::with_capacity(VERTICAL_AGENTS.len());
        for (slug, _name, _role) in VERTICAL_AGENTS {
            if let Some(agent) = self.get_by_slug(organization_id, slug).await? {
                out.push(agent);
            }
        }
        Ok(out)
    }

    /// Backfills every organization that has none of the 12 vertical agents yet. Mirrors
    /// `ensure_orchestrators`: one organization that cannot be seeded is logged and does not stop
    /// the others.
    pub async fn ensure_vertical_agents_everywhere(&self) -> anyhow::Result<u64> {
        let (first_slug, _, _) = VERTICAL_AGENTS[0];
        let organizations = sqlx::query_scalar::<_, Uuid>(
            "SELECT o.id FROM organizations o
             WHERE EXISTS (
                 SELECT 1 FROM memberships m WHERE m.organization_id = o.id
             )
             AND (
                 NOT EXISTS (
                     SELECT 1 FROM agent_registrations a
                     WHERE a.organization_id = o.id AND a.slug = $1
                 )
                 OR EXISTS (
                     SELECT 1 FROM agent_registrations a
                     WHERE a.organization_id = o.id AND a.slug LIKE 'v__-%' AND a.system_prompt = ''
                 )
             )",
        )
        .bind(first_slug)
        .fetch_all(&self.pool)
        .await?;

        let mut seeded = 0;
        for organization_id in organizations {
            match self.ensure_vertical_agents(organization_id).await {
                Ok(_) => seeded += 1,
                Err(error) => {
                    tracing::warn!(%organization_id, %error, "failed to seed one organization's vertical agents");
                }
            }
        }
        Ok(seeded)
    }

    #[allow(clippy::too_many_arguments)] // Store boundary mirrors the persisted columns.
    pub async fn update(
        &self,
        agent_id: Uuid,
        command: Option<String>,
        args: Option<Vec<String>>,
        env: Option<BTreeMap<String, String>>,
        allowed_tools: Option<Vec<String>>,
        disallowed_tools: Option<Vec<String>>,
        model: Option<String>,
        enabled: Option<bool>,
    ) -> anyhow::Result<Option<AgentRegistration>> {
        let changed = sqlx::query(
            "UPDATE agent_registrations SET command = COALESCE($2, command), args = COALESCE($3, args), env = COALESCE($4, env), allowed_tools = COALESCE($5, allowed_tools), disallowed_tools = COALESCE($6, disallowed_tools), model = COALESCE($7, model), enabled = COALESCE($8, enabled), updated_at = $9 WHERE id = $1",
        )
        .bind(agent_id)
        .bind(command)
        .bind(args.map(|value| serde_json::to_value(value).ok()))
        .bind(env.map(|value| serde_json::to_value(value).ok()))
        .bind(allowed_tools.map(|value| serde_json::to_value(value).ok()))
        .bind(disallowed_tools.map(|value| serde_json::to_value(value).ok()))
        .bind(model)
        .bind(enabled)
        .bind(Utc::now())
        .execute(&self.pool)
        .await?
        .rows_affected();

        if changed == 0 {
            return Ok(None);
        }

        self.get(agent_id).await
    }

    /// Applies the Command Center profile fields in one statement, leaving absent fields as they
    /// are stored. Returns `None` when the agent row does not exist.
    pub async fn update_profile(
        &self,
        agent_id: Uuid,
        patch: AgentProfilePatch,
    ) -> anyhow::Result<Option<AgentRegistration>> {
        let changed = sqlx::query(
            "UPDATE agent_registrations SET \
             name = COALESCE($2, name), \
             project_id = CASE WHEN $3::boolean THEN $4 ELSE project_id END, \
             assigned_vertical_ids = COALESCE($5, assigned_vertical_ids), \
             assigned_skill_slugs = COALESCE($6, assigned_skill_slugs), \
             assigned_mcp_server_ids = COALESCE($7, assigned_mcp_server_ids), \
             assigned_plugin_ids = COALESCE($8, assigned_plugin_ids), \
             preferred_cli_id = CASE WHEN $9::boolean THEN $10::text ELSE preferred_cli_id END, \
             max_concurrent_runs = COALESCE($11, max_concurrent_runs), \
             max_cost_per_run_usd = COALESCE($12, max_cost_per_run_usd), \
             project_permissions = COALESCE($13, project_permissions), \
             updated_at = $14 WHERE id = $1",
        )
        .bind(agent_id)
        .bind(patch.name)
        .bind(patch.project_id.is_some())
        .bind(patch.project_id.flatten())
        .bind(
            patch
                .assigned_vertical_ids
                .map(|items| serde_json::json!(items)),
        )
        .bind(
            patch
                .assigned_skill_slugs
                .map(|items| serde_json::json!(items)),
        )
        .bind(
            patch
                .assigned_mcp_server_ids
                .map(|items| serde_json::json!(items)),
        )
        .bind(
            patch
                .assigned_plugin_ids
                .map(|items| serde_json::json!(items)),
        )
        .bind(patch.preferred_cli_id.is_some())
        .bind(patch.preferred_cli_id.flatten())
        .bind(patch.max_concurrent_runs)
        .bind(patch.max_cost_per_run_usd)
        .bind(
            patch
                .project_permissions
                .map(|items| serde_json::json!(items)),
        )
        .bind(Utc::now())
        .execute(&self.pool)
        .await?
        .rows_affected();

        if changed == 0 {
            return Ok(None);
        }

        self.get(agent_id).await
    }

    pub async fn delete(&self, agent_id: Uuid) -> anyhow::Result<bool> {
        let changed = sqlx::query("DELETE FROM agent_registrations WHERE id = $1")
            .bind(agent_id)
            .execute(&self.pool)
            .await?
            .rows_affected();

        Ok(changed > 0)
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn create_session(
        &self,
        id: Uuid,
        organization_id: Uuid,
        project_id: Option<Uuid>,
        run_id: Option<Uuid>,
        task_id: Option<Uuid>,
        agent_registration_id: Option<Uuid>,
        runtime: String,
        program: String,
        args: Vec<String>,
        working_directory: Option<String>,
        status: String,
        pid: Option<i32>,
    ) -> anyhow::Result<AgentSessionRecord> {
        let now = Utc::now();
        let record = AgentSessionRecord {
            id,
            organization_id,
            project_id,
            run_id,
            task_id,
            agent_registration_id,
            runtime,
            program,
            args,
            working_directory,
            status,
            pid,
            native_session_id: None,
            exit_code: None,
            created_at: now,
            ended_at: None,
            last_heartbeat_at: now,
        };

        sqlx::query(
            "INSERT INTO agent_sessions (id, organization_id, project_id, run_id, task_id, agent_registration_id, runtime, program, args, working_directory, status, pid, created_at, last_heartbeat_at) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14)",
        )
        .bind(record.id)
        .bind(record.organization_id)
        .bind(record.project_id)
        .bind(record.run_id)
        .bind(record.task_id)
        .bind(record.agent_registration_id)
        .bind(&record.runtime)
        .bind(&record.program)
        .bind(serde_json::to_value(&record.args)?)
        .bind(&record.working_directory)
        .bind(&record.status)
        .bind(record.pid)
        .bind(record.created_at)
        .bind(record.last_heartbeat_at)
        .execute(&self.pool)
        .await?;

        Ok(record)
    }

    pub async fn update_session_state(
        &self,
        session_id: Uuid,
        status: &str,
        native_session_id: Option<&str>,
        exit_code: Option<i32>,
        ended_at: Option<chrono::DateTime<Utc>>,
    ) -> anyhow::Result<()> {
        sqlx::query(
            "UPDATE agent_sessions SET status = $2, native_session_id = COALESCE($3, native_session_id), exit_code = COALESCE($4, exit_code), ended_at = COALESCE($5, ended_at), last_heartbeat_at = $6 WHERE id = $1",
        )
        .bind(session_id)
        .bind(status)
        .bind(native_session_id)
        .bind(exit_code)
        .bind(ended_at)
        .bind(Utc::now())
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn list_sessions(
        &self,
        organization_id: Uuid,
    ) -> anyhow::Result<Vec<AgentSessionRecord>> {
        let sql = format!(
            "SELECT {SESSION_COLUMNS} FROM agent_sessions WHERE organization_id = $1 ORDER BY created_at DESC LIMIT 100"
        );
        let rows = sqlx::query(&sql)
            .bind(organization_id)
            .fetch_all(&self.pool)
            .await?;
        rows.into_iter().map(map_session).collect()
    }

    pub async fn get_session(
        &self,
        organization_id: Uuid,
        session_id: Uuid,
    ) -> anyhow::Result<Option<AgentSessionRecord>> {
        let sql = format!(
            "SELECT {SESSION_COLUMNS} FROM agent_sessions WHERE id = $1 AND organization_id = $2"
        );
        let row = sqlx::query(&sql)
            .bind(session_id)
            .bind(organization_id)
            .fetch_optional(&self.pool)
            .await?;
        row.map(map_session).transpose()
    }

    pub async fn append_session_event(
        &self,
        session_id: Uuid,
        stream: &str,
        kind: &str,
        payload: Value,
    ) -> anyhow::Result<i64> {
        let row = sqlx::query(
            "INSERT INTO agent_session_events (session_id, stream, kind, payload) VALUES ($1, $2, $3, $4) RETURNING id",
        )
        .bind(session_id)
        .bind(stream)
        .bind(kind)
        .bind(payload)
        .fetch_one(&self.pool)
        .await?;
        Ok(row.try_get(0)?)
    }

    pub async fn session_events_since(
        &self,
        session_id: Uuid,
        since_id: i64,
    ) -> anyhow::Result<Vec<AgentSessionEventRecord>> {
        let rows = sqlx::query(
            "SELECT id, session_id, stream, kind, payload, created_at FROM agent_session_events WHERE session_id = $1 AND id > $2 ORDER BY id ASC LIMIT 2000",
        )
        .bind(session_id)
        .bind(since_id)
        .fetch_all(&self.pool)
        .await?;

        rows.into_iter()
            .map(|row| {
                Ok(AgentSessionEventRecord {
                    id: row.try_get(0)?,
                    session_id: row.try_get(1)?,
                    stream: row.try_get(2)?,
                    kind: row.try_get(3)?,
                    payload: row.try_get(4)?,
                    created_at: row.try_get(5)?,
                })
            })
            .collect()
    }

    pub async fn recover_orphaned_sessions(&self) -> anyhow::Result<u64> {
        let now = Utc::now();
        let rows = sqlx::query(
            "UPDATE agent_sessions SET status = 'interrupted', ended_at = COALESCE(ended_at, $1), last_heartbeat_at = $1 WHERE status = 'running' RETURNING id",
        )
        .bind(now)
        .fetch_all(&self.pool)
        .await?;

        let count = rows.len() as u64;
        for row in rows {
            let session_id: Uuid = row.try_get(0)?;
            let _ = self
                .append_session_event(
                    session_id,
                    "system",
                    "recovery",
                    serde_json::json!({
                        "reason": "control_plane_restarted",
                        "recovered_at": now.to_rfc3339(),
                    }),
                )
                .await;
        }
        Ok(count)
    }

    /// `projects` are the ones the person may open; `None` is all of them.
    pub async fn terminate_running_sessions(
        &self,
        organization_id: Uuid,
        projects: Option<Vec<Uuid>>,
    ) -> anyhow::Result<Vec<Uuid>> {
        let now = Utc::now();
        let rows = sqlx::query(
            "UPDATE agent_sessions SET status = 'terminated', ended_at = COALESCE(ended_at, $2), last_heartbeat_at = $2 WHERE organization_id = $1 AND status = 'running' AND ($3::uuid[] IS NULL OR project_id IS NULL OR project_id = ANY($3)) RETURNING id",
        )
        .bind(organization_id)
        .bind(now)
        .bind(projects)
        .fetch_all(&self.pool)
        .await?;

        let mut ids = Vec::with_capacity(rows.len());
        for row in rows {
            let session_id: Uuid = row.try_get(0)?;
            let _ = self
                .append_session_event(
                    session_id,
                    "system",
                    "kill_switch",
                    serde_json::json!({ "terminated_at": now.to_rfc3339() }),
                )
                .await;
            ids.push(session_id);
        }
        Ok(ids)
    }
}

fn map_session(row: sqlx::postgres::PgRow) -> anyhow::Result<AgentSessionRecord> {
    Ok(AgentSessionRecord {
        id: row.try_get(0)?,
        organization_id: row.try_get(1)?,
        project_id: row.try_get(2)?,
        run_id: row.try_get(3)?,
        task_id: row.try_get(4)?,
        agent_registration_id: row.try_get(5)?,
        runtime: row.try_get(6)?,
        program: row.try_get(7)?,
        args: json_value(row.try_get(8)?)?,
        working_directory: row.try_get(9)?,
        status: row.try_get(10)?,
        pid: row.try_get(11)?,
        native_session_id: row.try_get(12)?,
        exit_code: row.try_get(13)?,
        created_at: row.try_get(14)?,
        ended_at: row.try_get(15)?,
        last_heartbeat_at: row.try_get(16)?,
    })
}

fn json_value<T: DeserializeOwned>(value: Value) -> anyhow::Result<T> {
    Ok(serde_json::from_value(value)?)
}

fn map_agent(row: sqlx::postgres::PgRow) -> anyhow::Result<AgentRegistration> {
    Ok(AgentRegistration {
        id: row.try_get(0)?,
        organization_id: row.try_get(1)?,
        project_id: row.try_get(2)?,
        name: row.try_get(3)?,
        slug: row.try_get(4)?,
        system_prompt: row.try_get(5)?,
        runtime: row.try_get(6)?,
        command: row.try_get(7)?,
        args: json_value(row.try_get(8)?)?,
        env: json_value(row.try_get(9)?)?,
        allowed_tools: json_value(row.try_get(10)?)?,
        disallowed_tools: json_value(row.try_get(11)?)?,
        model: row.try_get(12)?,
        enabled: row.try_get(13)?,
        assigned_vertical_ids: json_value(row.try_get(14)?)?,
        assigned_skill_slugs: json_value(row.try_get(15)?)?,
        assigned_mcp_server_ids: json_value(row.try_get(16)?)?,
        assigned_plugin_ids: json_value(row.try_get(17)?)?,
        preferred_cli_id: row.try_get(18)?,
        max_concurrent_runs: row.try_get(19)?,
        max_cost_per_run_usd: row.try_get(20)?,
        project_permissions: json_value(row.try_get(21)?)?,
        created_at: row.try_get(22)?,
        updated_at: row.try_get(23)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agents::models::CODEX_RUNTIME;
    use uuid::Uuid;

    #[test]
    fn codex_runtime_constant_is_stable() {
        assert_eq!(CODEX_RUNTIME, "codex");
    }

    #[test]
    fn the_orchestrator_prompt_names_its_job() {
        let prompt = ORCHESTRATOR_SYSTEM_PROMPT;
        assert!(
            prompt.contains("plan"),
            "the prompt says the turn becomes a plan"
        );
        assert!(
            prompt.contains("does not write code") || prompt.contains("do not write code"),
            "the prompt keeps code out of the orchestrator"
        );
        assert!(
            prompt.contains("CHECK"),
            "every order carries what proves the work, not only the steps"
        );
        assert!(
            prompt.contains("never invent a second dispatcher"),
            "the prompt points at the existing orchestrator to swarm-engine path"
        );
    }

    async fn give_organization_a_user(pool: &PgPool, organization_id: Uuid) {
        let user_id = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO users (id, email, password_hash, name, status)              VALUES ($1, $2, 'test-hash', 'Test User', 'active')",
        )
        .bind(user_id)
        .bind(format!("seed-{user_id}@example.test"))
        .execute(pool)
        .await
        .expect("test user");
        sqlx::query(
            "INSERT INTO memberships (organization_id, user_id, role) VALUES ($1, $2, 'owner')",
        )
        .bind(organization_id)
        .bind(user_id)
        .execute(pool)
        .await
        .expect("membership");
    }

    /// The one case that needs PostgreSQL: an organization gets exactly one Orchestrator, a second
    /// call returns the same row, and the backfill touches only the organization that lacks it.
    ///
    /// It runs only when `KEPLER_TEST_DATABASE_URL` points at a throwaway database, so the ordinary
    /// suite stays database-free. CI's Postgres job can run it with
    /// `KEPLER_TEST_DATABASE_URL=$DATABASE_URL cargo test -p kepler-control-plane --lib agents::store`.
    #[tokio::test]
    async fn the_orchestrator_is_seeded_once_per_organization() {
        let Ok(url) = std::env::var("KEPLER_TEST_DATABASE_URL") else {
            eprintln!("KEPLER_TEST_DATABASE_URL is unset: skipping the orchestrator case");
            return;
        };
        let pool = sqlx::PgPool::connect(&url).await.expect("test database");
        sqlx::migrate!("../../migrations")
            .run(&pool)
            .await
            .expect("migrations");
        let store = AgentStore::new(pool.clone());

        let with_orchestrator = Uuid::new_v4();
        let without_orchestrator = Uuid::new_v4();
        for (id, name) in [
            (with_orchestrator, "orchestrator-seed-test"),
            (without_orchestrator, "orchestrator-backfill-test"),
        ] {
            sqlx::query("INSERT INTO organizations (id, name) VALUES ($1, $2)")
                .bind(id)
                .bind(name)
                .execute(&pool)
                .await
                .expect("organization");
            give_organization_a_user(&pool, id).await;
        }

        let first = store
            .ensure_orchestrator(with_orchestrator)
            .await
            .expect("first seed");
        assert_eq!(first.slug.as_deref(), Some(ORCHESTRATOR_SLUG));
        assert_eq!(first.name, ORCHESTRATOR_NAME);
        assert_eq!(first.runtime, ORCHESTRATOR_RUNTIME);
        assert!(first.enabled, "the default agent starts enabled");
        assert!(
            !first.system_prompt.is_empty(),
            "the seeded prompt is the job description"
        );

        let second = store
            .ensure_orchestrator(with_orchestrator)
            .await
            .expect("second seed");
        assert_eq!(first.id, second.id, "a second call is a no-op");

        // The backfill finds only the organization that does not have the row yet.
        // Other tests run the same backfill in parallel and may seed this organization first, so the
        // count is not asserted: the row existing afterwards is the contract.
        store.ensure_orchestrators().await.expect("backfill");
        let backfilled = store
            .get_by_slug(without_orchestrator, ORCHESTRATOR_SLUG)
            .await
            .expect("read backfilled")
            .expect("backfilled orchestrator");
        assert_eq!(backfilled.runtime, ORCHESTRATOR_RUNTIME);
        assert!(
            backfilled.system_prompt.contains("plan"),
            "the backfill carries the same prompt as a fresh seed"
        );

        // A row that already held the reserved name without the slug is adopted, not duplicated:
        // the name belongs to the default agent, and the unique name constraint is real.
        let adopted_organization = Uuid::new_v4();
        let adopted_id = Uuid::new_v4();
        sqlx::query("INSERT INTO organizations (id, name) VALUES ($1, $2)")
            .bind(adopted_organization)
            .bind("orchestrator-adoption-test")
            .execute(&pool)
            .await
            .expect("organization");
        give_organization_a_user(&pool, adopted_organization).await;
        sqlx::query(
            "INSERT INTO agent_registrations (id, organization_id, name, runtime, command)
             VALUES ($1, $2, $3, $4, '')",
        )
        .bind(adopted_id)
        .bind(adopted_organization)
        .bind(ORCHESTRATOR_NAME)
        .bind("codex")
        .execute(&pool)
        .await
        .expect("pre-seed agent");

        let adopted = store
            .ensure_orchestrator(adopted_organization)
            .await
            .expect("adoption");
        assert_eq!(adopted.id, adopted_id, "the existing row is claimed");
        assert_eq!(adopted.slug.as_deref(), Some(ORCHESTRATOR_SLUG));
        assert_eq!(adopted.runtime, ORCHESTRATOR_RUNTIME);
        assert!(!adopted.system_prompt.is_empty());
    }

    #[tokio::test]
    async fn seeding_skips_organizations_without_users() {
        let Ok(url) = std::env::var("KEPLER_TEST_DATABASE_URL") else {
            eprintln!("KEPLER_TEST_DATABASE_URL is unset: skipping the seeding scope case");
            return;
        };
        let pool = sqlx::PgPool::connect(&url).await.expect("test database");
        sqlx::migrate!("../../migrations")
            .run(&pool)
            .await
            .expect("migrations");
        let store = AgentStore::new(pool.clone());

        let userless = Uuid::new_v4();
        let with_user = Uuid::new_v4();
        for (id, name) in [
            (userless, "agents-seed-userless"),
            (with_user, "agents-seed-membered"),
        ] {
            sqlx::query("INSERT INTO organizations (id, name) VALUES ($1, $2)")
                .bind(id)
                .bind(name)
                .execute(&pool)
                .await
                .expect("organization");
        }
        give_organization_a_user(&pool, with_user).await;

        let default_org = Uuid::parse_str("00000000-0000-0000-0000-000000000000").expect("uuid");
        let default_agents: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM agent_registrations WHERE organization_id = $1",
        )
        .bind(default_org)
        .fetch_one(&pool)
        .await
        .expect("default organization count");
        assert_eq!(
            default_agents, 0,
            "the migration's userless Default Organization must not get seeded agents"
        );

        assert!(!store.organization_has_users(userless).await.expect("check"));
        assert!(store
            .ensure_vertical_agents(userless)
            .await
            .expect("vertical seed")
            .is_empty());
        assert!(store.ensure_orchestrator(userless).await.is_err());

        store
            .ensure_orchestrators()
            .await
            .expect("orchestrator backfill");
        store
            .ensure_vertical_agents_everywhere()
            .await
            .expect("vertical backfill");

        let counts: Vec<(Uuid, i64)> = sqlx::query_as(
            "SELECT organization_id, COUNT(*)::bigint FROM agent_registrations \
             WHERE organization_id IN ($1, $2) AND slug IS NOT NULL \
             GROUP BY organization_id ORDER BY organization_id",
        )
        .bind(userless)
        .bind(with_user)
        .fetch_all(&pool)
        .await
        .expect("agent counts per organization");
        let userless_count = counts
            .iter()
            .find(|(id, _)| *id == userless)
            .map(|(_, count)| *count)
            .unwrap_or(0);
        let membered_count = counts
            .iter()
            .find(|(id, _)| *id == with_user)
            .map(|(_, count)| *count)
            .unwrap_or(0);
        assert_eq!(
            userless_count, 0,
            "no agents for an organization without users"
        );
        assert_eq!(
            membered_count, 13,
            "an organization with a user gets the orchestrator and 12 verticals"
        );
        assert!(store
            .organization_has_users(with_user)
            .await
            .expect("check"));
    }

    #[tokio::test]
    async fn migration_removes_agents_from_organizations_without_users() {
        let Ok(url) = std::env::var("KEPLER_TEST_DATABASE_URL") else {
            eprintln!("KEPLER_TEST_DATABASE_URL is unset: skipping the migration cleanup case");
            return;
        };
        let pool = sqlx::PgPool::connect(&url).await.expect("test database");
        sqlx::migrate!("../../migrations")
            .run(&pool)
            .await
            .expect("migrations");

        let userless = Uuid::new_v4();
        let membered = Uuid::new_v4();
        for (id, name) in [
            (userless, "migration-userless"),
            (membered, "migration-membered"),
        ] {
            sqlx::query("INSERT INTO organizations (id, name) VALUES ($1, $2)")
                .bind(id)
                .bind(name)
                .execute(&pool)
                .await
                .expect("organization");
        }
        give_organization_a_user(&pool, membered).await;

        for (org, name) in [(userless, "Orphan Agent"), (membered, "Kept Agent")] {
            sqlx::query(
                "INSERT INTO agent_registrations (id, organization_id, name, runtime, command) \
                 VALUES ($1, $2, $3, 'opencode', 'opencode')",
            )
            .bind(Uuid::new_v4())
            .bind(org)
            .bind(name)
            .execute(&pool)
            .await
            .expect("agent");
        }

        // Rolled back: the statement covers the whole database, and other tests are using theirs.
        let mut tx = pool.begin().await.expect("transaction");
        sqlx::raw_sql(include_str!(
            "../../../../migrations/0067_remove_agents_without_users.sql"
        ))
        .execute(&mut *tx)
        .await
        .expect("migration cleanup");

        let orphan: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM agent_registrations WHERE organization_id = $1 AND name = 'Orphan Agent'",
        )
        .bind(userless)
        .fetch_one(&mut *tx)
        .await
        .expect("orphan count");
        let kept: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM agent_registrations WHERE organization_id = $1 AND name = 'Kept Agent'",
        )
        .bind(membered)
        .fetch_one(&mut *tx)
        .await
        .expect("kept count");
        tx.rollback().await.expect("rollback");
        assert_eq!(
            orphan, 0,
            "the migration removes agents of userless organizations"
        );
        assert_eq!(
            kept, 1,
            "the migration keeps agents of organizations with users"
        );

        sqlx::query("DELETE FROM organizations WHERE id IN ($1, $2)")
            .bind(userless)
            .bind(membered)
            .execute(&pool)
            .await
            .expect("cleanup");
    }

    #[tokio::test]
    async fn agent_profile_fields_round_trip() {
        let Ok(url) = std::env::var("KEPLER_TEST_DATABASE_URL") else {
            eprintln!("KEPLER_TEST_DATABASE_URL is unset: skipping the agent profile case");
            return;
        };
        let pool = sqlx::PgPool::connect(&url).await.expect("test database");
        sqlx::migrate!("../../migrations")
            .run(&pool)
            .await
            .expect("migrations");
        let store = AgentStore::new(pool.clone());
        let organization_id = Uuid::new_v4();
        sqlx::query("INSERT INTO organizations (id, name) VALUES ($1, $2)")
            .bind(organization_id)
            .bind("agent-profile-fields-test")
            .execute(&pool)
            .await
            .expect("organization");
        give_organization_a_user(&pool, organization_id).await;

        let created = store
            .create(
                organization_id,
                None,
                "Profile Bot".to_string(),
                "opencode".to_string(),
                "opencode".to_string(),
                Vec::new(),
                BTreeMap::new(),
                vec!["git".to_string()],
                Vec::new(),
                Some("auto".to_string()),
                true,
            )
            .await
            .expect("create agent");
        assert!(created.assigned_vertical_ids.is_empty());
        assert!(created.assigned_skill_slugs.is_empty());
        assert!(created.preferred_cli_id.is_none());
        assert_eq!(created.max_concurrent_runs, DEFAULT_MAX_CONCURRENT_RUNS);
        assert_eq!(created.max_cost_per_run_usd, DEFAULT_MAX_COST_PER_RUN_USD);
        assert!(created.project_permissions.is_empty());

        let updated = store
            .update_profile(
                created.id,
                AgentProfilePatch {
                    name: Some("Profile Bot Two".to_string()),
                    assigned_vertical_ids: Some(vec!["v02-backend".to_string()]),
                    assigned_skill_slugs: Some(vec!["skill-a".to_string()]),
                    assigned_mcp_server_ids: Some(vec!["mcp-a".to_string()]),
                    assigned_plugin_ids: Some(vec!["plugin-a".to_string()]),
                    preferred_cli_id: Some(Some("codex".to_string())),
                    max_concurrent_runs: Some(6),
                    max_cost_per_run_usd: Some(18.5),
                    project_permissions: Some(vec!["perm-a".to_string()]),
                    ..AgentProfilePatch::default()
                },
            )
            .await
            .expect("update profile")
            .expect("agent exists");
        assert_eq!(updated.name, "Profile Bot Two");
        assert_eq!(updated.assigned_vertical_ids, vec!["v02-backend"]);
        assert_eq!(updated.assigned_skill_slugs, vec!["skill-a"]);
        assert_eq!(updated.assigned_mcp_server_ids, vec!["mcp-a"]);
        assert_eq!(updated.assigned_plugin_ids, vec!["plugin-a"]);
        assert_eq!(updated.preferred_cli_id.as_deref(), Some("codex"));
        assert_eq!(updated.max_concurrent_runs, 6);
        assert_eq!(updated.max_cost_per_run_usd, 18.5);
        assert_eq!(updated.project_permissions, vec!["perm-a"]);

        let read = store
            .get(created.id)
            .await
            .expect("read agent")
            .expect("agent exists");
        assert_eq!(read.name, updated.name);
        assert_eq!(read.assigned_vertical_ids, updated.assigned_vertical_ids);
        assert_eq!(read.assigned_skill_slugs, updated.assigned_skill_slugs);
        assert_eq!(
            read.assigned_mcp_server_ids,
            updated.assigned_mcp_server_ids
        );
        assert_eq!(read.assigned_plugin_ids, updated.assigned_plugin_ids);
        assert_eq!(read.preferred_cli_id, updated.preferred_cli_id);
        assert_eq!(read.max_concurrent_runs, updated.max_concurrent_runs);
        assert_eq!(read.max_cost_per_run_usd, updated.max_cost_per_run_usd);
        assert_eq!(read.project_permissions, updated.project_permissions);

        let cleared = store
            .update_profile(
                created.id,
                AgentProfilePatch {
                    preferred_cli_id: Some(None),
                    ..AgentProfilePatch::default()
                },
            )
            .await
            .expect("clear preferred CLI")
            .expect("agent exists");
        assert!(cleared.preferred_cli_id.is_none());
        assert_eq!(cleared.assigned_skill_slugs, vec!["skill-a"]);
    }
}
