use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use axum::{
    extract::{Query, State},
    http::HeaderMap,
    routing::{get, post},
    Json, Router,
};
use chrono::{DateTime, Utc};
use kepler_knowledge_engine::{
    detect_git_head, index_repository, ConfidenceKind, EdgeRelation, KnowledgeEdge, KnowledgeGraph,
    KnowledgeGraphSnapshot, KnowledgeNode, NodeKind,
};
use serde::{Deserialize, Serialize};
use sqlx::QueryBuilder;
use sqlx::{PgPool, Row};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::{api::guards, error::ApiError, state::AppState};

/// Rows per insert: twelve columns each, well under the 65,535 parameters of one statement.
const INSERT_BLOCK: usize = 1000;

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct KnowledgeRepositoryRecord {
    pub id: Uuid,
    pub organization_id: Uuid,
    pub project_id: Option<Uuid>,
    pub name: String,
    pub root_path: String,
    pub last_commit_sha: Option<String>,
    pub files_indexed: i32,
    pub status: String,
    pub indexed_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct KnowledgeNodeDto {
    pub id: Uuid,
    pub repository_id: Uuid,
    pub key: String,
    pub kind: String,
    pub name: String,
    pub file_path: String,
    pub start_line: i32,
    pub end_line: i32,
    pub language: String,
    pub commit_sha: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct KnowledgeEdgeDto {
    pub id: Uuid,
    pub repository_id: Uuid,
    pub source_key: String,
    pub target_key: String,
    pub relation: String,
    pub confidence_kind: String,
    pub confidence_score: f32,
    pub evidence_file: String,
    pub evidence_line: i32,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct IndexRepositoryPayload {
    pub project_id: Option<Uuid>,
    pub name: String,
    pub root_path: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct IndexRepositoryResponse {
    pub repository: KnowledgeRepositoryRecord,
    pub nodes_count: usize,
    pub edges_count: usize,
    pub cycles: Vec<Vec<String>>,
}

#[derive(Debug, Deserialize, IntoParams, ToSchema)]
pub struct KnowledgeQueryParams {
    pub q: Option<String>,
}

#[derive(Debug, Deserialize, IntoParams, ToSchema)]
pub struct ExplainSymbolParams {
    pub symbol: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ExplainSymbolResponse {
    pub symbol: String,
    pub definitions: Vec<KnowledgeNodeDto>,
    pub incoming: Vec<KnowledgeEdgeDto>,
    pub outgoing: Vec<KnowledgeEdgeDto>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct ImpactAnalysisPayload {
    pub repository_id: Uuid,
    pub changed_files: Vec<String>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ImpactAnalysisResponse {
    pub repository_id: Uuid,
    pub changed_files: Vec<String>,
    pub impacted_files: Vec<String>,
    pub impacted_nodes_count: usize,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct RankFilesPayload {
    pub repository_id: Uuid,
    /// Files the order names; the ranking starts from them.
    pub seed_files: Vec<String>,
    /// How many files to return (default 20, at most 200).
    pub limit: Option<usize>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct RankedFileItem {
    pub file_path: String,
    pub score: f64,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct RankFilesResponse {
    pub repository_id: Uuid,
    pub files: Vec<RankedFileItem>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct CrossRepoImpactPayload {
    pub symbol_or_package: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct CrossRepoImpactItem {
    pub repository_id: Uuid,
    pub repository_name: String,
    pub matching_nodes: Vec<KnowledgeNodeDto>,
}

#[derive(Clone)]
pub struct KnowledgeStore {
    pool: PgPool,
}

impl KnowledgeStore {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    /// The repository already indexed at this commit for this project, with its node and edge counts.
    pub async fn unchanged(
        &self,
        organization_id: Uuid,
        project_id: Option<Uuid>,
        root_path: &str,
        commit_sha: &str,
    ) -> anyhow::Result<Option<(KnowledgeRepositoryRecord, i64, i64)>> {
        let found: Option<(Uuid, String, i32, chrono::DateTime<Utc>, i64, i64)> = sqlx::query_as(
            "SELECT r.id, r.name, r.files_indexed, r.indexed_at, \
             (SELECT count(*) FROM knowledge_nodes n WHERE n.repository_id = r.id), \
             (SELECT count(*) FROM knowledge_edges e WHERE e.repository_id = r.id) \
             FROM knowledge_repositories r WHERE r.organization_id = $1 AND r.root_path = $2 \
             AND r.last_commit_sha = $3 AND r.project_id IS NOT DISTINCT FROM $4",
        )
        .bind(organization_id)
        .bind(root_path)
        .bind(commit_sha)
        .bind(project_id)
        .fetch_optional(&self.pool)
        .await?;
        Ok(
            found.map(|(id, name, files_indexed, indexed_at, nodes, edges)| {
                (
                    KnowledgeRepositoryRecord {
                        id,
                        organization_id,
                        project_id,
                        name,
                        root_path: root_path.to_string(),
                        last_commit_sha: Some(commit_sha.to_string()),
                        files_indexed,
                        status: "indexed".into(),
                        indexed_at,
                    },
                    nodes,
                    edges,
                )
            }),
        )
    }

    pub async fn persist_snapshot(
        &self,
        organization_id: Uuid,
        project_id: Option<Uuid>,
        name: &str,
        snapshot: &KnowledgeGraphSnapshot,
    ) -> anyhow::Result<KnowledgeRepositoryRecord> {
        let mut tx = self.pool.begin().await?;
        let now = Utc::now();

        // Two launches on a project that is not indexed yet both saw "no repository" and both
        // inserted it: one failed on the unique key and the caller got a 502. One at a time per
        // organization and folder; the second one then finds the row and updates it.
        sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
            .bind(format!(
                "knowledge_repositories:{organization_id}:{}",
                snapshot.repository_root
            ))
            .execute(&mut *tx)
            .await?;

        let existing_id: Option<Uuid> = sqlx::query_scalar(
            "SELECT id FROM knowledge_repositories WHERE organization_id = $1 AND root_path = $2",
        )
        .bind(organization_id)
        .bind(&snapshot.repository_root)
        .fetch_optional(&mut *tx)
        .await?;

        let repo_id = existing_id.unwrap_or_else(Uuid::new_v4);
        let files_indexed = i32::try_from(snapshot.files_indexed).unwrap_or(i32::MAX);

        if existing_id.is_some() {
            sqlx::query(
                "UPDATE knowledge_repositories SET project_id = $2, name = $3, last_commit_sha = $4, files_indexed = $5, status = 'indexed', indexed_at = $6 WHERE id = $1",
            )
            .bind(repo_id)
            .bind(project_id)
            .bind(name)
            .bind(&snapshot.commit_sha)
            .bind(files_indexed)
            .bind(now)
            .execute(&mut *tx)
            .await?;

            sqlx::query("DELETE FROM knowledge_edges WHERE repository_id = $1")
                .bind(repo_id)
                .execute(&mut *tx)
                .await?;
            sqlx::query("DELETE FROM knowledge_nodes WHERE repository_id = $1")
                .bind(repo_id)
                .execute(&mut *tx)
                .await?;
        } else {
            sqlx::query(
                "INSERT INTO knowledge_repositories (id, organization_id, project_id, name, root_path, last_commit_sha, files_indexed, status, indexed_at) VALUES ($1, $2, $3, $4, $5, $6, $7, 'indexed', $8)",
            )
            .bind(repo_id)
            .bind(organization_id)
            .bind(project_id)
            .bind(name)
            .bind(&snapshot.repository_root)
            .bind(&snapshot.commit_sha)
            .bind(files_indexed)
            .bind(now)
            .execute(&mut *tx)
            .await?;
        }

        // In blocks: one statement per row took over a minute on a large repository, longer than
        // the caller waits, so such a project was never indexed at all.
        for block in snapshot.nodes.chunks(INSERT_BLOCK) {
            let mut insert = QueryBuilder::new(
                "INSERT INTO knowledge_nodes (id, repository_id, organization_id, node_key, kind, name, file_path, start_line, end_line, language, commit_sha, updated_at) ",
            );
            insert.push_values(block, |mut row, node| {
                row.push_bind(node.id)
                    .push_bind(repo_id)
                    .push_bind(organization_id)
                    .push_bind(&node.key)
                    .push_bind(node_kind_str(node.kind))
                    .push_bind(&node.name)
                    .push_bind(&node.file_path)
                    .push_bind(i32::try_from(node.start_line).unwrap_or(1))
                    .push_bind(i32::try_from(node.end_line).unwrap_or(1))
                    .push_bind(&node.language)
                    .push_bind(&node.commit_sha)
                    .push_bind(now);
            });
            insert.build().execute(&mut *tx).await?;
        }

        for block in snapshot.edges.chunks(INSERT_BLOCK) {
            let mut insert = QueryBuilder::new(
                "INSERT INTO knowledge_edges (id, repository_id, organization_id, source_key, target_key, relation, confidence_kind, confidence_score, evidence_file, evidence_line, computed_at) ",
            );
            insert.push_values(block, |mut row, edge| {
                row.push_bind(edge.id)
                    .push_bind(repo_id)
                    .push_bind(organization_id)
                    .push_bind(&edge.source_key)
                    .push_bind(&edge.target_key)
                    .push_bind(edge_relation_str(edge.relation))
                    .push_bind(confidence_str(edge.confidence_kind))
                    .push_bind(edge.confidence_score)
                    .push_bind(&edge.evidence_file)
                    .push_bind(i32::try_from(edge.evidence_line).unwrap_or(1))
                    .push_bind(edge.computed_at);
            });
            insert.build().execute(&mut *tx).await?;
        }

        tx.commit().await?;

        Ok(KnowledgeRepositoryRecord {
            id: repo_id,
            organization_id,
            project_id,
            name: name.to_string(),
            root_path: snapshot.repository_root.clone(),
            last_commit_sha: snapshot.commit_sha.clone(),
            files_indexed,
            status: "indexed".into(),
            indexed_at: now,
        })
    }

    pub async fn list_repositories(
        &self,
        organization_id: Uuid,
    ) -> anyhow::Result<Vec<KnowledgeRepositoryRecord>> {
        let rows = sqlx::query(
            "SELECT id, organization_id, project_id, name, root_path, last_commit_sha, files_indexed, status, indexed_at FROM knowledge_repositories WHERE organization_id = $1 ORDER BY indexed_at DESC",
        )
        .bind(organization_id)
        .fetch_all(&self.pool)
        .await?;

        rows.into_iter()
            .map(|r| {
                Ok(KnowledgeRepositoryRecord {
                    id: r.try_get(0)?,
                    organization_id: r.try_get(1)?,
                    project_id: r.try_get(2)?,
                    name: r.try_get(3)?,
                    root_path: r.try_get(4)?,
                    last_commit_sha: r.try_get(5)?,
                    files_indexed: r.try_get(6)?,
                    status: r.try_get(7)?,
                    indexed_at: r.try_get(8)?,
                })
            })
            .collect()
    }

    pub async fn query_nodes(
        &self,
        organization_id: Uuid,
        visible: Option<Vec<Uuid>>,
        q: &str,
    ) -> anyhow::Result<Vec<KnowledgeNodeDto>> {
        let pattern = format!("%{}%", q.trim());
        let rows = sqlx::query(
            "SELECT id, repository_id, node_key, kind, name, file_path, start_line, end_line, language, commit_sha FROM knowledge_nodes WHERE organization_id = $1 AND (name ILIKE $2 OR file_path ILIKE $2) AND ($3::uuid[] IS NULL OR repository_id IN (SELECT id FROM knowledge_repositories WHERE project_id IS NULL OR project_id = ANY($3))) ORDER BY name ASC LIMIT 200",
        )
        .bind(organization_id)
        .bind(pattern)
        .bind(visible)
        .fetch_all(&self.pool)
        .await?;

        rows.into_iter().map(map_node_dto).collect()
    }

    pub async fn explain_symbol(
        &self,
        organization_id: Uuid,
        visible: Option<Vec<Uuid>>,
        symbol: &str,
    ) -> anyhow::Result<ExplainSymbolResponse> {
        let def_rows = sqlx::query(
            "SELECT id, repository_id, node_key, kind, name, file_path, start_line, end_line, language, commit_sha FROM knowledge_nodes WHERE organization_id = $1 AND name = $2 AND ($3::uuid[] IS NULL OR repository_id IN (SELECT id FROM knowledge_repositories WHERE project_id IS NULL OR project_id = ANY($3))) ORDER BY file_path ASC LIMIT 50",
        )
        .bind(organization_id)
        .bind(symbol)
        .bind(visible.clone())
        .fetch_all(&self.pool)
        .await?;
        let definitions: Vec<KnowledgeNodeDto> = def_rows
            .into_iter()
            .map(map_node_dto)
            .collect::<anyhow::Result<_>>()?;

        let keys: Vec<String> = definitions.iter().map(|d| d.key.clone()).collect();
        if keys.is_empty() {
            return Ok(ExplainSymbolResponse {
                symbol: symbol.to_string(),
                definitions,
                incoming: Vec::new(),
                outgoing: Vec::new(),
            });
        }

        let inc_rows = sqlx::query(
            "SELECT id, repository_id, source_key, target_key, relation, confidence_kind, confidence_score, evidence_file, evidence_line FROM knowledge_edges WHERE organization_id = $1 AND target_key = ANY($2) AND ($3::uuid[] IS NULL OR repository_id IN (SELECT id FROM knowledge_repositories WHERE project_id IS NULL OR project_id = ANY($3))) LIMIT 200",
        )
        .bind(organization_id)
        .bind(&keys)
        .bind(visible.clone())
        .fetch_all(&self.pool)
        .await?;
        let incoming = inc_rows
            .into_iter()
            .map(map_edge_dto)
            .collect::<anyhow::Result<_>>()?;

        let out_rows = sqlx::query(
            "SELECT id, repository_id, source_key, target_key, relation, confidence_kind, confidence_score, evidence_file, evidence_line FROM knowledge_edges WHERE organization_id = $1 AND source_key = ANY($2) AND ($3::uuid[] IS NULL OR repository_id IN (SELECT id FROM knowledge_repositories WHERE project_id IS NULL OR project_id = ANY($3))) LIMIT 200",
        )
        .bind(organization_id)
        .bind(&keys)
        .bind(visible.clone())
        .fetch_all(&self.pool)
        .await?;
        let outgoing = out_rows
            .into_iter()
            .map(map_edge_dto)
            .collect::<anyhow::Result<_>>()?;

        Ok(ExplainSymbolResponse {
            symbol: symbol.to_string(),
            definitions,
            incoming,
            outgoing,
        })
    }

    pub async fn load_graph(
        &self,
        organization_id: Uuid,
        visible: Option<Vec<Uuid>>,
        repository_id: Uuid,
    ) -> anyhow::Result<Option<KnowledgeGraph>> {
        let repo_row = sqlx::query(
            "SELECT root_path, last_commit_sha, indexed_at, files_indexed FROM knowledge_repositories WHERE id = $1 AND organization_id = $2 AND ($3::uuid[] IS NULL OR project_id IS NULL OR project_id = ANY($3))",
        )
        .bind(repository_id)
        .bind(organization_id)
        .bind(visible)
        .fetch_optional(&self.pool)
        .await?;
        let Some(repo_row) = repo_row else {
            return Ok(None);
        };

        let node_rows = sqlx::query(
            "SELECT id, node_key, kind, name, file_path, start_line, end_line, language, commit_sha FROM knowledge_nodes WHERE repository_id = $1 AND organization_id = $2",
        )
        .bind(repository_id)
        .bind(organization_id)
        .fetch_all(&self.pool)
        .await?;

        let nodes: Vec<KnowledgeNode> = node_rows
            .into_iter()
            .map(|r| {
                let kind_str: String = r.try_get(2)?;
                Ok(KnowledgeNode {
                    id: r.try_get(0)?,
                    key: r.try_get(1)?,
                    kind: parse_node_kind(&kind_str),
                    name: r.try_get(3)?,
                    file_path: r.try_get(4)?,
                    start_line: usize::try_from(r.try_get::<i32, _>(5)?).unwrap_or(1),
                    end_line: usize::try_from(r.try_get::<i32, _>(6)?).unwrap_or(1),
                    language: r.try_get(7)?,
                    commit_sha: r.try_get(8)?,
                })
            })
            .collect::<anyhow::Result<_>>()?;

        let edge_rows = sqlx::query(
            "SELECT id, source_key, target_key, relation, confidence_kind, confidence_score, evidence_file, evidence_line, computed_at FROM knowledge_edges WHERE repository_id = $1 AND organization_id = $2",
        )
        .bind(repository_id)
        .bind(organization_id)
        .fetch_all(&self.pool)
        .await?;

        let edges: Vec<KnowledgeEdge> = edge_rows
            .into_iter()
            .map(|r| {
                let rel_str: String = r.try_get(3)?;
                let conf_str: String = r.try_get(4)?;
                Ok(KnowledgeEdge {
                    id: r.try_get(0)?,
                    source_key: r.try_get(1)?,
                    target_key: r.try_get(2)?,
                    relation: parse_edge_relation(&rel_str),
                    confidence_kind: if conf_str == "extracted" {
                        ConfidenceKind::Extracted
                    } else {
                        ConfidenceKind::Inferred
                    },
                    confidence_score: r.try_get(5)?,
                    evidence_file: r.try_get(6)?,
                    evidence_line: usize::try_from(r.try_get::<i32, _>(7)?).unwrap_or(1),
                    computed_at: r.try_get(8)?,
                })
            })
            .collect::<anyhow::Result<_>>()?;

        Ok(Some(KnowledgeGraph::from_snapshot(
            KnowledgeGraphSnapshot {
                repository_root: repo_row.try_get(0)?,
                commit_sha: repo_row.try_get(1)?,
                indexed_at: repo_row.try_get(2)?,
                files_indexed: usize::try_from(repo_row.try_get::<i32, _>(3)?).unwrap_or(0),
                nodes,
                edges,
            },
        )))
    }
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/knowledge/index", post(index_repo))
        .route("/api/v1/knowledge/repositories", get(list_repos))
        .route("/api/v1/knowledge/query", get(query_graph))
        .route("/api/v1/knowledge/explain", get(explain_symbol))
        .route("/api/v1/knowledge/impact", post(impact_analysis))
        .route("/api/v1/knowledge/rank", post(rank_files))
        .route(
            "/api/v1/knowledge/cross-repo-impact",
            post(cross_repo_impact),
        )
}

#[utoipa::path(
    post,
    path = "/api/v1/knowledge/index",
    tag = "knowledge",
    request_body = IndexRepositoryPayload,
    responses(
        (status = 200, description = "Repository indexed", body = IndexRepositoryResponse),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Forbidden", body = ApiError),
        (status = 422, description = "Validation error", body = ApiError)
    )
)]
pub async fn index_repo(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<IndexRepositoryPayload>,
) -> Result<Json<IndexRepositoryResponse>, ApiError> {
    let context = if let Some(project_id) = payload.project_id {
        guards::ensure_project_access(&state, &headers, project_id).await?
    } else {
        guards::require_auth_context(&state, &headers).await?
    };
    if !context.role.can_create_project() {
        return Err(ApiError::forbidden("Viewers cannot index repositories"));
    }
    if payload.name.trim().is_empty() {
        return Err(ApiError::validation("Repository name cannot be empty"));
    }

    let root = PathBuf::from(&payload.root_path);

    // The same commit was already indexed: a large repository takes half a minute, and callers
    // index before every message. Uncommitted edits wait for the next commit.
    if let Some(commit) = detect_git_head(&root) {
        let known = state
            .knowledge
            .unchanged(
                context.organization.id,
                payload.project_id,
                &root.display().to_string(),
                &commit,
            )
            .await
            .map_err(ApiError::internal)?;
        if let Some((repository, nodes, edges)) = known {
            return Ok(Json(IndexRepositoryResponse {
                repository,
                nodes_count: usize::try_from(nodes).unwrap_or_default(),
                edges_count: usize::try_from(edges).unwrap_or_default(),
                cycles: Vec::new(),
            }));
        }
    }

    let kg = tokio::task::spawn_blocking(move || index_repository(&root))
        .await
        .map_err(ApiError::internal)?
        .map_err(|err| ApiError::validation(err.to_string()))?;

    let cycles = kg.detect_cycles();
    let nodes_count = kg.snapshot.nodes.len();
    let edges_count = kg.snapshot.edges.len();

    let repository = state
        .knowledge
        .persist_snapshot(
            context.organization.id,
            payload.project_id,
            &payload.name,
            &kg.snapshot,
        )
        .await
        .map_err(ApiError::internal)?;

    Ok(Json(IndexRepositoryResponse {
        repository,
        nodes_count,
        edges_count,
        cycles,
    }))
}

#[utoipa::path(
    get,
    path = "/api/v1/knowledge/repositories",
    tag = "knowledge",
    responses(
        (status = 200, description = "Indexed repositories", body = Vec<KnowledgeRepositoryRecord>),
        (status = 401, description = "Unauthorized", body = ApiError)
    )
)]
pub async fn list_repos(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Vec<KnowledgeRepositoryRecord>>, ApiError> {
    let context = guards::require_auth_context(&state, &headers).await?;
    let visible = crate::api::guards::visible_projects(&state, &context).await?;
    let mut repos = state
        .knowledge
        .list_repositories(context.organization.id)
        .await
        .map_err(ApiError::internal)?;
    repos.retain(|repository| visible.sees(repository.project_id));
    Ok(Json(repos))
}

#[utoipa::path(
    get,
    path = "/api/v1/knowledge/query",
    tag = "knowledge",
    params(KnowledgeQueryParams),
    responses(
        (status = 200, description = "Matching knowledge nodes", body = Vec<KnowledgeNodeDto>),
        (status = 401, description = "Unauthorized", body = ApiError)
    )
)]
pub async fn query_graph(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(params): Query<KnowledgeQueryParams>,
) -> Result<Json<Vec<KnowledgeNodeDto>>, ApiError> {
    let context = guards::require_auth_context(&state, &headers).await?;
    let visible = crate::api::guards::visible_projects(&state, &context).await?;
    let nodes = state
        .knowledge
        .query_nodes(
            context.organization.id,
            visible.ids(),
            params.q.as_deref().unwrap_or(""),
        )
        .await
        .map_err(ApiError::internal)?;
    Ok(Json(nodes))
}

#[utoipa::path(
    get,
    path = "/api/v1/knowledge/explain",
    tag = "knowledge",
    params(ExplainSymbolParams),
    responses(
        (status = 200, description = "Symbol explanation", body = ExplainSymbolResponse),
        (status = 401, description = "Unauthorized", body = ApiError)
    )
)]
pub async fn explain_symbol(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(params): Query<ExplainSymbolParams>,
) -> Result<Json<ExplainSymbolResponse>, ApiError> {
    let context = guards::require_auth_context(&state, &headers).await?;
    let visible = crate::api::guards::visible_projects(&state, &context).await?;
    let explanation = state
        .knowledge
        .explain_symbol(context.organization.id, visible.ids(), &params.symbol)
        .await
        .map_err(ApiError::internal)?;
    Ok(Json(explanation))
}

#[utoipa::path(
    post,
    path = "/api/v1/knowledge/impact",
    tag = "knowledge",
    request_body = ImpactAnalysisPayload,
    responses(
        (status = 200, description = "Impact analysis report", body = ImpactAnalysisResponse),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 422, description = "Repository not found", body = ApiError)
    )
)]
pub async fn impact_analysis(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<ImpactAnalysisPayload>,
) -> Result<Json<ImpactAnalysisResponse>, ApiError> {
    let context = guards::require_auth_context(&state, &headers).await?;
    let visible = crate::api::guards::visible_projects(&state, &context).await?;
    let kg = state
        .knowledge
        .load_graph(
            context.organization.id,
            visible.ids(),
            payload.repository_id,
        )
        .await
        .map_err(ApiError::internal)?
        .ok_or_else(|| ApiError::validation("Knowledge repository not found"))?;

    let report = kg.impact_analysis(&payload.changed_files);
    Ok(Json(ImpactAnalysisResponse {
        repository_id: payload.repository_id,
        changed_files: report.changed_files,
        impacted_files: report.impacted_files,
        impacted_nodes_count: report.impacted_nodes.len(),
    }))
}

#[utoipa::path(
    post,
    path = "/api/v1/knowledge/rank",
    tag = "knowledge",
    request_body = RankFilesPayload,
    responses(
        (status = 200, description = "Files most connected to the seed files, best first", body = RankFilesResponse),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 422, description = "Repository not found", body = ApiError)
    )
)]
pub async fn rank_files(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<RankFilesPayload>,
) -> Result<Json<RankFilesResponse>, ApiError> {
    let context = guards::require_auth_context(&state, &headers).await?;
    let visible = crate::api::guards::visible_projects(&state, &context).await?;
    let kg = state
        .knowledge
        .load_graph(
            context.organization.id,
            visible.ids(),
            payload.repository_id,
        )
        .await
        .map_err(ApiError::internal)?
        .ok_or_else(|| ApiError::validation("Knowledge repository not found"))?;

    let limit = payload.limit.unwrap_or(20).clamp(1, 200);
    let files = kg
        .rank_files(&payload.seed_files, limit)
        .into_iter()
        .map(|ranked| RankedFileItem {
            file_path: ranked.file_path,
            score: ranked.score,
        })
        .collect();
    Ok(Json(RankFilesResponse {
        repository_id: payload.repository_id,
        files,
    }))
}

