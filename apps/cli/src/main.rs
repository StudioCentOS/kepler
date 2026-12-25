mod history;
mod remote;

use std::collections::BTreeMap;
use std::path::PathBuf;

use anyhow::{bail, Result};
use kepler_agent_adapters::InvocationRequest;
use kepler_agent_discovery::{discover_agents, AdapterTier, DiscoveryStatus};
use kepler_agent_runtime::{
    AgentRuntimeManager, AgentSessionStatus, ExecutionPolicy, SpawnAgentRequest,
};
use kepler_terminal_engine::TerminalMode;

#[tokio::main]
async fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [cmd, ..] if remote::is_remote(cmd) => remote::run(&args).await,
        [cmd, sub, rest @ ..] if cmd == "agents" && sub == "discover" => run_discover(rest).await,
        [cmd, sub, rest @ ..] if cmd == "agents" && sub == "run" => run_agent(rest).await,
        [cmd, rest @ ..] if cmd == "history" => history::run(rest),
        _ => {
            print_usage();
            Ok(())
        }
    }
}

fn print_usage() {
    println!(
        "kepler CLI\n\n\
         Usage:\n\
         \tkepler agents discover [--json] [--extra <bin>...]\n\
         \tkepler agents run --runtime <id> --command <bin> --prompt <text> [--cwd <dir>] [--pty]\n\n{}\n\n{}",
        remote::USAGE,
        history::USAGE
    );
}

async fn run_discover(args: &[String]) -> Result<()> {
    let mut json_mode = false;
    let mut extra = Vec::new();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--json" => json_mode = true,
            "--extra" => {
                if let Some(val) = args.get(i + 1) {
                    extra.push(val.clone());
                    i += 1;
                }
            }
            other => bail!("unknown flag: {other}"),
        }
        i += 1;
    }

    if !json_mode {
        println!("Scanning executable paths...");
    }

    let report = discover_agents(&extra).await;
    if json_mode {
        println!("{}", serde_json::to_string_pretty(&report)?);
        return Ok(());
    }

    for agent in &report.agents {
        let ver = agent.version.as_deref().unwrap_or("unprobed");
        let status = match agent.status {
            DiscoveryStatus::Verified => "verified",
            DiscoveryStatus::DetectedUnprobed => "detected",
            DiscoveryStatus::ProbeFailed => "probe-failed",
        };
        let tier = match agent.adapter_tier {
            AdapterTier::Protocol => "protocol",
            AdapterTier::Native => "native",
            AdapterTier::Generic => "generic",
        };
        println!(
            "[FOUND] {:<14} {} ({}, {}, {})",
            agent.binary_name,
            agent.executable_path.display(),
            tier,
            status,
            ver
        );
    }

    println!(
        "{} executables discovered. {} integrations verified. {} generic CLI adapters.",
        report.summary.executables_found,
        report.summary.verified_integrations,
        report.summary.generic_adapters
    );

    Ok(())
}

async fn run_agent(args: &[String]) -> Result<()> {
    let mut runtime = String::from("generic_cli");
    let mut command = String::new();
    let mut prompt = String::new();
    let mut cwd: Option<PathBuf> = None;
    let mut use_pty = false;
    let mut base_args = Vec::new();

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--runtime" => {
                command_arg(args, &mut i, &mut runtime)?;
            }
            "--command" => {
                command_arg(args, &mut i, &mut command)?;
            }
            "--prompt" => {
                command_arg(args, &mut i, &mut prompt)?;
            }
            "--cwd" => {
                let mut val = String::new();
                command_arg(args, &mut i, &mut val)?;
                cwd = Some(PathBuf::from(val));
            }
            "--arg" => {
                let mut val = String::new();
                command_arg(args, &mut i, &mut val)?;
                base_args.push(val);
            }
            "--pty" => use_pty = true,
            other => bail!("unknown flag: {other}"),
        }
        i += 1;
    }

    if command.is_empty() {
        bail!("--command is required");
    }

    let manager = AgentRuntimeManager::new();
    let snap = manager
        .spawn(SpawnAgentRequest {
            runtime,
            invocation: InvocationRequest {
                command,
                base_args,
                env: BTreeMap::new(),
                allowed_tools: vec![],
                disallowed_tools: vec![],
                model: None,
                prompt,
                working_directory: cwd.as_ref().map(|p| p.display().to_string()),
            },
            policy: ExecutionPolicy {
                working_directory: cwd,
                inherit_env: true,
                sanitize_secrets: true,
                timeout_secs: Some(600),
                terminal_mode: if use_pty {
                    TerminalMode::default()
                } else {
                    TerminalMode::Pipe
                },
                // `kepler agents run --prompt` is a one-shot command: it must not wait for stdin.
                close_stdin: true,
                // The person who typed the command is in front of it.
                fence: Vec::new(),
            },
        })
        .await?;

    let mut rx = manager.stream_output(snap.id).await?;
    loop {
        if let Ok(event) = rx.try_recv() {
            if let Some(chunk) = event.chunk {
                print!("{}", chunk.data);
            }
        }
        let observed = manager.observe(snap.id).await?;
        if observed.status != AgentSessionStatus::Running {
            while let Ok(event) = rx.try_recv() {
                if let Some(chunk) = event.chunk {
                    print!("{}", chunk.data);
                }
            }
            if observed.status != AgentSessionStatus::Completed {
                std::process::exit(observed.exit_code.unwrap_or(1));
            }
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }

    Ok(())
}

fn command_arg(args: &[String], index: &mut usize, target: &mut String) -> Result<()> {
    let Some(val) = args.get(*index + 1) else {
        bail!("missing value for {}", args[*index]);
    };
    *target = val.clone();
    *index += 1;
    Ok(())
}
