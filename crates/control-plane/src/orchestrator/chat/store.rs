use std::collections::HashMap;

use chrono::{DateTime, Utc};
use serde_json::Value;
use sqlx::{PgPool, Row};
use uuid::Uuid;

use super::{ChatAttachment, Turn, TurnEvent};

const TURN_COLUMNS: &str =
    "id, organization_id, project_id, run_id, agent_id, role, content, created_at";

fn map_turn(row: sqlx::postgres::PgRow) -> anyhow::Result<Turn> {
    Ok(Turn {
        id: row.try_get(0)?,
        organization_id: row.try_get(1)?,
        project_id: row.try_get(2)?,
        run_id: row.try_get(3)?,
        agent_id: row.try_get(4)?,
        role: row.try_get(5)?,
        content: row.try_get(6)?,
        created_at: row.try_get(7)?,
    })
}

#[allow(clippy::too_many_arguments)] // The row is the insert, one field per column.
pub async fn create_turn(
    pool: &PgPool,
    id: Uuid,
    organization_id: Uuid,
    project_id: Option<Uuid>,
    run_id: Option<Uuid>,
    agent_id: Uuid,
    role: &str,
    content: &str,
    created_at: DateTime<Utc>,
    owner_rules: bool,
) -> anyhow::Result<Turn> {
    sqlx::query(
        "INSERT INTO orchestrator_turns \
         (id, organization_id, project_id, run_id, agent_id, role, content, created_at, owner_rules) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
    )
    .bind(id)
    .bind(organization_id)
    .bind(project_id)
    .bind(run_id)
    .bind(agent_id)
    .bind(role)
    .bind(content)
    .bind(created_at)
    .bind(owner_rules)
    .execute(pool)
    .await?;

    Ok(Turn {
        id,
        organization_id,
        project_id,
        run_id,
        agent_id,
        role: role.to_string(),
        content: content.to_string(),
        created_at,
    })
}

/// One picture kept with a message.
#[derive(Debug, Clone)]
pub struct StoredAttachment {
    pub id: Uuid,
    pub turn_id: Uuid,
    pub name: String,
    pub media_type: String,
    pub size_bytes: i64,
}

/// Keeps the pictures of a message, so a reloaded thread still shows them. A picture whose text is not
/// valid base64 is skipped, and the count of those kept is returned.
pub async fn save_attachments(
    pool: &PgPool,
    organization_id: Uuid,
    turn_id: Uuid,
    pictures: &[&ChatAttachment],
) -> anyhow::Result<usize> {
    use base64::Engine;
    let mut kept = 0;
    for (position, picture) in pictures.iter().enumerate() {
        let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(&picture.data_base64)
        else {
            continue;
        };
        sqlx::query(
            "INSERT INTO orchestrator_turn_attachments \
             (turn_id, organization_id, position, name, media_type, data) \
             VALUES ($1, $2, $3, $4, $5, $6)",
        )
        .bind(turn_id)
        .bind(organization_id)
        .bind(position as i32)
        .bind(&picture.name)
        .bind(&picture.media_type)
        .bind(bytes)
        .execute(pool)
        .await?;
        kept += 1;
    }
    Ok(kept)
}

/// The pictures of these turns, in the order they were attached. Bytes are not read.
pub async fn list_attachments(
    pool: &PgPool,
    organization_id: Uuid,
    turn_ids: &[Uuid],
) -> anyhow::Result<Vec<StoredAttachment>> {
    let rows = sqlx::query(
        "SELECT id, turn_id, name, media_type, octet_length(data)::bigint \
         FROM orchestrator_turn_attachments \
         WHERE organization_id = $1 AND turn_id = ANY($2) ORDER BY turn_id, position",
    )
    .bind(organization_id)
    .bind(turn_ids)
    .fetch_all(pool)
    .await?;
    rows.into_iter()
        .map(|row| {
            Ok(StoredAttachment {
                id: row.try_get(0)?,
                turn_id: row.try_get(1)?,
                name: row.try_get(2)?,
                media_type: row.try_get(3)?,
                size_bytes: row.try_get(4)?,
            })
        })
        .collect()
}

/// One picture's type and bytes, only inside the organization that owns it.
pub async fn attachment_data(
    pool: &PgPool,
    organization_id: Uuid,
    turn_id: Uuid,
    id: Uuid,
) -> anyhow::Result<Option<(String, Vec<u8>)>> {
    let row = sqlx::query(
        "SELECT media_type, data FROM orchestrator_turn_attachments \
         WHERE id = $1 AND turn_id = $2 AND organization_id = $3",
    )
    .bind(id)
    .bind(turn_id)
    .bind(organization_id)
    .fetch_optional(pool)
    .await?;
    row.map(|row| Ok((row.try_get(0)?, row.try_get(1)?)))
        .transpose()
}

