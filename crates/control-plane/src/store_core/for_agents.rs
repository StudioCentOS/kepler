//! The tool servers of an agent's profile, handed to the CLI that runs it.
//!
//! Only a server the owner chose for that agent, and switched on, gets here: an installed server is
//! not a permission. Its saved secret goes with it, so the agent can use what the server can.

use std::collections::BTreeMap;

use kepler_agent_adapters::{CLAUDE_CODE_RUNTIME, OPENCODE_RUNTIME};
use kepler_swarm_engine::runner::AgentLaunch;
use serde_json::{json, Map, Value};
use sqlx::PgPool;
use uuid::Uuid;

use crate::agents::AgentRegistration;

use super::{
    catalog::CURATED_MCP_CATALOG, connected::companion, mcp_secret,
    probes::parse_safe_stdio_command, secrets::unseal_secret, McpRow, PluginRow, MCP_COLUMNS,
    PLUGIN_COLUMNS,
};

/// OpenCode reads this variable over its own files, for one run only.
pub const OPENCODE_CONFIG: &str = "OPENCODE_CONFIG_CONTENT";

/// How the variables that hold the secrets of the servers of Claude Code begin.
const SECRET: &str = "KEPLER_MCP_SECRET_";

/// One server an agent may call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentServer {
    /// Apart from the servers the owner set up in the CLI: a name in common would mix the two.
    pub name: String,
    pub reach: Reach,
    secret: Option<(String, String)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reach {
    Command(Vec<String>),
    Address(String),
}

fn server(row: &McpRow) -> Option<AgentServer> {
    let (command, address) = (row.command.as_deref(), row.endpoint_url.as_deref());
    let reach = reach(&row.transport, command, address)?;
    let variable = row.secret_env_var.as_deref();
    Some(named(&row.slug, reach, variable, mcp_secret(row)))
}

fn reach(transport: &str, command: Option<&str>, address: Option<&str>) -> Option<Reach> {
    if transport == "stdio" {
        let parsed = parse_safe_stdio_command(command?).ok()?;
        return Some(Reach::Command(
            [vec![parsed.executable], parsed.args].concat(),
        ));
    }
    let address = address.filter(|url| !url.is_empty())?;
    Some(Reach::Address(address.to_string()))
}

fn named(slug: &str, reach: Reach, variable: Option<&str>, secret: Option<String>) -> AgentServer {
    let variable = variable.unwrap_or("MCP_API_KEY").to_string();
    AgentServer {
        name: format!("kepler-{slug}"),
        reach,
        secret: secret.map(|secret| (variable, secret)),
    }
}

/// The server a plugin works through when nobody installed that server by itself, as in a new
/// workspace. A plugin still waiting for its key brings nothing: the server would only fail.
fn from_the_catalogue(plugin: &PluginRow) -> Option<AgentServer> {
    let slug = companion(&plugin.slug, plugin.companion_mcp_slug.as_deref())?;
    let item = CURATED_MCP_CATALOG.iter().find(|item| item.slug == slug)?;
    let sealed = plugin.sealed_secret.as_deref();
    // The vault only: a key in the server's own environment was not given to this workspace.
    let secret = sealed.and_then(|sealed| unseal_secret(sealed, &format!("plugin:{}", plugin.id)));
    let secret = secret.filter(|plain| !plain.is_empty());
    if plugin.setup_required == Some(true) && secret.is_none() {
        return None;
    }
    let reach = reach(
        item.transport,
        item.default_command,
        item.default_endpoint_url,
    )?;
    Some(named(slug, reach, item.secret_env_var, secret))
}

/// The servers of the agent's profile that are switched on: the ones chosen by name, and the one each
/// chosen plugin works through. A database that does not answer leaves the agent without.
pub async fn load(
    pool: &PgPool,
    organization: Uuid,
    agent: Option<&AgentRegistration>,
) -> Vec<AgentServer> {
    let Some(agent) = agent else {
        return Vec::new();
    };
    let (servers, plugins) = (&agent.assigned_mcp_server_ids, &agent.assigned_plugin_ids);
    match chosen(pool, organization, servers, plugins).await {
        Ok(servers) => servers,
        Err(error) => {
            tracing::warn!(%error, "failed to read the tool servers of an agent");
            Vec::new()
        }
    }
}

