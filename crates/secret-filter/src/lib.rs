//! High-confidence scanning for secrets and personal data. It never echoes what it matched.

use std::collections::HashSet;
use std::sync::LazyLock;

use regex::Regex;
use sha2::{Digest, Sha256};

/// Labels an organization may exclude. The scanner never echoes a raw match.
pub const PATTERN_LABELS: &[&str] = &[
    "private_key",
    "sealed_secret",
    "db_url",
    "url_credentials",
    "github_token",
    "github_pat",
    "gitlab_token",
    "npm_token",
    "stripe_key",
    "api_key",
    "google_api_key",
    "google_oauth_token",
    "aws_access_key",
    "azure_key",
    "slack_token",
    "slack_webhook",
    "jwt",
    "bearer_token",
    "basic_auth",
    "json_secret",
    "query_param",
    "secret_assignment",
    "huggingface_token",
    "groq_token",
    "xai_token",
    "perplexity_token",
    "vault_token",
    "sendgrid_key",
    "twilio_key",
    "databricks_token",
    "digitalocean_token",
    "linear_token",
    "notion_token",
    "telegram_bot_token",
    "pii_email",
    "pii_credit_card",
    "pii_iban",
    "pii_ssn",
    "pii_phone",
];

#[derive(Debug, Clone, serde::Serialize)]
pub struct FindingSummary {
    pub label: &'static str,
    pub fingerprint: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EndBoundary {
    None,
    NotAsciiWord,
    NotDigit,
}

struct Pattern {
    label: &'static str,
    replacement: &'static str,
    regex: Regex,
    end: EndBoundary,
}

impl Pattern {
    fn new(label: &'static str, replacement: &'static str, regex: &str, end: EndBoundary) -> Self {
        Self {
            label,
            replacement,
            regex: Regex::new(regex).expect("static memory defense regex must compile"),
            end,
        }
    }
}

static PATTERNS: LazyLock<Vec<Pattern>> = LazyLock::new(|| {
    let mut patterns = vec![
        Pattern::new(
            "private_key",
            "[REDACTED_PRIVATE_KEY]",
            r"(?s)-----BEGIN [A-Z0-9 ]*PRIVATE KEY(?: BLOCK)?-----.*?-----END [A-Z0-9 ]*PRIVATE KEY(?: BLOCK)?-----",
            EndBoundary::None,
        ),
        Pattern::new(
            "private_key",
            "[REDACTED_PRIVATE_KEY]",
            r"(?s)-----BEGIN [A-Z0-9 ]*PRIVATE KEY(?: BLOCK)?-----.*",
            EndBoundary::None,
        ),
        Pattern::new(
            "sealed_secret",
            "[REDACTED_SEALED_SECRET]",
            r"(?:^|[^A-Za-z0-9_-])autcir-enc:v1:[A-Za-z0-9_-]+",
            EndBoundary::None,
        ),
        // DB and URL credentials. The span is the userinfo so the scheme and host stay readable.
        Pattern::new(
            "db_url",
            "[REDACTED]",
            r"(?i)(?:postgres(?:ql)?|mysql|mariadb|mongodb(?:\+srv)?|redis|rediss|amqp|amqps|mssql|sqlserver|clickhouse|cockroachdb)://(?P<m>[^/\s@]+:[^@\s/]+)@",
            EndBoundary::None,
        ),
        Pattern::new(
            "db_url",
            "[REDACTED]",
            r"(?i)jdbc:[a-z0-9]+://(?P<m>[^/\s@]+:[^@\s/]+)@",
            EndBoundary::None,
        ),
    ];

    let token_patterns: &[(&str, &str, &str, EndBoundary)] = &[
        (
            "github_token",
            "[REDACTED_GITHUB_TOKEN]",
            r"gh[pousr]_[A-Za-z0-9]{16,}",
            EndBoundary::None,
        ),
        (
            "github_pat",
            "[REDACTED_GITHUB_PAT]",
            r"github_pat_[A-Za-z0-9_]{16,}",
            EndBoundary::None,
        ),
        (
            "gitlab_token",
            "[REDACTED_GITLAB_TOKEN]",
            r"gl(?:pat|rt|dt)-[A-Za-z0-9_-]{20,}",
            EndBoundary::None,
        ),
        (
            "npm_token",
            "[REDACTED_NPM_TOKEN]",
            r"npm_[A-Za-z0-9]{20,}",
            EndBoundary::None,
        ),
        (
            "stripe_key",
            "[REDACTED_STRIPE_KEY]",
            r"(?:sk|rk)_(?:live|test)_[A-Za-z0-9]{16,}",
            EndBoundary::None,
        ),
        (
            "api_key",
            "[REDACTED_API_KEY]",
            r"sk-[A-Za-z0-9_-]{16,}",
            EndBoundary::None,
        ),
        (
            "stripe_key",
            "[REDACTED_STRIPE_KEY]",
            r"whsec_[A-Za-z0-9+/=]{16,}",
            EndBoundary::None,
        ),
        (
            "api_key",
            "[REDACTED_API_KEY]",
            r"nvapi-[A-Za-z0-9_-]{16,}",
            EndBoundary::None,
        ),
        (
            "google_oauth_token",
            "[REDACTED_GOOGLE_OAUTH_TOKEN]",
            r"GOCSPX-[A-Za-z0-9_-]{10,}",
            EndBoundary::None,
        ),
        (
            "google_oauth_token",
            "[REDACTED_GOOGLE_OAUTH_TOKEN]",
            r"\b1//0[A-Za-z0-9_-]{20,}",
            EndBoundary::None,
        ),
        (
            "google_api_key",
            "[REDACTED_GOOGLE_API_KEY]",
            r"AIza[A-Za-z0-9_-]{30,}",
            EndBoundary::None,
        ),
        (
            "google_oauth_token",
            "[REDACTED_GOOGLE_OAUTH_TOKEN]",
            r"ya29\.[A-Za-z0-9_-]{20,}",
            EndBoundary::None,
        ),
        (
            "aws_access_key",
            "[REDACTED_AWS_ACCESS_KEY]",
            r"(?:AKIA|ASIA)[A-Z0-9]{16}",
            EndBoundary::NotAsciiWord,
        ),
        (
            "slack_token",
            "[REDACTED_SLACK_TOKEN]",
            r"xox[bpars]-[A-Za-z0-9-]{10,}",
            EndBoundary::None,
        ),
        (
            "huggingface_token",
            "[REDACTED_HUGGINGFACE_TOKEN]",
            r"hf_[A-Za-z0-9]{20,}",
            EndBoundary::None,
        ),
        (
            "groq_token",
            "[REDACTED_GROQ_TOKEN]",
            r"gsk_[A-Za-z0-9]{20,}",
            EndBoundary::None,
        ),
        (
            "xai_token",
            "[REDACTED_XAI_TOKEN]",
            r"xai-[A-Za-z0-9]{20,}",
            EndBoundary::None,
        ),
        (
            "perplexity_token",
            "[REDACTED_PERPLEXITY_TOKEN]",
            r"pplx-[A-Za-z0-9]{20,}",
            EndBoundary::None,
        ),
        (
            "vault_token",
            "[REDACTED_VAULT_TOKEN]",
            r"hvs\.[A-Za-z0-9_-]{20,}",
            EndBoundary::None,
        ),
        (
            "sendgrid_key",
            "[REDACTED_SENDGRID_KEY]",
            r"SG\.[A-Za-z0-9_-]{16,}\.[A-Za-z0-9_-]{16,}",
            EndBoundary::None,
        ),
        (
            "twilio_key",
            "[REDACTED_TWILIO_KEY]",
            r"SK[0-9a-f]{32}",
            EndBoundary::NotAsciiWord,
        ),
        (
            "databricks_token",
            "[REDACTED_DATABRICKS_TOKEN]",
            r"dapi[0-9a-f]{32}",
            EndBoundary::NotAsciiWord,
        ),
        (
            "digitalocean_token",
            "[REDACTED_DIGITALOCEAN_TOKEN]",
            r"do[pr]_v1_[a-f0-9]{32,}",
            EndBoundary::None,
        ),
        (
            "linear_token",
            "[REDACTED_LINEAR_TOKEN]",
            r"lin_api_[A-Za-z0-9]{20,}",
            EndBoundary::None,
        ),
        (
            "notion_token",
            "[REDACTED_NOTION_TOKEN]",
            r"(?:secret_|ntn_)[A-Za-z0-9]{20,}",
            EndBoundary::None,
        ),
        (
            "telegram_bot_token",
            "[REDACTED_TELEGRAM_BOT_TOKEN]",
            r"[0-9]{8,10}:[A-Za-z0-9_-]{35}",
            EndBoundary::NotAsciiWord,
        ),
    ];
    patterns.push(Pattern::new(
        "azure_key",
        "[REDACTED_AZURE_KEY]",
        r"(?i)AccountKey=(?P<m>[A-Za-z0-9+/=]{40,})",
        EndBoundary::None,
    ));
    for (label, replacement, token_re, end) in token_patterns {
        // The leading boundary is ASCII-only so a token next to CJK or another
        // non-ASCII character still matches.
        let regex = format!("(?:^|[^A-Za-z0-9_-])(?P<m>{token_re})");
        patterns.push(Pattern::new(label, replacement, &regex, *end));
    }

    // Generic URL userinfo remains after the DB-specific patterns.
    patterns.push(Pattern::new(
        "url_credentials",
        "[REDACTED]",
        r"(?i)[a-z][a-z0-9+.-]{1,15}://(?P<m>[^/\s@:]+:[^@\s/]+)@",
        EndBoundary::None,
    ));

    patterns.push(Pattern::new(
        "jwt",
        "[REDACTED_JWT]",
        r"(?:^|[^A-Za-z0-9_-])(?P<m>eyJ[A-Za-z0-9_-]{11,}\.[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{4,})",
        EndBoundary::None,
    ));
    patterns.push(Pattern::new(
        "bearer_token",
        "[REDACTED]",
        r"(?i)(?:^|[^A-Za-z0-9_])(?:bearer)\s+(?P<m>[A-Za-z0-9._~+/=-]{8,})",
        EndBoundary::None,
    ));
    patterns.push(Pattern::new(
        "basic_auth",
        "[REDACTED]",
        r"(?i)(?:^|[^A-Za-z0-9_])(?:basic)\s+(?P<m>[A-Za-z0-9+/=]{8,})",
        EndBoundary::None,
    ));
    patterns.push(Pattern::new(
        "slack_webhook",
        "[REDACTED_SLACK_WEBHOOK]",
        r"https://hooks\.slack\.com/services/[A-Za-z0-9/_-]+",
        EndBoundary::None,
    ));

    // JSON-shaped credentials (quoted key and quoted value).
    const JSON_KEYS: &[&str] = &[
        "password",
        "passwd",
        "secret",
        "token",
        "access_token",
        "accessToken",
        "refresh_token",
        "refreshToken",
        "apiKey",
        "api_key",
        "client_secret",
        "clientSecret",
        "authorization",
        "authHeader",
    ];
    for key in JSON_KEYS {
        for quote in ['"', '\''] {
            let pattern =
                format!(r#"(?i){quote}{key}{quote}\s*:\s*{quote}(?P<m>[^{quote}]*){quote}"#);
            patterns.push(Pattern::new(
                "json_secret",
                "[REDACTED]",
                &pattern,
                EndBoundary::None,
            ));
        }
    }

    // Query parameters with credential-looking names.
    patterns.push(Pattern::new(
        "query_param",
        "[REDACTED]",
        r"(?i)(?:^|[?&])(?:token|api_key|apikey|secret|password|key|access_token|refresh_token|auth|auth_token|signature|sig|credential|session|code)=(?P<m>[^\s&]+)",
        EndBoundary::None,
    ));

    // KEY=value assignments (env files, connection strings, prompts).
    patterns.push(Pattern::new(
        "secret_assignment",
        "[REDACTED]",
        r#"(?i)(?:^|[^A-Za-z0-9_])[A-Za-z0-9_.-]*(?:password|passwd|secret|token|api[_-]?key|access[_-]?key|private[_-]?key|client[_-]?secret|auth[_-]?token)\s*[:=]\s*["'](?P<m>[^"']{6,})["']"#,
        EndBoundary::None,
    ));
    patterns.push(Pattern::new(
        "secret_assignment",
        "[REDACTED]",
        r#"(?i)(?:^|[^A-Za-z0-9_])[A-Za-z0-9_.-]*(?:password|passwd|secret|token|api[_-]?key|access[_-]?key|private[_-]?key|client[_-]?secret|auth[_-]?token)\s*[:=]\s*(?P<m>[^\s"'`<>;,]{8,})"#,
        EndBoundary::None,
    ));

    // Optional PII labels, all excludable through the policy.
    patterns.push(Pattern::new(
        "pii_email",
        "[REDACTED_EMAIL]",
        r"(?i)(?:^|[^A-Za-z0-9._%+\-])(?P<m>[a-z0-9._%+\-]+@[a-z0-9.\-]+\.[a-z]{2,})",
        EndBoundary::NotAsciiWord,
    ));
    patterns.push(Pattern::new(
        "pii_credit_card",
        "[REDACTED_CREDIT_CARD]",
        r"(?:^|[^0-9])(?P<m>[0-9][0-9 -]{11,24}[0-9])",
        EndBoundary::NotDigit,
    ));
    patterns.push(Pattern::new(
        "pii_iban",
        "[REDACTED_IBAN]",
        r"(?:^|[^A-Za-z0-9])(?P<m>[A-Z]{2}[0-9]{2}[A-Z0-9]{11,30})",
        EndBoundary::NotAsciiWord,
    ));
    patterns.push(Pattern::new(
        "pii_ssn",
        "[REDACTED_SSN]",
        r"(?:^|[^0-9])(?P<m>[0-9]{3}-[0-9]{2}-[0-9]{4})",
        EndBoundary::NotDigit,
    ));
    patterns.push(Pattern::new(
        "pii_phone",
        "[REDACTED_PHONE]",
        r"(?:^|[^A-Za-z0-9])(?P<m>\+[0-9][0-9(). -]{8,18}[0-9])",
        EndBoundary::NotAsciiWord,
    ));

    patterns
});

pub fn fingerprint(raw: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(raw.as_bytes());
    let full = format!("{:x}", hasher.finalize());
    format!("sha256:{}", &full[..16])
}

fn valid_luhn(raw: &str) -> bool {
    let digits: Vec<u32> = raw
        .chars()
        .filter(|ch| ch.is_ascii_digit())
        .filter_map(|ch| ch.to_digit(10))
        .collect();
    if !(13..=19).contains(&digits.len()) {
        return false;
    }
    let mut sum = 0u32;
    let mut double = false;
    for digit in digits.iter().rev() {
        let mut value = *digit;
        if double {
            value *= 2;
            if value > 9 {
                value -= 9;
            }
        }
        sum += value;
        double = !double;
    }
    sum % 10 == 0
}

fn valid_iban(raw: &str) -> bool {
    if !(15..=34).contains(&raw.len()) {
        return false;
    }
    let rearranged = format!("{}{}", &raw[4..], &raw[..4]);
    let mut remainder = 0u32;
    for ch in rearranged.chars() {
        if let Some(digit) = ch.to_digit(10) {
            remainder = (remainder * 10 + digit) % 97;
        } else if ch.is_ascii_uppercase() {
            let value = (ch as u32) - ('A' as u32) + 10;
            remainder = (remainder * 100 + value) % 97;
        } else {
            return false;
        }
    }
    remainder == 1
}

fn valid_ssn(raw: &str) -> bool {
    let parts: Vec<&str> = raw.split('-').collect();
    if parts.len() != 3 || parts[0].len() != 3 || parts[1].len() != 2 || parts[2].len() != 4 {
        return false;
    }
    let area: u32 = parts[0].parse().unwrap_or(0);
    let group: u32 = parts[1].parse().unwrap_or(0);
    let serial: u32 = parts[2].parse().unwrap_or(0);
    area != 0 && area != 666 && area < 900 && group != 0 && serial != 0
}

fn valid_phone(raw: &str) -> bool {
    let digits = raw.chars().filter(|ch| ch.is_ascii_digit()).count();
    (8..=15).contains(&digits)
}

fn valid_for_label(label: &str, raw: &str) -> bool {
    match label {
        "pii_credit_card" => valid_luhn(raw),
        "pii_iban" => valid_iban(raw),
        "pii_ssn" => valid_ssn(raw),
        "pii_phone" => valid_phone(raw),
        _ => true,
    }
}

#[derive(Debug, Clone)]
pub struct ScanFinding {
    pub start: usize,
    pub end: usize,
    pub label: &'static str,
    pub replacement: &'static str,
    pub fingerprint: String,
}

struct Candidate {
    start: usize,
    end: usize,
    label: &'static str,
    replacement: &'static str,
}

fn next_char_boundary_ok(input: &str, end: usize, rule: EndBoundary) -> bool {
    let next = input[end..].chars().next();
    match rule {
        EndBoundary::None => true,
        EndBoundary::NotAsciiWord => {
            next.is_none_or(|ch| !(ch.is_ascii_alphanumeric() || ch == '_'))
        }
        EndBoundary::NotDigit => next.is_none_or(|ch| !ch.is_ascii_digit()),
    }
}

/// Every match, in the order of the text, without the matched words.
pub fn scan(input: &str, excluded: &HashSet<String>) -> Vec<ScanFinding> {
    let mut candidates: Vec<Candidate> = Vec::new();
    for pattern in PATTERNS.iter() {
        for caps in pattern.regex.captures_iter(input) {
            let Some(m) = caps.name("m").or_else(|| caps.get(0)) else {
                continue;
            };
            if m.start() >= m.end() {
                continue;
            }
            if !next_char_boundary_ok(input, m.end(), pattern.end) {
                continue;
            }
            let raw = &input[m.start()..m.end()];
            if !valid_for_label(pattern.label, raw) {
                continue;
            }
            candidates.push(Candidate {
                start: m.start(),
                end: m.end(),
                label: pattern.label,
                replacement: pattern.replacement,
            });
        }
    }
    let mut taken: Vec<(usize, usize)> = Vec::new();
    let mut accepted: Vec<ScanFinding> = Vec::new();
    for candidate in candidates {
        if taken
            .iter()
            .any(|(start, end)| candidate.start < *end && candidate.end > *start)
        {
            continue;
        }
        taken.push((candidate.start, candidate.end));
        if excluded.contains(candidate.label) {
            continue;
        }
        let raw = &input[candidate.start..candidate.end];
        accepted.push(ScanFinding {
            start: candidate.start,
            end: candidate.end,
            label: candidate.label,
            replacement: candidate.replacement,
            fingerprint: fingerprint(raw),
        });
    }
    accepted.sort_by_key(|finding| finding.start);
    accepted
}

/// Redacts every non-excluded high-confidence secret or PII match in `input`.
pub fn redact_with_excluded(input: &str, excluded_labels: &[String]) -> String {
    if input.is_empty() {
        return String::new();
    }
    let excluded: HashSet<String> = excluded_labels
        .iter()
        .map(|label| label.trim().to_ascii_lowercase())
        .filter(|label| !label.is_empty())
        .collect();
    let findings = scan(input, &excluded);
    if findings.is_empty() {
        return input.to_string();
    }
    let mut out = String::with_capacity(input.len());
    let mut cursor = 0usize;
    for finding in &findings {
        if finding.start < cursor {
            continue;
        }
        out.push_str(&input[cursor..finding.start]);
        out.push_str(finding.replacement);
        cursor = finding.end;
    }
    out.push_str(&input[cursor..]);
    out
}

/// The scanner used by the rest of the product: no excluded labels.
pub fn redact_secrets(input: &str) -> String {
    redact_with_excluded(input, &[])
}

pub fn scan_summaries(input: &str, excluded_labels: &[String]) -> Vec<FindingSummary> {
    let excluded: HashSet<String> = excluded_labels
        .iter()
        .map(|label| label.trim().to_ascii_lowercase())
        .filter(|label| !label.is_empty())
        .collect();
    scan(input, &excluded)
        .into_iter()
        .map(|finding| FindingSummary {
            label: finding.label,
            fingerprint: finding.fingerprint,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_keys_of_webhooks_and_of_a_sign_in_are_removed() {
        // Put together here, so that no scanner takes them for real ones.
        let tail = "0Ab1Cd2Ef3Gh4Ij5Kl6Mn7Op";
        for head in ["whsec_", "nvapi-", "GOCSPX-", "1//0"] {
            let key = format!("{head}{tail}");
            let out = redact_secrets(&format!("use {key} now"));
            assert!(!out.contains(tail), "{head}");
            assert!(
                out.starts_with("use [REDACTED") && out.ends_with("] now"),
                "{out}"
            );
        }
    }
}
