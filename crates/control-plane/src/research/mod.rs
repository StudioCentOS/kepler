use std::collections::BTreeMap;
use std::path::PathBuf;

use axum::{
    extract::{Path, State},
    http::HeaderMap,
    routing::{get, post},
    Json, Router,
};
use chrono::{DateTime, Utc};
use kepler_research_engine::{
    declare_evaluation_contract, run_contract_attempt as execute_contract_attempt,
    run_timed_benchmark, ContractDraft, EvaluationContract, ExperimentDecision, ExperimentManifest,
    HardwareBudget, MetricDirection,
};
use serde::{Deserialize, Serialize};
use sqlx::{PgPool, Row};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{api::guards, error::ApiError, state::AppState};

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ExperimentRecordDto {
    pub id: Uuid,
    pub organization_id: Uuid,
    pub project_id: Option<Uuid>,
    pub title: String,
    pub hypothesis: String,
    pub metric_name: String,
    pub direction: String,
    pub baseline_value: Option<f64>,
    pub candidate_value: Option<f64>,
    pub tests_passed: bool,
    pub decision: String,
    pub duration_ms: i64,
    pub stdout_excerpt: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct RunExperimentPayload {
    pub project_id: Option<Uuid>,
    pub title: String,
    pub hypothesis: String,
    pub metric_name: String,
    pub direction: String,
    pub working_directory: String,
    pub program: String,
    #[serde(default)]
    pub args: Vec<String>,
    pub baseline_value: Option<f64>,
    pub max_duration_secs: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct EvaluationContractDto {
    pub id: Uuid,
    pub organization_id: Uuid,
    pub project_id: Option<Uuid>,
    pub title: String,
    pub hypothesis: String,
    pub metric_name: String,
    pub direction: String,
    pub working_directory: String,
    pub measurement_command: Vec<String>,
    pub arbiter_paths: Vec<String>,
    pub arbiter_sha256: BTreeMap<String, String>,
    pub max_duration_secs: u64,
    pub declared_at: DateTime<Utc>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct DeclareContractPayload {
    pub project_id: Option<Uuid>,
    pub title: String,
    pub hypothesis: String,
    pub metric_name: String,
    pub direction: String,
    pub working_directory: String,
    pub measurement_command: Vec<String>,
    pub arbiter_paths: Vec<String>,
    pub max_duration_secs: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ContractLedgerEntryDto {
    pub seq: i64,
    pub contract_id: Uuid,
    pub organization_id: Uuid,
    pub status: String,
    pub metric_name: String,
    pub baseline_value: Option<f64>,
    pub candidate_value: Option<f64>,
    pub duration_ms: i64,
    pub reason: String,
    pub stdout_excerpt: String,
    pub recorded_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct DeepResearchReportDto {
    pub id: Uuid,
    pub organization_id: Uuid,
    pub project_id: Option<Uuid>,
    pub topic: String,
    pub questions: Vec<String>,
    pub sources: serde_json::Value,
    pub claims: serde_json::Value,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct CreateDeepResearchPayload {
    pub project_id: Option<Uuid>,
    pub topic: String,
    #[serde(default)]
    pub questions: Vec<String>,
    #[serde(default)]
    pub sources: Vec<serde_json::Value>,
    #[serde(default)]
    pub claims: Vec<serde_json::Value>,
}

#[derive(Clone)]
pub struct ResearchStore {
    pool: PgPool,
}

impl ResearchStore {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    pub async fn insert_contract(&self, contract: &EvaluationContractDto) -> anyhow::Result<()> {
        sqlx::query(
            "INSERT INTO research_evaluation_contracts (id, organization_id, project_id, title, hypothesis, metric_name, direction, working_directory, measurement_command, arbiter_paths, arbiter_sha256, max_duration_secs, declared_at) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13)",
        )
        .bind(contract.id)
        .bind(contract.organization_id)
        .bind(contract.project_id)
        .bind(&contract.title)
        .bind(&contract.hypothesis)
        .bind(&contract.metric_name)
        .bind(&contract.direction)
        .bind(&contract.working_directory)
        .bind(serde_json::to_value(&contract.measurement_command)?)
        .bind(serde_json::to_value(&contract.arbiter_paths)?)
        .bind(serde_json::to_value(&contract.arbiter_sha256)?)
        .bind(i64::try_from(contract.max_duration_secs).unwrap_or(i64::MAX))
        .bind(contract.declared_at)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn list_contracts(
        &self,
        organization_id: Uuid,
    ) -> anyhow::Result<Vec<EvaluationContractDto>> {
        let rows = sqlx::query(
            "SELECT id, organization_id, project_id, title, hypothesis, metric_name, direction, working_directory, measurement_command, arbiter_paths, arbiter_sha256, max_duration_secs, declared_at FROM research_evaluation_contracts WHERE organization_id = $1 ORDER BY declared_at DESC LIMIT 100",
        )
        .bind(organization_id)
        .fetch_all(&self.pool)
        .await?;
        rows.into_iter().map(map_contract_row).collect()
    }

    pub async fn get_contract(
        &self,
        organization_id: Uuid,
        contract_id: Uuid,
    ) -> anyhow::Result<Option<EvaluationContractDto>> {
        let row = sqlx::query(
            "SELECT id, organization_id, project_id, title, hypothesis, metric_name, direction, working_directory, measurement_command, arbiter_paths, arbiter_sha256, max_duration_secs, declared_at FROM research_evaluation_contracts WHERE id = $1 AND organization_id = $2",
        )
        .bind(contract_id)
        .bind(organization_id)
        .fetch_optional(&self.pool)
        .await?;
        row.map(map_contract_row).transpose()
    }

    pub async fn latest_kept_value(
        &self,
        organization_id: Uuid,
        contract_id: Uuid,
    ) -> anyhow::Result<Option<f64>> {
        let row = sqlx::query(
            "SELECT candidate_value FROM research_contract_ledger WHERE organization_id = $1 AND contract_id = $2 AND status = 'keep' AND candidate_value IS NOT NULL ORDER BY seq DESC LIMIT 1",
        )
        .bind(organization_id)
        .bind(contract_id)
        .fetch_optional(&self.pool)
        .await?;
        match row {
            Some(row) => Ok(Some(row.try_get(0)?)),
            None => Ok(None),
        }
    }

    pub async fn append_contract_ledger(
        &self,
        entry: &ContractLedgerEntryDto,
    ) -> anyhow::Result<ContractLedgerEntryDto> {
        let row = sqlx::query(
            "INSERT INTO research_contract_ledger (contract_id, organization_id, status, metric_name, baseline_value, candidate_value, duration_ms, reason, stdout_excerpt, recorded_at) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10) RETURNING seq, contract_id, organization_id, status, metric_name, baseline_value, candidate_value, duration_ms, reason, stdout_excerpt, recorded_at",
        )
        .bind(entry.contract_id)
        .bind(entry.organization_id)
        .bind(&entry.status)
        .bind(&entry.metric_name)
        .bind(entry.baseline_value)
        .bind(entry.candidate_value)
        .bind(entry.duration_ms)
        .bind(&entry.reason)
        .bind(&entry.stdout_excerpt)
        .bind(entry.recorded_at)
        .fetch_one(&self.pool)
        .await?;
        map_ledger_row(row)
    }

    pub async fn list_contract_ledger(
        &self,
        organization_id: Uuid,
        contract_id: Uuid,
    ) -> anyhow::Result<Vec<ContractLedgerEntryDto>> {
        let rows = sqlx::query(
            "SELECT seq, contract_id, organization_id, status, metric_name, baseline_value, candidate_value, duration_ms, reason, stdout_excerpt, recorded_at FROM research_contract_ledger WHERE organization_id = $1 AND contract_id = $2 ORDER BY seq ASC LIMIT 1000",
        )
        .bind(organization_id)
        .bind(contract_id)
        .fetch_all(&self.pool)
        .await?;
        rows.into_iter().map(map_ledger_row).collect()
    }

    pub async fn list_experiments(
        &self,
        organization_id: Uuid,
    ) -> anyhow::Result<Vec<ExperimentRecordDto>> {
        let rows = sqlx::query(
            "SELECT id, organization_id, project_id, title, hypothesis, metric_name, direction, baseline_value, candidate_value, tests_passed, decision, duration_ms, stdout_excerpt, created_at FROM research_experiments WHERE organization_id = $1 ORDER BY created_at DESC LIMIT 100",
        )
        .bind(organization_id)
        .fetch_all(&self.pool)
        .await?;

        rows.into_iter()
            .map(|r| {
                Ok(ExperimentRecordDto {
                    id: r.try_get(0)?,
                    organization_id: r.try_get(1)?,
                    project_id: r.try_get(2)?,
                    title: r.try_get(3)?,
                    hypothesis: r.try_get(4)?,
                    metric_name: r.try_get(5)?,
                    direction: r.try_get(6)?,
                    baseline_value: r.try_get(7)?,
                    candidate_value: r.try_get(8)?,
                    tests_passed: r.try_get(9)?,
                    decision: r.try_get(10)?,
                    duration_ms: r.try_get(11)?,
                    stdout_excerpt: r.try_get(12)?,
                    created_at: r.try_get(13)?,
                })
            })
            .collect()
    }

    pub async fn list_reports(
        &self,
        organization_id: Uuid,
    ) -> anyhow::Result<Vec<DeepResearchReportDto>> {
        let rows = sqlx::query(
            "SELECT id, organization_id, project_id, topic, questions, sources, claims, created_at FROM deep_research_reports WHERE organization_id = $1 ORDER BY created_at DESC LIMIT 50",
        )
        .bind(organization_id)
        .fetch_all(&self.pool)
        .await?;

        rows.into_iter()
            .map(|r| {
                Ok(DeepResearchReportDto {
                    id: r.try_get(0)?,
                    organization_id: r.try_get(1)?,
                    project_id: r.try_get(2)?,
                    topic: r.try_get(3)?,
                    questions: serde_json::from_value(r.try_get(4)?)?,
                    sources: r.try_get(5)?,
                    claims: r.try_get(6)?,
                    created_at: r.try_get(7)?,
                })
            })
            .collect()
    }
}

fn map_contract_row(row: sqlx::postgres::PgRow) -> anyhow::Result<EvaluationContractDto> {
    let measurement_command: serde_json::Value = row.try_get(8)?;
    let arbiter_paths: serde_json::Value = row.try_get(9)?;
    let arbiter_sha256: serde_json::Value = row.try_get(10)?;
    let max_duration_secs: i64 = row.try_get(11)?;
    Ok(EvaluationContractDto {
        id: row.try_get(0)?,
        organization_id: row.try_get(1)?,
        project_id: row.try_get(2)?,
        title: row.try_get(3)?,
        hypothesis: row.try_get(4)?,
        metric_name: row.try_get(5)?,
        direction: row.try_get(6)?,
        working_directory: row.try_get(7)?,
        measurement_command: serde_json::from_value(measurement_command)?,
        arbiter_paths: serde_json::from_value(arbiter_paths)?,
        arbiter_sha256: serde_json::from_value(arbiter_sha256)?,
        max_duration_secs: u64::try_from(max_duration_secs)
            .map_err(|_| anyhow::anyhow!("max_duration_secs must be positive"))?,
        declared_at: row.try_get(12)?,
    })
}

fn map_ledger_row(row: sqlx::postgres::PgRow) -> anyhow::Result<ContractLedgerEntryDto> {
    Ok(ContractLedgerEntryDto {
        seq: row.try_get(0)?,
        contract_id: row.try_get(1)?,
        organization_id: row.try_get(2)?,
        status: row.try_get(3)?,
        metric_name: row.try_get(4)?,
        baseline_value: row.try_get(5)?,
        candidate_value: row.try_get(6)?,
        duration_ms: row.try_get(7)?,
        reason: row.try_get(8)?,
        stdout_excerpt: row.try_get(9)?,
        recorded_at: row.try_get(10)?,
    })
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/research/experiments", get(list_experiments))
        .route("/api/v1/research/experiments/run", post(run_experiment))
        .route(
            "/api/v1/research/experiments/{experiment_id}/approve",
            post(approve_experiment),
        )
        .route(
            "/api/v1/research/contracts",
            get(list_contracts).post(declare_contract),
        )
        .route(
            "/api/v1/research/contracts/{contract_id}/attempts",
            post(run_contract_attempt),
        )
        .route(
            "/api/v1/research/contracts/{contract_id}/ledger",
            get(list_contract_ledger),
        )
        .route(
            "/api/v1/research/reports",
            get(list_reports).post(create_report),
        )
}

#[utoipa::path(
    get,
    path = "/api/v1/research/experiments",
    tag = "research",
    responses(
        (status = 200, description = "Research experiments", body = Vec<ExperimentRecordDto>),
        (status = 401, description = "Unauthorized", body = ApiError)
    )
)]
pub async fn list_experiments(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Vec<ExperimentRecordDto>>, ApiError> {
    let context = guards::require_auth_context(&state, &headers).await?;
    let visible = crate::api::guards::visible_projects(&state, &context).await?;
    let mut items = state
        .research
        .list_experiments(context.organization.id)
        .await
        .map_err(ApiError::internal)?;
    items.retain(|experiment| visible.sees(experiment.project_id));
    Ok(Json(items))
}

#[utoipa::path(
    post,
    path = "/api/v1/research/experiments/run",
    tag = "research",
    request_body = RunExperimentPayload,
    responses(
        (status = 200, description = "Experiment executed and evaluated", body = ExperimentRecordDto),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Forbidden", body = ApiError),
        (status = 422, description = "Validation error", body = ApiError)
    )
)]
pub async fn run_experiment(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<RunExperimentPayload>,
) -> Result<Json<ExperimentRecordDto>, ApiError> {
    let context = if let Some(project_id) = payload.project_id {
        guards::ensure_project_access(&state, &headers, project_id).await?
    } else {
        guards::require_auth_context(&state, &headers).await?
    };
    if !context.role.can_create_project() {
        return Err(ApiError::forbidden("Viewers cannot run experiments"));
    }

    let direction = match payload.direction.as_str() {
        "maximize" => MetricDirection::Maximize,
        _ => MetricDirection::Minimize,
    };
    let manifest = ExperimentManifest {
        id: Uuid::new_v4(),
        title: payload.title.clone(),
        hypothesis: payload.hypothesis.clone(),
        metric_name: payload.metric_name.clone(),
        direction,
        budget: HardwareBudget {
            max_duration_secs: payload.max_duration_secs.unwrap_or(120).min(600),
            ..HardwareBudget::default()
        },
    };

    let outcome = run_timed_benchmark(
        &manifest,
        &PathBuf::from(&payload.working_directory),
        &payload.program,
        &payload.args,
        payload.baseline_value,
    )
    .await
    .map_err(|err| ApiError::validation(err.to_string()))?;

    let decision_str = match outcome.decision {
        ExperimentDecision::Keep => "keep",
        ExperimentDecision::Discard => "discard",
        ExperimentDecision::BaselineRecorded => "baseline_recorded",
        ExperimentDecision::RejectedGateFailed => "rejected_gate_failed",
    };

    let duration_ms = i64::try_from(outcome.duration_ms).unwrap_or(i64::MAX);
    sqlx::query(
        "INSERT INTO research_experiments (id, organization_id, project_id, title, hypothesis, metric_name, direction, baseline_value, candidate_value, tests_passed, decision, duration_ms, stdout_excerpt, created_at) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14)",
    )
    .bind(manifest.id)
    .bind(context.organization.id)
    .bind(payload.project_id)
    .bind(&manifest.title)
    .bind(&manifest.hypothesis)
    .bind(&manifest.metric_name)
    .bind(if direction == MetricDirection::Maximize {
        "maximize"
    } else {
        "minimize"
    })
    .bind(outcome.baseline_value)
    .bind(Some(outcome.candidate_value))
    .bind(outcome.tests_passed)
    .bind(decision_str)
    .bind(duration_ms)
    .bind(&outcome.stdout_excerpt)
    .bind(outcome.recorded_at)
    .execute(&state.db)
    .await
    .map_err(ApiError::internal)?;

    Ok(Json(ExperimentRecordDto {
        id: manifest.id,
        organization_id: context.organization.id,
        project_id: payload.project_id,
        title: manifest.title,
        hypothesis: manifest.hypothesis,
        metric_name: manifest.metric_name,
        direction: payload.direction,
        baseline_value: outcome.baseline_value,
        candidate_value: Some(outcome.candidate_value),
        tests_passed: outcome.tests_passed,
        decision: decision_str.into(),
        duration_ms,
        stdout_excerpt: outcome.stdout_excerpt,
        created_at: outcome.recorded_at,
    }))
}

#[utoipa::path(
    get,
    path = "/api/v1/research/reports",
    tag = "research",
    responses(
        (status = 200, description = "Deep research reports", body = Vec<DeepResearchReportDto>),
        (status = 401, description = "Unauthorized", body = ApiError)
    )
)]
pub async fn list_reports(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Vec<DeepResearchReportDto>>, ApiError> {
    let context = guards::require_auth_context(&state, &headers).await?;
    let visible = crate::api::guards::visible_projects(&state, &context).await?;
    let mut reports = state
        .research
        .list_reports(context.organization.id)
        .await
        .map_err(ApiError::internal)?;
    reports.retain(|report| visible.sees(report.project_id));
    Ok(Json(reports))
}

#[utoipa::path(
    post,
    path = "/api/v1/research/reports",
    tag = "research",
    request_body = CreateDeepResearchPayload,
    responses(
        (status = 200, description = "Deep research report persisted", body = DeepResearchReportDto),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Forbidden", body = ApiError)
    )
)]
pub async fn create_report(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<CreateDeepResearchPayload>,
) -> Result<Json<DeepResearchReportDto>, ApiError> {
    let context = guards::require_auth_context(&state, &headers).await?;
    if let Some(project_id) = payload.project_id {
        guards::ensure_project_access(&state, &headers, project_id).await?;
    }
    if !context.role.can_create_project() {
        return Err(ApiError::forbidden(
            "Viewers cannot create research reports",
        ));
    }
    let id = Uuid::new_v4();
    let now = Utc::now();
    let sources = serde_json::to_value(&payload.sources).unwrap_or_default();
    let claims = serde_json::to_value(&payload.claims).unwrap_or_default();
    let questions_val = serde_json::to_value(&payload.questions).unwrap_or_default();

    sqlx::query(
        "INSERT INTO deep_research_reports (id, organization_id, project_id, topic, questions, sources, claims, created_at) VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
    )
    .bind(id)
    .bind(context.organization.id)
    .bind(payload.project_id)
    .bind(&payload.topic)
    .bind(&questions_val)
    .bind(&sources)
    .bind(&claims)
    .bind(now)
    .execute(&state.db)
    .await
    .map_err(ApiError::internal)?;

    Ok(Json(DeepResearchReportDto {
        id,
        organization_id: context.organization.id,
        project_id: payload.project_id,
        topic: payload.topic,
        questions: payload.questions,
        sources,
        claims,
        created_at: now,
    }))
}

#[utoipa::path(
    post,
    path = "/api/v1/research/experiments/{experiment_id}/approve",
    tag = "research",
    params(("experiment_id" = Uuid, Path, description = "Experiment identifier")),
    responses(
        (status = 204, description = "Experiment candidate approved"),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Forbidden", body = ApiError),
        (status = 422, description = "Experiment cannot be approved", body = ApiError)
    )
)]
pub async fn approve_experiment(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(experiment_id): Path<Uuid>,
) -> Result<axum::http::StatusCode, ApiError> {
    let context = guards::require_auth_context(&state, &headers).await?;
    if !context.role.can_manage_members() {
        return Err(ApiError::forbidden(
            "Only admins or owners can approve experiment promotion",
        ));
    }

    let row = sqlx::query(
        "SELECT tests_passed, decision FROM research_experiments WHERE id = $1 AND organization_id = $2",
    )
    .bind(experiment_id)
    .bind(context.organization.id)
    .fetch_optional(&state.db)
    .await
    .map_err(ApiError::internal)?;

    let Some(row) = row else {
        return Err(ApiError::validation("Experiment not found"));
    };
    let tests_passed: bool = row.try_get(0).map_err(ApiError::internal)?;
    let decision: String = row.try_get(1).map_err(ApiError::internal)?;
    if !tests_passed || decision != "keep" {
        return Err(ApiError::validation(
            "Only passing experiments with decision 'keep' can be approved",
        ));
    }

    sqlx::query(
        "UPDATE research_experiments SET approved_at = $3, approved_by = $4 WHERE id = $1 AND organization_id = $2",
    )
    .bind(experiment_id)
    .bind(context.organization.id)
    .bind(Utc::now())
    .bind(context.user.id)
    .execute(&state.db)
    .await
    .map_err(ApiError::internal)?;

    Ok(axum::http::StatusCode::NO_CONTENT)
}