/// The servers behind these ids of servers and of plugins. One switched off stays off, even when a
/// plugin works through it.
pub async fn chosen(
    pool: &PgPool,
    organization: Uuid,
    servers: &[String],
    plugins: &[String],
) -> sqlx::Result<Vec<AgentServer>> {
    if servers.is_empty() && plugins.is_empty() {
        return Ok(Vec::new());
    }
    let plugins: Vec<PluginRow> = sqlx::query_as(&format!(
        "SELECT {PLUGIN_COLUMNS} FROM store_plugins \
         WHERE organization_id = $1 AND enabled AND id = ANY($2) ORDER BY slug"
    ))
    .bind(organization)
    .bind(plugins)
    .fetch_all(pool)
    .await?;
    let behind = |plugin: &PluginRow| {
        companion(&plugin.slug, plugin.companion_mcp_slug.as_deref()).map(str::to_string)
    };
    let companions: Vec<String> = plugins.iter().filter_map(behind).collect();
    let installed: Vec<McpRow> = sqlx::query_as(&format!(
        "SELECT {MCP_COLUMNS} FROM store_mcp_servers \
         WHERE organization_id = $1 AND (id = ANY($2) OR slug = ANY($3)) ORDER BY slug"
    ))
    .bind(organization)
    .bind(servers)
    .bind(&companions)
    .fetch_all(pool)
    .await?;
    let on = installed.iter().filter(|row| row.enabled);
    let mut out: Vec<AgentServer> = on.filter_map(server).collect();
    for plugin in &plugins {
        let known = |slug: String| installed.iter().any(|row| row.slug == slug);
        if behind(plugin).is_some_and(known) {
            continue;
        }
        // Two plugins may share one server.
        let more = from_the_catalogue(plugin);
        out.extend(more.filter(|more| out.iter().all(|had| had.name != more.name)));
    }
    Ok(out)
}

/// The servers as Claude Code reads them. `secret` says how a secret is written there.
fn claude(servers: &[AgentServer], secret: impl Fn(usize, &str) -> String) -> Map<String, Value> {
    let entry = |(at, server): (usize, &AgentServer)| {
        let mut out = match &server.reach {
            Reach::Command(words) => json!({ "command": words[0], "args": words[1..] }),
            Reach::Address(url) => json!({ "type": "http", "url": url }),
        };
        if let Some((variable, plain)) = &server.secret {
            let written = secret(at, plain);
            match server.reach {
                Reach::Command(_) => out["env"] = json!({ variable.as_str(): written }),
                Reach::Address(_) => {
                    out["headers"] = json!({ "Authorization": format!("Bearer {written}") });
                }
            }
        }
        (server.name.clone(), out)
    };
    servers.iter().enumerate().map(entry).collect()
}

/// The servers as Claude Code reads them from a file that only the owner can open.
pub fn claude_file(servers: &[AgentServer]) -> Map<String, Value> {
    claude(servers, |_, plain| plain.to_string())
}

fn opencode(servers: &[AgentServer]) -> Value {
    let entry = |server: &AgentServer| {
        let mut out = match &server.reach {
            Reach::Command(words) => json!({ "type": "local", "command": words }),
            Reach::Address(url) => json!({ "type": "remote", "url": url }),
        };
        if let Some((variable, plain)) = &server.secret {
            match server.reach {
                Reach::Command(_) => out["environment"] = json!({ variable.as_str(): plain }),
                Reach::Address(_) => {
                    out["headers"] = json!({ "Authorization": format!("Bearer {plain}") });
                    out["oauth"] = json!(false);
                }
            }
        }
        // By default OpenCode keeps these tools behind a script the model has to write to find them, and
        // a small model reports that the server is not there. Chosen for this agent, they are in view.
        out["codemode"] = json!(false);
        (server.name.clone(), out)
    };
    let servers: BTreeMap<String, Value> = servers.iter().map(entry).collect();
    json!({ "mcp": { "servers": servers } })
}

