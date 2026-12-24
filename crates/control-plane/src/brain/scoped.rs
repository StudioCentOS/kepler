use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{PgPool, Row, Transaction};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use super::{defense, similarity};

const ENTRY_COLUMNS: &str = "id, organization_id, scope, owner_user_id, team_id, project_id, agent_id, kind, title, content, tags, status, version, source_entry_id, created_by, updated_by, created_at, updated_at, approved_decision";

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct NearDuplicateSuggestion {
    /// Existing active entry that looks like the one being written.
    pub id: Uuid,
    pub title: String,
    pub distance: u32,
    pub similarity: f64,
}

const IN_TRASH: &str = "status = 'archived' AND superseded_by_id IS NULL \
     AND invalidation_reason IS NULL AND updated_at > now() - interval '30 days'";

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct ScopedBrainEntry {
    pub id: Uuid,
    pub organization_id: Uuid,
    pub scope: String,
    pub scope_id: Uuid,
    pub kind: String,
    pub title: String,
    pub content: String,
    pub tags: Vec<String>,
    pub status: String,
    pub version: i32,
    pub source_entry_id: Option<Uuid>,
    pub created_by: Uuid,
    pub updated_by: Uuid,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub approved_decision: bool,
    /// Set only on create responses when SimHash found a similar active entry.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub suggested_entry_id: Option<Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub suggestion: Option<NearDuplicateSuggestion>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct ScopedBrainEntryVersion {
    pub entry_id: Uuid,
    pub version: i32,
    pub title: String,
    pub content: String,
    pub tags: Vec<String>,
    pub status: String,
    pub source_entry_id: Option<Uuid>,
    pub created_by: Uuid,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone)]
pub struct BrainScopeTarget {
    pub scope: String,
    pub owner_user_id: Option<Uuid>,
    pub team_id: Option<Uuid>,
    pub project_id: Option<Uuid>,
    pub agent_id: Option<Uuid>,
}

impl BrainScopeTarget {
    fn is_valid(&self) -> bool {
        matches!(
            (
                self.scope.as_str(),
                self.owner_user_id.is_some(),
                self.team_id.is_some(),
                self.project_id.is_some(),
                self.agent_id.is_some()
            ),
            ("owner", true, false, false, false)
                | ("team", false, true, false, false)
                | ("project", false, false, true, false)
                | ("agent", false, false, false, true)
                | ("organization", false, false, false, false)
        )
    }
}

#[derive(Debug, Clone)]
pub struct ScopedBrainEntryDraft {
    pub kind: String,
    pub title: String,
    pub content: String,
    pub tags: Vec<String>,
    pub source_entry_id: Option<Uuid>,
    pub actor_id: Uuid,
}

#[derive(Debug, Clone, Default)]
pub struct ScopedBrainEntryPatch {
    pub title: Option<String>,
    pub content: Option<String>,
    pub tags: Option<Vec<String>>,
    pub status: Option<String>,
    pub actor_id: Uuid,
    pub can_manage: bool,
}

#[derive(Debug, thiserror::Error)]
#[error("member can modify only their own draft Brain entries")]
pub struct ScopedBrainEditForbidden;

#[derive(Debug, Deserialize, ToSchema)]
pub struct CreateScopedBrainEntryPayload {
    pub scope: String,
    /// Omit for the private owner scope. Required for team, project and agent scopes.
    pub scope_id: Option<Uuid>,
    pub kind: String,
    pub title: String,
    pub content: String,
    #[serde(default)]
    pub tags: Vec<String>,
}