pub async fn set_content(pool: &PgPool, turn_id: Uuid, content: &str) -> anyhow::Result<()> {
    sqlx::query("UPDATE orchestrator_turns SET content = $2 WHERE id = $1")
        .bind(turn_id)
        .bind(content)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn get_turn(pool: &PgPool, turn_id: Uuid) -> anyhow::Result<Option<Turn>> {
    let sql = format!("SELECT {TURN_COLUMNS} FROM orchestrator_turns WHERE id = $1");
    let row = sqlx::query(&sql).bind(turn_id).fetch_optional(pool).await?;
    row.map(map_turn).transpose()
}

pub async fn append_event(
    pool: &PgPool,
    turn_id: Uuid,
    kind: &str,
    payload: &Value,
) -> anyhow::Result<i64> {
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO orchestrator_events (turn_id, kind, payload) VALUES ($1, $2, $3) RETURNING id",
    )
    .bind(turn_id)
    .bind(kind)
    .bind(payload)
    .fetch_one(pool)
    .await?;
    Ok(id)
}

pub async fn set_conversation(
    pool: &PgPool,
    turn_id: Uuid,
    conversation_id: &str,
) -> anyhow::Result<()> {
    sqlx::query("UPDATE orchestrator_turns SET conversation_id = $2 WHERE id = $1")
        .bind(turn_id)
        .bind(conversation_id)
        .execute(pool)
        .await?;
    Ok(())
}

/// The owner's rules were in front of this turn, or of one it goes on from.
pub async fn mark_owner_rules(pool: &PgPool, turn_id: Uuid) -> Result<(), sqlx::Error> {
    sqlx::query("UPDATE orchestrator_turns SET owner_rules = true WHERE id = $1")
        .bind(turn_id)
        .execute(pool)
        .await?;
    Ok(())
}

/// Whether the owner's rules were in front of any of these turns.
pub async fn hold_owner_rules(pool: &PgPool, turns: &[Uuid]) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM orchestrator_turns WHERE id = ANY($1) AND owner_rules)",
    )
    .bind(turns)
    .fetch_one(pool)
    .await
}

/// The turns of one conversation, oldest first, whichever agent answered them.
pub async fn list_conversation_turns(
    pool: &PgPool,
    organization_id: Uuid,
    conversation_id: &str,
    project_id: Option<Uuid>,
    limit: i64,
) -> anyhow::Result<Vec<Turn>> {
    let sql = format!(
        "SELECT {TURN_COLUMNS} FROM orchestrator_turns \
         WHERE organization_id = $1 AND conversation_id = $2 \
           AND project_id IS NOT DISTINCT FROM $3 \
         ORDER BY created_at DESC, id DESC LIMIT $4"
    );
    let rows = sqlx::query(&sql)
        .bind(organization_id)
        .bind(conversation_id)
        .bind(project_id)
        .bind(limit)
        .fetch_all(pool)
        .await?;

    let mut turns = rows
        .into_iter()
        .map(map_turn)
        .collect::<anyhow::Result<Vec<_>>>()?;
    turns.reverse();
    Ok(turns)
}

/// The thread, oldest first. `project_id` scopes it: `None` is the organization-wide thread, not
/// every project at once.
pub async fn list_turns(
    pool: &PgPool,
    organization_id: Uuid,
    agent_id: Uuid,
    project_id: Option<Uuid>,
    limit: i64,
) -> anyhow::Result<Vec<Turn>> {
    let sql = format!(
        "SELECT {TURN_COLUMNS} FROM orchestrator_turns \
         WHERE organization_id = $1 AND agent_id = $2 AND project_id IS NOT DISTINCT FROM $3 \
         ORDER BY created_at DESC, id DESC LIMIT $4"
    );
    let rows = sqlx::query(&sql)
        .bind(organization_id)
        .bind(agent_id)
        .bind(project_id)
        .bind(limit)
        .fetch_all(pool)
        .await?;

    let mut turns = rows
        .into_iter()
        .map(map_turn)
        .collect::<anyhow::Result<Vec<_>>>()?;
    turns.reverse();
    Ok(turns)
}

