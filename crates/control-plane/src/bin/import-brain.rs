//! Copies Markdown into the Brain of a control plane's database. The files are only read, and the
//! output is counts: no title, no text and no account is printed.
//!
//! `import-brain vault <folder> [--dry-run]` copies a personal vault into the owner scope.
//! `import-brain doctrine <file.md>... [--dry-run]` copies rules files into the doctrine.
//!
//! `DATABASE_URL` names the database and `KEPLER_OWNER_EMAIL` the owner of the organization.

use std::path::Path;

use anyhow::Context;
use kepler_control_plane::brain::import;
use sqlx::PgPool;
use uuid::Uuid;

const USAGE: &str = "usage: import-brain vault <folder> | doctrine <file.md>...  [--dry-run]";

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let dry_run = args.iter().any(|arg| arg == "--dry-run");
    args.retain(|arg| arg != "--dry-run");
    let (mode, paths) = args.split_first().context(USAGE)?;
    let need = |name: &str| std::env::var(name).with_context(|| format!("{name} is not set"));
    let pool = PgPool::connect(&need("DATABASE_URL")?).await?;
    let (owner, organization): (Uuid, Uuid) = sqlx::query_as(
        "SELECT u.id, m.organization_id FROM users u JOIN memberships m ON m.user_id = u.id
         WHERE lower(u.email) = lower($1) AND m.role = 'owner'",
    )
    .bind(need("KEPLER_OWNER_EMAIL")?.trim())
    .fetch_optional(&pool)
    .await?
    .context("KEPLER_OWNER_EMAIL is not the owner of an organization here")?;

    let counts = match (mode.as_str(), paths) {
        ("vault", [folder]) => {
            let notes = import::read_vault(Path::new(folder))?;
            import::import_vault(&pool, organization, owner, &notes, dry_run).await?
        }
        ("doctrine", files) if !files.is_empty() => {
            let mut notes = Vec::new();
            for file in files {
                let path = Path::new(file);
                let name = path
                    .file_stem()
                    .context("a rules file has no name")?
                    .to_string_lossy();
                let text = std::fs::read_to_string(path).context("a rules file cannot be read")?;
                notes.extend(import::read_doctrine(&name, &text));
            }
            import::import_doctrine(&pool, organization, owner, &notes, dry_run).await?
        }
        _ => anyhow::bail!(USAGE),
    };
    println!("{counts:#?}");
    if dry_run {
        println!("dry run: nothing was written");
    }
    Ok(())
}