#[derive(Debug, Deserialize, IntoParams, ToSchema)]
pub struct ScopedBrainEntryQuery {
    pub scope: String,
    pub scope_id: Option<Uuid>,
    pub q: Option<String>,
    pub status: Option<String>,
    /// Rank by pgvector embedding similarity when the database provides pgvector.
    pub semantic: Option<bool>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct UpdateScopedBrainEntryPayload {
    pub title: Option<String>,
    pub content: Option<String>,
    pub tags: Option<Vec<String>>,
    /// Draft entries can be activated or archived by an owner/admin.
    pub status: Option<String>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct PromoteScopedBrainEntryPayload {
    pub target_scope: String,
    /// Target team id for owner -> team, and target agent id for project -> agent.
    /// Team -> project resolves to the project's only project team.
    pub target_id: Option<Uuid>,
}

/// One row of the human-memory facade (R5.2): the scoped entry plus its memory fields.
#[allow(dead_code)]
#[derive(Debug, Clone, sqlx::FromRow)]
pub(crate) struct HumanMemoryRow {
    pub id: Uuid,
    pub organization_id: Uuid,
    pub scope: String,
    pub owner_user_id: Option<Uuid>,
    pub team_id: Option<Uuid>,
    pub project_id: Option<Uuid>,
    pub agent_id: Option<Uuid>,
    pub repository_id: Option<Uuid>,
    pub vertical: Option<String>,
    pub kind: String,
    pub memory_type: Option<String>,
    pub title: String,
    pub content: String,
    pub tags: serde_json::Value,
    pub status: String,
    pub version: i32,
    pub source_entry_id: Option<Uuid>,
    pub source: String,
    pub author_name: String,
    pub confidence: f64,
    pub evidence_refs: Vec<String>,
    pub supersedes_id: Option<Uuid>,
    pub superseded_by_id: Option<Uuid>,
    pub invalidation_reason: Option<String>,
    pub approved_decision: bool,
    pub fact_type: String,
    pub legacy_id: Option<String>,
    pub content_hash: Option<String>,
    pub created_by: Option<Uuid>,
    pub updated_by: Option<Uuid>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

pub(crate) const HUMAN_MEMORY_COLUMNS: &str = "id, organization_id, scope, owner_user_id, \
    team_id, project_id, agent_id, repository_id, vertical, kind, memory_type, title, content, \
    tags, status, version, source_entry_id, source, author_name, confidence, evidence_refs, \
    supersedes_id, superseded_by_id, invalidation_reason, approved_decision, fact_type, \
    legacy_id, content_hash, created_by, updated_by, created_at, updated_at";

#[derive(Debug, Clone)]
pub(crate) struct HumanMemoryDraft {
    pub kind: String,
    pub memory_type: String,
    pub title: String,
    pub content: String,
    pub repository_id: Option<Uuid>,
    pub vertical: Option<String>,
    pub source: String,
    pub author_name: String,
    pub confidence: f64,
    pub evidence_refs: Vec<String>,
    pub approved_decision: bool,
    pub fact_type: String,
    pub actor_id: Uuid,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct HumanMemoryPatch {
    pub title: Option<String>,
    pub content: Option<String>,
    pub status_wire: Option<String>,
    pub confidence: Option<f64>,
    pub source: Option<String>,
}

#[allow(clippy::large_enum_variant)]
pub(crate) enum HumanPatchOutcome {
    Updated(HumanMemoryRow),
    Superseded {
        fresh: HumanMemoryRow,
        old: HumanMemoryRow,
    },
    ApprovedImmutable,
    NotFound,
}

/// What importing one note did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ImportedNote {
    Created(Uuid),
    Updated(Uuid),
    Unchanged(Uuid),
}

#[derive(Clone)]
pub struct ScopedBrainStore {
    pool: PgPool,
}

impl ScopedBrainStore {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    pub async fn create(
        &self,
        organization_id: Uuid,
        target: &BrainScopeTarget,
        draft: ScopedBrainEntryDraft,
    ) -> anyhow::Result<ScopedBrainEntry> {
        Ok(self
            .create_with_suggestion(organization_id, target, draft)
            .await?
            .0)
    }

    pub async fn create_with_suggestion(
        &self,
        organization_id: Uuid,
        target: &BrainScopeTarget,
        draft: ScopedBrainEntryDraft,
    ) -> anyhow::Result<(ScopedBrainEntry, Option<NearDuplicateSuggestion>)> {
        if !target.is_valid() {
            anyhow::bail!("Brain scope target is invalid");
        }
        let ScopedBrainEntryDraft {
            kind,
            mut title,
            mut content,
            mut tags,
            source_entry_id,
            actor_id,
        } = draft;
        {
            let mut fields: Vec<&mut String> = vec![&mut title, &mut content];
            for tag in tags.iter_mut() {
                fields.push(tag);
            }
            defense::defend_fields(
                &self.pool,
                Some(organization_id),
                Some(actor_id),
                &mut fields,
            )
            .await?;
        }
        let now = Utc::now();
        let tags_json = serde_json::to_value(&tags)?;
        let simhash = similarity::simhash(&title, &content);
        let mut tx = self.pool.begin().await?;
        let suggestion =
            find_near_duplicate(&mut tx, organization_id, target, &title, &content).await?;
        let sql = format!(
            "INSERT INTO scoped_brain_entries
             (id, organization_id, scope, owner_user_id, team_id, project_id, agent_id,
              kind, title, content, tags, status, version, source_entry_id,
              simhash, created_by, updated_by, created_at, updated_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, 'draft', 1, $12,
                     $13, $14, $14, $15, $15)
             RETURNING {ENTRY_COLUMNS}"
        );
        let row = sqlx::query(&sql)
            .bind(Uuid::new_v4())
            .bind(organization_id)
            .bind(&target.scope)
            .bind(target.owner_user_id)
            .bind(target.team_id)
            .bind(target.project_id)
            .bind(target.agent_id)
            .bind(&kind)
            .bind(&title)
            .bind(&content)
            .bind(tags_json)
            .bind(source_entry_id)
            .bind(simhash)
            .bind(actor_id)
            .bind(now)
            .fetch_one(&mut *tx)
            .await?;
        let entry = map_entry(row)?;
        store_embedding(&mut tx, entry.id, &entry.title, &entry.content).await?;
        insert_version(&mut tx, &entry).await?;
        tx.commit().await?;
        Ok((entry, suggestion))
    }

    /// Writes one imported note inside `tx`. The title is the key within the scope: a note that is
    /// already there gets a new version when its text or tags changed, and nothing when they did not.
    /// `status` applies to a new note; `restore` also applies it to one that exists.
    pub(crate) async fn import_note(
        tx: &mut Transaction<'_, sqlx::Postgres>,
        organization_id: Uuid,
        target: &BrainScopeTarget,
        draft: &ScopedBrainEntryDraft,
        status: &str,
        restore: bool,
        source: &str,
    ) -> anyhow::Result<ImportedNote> {
        if !target.is_valid() {
            anyhow::bail!("Brain scope target is invalid");
        }
        let tags = serde_json::to_value(&draft.tags)?;
        let simhash = similarity::simhash(&draft.title, &draft.content);
        let current = sqlx::query(&format!(
            "SELECT {ENTRY_COLUMNS} FROM scoped_brain_entries
             WHERE organization_id = $1 AND scope = $2 AND title = $7
               AND owner_user_id IS NOT DISTINCT FROM $3 AND team_id IS NOT DISTINCT FROM $4
               AND project_id IS NOT DISTINCT FROM $5 AND agent_id IS NOT DISTINCT FROM $6
               AND ($8 OR status <> 'archived')
             ORDER BY (status <> 'archived') DESC, created_at LIMIT 1 FOR UPDATE"
        ))
        .bind(organization_id)
        .bind(&target.scope)
        .bind(target.owner_user_id)
        .bind(target.team_id)
        .bind(target.project_id)
        .bind(target.agent_id)
        .bind(&draft.title)
        .bind(restore)
        .fetch_optional(&mut **tx)
        .await?
        .map(map_entry)
        .transpose()?;
        let (row, outcome) = match current {
            Some(entry)
                if entry.content == draft.content
                    && entry.tags == draft.tags
                    && (!restore || entry.status == status) =>
            {
                return Ok(ImportedNote::Unchanged(entry.id));
            }
            Some(entry) => {
                let status = if restore { status } else { &entry.status };
                let row = sqlx::query(&format!(
                    "UPDATE scoped_brain_entries SET content = $2, tags = $3, status = $4,
                        simhash = $5, source = $6, updated_by = $7, version = version + 1,
                        updated_at = now()
                     WHERE id = $1 RETURNING {ENTRY_COLUMNS}"
                ))
                .bind(entry.id)
                .bind(&draft.content)
                .bind(tags)
                .bind(status)
                .bind(simhash)
                .bind(source)
                .bind(draft.actor_id)
                .fetch_one(&mut **tx)
                .await?;
                (row, ImportedNote::Updated(entry.id))
            }
            None => {
                let id = Uuid::new_v4();
                let row = sqlx::query(&format!(
                    "INSERT INTO scoped_brain_entries
                     (id, organization_id, scope, owner_user_id, team_id, project_id, agent_id, kind,
                      title, content, tags, status, version, simhash, source, created_by, updated_by)
                     VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, 1, $13, $14, $15, $15)
                     RETURNING {ENTRY_COLUMNS}"
                ))
                .bind(id)
                .bind(organization_id)
                .bind(&target.scope)
                .bind(target.owner_user_id)
                .bind(target.team_id)
                .bind(target.project_id)
                .bind(target.agent_id)
                .bind(&draft.kind)
                .bind(&draft.title)
                .bind(&draft.content)
                .bind(tags)
                .bind(status)
                .bind(simhash)
                .bind(source)
                .bind(draft.actor_id)
                .fetch_one(&mut **tx)
                .await?;
                (row, ImportedNote::Created(id))
            }
        };
        let entry = map_entry(row)?;
        store_embedding(tx, entry.id, &entry.title, &entry.content).await?;
        insert_version(tx, &entry).await?;
        Ok(outcome)
    }

    /// Semantic search over active entries in one scope, ordered by pgvector cosine distance.
    /// Returns `None` when the database has no pgvector extension or embedding column.
    pub async fn semantic_search(
        &self,
        organization_id: Uuid,
        target: &BrainScopeTarget,
        query: &str,
        limit: usize,
    ) -> anyhow::Result<Option<Vec<ScopedBrainEntry>>> {
        if !target.is_valid() {
            anyhow::bail!("Brain scope target is invalid");
        }
        if !similarity::pgvector_available(&self.pool).await? {
            return Ok(None);
        }
        let query = query.trim();
        if query.is_empty() {
            return Ok(None);
        }
        self.backfill_embeddings(organization_id, target).await?;
        let vector = similarity::vector_literal(&similarity::embed_text(query));
        let limit = limit.clamp(1, 200) as i64;
        let sql = format!(
            "SELECT {ENTRY_COLUMNS} FROM scoped_brain_entries
             WHERE organization_id = $1 AND scope = $2
               AND (($2 = 'owner' AND owner_user_id = $3)
                 OR ($2 = 'team' AND team_id = $4)
                 OR ($2 = 'project' AND project_id = $5)
                 OR ($2 = 'agent' AND agent_id = $6)
                 OR $2 = 'organization')
               AND status = 'active'
               AND embedding IS NOT NULL
             ORDER BY embedding <=> $7::vector ASC, updated_at DESC, id DESC
             LIMIT $8"
        );
        let rows = sqlx::query(&sql)
            .bind(organization_id)
            .bind(&target.scope)
            .bind(target.owner_user_id)
            .bind(target.team_id)
            .bind(target.project_id)
            .bind(target.agent_id)
            .bind(vector)
            .bind(limit)
            .fetch_all(&self.pool)
            .await?;
        rows.into_iter()
            .map(map_entry)
            .collect::<anyhow::Result<Vec<_>>>()
            .map(Some)
    }

    async fn backfill_embeddings(
        &self,
        organization_id: Uuid,
        target: &BrainScopeTarget,
    ) -> anyhow::Result<()> {
        let rows = sqlx::query(
            "SELECT id, title, content FROM scoped_brain_entries
             WHERE organization_id = $1 AND scope = $2
               AND (($2 = 'owner' AND owner_user_id = $3)
                 OR ($2 = 'team' AND team_id = $4)
                 OR ($2 = 'project' AND project_id = $5)
                 OR ($2 = 'agent' AND agent_id = $6)
                 OR $2 = 'organization')
               AND status = 'active'
               AND embedding IS NULL
             ORDER BY updated_at DESC, id DESC
             LIMIT 500",
        )
        .bind(organization_id)
        .bind(&target.scope)
        .bind(target.owner_user_id)
        .bind(target.team_id)
        .bind(target.project_id)
        .bind(target.agent_id)
        .fetch_all(&self.pool)
        .await?;
        for row in rows {
            let id: Uuid = row.try_get(0)?;
            let title: String = row.try_get(1)?;
            let content: String = row.try_get(2)?;
            let vector =
                similarity::vector_literal(&similarity::embed_text(&format!("{title}\n{content}")));
            sqlx::query("UPDATE scoped_brain_entries SET embedding = $1::vector WHERE id = $2")
                .bind(vector)
                .bind(id)
                .execute(&self.pool)
                .await?;
        }
        Ok(())
    }

    pub async fn get(
        &self,
        organization_id: Uuid,
        entry_id: Uuid,
    ) -> anyhow::Result<Option<ScopedBrainEntry>> {
        let sql = format!(
            "SELECT {ENTRY_COLUMNS} FROM scoped_brain_entries WHERE organization_id = $1 AND id = $2"
        );
        let row = sqlx::query(&sql)
            .bind(organization_id)
            .bind(entry_id)
            .fetch_optional(&self.pool)
            .await?;
        row.map(map_entry).transpose()
    }

    pub async fn list(
        &self,
        organization_id: Uuid,
        target: &BrainScopeTarget,
        query: Option<String>,
        status: Option<String>,
    ) -> anyhow::Result<Vec<ScopedBrainEntry>> {
        if !target.is_valid() {
            anyhow::bail!("Brain scope target is invalid");
        }
        let query = query.unwrap_or_default();
        let pattern = format!("%{query}%");
        let sql = format!(
            "SELECT {ENTRY_COLUMNS} FROM scoped_brain_entries
             WHERE organization_id = $1
               AND scope = $2
               AND (($2 = 'owner' AND owner_user_id = $3)
                 OR ($2 = 'team' AND team_id = $4)
                 OR ($2 = 'project' AND project_id = $5)
                 OR ($2 = 'agent' AND agent_id = $6)
                 OR $2 = 'organization')
               AND ($7::text IS NULL OR status = $7)
               AND ($8 = '%%'
                 OR search_vector @@ websearch_to_tsquery('simple', $9)
                 OR title ILIKE $8 OR content ILIKE $8 OR tags::text ILIKE $8)
             ORDER BY CASE WHEN $8 = '%%' THEN 0::real
                           ELSE ts_rank_cd(search_vector, websearch_to_tsquery('simple', $9)) END DESC,
                      updated_at DESC, id DESC"
        );
        let rows = sqlx::query(&sql)
            .bind(organization_id)
            .bind(&target.scope)
            .bind(target.owner_user_id)
            .bind(target.team_id)
            .bind(target.project_id)
            .bind(target.agent_id)
            .bind(status)
            .bind(pattern)
            .bind(query)
            .fetch_all(&self.pool)
            .await?;
        rows.into_iter().map(map_entry).collect()
    }

    /// Organization-wide search over the scoped Brain store. Private owner notes stay out of
    /// this view; they are searched only from the owner scope.
    pub async fn search_organization(
        &self,
        organization_id: Uuid,
        query: Option<String>,
        kind: Option<String>,
        status: Option<String>,
        project_id: Option<Uuid>,
    ) -> anyhow::Result<Vec<ScopedBrainEntry>> {
        let query = query.unwrap_or_default();
        let pattern = format!("%{query}%");
        let status = status.unwrap_or_else(|| "active".into());
        let sql = format!(
            "SELECT {ENTRY_COLUMNS} FROM scoped_brain_entries
             WHERE organization_id = $1
               AND scope <> 'owner'
               AND ($2::text IS NULL OR kind = $2)
               AND status = $3
               AND ($4::uuid IS NULL OR project_id = $4 OR project_id IS NULL)
               AND ($5 = '%%'
                 OR search_vector @@ websearch_to_tsquery('simple', $6)
                 OR title ILIKE $5 OR content ILIKE $5 OR tags::text ILIKE $5)
             ORDER BY CASE WHEN $5 = '%%' THEN 0::real
                           ELSE ts_rank_cd(search_vector, websearch_to_tsquery('simple', $6)) END DESC,
                      updated_at DESC, id DESC"
        );
        let rows = sqlx::query(&sql)
            .bind(organization_id)
            .bind(kind)
            .bind(&status)
            .bind(project_id)
            .bind(&pattern)
            .bind(&query)
            .fetch_all(&self.pool)
            .await?;
        rows.into_iter().map(map_entry).collect()
    }

    pub async fn list_versions(
        &self,
        organization_id: Uuid,
        entry_id: Uuid,
    ) -> anyhow::Result<Vec<ScopedBrainEntryVersion>> {
        let rows = sqlx::query(
            "SELECT v.entry_id, v.version, v.title, v.content, v.tags, v.status,
                    v.source_entry_id, v.created_by, v.created_at
             FROM scoped_brain_entry_versions v
             JOIN scoped_brain_entries e ON e.id = v.entry_id
             WHERE e.organization_id = $1 AND e.id = $2
             ORDER BY v.version DESC",
        )
        .bind(organization_id)
        .bind(entry_id)
        .fetch_all(&self.pool)
        .await?;
        rows.into_iter().map(map_version).collect()
    }

    pub async fn update(
        &self,
        organization_id: Uuid,
        entry_id: Uuid,
        patch: ScopedBrainEntryPatch,
    ) -> anyhow::Result<Option<ScopedBrainEntry>> {
        let ScopedBrainEntryPatch {
            title,
            content,
            tags,
            status,
            actor_id,
            can_manage,
        } = patch;
        let mut tx = self.pool.begin().await?;
        let sql = format!(
            "SELECT {ENTRY_COLUMNS} FROM scoped_brain_entries
             WHERE organization_id = $1 AND id = $2 FOR UPDATE"
        );
        let Some(row) = sqlx::query(&sql)
            .bind(organization_id)
            .bind(entry_id)
            .fetch_optional(&mut *tx)
            .await?
        else {
            tx.rollback().await?;
            return Ok(None);
        };
        let current = map_entry(row)?;
        // Re-check the member's draft ownership after locking the row. The API-level preflight
        // check is useful for fast feedback, but must not be the only guard: an owner may activate
        // the entry between that check and this transaction's SELECT ... FOR UPDATE.
        let forbidden_status_change = status.as_deref().is_some_and(|next| next != "archived");
        if !can_manage
            && (current.status != "draft"
                || current.created_by != actor_id
                || forbidden_status_change)
        {
            return Err(ScopedBrainEditForbidden.into());
        }
        if current.approved_decision && (title.is_some() || content.is_some()) {
            anyhow::bail!(
                "Approved engineering decisions cannot be silently overwritten. Pass supersede: true to create a new versioned entry."
            );
        }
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
                Some(organization_id),
                Some(actor_id),
                &mut fields,
            )
            .await?;
        }
        let next_status = status.unwrap_or_else(|| current.status.clone());
        let next_version = current
            .version
            .checked_add(1)
            .ok_or_else(|| anyhow::anyhow!("Brain entry version limit reached"))?;
        let next_simhash = similarity::simhash(&next_title, &next_content);
        let now = Utc::now();

        sqlx::query(
            "UPDATE scoped_brain_entries
             SET title = $1, content = $2, tags = $3, status = $4,
                 version = $5, updated_by = $6, updated_at = $7, simhash = $8
             WHERE id = $9 AND organization_id = $10",
        )
        .bind(&next_title)
        .bind(&next_content)
        .bind(serde_json::to_value(&next_tags)?)
        .bind(&next_status)
        .bind(next_version)
        .bind(actor_id)
        .bind(now)
        .bind(next_simhash)
        .bind(entry_id)
        .bind(organization_id)
        .execute(&mut *tx)
        .await?;

        let updated = ScopedBrainEntry {
            title: next_title,
            content: next_content,
            tags: next_tags,
            status: next_status,
            version: next_version,
            updated_by: actor_id,
            updated_at: now,
            ..current
        };
        store_embedding(&mut tx, updated.id, &updated.title, &updated.content).await?;
        insert_version(&mut tx, &updated).await?;
        tx.commit().await?;
        Ok(Some(updated))
    }