#[utoipa::path(
    get,
    path = "/api/v1/research/contracts",
    tag = "research",
    responses(
        (status = 200, description = "Fixed evaluation contracts", body = Vec<EvaluationContractDto>),
        (status = 401, description = "Unauthorized", body = ApiError)
    )
)]
pub async fn list_contracts(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Vec<EvaluationContractDto>>, ApiError> {
    let context = guards::require_auth_context(&state, &headers).await?;
    let visible = crate::api::guards::visible_projects(&state, &context).await?;
    let mut contracts = state
        .research
        .list_contracts(context.organization.id)
        .await
        .map_err(ApiError::internal)?;
    contracts.retain(|contract| visible.sees(contract.project_id));
    Ok(Json(contracts))
}

#[utoipa::path(
    post,
    path = "/api/v1/research/contracts",
    tag = "research",
    request_body = DeclareContractPayload,
    responses(
        (status = 200, description = "Evaluation contract declared and frozen", body = EvaluationContractDto),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Forbidden", body = ApiError),
        (status = 422, description = "Validation error", body = ApiError)
    )
)]
pub async fn declare_contract(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<DeclareContractPayload>,
) -> Result<Json<EvaluationContractDto>, ApiError> {
    let context = if let Some(project_id) = payload.project_id {
        guards::ensure_project_access(&state, &headers, project_id).await?
    } else {
        guards::require_auth_context(&state, &headers).await?
    };
    if !context.role.can_create_project() {
        return Err(ApiError::forbidden(
            "Viewers cannot declare evaluation contracts",
        ));
    }
    let direction = match payload.direction.as_str() {
        "minimize" => MetricDirection::Minimize,
        "maximize" => MetricDirection::Maximize,
        _ => {
            return Err(ApiError::validation(
                "direction must be minimize or maximize",
            ))
        }
    };
    let max_duration_secs = payload.max_duration_secs.unwrap_or(120).clamp(1, 600);
    let working_directory = payload.working_directory.clone();
    let draft = ContractDraft {
        id: Uuid::new_v4(),
        title: payload.title,
        hypothesis: payload.hypothesis,
        metric_name: payload.metric_name,
        direction,
        measurement_command: payload.measurement_command,
        arbiter_paths: payload.arbiter_paths,
        budget: HardwareBudget {
            max_duration_secs,
            ..HardwareBudget::default()
        },
    };
    let contract = declare_evaluation_contract(&PathBuf::from(&working_directory), draft)
        .map_err(|err| ApiError::validation(err.to_string()))?;
    let direction_str = match direction {
        MetricDirection::Minimize => "minimize",
        MetricDirection::Maximize => "maximize",
    };
    let dto = EvaluationContractDto {
        id: contract.id,
        organization_id: context.organization.id,
        project_id: payload.project_id,
        title: contract.title,
        hypothesis: contract.hypothesis,
        metric_name: contract.metric_name,
        direction: direction_str.to_string(),
        working_directory,
        measurement_command: contract.measurement_command,
        arbiter_paths: contract.arbiter_paths,
        arbiter_sha256: contract.arbiter_sha256,
        max_duration_secs: contract.budget.max_duration_secs,
        declared_at: contract.declared_at,
    };
    state
        .research
        .insert_contract(&dto)
        .await
        .map_err(ApiError::internal)?;
    Ok(Json(dto))
}

