//! The processes of this machine, read once: what runs below a shell or a CLI, so a terminal with a
//! program in it is never taken for an idle one, and a stopped answer leaves nothing behind.

use std::collections::HashSet;

struct Process {
    pid: u32,
    parent: u32,
    name: String,
}

/// One reading of the process table. Empty where the system cannot be read.
pub struct Processes(Option<Vec<Process>>);

/// The agents people start by hand in a terminal, by the name of their program.
const AGENTS: &[&str] = &[
    "claude",
    "codex",
    "opencode",
    "gemini",
    "agy",
    "aider",
    "goose",
    "amp",
    "crush",
    "copilot",
    "cursor-agent",
    "qwen",
    "kimi",
];
const SHELLS: &[&str] = &["bash", "sh", "dash", "ash", "busybox"];

/// Whether a program is one of those agents.
pub fn is_agent(program: &str) -> bool {
    AGENTS.contains(&program)
}

impl Processes {
    pub fn read() -> Self {
        Self(read_table())
    }

    /// Everything below `root`, children first. `None` where the system cannot be read.
    fn below(&self, root: u32) -> Option<Vec<u32>> {
        let table = self.0.as_ref()?;
        let mut seen = HashSet::from([root]);
        let mut found = Vec::new();
        let mut parents = vec![root];
        while let Some(parent) = parents.pop() {
            for process in table.iter().filter(|process| process.parent == parent) {
                if seen.insert(process.pid) {
                    found.push(process.pid);
                    parents.push(process.pid);
                }
            }
        }
        Some(found)
    }

    /// The agent running in the shell `pid`, when there is one.
    pub fn agent_in(&self, pid: u32) -> Option<&'static str> {
        let table = self.0.as_ref()?;
        let mut candidates = self.below(pid)?;
        candidates.push(pid);
        table
            .iter()
            .filter(|process| candidates.contains(&process.pid))
            .find_map(|process| {
                // An agent written in a script language shows its interpreter as its name.
                let command = std::fs::read(format!("/proc/{}/cmdline", process.pid));
                let command = String::from_utf8_lossy(&command.unwrap_or_default()).into_owned();
                let names = command
                    .split('\0')
                    .take(2)
                    .filter_map(|word| word.rsplit('/').next())
                    .chain([process.name.as_str()])
                    .collect::<Vec<_>>();
                AGENTS.iter().find(|agent| names.contains(agent)).copied()
            })
    }

    /// The name of what runs in the shell `pid`: the agent if there is one, else the first program.
    pub fn program_in(&self, pid: u32) -> Option<String> {
        if let Some(agent) = self.agent_in(pid) {
            return Some(agent.to_string());
        }
        let below = self.below(pid)?;
        let table = self.0.as_ref()?;
        table
            .iter()
            .filter(|process| below.contains(&process.pid))
            .find(|process| !SHELLS.contains(&process.name.as_str()))
            .map(|process| process.name.clone())
    }

    /// Whether the shell `pid` has a program in it, in the foreground or not, or was replaced by one.
    /// Where the system cannot be read the answer is yes: nothing is ended on a guess.
    pub fn shell_is_busy(&self, pid: u32) -> bool {
        let Some(table) = &self.0 else { return true };
        let replaced = table
            .iter()
            .find(|process| process.pid == pid)
            .is_some_and(|process| !SHELLS.contains(&process.name.as_str()));
        replaced || self.below(pid).is_none_or(|programs| !programs.is_empty())
    }
}

/// A CLI started for one answer. Dropped before `release`, it ends the CLI and everything the CLI
/// started: a command left running would go on after its answer was stopped.
pub struct ProcessTree(Option<u32>);

impl ProcessTree {
    pub fn new(pid: Option<u32>) -> Self {
        Self(pid)
    }

    /// The program ended by itself: what it chose to leave running stays.
    pub fn release(&mut self) {
        self.0 = None;
    }
}

impl Drop for ProcessTree {
    fn drop(&mut self) {
        let Some(root) = self.0 else { return };
        let mut pids = vec![root];
        pids.extend(Processes::read().below(root).unwrap_or_default());
        kill(&pids);
    }
}

/// Through the shell's own `kill`: a slim image has no such program.
#[cfg(unix)]
fn kill(pids: &[u32]) {
    let _ = std::process::Command::new("/bin/sh")
        .args(["-c", "kill -9 \"$@\" 2>/dev/null", "sh"])
        .args(pids.iter().map(u32::to_string))
        .status();
}

#[cfg(not(unix))]
fn kill(_pids: &[u32]) {}