    /// What can be put back: deleted in the last 30 days. An entry that a newer one replaced, or that
    /// was found wrong, is archived for another reason and is not in the trash.
    pub async fn trash(
        &self,
        organization_id: Uuid,
    ) -> anyhow::Result<std::collections::HashSet<Uuid>> {
        let ids: Vec<Uuid> = sqlx::query_scalar(&format!(
            "SELECT id FROM scoped_brain_entries WHERE organization_id = $1 AND {IN_TRASH}"
        ))
        .bind(organization_id)
        .fetch_all(&self.pool)
        .await?;
        Ok(ids.into_iter().collect())
    }

    /// Puts an entry in the trash, or takes it out with the status it had before. The text is not read
    /// again by the memory defense: a note that holds a secret must be the easiest one to delete.
    /// `None` when there is nothing to do: it is not there, or it is already where it should be.
    pub async fn set_trashed(
        &self,
        organization_id: Uuid,
        entry_id: Uuid,
        trashed: bool,
        actor_id: Uuid,
        can_manage: bool,
    ) -> anyhow::Result<Option<ScopedBrainEntry>> {
        let mut tx = self.pool.begin().await?;
        let sql = format!(
            "SELECT {ENTRY_COLUMNS} FROM scoped_brain_entries
             WHERE organization_id = $1 AND id = $2 AND ($3 OR {IN_TRASH}) FOR UPDATE"
        );
        let Some(row) = sqlx::query(&sql)
            .bind(organization_id)
            .bind(entry_id)
            .bind(trashed)
            .fetch_optional(&mut *tx)
            .await?
        else {
            return Ok(None);
        };
        let current = map_entry(row)?;
        if (current.status == "archived") == trashed {
            return Ok(None);
        }
        let before: Option<String> = if trashed {
            None
        } else {
            sqlx::query_scalar(
                "SELECT status FROM scoped_brain_entry_versions
                 WHERE entry_id = $1 AND status <> 'archived' ORDER BY version DESC LIMIT 1",
            )
            .bind(entry_id)
            .fetch_optional(&mut *tx)
            .await?
        };
        let next_status = if trashed {
            "archived".to_string()
        } else {
            before.unwrap_or_else(|| "draft".to_string())
        };
        // A member moves their own drafts, and takes back only what they threw away themselves.
        let own_draft = current.created_by == actor_id
            && if trashed {
                current.status == "draft"
            } else {
                next_status == "draft" && current.updated_by == actor_id
            };
        if !can_manage && !own_draft {
            return Err(ScopedBrainEditForbidden.into());
        }
        let updated = ScopedBrainEntry {
            status: next_status,
            version: current
                .version
                .checked_add(1)
                .ok_or_else(|| anyhow::anyhow!("Brain entry version limit reached"))?,
            updated_by: actor_id,
            updated_at: Utc::now(),
            ..current
        };
        sqlx::query(
            "UPDATE scoped_brain_entries
             SET status = $1, version = $2, updated_by = $3, updated_at = $4
             WHERE id = $5 AND organization_id = $6",
        )
        .bind(&updated.status)
        .bind(updated.version)
        .bind(actor_id)
        .bind(updated.updated_at)
        .bind(entry_id)
        .bind(organization_id)
        .execute(&mut *tx)
        .await?;
        insert_version(&mut tx, &updated).await?;
        tx.commit().await?;
        Ok(Some(updated))
    }

