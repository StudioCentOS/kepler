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

use super::{mcp_secret, probes::parse_safe_stdio_command, McpRow, MCP_COLUMNS};

/// OpenCode reads this variable over its own files, for one run only.
const OPENCODE_CONFIG: &str = "OPENCODE_CONFIG_CONTENT";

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
    let reach = if row.transport == "stdio" {
        let parsed = parse_safe_stdio_command(row.command.as_deref()?).ok()?;
        Reach::Command([vec![parsed.executable], parsed.args].concat())
    } else {
        Reach::Address(row.endpoint_url.clone().filter(|url| !url.is_empty())?)
    };
    let variable = row.secret_env_var.clone();
    let variable = variable.unwrap_or_else(|| "MCP_API_KEY".to_string());
    Some(AgentServer {
        name: format!("kepler-{}", row.slug),
        reach,
        secret: mcp_secret(row).map(|secret| (variable, secret)),
    })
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
    let (chosen, plugins) = (&agent.assigned_mcp_server_ids, &agent.assigned_plugin_ids);
    if chosen.is_empty() && plugins.is_empty() {
        return Vec::new();
    }
    let rows: Result<Vec<McpRow>, _> = sqlx::query_as(&format!(
        "SELECT {MCP_COLUMNS} FROM store_mcp_servers \
         WHERE organization_id = $1 AND enabled AND (id = ANY($2) OR slug IN ( \
             SELECT companion_mcp_slug FROM store_plugins \
             WHERE organization_id = $1 AND enabled AND id = ANY($3))) ORDER BY slug"
    ))
    .bind(organization)
    .bind(chosen)
    .bind(plugins)
    .fetch_all(pool)
    .await;
    match rows {
        Ok(rows) => rows.iter().filter_map(server).collect(),
        Err(error) => {
            tracing::warn!(%error, "failed to read the tool servers of an agent");
            Vec::new()
        }
    }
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
            let variable = |at: usize| format!("KEPLER_MCP_SECRET_{at}");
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
        let notes = json!({ "type": "local", "command": ["npx", "-y", "a-server"], "environment": { "DSN": "hidden-one" } });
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
        let mut alone = launch(OPENCODE_RUNTIME);
        equip(&mut alone, &[]);
        assert_eq!(alone, launch(OPENCODE_RUNTIME));
    }
}
