//! Copies Markdown files into the Brain: a personal vault into the owner scope (decision 0024), and
//! the files that hold an organization's rules into its doctrine (decision 0029).
//!
//! The files are only read. A note keeps its name between runs, so a second run writes nothing for a
//! file that did not change and a new version for one that did. The counts are checked against the
//! database before the transaction commits, and nothing here prints a title or a text.

use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::LazyLock,
};

use anyhow::Context;
use regex::Regex;
use sqlx::PgPool;
use uuid::Uuid;

use super::{
    defense::{self, DefensePolicy},
    scoped::{BrainScopeTarget, ImportedNote, ScopedBrainEntryDraft, ScopedBrainStore},
};

/// The tag of every doctrine entry.
pub const DOCTRINE_TAG: &str = "doctrine";
const MAX_TITLE: usize = 200;

static LINK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\[\[[^\]\n]+\]\]|\]\([^)\n]+\)").expect("the link pattern compiles")
});

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceNote {
    pub title: String,
    pub content: String,
    pub tags: Vec<String>,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ImportCounts {
    pub seen: usize,
    pub created: usize,
    pub updated: usize,
    pub unchanged: usize,
    /// Doctrine sections that are no longer in the files.
    pub archived: usize,
    /// Notes of the scope that no file has: the owner decides about them.
    pub without_file: usize,
    /// Notes where a secret was replaced before the text was stored.
    pub redacted: usize,
    pub links_in_files: usize,
    pub links_stored: usize,
    pub stored: usize,
}

/// Wiki links and Markdown links in `text`.
pub fn count_links(text: &str) -> usize {
    LINK.find_iter(text).count()
}

/// Every Markdown file under `root`, hidden folders and links aside. A note is named by its path
/// without the extension, as the Brain screen names an imported folder, so `[[area/Note]]` resolves.
pub fn read_vault(root: &Path) -> anyhow::Result<Vec<SourceNote>> {
    let mut notes = Vec::new();
    let mut folders: Vec<PathBuf> = vec![root.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for item in std::fs::read_dir(&folder).context("a folder of the vault cannot be read")? {
            let item = item?;
            let name = item.file_name().to_string_lossy().into_owned();
            let kind = item.file_type()?;
            if name.starts_with('.') || kind.is_symlink() {
                continue;
            }
            let path = item.path();
            if kind.is_dir() {
                folders.push(path);
                continue;
            }
            if !name.to_ascii_lowercase().ends_with(".md") {
                continue;
            }
            let title = path
                .strip_prefix(root)?
                .with_extension("")
                .to_string_lossy()
                .replace('\\', "/");
            if title.len() > MAX_TITLE {
                anyhow::bail!("a note has a path longer than {MAX_TITLE} bytes");
            }
            let content = std::fs::read_to_string(&path).context("a note is not UTF-8 text")?;
            notes.push(SourceNote {
                title,
                tags: frontmatter_tags(&content),
                content,
            });
        }
    }
    notes.sort_by(|a, b| a.title.cmp(&b.title));
    Ok(notes)
}

/// The `tags` of a note's frontmatter, written inline or as a list. The text keeps them as well.
fn frontmatter_tags(content: &str) -> Vec<String> {
    let Some(block) = content
        .strip_prefix("---\n")
        .and_then(|rest| rest.split_once("\n---").map(|(block, _)| block))
    else {
        return Vec::new();
    };
    let mut raw: Vec<&str> = Vec::new();
    let mut inside = false;
    for line in block.lines() {
        if let Some(value) = line.strip_prefix("tags:") {
            inside = value.trim().is_empty();
            raw.extend(value.trim().trim_matches(['[', ']']).split(','));
        } else if inside && line.trim_start().starts_with("- ") {
            raw.push(line.trim_start().trim_start_matches("- "));
        } else {
            inside = false;
        }
    }
    let mut tags: Vec<String> = Vec::new();
    for tag in raw {
        let tag = tag.trim().trim_matches(['"', '\'', '#']).to_string();
        if !tag.is_empty() && tag.len() <= 64 && !tags.contains(&tag) && tags.len() < 40 {
            tags.push(tag);
        }
    }
    tags
}

/// One note per heading of a rules file, so an agent reads the part that touches its work. Together
/// they hold the whole file.
pub fn read_doctrine(source: &str, text: &str) -> Vec<SourceNote> {
    let mut sections: Vec<(String, String)> = vec![("Start".to_string(), String::new())];
    let mut fenced = false;
    for line in text.split_inclusive('\n') {
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
        }
        let heading = line.trim_start_matches('#');
        let depth = line.len() - heading.len();
        if !fenced && (1..=3).contains(&depth) && heading.starts_with(' ') {
            sections.push((heading.trim().replace('/', "-"), String::new()));
        }
        if let Some((_, body)) = sections.last_mut() {
            body.push_str(line);
        }
    }
    let mut used = HashSet::new();
    sections
        .into_iter()
        .filter(|(_, body)| !body.trim().is_empty())
        .map(|(heading, content)| {
            let base: String = format!("{source}/{heading}").chars().take(150).collect();
            let mut title = base.clone();
            let mut n = 2;
            while !used.insert(title.clone()) {
                title = format!("{base} ({n})");
                n += 1;
            }
            SourceNote {
                title,
                content,
                tags: vec![DOCTRINE_TAG.to_string(), source.to_string()],
            }
        })
        .collect()
}

