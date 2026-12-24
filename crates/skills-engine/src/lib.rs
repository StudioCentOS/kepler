//! Kepler Skills Engine (K13).
//!
//! Parses `SKILL.md` manifests, computes SHA-256 content hashes, enforces
//! provenance/review/script-sandbox policies, and adapts skills per CLI runtime.
//! Incorporates workflows from `addyosmani/agent-skills` (MIT) and
//! `google-gemini/demolab` (Apache-2.0).

use std::collections::HashSet;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use thiserror::Error;
use uuid::Uuid;

#[derive(Debug, Error)]
pub enum SkillError {
    #[error("skill manifest is empty")]
    EmptyManifest,
    #[error("skill name cannot be empty")]
    MissingName,
    #[error("skill {0} is unreviewed and cannot execute scripts")]
    UnreviewedExecutionBlocked(String),
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ReviewStatus {
    Unreviewed,
    Reviewed,
    Rejected,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ScriptPolicy {
    Blocked,
    Sandboxed,
    Approved,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkillPermissions {
    pub allowed_tools: Vec<String>,
    pub path_restrictions: Vec<String>,
    pub allow_network: bool,
    pub script_policy: ScriptPolicy,
}

impl Default for SkillPermissions {
    fn default() -> Self {
        Self {
            allowed_tools: Vec::new(),
            path_restrictions: Vec::new(),
            allow_network: false,
            script_policy: ScriptPolicy::Blocked,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SkillProvenance {
    pub author: String,
    pub license: String,
    pub source_repo: Option<String>,
    pub source_commit: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkillRecord {
    pub id: Uuid,
    pub slug: String,
    pub name: String,
    pub description: String,
    pub version: String,
    pub content_sha256: String,
    pub body: String,
    pub compatible_clis: Vec<String>,
    pub provenance: SkillProvenance,
    pub permissions: SkillPermissions,
    pub review_status: ReviewStatus,
    pub enabled: bool,
    /// Whether the model may load this skill by itself. A skill with `disable-model-invocation: true`
    /// is a command the user invokes by name, and the model must not reach for it.
    #[serde(default = "model_invocable_default")]
    pub model_invocable: bool,
    pub created_at: DateTime<Utc>,
}

fn model_invocable_default() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum SkillAdaptation {
    NativeFile {
        target_cli: String,
        skill_path: String,
    },
    PromptContext {
        target_cli: String,
        rendered_prompt: String,
    },
    Incompatible {
        target_cli: String,
        reason: String,
    },
}

pub fn parse_skill_markdown(
    markdown: &str,
    provenance: SkillProvenance,
) -> Result<SkillRecord, SkillError> {
    let trimmed = markdown.trim();
    if trimmed.is_empty() {
        return Err(SkillError::EmptyManifest);
    }

    let mut name = String::new();
    let mut description = String::new();
    let mut version = String::from("0.1.0");
    let mut compatible_clis = Vec::new();
    let mut model_invocable = true;
    let mut body = trimmed.to_string();

    if let Some(after_open) = trimmed.strip_prefix("---") {
        if let Some(end_idx) = after_open.find("\n---") {
            let frontmatter = &after_open[..end_idx];
            body = after_open[end_idx + 4..].trim().to_string();
            for line in frontmatter.lines() {
                if let Some((k, v)) = line.split_once(':') {
                    let key = k.trim().to_ascii_lowercase();
                    let val = v.trim().trim_matches('"').trim_matches('\'');
                    match key.as_str() {
                        "name" => name = val.to_string(),
                        "description" => description = val.to_string(),
                        "version" => version = val.to_string(),
                        "disable-model-invocation" => {
                            model_invocable = !(val.eq_ignore_ascii_case("true") || val == "1");
                        }
                        "compatible_clis" | "clis" => {
                            compatible_clis = val
                                .trim_matches(['[', ']'])
                                .split(',')
                                .map(|s| s.trim().to_string())
                                .filter(|s| !s.is_empty())
                                .collect();
                        }
                        _ => {}
                    }
                }
            }
        }
    }

    if name.is_empty() {
        return Err(SkillError::MissingName);
    }

    let slug = name
        .to_ascii_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect::<String>()
        .trim_matches('-')
        .to_string();

    let mut hasher = Sha256::new();
    hasher.update(trimmed.as_bytes());
    let content_sha256: String = hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();

    Ok(SkillRecord {
        id: Uuid::new_v4(),
        slug,
        name,
        description,
        version,
        content_sha256,
        body,
        compatible_clis,
        provenance,
        permissions: SkillPermissions::default(),
        review_status: ReviewStatus::Unreviewed,
        enabled: false,
        model_invocable,
        created_at: Utc::now(),
    })
}

pub fn adapt_skill_for_cli(skill: &SkillRecord, target_cli: &str) -> SkillAdaptation {
    if skill.review_status != ReviewStatus::Reviewed || !skill.enabled {
        return SkillAdaptation::Incompatible {
            target_cli: target_cli.into(),
            reason: "Skill is not reviewed and enabled".into(),
        };
    }

    if !skill.compatible_clis.is_empty()
        && !skill
            .compatible_clis
            .iter()
            .any(|c| c == target_cli || c == "*")
    {
        return SkillAdaptation::Incompatible {
            target_cli: target_cli.into(),
            reason: format!("Skill does not declare compatibility with {target_cli}"),
        };
    }

    match target_cli {
        "claude_code" | "gemini_cli" | "opencode" | "antigravity" => SkillAdaptation::NativeFile {
            target_cli: target_cli.into(),
            skill_path: format!(".agents/skills/{}/SKILL.md", skill.slug),
        },
        "codex" | "qwen_code" | "aider" | "generic_cli" => SkillAdaptation::PromptContext {
            target_cli: target_cli.into(),
            rendered_prompt: format!(
                "[Skill: {} v{} (sha256:{})]\n{}",
                skill.name,
                skill.version,
                &skill.content_sha256[..12],
                skill.body
            ),
        },
        other => SkillAdaptation::Incompatible {
            target_cli: other.into(),
            reason: "Unknown CLI runtime".into(),
        },
    }
}

pub fn select_contextual_skills<'a>(
    skills: &'a [SkillRecord],
    task_query: &str,
    target_cli: &str,
    max_skills: usize,
) -> Vec<&'a SkillRecord> {
    let tokens: HashSet<String> = task_query
        .to_ascii_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.len() >= 3)
        .map(ToString::to_string)
        .collect();

    let mut scored: Vec<(usize, &'a SkillRecord)> = skills
        .iter()
        .filter(|s| s.enabled && s.review_status == ReviewStatus::Reviewed)
        .filter(|s| {
            !matches!(
                adapt_skill_for_cli(s, target_cli),
                SkillAdaptation::Incompatible { .. }
            )
        })
        .filter_map(|s| {
            let hay = format!("{} {} {}", s.slug, s.name, s.description).to_ascii_lowercase();
            let score = tokens.iter().filter(|t| hay.contains(t.as_str())).count();
            if score > 0 {
                Some((score, s))
            } else {
                None
            }
        })
        .collect();

    scored.sort_by_key(|a| std::cmp::Reverse(a.0));
    scored
        .into_iter()
        .take(max_skills)
        .map(|(_, s)| s)
        .collect()
}

/// Slug, name, description and text of the skills every workspace starts with.
const BUILTIN: [(&str, &str, &str, &str); 6] = [
    (
        "spec-driven-development",
        "Spec-Driven Development",
        "Write explicit specifications before implementation.",
        include_str!("../builtin/spec-driven-development.md"),
    ),
    (
        "test-driven-development",
        "Test-Driven Development",
        "Red-green-refactor verification loop for code changes.",
        include_str!("../builtin/test-driven-development.md"),
    ),
    (
        "security-and-hardening",
        "Security & Hardening",
        "Audit auth, RBAC, secrets, and sandbox policies.",
        include_str!("../builtin/security-and-hardening.md"),
    ),
    (
        "deep-research",
        "Deep Research",
        "Multi-agent primary source gathering and citation verification.",
        include_str!("../builtin/deep-research.md"),
    ),
    (
        "gemini-frontend-design",
        "Frontend Design",
        "Art direction, typography, layout, and responsive UI verification.",
        include_str!("../builtin/gemini-frontend-design.md"),
    ),
    (
        "nano-banana-parallax",
        "Nano Banana Parallax",
        "Multi-plane 2.5D scene pipeline with browser visual QA.",
        include_str!("../builtin/nano-banana-parallax.md"),
    ),
];

/// Workspaces made before the built-in skills had a text hold their title and description alone. They
/// get the text when the skill is read; one that somebody changed stays as it is.
pub fn with_builtin_text(mut skill: SkillRecord) -> SkillRecord {
    let Some((_, name, about, text)) = BUILTIN.iter().find(|entry| entry.0 == skill.slug) else {
        return skill;
    };
    if skill.body.trim() == format!("# {name}\n\n{about}") {
        skill.body = format!("# {name}\n\n{text}");
    }
    skill
}

pub fn builtin_catalog_seeds() -> Vec<SkillRecord> {
    let provenance = SkillProvenance {
        author: "Kepler".into(),
        license: "Apache-2.0".into(),
        source_repo: None,
        source_commit: None,
    };
    BUILTIN
        .iter()
        .filter_map(|(slug, name, about, text)| {
            let markdown = format!(
                "---\nname: {name}\ndescription: {about}\nversion: 1.0.0\ncompatible_clis: [*]\n---\n\n# {name}\n\n{text}"
            );
            let mut skill = parse_skill_markdown(&markdown, provenance.clone()).ok()?;
            skill.slug = (*slug).to_string();
            skill.review_status = ReviewStatus::Reviewed;
            skill.enabled = true;
            Some(skill)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_skill_is_not_model_invocable() {
        let md = "---\nname: swarm\ndescription: Run a swarm.\ndisable-model-invocation: true\n---\nBody.";
        let skill = parse_skill_markdown(
            md,
            SkillProvenance {
                author: "kepler".into(),
                license: "MIT".into(),
                source_repo: None,
                source_commit: None,
            },
        )
        .expect("parse skill");
        assert!(!skill.model_invocable);
        assert_eq!(skill.slug, "swarm");
    }

    #[test]
    fn parses_skill_md_with_sha256_and_unreviewed_default() {
        let md = "---\nname: Rust Audit\ndescription: Security audit for Rust crates\nversion: 0.2.0\ncompatible_clis: [claude_code, codex]\n---\nCheck unsafe blocks.";
        let skill = parse_skill_markdown(
            md,
            SkillProvenance {
                author: "kepler".into(),
                license: "MIT".into(),
                source_repo: None,
                source_commit: None,
            },
        )
        .expect("parse skill");

        assert_eq!(skill.slug, "rust-audit");
        assert_eq!(skill.review_status, ReviewStatus::Unreviewed);
        assert!(!skill.enabled);
        assert_eq!(skill.permissions.script_policy, ScriptPolicy::Blocked);
        assert_eq!(skill.content_sha256.len(), 64);
        assert!(
            skill.model_invocable,
            "a skill without the flag is model-invocable"
        );

        // Unreviewed skills are blocked from adaptation
        assert!(matches!(
            adapt_skill_for_cli(&skill, "claude_code"),
            SkillAdaptation::Incompatible { .. }
        ));
    }

    #[test]
    fn contextual_selection_loads_only_relevant_reviewed_skills() {
        let catalog = builtin_catalog_seeds();
        let selected =
            select_contextual_skills(&catalog, "Perform security audit on auth", "codex", 3);
        assert_eq!(selected.len(), 1);
        assert_eq!(selected[0].slug, "security-and-hardening");
        assert!(matches!(
            adapt_skill_for_cli(selected[0], "codex"),
            SkillAdaptation::PromptContext { .. }
        ));
        assert!(matches!(
            adapt_skill_for_cli(selected[0], "claude_code"),
            SkillAdaptation::NativeFile { .. }
        ));
    }

    #[test]
    fn a_built_in_skill_without_its_text_gets_it_and_a_changed_one_stays() {
        let whole = builtin_catalog_seeds().remove(1);
        assert!(whole.body.contains("see it fail"), "{}", whole.body);
        let mut hollow = whole.clone();
        hollow.body = format!("# {}\n\n{}", whole.name, whole.description);
        assert_eq!(with_builtin_text(hollow).body.trim(), whole.body.trim());
        let mut changed = whole.clone();
        changed.body = "# Test-Driven Development\n\nOur own way.".into();
        assert_eq!(with_builtin_text(changed.clone()).body, changed.body);
    }
}
