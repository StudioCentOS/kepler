//! Each agent in its own systemd unit with a memory limit: one that grows too much ends alone, and
//! neither Kepler nor the other agents go with it. Where a user's systemd is not there (a container,
//! another system) programs start as before.

use std::io;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// The memory one agent may use when `KEPLER_AGENT_MEMORY_MAX` does not say. `off` turns units off.
const MEMORY_MAX: &str = "4G";

/// Stands in for the Rust compiler of an agent that must not compile. Cargo reads `RUSTC` from the
/// environment, so it stops wherever cargo is found, while `cargo fmt` still works.
const NO_COMPILER: &str = "#!/bin/sh
echo 'This computer does not compile Rust. Do not try again: finish, and Kepler runs the check of your work where Rust is compiled.' >&2
exit 1
";

/// Writes [`NO_COMPILER`] in `folder` and returns its path. It is written aside and moved, because two
/// agents ask for it together.
pub fn no_compiler(folder: &Path) -> io::Result<PathBuf> {
    let place = folder.join("no-rustc");
    if std::fs::read_to_string(&place).ok().as_deref() != Some(NO_COMPILER) {
        let me = std::thread::current().id();
        let aside = folder.join(format!("no-rustc-{}-{me:?}", std::process::id()));
        std::fs::write(&aside, NO_COMPILER)?;
        std::fs::set_permissions(&aside, std::fs::Permissions::from_mode(0o755))?;
        std::fs::rename(&aside, &place)?;
    }
    Ok(place)
}

/// `KEPLER_COMPILE_HERE=off`: nothing Kepler starts compiles Rust on this computer, in any project.
/// The program gets the stand-in, or a path where nothing is when it could not be written.
fn without_compiler(program: String, args: Vec<String>, state: &Path) -> (String, Vec<String>) {
    let folder = state.join("kepler");
    let made = std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&folder)
        .and_then(|()| no_compiler(&folder));
    let compiler = made.unwrap_or_else(|_| folder.join("no-rustc"));
    let compiler = format!("RUSTC={}", compiler.display());
    let args = [compiler, program].into_iter().chain(args).collect();
    ("env".to_string(), args)
}

/// Where Kepler keeps what it writes for itself.
fn state_folder() -> PathBuf {
    let set = |name: &str| std::env::var_os(name).filter(|value| !value.is_empty());
    set("XDG_STATE_HOME")
        .map(PathBuf::from)
        .or_else(|| set("HOME").map(|home| PathBuf::from(home).join(".local/state")))
        .unwrap_or_else(std::env::temp_dir)
}

/// `systemd-run` replaces itself with the program, so the process id and the pipes stay the same. It
/// would also rewrite every `$` of the arguments, and a prompt has them: `--expand-environment=no`.
fn unit_args(memory: &str, server: Option<&str>) -> Vec<String> {
    let mut args = [
        "--user",
        "--scope",
        "--quiet",
        "--collect",
        "--expand-environment=no",
        &format!("--property=MemoryMax={memory}"),
        "--property=MemorySwapMax=512M",
        // Under load the desktop and the server go first: 100 is what everything else has.
        "--property=CPUWeight=20",
        "--property=IOWeight=20",
    ]
    .map(str::to_string)
    .to_vec();
    args.extend(server.map(|unit| format!("--property=BindsTo={unit}")));
    args.push("--".to_string());
    args
}

/// The unit of the same user's systemd this server runs in, from its `/proc/self/cgroup`. The units of
/// the agents end with it: outside its own unit, an agent would go on alone after the server stops.
fn server_unit(cgroup: &str) -> Option<&str> {
    let (_, inside) = cgroup.trim().split_once("/user@")?;
    inside
        .split('/')
        .skip(1)
        .filter(|part| part.ends_with(".service") || part.ends_with(".scope"))
        .reduce(|_, inner| inner)
}

/// The arguments that open a unit here, tried once with a program that does nothing.
fn unit() -> Option<&'static Vec<String>> {
    static UNIT: OnceLock<Option<Vec<String>>> = OnceLock::new();
    UNIT.get_or_init(|| {
        let memory = std::env::var("KEPLER_AGENT_MEMORY_MAX").unwrap_or_default();
        let memory = match memory.trim() {
            "" => MEMORY_MAX,
            "off" => return None,
            memory => memory,
        };
        let cgroup = std::fs::read_to_string("/proc/self/cgroup").unwrap_or_default();
        let args = unit_args(memory, server_unit(&cgroup));
        let works = cfg!(target_os = "linux")
            && std::process::Command::new("systemd-run")
                .args(&args)
                .arg("true")
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .is_ok_and(|status| status.success());
        works.then_some(args)
    })
    .as_ref()
}

