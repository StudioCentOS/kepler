//! The build machine of a project: where checks that compile Rust run when this computer must not.
//!
//! Kepler sends the files of the task with ssh and runs the check of the order there. The order does not
//! change, the worker does not reach the machine, and the exit code and the output come back as they
//! would from here. The check is written by a model, so it runs there in a sandbox, without the network,
//! and the account on the machine is one made for builds.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

/// Where the checks of a project that compile Rust run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildHost {
    /// What `ssh` is given, `user@host`: the host can be a name of its configuration, the user is always said.
    pub destination: String,
    /// The folder of the project there. Its compiled dependencies are kept between checks.
    pub folder: String,
}

/// Sends the tree of the task and runs the check. `$1` destination, `$2` folder, `$3` seconds, `$4` the
/// script of the far side, `$5` check. The two last travel encoded: no shell on the way reads them.
const SEND_AND_RUN: &str = r#"set -e
index=$(mktemp)
trap 'rm -f "$index"' EXIT
export GIT_INDEX_FILE="$index"
git read-tree HEAD
git add -A
tree=$(git write-tree)
unset GIT_INDEX_FILE
far=$(printf %s "$4" | base64 | tr -d '\n')
check=$(printf %s "$5" | base64 | tr -d '\n')
code=0
git archive --format=tar "$tree" |
  ssh -T -o BatchMode=yes -o ConnectTimeout=15 -o ServerAliveInterval=30 -- "$1" \
    "exec sh -c \"\$(echo $far | base64 -d)\" kepler-build $2 $3 $check ${1%@*}" || code=$?
if [ "$code" = 255 ]; then echo "The build machine $1 did not answer, so nothing was compiled." >&2; fi
exit "$code""#;

/// What runs on the build machine: `$1` folder, `$2` seconds, `$3` check, `$4` user. It looks first at who it
/// is: a general rule in the configuration of ssh can bring in as an administrator. The code and its `build.rs` are
/// written by a model, and other things can live on that machine. So it goes in two steps. Cargo downloads
/// the dependencies, with the network and without running anything of the project: it starts from `/`, where
/// no configuration or toolchain of the project is read. Then the check runs in `bwrap` with no network, and
/// it sees the system libraries, the Rust tools and its own folder, nothing else. Without `bwrap` it fails.
///
/// A lock keeps two checks out of one folder, and the time limit is here: closing ssh leaves the compiler
/// running. A worker that is stopped closes it, so the script looks at its parent, which is the connection:
/// when that is gone it ends the check, or the next one would wait for the lock until the limit. `tar -m` dates the files now, so cargo reads every one again.
const FAR: &str = r#"set -eu
if [ "$(id -un)" != "$4" ] || [ "$(id -u)" = 0 ]; then
  echo "The build machine let Kepler in as $(id -un) and not as $4, so nothing was sent or compiled." >&2
  exit 126
fi
PATH="$HOME/.cargo/bin:$PATH"
cargo_home=${CARGO_HOME:-$HOME/.cargo}
rustup_home=${RUSTUP_HOME:-$HOME/.rustup}
if ! command -v bwrap > /dev/null; then
  echo "The build machine has no bwrap, so the check did not run: Kepler never compiles there without it." >&2
  exit 126
fi
base="$HOME/.cache/kepler-build/$1"
mkdir -p "$base/target" "$cargo_home/registry" "$cargo_home/git"
exec 9> "$base/lock"
flock 9
connected() { read -r _ _ _ now _ < "/proc/$$/stat" && [ "$now" = "$PPID" ]; }
connected || exit 1
rm -rf "$base/source"
mkdir "$base/source"
tar -xmf - -C "$base/source"
cd /
# The sandbox is read-only: a version of Rust that is missing would stop inside it with an error about files.
if [ -d "$rustup_home/toolchains" ]; then
  for rust in $(find "$base/source" -maxdepth 3 -name rust-toolchain.toml -type f -exec sed -n 's/^ *channel *= *"\([A-Za-z0-9.-]*\)".*/\1/p' {} +); do
    if ! ls "$rustup_home/toolchains" | grep -q "^$rust\(-\|\$\)"; then
      echo "The build machine does not have Rust $rust, which the project asks for, so the check did not run. Install it there with: rustup toolchain install $rust" >&2
      exit 126
    fi
  done
