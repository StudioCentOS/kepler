//! The skills an agent works with: the ones of its profile, and the ones its order names.

use std::collections::HashSet;

use kepler_skills_engine::{ReviewStatus, SkillPermissions, SkillProvenance, SkillRecord};
use serde_json::Value;
use uuid::Uuid;

use super::SkillsStore;

/// Skills one order reads. More than this and the order itself gets lost.
const PER_ORDER: usize = 3;
/// Skills one message can call by name.
const PER_MESSAGE: usize = 4;
/// Characters kept from one skill.
const SKILL_BUDGET: usize = 12_000;
/// Skills listed to whoever writes the orders.
const LISTED: usize = 40;

/// Reviewed, switched on, and with something to teach: a title and its description repeated are not.
fn usable(skill: &SkillRecord) -> bool {
    let repeated = skill.name.len() + skill.description.len() + 20;
    skill.enabled && skill.review_status == ReviewStatus::Reviewed && skill.body.len() > repeated
}

/// The skills an order names, written as "the skill `slug`".
fn named(order: &str) -> HashSet<String> {
    let text = order.to_ascii_lowercase();
    let words: Vec<&str> = text
        .split(|c: char| !(c.is_alphanumeric() || c == '-' || c == '_'))
        .filter(|word| !word.is_empty())
        .collect();
    words
        .windows(2)
        .filter_map(|pair| match pair {
            ["skill", slug] | [slug, "skill"] => Some((*slug).to_string()),
            _ => None,
        })
        .collect()
}

/// What the worker reads before its order, or `None` when no skill is for it. A skill the order names
/// comes before the ones of the profile, and only it may be one the model must not reach for by itself.
pub fn block(skills: &[SkillRecord], assigned: &[String], order: &str) -> Option<String> {
    let named = named(order);
    let asked = |skill: &&SkillRecord| named.contains(&skill.slug.to_ascii_lowercase());
    let own = |skill: &&SkillRecord| skill.model_invocable && assigned.contains(&skill.slug);
    let chosen: Vec<&SkillRecord> = skills
        .iter()
        .filter(asked)
        .chain(skills.iter().filter(|skill| !asked(skill) && own(skill)))
        .filter(|skill| usable(skill))
        .take(PER_ORDER)
        .collect();
    if chosen.is_empty() {
        return None;
    }
    let mut out = String::from(
        "# Skills for this work\nFollow them where they fit. The order below wins over a skill, and a \
         file or a script a skill names may not be here.",
    );
    for skill in chosen {
        let body: String = skill.body.trim().chars().take(SKILL_BUDGET).collect();
        out.push_str(&format!("\n\n## Skill: {}\n{body}", skill.slug));
    }
    Some(out)
}

/// The skills a message calls by name, as `/rust fix the build` or `look at this /review /rust`: the answer
/// follows them. A name counts only as a word of its own, so a path or an address calls nothing.
pub fn called(skills: &[SkillRecord], message: &str) -> Option<String> {
    let mut slugs: Vec<String> = Vec::new();
    let mut text = String::new();
    for word in message.split_whitespace() {
        let Some(name) = word.strip_prefix('/') else {
            continue;
        };
        let slug = name
            .trim_end_matches(|c: char| c.is_ascii_punctuation())
            .to_ascii_lowercase();
        if slugs.contains(&slug) {
            continue;
        }
        let Some(skill) = skills
            .iter()
            .find(|skill| skill.slug.to_ascii_lowercase() == slug && usable(skill))
        else {
            continue;
        };
        let body: String = skill.body.trim().chars().take(SKILL_BUDGET).collect();
        text.push_str(&format!("\n\n## Skill: {slug}\n{body}"));
        slugs.push(slug);
        if slugs.len() == PER_MESSAGE {
            break;
        }
    }
    (!slugs.is_empty()).then(|| {
        format!(
            "# Skill asked for: {}\nThe message calls it by name: follow it for this request. In an order that \
             needs one write \"Follow the skill `name`\". A file or a script it names may not be here.{text}",
            slugs.join(", ")
        )
    })
}

/// How many words of the request a skill speaks about.
fn fits(skill: &SkillRecord, words: &HashSet<String>) -> usize {
    let about = format!("{} {}", skill.slug, skill.description).to_lowercase();
    words.iter().filter(|word| about.contains(*word)).count()
}