#[utoipa::path(
    post,
    path = "/api/v1/knowledge/cross-repo-impact",
    tag = "knowledge",
    request_body = CrossRepoImpactPayload,
    responses(
        (status = 200, description = "Cross-repository impact across tenant", body = Vec<CrossRepoImpactItem>),
        (status = 401, description = "Unauthorized", body = ApiError)
    )
)]
pub async fn cross_repo_impact(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<CrossRepoImpactPayload>,
) -> Result<Json<Vec<CrossRepoImpactItem>>, ApiError> {
    let context = guards::require_auth_context(&state, &headers).await?;
    let visible = crate::api::guards::visible_projects(&state, &context).await?;
    let repos = state
        .knowledge
        .list_repositories(context.organization.id)
        .await
        .map_err(ApiError::internal)?;
    let repo_names: HashMap<Uuid, String> = repos.into_iter().map(|r| (r.id, r.name)).collect();

    let matching = state
        .knowledge
        .query_nodes(
            context.organization.id,
            visible.ids(),
            &payload.symbol_or_package,
        )
        .await
        .map_err(ApiError::internal)?;

    let mut grouped: HashMap<Uuid, Vec<KnowledgeNodeDto>> = HashMap::new();
    let mut seen_repos = HashSet::new();
    for node in matching {
        seen_repos.insert(node.repository_id);
        grouped.entry(node.repository_id).or_default().push(node);
    }

    let mut out = Vec::new();
    for repo_id in seen_repos {
        if let Some(name) = repo_names.get(&repo_id) {
            out.push(CrossRepoImpactItem {
                repository_id: repo_id,
                repository_name: name.clone(),
                matching_nodes: grouped.remove(&repo_id).unwrap_or_default(),
            });
        }
    }
    Ok(Json(out))
}

