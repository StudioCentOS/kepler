//! The type check of the project, run on work whatever check its order names.
//!
//! A test looks at what it was written for. A change can pass its own and not pass the type check, and an
//! order that names only the test would then let it through.

use std::path::Path;

/// The names a `package.json` gives to the type check.
const SCRIPTS: [&str; 4] = ["typecheck", "type-check", "check-types", "tsc"];

/// The file each package manager leaves, with the command that runs a script.
const MANAGERS: [(&str, &str); 4] = [
    ("pnpm-lock.yaml", "pnpm run"),
    ("bun.lock", "bun run"),
    ("bun.lockb", "bun run"),
    ("yarn.lock", "yarn run"),
];

/// The type checks that look at the changed files: one for each package that has changed TypeScript.
pub(crate) fn checks(worktree: &Path, changed: &[String]) -> Vec<String> {
    let mut found = Vec::new();
    for file in changed.iter().filter(|file| is_typescript(file)) {
        if let Some(command) = check_of(worktree, Path::new(file)) {
            if !found.contains(&command) {
                found.push(command);
            }
        }
    }
    found
}

/// Whether the output of a failed check names a type error. Without one, the check did not run.
pub(crate) fn shows_a_type_error(output: &str) -> bool {
    crate::countercheck::without_colours(output).contains("error TS")
}

fn is_typescript(file: &str) -> bool {
    let extension = Path::new(file).extension().and_then(|name| name.to_str());
    matches!(extension, Some("ts" | "tsx" | "mts" | "cts"))
}

/// The nearest folder above the file that has a type check decides.
fn check_of(worktree: &Path, file: &Path) -> Option<String> {
    file.ancestors().skip(1).find_map(|folder| {
        let here = worktree.join(folder);
        let command = script(&here)
            .map(|name| format!("{} {name}", manager(worktree, folder)))
            .or_else(|| {
                let bare = here.join("tsconfig.json").is_file()
                    && here.join("node_modules/.bin/tsc").is_file();
                bare.then(|| "node_modules/.bin/tsc --noEmit".to_string())
            })?;
        let folder = folder.to_str()?;
        Some(if folder.is_empty() {
            command
        } else {
            format!("cd '{}' && {command}", folder.replace('\'', r"'\''"))
        })
    })
}

fn script(folder: &Path) -> Option<&'static str> {
    let text = std::fs::read_to_string(folder.join("package.json")).ok()?;
    let package: serde_json::Value = serde_json::from_str(&text).ok()?;
    let scripts = package.get("scripts")?;
    SCRIPTS
        .into_iter()
        .find(|name| scripts.get(name).is_some_and(serde_json::Value::is_string))
}

/// A package of a workspace has the lock file further up.
fn manager(worktree: &Path, folder: &Path) -> &'static str {
    folder
        .ancestors()
        .find_map(|above| {
            MANAGERS
                .iter()
                .find(|(lock, _)| worktree.join(above).join(lock).is_file())
        })
        .map_or("npm run", |(_, run)| run)
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_nearest_package_decides_the_type_check() {
        let root = std::env::temp_dir().join(format!("kepler-types-{}", uuid::Uuid::new_v4()));
        let write = |path: &str, text: &str| {
            let path = root.join(path);
            std::fs::create_dir_all(path.parent().expect("parent")).expect("folder");
            std::fs::write(path, text).expect("file");
        };
        let typed = r#"{"scripts":{"typecheck":"tsc --noEmit"}}"#;
        write("desktop/package.json", typed);
        write("desktop/pnpm-lock.yaml", "");
        write("web/bun.lock", "");
        write("web/apps/it's/package.json", typed);
        write("plain/package.json", r#"{"scripts":{"test":"x"}}"#);
        write("bare/tsconfig.json", "{}");
        write("bare/node_modules/.bin/tsc", "");
        let checks = |files: &[&str]| {
            let files: Vec<String> = files.iter().map(|file| file.to_string()).collect();
            super::checks(&root, &files)
        };
        assert_eq!(
            checks(&["desktop/src/a.tsx", "desktop/src/b.ts"]),
            ["cd 'desktop' && pnpm run typecheck"]
        );
        assert_eq!(
            checks(&["web/apps/it's/src/a.ts", "bare/a.mts"]),
            [
                r"cd 'web/apps/it'\''s' && bun run typecheck",
                "cd 'bare' && node_modules/.bin/tsc --noEmit"
            ]
        );
        let none: [&str; 0] = [];
        assert_eq!(checks(&["desktop/a.css", "plain/a.ts", "a.rs"]), none);
        let _ = std::fs::remove_dir_all(&root);
    }
}
