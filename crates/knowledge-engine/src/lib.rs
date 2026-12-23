//! Kepler Knowledge Engine (K12 & K20).
//!
//! Rust-native AST indexing, cross-file dependency graph (`petgraph`),
//! impact analysis, cycle detection, and explainability.
//! Inspired by `Graphify-Labs/graphify` (Apache-2.0), with zero Python runtime dependency.

mod imports;

use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;

use chrono::{DateTime, Utc};
use petgraph::algo::tarjan_scc;
use petgraph::graph::{DiGraph, NodeIndex};
use petgraph::visit::EdgeRef;
use petgraph::Direction;
use serde::{Deserialize, Serialize};
use thiserror::Error;
use tree_sitter::{Language, Node, Parser};
use uuid::Uuid;

#[derive(Debug, Error)]
pub enum KnowledgeError {
    #[error("repository path does not exist or is not a directory: {0}")]
    InvalidRepositoryPath(String),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("parser initialization failed for language {0}")]
    ParserInit(String),
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum LanguageKind {
    Rust,
    TypeScript,
    JavaScript,
    Python,
    Sql,
}

impl LanguageKind {
    pub fn from_path(path: &Path) -> Option<Self> {
        let ext = path.extension()?.to_str()?.to_ascii_lowercase();
        match ext.as_str() {
            "rs" => Some(Self::Rust),
            "ts" | "tsx" => Some(Self::TypeScript),
            "js" | "jsx" | "mjs" | "cjs" => Some(Self::JavaScript),
            "py" => Some(Self::Python),
            "sql" => Some(Self::Sql),
            _ => None,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Rust => "rust",
            Self::TypeScript => "typescript",
            Self::JavaScript => "javascript",
            Self::Python => "python",
            Self::Sql => "sql",
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum NodeKind {
    File,
    Function,
    Type,
    Table,
    Module,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum EdgeRelation {
    Defines,
    Imports,
    Calls,
    References,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ConfidenceKind {
    Extracted,
    Inferred,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KnowledgeNode {
    pub id: Uuid,
    pub key: String,
    pub kind: NodeKind,
    pub name: String,
    pub file_path: String,
    pub start_line: usize,
    pub end_line: usize,
    pub language: String,
    pub commit_sha: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KnowledgeEdge {
    pub id: Uuid,
    pub source_key: String,
    pub target_key: String,
    pub relation: EdgeRelation,
    pub confidence_kind: ConfidenceKind,
    pub confidence_score: f32,
    pub evidence_file: String,
    pub evidence_line: usize,
    pub computed_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KnowledgeGraphSnapshot {
    pub repository_root: String,
    pub commit_sha: Option<String>,
    pub indexed_at: DateTime<Utc>,
    pub files_indexed: usize,
    pub nodes: Vec<KnowledgeNode>,
    pub edges: Vec<KnowledgeEdge>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SymbolExplanation {
    pub symbol: String,
    pub definitions: Vec<KnowledgeNode>,
    pub outgoing: Vec<KnowledgeEdge>,
    pub incoming: Vec<KnowledgeEdge>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImpactReport {
    pub changed_files: Vec<String>,
    pub impacted_files: Vec<String>,
    pub impacted_nodes: Vec<KnowledgeNode>,
}

/// A file and its relevance to a set of seed files, from [`KnowledgeGraph::rank_files`].
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RankedFile {
    pub file_path: String,
    pub score: f64,
}

pub struct KnowledgeGraph {
    pub snapshot: KnowledgeGraphSnapshot,
    graph: DiGraph<KnowledgeNode, KnowledgeEdge>,
    key_to_idx: HashMap<String, NodeIndex>,
}

impl KnowledgeGraph {
    pub fn from_snapshot(snapshot: KnowledgeGraphSnapshot) -> Self {
        let mut graph = DiGraph::new();
        let mut key_to_idx = HashMap::new();
        for node in &snapshot.nodes {
            let idx = graph.add_node(node.clone());
            key_to_idx.insert(node.key.clone(), idx);
        }
        for edge in &snapshot.edges {
            if let (Some(&src), Some(&dst)) = (
                key_to_idx.get(&edge.source_key),
                key_to_idx.get(&edge.target_key),
            ) {
                graph.add_edge(src, dst, edge.clone());
            }
        }
        Self {
            snapshot,
            graph,
            key_to_idx,
        }
    }

    pub fn query(&self, query: &str) -> Vec<KnowledgeNode> {
        let needle = query.trim().to_ascii_lowercase();
        if needle.is_empty() {
            return self.snapshot.nodes.clone();
        }
        self.snapshot
            .nodes
            .iter()
            .filter(|node| {
                node.name.to_ascii_lowercase().contains(&needle)
                    || node.file_path.to_ascii_lowercase().contains(&needle)
            })
            .cloned()
            .collect()
    }

    pub fn explain_symbol(&self, symbol: &str) -> SymbolExplanation {
        let definitions: Vec<KnowledgeNode> = self
            .snapshot
            .nodes
            .iter()
            .filter(|n| n.name == symbol || n.key == symbol)
            .cloned()
            .collect();

        let keys: HashSet<&str> = definitions.iter().map(|n| n.key.as_str()).collect();
        let outgoing = self
            .snapshot
            .edges
            .iter()
            .filter(|e| keys.contains(e.source_key.as_str()))
            .cloned()
            .collect();
        let incoming = self
            .snapshot
            .edges
            .iter()
            .filter(|e| keys.contains(e.target_key.as_str()))
            .cloned()
            .collect();

        SymbolExplanation {
            symbol: symbol.to_string(),
            definitions,
            outgoing,
            incoming,
        }
    }

    pub fn find_path(&self, from_key: &str, to_key: &str) -> Option<Vec<String>> {
        let start = *self.key_to_idx.get(from_key)?;
        let goal = *self.key_to_idx.get(to_key)?;

        let mut queue = VecDeque::new();
        let mut parent: HashMap<NodeIndex, NodeIndex> = HashMap::new();
        let mut visited = HashSet::new();
        queue.push_back(start);
        visited.insert(start);

        while let Some(curr) = queue.pop_front() {
            if curr == goal {
                let mut path = Vec::new();
                let mut step = goal;
                path.push(self.graph[step].key.clone());
                while let Some(&prev) = parent.get(&step) {
                    path.push(self.graph[prev].key.clone());
                    step = prev;
                }
                path.reverse();
                return Some(path);
            }
            for edge in self.graph.edges_directed(curr, Direction::Outgoing) {
                let next = edge.target();
                if visited.insert(next) {
                    parent.insert(next, curr);
                    queue.push_back(next);
                }
            }
        }
        None
    }

    pub fn impact_analysis(&self, changed_files: &[String]) -> ImpactReport {
        let changed_set: HashSet<&str> = changed_files.iter().map(String::as_str).collect();
        let mut queue = VecDeque::new();
        let mut visited = HashSet::new();

        for (idx, node) in self.graph.node_indices().zip(self.graph.node_weights()) {
            if changed_set.contains(node.file_path.as_str()) && visited.insert(idx) {
                queue.push_back(idx);
            }
        }

        while let Some(curr) = queue.pop_front() {
            // Walk incoming edges: anyone who calls/imports/references `curr` is impacted.
            for edge in self.graph.edges_directed(curr, Direction::Incoming) {
                let caller = edge.source();
                if visited.insert(caller) {
                    queue.push_back(caller);
                }
            }
            // Also propagate within the same file from symbol -> file or file -> symbol.
            for edge in self.graph.edges_directed(curr, Direction::Outgoing) {
                if edge.weight().relation == EdgeRelation::Defines {
                    let child = edge.target();
                    if visited.insert(child) {
                        queue.push_back(child);
                    }
                }
            }
        }

        let impacted_nodes: Vec<KnowledgeNode> = visited
            .into_iter()
            .map(|idx| self.graph[idx].clone())
            .collect();

        let mut files: Vec<String> = impacted_nodes
            .iter()
            .map(|n| n.file_path.clone())
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        files.sort();

        ImpactReport {
            changed_files: changed_files.to_vec(),
            impacted_files: files,
            impacted_nodes,
        }
    }

    /// Ranks files by personalized PageRank over the file-level graph, so a worker is handed the
    /// files most connected to the ones an order names instead of a fixed list.
    ///
    /// Edges between symbols are folded into edges between their files (weighted by the edge's
    /// confidence, ignoring links inside one file) and read in both directions: a file that uses
    /// the seed and a file the seed uses are both relevant. The walk restarts at the seed files
    /// (damping 0.85); with no known seed it restarts uniformly. The seeds themselves are left out
    /// of the list (the order already names them). Scores are PageRank mass over all files, which
    /// sums to 1; ties break by path.
    pub fn rank_files(&self, seed_files: &[String], limit: usize) -> Vec<RankedFile> {
        const DAMPING: f64 = 0.85;
        const MAX_ITERATIONS: usize = 100;
        const TOLERANCE: f64 = 1e-10;

        let mut files: Vec<&str> = self
            .snapshot
            .nodes
            .iter()
            .map(|node| node.file_path.as_str())
            .collect();
        files.sort_unstable();
        files.dedup();
        let count = files.len();
        if count == 0 {
            return Vec::new();
        }
        let file_index: HashMap<&str, usize> = files
            .iter()
            .enumerate()
            .map(|(index, file)| (*file, index))
            .collect();
        let key_file: HashMap<&str, usize> = self
            .snapshot
            .nodes
            .iter()
            .filter_map(|node| {
                file_index
                    .get(node.file_path.as_str())
                    .map(|index| (node.key.as_str(), *index))
            })
            .collect();

        let mut weights: HashMap<(usize, usize), f64> = HashMap::new();
        for edge in &self.snapshot.edges {
            let (Some(&from), Some(&to)) = (
                key_file.get(edge.source_key.as_str()),
                key_file.get(edge.target_key.as_str()),
            ) else {
                continue;
            };
            if from == to {
                continue;
            }
            // A call resolved by bare name (`new`, `get`) is weak evidence of a real link; an
            // import is strong. Weighing them alike made one crate's `lib.rs` look tied to all.
            let relation = match edge.relation {
                EdgeRelation::Imports => 1.0,
                EdgeRelation::References => 0.5,
                EdgeRelation::Calls => 0.25,
                EdgeRelation::Defines => 0.0,
            };
            let weight = relation * f64::from(edge.confidence_score.max(0.0));
            *weights.entry((from, to)).or_insert(0.0) += weight;
            *weights.entry((to, from)).or_insert(0.0) += weight;
        }
        let mut neighbours: Vec<Vec<(usize, f64)>> = vec![Vec::new(); count];
        for ((from, to), weight) in weights {
            neighbours[from].push((to, weight));
        }
        let out_weight: Vec<f64> = neighbours
            .iter()
            .map(|list| list.iter().map(|(_, weight)| weight).sum())
            .collect();

        let seeds: Vec<usize> = seed_files
            .iter()
            .filter_map(|file| file_index.get(file.as_str()).copied())
            .collect();
        let mut restart = vec![0.0_f64; count];
        if seeds.is_empty() {
            restart.fill(1.0 / count as f64);
        } else {
            let share = 1.0 / seeds.len() as f64;
            for seed in &seeds {
                restart[*seed] += share;
            }
        }

        let mut rank = restart.clone();
        for _ in 0..MAX_ITERATIONS {
            let dangling: f64 = (0..count)
                .filter(|index| out_weight[*index] == 0.0)
                .map(|index| rank[index])
                .sum();
            let mut next: Vec<f64> = restart
                .iter()
                .map(|r| (1.0 - DAMPING + DAMPING * dangling) * r)
                .collect();
            for (from, list) in neighbours.iter().enumerate() {
                if out_weight[from] == 0.0 {
                    continue;
                }
                let share = DAMPING * rank[from] / out_weight[from];
                for (to, weight) in list {
                    next[*to] += share * weight;
                }
            }
            let change: f64 = next.iter().zip(&rank).map(|(a, b)| (a - b).abs()).sum();
            rank = next;
            if change < TOLERANCE {
                break;
            }
        }

        let mut ranked: Vec<RankedFile> = files
            .iter()
            .zip(rank)
            .enumerate()
            .filter(|(index, _)| !seeds.contains(index))
            .map(|(_, (file, score))| RankedFile {
                file_path: (*file).to_string(),
                score,
            })
            .collect();
        ranked.sort_by(|a, b| {
            b.score
                .total_cmp(&a.score)
                .then_with(|| a.file_path.cmp(&b.file_path))
        });
        ranked.truncate(limit);
        ranked
    }

    pub fn detect_cycles(&self) -> Vec<Vec<String>> {
        tarjan_scc(&self.graph)
            .into_iter()
            .filter(|scc| scc.len() > 1)
            .map(|scc| scc.into_iter().map(|i| self.graph[i].key.clone()).collect())
            .collect()
    }
}

/// Above this many definitions a name or a file stem is too common to point anywhere.
const MAX_AMBIGUOUS: usize = 3;

pub fn index_repository(root: &Path) -> Result<KnowledgeGraph, KnowledgeError> {
    if !root.exists() || !root.is_dir() {
        return Err(KnowledgeError::InvalidRepositoryPath(
            root.display().to_string(),
        ));
    }

    let commit_sha = detect_git_head(root);
    let mut files = Vec::new();
    collect_source_files(root, root, &mut files)?;
    files.sort();

    let mut nodes: Vec<KnowledgeNode> = Vec::new();
    let mut seen_keys: HashSet<String> = HashSet::new();
    let mut raw_calls: Vec<(String, String, String, usize)> = Vec::new();
    let mut raw_imports: Vec<(String, String, String, usize)> = Vec::new();
    let mut edges: Vec<KnowledgeEdge> = Vec::new();
    let now = Utc::now();

    for rel_path in &files {
        let abs = root.join(rel_path);
        let Some(lang) = LanguageKind::from_path(&abs) else {
            continue;
        };
        let Ok(source) = fs::read_to_string(&abs) else {
            continue;
        };

        let file_key = format!("file:{rel_path}");
        nodes.push(KnowledgeNode {
            id: Uuid::new_v4(),
            key: file_key.clone(),
            kind: NodeKind::File,
            name: rel_path.clone(),
            file_path: rel_path.clone(),
            start_line: 1,
            end_line: source.lines().count().max(1),
            language: lang.as_str().into(),
            commit_sha: commit_sha.clone(),
        });

        let extracted = extract_file_facts(rel_path, lang, &source, commit_sha.as_deref())?;
        for sym in extracted.symbols {
            // Two symbols with one name that start on one line (a one-line `x = 1; function x`,
            // minified or generated code) share a key, and the store keeps one row per key.
            if !seen_keys.insert(sym.key.clone()) {
                continue;
            }
            edges.push(KnowledgeEdge {
                id: Uuid::new_v4(),
                source_key: file_key.clone(),
                target_key: sym.key.clone(),
                relation: EdgeRelation::Defines,
                confidence_kind: ConfidenceKind::Extracted,
                confidence_score: 1.0,
                evidence_file: rel_path.clone(),
                evidence_line: sym.start_line,
                computed_at: now,
            });
            nodes.push(sym);
        }

        for (caller_key, callee_name, line) in extracted.calls {
            raw_calls.push((caller_key, callee_name, rel_path.clone(), line));
        }
        for (import_target, line) in extracted.imports {
            raw_imports.push((file_key.clone(), import_target, rel_path.clone(), line));
        }
    }

    // Build symbol index by name for cross-file resolution.
    let mut symbol_by_name: HashMap<String, Vec<String>> = HashMap::new();
    for node in &nodes {
        if node.kind != NodeKind::File {
            symbol_by_name
                .entry(node.name.clone())
                .or_default()
                .push(node.key.clone());
        }
    }

    // A name defined in many places (`new`, `get`, `build`) says nothing about who is called:
    // linking every caller to every definition is noise that grows with the square of the code.
    let mut linked: HashSet<(String, String)> = HashSet::new();
    for (caller_key, callee_name, file_path, line) in raw_calls {
        let Some(targets) = symbol_by_name.get(&callee_name) else {
            continue;
        };
        if targets.len() > MAX_AMBIGUOUS {
            continue;
        }
        let (kind, score) = if targets.len() == 1 {
            (ConfidenceKind::Extracted, 1.0)
        } else {
            // Ambiguous symbol name across multiple files -> explicitly Inferred.
            (ConfidenceKind::Inferred, 0.7)
        };
        for target_key in targets {
            if &caller_key == target_key || !linked.insert((caller_key.clone(), target_key.clone()))
            {
                continue;
            }
            edges.push(KnowledgeEdge {
                id: Uuid::new_v4(),
                source_key: caller_key.clone(),
                target_key: target_key.clone(),
                relation: EdgeRelation::Calls,
                confidence_kind: kind,
                confidence_score: score,
                evidence_file: file_path.clone(),
                evidence_line: line,
                computed_at: now,
            });
        }
    }

    let resolver = imports::Resolver::new(root, &nodes);
    let mut imported: HashSet<(String, String)> = HashSet::new();
    for (source_file_key, import_text, file_path, line) in raw_imports {
        for (target, kind) in resolver.files(&file_path, &import_text) {
            let target_key = format!("file:{target}");
            if target_key == source_file_key
                || !imported.insert((source_file_key.clone(), target_key.clone()))
            {
                continue;
            }
            edges.push(KnowledgeEdge {
                id: Uuid::new_v4(),
                source_key: source_file_key.clone(),
                target_key,
                relation: EdgeRelation::Imports,
                confidence_kind: kind,
                confidence_score: if kind == ConfidenceKind::Extracted {
                    1.0
                } else {
                    0.85
                },
                evidence_file: file_path.clone(),
                evidence_line: line,
                computed_at: now,
            });
        }
    }

    let snapshot = KnowledgeGraphSnapshot {
        repository_root: root.display().to_string(),
        commit_sha,
        indexed_at: now,
        files_indexed: files.len(),
        nodes,
        edges,
    };

    Ok(KnowledgeGraph::from_snapshot(snapshot))
}

struct ExtractedFacts {
    symbols: Vec<KnowledgeNode>,
    calls: Vec<(String, String, usize)>,
    imports: Vec<(String, usize)>,
}

fn extract_file_facts(
    rel_path: &str,
    lang: LanguageKind,
    source: &str,
    commit_sha: Option<&str>,
) -> Result<ExtractedFacts, KnowledgeError> {
    if lang == LanguageKind::Sql {
        return Ok(extract_sql_facts(rel_path, source, commit_sha));
    }

    let ts_lang: Language = match lang {
        LanguageKind::Rust => tree_sitter_rust::LANGUAGE.into(),
        LanguageKind::TypeScript if rel_path.ends_with(".tsx") => {
            tree_sitter_typescript::LANGUAGE_TSX.into()
        }
        LanguageKind::TypeScript => tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
        LanguageKind::JavaScript => tree_sitter_javascript::LANGUAGE.into(),
        LanguageKind::Python => tree_sitter_python::LANGUAGE.into(),
        LanguageKind::Sql => unreachable!(),
    };

    let mut parser = Parser::new();
    parser
        .set_language(&ts_lang)
        .map_err(|_| KnowledgeError::ParserInit(lang.as_str().into()))?;

    let Some(tree) = parser.parse(source, None) else {
        return Ok(ExtractedFacts {
            symbols: Vec::new(),
            calls: Vec::new(),
            imports: Vec::new(),
        });
    };

    let mut facts = ExtractedFacts {
        symbols: Vec::new(),
        calls: Vec::new(),
        imports: Vec::new(),
    };
    let file_key = format!("file:{rel_path}");
    walk_ast(
        tree.root_node(),
        source.as_bytes(),
        rel_path,
        lang,
        commit_sha,
        &file_key,
        &mut facts,
    );
    Ok(facts)
}

fn walk_ast(
    node: Node<'_>,
    src: &[u8],
    rel_path: &str,
    lang: LanguageKind,
    commit_sha: Option<&str>,
    current_scope_key: &str,
    facts: &mut ExtractedFacts,
) {
    // An explicit stack, not recursion: a long expression or a bundle parses into a tree deep
    // enough to overflow a worker thread, and an overflow takes the whole server down.
    let mut pending = vec![(node, Rc::<str>::from(current_scope_key))];
    while let Some((node, scope)) = pending.pop() {
        let kind = node.kind();
        let mut next_scope = Rc::clone(&scope);

        let symbol_kind = match kind {
            "function_item"
            | "function_declaration"
            | "function_definition"
            | "method_definition" => Some(NodeKind::Function),
            "struct_item"
            | "enum_item"
            | "trait_item"
            | "class_declaration"
            | "class_definition"
            | "interface_declaration"
            | "type_alias_declaration" => Some(NodeKind::Type),
            _ => None,
        };

        if let Some(nk) = symbol_kind {
            if let Some(name_node) = node.child_by_field_name("name") {
                if let Ok(name) = name_node.utf8_text(src) {
                    let name = name.trim().to_string();
                    if !name.is_empty() {
                        let start_line = node.start_position().row + 1;
                        let end_line = node.end_position().row + 1;
                        let key = format!("sym:{rel_path}:{name}:{start_line}");
                        facts.symbols.push(KnowledgeNode {
                            id: Uuid::new_v4(),
                            key: key.clone(),
                            kind: nk,
                            name,
                            file_path: rel_path.to_string(),
                            start_line,
                            end_line,
                            language: lang.as_str().into(),
                            commit_sha: commit_sha.map(ToString::to_string),
                        });
                        next_scope = Rc::from(key);
                    }
                }
            }
        }

        if kind == "use_declaration"
            || kind == "import_statement"
            || kind == "import_from_statement"
            || (kind == "export_statement" && node.child_by_field_name("source").is_some())
        {
            if let Ok(text) = node.utf8_text(src) {
                facts
                    .imports
                    .push((text.to_string(), node.start_position().row + 1));
            }
        }

        if kind == "call_expression" || kind == "call" {
            if let Some(func_node) = node.child_by_field_name("function") {
                if let Ok(raw) = func_node.utf8_text(src) {
                    let callee = raw
                        .rsplit(['.', ':'])
                        .next()
                        .unwrap_or(raw)
                        .trim()
                        .to_string();
                    if !callee.is_empty() {
                        facts.calls.push((
                            next_scope.to_string(),
                            callee,
                            node.start_position().row + 1,
                        ));
                    }
                }
            }
        }

        // Reversed, so the nodes are still visited in the order of the source.
        let mut cursor = node.walk();
        let children: Vec<Node<'_>> = node.children(&mut cursor).collect();
        for child in children.into_iter().rev() {
            pending.push((child, Rc::clone(&next_scope)));
        }
    }
}

fn extract_sql_facts(rel_path: &str, source: &str, commit_sha: Option<&str>) -> ExtractedFacts {
    let mut symbols = Vec::new();
    let mut imports = Vec::new();
    for (idx, line) in source.lines().enumerate() {
        let trimmed = line.trim();
        let upper = trimmed.to_ascii_uppercase();
        if let Some(rest) = upper
            .strip_prefix("CREATE TABLE IF NOT EXISTS ")
            .or_else(|| upper.strip_prefix("CREATE TABLE "))
        {
            if let Some(raw_name) = rest.split([' ', '(']).next() {
                let name = raw_name.trim().to_ascii_lowercase();
                if !name.is_empty() {
                    symbols.push(KnowledgeNode {
                        id: Uuid::new_v4(),
                        key: format!("sym:{rel_path}:{name}:{}", idx + 1),
                        kind: NodeKind::Table,
                        name,
                        file_path: rel_path.to_string(),
                        start_line: idx + 1,
                        end_line: idx + 1,
                        language: "sql".into(),
                        commit_sha: commit_sha.map(ToString::to_string),
                    });
                }
            }
        }
        if upper.contains("REFERENCES ") {
            if let Some(after) = upper.split("REFERENCES ").nth(1) {
                if let Some(target) = after.split(['(', ' ']).next() {
                    imports.push((target.to_ascii_lowercase(), idx + 1));
                }
            }
        }
    }
    ExtractedFacts {
        symbols,
        calls: Vec::new(),
        imports,
    }
}

fn collect_source_files(
    root: &Path,
    dir: &Path,
    out: &mut Vec<String>,
) -> Result<(), KnowledgeError> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if name_str.starts_with('.')
            || matches!(
                name_str.as_ref(),
                "target" | "node_modules" | "dist" | "out" | "__pycache__"
            )
        {
            continue;
        }
        if path.is_dir() {
            collect_source_files(root, &path, out)?;
        } else if LanguageKind::from_path(&path).is_some() && !name_str.contains(".min.") {
            if let Ok(rel) = path.strip_prefix(root) {
                out.push(rel.to_string_lossy().replace('\\', "/"));
            }
        }
    }
    Ok(())
}

/// The commit the folder is on, when it is a git repository with one.
pub fn detect_git_head(root: &Path) -> Option<String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["rev-parse", "HEAD"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let sha = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if sha.is_empty() {
        None
    } else {
        Some(sha)
    }
}

pub fn temp_repo_path(tag: &str) -> PathBuf {
    std::env::temp_dir().join(format!("kepler-k12-{tag}-{}", std::process::id()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn indexes_rust_ts_js_python_and_sql_with_impact_and_cycles() {
        let root = temp_repo_path("multilang");
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("src")).expect("create src");

        fs::write(
            root.join("src/core.rs"),
            "pub fn compute_score(x: i32) -> i32 { x + 1 }\npub struct EngineState;\n",
        )
        .unwrap();
        fs::write(
            root.join("src/service.rs"),
            "use crate::core;\npub fn run_service() -> i32 { compute_score(41) }\n",
        )
        .unwrap();
        fs::write(
            root.join("src/client.ts"),
            "import { core } from './core';\nexport function renderView() { return helperFn(); }\nfunction helperFn() { return 1; }\n",
        )
        .unwrap();
        fs::write(
            root.join("src/legacy.js"),
            "export function legacyCall() { return renderView(); }\n",
        )
        .unwrap();
        fs::write(
            root.join("src/analyzer.py"),
            "def analyze_graph(node):\n    return compute_score(node)\n",
        )
        .unwrap();
        fs::write(
            root.join("src/schema.sql"),
            "CREATE TABLE runs (id UUID PRIMARY KEY);\n",
        )
        .unwrap();

        let kg = index_repository(&root).expect("index multi-lang repo");
        assert_eq!(kg.snapshot.files_indexed, 6);

        let explained = kg.explain_symbol("compute_score");
        assert_eq!(explained.definitions.len(), 1);
        assert!(explained.incoming.iter().any(|e| {
            e.relation == EdgeRelation::Calls && e.confidence_kind == ConfidenceKind::Extracted
        }));

        let impact = kg.impact_analysis(&["src/core.rs".to_string()]);
        assert!(impact
            .impacted_files
            .contains(&"src/service.rs".to_string()));
        assert!(impact
            .impacted_files
            .contains(&"src/analyzer.py".to_string()));

        // Verify SQL table node extracted
        let sql_hits = kg.query("runs");
        assert!(sql_hits.iter().any(|n| n.kind == NodeKind::Table));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_very_deep_syntax_tree_does_not_exhaust_the_stack() {
        let root = temp_repo_path("deep");
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("root");
        // One long expression parses into a tree as deep as it is long, like a minified bundle.
        let chain = "a+".repeat(100_000);
        fs::write(
            root.join("deep.js"),
            format!("function deep() {{ return {chain}1; }}\n"),
        )
        .expect("write");
        fs::write(root.join("vendor.min.js"), "function vendored(){}\n").expect("min");

        let kg = index_repository(&root).expect("index");
        let names: Vec<&str> = kg.snapshot.nodes.iter().map(|n| n.name.as_str()).collect();
        assert!(names.contains(&"deep"), "{names:?}");
        assert!(
            !names.contains(&"vendored"),
            "a minified file is not source"
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_use_of_a_workspace_crate_links_to_that_crates_lib_rs() {
        let root = temp_repo_path("crates");
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("a/src")).expect("a");
        fs::create_dir_all(root.join("b/src")).expect("b");
        fs::write(
            root.join("a/Cargo.toml"),
            "[package]\nname = \"crate-a\"\nversion = \"0.1.0\"\n",
        )
        .expect("manifest a");
        fs::write(
            root.join("b/Cargo.toml"),
            "[package]\nname = \"crate-b\"\nversion = \"0.1.0\"\n",
        )
        .expect("manifest b");
        fs::write(root.join("a/src/lib.rs"), "pub fn alpha() -> i32 { 1 }\n").expect("a lib");
        fs::write(
            root.join("b/src/lib.rs"),
            "use crate_a::alpha;\n\npub fn beta() -> i32 { alpha() }\n",
        )
        .expect("b lib");

        let kg = index_repository(&root).expect("index");
        let linked = kg.snapshot.edges.iter().any(|e| {
            e.relation == EdgeRelation::Imports
                && e.source_key == "file:b/src/lib.rs"
                && e.target_key == "file:a/src/lib.rs"
        });
        assert!(linked, "{:?}", kg.snapshot.edges);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn two_symbols_with_one_name_on_one_line_get_one_node() {
        let root = temp_repo_path("same-line");
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("root");
        fs::write(
            root.join("a.js"),
            "function dup() { return 1; } function dup() { return 2; }\n",
        )
        .expect("write");

        let kg = index_repository(&root).expect("index");
        let mut keys: Vec<&str> = kg.snapshot.nodes.iter().map(|n| n.key.as_str()).collect();
        let total = keys.len();
        keys.sort_unstable();
        keys.dedup();
        assert_eq!(keys.len(), total, "every node key is unique: {keys:?}");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_name_defined_everywhere_links_nothing_and_a_repeated_call_links_once() {
        let root = temp_repo_path("ambiguous");
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("root");
        for i in 0..6 {
            fs::write(
                root.join(format!("m{i}.py")),
                "def build():\n    return 1\n",
            )
            .expect("write");
        }
        fs::write(
            root.join("caller.py"),
            "def only():\n    return 1\n\ndef run():\n    build()\n    only()\n    only()\n",
        )
        .expect("write");

        let kg = index_repository(&root).expect("index");
        let calls: Vec<&str> = kg
            .snapshot
            .edges
            .iter()
            .filter(|e| e.relation == EdgeRelation::Calls)
            .map(|e| e.target_key.as_str())
            .collect();
        assert_eq!(calls.len(), 1, "{calls:?}");
        assert!(calls[0].contains(":only:"), "{calls:?}");

        let _ = fs::remove_dir_all(&root);
    }

    fn file_node(key: &str, file: &str) -> KnowledgeNode {
        KnowledgeNode {
            id: Uuid::new_v4(),
            key: key.into(),
            kind: NodeKind::Function,
            name: key.into(),
            file_path: file.into(),
            start_line: 1,
            end_line: 2,
            language: "rust".into(),
            commit_sha: None,
        }
    }

    fn link(from: &str, to: &str) -> KnowledgeEdge {
        KnowledgeEdge {
            id: Uuid::new_v4(),
            source_key: from.into(),
            target_key: to.into(),
            relation: EdgeRelation::Calls,
            confidence_kind: ConfidenceKind::Extracted,
            confidence_score: 1.0,
            evidence_file: "x.rs".into(),
            evidence_line: 1,
            computed_at: Utc::now(),
        }
    }

    #[test]
    fn ranking_puts_the_seeds_neighbours_first_and_leaves_unconnected_files_last() {
        // a -> b -> c is a chain, d is unrelated.
        let snapshot = KnowledgeGraphSnapshot {
            repository_root: "r".into(),
            commit_sha: None,
            indexed_at: Utc::now(),
            files_indexed: 4,
            nodes: vec![
                file_node("a", "a.rs"),
                file_node("b", "b.rs"),
                file_node("c", "c.rs"),
                file_node("d", "d.rs"),
            ],
            edges: vec![link("a", "b"), link("b", "c")],
        };
        let kg = KnowledgeGraph::from_snapshot(snapshot);

        let ranked = kg.rank_files(&["a.rs".to_string()], 10);
        let order: Vec<&str> = ranked.iter().map(|r| r.file_path.as_str()).collect();
        assert_eq!(
            order,
            vec!["b.rs", "c.rs", "d.rs"],
            "seed excluded: {ranked:?}"
        );
        assert!(
            ranked.windows(2).all(|pair| pair[0].score >= pair[1].score),
            "decreasing: {ranked:?}"
        );
        assert!(
            ranked[1].score > 0.0,
            "a file two links away still scores: {ranked:?}"
        );
        assert!(
            ranked[2].score == 0.0,
            "an unconnected file scores nothing: {ranked:?}"
        );

        // Without a known seed every file restarts equally; the connected middle file leads.
        let ranked = kg.rank_files(&["missing.rs".to_string()], 2);
        assert_eq!(ranked.len(), 2);
        assert_eq!(ranked[0].file_path, "b.rs", "{ranked:?}");
    }

    #[test]
    fn an_import_outweighs_a_call_between_the_same_files() {
        // a imports b and calls c once; with equal weights c would tie with b.
        let mut import = link("a", "b");
        import.relation = EdgeRelation::Imports;
        let snapshot = KnowledgeGraphSnapshot {
            repository_root: "r".into(),
            commit_sha: None,
            indexed_at: Utc::now(),
            files_indexed: 3,
            nodes: vec![
                file_node("a", "a.rs"),
                file_node("b", "b.rs"),
                file_node("c", "c.rs"),
            ],
            edges: vec![import, link("a", "c")],
        };
        let kg = KnowledgeGraph::from_snapshot(snapshot);
        let ranked = kg.rank_files(&["a.rs".to_string()], 5);
        assert_eq!(ranked[0].file_path, "b.rs", "{ranked:?}");
        assert!(ranked[0].score > ranked[1].score, "{ranked:?}");
    }

    #[test]
    fn ranking_an_empty_graph_returns_nothing() {
        let kg = KnowledgeGraph::from_snapshot(KnowledgeGraphSnapshot {
            repository_root: "r".into(),
            commit_sha: None,
            indexed_at: Utc::now(),
            files_indexed: 0,
            nodes: Vec::new(),
            edges: Vec::new(),
        });
        assert!(kg.rank_files(&["a.rs".to_string()], 5).is_empty());
    }

    #[test]
    fn detects_dependency_cycles_and_shortest_path() {
        let now = Utc::now();
        let n1 = KnowledgeNode {
            id: Uuid::new_v4(),
            key: "a".into(),
            kind: NodeKind::Function,
            name: "a".into(),
            file_path: "a.rs".into(),
            start_line: 1,
            end_line: 2,
            language: "rust".into(),
            commit_sha: None,
        };
        let n2 = KnowledgeNode {
            id: Uuid::new_v4(),
            key: "b".into(),
            kind: NodeKind::Function,
            name: "b".into(),
            file_path: "b.rs".into(),
            start_line: 1,
            end_line: 2,
            language: "rust".into(),
            commit_sha: None,
        };
        let e1 = KnowledgeEdge {
            id: Uuid::new_v4(),
            source_key: "a".into(),
            target_key: "b".into(),
            relation: EdgeRelation::Calls,
            confidence_kind: ConfidenceKind::Extracted,
            confidence_score: 1.0,
            evidence_file: "a.rs".into(),
            evidence_line: 1,
            computed_at: now,
        };
        let e2 = KnowledgeEdge {
            id: Uuid::new_v4(),
            source_key: "b".into(),
            target_key: "a".into(),
            relation: EdgeRelation::Calls,
            confidence_kind: ConfidenceKind::Inferred,
            confidence_score: 0.7,
            evidence_file: "b.rs".into(),
            evidence_line: 1,
            computed_at: now,
        };

        let kg = KnowledgeGraph::from_snapshot(KnowledgeGraphSnapshot {
            repository_root: "/tmp/cycle".into(),
            commit_sha: None,
            indexed_at: now,
            files_indexed: 2,
            nodes: vec![n1, n2],
            edges: vec![e1, e2],
        });

        let cycles = kg.detect_cycles();
        assert_eq!(cycles.len(), 1);
        assert_eq!(kg.find_path("a", "b"), Some(vec!["a".into(), "b".into()]));
    }
}
