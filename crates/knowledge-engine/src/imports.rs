//! Which file an import names. A path written in the source is followed as the language does; only an
//! alias of a TypeScript or Python project is looked up by name, among files of the same language.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;

use crate::{ConfidenceKind, KnowledgeNode, NodeKind, MAX_AMBIGUOUS};

const SCRIPTS: [&str; 6] = ["ts", "tsx", "js", "jsx", "mjs", "cjs"];

pub(crate) struct Resolver {
    files: HashSet<String>,
    /// Files by language and stem.
    stems: HashMap<(String, String), Vec<String>>,
    /// The table a SQL file makes.
    tables: HashMap<String, String>,
    /// Workspace crates by the name `use` spells, to their `src` folder.
    crates: HashMap<String, String>,
}

impl Resolver {
    pub(crate) fn new(root: &Path, nodes: &[KnowledgeNode]) -> Self {
        let mut resolver = Self {
            files: HashSet::new(),
            stems: HashMap::new(),
            tables: HashMap::new(),
            crates: HashMap::new(),
        };
        for node in nodes {
            let path = &node.file_path;
            if node.kind == NodeKind::Table {
                resolver
                    .tables
                    .entry(node.name.clone())
                    .or_insert_with(|| path.clone());
            }
            if node.kind != NodeKind::File {
                continue;
            }
            resolver.files.insert(path.clone());
            if let Some(stem) = Path::new(path).file_stem().and_then(|stem| stem.to_str()) {
                let key = (family(path).to_string(), stem.to_string());
                resolver.stems.entry(key).or_default().push(path.clone());
            }
            if let Some(folder) = path.strip_suffix("src/lib.rs") {
                let manifest = fs::read_to_string(root.join(folder).join("Cargo.toml"));
                if let Some(name) = manifest.ok().as_deref().and_then(package_name) {
                    let source = format!("{folder}src");
                    resolver.crates.insert(name.replace('-', "_"), source);
                }
            }
        }
        resolver
    }

    pub(crate) fn files(&self, from: &str, text: &str) -> Vec<(String, ConfidenceKind)> {
        let sure = |found: Vec<String>| {
            found
                .into_iter()
                .map(|file| (file, ConfidenceKind::Extracted))
                .collect()
        };
        match family(from) {
            "rust" => sure(self.rust(from, text)),
            "sql" => sure(self.tables.get(text).cloned().into_iter().collect()),
            "python" => self.python(from, text),
            _ => self.script(from, text),
        }
    }

    fn script(&self, from: &str, text: &str) -> Vec<(String, ConfidenceKind)> {
        let Some(asked) = quoted(text) else {
            return Vec::new();
        };
        if !asked.starts_with('.') {
            // `@/lib/x` and `~/lib/x` are aliases of the project; `react` and `@scope/x` are not ours.
            if !asked.starts_with("@/") && !asked.starts_with("~/") {
                return Vec::new();
            }
            return self.by_name("script", asked.rsplit('/').next().unwrap_or_default());
        }
        let Some(path) = join(folder(from), asked) else {
            return Vec::new();
        };
        // `./x.js` in TypeScript is the file `x.ts`.
        let bare = path
            .rsplit_once('.')
            .filter(|(_, end)| SCRIPTS.contains(end))
            .map(|(start, _)| start.to_string());
        let mut tries = vec![path.clone()];
        for start in std::iter::once(path.clone()).chain(bare) {
            tries.extend(SCRIPTS.iter().map(|end| format!("{start}.{end}")));
        }
        tries.extend(SCRIPTS.iter().map(|end| format!("{path}/index.{end}")));
        let found = tries.into_iter().find(|path| self.files.contains(path));
        found
            .map(|file| (file, ConfidenceKind::Extracted))
            .into_iter()
            .collect()
    }

    fn python(&self, from: &str, text: &str) -> Vec<(String, ConfidenceKind)> {
        let words: Vec<&str> = text
            .split(|c: char| c.is_whitespace() || matches!(c, ',' | '(' | ')'))
            .filter(|word| !word.is_empty())
            .collect();
        let (module, names) = match words.as_slice() {
            ["from", module, "import", names @ ..] => (*module, names),
            ["import", modules @ ..] => {
                let of = |module: &&str| self.python_module(from, module, &[]);
                return modules.iter().flat_map(of).collect();
            }
            _ => return Vec::new(),
        };
        self.python_module(from, module, names)
    }

