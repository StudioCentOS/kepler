//! Reads JSON-RPC messages, one per line, from stdin and writes the answers to stdout, or serves them
//! over HTTP with `--http`. Logs go to stderr and name the method, path and status only.

use std::sync::Arc;

use anyhow::Context;
use kepler_mcp::{http, Client, Config, Server};
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::mpsc;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    if std::env::args().any(|a| a == "--help" || a == "-h") {
        println!("{}", include_str!("../README.md"));
        return Ok(());
    }
    let config = Config::from_env()?;
    eprintln!("kepler-mcp: API {} with {:?}", config.base_url, config.auth);
    let server = Server::new(Client::new(config)?)?;
    if std::env::args().any(|a| a == "--list") {
        for tool in server.tools() {
            println!("{}", tool.name);
        }
        return Ok(());
    }
    let mut args = std::env::args().skip_while(|a| a != "--http");
    if args.next().is_some() {
        let address = http::check_address(&args.next().context("--http wants an address")?)?;
        let token = std::env::var("KEPLER_MCP_HTTP_TOKEN")
            .context("--http needs KEPLER_MCP_HTTP_TOKEN in the environment")?;
        let router = http::router(server, token)?;
        let listener = tokio::net::TcpListener::bind(address).await?;
        eprintln!("kepler-mcp: listening on http://{address}/mcp");
        axum::serve(listener, router).await?;
        return Ok(());
    }

    let server = Arc::new(server);
    let (tx, mut rx) = mpsc::unbounded_channel::<Value>();
    let writer = tokio::spawn(async move {
        let mut stdout = tokio::io::stdout();
        while let Some(message) = rx.recv().await {
            let mut line = message.to_string();
            line.push('\n');
            if stdout.write_all(line.as_bytes()).await.is_err() || stdout.flush().await.is_err() {
                break;
            }
        }
    });

    let mut lines = BufReader::new(tokio::io::stdin()).lines();
    while let Some(line) = lines.next_line().await? {
        if line.trim().is_empty() {
            continue;
        }
        let message: Value = match serde_json::from_str(&line) {
            Ok(message) => message,
            Err(_) => {
                let _ = tx.send(json!({"jsonrpc": "2.0", "id": null,
                    "error": {"code": -32700, "message": "parse error"}}));
                continue;
            }
        };
        let server = Arc::clone(&server);
        let tx = tx.clone();
        tokio::spawn(async move {
            if let Some(answer) = server.handle(message).await {
                let _ = tx.send(answer);
            }
        });
    }
    drop(tx);
    let _ = writer.await;
    Ok(())
}