/// The skills an agent can be given, the ones closest to the request first.
pub fn nearest<'a>(skills: &'a [SkillRecord], request: &str, most: usize) -> Vec<&'a SkillRecord> {
    let words: HashSet<String> = request
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| word.chars().count() > 3)
        .map(str::to_string)
        .collect();
    let mut near: Vec<&SkillRecord> = skills
        .iter()
        .filter(|skill| usable(skill) && skill.model_invocable)
        .collect();
    near.sort_by_cached_key(|skill| std::cmp::Reverse(fits(skill, &words)));
    near.truncate(most);
    near
}

/// The skills whoever writes the orders can name, or `None` without any. When they are too many, the
/// ones closest to the request.
pub fn listing(skills: &[SkillRecord], request: &str) -> Option<String> {
    let lines: Vec<String> = nearest(skills, request, LISTED)
        .into_iter()
        .map(|skill| {
            let about: String = skill.description.chars().take(160).collect();
            format!("\n- {}: {}", skill.slug, about.replace('\n', " "))
        })
        .collect();
    (!lines.is_empty()).then(|| {
        format!(
            "# Skills of this workspace\nWhen one fits an order, write in a step \"Follow the skill \
             `name`\": the worker then reads it whole.{}",
            lines.concat()
        )
    })
}

/// A skill the owner took in by hand, as the ones of the registry are.
fn from_document(document: &Value) -> Option<SkillRecord> {
    let text = |key: &str| document[key].as_str().unwrap_or_default().to_string();
    Some(SkillRecord {
        id: Uuid::nil(),
        slug: Some(text("slug")).filter(|slug| !slug.is_empty())?,
        name: text("name"),
        description: text("description"),
        version: text("version"),
        content_sha256: String::new(),
        body: text("markdownBody"),
        compatible_clis: vec!["*".to_string()],
        provenance: SkillProvenance {
            author: text("owner"),
            license: String::new(),
            source_repo: None,
            source_commit: None,
        },
        permissions: SkillPermissions::default(),
        review_status: ReviewStatus::Reviewed,
        enabled: document["trustStatus"] == "approved",
        model_invocable: true,
        created_at: chrono::Utc::now(),
    })
}

/// Both lists as one. The owner decided about a skill taken in by hand: it stands for the one of the
/// registry with the same name, also when it is paused.
fn together(registry: Vec<SkillRecord>, by_hand: &[Value]) -> Vec<SkillRecord> {
    let mut all: Vec<SkillRecord> = by_hand.iter().filter_map(from_document).collect();
    let taken: HashSet<String> = all.iter().map(|skill| skill.slug.clone()).collect();
    let others = registry.into_iter();
    all.extend(others.filter(|skill| !taken.contains(&skill.slug)));
    all
}

impl SkillsStore {
    /// The skills the prompts can use: the files of the library stand for the ones of the registry with
    /// the same name. Without them the work goes on.
    pub async fn for_prompts(&self, organization: Uuid) -> Vec<SkillRecord> {
        let by_hand: Result<Vec<Value>, _> =
            sqlx::query_scalar("SELECT document FROM governor_skills WHERE organization_id = $1")
                .bind(organization)
                .fetch_all(&self.pool)
                .await;
        // Not knowing what is paused, nothing is given.
        let read = match by_hand {
            Ok(by_hand) => self
                .with_library(organization)
                .await
                .map(|skills| together(skills, &by_hand)),
            Err(error) => Err(error.into()),
        };
        read.map_err(|error| tracing::warn!(%error, "failed to read the skills"))
            .unwrap_or_default()
    }