    fn python_module(
        &self,
        from: &str,
        module: &str,
        names: &[&str],
    ) -> Vec<(String, ConfidenceKind)> {
        let dots = module.chars().take_while(|c| *c == '.').count();
        let inner = module[dots..].replace('.', "/");
        let mut starts: Vec<String> = Vec::new();
        if dots > 0 {
            let up = "../".repeat(dots - 1);
            starts.extend(join(folder(from), &format!("./{up}")));
        } else {
            // From any folder above: the root of the program is not written anywhere.
            let mut above = Some(folder(from));
            while let Some(at) = above {
                starts.push(at.to_string());
                above = (!at.is_empty()).then(|| folder(at));
            }
        }
        for start in starts {
            let base = [start.as_str(), inner.as_str()]
                .into_iter()
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
                .join("/");
            let file = |path: &str| {
                [format!("{path}.py"), format!("{path}/__init__.py")]
                    .into_iter()
                    .find(|path| self.files.contains(path))
            };
            let mut found: Vec<String> = names
                .iter()
                .filter_map(|name| file(&format!("{base}/{name}")))
                .collect();
            if found.is_empty() {
                found.extend(file(&base));
            }
            if !found.is_empty() {
                let sure = |file| (file, ConfidenceKind::Extracted);
                return found.into_iter().map(sure).collect();
            }
        }
        Vec::new()
    }

    fn by_name(&self, family: &str, stem: &str) -> Vec<(String, ConfidenceKind)> {
        let key = (family.to_string(), stem.to_string());
        match self.stems.get(&key) {
            Some(files) if files.len() <= MAX_AMBIGUOUS => files
                .iter()
                .map(|file| (file.clone(), ConfidenceKind::Inferred))
                .collect(),
            _ => Vec::new(),
        }
    }

    fn rust(&self, from: &str, text: &str) -> Vec<String> {
        let Some(start) = text.find("use ") else {
            return Vec::new();
        };
        let mut found = Vec::new();
        for path in rust_paths(text[start + 4..].trim_end_matches(';').trim()) {
            let mut parts = path.split("::").filter(|part| !part.is_empty()).peekable();
            let Some(first) = parts.next() else {
                continue;
            };
            let base = match first {
                "crate" => match source_folder(from) {
                    Some(source) => source.to_string(),
                    None => continue,
                },
                "self" => module_folder(from),
                "super" => {
                    let mut at = folder(&module_folder(from)).to_string();
                    while parts.peek() == Some(&"super") {
                        parts.next();
                        at = folder(&at).to_string();
                    }
                    at
                }
                name => match self.crates.get(name) {
                    Some(source) => source.clone(),
                    None => continue,
                },
            };
            if let Some(file) = self.rust_module(&base, &parts.collect::<Vec<_>>()) {
                if !found.contains(&file) {
                    found.push(file);
                }
            }
        }
        found
    }

    /// The deepest module the path names; the rest of it is an item inside.
    fn rust_module(&self, base: &str, parts: &[&str]) -> Option<String> {
        for depth in (0..=parts.len()).rev() {
            let mut path = base.to_string();
            for part in &parts[..depth] {
                path = format!("{path}/{part}");
            }
            let tries = if depth == 0 {
                [
                    format!("{path}/lib.rs"),
                    format!("{path}/main.rs"),
                    format!("{path}/mod.rs"),
                    format!("{path}.rs"),
                ]
                .to_vec()
            } else {
                vec![format!("{path}.rs"), format!("{path}/mod.rs")]
            };
            if let Some(file) = tries.into_iter().find(|path| self.files.contains(path)) {
                return Some(file);
            }
        }
        None
    }
}

fn family(path: &str) -> &'static str {
    match path.rsplit('.').next().unwrap_or_default() {
        "rs" => "rust",
        "py" => "python",
        "sql" => "sql",
        _ => "script",
    }
}

fn folder(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(folder, _)| folder)
}

/// `None` when the path leaves the repository.
fn join(folder: &str, asked: &str) -> Option<String> {
    let mut parts: Vec<&str> = folder.split('/').filter(|part| !part.is_empty()).collect();
    for part in asked.split(['?', '#']).next()?.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            part => parts.push(part),
        }
    }
    Some(parts.join("/"))
}

/// The last quoted word: `import { a } from './a'`.
fn quoted(text: &str) -> Option<&str> {
    let text = text.trim_end().trim_end_matches(';').trim_end();
    let end = text.rfind(['\'', '"'])?;
    let quote = &text[end..=end];
    let start = text[..end].rfind(quote)?;
    Some(&text[start + 1..end])
}

/// The `src` a Rust file belongs to; a test or an example has none of its own.
fn source_folder(from: &str) -> Option<&str> {
    from.rfind("/src/")
        .map(|at| &from[..at + 4])
        .or_else(|| from.starts_with("src/").then_some("src"))
}

/// Where the children of a module live: `a/b.rs` keeps them in `a/b`, `a/mod.rs` in `a`.
fn module_folder(from: &str) -> String {
    let root = ["/mod.rs", "/lib.rs", "/main.rs"]
        .iter()
        .find_map(|end| from.strip_suffix(end));
    root.unwrap_or_else(|| from.trim_end_matches(".rs"))
        .to_string()
}