#[utoipa::path(
    post,
    path = "/api/v1/research/contracts/{contract_id}/attempts",
    tag = "research",
    params(("contract_id" = Uuid, Path, description = "Evaluation contract identifier")),
    responses(
        (status = 200, description = "Attempt evaluated with the fixed contract and appended to the ledger", body = ContractLedgerEntryDto),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 403, description = "Forbidden", body = ApiError),
        (status = 422, description = "Evaluation contract not found", body = ApiError)
    )
)]
pub async fn run_contract_attempt(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(contract_id): Path<Uuid>,
) -> Result<Json<ContractLedgerEntryDto>, ApiError> {
    let context = guards::require_auth_context(&state, &headers).await?;
    if !context.role.can_create_project() {
        return Err(ApiError::forbidden("Viewers cannot run experiments"));
    }
    let stored = state
        .research
        .get_contract(context.organization.id, contract_id)
        .await
        .map_err(ApiError::internal)?
        .ok_or_else(|| ApiError::validation("Evaluation contract not found"))?;
    if let Some(project_id) = stored.project_id {
        guards::ensure_project_access(&state, &headers, project_id).await?;
    }
    let direction = if stored.direction == "maximize" {
        MetricDirection::Maximize
    } else {
        MetricDirection::Minimize
    };
    let contract = EvaluationContract {
        id: stored.id,
        title: stored.title.clone(),
        hypothesis: stored.hypothesis.clone(),
        metric_name: stored.metric_name.clone(),
        direction,
        measurement_command: stored.measurement_command.clone(),
        arbiter_paths: stored.arbiter_paths.clone(),
        arbiter_sha256: stored.arbiter_sha256.clone(),
        budget: HardwareBudget {
            max_duration_secs: stored.max_duration_secs,
            ..HardwareBudget::default()
        },
        declared_at: stored.declared_at,
    };
    let baseline = state
        .research
        .latest_kept_value(context.organization.id, contract_id)
        .await
        .map_err(ApiError::internal)?;
    let outcome = execute_contract_attempt(
        &contract,
        &PathBuf::from(&stored.working_directory),
        baseline,
    )
    .await;
    let entry = ContractLedgerEntryDto {
        seq: 0,
        contract_id,
        organization_id: context.organization.id,
        status: outcome.status.as_str().to_string(),
        metric_name: outcome.metric_name,
        baseline_value: outcome.baseline_value,
        candidate_value: outcome.candidate_value,
        duration_ms: i64::try_from(outcome.duration_ms).unwrap_or(i64::MAX),
        reason: outcome.reason,
        stdout_excerpt: outcome.stdout_excerpt,
        recorded_at: outcome.recorded_at,
    };
    let stored = state
        .research
        .append_contract_ledger(&entry)
        .await
        .map_err(ApiError::internal)?;
    Ok(Json(stored))
}