fn map_node_dto(row: sqlx::postgres::PgRow) -> anyhow::Result<KnowledgeNodeDto> {
    Ok(KnowledgeNodeDto {
        id: row.try_get(0)?,
        repository_id: row.try_get(1)?,
        key: row.try_get(2)?,
        kind: row.try_get(3)?,
        name: row.try_get(4)?,
        file_path: row.try_get(5)?,
        start_line: row.try_get(6)?,
        end_line: row.try_get(7)?,
        language: row.try_get(8)?,
        commit_sha: row.try_get(9)?,
    })
}

fn map_edge_dto(row: sqlx::postgres::PgRow) -> anyhow::Result<KnowledgeEdgeDto> {
    Ok(KnowledgeEdgeDto {
        id: row.try_get(0)?,
        repository_id: row.try_get(1)?,
        source_key: row.try_get(2)?,
        target_key: row.try_get(3)?,
        relation: row.try_get(4)?,
        confidence_kind: row.try_get(5)?,
        confidence_score: row.try_get(6)?,
        evidence_file: row.try_get(7)?,
        evidence_line: row.try_get(8)?,
    })
}

fn node_kind_str(kind: NodeKind) -> &'static str {
    match kind {
        NodeKind::File => "file",
        NodeKind::Function => "function",
        NodeKind::Type => "type",
        NodeKind::Table => "table",
        NodeKind::Module => "module",
    }
}

fn parse_node_kind(s: &str) -> NodeKind {
    match s {
        "file" => NodeKind::File,
        "function" => NodeKind::Function,
        "type" => NodeKind::Type,
        "table" => NodeKind::Table,
        _ => NodeKind::Module,
    }
}

fn edge_relation_str(rel: EdgeRelation) -> &'static str {
    match rel {
        EdgeRelation::Defines => "defines",
        EdgeRelation::Imports => "imports",
        EdgeRelation::Calls => "calls",
        EdgeRelation::References => "references",
    }
}

fn parse_edge_relation(s: &str) -> EdgeRelation {
    match s {
        "defines" => EdgeRelation::Defines,
        "imports" => EdgeRelation::Imports,
        "calls" => EdgeRelation::Calls,
        _ => EdgeRelation::References,
    }
}

fn confidence_str(c: ConfidenceKind) -> &'static str {
    match c {
        ConfidenceKind::Extracted => "extracted",
        ConfidenceKind::Inferred => "inferred",
    }
}