/// `a::{b::C, d}` as `a::b::C` and `a::d`.
fn rust_paths(text: &str) -> Vec<String> {
    let text = text.trim();
    let Some(open) = text.find('{') else {
        let path = text.split(" as ").next().unwrap_or_default();
        return vec![path.split_whitespace().collect()];
    };
    let head = text[..open].trim();
    let inside = text[open + 1..].trim_end();
    let inside = inside.strip_suffix('}').unwrap_or(inside);
    let mut depth = 0;
    let mut from = 0;
    let mut pieces = Vec::new();
    for (at, letter) in inside.char_indices() {
        match letter {
            '{' => depth += 1,
            '}' => depth -= 1,
            ',' if depth == 0 => {
                pieces.push(&inside[from..at]);
                from = at + 1;
            }
            _ => {}
        }
    }
    pieces.push(&inside[from..]);
    pieces
        .into_iter()
        .filter(|piece| !piece.trim().is_empty())
        .flat_map(rust_paths)
        .map(|path| format!("{head}{path}"))
        .collect()
}

/// The `name` of the `[package]` table; a manifest without one (a pure workspace) has none.
fn package_name(manifest: &str) -> Option<String> {
    let mut in_package = false;
    for line in manifest.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_package = line == "[package]";
        } else if in_package {
            if let Some(rest) = line.strip_prefix("name") {
                let value = rest.trim_start().strip_prefix('=')?.trim();
                return Some(value.trim_matches('"').to_string());
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resolver(files: &[&str]) -> Resolver {
        let mut stems: HashMap<(String, String), Vec<String>> = HashMap::new();
        for file in files {
            let stem = Path::new(file).file_stem().unwrap().to_str().unwrap();
            stems
                .entry((family(file).to_string(), stem.to_string()))
                .or_default()
                .push((*file).to_string());
        }
        Resolver {
            files: files.iter().map(|file| (*file).to_string()).collect(),
            stems,
            tables: HashMap::from([("runs".to_string(), "migrations/1.sql".to_string())]),
            crates: HashMap::from([("other_crate".to_string(), "crates/other/src".to_string())]),
        }
    }

    fn found(files: &[&str], from: &str, text: &str) -> Vec<String> {
        let found = resolver(files).files(from, text);
        found.into_iter().map(|(file, _)| file).collect()
    }

    #[test]
    fn a_script_import_follows_its_path_and_never_a_name() {
        let files = [
            "web/a/client.ts",
            "web/b/index.tsx",
            "web/a/view.tsx",
            "core/client.rs",
        ];
        let from = "web/a/view.tsx";
        assert_eq!(
            found(&files, from, "import { x } from './client';"),
            ["web/a/client.ts"]
        );
        assert_eq!(
            found(&files, from, "import x from \"./client.js\""),
            ["web/a/client.ts"]
        );
        assert_eq!(
            found(&files, from, "export * from '../b';"),
            ["web/b/index.tsx"]
        );
        for nothing in [
            "import x from 'client'",
            "import '../../../client'",
            "import './gone'",
        ] {
            assert!(found(&files, from, nothing).is_empty(), "{nothing}");
        }
        assert_eq!(
            found(&files, from, "import x from '@/a/client'"),
            ["web/a/client.ts"]
        );
    }

    #[test]
    fn a_rust_use_follows_its_modules() {
        let files = [
            "app/src/lib.rs",
            "app/src/api/mod.rs",
            "app/src/api/auth.rs",
            "app/src/store.rs",
            "crates/other/src/lib.rs",
            "crates/other/src/deep.rs",
        ];
        let from = "app/src/api/auth.rs";
        let group = "pub(crate) use crate::{store::{Row, Kind as K}, api, missing::X};";
        assert_eq!(
            found(&files, from, group),
            ["app/src/store.rs", "app/src/api/mod.rs", "app/src/lib.rs"]
        );
        assert_eq!(
            found(&files, from, "use super::guards;"),
            ["app/src/api/mod.rs"]
        );
        assert_eq!(
            found(&files, from, "use super::super::store::Row;"),
            ["app/src/store.rs"]
        );
        assert_eq!(
            found(&files, from, "use other_crate::deep::Thing;"),
            ["crates/other/src/deep.rs"]
        );
        assert!(found(&files, from, "use std::collections::HashMap;").is_empty());
    }

    #[test]
    fn python_and_sql_imports_find_their_files() {
        let files = [
            "app/core/db.py",
            "app/core/__init__.py",
            "app/main.py",
            "lib/tool.py",
        ];
        assert_eq!(
            found(&files, "app/main.py", "from core import db"),
            ["app/core/db.py"]
        );
        assert_eq!(
            found(&files, "app/core/db.py", "from . import nothing"),
            ["app/core/__init__.py"]
        );
        assert_eq!(
            found(&files, "app/core/db.py", "from ..main import run"),
            ["app/main.py"]
        );
        assert_eq!(
            found(&files, "app/main.py", "import os, lib.tool"),
            ["lib/tool.py"]
        );
        assert_eq!(
            found(&files, "migrations/2.sql", "runs"),
            ["migrations/1.sql"]
        );
    }
}