#[utoipa::path(
    get,
    path = "/api/v1/research/contracts/{contract_id}/ledger",
    tag = "research",
    params(("contract_id" = Uuid, Path, description = "Evaluation contract identifier")),
    responses(
        (status = 200, description = "Append-only keep/discard/crash ledger for a contract", body = Vec<ContractLedgerEntryDto>),
        (status = 401, description = "Unauthorized", body = ApiError),
        (status = 422, description = "Evaluation contract not found", body = ApiError)
    )
)]
pub async fn list_contract_ledger(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(contract_id): Path<Uuid>,
) -> Result<Json<Vec<ContractLedgerEntryDto>>, ApiError> {
    let context = guards::require_auth_context(&state, &headers).await?;
    let contract = state
        .research
        .get_contract(context.organization.id, contract_id)
        .await
        .map_err(ApiError::internal)?
        .ok_or_else(|| ApiError::validation("Evaluation contract not found"))?;
    if !crate::governance::can_access_project_id(&state, &context, contract.project_id).await {
        return Err(ApiError::validation("Evaluation contract not found"));
    }
    let entries = state
        .research
        .list_contract_ledger(context.organization.id, contract_id)
        .await
        .map_err(ApiError::internal)?;
    Ok(Json(entries))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn contracts_are_fixed_and_their_ledger_is_append_only() {
        let Ok(url) = std::env::var("KEPLER_TEST_DATABASE_URL") else {
            eprintln!(
                "KEPLER_TEST_DATABASE_URL is unset: skipping the PostgreSQL research contract case"
            );
            return;
        };
        let pool = sqlx::PgPool::connect(&url).await.expect("test database");
        sqlx::migrate!("../../migrations")
            .run(&pool)
            .await
            .expect("migrations");
        let store = ResearchStore::new(pool.clone());
        let organization = Uuid::new_v4();
        let project = Uuid::new_v4();
        let contract_id = Uuid::new_v4();
        sqlx::query("INSERT INTO organizations (id, name) VALUES ($1, $2)")
            .bind(organization)
            .bind("research-contract-test")
            .execute(&pool)
            .await
            .expect("organization");
        sqlx::query("INSERT INTO projects (id, name, organization_id) VALUES ($1, $2, $3)")
            .bind(project)
            .bind("research-contract-test")
            .bind(organization)
            .execute(&pool)
            .await
            .expect("project");

        let contract = EvaluationContractDto {
            id: contract_id,
            organization_id: organization,
            project_id: Some(project),
            title: "Fixed benchmark".into(),
            hypothesis: "Lower latency wins".into(),
            metric_name: "latency".into(),
            direction: "minimize".into(),
            working_directory: "/tmp".into(),
            measurement_command: vec!["sh".into(), "-c".into(), "echo latency=1".into()],
            arbiter_paths: vec!["bench.sh".into()],
            arbiter_sha256: BTreeMap::from([("bench.sh".to_string(), "abc".to_string())]),
            max_duration_secs: 10,
            declared_at: Utc::now(),
        };
        store.insert_contract(&contract).await.expect("contract");
        let loaded = store
            .get_contract(organization, contract_id)
            .await
            .expect("get contract")
            .expect("contract exists");
        assert_eq!(loaded.measurement_command, contract.measurement_command);
        assert_eq!(loaded.arbiter_sha256, contract.arbiter_sha256);
        assert_eq!(store.list_contracts(organization).await.unwrap().len(), 1);

        let updated = sqlx::query(
            "UPDATE research_evaluation_contracts SET measurement_command = '[\"sh\"]'::jsonb WHERE id = $1",
        )
        .bind(contract_id)
        .execute(&pool)
        .await;
        assert!(updated.is_err(), "contract rows must stay fixed");

        for (status, baseline, candidate, reason) in [
            ("keep", None, Some(42.0), "baseline"),
            ("discard", Some(42.0), Some(50.0), "not_improved"),
            ("crash", Some(42.0), None, "metric_missing"),
        ] {
            let entry = ContractLedgerEntryDto {
                seq: 0,
                contract_id,
                organization_id: organization,
                status: status.into(),
                metric_name: "latency".into(),
                baseline_value: baseline,
                candidate_value: candidate,
                duration_ms: 12,
                reason: reason.into(),
                stdout_excerpt: String::new(),
                recorded_at: Utc::now(),
            };
            store
                .append_contract_ledger(&entry)
                .await
                .expect("ledger append");
        }
        let ledger = store
            .list_contract_ledger(organization, contract_id)
            .await
            .expect("ledger");
        assert_eq!(ledger.len(), 3);
        assert_eq!(
            ledger
                .iter()
                .map(|entry| entry.status.as_str())
                .collect::<Vec<_>>(),
            vec!["keep", "discard", "crash"]
        );
        assert_eq!(
            store
                .latest_kept_value(organization, contract_id)
                .await
                .unwrap(),
            Some(42.0)
        );

        let first_seq = ledger[0].seq;
        let updated_ledger =
            sqlx::query("UPDATE research_contract_ledger SET status = 'discard' WHERE seq = $1")
                .bind(first_seq)
                .execute(&pool)
                .await;
        assert!(updated_ledger.is_err(), "ledger rows cannot be edited");
        let deleted_ledger = sqlx::query("DELETE FROM research_contract_ledger WHERE seq = $1")
            .bind(first_seq)
            .execute(&pool)
            .await;
        assert!(deleted_ledger.is_err(), "ledger rows cannot be deleted");
        let deleted_contract =
            sqlx::query("DELETE FROM research_evaluation_contracts WHERE id = $1")
                .bind(contract_id)
                .execute(&pool)
                .await;
        assert!(deleted_contract.is_err(), "contract rows cannot be deleted");

        sqlx::query("DELETE FROM projects WHERE id = $1")
            .bind(project)
            .execute(&pool)
            .await
            .expect("project cleanup cascades");
        sqlx::query("DELETE FROM organizations WHERE id = $1")
            .bind(organization)
            .execute(&pool)
            .await
            .expect("organization cleanup");
        assert!(store.list_contracts(organization).await.unwrap().is_empty());
        assert!(store
            .list_contract_ledger(organization, contract_id)
            .await
            .unwrap()
            .is_empty());
    }
}
