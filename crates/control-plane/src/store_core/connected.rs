//! Which plugins do something. A plugin works when it brings a tool server the agents can call, or
//! when Kepler runs its check on a file, or when it is a part of Kepler (`plugins.rs`); anything else is a card with a promise on it. Those stay in
//! the Market, in a group of their own, and cannot be installed until something is behind them.

use super::catalog::{
    CuratedPluginCatalogItem, CURATED_MCP_CATALOG, CURATED_OFFICIAL_SKILLS_CATALOG,
    CURATED_PLUGIN_CATALOG, WORKSPACE_GATE_PLUGIN_SLUGS,
};

/// An extension of an editor: the agents have no editor to load it in.
pub const OPEN_VSX: &str =
    "Missing: a way to run editor extensions. Agents work in a terminal, where this one never loads.";

const BY_NAME_ONLY: &str =
    "Missing: a tool server. Kepler knows only its name, so an agent gains nothing from it.";

/// What each plugin of the catalogue still lacks.
const MISSING: &[(&str, &str)] = &[
    (
        "swarm",
        "Nothing to connect: Kepler already runs several agents at once without it.",
    ),
    (
        "aaa-ui-studio",
        "Missing: its text. The design rules it speaks of are not in Kepler as a skill.",
    ),
    (
        "elephant-goldfish-model",
        "Missing: a program. Memory across long work is a description here.",
    ),
    (
        "gemini-api",
        "Missing: the pack. Google's skills for Gemini are in the Skills group, one by one.",
    ),
    (
        "google-health-developer",
        "Missing: a server. The publisher offers documents, not tools.",
    ),
    (
        "mobbin",
        "Missing: the link to Mobbin's server, which asks for an account there.",
    ),
    (
        "modern-web-guidance",
        "Missing: the pack. Its skill is in the Skills group, from Google.",
    ),
    (
        "sql-schema-inspector",
        "Missing: the check. Reading a database works through the DBHub server.",
    ),
    (
        "openapi-rest-explorer",
        "Missing: the check of routes and schemas it describes.",
    ),
    (
        "docker-compose-companion",
        "Missing: the check of Dockerfiles and compose files it describes.",
    ),
    (
        "rust-analyzer-bridge",
        "Missing: a language server for the agents. They run cargo by themselves.",
    ),
    (
        "claude-code-mcp",
        "Nothing to connect: Claude Code already works in Kepler without it.",
    ),
    (
        "anthropic-skills-pack",
        "Missing: the pack. Its skills are in the Skills group, one by one.",
    ),
    (
        "openai-codex-agent",
        "Nothing to connect: Codex already works in Kepler without it.",
    ),
    (
        "openai-agents-sdk",
        "Missing: a program. It is a library for writing agents, not a tool for them.",
    ),
    (
        "openai-skills-pack",
        "Missing: the pack. Its skills are in the Skills group, one by one.",
    ),
    (
        "mcp-apps-sep1865",
        "Missing: a server. It is a standard, and Kepler does not draw its cards yet.",
    ),
];

/// The tool server a plugin works through. One installed before the catalogue named its server has none
/// written on it, so the catalogue is asked too.
pub fn companion<'a>(slug: &str, written: Option<&'a str>) -> Option<&'a str> {
    let item = || CURATED_PLUGIN_CATALOG.iter().find(|item| item.slug == slug);
    written.or_else(|| item().and_then(|item| item.companion_mcp_slug))
}

/// Why a plugin gives nothing to the agents, or `None` when it works.
pub fn what_is_missing(slug: &str, companion: Option<&str>, source: &str) -> Option<String> {
    let has_server = self::companion(slug, companion)
        .is_some_and(|slug| CURATED_MCP_CATALOG.iter().any(|server| server.slug == slug));
    if source == "open_vsx" {
        return Some(OPEN_VSX.to_string());
    }
    if has_server || WORKSPACE_GATE_PLUGIN_SLUGS.contains(&slug) || crate::plugins::is_own(slug) {
        return None;
    }
    let known = MISSING.iter().find(|(name, _)| *name == slug);
    Some(known.map_or(BY_NAME_ONLY, |(_, reason)| reason).to_string())
}

pub fn missing_in(item: &CuratedPluginCatalogItem) -> Option<String> {
    what_is_missing(item.slug, item.companion_mcp_slug, "")
}

/// The names of what the chat may install: Kepler's own catalogue, without what does nothing.
pub fn installable() -> Vec<&'static str> {
    let plugins = CURATED_PLUGIN_CATALOG
        .iter()
        .filter(|item| missing_in(item).is_none());
    let mut names: Vec<&str> = plugins.map(|item| item.name).collect();
    names.extend(CURATED_MCP_CATALOG.iter().map(|item| item.name));
    names.extend(CURATED_OFFICIAL_SKILLS_CATALOG.iter().map(|item| item.name));
    // A name held by two of them names neither: the page is the place to choose.
    let all = names.clone();
    names.retain(|name| all.iter().filter(|other| *other == name).count() == 1);
    names
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_reason_belongs_to_a_plugin_that_does_nothing() {
        for (slug, reason) in MISSING {
            let item = CURATED_PLUGIN_CATALOG
                .iter()
                .find(|item| item.slug == *slug);
            let item = item.unwrap_or_else(|| panic!("{slug} is not in the catalogue"));
            assert_eq!(
                missing_in(item).as_deref(),
                Some(*reason),
                "{slug} works now"
            );
        }
        let silent = CURATED_PLUGIN_CATALOG
            .iter()
            .filter(|item| missing_in(item).as_deref() == Some(BY_NAME_ONLY));
        assert_eq!(silent.map(|item| item.slug).collect::<Vec<_>>(), [""; 0]);
    }
}
