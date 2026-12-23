//! `kepler-mcp`: an MCP server that drives Kepler through its API. One tool per operation of
//! `contracts/openapi.json`, signed with the session of the person who starts it. It speaks over
//! stdio and opens no port, unless it is started with `--http`.

pub mod catalog;
pub mod client;
pub mod http;
pub mod server;

pub use client::{AuthSource, Client, Config};
pub use server::Server;
