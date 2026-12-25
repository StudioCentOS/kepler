//! Central Brain write defense: high-confidence secret and personal-data scanning,
//! per-organization policy (redact or block, with excluded labels), and audit
//! records that carry fingerprints rather than the matched text.

use std::collections::HashSet;

use kepler_secret_filter::{fingerprint, scan};
pub use kepler_secret_filter::{
    redact_secrets, redact_with_excluded, scan_summaries, FindingSummary, PATTERN_LABELS,
};
use sqlx::{PgPool, Row};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DefenseAction {
    #[default]
    Redact,
    Block,
}

impl DefenseAction {
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "redact" => Some(Self::Redact),
            "block" => Some(Self::Block),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Redact => "redact",
            Self::Block => "block",
        }
    }
}

#[derive(Debug, Clone)]
pub struct DefensePolicy {
    pub enabled: bool,
    pub action: DefenseAction,
    pub excluded_labels: Vec<String>,
}

impl Default for DefensePolicy {
    fn default() -> Self {
        Self {
            enabled: true,
            action: DefenseAction::Redact,
            excluded_labels: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, thiserror::Error)]
#[error("Memory defense blocked this write: {} (labels: {}; fingerprints: {}). Raw values were not stored.", findings.len(), labels.join(", "), fingerprints.join(", "))]
pub struct MemoryDefenseBlocked {
    pub findings: Vec<FindingSummary>,
    pub labels: Vec<&'static str>,
    pub fingerprints: Vec<String>,
}

impl MemoryDefenseBlocked {
    fn from_findings(findings: &[FindingSummary]) -> Self {
        let mut labels = Vec::new();
        let mut fingerprints = Vec::new();
        for finding in findings {
            if !labels.contains(&finding.label) {
                labels.push(finding.label);
            }
            if fingerprints.len() < 20 && !fingerprints.contains(&finding.fingerprint) {
                fingerprints.push(finding.fingerprint.clone());
            }
        }
        Self {
            findings: findings.to_vec(),
            labels,
            fingerprints,
        }
    }