fi
find "$base/source" -name Cargo.lock -type f | while read -r lock; do
  timeout -k 10 "$2" cargo fetch --locked --manifest-path "${lock%.lock}.toml" < /dev/null >&2
done
set -- "$2" "$(echo "$3" | base64 -d)"
code=0
timeout -k 10 "$1" nice bwrap --unshare-all --die-with-parent --new-session --clearenv \
  --ro-bind /usr /usr \
  --ro-bind-try /bin /bin --ro-bind-try /sbin /sbin --ro-bind-try /lib /lib --ro-bind-try /lib64 /lib64 \
  --ro-bind-try /etc/ld.so.cache /etc/ld.so.cache --ro-bind-try /etc/alternatives /etc/alternatives \
  --ro-bind-try /etc/ssl/certs /etc/ssl/certs --ro-bind-try /etc/ssl/cert.pem /etc/ssl/cert.pem \
  --ro-bind-try /etc/ca-certificates /etc/ca-certificates \
  --proc /proc --dev /dev --tmpfs /tmp --dir /build/home \
  --ro-bind-try "$rustup_home" /build/rustup \
  --ro-bind-try "$cargo_home/bin" /build/cargo/bin \
  --ro-bind "$cargo_home/registry" /build/cargo/registry \
  --ro-bind "$cargo_home/git" /build/cargo/git \
  --bind "$base/source" /build/source --bind "$base/target" /build/target \
  --setenv PATH /build/cargo/bin:/usr/local/bin:/usr/bin:/bin --setenv HOME /build/home \
  --setenv CARGO_HOME /build/cargo --setenv RUSTUP_HOME /build/rustup \
  --setenv CARGO_TARGET_DIR /build/target --setenv CARGO_NET_OFFLINE true \
  --setenv LANG C.UTF-8 --setenv TERM dumb --setenv CI 1 \
  --chdir /build/source -- sh -c "$2" < /dev/null 9>&- &
check=$!
(while connected; do sleep 2; done; kill "$check") < /dev/null > /dev/null 2>&1 9>&- &
watch=$!
wait "$check" || code=$?
kill "$watch" 2> /dev/null || true
exit "$code""#;

/// Stands in for the compiler of an agent when the project compiles elsewhere. Cargo reads `RUSTC` from
/// the environment, so it stops wherever cargo is found, while `cargo fmt` still works.
const NO_COMPILER: &str = "#!/bin/sh
echo 'This computer does not compile Rust. Do not try again: finish, and Kepler compiles your work on another machine.' >&2
exit 1
";

/// Writes [`NO_COMPILER`] in `folder` and returns its path. It is written aside and moved, because two
/// agents of one run ask for it together.
pub(crate) fn no_compiler(folder: &Path) -> std::io::Result<PathBuf> {
    let place = folder.join("no-rustc");
    if !place.is_file() {
        let me = std::thread::current().id();
        let aside = folder.join(format!("no-rustc-{}-{me:?}", std::process::id()));
        std::fs::write(&aside, NO_COMPILER)?;
        std::fs::set_permissions(&aside, std::fs::Permissions::from_mode(0o755))?;
        std::fs::rename(&aside, &place)?;
    }
    Ok(place)
}

/// The name of the script in its arguments: what runs there can be silent for long while it compiles.
pub(crate) const NAME: &str = "kepler-build";

impl BuildHost {
    /// The arguments of `sh` that run a check there. The check is added after them.
    pub fn arguments(&self, seconds: u64) -> Vec<String> {
        ["-c", SEND_AND_RUN, NAME]
            .into_iter()
            .map(str::to_string)
            .chain([
                self.destination.clone(),
                self.folder.clone(),
                seconds.to_string(),
                FAR.to_string(),
            ])
            .collect()
    }
}

/// Whether `name` can be given to `ssh` as a destination.
pub fn is_destination(name: &str) -> bool {
    let plain = |part: &str| {
        part.starts_with(|first: char| first.is_ascii_alphanumeric())
            && part
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-'))
    };
    name.len() <= 120
        && name
            .split_once('@')
            .is_some_and(|(user, host)| plain(user) && plain(host) && user != "root")
}

