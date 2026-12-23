//! Plugins that are a handful of skills from the publisher. Installing one brings them all, or nothing.
//!
//! The addresses name a commit, so what arrives is the text that was read when it was put here. Only
//! skills that are one file are in a pack: Kepler keeps the text, not the scripts beside it.

use chrono::Utc;
use kepler_skills_engine::{ReviewStatus, SkillPermissions, SkillProvenance, SkillRecord};
use uuid::Uuid;

use super::marketplace::{content_sha256_hex, fetch_trusted_raw_skill_markdown, http_client};
use crate::{error::ApiError, state::AppState};

struct PackSkill {
    slug: &'static str,
    name: &'static str,
    description: &'static str,
    path: &'static str,
}

pub struct SkillPack {
    pub plugin: &'static str,
    publisher: &'static str,
    repository: &'static str,
    commit: &'static str,
    skills: &'static [PackSkill],
}

pub const SKILL_PACKS: &[SkillPack] = &[
    SkillPack {
        plugin: "anthropic-skills-pack",
        publisher: "anthropic",
        repository: "anthropics/skills",
        commit: "719bc4d770751e89b8937629f83a2f87bcdef070",
        skills: &[
            PackSkill {
                slug: "anthropic-frontend-design",
                name: "Frontend design (Anthropic)",
                description: "Visual design of a new interface, or of one that changes: direction, type and choices that do not read as a template.",
                path: "skills/frontend-design",
            },
            PackSkill {
                slug: "anthropic-doc-coauthoring",
                name: "Writing a document together (Anthropic)",
                description: "Writing a proposal, a specification or a decision with the person who needs it, and checking that it works for its reader.",
                path: "skills/doc-coauthoring",
            },
        ],
    },
    SkillPack {
        plugin: "openai-skills-pack",
        publisher: "openai",
        repository: "openai/skills",
        commit: "49f948faa9258a0c61caceaf225e179651397431",
        skills: &[
            PackSkill {
                slug: "openai-define-goal",
                name: "Defining a goal (OpenAI)",
                description: "Turning a vague intention into a goal that can be measured, before the work starts.",
                path: "skills/.curated/define-goal",
            },
            PackSkill {
                slug: "openai-pdf",
                name: "PDF files (OpenAI)",
                description: "Reading, making or reviewing PDF files where the layout matters.",
                path: "skills/.curated/pdf",
            },
        ],
    },
];

pub fn pack_of(slug: &str) -> Option<&'static SkillPack> {
    SKILL_PACKS.iter().find(|pack| pack.plugin == slug)
}

impl SkillPack {
    fn url(&self, skill: &PackSkill) -> String {
        format!(
            "https://raw.githubusercontent.com/{}/{}/{}/SKILL.md",
            self.repository, self.commit, skill.path
        )
    }
}

/// Brings the skills of a pack. One the organization already has stays as it is.
pub async fn install(
    state: &AppState,
    organization_id: Uuid,
    pack: &SkillPack,
) -> Result<(), ApiError> {
    let client = http_client();
    let mut arrived = Vec::new();
    for skill in pack.skills {
        let existing = state
            .skills
            .find_by_slug(organization_id, skill.slug)
            .await
            .map_err(ApiError::internal)?;
        if existing.is_some() {
            continue;
        }
        let url = pack.url(skill);
        let body = fetch_trusted_raw_skill_markdown(client.as_ref(), &url)
            .await
            .ok_or_else(|| {
                ApiError::conflict(format!(
                    "\"{}\" did not arrive from github.com, so nothing was installed. Try again.",
                    skill.name
                ))
            })?;
        arrived.push((skill, url, body));
    }
    for (skill, url, body) in arrived {
        let record = SkillRecord {
            id: Uuid::new_v4(),
            slug: skill.slug.to_string(),
            name: skill.name.to_string(),
            description: skill.description.to_string(),
            version: "1.0.0".to_string(),
            content_sha256: content_sha256_hex(&body),
            body,
            compatible_clis: ["kepler", "antigravity", "claude-code", "codex"]
                .map(str::to_string)
                .to_vec(),
            provenance: SkillProvenance {
                author: pack.publisher.to_string(),
                license: "unknown".to_string(),
                source_repo: Some(url),
                source_commit: Some(pack.commit.to_string()),
            },
            permissions: SkillPermissions::default(),
            review_status: ReviewStatus::Reviewed,
            enabled: true,
            model_invocable: true,
            created_at: Utc::now(),
        };
        state
            .skills
            .upsert_skill(organization_id, &record)
            .await
            .map_err(ApiError::internal)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::{
        catalog::CURATED_PLUGIN_CATALOG, connected::missing_in,
        marketplace::is_trusted_raw_skill_url,
    };
    use super::*;

    #[test]
    fn a_pack_is_a_card_that_can_be_installed_and_names_a_commit() {
        for pack in SKILL_PACKS {
            let card = CURATED_PLUGIN_CATALOG
                .iter()
                .find(|item| item.slug == pack.plugin)
                .unwrap_or_else(|| panic!("{} has no card", pack.plugin));
            assert_eq!(missing_in(card), None);
            assert_eq!(pack.commit.len(), 40);
            for skill in pack.skills {
                assert!(is_trusted_raw_skill_url(&pack.url(skill)), "{}", skill.slug);
            }
        }
    }
}