    pub fn summaries(&self) -> &[FindingSummary] {
        &self.findings
    }
}

#[derive(Debug, Clone, Default)]
pub struct DefenseReport {
    pub findings: Vec<FindingSummary>,
}

/// Applies a policy to all fields as one write. A blocked write mutates nothing and its error
/// carries only labels and fingerprints, never the matched text.
pub fn defend_with_policy(
    policy: &DefensePolicy,
    inputs: &mut [&mut String],
) -> Result<DefenseReport, MemoryDefenseBlocked> {
    if !policy.enabled {
        return Ok(DefenseReport::default());
    }
    let excluded: HashSet<String> = policy
        .excluded_labels
        .iter()
        .map(|label| label.trim().to_ascii_lowercase())
        .filter(|label| !label.is_empty())
        .collect();
    let mut per_field: Vec<Vec<ScanFinding>> = Vec::with_capacity(inputs.len());
    let mut summaries: Vec<FindingSummary> = Vec::new();
    for input in inputs.iter() {
        let findings = scan(input, &excluded);
        for finding in &findings {
            summaries.push(FindingSummary {
                label: finding.label,
                fingerprint: finding.fingerprint.clone(),
            });
        }
        per_field.push(findings);
    }
    if summaries.is_empty() {
        return Ok(DefenseReport::default());
    }
    if policy.action == DefenseAction::Block {
        return Err(MemoryDefenseBlocked::from_findings(&summaries));
    }
    for (input, findings) in inputs.iter_mut().zip(per_field) {
        if findings.is_empty() {
            continue;
        }
        let mut out = String::with_capacity(input.len());
        let mut cursor = 0usize;
        for finding in findings {
            if finding.start < cursor {
                continue;
            }
            out.push_str(&input[cursor..finding.start]);
            out.push_str(finding.replacement);
            cursor = finding.end;
        }
        out.push_str(&input[cursor..]);
        **input = out;
    }
    Ok(DefenseReport {
        findings: summaries,
    })
}

pub fn validate_excluded_labels(labels: &[String]) -> Result<Vec<String>, String> {
    let known: HashSet<&str> = PATTERN_LABELS.iter().copied().collect();
    let mut out = Vec::new();
    for raw in labels {
        let label = raw.trim().to_ascii_lowercase();
        if label.is_empty() {
            continue;
        }
        if !known.contains(label.as_str()) {
            return Err(format!(
                "Unknown memory defense label: {label}. Known labels: {}",
                PATTERN_LABELS.join(", ")
            ));
        }
        if !out.contains(&label) {
            out.push(label);
        }
    }
    if out.len() > PATTERN_LABELS.len() {
        return Err("Too many excluded labels".to_string());
    }
    Ok(out)
}

pub fn policy_fingerprint(policy: &DefensePolicy) -> String {
    let canonical = format!(
        "enabled={};action={};excluded={}",
        policy.enabled,
        policy.action.as_str(),
        policy.excluded_labels.join(",")
    );
    fingerprint(&canonical)
}

pub async fn load_policy(pool: &PgPool, organization_id: Uuid) -> DefensePolicy {
    let row = sqlx::query(
        "SELECT enabled, action, excluded_labels FROM memory_defense_policies \
         WHERE organization_id = $1",
    )
    .bind(organization_id)
    .fetch_optional(pool)
    .await;
    match row {
        Ok(Some(row)) => {
            let enabled: bool = row.try_get("enabled").unwrap_or(true);
            let action: String = row.try_get("action").unwrap_or_else(|_| "redact".into());
            let excluded: Vec<String> = row.try_get("excluded_labels").unwrap_or_default();
            DefensePolicy {
                enabled,
                action: DefenseAction::parse(&action).unwrap_or_default(),
                excluded_labels: excluded,
            }
        }
        Ok(None) => DefensePolicy::default(),
        Err(error) => {
            tracing::warn!(%error, %organization_id, "failed to read the memory defense policy; using the default");
            DefensePolicy::default()
        }
    }
}

pub async fn organization_for_project(pool: &PgPool, project_id: Uuid) -> Option<Uuid> {
    sqlx::query_scalar("SELECT organization_id FROM projects WHERE id = $1")
        .bind(project_id)
        .fetch_optional(pool)
        .await
        .ok()
        .flatten()
}

pub async fn audit_findings(
    pool: &PgPool,
    organization_id: Option<Uuid>,
    actor_user_id: Option<Uuid>,
    decision: &str,
    findings: &[FindingSummary],
) {
    let Some(organization_id) = organization_id else {
        return;
    };
    if findings.is_empty() {
        return;
    }
    let details = serde_json::json!({
        "decision": decision,
        "findings": findings,
    })
    .to_string();
    let (actor_email, actor_role) = match actor_user_id {
        Some(user_id) => {
            let email: Option<String> = sqlx::query_scalar("SELECT email FROM users WHERE id = $1")
                .bind(user_id)
                .fetch_optional(pool)
                .await
                .ok()
                .flatten();
            (
                email.unwrap_or_else(|| format!("user:{user_id}")),
                "system".to_string(),
            )
        }
        None => ("memory-defense".to_string(), "system".to_string()),
    };
    crate::audit::audit_best_effort(
        pool,
        organization_id,
        crate::audit::NewAudit {
            actor_user_id,
            actor_email,
            actor_role,
            action: format!("memory_defense.{decision}"),
            resource_type: "memory_defense".to_string(),
            resource_id: None,
            outcome: if decision == "blocked" {
                "denied"
            } else {
                "success"
            },
            details,
        },
    )
    .await;
}

/// Async convenience used by store choke points. Returns the non-excluded labels/fingerprints.
pub async fn defend_fields(
    pool: &PgPool,
    organization_id: Option<Uuid>,
    actor_user_id: Option<Uuid>,
    inputs: &mut [&mut String],
) -> anyhow::Result<DefenseReport> {
    let Some(organization_id) = organization_id else {
        return Ok(DefenseReport::default());
    };
    let policy = load_policy(pool, organization_id).await;
    match defend_with_policy(&policy, inputs) {
        Ok(report) => {
            if !report.findings.is_empty() {
                audit_findings(
                    pool,
                    Some(organization_id),
                    actor_user_id,
                    "redacted",
                    &report.findings,
                )
                .await;
            }
            Ok(report)
        }
        Err(blocked) => {
            audit_findings(
                pool,
                Some(organization_id),
                actor_user_id,
                "blocked",
                blocked.summaries(),
            )
            .await;
            Err(anyhow::Error::new(blocked))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake_ghp(rest: &str) -> String {
        ["ghp", "_", rest].concat()
    }

    #[test]
    fn token_next_to_cjk_is_redacted_with_existing_label() {
        let input = format!("秘密{}秘密", fake_ghp("1234567890abcdef"));
        let out = redact_secrets(&input);
        assert_eq!(out, "秘密[REDACTED_GITHUB_TOKEN]秘密");
        assert!(!out.contains(&fake_ghp("")));
        let input = "数据AKIAIOSFODNN7EXAMPLE数据";
        let out = redact_secrets(input);
        assert_eq!(out, "数据[REDACTED_AWS_ACCESS_KEY]数据");
    }

    #[test]
    fn pem_and_database_url_are_redacted() {
        let pem = "key:\n-----BEGIN RSA PRIVATE KEY-----\nMIIEowIBAAKCAQEA\n-----END RSA PRIVATE KEY-----\nend";
        let out = redact_secrets(pem);
        assert!(out.contains("[REDACTED_PRIVATE_KEY]"), "{out}");
        assert!(!out.contains("MIIEowIBAAKCAQEA"));

        let db = "postgres://app:sup3rsecret@db.internal:5432/app?sslmode=require";
        let out = redact_secrets(db);
        assert_eq!(
            out,
            "postgres://[REDACTED]@db.internal:5432/app?sslmode=require"
        );
        assert!(!out.contains("sup3rsecret"));

        let mongo = "mongodb+srv://user:p%40ss@cluster.example.net/db";
        let out = redact_secrets(mongo);
        assert!(!out.contains("p%40ss"), "{out}");
        assert!(out.contains("[REDACTED]@cluster.example.net"), "{out}");
    }

    #[test]
    fn legacy_labels_and_json_query_redaction_still_work() {
        assert_eq!(
            redact_secrets(&format!("token {} done", fake_ghp("1234567890abcdef"))),
            "token [REDACTED_GITHUB_TOKEN] done"
        );
        assert!(
            redact_secrets("Authorization: Bearer abcdefgh1234 end").contains("Bearer [REDACTED]")
        );
        let sample_jwt = [
            "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9",
            "eyJzdWIiOiIxMjM0NTY3ODkwIn0",
            "SflKxwRJSMeKKF2QT4fwpMeJf36POk6yJV",
        ]
        .join(".");
        assert!(redact_secrets(&format!("x {sample_jwt} x")).contains("[REDACTED_JWT]"));
        let json = r#"{"password": "hunter2supersecret", "name": "kepler"}"#;
        let out = redact_secrets(json);
        assert!(!out.contains("hunter2supersecret"), "{out}");
        assert!(out.contains(r#""password": "[REDACTED]""#), "{out}");
        let query = "https://example.test/cb?token=abc123secret&state=ok";
        let out = redact_secrets(query);
        assert!(!out.contains("abc123secret"), "{out}");
        assert!(out.contains("token=[REDACTED]"), "{out}");
    }

    #[test]
    fn block_returns_only_labels_and_fingerprints_and_mutates_nothing() {
        let policy = DefensePolicy {
            enabled: true,
            action: DefenseAction::Block,
            excluded_labels: Vec::new(),
        };
        let mut field = String::from("use sk-abcdefghijklmnopqrstuvwx now");
        let mut fields = [&mut field];
        let error = defend_with_policy(&policy, &mut fields).expect_err("blocked");
        assert!(error.to_string().contains("api_key"), "{error}");
        assert!(error.to_string().contains("sha256:"), "{error}");
        assert!(!error.to_string().contains("sk-abcdefghijklmnopqrstuvwx"));
        assert_eq!(fields[0], "use sk-abcdefghijklmnopqrstuvwx now");
    }

    #[test]
    fn redact_policy_masks_and_counts_findings() {
        let policy = DefensePolicy::default();
        let mut field = String::from("key sk-abcdefghijklmnopqrstuvwx and mail a@b.co");
        let mut fields = [&mut field];
        let report = defend_with_policy(&policy, &mut fields).expect("redacted");
        assert!(report.findings.iter().any(|f| f.label == "api_key"));
        assert!(report.findings.iter().any(|f| f.label == "pii_email"));
        assert_eq!(field, "key [REDACTED_API_KEY] and mail [REDACTED_EMAIL]");
    }

    #[test]
    fn excluded_labels_suppress_matching_and_broad_fallback() {
        assert_eq!(
            validate_excluded_labels(&["pii_email".to_string()]).unwrap(),
            vec!["pii_email".to_string()]
        );
        assert!(validate_excluded_labels(&["not_a_label".to_string()]).is_err());
        let out = redact_with_excluded(
            &format!("mail a@b.co token {}", fake_ghp("1234567890abcdef")),
            &["pii_email".to_string()],
        );
        assert!(out.contains("a@b.co"), "{out}");
        assert!(out.contains("[REDACTED_GITHUB_TOKEN]"), "{out}");
        let token = format!("token={}", fake_ghp("1234567890abcdef"));
        let out = redact_with_excluded(
            &token,
            &["github_token".to_string(), "secret_assignment".to_string()],
        );
        assert_eq!(out, token);
    }

    #[test]
    fn pii_patterns_validate_low_false_positive_shapes() {
        let out = redact_secrets("card 4111 1111 1111 1111 ok");
        assert_eq!(out, "card [REDACTED_CREDIT_CARD] ok");
        let out = redact_secrets("card 4111 1111 1111 1112 ok");
        assert!(out.contains("4111"), "Luhn rejects a wrong digit");
        let out = redact_secrets("iban GB82WEST12345698765432 ok");
        assert!(
            out.contains("[REDACTED_IBAN]") || out.contains("[REDACTED]"),
            "{out}"
        );
        assert!(!out.contains("GB82WEST12345698765432"));
    }

    #[test]
    fn a_disabled_policy_leaves_text_untouched() {
        let policy = DefensePolicy {
            enabled: false,
            ..DefensePolicy::default()
        };
        let mut field = fake_ghp("1234567890abcdef");
        let mut fields = [&mut field];
        let report = defend_with_policy(&policy, &mut fields).expect("disabled");
        assert!(report.findings.is_empty());
        assert_eq!(fields[0].as_str(), fake_ghp("1234567890abcdef").as_str());
    }
}