    async fn with_library(&self, organization: Uuid) -> anyhow::Result<Vec<SkillRecord>> {
        let mut all = match crate::library::of(&self.pool, organization).await? {
            Some(library) => tokio::task::spawn_blocking(move || library.skills()).await?,
            None => Vec::new(),
        };
        let taken: HashSet<String> = all.iter().map(|skill| skill.slug.clone()).collect();
        let registry = self.list_records(organization).await?.into_iter();
        all.extend(registry.filter(|skill| !taken.contains(&skill.slug)));
        Ok(all)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kepler_skills_engine::parse_skill_markdown;
    use serde_json::json;

    fn skill(slug: &str) -> SkillRecord {
        let text = format!(
            "---\nname: {slug}\ndescription: About {slug}\nversion: 1.0.0\ncompatible_clis: [*]\n---\n\n\
             # {slug}\n\nRule of {slug}: write the smallest change that the check accepts.\n"
        );
        let from = SkillProvenance {
            author: "a".into(),
            license: "MIT".into(),
            source_repo: None,
            source_commit: None,
        };
        let mut skill = parse_skill_markdown(&text, from).expect("skill");
        skill.slug = slug.into();
        skill.review_status = ReviewStatus::Reviewed;
        skill.enabled = true;
        skill
    }

    #[test]
    fn a_worker_reads_the_skills_of_its_profile_and_of_its_order() {
        let skills = [skill("api-rules"), skill("rust"), skill("page-looks")];
        let own = ["api-rules".to_string()];
        let text = block(&skills, &own, "1. Follow the skill `page-looks`.").expect("block");
        assert!(text.contains("Rule of api-rules"), "{text}");
        let first = text.find("Rule of page-looks").expect("named");
        assert!(first < text.find("Rule of api-rules").expect("own"));
        assert!(!text.contains("Rule of rust"), "{text}");
        // A file or a language with the name of a skill does not call it.
        assert!(block(&skills, &[], "1. Write `src/rust/a.rs` in rust.").is_none());
    }

    #[test]
    fn a_skill_that_is_off_unreviewed_or_empty_reaches_nobody() {
        let mut off = skill("off");
        off.enabled = false;
        let mut new = skill("new");
        new.review_status = ReviewStatus::Unreviewed;
        let mut hollow = skill("hollow");
        hollow.body = "# hollow\n\nAbout hollow".into();
        let skills = [off, new, hollow];
        let own: Vec<String> = skills.iter().map(|skill| skill.slug.clone()).collect();
        assert!(block(&skills, &own, "the skill off, the skill new").is_none());
        assert!(listing(&skills, "").is_none());
    }

    #[test]
    fn a_skill_paused_by_the_owner_stops_the_one_of_the_registry() {
        let document = |slug: &str, trust: &str| {
            json!({ "slug": slug, "name": slug, "description": "d", "trustStatus": trust,
                "markdownBody": format!("Rule of the owner for {slug}: keep every answer short.") })
        };
        let by_hand = [
            document("api-rules", "quarantined"),
            document("ours", "approved"),
        ];
        let skills = together(vec![skill("api-rules"), skill("rust")], &by_hand);
        let own = ["api-rules", "ours", "rust"].map(String::from);
        let text = block(&skills, &own, "do it").expect("block");
        assert!(text.contains("Rule of the owner for ours") && text.contains("Rule of rust"));
        assert!(!text.contains("api-rules"), "{text}");
    }

    #[test]
    fn a_command_of_the_user_is_not_offered_and_answers_only_to_its_name() {
        let mut command = skill("deploy");
        command.model_invocable = false;
        let skills = [command, skill("api-rules")];
        let list = listing(&skills, "").expect("list");
        assert!(list.contains("- api-rules: About api-rules") && !list.contains("deploy"));
        assert!(block(&skills, &["deploy".into()], "do it").is_none());
        assert!(block(&skills, &[], "Use the skill deploy.").is_some());
    }

    #[test]
    fn a_message_gets_whole_every_skill_it_calls_by_name() {
        let mut command = skill("deploy");
        command.model_invocable = false;
        let skills = [command, skill("api-rules")];
        let text = called(&skills, "/deploy the site").expect("called");
        assert!(text.contains("Rule of deploy"), "{text}");
        for other in [
            "deploy the site",
            "/unknown x",
            "/",
            "read /deploy/now",
            "a/deploy",
        ] {
            assert!(called(&skills, other).is_none(), "{other}");
        }
        // In the middle, at the end, more than one, each once.
        let text = called(&skills, "why?! /deploy, then\n/API-rules /deploy").expect("called");
        assert!(
            text.starts_with("# Skill asked for: deploy, api-rules\n"),
            "{text}"
        );
        assert_eq!(text.matches("## Skill: ").count(), 2, "{text}");
        assert!(text.contains("Rule of api-rules"), "{text}");
        let many: Vec<SkillRecord> = (0..9).map(|n| skill(&format!("s{n}"))).collect();
        let text = called(&many, "/s0 /s1 /s2 /s3 /s4 /s5").expect("called");
        assert_eq!(text.matches("## Skill: ").count(), PER_MESSAGE);
    }

    #[test]
    fn with_too_many_skills_the_ones_about_the_request_are_listed() {
        let mut skills: Vec<SkillRecord> = (0..60).map(|n| skill(&format!("s{n:02}"))).collect();
        let mut last = skill("zebra");
        last.description = "Draw invoices for customers.".into();
        skills.push(last);
        assert!(!listing(&skills, "").expect("list").contains("zebra"));
        assert!(listing(&skills, "send the invoices")
            .expect("list")
            .contains("zebra"));
    }
}
