//! The build machine of a project: where checks that compile Rust run when this computer must not.
//!
//! Kepler sends the files of the task with ssh and runs the check of the order there. The order does not
//! change, the worker does not reach the machine, and the exit code and the output come back as they
//! would from here. The check is written by a model: the account on the machine is one made for builds.

/// Where the checks of a project that compile Rust run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildHost {
    /// What `ssh` is given: a name of its configuration, or `user@host`.
    pub destination: String,
    /// The folder of the project there. Its compiled dependencies are kept between checks.
    pub folder: String,
}

/// Sends the tree of the task and runs the check. `$1` destination, `$2` folder, `$3` seconds, `$4` check.
/// The far side holds a lock, because two checks share one folder, and ends the check by itself: closing
/// ssh would leave the compiler running. `tar -m` dates the files now, so cargo reads every one again.
const SEND_AND_RUN: &str = r#"set -e
index=$(mktemp)
trap 'rm -f "$index"' EXIT
export GIT_INDEX_FILE="$index"
git read-tree HEAD
git add -A
tree=$(git write-tree)
unset GIT_INDEX_FILE
check=$(printf %s "$4" | base64 | tr -d '\n')
far="set -e
PATH=\"\$HOME/.cargo/bin:\$PATH\"
base=\"\$HOME/.cache/kepler-build/$2\"
mkdir -p \"\$base\"
exec 9>\"\$base/lock\"
flock 9
rm -rf \"\$base/source\"
mkdir \"\$base/source\"
tar -xmf - -C \"\$base/source\"
cd \"\$base/source\"
export CARGO_TARGET_DIR=\"\$base/target\"
check=\$(echo $check | base64 -d)
exec timeout -k 10 $3 nice sh -c \"\$check\""
code=0
git archive --format=tar "$tree" |
  ssh -T -o BatchMode=yes -o ConnectTimeout=15 -o ServerAliveInterval=30 -- "$1" "exec sh -c '$far'" || code=$?
if [ "$code" = 255 ]; then echo "The build machine $1 did not answer, so nothing was compiled." >&2; fi
exit "$code""#;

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
            ])
            .collect()
    }
}

/// Whether `name` can be given to `ssh` as a destination.
pub fn is_destination(name: &str) -> bool {
    name.len() <= 120
        && name.starts_with(|first: char| first.is_ascii_alphanumeric())
        && name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-' | '@'))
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
    use std::path::{Path, PathBuf};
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
        let host = BuildHost {
            destination: "builder".into(),
            folder: "p1".into(),
        };
        let path = std::env::var("PATH").expect("path");
        Command::new("sh")
            .args(host.arguments(20))
            .arg(command)
            .current_dir(folder.join("work"))
            .env("PATH", format!("{}:{path}", folder.join("bin").display()))
            .env("FAR", folder.join("far"))
            .output()
            .expect("sh")
    }

    const SSH: &str = "#!/bin/sh\nwhile [ \"$1\" != -- ]; do shift; done\n[ \"$2\" = builder ] || exit 9\ncd /\nHOME=$FAR exec sh -c \"$3\"\n";

    #[test]
    fn a_check_runs_on_the_build_machine_with_the_files_of_the_task() {
        let folder = place("far", SSH);
        let work = folder.join("work");
        std::fs::write(work.join("new.rs"), "new").expect("file");
        std::fs::remove_file(work.join("gone.rs")).expect("file");

        let done = check(
            &folder,
            r#"pwd; echo "$CARGO_TARGET_DIR"; cat new.rs 'old.rs'; test ! -e gone.rs"#,
        );
        let said = String::from_utf8_lossy(&done.stdout);
        let base = folder.join("far/.cache/kepler-build/p1");
        let expected = format!("{0}/source\n{0}/target\nnewold", base.display());
        assert!(done.status.success(), "{done:?}");
        assert_eq!(said, expected);

        // What a check left there is not in the next one, and its exit code comes back.
        assert!(check(&folder, "touch left.rs").status.success());
        assert_eq!(
            check(&folder, "test ! -e left.rs && exit 7").status.code(),
            Some(7)
        );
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
    fn a_machine_that_does_not_answer_is_named() {
        let folder = place("mute", "#!/bin/sh\ncat > /dev/null\nexit 255\n");
        let done = check(&folder, "true");
        assert_eq!(done.status.code(), Some(255));
        let said = String::from_utf8_lossy(&done.stderr);
        assert!(
            said.contains("build machine builder did not answer"),
            "{said}"
        );
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn a_destination_is_a_name_and_never_an_option() {
        for name in ["builder", "ci@build.example", "b-1"] {
            assert!(is_destination(name), "{name}");
        }
        for name in ["", "-oProxyCommand=x", "a b", "a;b", "$(x)", "a/b"] {
            assert!(!is_destination(name), "{name}");
        }
    }
}