/// Copies a vault into `owner`'s private scope as drafts: the owner reads and searches them, and no
/// prompt includes one until the owner activates it.
pub async fn import_vault(
    pool: &PgPool,
    organization_id: Uuid,
    owner: Uuid,
    notes: &[SourceNote],
    dry_run: bool,
) -> anyhow::Result<ImportCounts> {
    // The vault is the owner's own, so only secrets are replaced: an address or a number stays.
    let mut policy = defense::load_policy(pool, organization_id).await;
    policy.excluded_labels.extend(
        [
            "pii_email",
            "pii_credit_card",
            "pii_iban",
            "pii_ssn",
            "pii_phone",
        ]
        .map(String::from),
    );
    let target = BrainScopeTarget {
        scope: "owner".to_string(),
        owner_user_id: Some(owner),
        team_id: None,
        project_id: None,
        agent_id: None,
    };
    let plan = Plan {
        target,
        kind: "context",
        status: "draft",
        doctrine: false,
        policy,
    };
    run(pool, organization_id, owner, notes, plan, dry_run).await
}

/// Copies rules files into the organization's doctrine. The files stay the source: a section that
/// left them is archived.
pub async fn import_doctrine(
    pool: &PgPool,
    organization_id: Uuid,
    actor: Uuid,
    notes: &[SourceNote],
    dry_run: bool,
) -> anyhow::Result<ImportCounts> {
    let policy = defense::load_policy(pool, organization_id).await;
    let target = BrainScopeTarget {
        scope: "organization".to_string(),
        owner_user_id: None,
        team_id: None,
        project_id: None,
        agent_id: None,
    };
    let plan = Plan {
        target,
        kind: "policy",
        status: "active",
        doctrine: true,
        policy,
    };
    run(pool, organization_id, actor, notes, plan, dry_run).await
}

struct Plan {
    target: BrainScopeTarget,
    kind: &'static str,
    status: &'static str,
    doctrine: bool,
    policy: DefensePolicy,
}