/// What Kepler reported about the actions of these answers, in the order they ran.
pub async fn action_reports(
    pool: &PgPool,
    turn_ids: &[Uuid],
) -> anyhow::Result<HashMap<Uuid, Vec<String>>> {
    let rows: Vec<(Uuid, String)> = sqlx::query_as(
        "SELECT turn_id, payload->>'message' FROM orchestrator_events \
         WHERE turn_id = ANY($1) AND kind = 'action_done' AND payload->>'message' IS NOT NULL \
         ORDER BY id",
    )
    .bind(turn_ids)
    .fetch_all(pool)
    .await?;
    let mut reports: HashMap<Uuid, Vec<String>> = HashMap::new();
    for (turn_id, message) in rows {
        reports.entry(turn_id).or_default().push(message);
    }
    Ok(reports)
}

pub async fn list_events(pool: &PgPool, turn_id: Uuid) -> anyhow::Result<Vec<TurnEvent>> {
    let rows = sqlx::query(
        "SELECT id, turn_id, kind, payload, created_at FROM orchestrator_events \
         WHERE turn_id = $1 ORDER BY id",
    )
    .bind(turn_id)
    .fetch_all(pool)
    .await?;

    rows.into_iter()
        .map(|row| {
            Ok(TurnEvent {
                id: row.try_get(0)?,
                turn_id: row.try_get(1)?,
                kind: row.try_get(2)?,
                payload: row.try_get(3)?,
                created_at: row.try_get(4)?,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The thread survives the renderer: two turns come back oldest first, scoped to the project.
    /// It runs only with `KEPLER_TEST_DATABASE_URL`, like the other PostgreSQL cases.
    #[tokio::test]
    async fn a_thread_is_persisted_in_order() {
        let Ok(url) = std::env::var("KEPLER_TEST_DATABASE_URL") else {
            eprintln!("KEPLER_TEST_DATABASE_URL is unset: skipping the thread case");
            return;
        };
        let pool = sqlx::PgPool::connect(&url).await.expect("test database");
        sqlx::migrate!("../../migrations")
            .run(&pool)
            .await
            .expect("migrations");

        let organization_id = Uuid::new_v4();
        let project_id = Uuid::new_v4();
        let agent_id = Uuid::new_v4();
        sqlx::query("INSERT INTO organizations (id, name) VALUES ($1, $2)")
            .bind(organization_id)
            .bind("thread-test")
            .execute(&pool)
            .await
            .expect("organization");
        sqlx::query(
            "INSERT INTO agent_registrations \
             (id, organization_id, name, runtime, command) VALUES ($1, $2, $3, $4, $5)",
        )
        .bind(agent_id)
        .bind(organization_id)
        .bind("Thread agent")
        .bind("codex")
        .bind("")
        .execute(&pool)
        .await
        .expect("agent");
        sqlx::query("INSERT INTO projects (id, organization_id, name) VALUES ($1, $2, $3)")
            .bind(project_id)
            .bind(organization_id)
            .bind("thread project")
            .execute(&pool)
            .await
            .expect("project");

        let user = create_turn(
            &pool,
            Uuid::new_v4(),
            organization_id,
            Some(project_id),
            None,
            agent_id,
            "user",
            "Fai X",
            Utc::now(),
            false,
        )
        .await
        .expect("user turn");
        let assistant = create_turn(
            &pool,
            Uuid::new_v4(),
            organization_id,
            Some(project_id),
            None,
            agent_id,
            "assistant",
            "",
            Utc::now(),
            false,
        )
        .await
        .expect("assistant turn");
        set_content(&pool, assistant.id, "Here is the plan.")
            .await
            .expect("content");
        append_event(
            &pool,
            assistant.id,
            "plan",
            &serde_json::json!({"valid": true}),
        )
        .await
        .expect("event");

        let turns = list_turns(&pool, organization_id, agent_id, Some(project_id), 20)
            .await
            .expect("thread");
        assert_eq!(turns.len(), 2);
        assert_eq!(turns[0].id, user.id);
        assert_eq!(turns[1].content, "Here is the plan.");

        let other_project = list_turns(&pool, organization_id, agent_id, None, 20)
            .await
            .expect("organization thread");
        assert!(
            other_project.is_empty(),
            "a project thread is not the organization thread"
        );

        let events = list_events(&pool, assistant.id).await.expect("events");
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].kind, "plan");

        // A second conversation of the same project must not be handed the first one.
        set_conversation(&pool, user.id, "first")
            .await
            .expect("conversation");
        set_conversation(&pool, assistant.id, "first")
            .await
            .expect("conversation");
        let first = list_conversation_turns(&pool, organization_id, "first", Some(project_id), 20)
            .await
            .expect("first conversation");
        assert_eq!(first.len(), 2);
        let second =
            list_conversation_turns(&pool, organization_id, "second", Some(project_id), 20)
                .await
                .expect("second conversation");
        assert!(second.is_empty());
    }
}