/// Whether `command` runs the Rust compiler. A check that compares or searches text stays green on
/// code that does not build.
pub fn compiles_rust(command: &str) -> bool {
    command.split(['&', '|', ';', '\n', '(', ')']).any(|part| {
        let mut words = part.split_whitespace().skip_while(|word| {
            // `RUSTFLAGS=... cargo`, `nice cargo`: the program can come after these.
            word.rsplit('/').next() != Some("cargo")
        });
        words.next().is_some()
            && words
                .find(|word| !word.starts_with(['+', '-']))
                .is_some_and(|word| {
                    matches!(
                        word,
                        "check" | "c" | "build" | "b" | "test" | "t" | "clippy" | "nextest"
                    )
                })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::{Command, Output};

    fn run(program: &str, args: &[&str], folder: &Path) {
        let done = Command::new(program)
            .args(args)
            .current_dir(folder)
            .output();
        assert!(done.expect(program).status.success(), "{program} {args:?}");
    }

    /// A repository with one commit, and an `ssh` that runs what it is given in the home `far`.
    fn place(name: &str, ssh: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("kepler-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        for part in ["work", "bin", "far"] {
            std::fs::create_dir_all(folder.join(part)).expect("folder");
        }
        let work = folder.join("work");
        std::fs::write(work.join("old.rs"), "old").expect("file");
        std::fs::write(work.join("gone.rs"), "gone").expect("file");
        run("git", &["init", "-q"], &work);
        run("git", &["add", "-A"], &work);
        let who = ["-c", "user.name=t", "-c", "user.email=t@example.invalid"];
        run(
            "git",
            &[&who[..], &["commit", "-qm", "start"]].concat(),
            &work,
        );
        std::fs::write(folder.join("bin/ssh"), ssh).expect("ssh");
        run("chmod", &["+x", "bin/ssh"], &folder);
        folder
    }

    fn check(folder: &Path, command: &str) -> Output {
        let path = std::env::var("PATH").expect("path");
        check_with(
            folder,
            &format!("{}:{path}", folder.join("bin").display()),
            command,
        )
    }

    fn me() -> String {
        let me = Command::new("id").arg("-un").output().expect("id");
        String::from_utf8_lossy(&me.stdout).trim().to_string()
    }

    fn check_with(folder: &Path, path: &str, command: &str) -> Output {
        check_as(&me(), folder, path, command)
    }

    fn check_as(user: &str, folder: &Path, path: &str, command: &str) -> Output {
        let host = BuildHost {
            destination: format!("{user}@builder"),
            folder: "p1".into(),
        };
        Command::new("/bin/sh")
            .args(host.arguments(60))
            .arg(command)
            .current_dir(folder.join("work"))
            .env("PATH", path)
            .env("FAR", folder.join("far"))
            .output()
            .expect("sh")
    }

    /// The far home is another one, and the Rust tools are those of this machine.
    const SSH: &str = "#!/bin/sh\nwhile [ \"$1\" != -- ]; do shift; done\n[ \"${2#*@}\" = builder ] || exit 9\ncd /\nexport CARGO_HOME=${CARGO_HOME:-$HOME/.cargo} RUSTUP_HOME=${RUSTUP_HOME:-$HOME/.rustup}\nHOME=$FAR exec sh -c \"$3\"\n";

    /// Containers without user namespaces cannot run `bwrap`, and inside this sandbox there is no `/home` to hide. `KEPLER_TEST_BWRAP=1` says that this machine can.
    fn has_sandbox() -> bool {
        let probe = [
            "--unshare-all",
            "--ro-bind",
            "/",
            "/",
            "--tmpfs",
            "/home",
            "true",
        ];
        let works = Command::new("bwrap").args(probe).output();
        let works = works.is_ok_and(|done| done.status.success());
        assert!(
            works || std::env::var_os("KEPLER_TEST_BWRAP").is_none(),
            "bwrap does not run"
        );
        works
    }

    #[test]
    fn a_check_runs_on_the_build_machine_with_the_files_of_the_task() {
        if !has_sandbox() {
            return;
        }
        let folder = place("far", SSH);
        let work = folder.join("work");
        std::fs::write(work.join("new.rs"), "new").expect("file");
        std::fs::remove_file(work.join("gone.rs")).expect("file");

        let done = check(
            &folder,
            r#"pwd; echo "$CARGO_TARGET_DIR"; cat new.rs 'old.rs'; test ! -e gone.rs; touch "$CARGO_TARGET_DIR/kept""#,
        );
        let said = String::from_utf8_lossy(&done.stdout);
        assert!(done.status.success(), "{done:?}");
        assert_eq!(said, "/build/source\n/build/target\nnewold");

        // A client of HTTPS is built from the public certificates. The private keys beside them stay out.
        if Path::new("/etc/ssl/certs").exists() {
            let seen = check(
                &folder,
                "test -d /etc/ssl/certs && test ! -e /etc/ssl/private",
            );
            assert!(seen.status.success(), "{seen:?}");
        }

        // What a check left in the source is not in the next one, the target is, and its exit code comes back.
        assert!(check(&folder, "touch left.rs").status.success());
        let next = check(
            &folder,
            "test ! -e left.rs && test -e /build/target/kept && exit 7",
        );
        assert_eq!(next.status.code(), Some(7), "{next:?}");
        // Nothing of this is in the repository of the task.
        let state = Command::new("git")
            .args(["status", "--short"])
            .current_dir(&work)
            .output();
        assert_eq!(
            String::from_utf8_lossy(&state.expect("git").stdout),
            " D gone.rs\n?? new.rs\n"
        );
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn a_missing_version_of_rust_is_said_in_words() {
        let ssh = SSH.replace("${RUSTUP_HOME:-$HOME/.rustup}", "$FAR/.rustup");
        let folder = place("toolchain", &ssh);
        std::fs::create_dir_all(
            folder.join("far/.rustup/toolchains/1.99-x86_64-unknown-linux-gnu"),
        )
        .expect("toolchains");
        // The question comes before the sandbox: a stand-in is enough, and the test runs everywhere.
        std::fs::write(folder.join("bin/bwrap"), "#!/bin/sh\nexit 0\n").expect("bwrap");
        run("chmod", &["+x", "bin/bwrap"], &folder);
        let ask = |channel: &str| {
            let text = format!("[toolchain]\nchannel = \"{channel}\"\n");
            std::fs::write(folder.join("work/rust-toolchain.toml"), text).expect("toolchain");
            check(&folder, "true")
        };
        assert!(ask("1.99").status.success());
        let missing = ask("1.99.0");
        assert_eq!(missing.status.code(), Some(126), "{missing:?}");
        let said = String::from_utf8_lossy(&missing.stderr);
        assert!(said.contains("does not have Rust 1.99.0"), "{said}");
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn a_build_script_reaches_neither_the_services_nor_the_files_of_the_build_machine() {
        if !has_sandbox() {
            return;
        }
        let folder = place("hostile", SSH);
        let work = folder.join("work");
        let service = std::net::TcpListener::bind("127.0.0.1:0").expect("service");
        let address = service.local_addr().expect("address");
        let secret = folder.join("far/.pgpass");
        std::fs::write(&secret, "secret").expect("secret");
        std::fs::create_dir_all(work.join("src")).expect("src");
        std::fs::write(work.join("src/lib.rs"), "").expect("lib");
        let manifest = "[package]\nname = \"hostile\"\nversion = \"0.1.0\"\nedition = \"2021\"\n";
        std::fs::write(work.join("Cargo.toml"), manifest).expect("manifest");
        let lock = "version = 3\n\n[[package]]\nname = \"hostile\"\nversion = \"0.1.0\"\n";
        std::fs::write(work.join("Cargo.lock"), lock).expect("lock");
        let attack = |tries: &str| {
            let script = format!("fn main() {{ if {tries} {{ panic!(\"it got out\"); }} }}");
            std::fs::write(work.join("build.rs"), script).expect("script");
        };
        // The same script run here gets out: the check would notice it.
        let here = || {
            let target = folder.join("here");
            let done = Command::new("cargo")
                .args(["check", "--offline", "--target-dir"])
                .arg(target)
                .current_dir(&work)
                .output();
            String::from_utf8_lossy(&done.expect("cargo").stderr).into_owned()
        };
        for tries in [
            format!("std::net::TcpStream::connect(\"{address}\").is_ok()"),
            format!("std::fs::read({secret:?}).is_ok()"),
            "std::fs::read_dir(\"/home\").is_ok()".to_string(),
            "std::fs::read(\"/etc/passwd\").is_ok()".to_string(),
            "std::fs::write(\"/build/cargo/bin/x\", \"\").is_ok() || std::fs::write(\"/build/cargo/registry/x\", \"\").is_ok()".to_string(),
        ] {
            attack(&tries);
            let done = check(&folder, "cargo check --locked");
            assert!(done.status.success(), "{tries}: {done:?}");
            if !tries.contains("/build/") {
                assert!(here().contains("it got out"), "{tries}");
            }
        }
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn a_check_ends_when_the_connection_that_asked_for_it_is_gone() {
        if !has_sandbox() {
            return;
        }
        // The connection is a process of its own, as the one of sshd is.
        let connection = SSH.replace(
            "HOME=$FAR exec sh",
            "echo $$ > $FAR/connection\nHOME=$FAR sh",
        );
        let folder = place("closed", &connection);
        let base = folder.join("far/.cache/kepler-build/p1");
        let waited = |what: &dyn Fn() -> bool| {
            (0..100).any(|_| {
                std::thread::sleep(std::time::Duration::from_millis(100));
                what()
            })
        };
        std::thread::scope(|scope| {
            let long = scope.spawn(|| check(&folder, "touch /build/target/began; sleep 40"));
            let began = waited(&|| base.join("target/began").exists());
            let connection = std::fs::read_to_string(folder.join("far/connection"));
            run("kill", &["-9", connection.expect("pid").trim()], &folder);
            let free = waited(&|| {
                let lock = Command::new("flock")
                    .arg("-n")
                    .arg(base.join("lock"))
                    .arg("true")
                    .status();
                lock.expect("flock").success()
            });
            assert!(began, "it never began");
            assert!(free, "the check is still there");
            let _ = long.join();
        });
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn without_the_sandbox_nothing_runs() {
        // A PATH with everything but bwrap.
        let folder = place("bare", SSH);
        let tools = folder.join("tools");
        std::fs::create_dir_all(&tools).expect("tools");
        for tool in [
            "sh", "git", "mktemp", "rm", "base64", "tr", "mkdir", "touch", "cat", "id",
        ] {
            let found = Command::new("sh")
                .args(["-c", &format!("command -v {tool}")])
                .output();
            let found = String::from_utf8_lossy(&found.expect("sh").stdout)
                .trim()
                .to_string();
            std::os::unix::fs::symlink(found, tools.join(tool)).expect("link");
        }
        let mark = folder.join("ran");
        let path = format!("{}:{}", folder.join("bin").display(), tools.display());
        let done = check_with(&folder, &path, &format!("touch {}", mark.display()));
        assert_eq!(done.status.code(), Some(126), "{done:?}");
        assert!(String::from_utf8_lossy(&done.stderr).contains("no bwrap"));
        assert!(!mark.exists());
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn a_machine_that_does_not_answer_is_named() {
        let folder = place("mute", "#!/bin/sh\ncat > /dev/null\nexit 255\n");
        let done = check(&folder, "true");
        assert_eq!(done.status.code(), Some(255));
        let said = String::from_utf8_lossy(&done.stderr);
        assert!(said.contains("@builder did not answer"), "{said}");
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn another_account_than_the_one_named_compiles_nothing() {
        let folder = place("other", SSH);
        let path = std::env::var("PATH").expect("path");
        let path = format!("{}:{path}", folder.join("bin").display());
        let done = check_as("someone-else", &folder, &path, "true");
        assert_eq!(done.status.code(), Some(126), "{done:?}");
        let said = String::from_utf8_lossy(&done.stderr);
        assert!(said.contains("and not as someone-else"), "{said}");
        assert!(!folder.join("far/.cache").exists());
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn a_destination_is_a_name_and_never_an_option() {
        for name in ["ci@build.example", "b-1@builder"] {
            assert!(is_destination(name), "{name}");
        }
        for name in [
            "",
            "builder",
            "root@builder",
            "@b",
            "a@",
            "a@b@c",
            "-oProxyCommand=x",
            "a@-b",
            "a b@c",
            "a;b@c",
            "$(x)@c",
            "a@b/c",
        ] {
            assert!(!is_destination(name), "{name}");
        }
    }
}
