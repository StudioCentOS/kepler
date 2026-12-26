//! Swarm engine.
//!
//! Runs a dependency graph of coding agents in parallel. Every task gets its own Git worktree,
//! is executed through `kepler-agent-runtime`, is checked against the paths it owns, is verified
//! by a separate command, and is finally merged into an integration branch.

pub mod build_host;
pub mod cost;
mod countercheck;
pub mod engine;
mod fence;
pub mod output;
mod owner;
pub mod plan;
pub mod routing;
pub mod runner;
mod signs;
mod types;
pub mod worktree;

pub use build_host::{compiles_rust, is_destination, BuildHost};
pub use cost::{parse_usage, ModelPrice, PriceTable, Usage};
pub use countercheck::{is_code, only_parses};
pub use engine::{
    SwarmConfig, SwarmEngine, SwarmError, SwarmEvent, SwarmReport, TaskOutcome, TaskReport,
};
pub use output::{
    bounded_preview, output_handle_line, output_preview, OutputKind, OutputRecord, OutputSink,
    OutputSinkFuture, StoredOutput,
};
pub use plan::{PlanError, PlannedTask, SwarmPlan};
pub use runner::{AgentLaunch, Execution, StopReason};
pub use worktree::{
    bring_commit, copy_identity, is_task_copy_of, make_task_copy, prepare_worktree, Worktree,
    WorktreeError, WorktreeManager, WorktreeSetup,
};

#[cfg(test)]
pub(crate) mod testutil {
    use std::path::{Path, PathBuf};
    use std::process::Command;

    use uuid::Uuid;

    pub fn unique_dir(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("kepler-swarm-{label}-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    pub fn git_stdout(dir: &Path, args: &[&str]) -> String {
        let output = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args([
                "-c",
                "user.name=test",
                "-c",
                "user.email=test@example.invalid",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .output()
            .expect("run git");
        assert!(
            output.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).to_string()
    }

    pub fn init_repo() -> PathBuf {
        let dir = unique_dir("repo");
        git_stdout(&dir, &["init", "-q"]);
        std::fs::write(dir.join("README.md"), "seed\n").expect("write seed");
        git_stdout(&dir, &["add", "-A"]);
        git_stdout(&dir, &["commit", "-q", "-m", "seed"]);
        dir
    }
}