/// The command that runs `program` in a unit of its own, or the same command where units are not
/// available. Where this computer must not compile, the program finds no Rust compiler. The program must see `XDG_RUNTIME_DIR`: `runtime_dir` gives it.
pub fn in_unit(program: String, args: Vec<String>) -> (String, Vec<String>) {
    // A program that is not there must fail by its own name, not inside a unit.
    let found = std::env::var_os("PATH").is_some_and(|path| {
        std::env::split_paths(&path).any(|folder| folder.join(&program).is_file())
    });
    let off = std::env::var("KEPLER_COMPILE_HERE").as_deref() == Ok("off");
    let (program, args) = if off && (found || Path::new(&program).is_file()) {
        without_compiler(program, args, &state_folder())
    } else {
        (program, args)
    };
    match unit().filter(|_| found) {
        Some(unit) => wrap(unit, program, args),
        None => (program, args),
    }
}

fn wrap(unit: &[String], program: String, args: Vec<String>) -> (String, Vec<String>) {
    let args = unit.iter().cloned().chain([program]).chain(args).collect();
    ("systemd-run".to_string(), args)
}

/// Where the user's systemd listens, for a program started with a reduced environment.
pub fn runtime_dir() -> Option<(String, String)> {
    let name = "XDG_RUNTIME_DIR";
    std::env::var(name)
        .ok()
        .map(|value| (name.to_string(), value))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_program_and_its_arguments_reach_the_unit_untouched() {
        let prompt = "it costs $5, ${HOME} and 100%";
        let (program, args) = wrap(&unit_args("2G", None), "claude".into(), vec![prompt.into()]);
        assert_eq!(program, "systemd-run");
        assert!(args.contains(&"--property=MemoryMax=2G".to_string()));
        assert!(args.contains(&"--expand-environment=no".to_string()));
        assert_eq!(args[args.len() - 3..], ["--", "claude", prompt]);
    }

    #[test]
    fn a_program_that_must_not_compile_finds_no_compiler() {
        let state = std::env::temp_dir().join(format!("kepler-no-rustc-{}", std::process::id()));
        let ask = "test \"$1\" = \"it costs \\$5\" && \"$RUSTC\" --version";
        let args = ["-c", ask, "sh", "it costs $5"].map(str::to_string);
        let (program, args) = without_compiler("sh".into(), args.to_vec(), &state);
        let done = std::process::Command::new(program).args(args).output();
        let done = done.expect("env");
        assert_eq!(done.status.code(), Some(1), "{done:?}");
        let said = String::from_utf8_lossy(&done.stderr).into_owned();
        assert!(said.contains("does not compile Rust"), "{said}");
        let _ = std::fs::remove_dir_all(&state);
    }

    #[test]
    fn an_agent_ends_with_the_server_that_started_it() {
        let user = "0::/user.slice/user-1000.slice/user@1000.service/app.slice";
        let service = format!("{user}/kepler.service\n");
        assert_eq!(server_unit(&service), Some("kepler.service"));
        assert!(unit_args("2G", server_unit(&service))
            .contains(&"--property=BindsTo=kepler.service".to_string()));
        // A unit of the system is not known to the user's systemd: naming it would fail.
        assert_eq!(server_unit("0::/system.slice/kepler.service\n"), None);
        assert_eq!(server_unit("0::/\n"), None);
    }

    /// Runs the real thing where a user's systemd is there, and the plain program elsewhere.
    #[test]
    fn a_prompt_is_read_as_it_was_written() {
        let prompt = "it costs $5, ${HOME} and 100%";
        let (program, args) = in_unit(
            "/bin/sh".into(),
            ["-c", "printf %s \"$1\"", "sh", prompt]
                .map(str::to_string)
                .to_vec(),
        );
        let output = std::process::Command::new(program).args(args).output();
        assert_eq!(
            String::from_utf8_lossy(&output.expect("shell").stdout),
            prompt
        );
    }
}