/// Gives the servers to the CLI of a worker. Another CLI starts as before: Kepler does not know how
/// it takes them for one run. The arguments of a process are read by everyone on the computer, so a
/// secret goes in its environment.
pub fn equip(launch: &mut AgentLaunch, servers: &[AgentServer]) {
    if servers.is_empty() {
        return;
    }
    match launch.runtime.as_str() {
        OPENCODE_RUNTIME if !launch.env.contains_key(OPENCODE_CONFIG) => {
            let config = opencode(servers).to_string();
            launch.env.insert(OPENCODE_CONFIG.to_string(), config);
        }
        CLAUDE_CODE_RUNTIME => {
            let variable = |at: usize| format!("{SECRET}{at}");
            for (at, server) in servers.iter().enumerate() {
                if let Some((_, plain)) = &server.secret {
                    launch.env.insert(variable(at), plain.clone());
                }
            }
            let written = claude(servers, |at, _| format!("${{{}}}", variable(at)));
            let tools: Vec<String> = servers
                .iter()
                .map(|server| format!("mcp__{}", server.name))
                .collect();
            launch.base_args.extend([
                "--mcp-config".to_string(),
                json!({ "mcpServers": written }).to_string(),
                "--allowedTools".to_string(),
                tools.join(","),
            ]);
        }
        _ => {}
    }
}

/// Takes back what [`equip`] gave, for an agent that must not act.
pub fn unequip(launch: &mut AgentLaunch) {
    launch.env.remove(OPENCODE_CONFIG);
    launch.env.retain(|name, _| !name.starts_with(SECRET));
    if let Some(at) = launch
        .base_args
        .iter()
        .position(|word| word == "--mcp-config")
    {
        let end = (at + 4).min(launch.base_args.len());
        launch.base_args.drain(at..end);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn servers() -> Vec<AgentServer> {
        let words = ["npx", "-y", "a-server"].map(String::from).to_vec();
        vec![
            AgentServer {
                name: "kepler-notes".into(),
                reach: Reach::Command(words),
                secret: Some(("DSN".into(), "hidden-one".into())),
            },
            AgentServer {
                name: "kepler-cards".into(),
                reach: Reach::Address("https://tools.example.invalid/mcp".into()),
                secret: Some(("TOKEN".into(), "hidden-two".into())),
            },
        ]
    }

    fn launch(runtime: &str) -> AgentLaunch {
        AgentLaunch {
            runtime: runtime.into(),
            command: "cli".into(),
            base_args: Vec::new(),
            model: None,
            fallbacks: Vec::new(),
            timeout_secs: None,
            env: BTreeMap::new(),
        }
    }

    #[test]
    fn opencode_gets_the_servers_for_one_run() {
        let mut worker = launch(OPENCODE_RUNTIME);
        equip(&mut worker, &servers());
        assert!(worker.base_args.is_empty());
        let config: Value = serde_json::from_str(&worker.env[OPENCODE_CONFIG]).expect("json");
        let made = &config["mcp"]["servers"];
        let notes = json!({ "type": "local", "command": ["npx", "-y", "a-server"], "environment": { "DSN": "hidden-one" }, "codemode": false });
        assert_eq!(made["kepler-notes"], notes);
        assert_eq!(made["kepler-cards"]["type"], "remote");
        let header = &made["kepler-cards"]["headers"]["Authorization"];
        assert_eq!(header, "Bearer hidden-two");
    }

    #[test]
    fn claude_gets_them_with_no_secret_among_its_arguments() {
        let mut worker = launch(CLAUDE_CODE_RUNTIME);
        equip(&mut worker, &servers());
        let arguments = worker.base_args.join(" ");
        assert!(!arguments.contains("hidden"), "{arguments}");
        assert!(arguments.contains("${KEPLER_MCP_SECRET_0}"), "{arguments}");
        assert!(arguments.contains("Bearer ${KEPLER_MCP_SECRET_1}"));
        assert!(arguments.ends_with("--allowedTools mcp__kepler-notes,mcp__kepler-cards"));
        assert_eq!(worker.env["KEPLER_MCP_SECRET_1"], "hidden-two");
        assert_eq!(
            claude_file(&servers())["kepler-notes"]["env"]["DSN"],
            "hidden-one"
        );
    }

    #[test]
    fn another_cli_and_an_agent_without_servers_start_as_before() {
        let mut other = launch("aider");
        equip(&mut other, &servers());
        assert_eq!(other, launch("aider"));
        for runtime in [OPENCODE_RUNTIME, CLAUDE_CODE_RUNTIME] {
            let mut judge = launch(runtime);
            equip(&mut judge, &servers());
            unequip(&mut judge);
            assert_eq!(judge, launch(runtime));
        }
        let mut alone = launch(OPENCODE_RUNTIME);
        equip(&mut alone, &[]);
        assert_eq!(alone, launch(OPENCODE_RUNTIME));
    }
}
