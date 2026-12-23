//! What the orders spent this month, against the limits a person set.
//!
//! The money is what the coding tools report when an order ends. A tool that reports nothing counts
//! as nothing, and a subscription may report a price nobody pays: the limit stops both the same way.

use sqlx::PgPool;
use uuid::Uuid;

/// Stands where `budget_limits` would in a query: the same columns, with the money of this month and
/// the state it leads to. An amount written by hand counts in the month it was written.
pub const BUDGETS: &str = "(SELECT b.id, b.organization_id, b.scope, b.scope_id, b.scope_name, \
        b.monthly_limit_cents, s.cents AS spent_cents, b.alert_threshold_pct, \
        CASE WHEN s.cents >= b.monthly_limit_cents THEN 'exceeded' \
             WHEN s.cents * 100.0 >= b.monthly_limit_cents * b.alert_threshold_pct THEN 'warning' \
             ELSE 'healthy' END AS status, b.updated_at \
     FROM budget_limits b CROSS JOIN LATERAL (SELECT ( \
        CASE WHEN b.updated_at >= date_trunc('month', now()) THEN b.spent_cents ELSE 0 END \
        + COALESCE(round(sum((e.payload->>'cost_usd')::numeric) * 100), 0))::bigint AS cents \
        FROM events e JOIN runs r ON r.id = e.run_id JOIN projects p ON p.id = r.project_id \
        WHERE p.organization_id = b.organization_id AND e.kind = 'run_finished' \
          AND e.created_at >= date_trunc('month', now()) \
          AND (b.scope = 'organization' OR (b.scope = 'project' AND p.id::text = b.scope_id)) \
     ) s) AS budget_limits";

/// The tightest limit on the orders of a project: its name and the dollars left, zero when it is
/// used up. `None` when nobody set one.
pub async fn left(
    db: &PgPool,
    organization_id: Uuid,
    project_id: Uuid,
) -> Result<Option<(String, f64)>, sqlx::Error> {
    let row: Option<(String, i64)> = sqlx::query_as(&format!(
        "SELECT scope_name, GREATEST(monthly_limit_cents - spent_cents, 0) FROM {BUDGETS} \
         WHERE organization_id = $1 AND (scope = 'organization' OR (scope = 'project' AND scope_id = $2)) \
         ORDER BY 2 LIMIT 1"
    ))
    .bind(organization_id)
    .bind(project_id.to_string())
    .fetch_optional(db)
    .await?;
    Ok(row.map(|(name, cents)| (name, cents as f64 / 100.0)))
}