    /// Archives rather than physically deleting a Brain entry. The history remains queryable.
    pub async fn archive(
        &self,
        organization_id: Uuid,
        entry_id: Uuid,
        actor_id: Uuid,
        can_manage: bool,
    ) -> anyhow::Result<Option<ScopedBrainEntry>> {
        self.update(
            organization_id,
            entry_id,
            ScopedBrainEntryPatch {
                title: None,
                content: None,
                tags: None,
                status: Some("archived".to_string()),
                actor_id,
                can_manage,
            },
        )
        .await
    }

    /// Promotion creates a new draft in the next scope and keeps a pointer to the source entry.
    /// The caller validates the hierarchy and scope permissions before reaching this method.
    pub async fn promote(
        &self,
        organization_id: Uuid,
        source: &ScopedBrainEntry,
        target: &BrainScopeTarget,
        actor_id: Uuid,
    ) -> anyhow::Result<ScopedBrainEntry> {
        self.create(
            organization_id,
            target,
            ScopedBrainEntryDraft {
                kind: source.kind.clone(),
                title: source.title.clone(),
                content: source.content.clone(),
                tags: source.tags.clone(),
                source_entry_id: Some(source.id),
                actor_id,
            },
        )
        .await
    }

    /// Creates an active human-memory row (the facade never drafts, unlike native entries).
    pub(crate) async fn create_human_memory(
        &self,
        organization_id: Uuid,
        target: &BrainScopeTarget,
        draft: HumanMemoryDraft,
    ) -> anyhow::Result<HumanMemoryRow> {
        Ok(self
            .create_human_memory_with_suggestion(organization_id, target, draft)
            .await?
            .0)
    }