async fn run(
    pool: &PgPool,
    organization_id: Uuid,
    actor_id: Uuid,
    notes: &[SourceNote],
    plan: Plan,
    dry_run: bool,
) -> anyhow::Result<ImportCounts> {
    if notes.is_empty() {
        anyhow::bail!("there is nothing to import");
    }
    let source = if plan.doctrine { "doctrine" } else { "vault" };
    let mut counts = ImportCounts {
        seen: notes.len(),
        ..ImportCounts::default()
    };
    let mut written: Vec<Uuid> = Vec::with_capacity(notes.len());
    let mut tx = pool.begin().await?;
    for note in notes {
        counts.links_in_files += count_links(&note.content);
        let mut draft = ScopedBrainEntryDraft {
            kind: plan.kind.to_string(),
            title: note.title.clone(),
            content: note.content.clone(),
            tags: note.tags.clone(),
            source_entry_id: None,
            actor_id,
        };
        let report = defense::defend_with_policy(&plan.policy, &mut [&mut draft.content])?;
        counts.redacted += usize::from(!report.findings.is_empty());
        let outcome = ScopedBrainStore::import_note(
            &mut tx,
            organization_id,
            &plan.target,
            &draft,
            plan.status,
            plan.doctrine,
            source,
        )
        .await?;
        let (count, id) = match outcome {
            ImportedNote::Created(id) => (&mut counts.created, id),
            ImportedNote::Updated(id) => (&mut counts.updated, id),
            ImportedNote::Unchanged(id) => (&mut counts.unchanged, id),
        };
        *count += 1;
        written.push(id);
    }

    let stored: Vec<String> =
        sqlx::query_scalar("SELECT content FROM scoped_brain_entries WHERE id = ANY($1)")
            .bind(&written)
            .fetch_all(&mut *tx)
            .await?;
    counts.stored = stored.len();
    counts.links_stored = stored.iter().map(|text| count_links(text)).sum();
    if counts.stored != counts.seen {
        anyhow::bail!(
            "{} files but {} notes: nothing was written",
            counts.seen,
            counts.stored
        );
    }
    if counts.links_stored != counts.links_in_files {
        anyhow::bail!(
            "{} links in the files but {} in the notes: nothing was written",
            counts.links_in_files,
            counts.links_stored
        );
    }

    if plan.doctrine {
        let gone = sqlx::query(
            "UPDATE scoped_brain_entries SET status = 'archived', updated_at = now()
             WHERE organization_id = $1 AND scope = 'organization' AND source = 'doctrine'
               AND status <> 'archived' AND NOT (id = ANY($2))",
        )
        .bind(organization_id)
        .bind(&written)
        .execute(&mut *tx)
        .await?;
        counts.archived = gone.rows_affected() as usize;
    } else {
        let left: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM scoped_brain_entries
             WHERE organization_id = $1 AND scope = 'owner' AND owner_user_id = $2
               AND status <> 'archived' AND NOT (id = ANY($3))",
        )
        .bind(organization_id)
        .bind(actor_id)
        .bind(&written)
        .fetch_one(&mut *tx)
        .await?;
        counts.without_file = usize::try_from(left)?;
    }
    if dry_run {
        tx.rollback().await?;
    } else {
        tx.commit().await?;
    }
    Ok(counts)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_vault_note_is_named_by_its_path_and_hidden_folders_stay_out() {
        let root = std::env::temp_dir().join(format!("kepler-vault-{}", Uuid::new_v4()));
        std::fs::create_dir_all(root.join("Area/Sub")).unwrap();
        std::fs::create_dir_all(root.join(".trash")).unwrap();
        std::fs::write(
            root.join("Area/Sub/One.v2.md"),
            "---\ntags: [a, \"b\"]\n---\nSee [[Area/Two]] and [x](y.md).\n",
        )
        .unwrap();
        std::fs::write(root.join("Two.md"), "---\ntags:\n  - c\nkind: x\n---\n").unwrap();
        std::fs::write(root.join(".trash/Old.md"), "old").unwrap();
        std::fs::write(root.join("image.png"), "x").unwrap();
        let notes = read_vault(&root).unwrap();
        std::fs::remove_dir_all(&root).unwrap();
        let titles: Vec<&str> = notes.iter().map(|note| note.title.as_str()).collect();
        assert_eq!(titles, ["Area/Sub/One.v2", "Two"]);
        assert_eq!(notes[0].tags, ["a", "b"]);
        assert_eq!(notes[1].tags, ["c"]);
        assert_eq!(count_links(&notes[0].content), 2);
    }

    #[test]
    fn a_rules_file_is_split_by_heading_and_loses_nothing() {
        let text =
            "intro\n# Rules\n- one\n## Git/CI\n```\n# not a heading\n```\n## Git/CI\n- two\n";
        let notes = read_doctrine("RULES", text);
        let titles: Vec<&str> = notes.iter().map(|note| note.title.as_str()).collect();
        assert_eq!(
            titles,
            [
                "RULES/Start",
                "RULES/Rules",
                "RULES/Git-CI",
                "RULES/Git-CI (2)"
            ]
        );
        let whole: String = notes.iter().map(|note| note.content.as_str()).collect();
        assert_eq!(whole, text);
    }
}
