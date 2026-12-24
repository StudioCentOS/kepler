//! Kepler control plane.
//!
//! The crate exposes the HTTP router, the OpenAPI document and the application
//! state. Binaries live in `src/bin`: `kepler-api` serves the API and
//! `export-openapi` writes the contract used by the web client.

pub mod account_erase;
pub mod account_export;
pub mod agent_copy;
pub mod agent_places;
pub mod agents;
pub mod api;
pub mod audit;
pub mod auth;
pub mod auth_delegated;
pub mod automations;
pub mod autonomous;
pub mod billing;
pub mod boards;
pub mod brain;
pub mod browse;
pub mod cloud;
pub mod code_map;
pub mod creative;
pub mod documents;
pub mod domain;
pub mod error;
pub mod evidence_stages;
pub mod github_app;
pub mod github_connector;
pub mod google_auth;
pub mod governance;
pub mod herdr;
pub mod inbox;
pub mod integrations;
mod kept;
pub mod knowledge;
pub mod library;
pub mod openapi;
pub mod orchestrator;
pub mod plugins;
mod processes;
pub mod production;
pub mod project_cards;
pub mod project_checks;
pub mod project_goals;
pub mod project_messages;
pub mod push;
pub mod questions;
pub mod realtime;
pub mod repositories;
pub mod research;
pub mod routines;
pub mod skills;
pub mod speech;
pub mod spending;
pub mod state;
pub mod store_core;
pub mod swarm;
pub mod swarm_boards;
pub mod teams;
pub mod teamswarm;
pub mod tool_outputs;
pub mod visual_workflows;
pub mod webhooks;
pub mod work_branch;
pub mod workflow;
pub mod workspace;
pub mod worktree_jobs;