    /// Same as `create_human_memory`, also returning a near-duplicate suggestion when SimHash
    /// finds an existing active row in the same scope.
    pub(crate) async fn create_human_memory_with_suggestion(
        &self,
        organization_id: Uuid,
        target: &BrainScopeTarget,
        draft: HumanMemoryDraft,
    ) -> anyhow::Result<(HumanMemoryRow, Option<NearDuplicateSuggestion>)> {
        if !target.is_valid() {
            anyhow::bail!("Brain scope target is invalid");
        }
        let fact_type = if draft.fact_type == "experience" {
            "experience"
        } else {
            "world"
        };
        let content_hash = memory_content_hash(&draft.memory_type, &draft.title, &draft.content);
        let HumanMemoryDraft {
            kind,
            memory_type,
            mut title,
            mut content,
            repository_id,
            vertical,
            mut source,
            author_name,
            confidence,
            mut evidence_refs,
            approved_decision,
            actor_id,
            ..
        } = draft;
        {
            // author_name is attribution metadata (an internal actor email); keeping it literal
            // preserves provenance, while the user-controlled memory text is defended.
            let mut fields: Vec<&mut String> = vec![&mut title, &mut content, &mut source];
            for reference in evidence_refs.iter_mut() {
                fields.push(reference);
            }
            defense::defend_fields(
                &self.pool,
                Some(organization_id),
                Some(actor_id),
                &mut fields,
            )
            .await?;
        }
        let now = Utc::now();
        let id = Uuid::new_v4();
        let simhash = similarity::simhash(&title, &content);
        let mut tx = self.pool.begin().await?;
        // Replay idempotency: the same normalized memory in the same scope returns the stored row.
        let existing = sqlx::query_as::<_, HumanMemoryRow>(&format!(
            "SELECT {HUMAN_MEMORY_COLUMNS} FROM scoped_brain_entries \
             WHERE organization_id = $1 AND scope = $2 \
               AND owner_user_id IS NOT DISTINCT FROM $3 \
               AND team_id IS NOT DISTINCT FROM $4 \
               AND project_id IS NOT DISTINCT FROM $5 \
               AND agent_id IS NOT DISTINCT FROM $6 \
               AND content_hash = $7 AND status <> 'archived' \
             LIMIT 1"
        ))
        .bind(organization_id)
        .bind(&target.scope)
        .bind(target.owner_user_id)
        .bind(target.team_id)
        .bind(target.project_id)
        .bind(target.agent_id)
        .bind(&content_hash)
        .fetch_optional(&mut *tx)
        .await?;
        if let Some(existing) = existing {
            tx.commit().await?;
            return Ok((existing, None));
        }
        let suggestion =
            find_near_duplicate(&mut tx, organization_id, target, &title, &content).await?;
        let inserted = sqlx::query_as::<_, HumanMemoryRow>(
            r#"
            INSERT INTO scoped_brain_entries
                (id, organization_id, scope, owner_user_id, team_id, project_id, agent_id,
                 repository_id, vertical, kind, memory_type, title, content, tags, status,
                 version, source_entry_id, source, author_name, confidence, evidence_refs,
                 approved_decision, fact_type, content_hash, simhash, created_by, updated_by,
                 created_at, updated_at)
            VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, '[]'::jsonb,
                    'active', 1, NULL, $14, $15, $16, $17, $18, $19, $20, $21, $22, $22, $23, $23)
            RETURNING id, organization_id, scope, owner_user_id, team_id, project_id, agent_id,
                      repository_id, vertical, kind, memory_type, title, content, tags, status,
                      version, source_entry_id, source, author_name, confidence, evidence_refs,
                      supersedes_id, superseded_by_id, invalidation_reason, approved_decision,
                      fact_type, legacy_id, content_hash, created_by, updated_by, created_at,
                      updated_at
            "#,
        )
        .bind(id)
        .bind(organization_id)
        .bind(&target.scope)
        .bind(target.owner_user_id)
        .bind(target.team_id)
        .bind(target.project_id)
        .bind(target.agent_id)
        .bind(repository_id)
        .bind(vertical.as_deref())
        .bind(&kind)
        .bind(&memory_type)
        .bind(&title)
        .bind(&content)
        .bind(&source)
        .bind(&author_name)
        .bind(confidence)
        .bind(&evidence_refs)
        .bind(approved_decision)
        .bind(fact_type)
        .bind(&content_hash)
        .bind(simhash)
        .bind(actor_id)
        .bind(now)
        .fetch_one(&mut *tx)
        .await;
        let row = match inserted {
            Ok(row) => row,
            Err(sqlx::Error::Database(error)) if error.is_unique_violation() => {
                tx.rollback().await?;
                let existing = sqlx::query_as::<_, HumanMemoryRow>(&format!(
                    "SELECT {HUMAN_MEMORY_COLUMNS} FROM scoped_brain_entries \
                     WHERE organization_id = $1 AND scope = $2 \
                       AND owner_user_id IS NOT DISTINCT FROM $3 \
                       AND team_id IS NOT DISTINCT FROM $4 \
                       AND project_id IS NOT DISTINCT FROM $5 \
                       AND agent_id IS NOT DISTINCT FROM $6 \
                       AND content_hash = $7 AND status <> 'archived' \
                     LIMIT 1"
                ))
                .bind(organization_id)
                .bind(&target.scope)
                .bind(target.owner_user_id)
                .bind(target.team_id)
                .bind(target.project_id)
                .bind(target.agent_id)
                .bind(&content_hash)
                .fetch_one(&self.pool)
                .await?;
                return Ok((existing, None));
            }
            Err(error) => return Err(error.into()),
        };
        let entry = ScopedBrainEntry {
            id,
            organization_id,
            scope: target.scope.clone(),
            scope_id: match target.scope.as_str() {
                "owner" => target.owner_user_id,
                "team" => target.team_id,
                "project" => target.project_id,
                "agent" => target.agent_id,
                _ => Some(organization_id),
            }
            .expect("validated target carries its scope id"),
            kind,
            title,
            content,
            tags: Vec::new(),
            status: "active".to_string(),
            version: 1,
            source_entry_id: None,
            created_by: actor_id,
            updated_by: actor_id,
            created_at: now,
            updated_at: now,
            approved_decision,
            suggested_entry_id: None,
            suggestion: None,
        };
        store_embedding(&mut tx, id, &entry.title, &entry.content).await?;
        insert_version(&mut tx, &entry).await?;
        tx.commit().await?;
        Ok((row, suggestion))
    }

    pub(crate) async fn list_human_memories(
        &self,
        organization_id: Uuid,
        include_invalidated: bool,
    ) -> anyhow::Result<Vec<HumanMemoryRow>> {
        sqlx::query_as::<_, HumanMemoryRow>(&format!(
            "SELECT {HUMAN_MEMORY_COLUMNS} FROM scoped_brain_entries \
             WHERE organization_id = $1 AND status IN ('active', 'archived') \
               AND ($2 OR status = 'active') \
             ORDER BY created_at DESC, id DESC \
             LIMIT 500"
        ))
        .bind(organization_id)
        .bind(include_invalidated)
        .fetch_all(&self.pool)
        .await
        .map_err(Into::into)
    }

    pub(crate) async fn get_human_memory(
        &self,
        organization_id: Uuid,
        entry_id: Uuid,
    ) -> anyhow::Result<Option<HumanMemoryRow>> {
        let row = sqlx::query_as::<_, HumanMemoryRow>(&format!(
            "SELECT {HUMAN_MEMORY_COLUMNS} FROM scoped_brain_entries \
             WHERE organization_id = $1 AND id = $2 AND status <> 'draft'"
        ))
        .bind(organization_id)
        .bind(entry_id)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row)
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn patch_human_memory(
        &self,
        organization_id: Uuid,
        entry_id: Uuid,
        patch: HumanMemoryPatch,
        actor_id: Uuid,
        actor_name: &str,
        actor_email: &str,
        supersede: bool,
    ) -> anyhow::Result<HumanPatchOutcome> {
        let mut tx = self.pool.begin().await?;
        let current = sqlx::query_as::<_, HumanMemoryRow>(&format!(
            "SELECT {HUMAN_MEMORY_COLUMNS} FROM scoped_brain_entries \
             WHERE organization_id = $1 AND id = $2 AND status <> 'draft' FOR UPDATE"
        ))
        .bind(organization_id)
        .bind(entry_id)
        .fetch_optional(&mut *tx)
        .await?;
        let Some(current) = current else {
            return Ok(HumanPatchOutcome::NotFound);
        };

        let valid_title = patch.title.filter(|text| text.trim().chars().count() >= 3);
        let valid_content = patch
            .content
            .filter(|text| text.trim().chars().count() >= 5);

        if current.approved_decision && !supersede {
            return Ok(HumanPatchOutcome::ApprovedImmutable);
        }

        let mut next_title = valid_title.unwrap_or_else(|| current.title.clone());
        let mut next_content = valid_content.unwrap_or_else(|| current.content.clone());
        let mut next_source = patch
            .source
            .filter(|text| !text.trim().is_empty())
            .unwrap_or_else(|| format!("supersede:{entry_id}"));
        let mut next_evidence_refs = current.evidence_refs.clone();
        {
            let mut fields: Vec<&mut String> = vec![&mut next_title, &mut next_content];
            if current.approved_decision && supersede {
                fields.push(&mut next_source);
                for reference in next_evidence_refs.iter_mut() {
                    fields.push(reference);
                }
            }
            defense::defend_fields(
                &self.pool,
                Some(organization_id),
                Some(actor_id),
                &mut fields,
            )
            .await?;
        }

        if current.approved_decision && supersede {
            let now = Utc::now();
            let new_id = Uuid::new_v4();
            let new_version = current.version + 1;
            let (new_status, new_approved) = match patch.status_wire.as_deref() {
                Some("active") => ("active", false),
                Some("invalidated") => ("archived", false),
                _ => ("active", true),
            };
            let new_simhash = similarity::simhash(&next_title, &next_content);
            let inserted = sqlx::query_as::<_, HumanMemoryRow>(
                r#"
                INSERT INTO scoped_brain_entries
                    (id, organization_id, scope, owner_user_id, team_id, project_id, agent_id,
                     repository_id, vertical, kind, memory_type, title, content, tags, status,
                     version, source_entry_id, source, author_name, confidence, evidence_refs,
                     supersedes_id, approved_decision, fact_type, simhash, created_by, updated_by,
                     created_at, updated_at)
                VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, NULL, $17, $18, $19, $20, $21, $22, $23, $24, $25, $25, $26, $26)
                RETURNING id, organization_id, scope, owner_user_id, team_id, project_id, agent_id,
                          repository_id, vertical, kind, memory_type, title, content, tags, status,
                          version, source_entry_id, source, author_name, confidence, evidence_refs,
                          supersedes_id, superseded_by_id, invalidation_reason, approved_decision,
                          fact_type, legacy_id, content_hash, created_by, updated_by, created_at,
                          updated_at
                "#,
            )
            .bind(new_id)
            .bind(organization_id)
            .bind(&current.scope)
            .bind(current.owner_user_id)
            .bind(current.team_id)
            .bind(current.project_id)
            .bind(current.agent_id)
            .bind(current.repository_id)
            .bind(current.vertical.as_deref())
            .bind(&current.kind)
            .bind(current.memory_type.as_deref())
            .bind(&next_title)
            .bind(&next_content)
            .bind(&current.tags)
            .bind(new_status)
            .bind(new_version)
            .bind(&next_source)
            .bind(actor_name)
            .bind(patch.confidence.unwrap_or(current.confidence))
            .bind(&next_evidence_refs)
            .bind(entry_id)
            .bind(new_approved)
            .bind(&current.fact_type)
            .bind(new_simhash)
            .bind(actor_id)
            .bind(now)
            .fetch_one(&mut *tx)
            .await?;
            let entry = ScopedBrainEntry {
                id: new_id,
                organization_id,
                scope: current.scope.clone(),
                scope_id: match current.scope.as_str() {
                    "owner" => current.owner_user_id,
                    "team" => current.team_id,
                    "project" => current.project_id,
                    "agent" => current.agent_id,
                    _ => Some(organization_id),
                }
                .expect("stored row carries its scope id"),
                kind: current.kind.clone(),
                title: inserted.title.clone(),
                content: inserted.content.clone(),
                tags: serde_json::from_value(current.tags.clone()).unwrap_or_default(),
                status: new_status.to_string(),
                version: new_version,
                source_entry_id: None,
                created_by: actor_id,
                updated_by: actor_id,
                created_at: now,
                updated_at: now,
                approved_decision: new_approved,
                suggested_entry_id: None,
                suggestion: None,
            };
            store_embedding(&mut tx, new_id, &entry.title, &entry.content).await?;
            insert_version(&mut tx, &entry).await?;
            let reason = format!("Superseded by {new_id} (v{new_version}) by {actor_email}");
            sqlx::query(
                "UPDATE scoped_brain_entries SET status = 'archived', superseded_by_id = $3, \
                 invalidation_reason = $4, updated_at = $5 \
                 WHERE id = $1 AND organization_id = $2",
            )
            .bind(entry_id)
            .bind(organization_id)
            .bind(new_id)
            .bind(&reason)
            .bind(now)
            .execute(&mut *tx)
            .await?;
            tx.commit().await?;
            let fresh = self
                .get_human_memory(organization_id, new_id)
                .await?
                .expect("fresh row readable");
            let old = self
                .get_human_memory(organization_id, entry_id)
                .await?
                .expect("old row readable");
            return Ok(HumanPatchOutcome::Superseded { fresh, old });
        }

        let (next_status, next_approved) = match patch.status_wire.as_deref() {
            Some("active") => ("active", false),
            Some("approved_decision") => ("active", true),
            _ => (current.status.as_str(), current.approved_decision),
        };
        let next_confidence = patch
            .confidence
            .filter(|value| value.is_finite())
            .map(|value| value.clamp(0.0, 1.0))
            .unwrap_or(current.confidence);
        let next_version = current
            .version
            .checked_add(1)
            .ok_or_else(|| anyhow::anyhow!("Brain entry version limit reached"))?;
        let next_simhash = similarity::simhash(&next_title, &next_content);
        let now = Utc::now();
        sqlx::query(
            "UPDATE scoped_brain_entries SET title = $3, content = $4, status = $5, \
             approved_decision = $6, confidence = $7, version = $8, updated_by = $9, updated_at = $10, \
             simhash = $11 WHERE id = $1 AND organization_id = $2",
        )
        .bind(entry_id)
        .bind(organization_id)
        .bind(&next_title)
        .bind(&next_content)
        .bind(next_status)
        .bind(next_approved)
        .bind(next_confidence)
        .bind(next_version)
        .bind(actor_id)
        .bind(now)
        .bind(next_simhash)
        .execute(&mut *tx)
        .await?;
        let entry = ScopedBrainEntry {
            id: entry_id,
            organization_id,
            scope: current.scope.clone(),
            scope_id: match current.scope.as_str() {
                "owner" => current.owner_user_id,
                "team" => current.team_id,
                "project" => current.project_id,
                "agent" => current.agent_id,
                _ => Some(organization_id),
            }
            .expect("stored row carries its scope id"),
            kind: current.kind.clone(),
            title: next_title,
            content: next_content,
            tags: serde_json::from_value(current.tags.clone()).unwrap_or_default(),
            status: next_status.to_string(),
            version: next_version,
            source_entry_id: current.source_entry_id,
            created_by: current.created_by.unwrap_or(actor_id),
            updated_by: actor_id,
            created_at: current.created_at,
            updated_at: now,
            approved_decision: next_approved,
            suggested_entry_id: None,
            suggestion: None,
        };
        store_embedding(&mut tx, entry_id, &entry.title, &entry.content).await?;
        insert_version(&mut tx, &entry).await?;
        tx.commit().await?;
        let updated = self
            .get_human_memory(organization_id, entry_id)
            .await?
            .expect("updated row readable");
        Ok(HumanPatchOutcome::Updated(updated))
    }

    pub(crate) async fn invalidate_human_memory(
        &self,
        organization_id: Uuid,
        entry_id: Uuid,
        reason: &str,
        actor_id: Uuid,
    ) -> anyhow::Result<Option<HumanMemoryRow>> {
        let mut reason = reason.to_string();
        {
            let mut fields: Vec<&mut String> = vec![&mut reason];
            defense::defend_fields(
                &self.pool,
                Some(organization_id),
                Some(actor_id),
                &mut fields,
            )
            .await?;
        }
        let row = sqlx::query_as::<_, HumanMemoryRow>(
            "UPDATE scoped_brain_entries SET status = 'archived', invalidation_reason = $3, \
             updated_by = $4, updated_at = now() \
             WHERE id = $1 AND organization_id = $2 AND status <> 'draft' \
             RETURNING id, organization_id, scope, owner_user_id, team_id, project_id, agent_id, \
             repository_id, vertical, kind, memory_type, title, content, tags, status, version, \
             source_entry_id, source, author_name, confidence, evidence_refs, supersedes_id, \
             superseded_by_id, invalidation_reason, approved_decision, fact_type, legacy_id, \
             content_hash, created_by, updated_by, created_at, updated_at",
        )
        .bind(entry_id)
        .bind(organization_id)
        .bind(&reason)
        .bind(actor_id)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row)
    }
}