#[cfg(target_os = "linux")]
fn read_table() -> Option<Vec<Process>> {
    let entries = std::fs::read_dir("/proc").ok()?;
    Some(
        entries
            .flatten()
            .filter_map(|entry| {
                let pid = entry.file_name().to_str()?.parse().ok()?;
                parse_stat(
                    pid,
                    &std::fs::read_to_string(entry.path().join("stat")).ok()?,
                )
            })
            .collect(),
    )
}

/// `pid (name) state parent …`; the name may hold spaces and parentheses. A zombie does no work.
#[cfg(target_os = "linux")]
fn parse_stat(pid: u32, stat: &str) -> Option<Process> {
    let (head, tail) = stat.rsplit_once(')')?;
    let mut fields = tail.split_whitespace();
    if fields.next()? == "Z" {
        return None;
    }
    Some(Process {
        pid,
        parent: fields.next()?.parse().ok()?,
        name: head.split_once('(')?.1.to_string(),
    })
}

#[cfg(all(unix, not(target_os = "linux")))]
fn read_table() -> Option<Vec<Process>> {
    let output = std::process::Command::new("ps")
        .args(["-A", "-o", "pid=,ppid=,comm="])
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    Some(
        text.lines()
            .filter_map(|line| {
                let mut fields = line.split_whitespace();
                Some(Process {
                    pid: fields.next()?.parse().ok()?,
                    parent: fields.next()?.parse().ok()?,
                    name: fields
                        .next()?
                        .rsplit('/')
                        .next()?
                        .trim_start_matches('-')
                        .to_string(),
                })
            })
            .collect(),
    )
}

#[cfg(not(unix))]
fn read_table() -> Option<Vec<Process>> {
    None
}

/// Memory a new program can take without swapping, in MiB. `None` where the system does not say.
pub fn available_memory_mib() -> Option<u64> {
    let info = std::fs::read_to_string("/proc/meminfo").ok()?;
    let line = info
        .lines()
        .find_map(|line| line.strip_prefix("MemAvailable:"))?;
    let kib: u64 = line.trim().strip_suffix("kB")?.trim().parse().ok()?;
    Some(kib / 1024)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn a_shell_is_busy_only_while_a_program_runs_in_it() {
        let spawn = |script: &str| {
            std::process::Command::new("/bin/sh")
                .args(["-c", script])
                .stdin(std::process::Stdio::piped())
                .spawn()
                .expect("shell")
        };
        // `read` waits inside the shell; `sleep` is a program below it.
        let mut idle = spawn("read line");
        let mut busy = spawn("sleep 30; true");
        std::thread::sleep(std::time::Duration::from_millis(500));
        let table = Processes::read();
        let (idle_is_busy, busy_is_busy) = (
            table.shell_is_busy(idle.id()),
            table.shell_is_busy(busy.id()),
        );
        let below = table.below(busy.id()).unwrap_or_default();
        for child in [&mut idle, &mut busy] {
            drop(ProcessTree::new(Some(child.id())));
            let _ = child.wait();
        }
        assert!(!idle_is_busy);
        assert!(busy_is_busy);
        // The whole tree ended, not only the shell.
        assert!(!below.is_empty());
        std::thread::sleep(std::time::Duration::from_millis(200));
        let after = Processes::read().0.expect("process table");
        assert!(!after.iter().any(|process| below.contains(&process.pid)));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn an_agent_in_a_shell_is_told_from_an_ordinary_command() {
        let folder = std::env::temp_dir().join(format!("kepler-agent-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&folder).expect("folder");
        // A script named like the agent, as the ones that run on an interpreter.
        std::fs::write(folder.join("gemini"), "sleep 30; true").expect("script");
        let shell = |script: String| {
            std::process::Command::new("/bin/sh")
                .args(["-c", &script])
                .spawn()
                .expect("shell")
        };
        let mut agent = shell(format!("/bin/sh {}/gemini; true", folder.display()));
        let mut plain = shell("sleep 30; true".into());
        std::thread::sleep(std::time::Duration::from_millis(500));
        let table = Processes::read();
        let found = (table.agent_in(agent.id()), table.agent_in(plain.id()));
        let names = (table.program_in(agent.id()), table.program_in(plain.id()));
        for child in [&mut agent, &mut plain] {
            drop(ProcessTree::new(Some(child.id())));
            let _ = child.wait();
        }
        let _ = std::fs::remove_dir_all(&folder);
        assert_eq!(found, (Some("gemini"), None));
        assert_eq!(names, (Some("gemini".into()), Some("sleep".into())));
    }

    #[test]
    fn an_unreadable_system_counts_as_busy() {
        assert!(Processes(None).shell_is_busy(1));
    }
}