async fn insert_version(
    tx: &mut Transaction<'_, sqlx::Postgres>,
    entry: &ScopedBrainEntry,
) -> anyhow::Result<()> {
    sqlx::query(
        "INSERT INTO scoped_brain_entry_versions
         (entry_id, version, title, content, tags, status, source_entry_id, created_by, created_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
    )
    .bind(entry.id)
    .bind(entry.version)
    .bind(&entry.title)
    .bind(&entry.content)
    .bind(serde_json::to_value(&entry.tags)?)
    .bind(&entry.status)
    .bind(entry.source_entry_id)
    .bind(entry.updated_by)
    .bind(entry.updated_at)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

async fn find_near_duplicate(
    conn: &mut sqlx::PgConnection,
    organization_id: Uuid,
    target: &BrainScopeTarget,
    title: &str,
    content: &str,
) -> anyhow::Result<Option<NearDuplicateSuggestion>> {
    let target_tokens = similarity::token_set(&format!("{title} {content}"));
    if target_tokens.is_empty() {
        return Ok(None);
    }
    let target_hash = similarity::simhash(title, content);
    let rows = sqlx::query(
        "SELECT id, title, content, simhash FROM scoped_brain_entries
         WHERE organization_id = $1 AND scope = $2
           AND owner_user_id IS NOT DISTINCT FROM $3
           AND team_id IS NOT DISTINCT FROM $4
           AND project_id IS NOT DISTINCT FROM $5
           AND agent_id IS NOT DISTINCT FROM $6
           AND status = 'active'
         ORDER BY updated_at DESC, id DESC
         LIMIT 500",
    )
    .bind(organization_id)
    .bind(&target.scope)
    .bind(target.owner_user_id)
    .bind(target.team_id)
    .bind(target.project_id)
    .bind(target.agent_id)
    .fetch_all(&mut *conn)
    .await?;
    let mut best: Option<(u32, f64, Uuid, String)> = None;
    for row in rows {
        let id: Uuid = row.try_get(0)?;
        let candidate_title: String = row.try_get(1)?;
        let candidate_content: String = row.try_get(2)?;
        let stored_hash: Option<i64> = row.try_get(3)?;
        let candidate_hash = stored_hash
            .unwrap_or_else(|| similarity::simhash(&candidate_title, &candidate_content));
        let candidate_tokens =
            similarity::token_set(&format!("{candidate_title} {candidate_content}"));
        let Some((distance, similarity)) = similarity::near_duplicate_match(
            target_hash,
            &target_tokens,
            candidate_hash,
            &candidate_tokens,
        ) else {
            continue;
        };
        let better = best
            .as_ref()
            .is_none_or(|(best_distance, best_similarity, _, _)| {
                distance < *best_distance
                    || (distance == *best_distance && similarity > *best_similarity)
            });
        if better {
            best = Some((distance, similarity, id, candidate_title));
        }
    }
    Ok(best.map(
        |(distance, similarity, id, title)| NearDuplicateSuggestion {
            id,
            title,
            distance,
            similarity,
        },
    ))
}

async fn store_embedding(
    conn: &mut sqlx::PgConnection,
    entry_id: Uuid,
    title: &str,
    content: &str,
) -> anyhow::Result<()> {
    if !similarity::pgvector_available_conn(conn).await? {
        return Ok(());
    }
    let vector =
        similarity::vector_literal(&similarity::embed_text(&format!("{title}\n{content}")));
    sqlx::query("UPDATE scoped_brain_entries SET embedding = $1::vector WHERE id = $2")
        .bind(vector)
        .bind(entry_id)
        .execute(&mut *conn)
        .await?;
    Ok(())
}

/// Deterministic content hash for human memory replay idempotency.
pub(crate) fn memory_content_hash(memory_type: &str, title: &str, content: &str) -> String {
    use sha2::{Digest, Sha256};
    let normalize = |text: &str| {
        text.split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase()
    };
    let mut hasher = Sha256::new();
    hasher.update(normalize(memory_type).as_bytes());
    hasher.update(b"\n");
    hasher.update(normalize(title).as_bytes());
    hasher.update(b"\n");
    hasher.update(normalize(content).as_bytes());
    format!("{:x}", hasher.finalize())
}

fn map_version(row: sqlx::postgres::PgRow) -> anyhow::Result<ScopedBrainEntryVersion> {
    let tags: serde_json::Value = row.try_get(4)?;
    Ok(ScopedBrainEntryVersion {
        entry_id: row.try_get(0)?,
        version: row.try_get(1)?,
        title: row.try_get(2)?,
        content: row.try_get(3)?,
        tags: serde_json::from_value(tags)?,
        status: row.try_get(5)?,
        source_entry_id: row.try_get(6)?,
        created_by: row.try_get(7)?,
        created_at: row.try_get(8)?,
    })
}

fn map_entry(row: sqlx::postgres::PgRow) -> anyhow::Result<ScopedBrainEntry> {
    let scope: String = row.try_get(2)?;
    let owner_user_id: Option<Uuid> = row.try_get(3)?;
    let team_id: Option<Uuid> = row.try_get(4)?;
    let project_id: Option<Uuid> = row.try_get(5)?;
    let agent_id: Option<Uuid> = row.try_get(6)?;
    let organization_id: Uuid = row.try_get(1)?;
    let scope_id = match scope.as_str() {
        "owner" => owner_user_id,
        "team" => team_id,
        "project" => project_id,
        "agent" => agent_id,
        "organization" => Some(organization_id),
        _ => None,
    }
    .ok_or_else(|| anyhow::anyhow!("persisted Brain entry has an invalid scope target"))?;
    let tags: serde_json::Value = row.try_get(10)?;

    Ok(ScopedBrainEntry {
        id: row.try_get(0)?,
        organization_id,
        scope,
        scope_id,
        kind: row.try_get(7)?,
        title: row.try_get(8)?,
        content: row.try_get(9)?,
        tags: serde_json::from_value(tags)?,
        status: row.try_get(11)?,
        version: row.try_get(12)?,
        source_entry_id: row.try_get(13)?,
        created_by: row.try_get(14)?,
        updated_by: row.try_get(15)?,
        created_at: row.try_get(16)?,
        updated_at: row.try_get(17)?,
        approved_decision: row.try_get(18)?,
        suggested_entry_id: None,
        suggestion: None,
    })
}
