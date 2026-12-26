//! The program behind a real `sshd`, started by the test on this machine with keys made for it.
//! Skipped where `sshd` or `ssh-keygen` is missing.

use std::fs;
use std::net::TcpListener;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::thread::sleep;
use std::time::Duration;

struct Server {
    dir: PathBuf,
    port: u16,
    sshd: Child,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.sshd.kill();
        let _ = self.sshd.wait();
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn private(path: &Path, text: &str) {
    fs::write(path, text).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
}

fn server(settings: &str) -> Option<Server> {
    let sshd = ["/usr/sbin/sshd", "/usr/bin/sshd"]
        .into_iter()
        .find(|path| Path::new(path).exists())?;
    let port = TcpListener::bind("127.0.0.1:0")
        .ok()?
        .local_addr()
        .ok()?
        .port();
    let dir = std::env::temp_dir().join(format!("kepler-host-{}-{port}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
    for key in ["host", "client"] {
        let made = Command::new("ssh-keygen")
            .args(["-q", "-t", "ed25519", "-N", "", "-f"])
            .arg(dir.join(key))
            .status();
        if !made.is_ok_and(|status| status.success()) {
            let _ = fs::remove_dir_all(&dir);
            return None;
        }
    }
    let at = dir.display();
    private(&dir.join("settings.json"), settings);
    let public = fs::read_to_string(dir.join("client.pub")).unwrap();
    private(
        &dir.join("authorized_keys"),
        &format!(
            "restrict,command=\"{} {at}/settings.json\" {public}",
            env!("CARGO_BIN_EXE_kepler-host")
        ),
    );
    private(
        &dir.join("sshd_config"),
        &format!(
            "Port {port}\nListenAddress 127.0.0.1\nHostKey {at}/host\nPidFile none\n\
             AuthorizedKeysFile {at}/authorized_keys\nStrictModes no\nUsePAM no\n\
             PasswordAuthentication no\nKbdInteractiveAuthentication no\n"
        ),
    );
    let child = Command::new(sshd)
        .args(["-D", "-f"])
        .arg(dir.join("sshd_config"))
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let server = Server {
        dir,
        port,
        sshd: child,
    };
    for _ in 0..50 {
        if std::net::TcpStream::connect(("127.0.0.1", port)).is_ok() {
            return Some(server);
        }
        sleep(Duration::from_millis(100));
    }
    panic!("sshd did not start");
}

impl Server {
    fn ask(&self, options: &[&str], line: &[&str]) -> Output {
        Command::new("ssh")
            .args([
                "-F",
                "none",
                "-o",
                "BatchMode=yes",
                "-o",
                "IdentitiesOnly=yes",
            ])
            .args(["-o", "IdentityAgent=none", "-o", "ConnectTimeout=5"])
            .args(["-o", "StrictHostKeyChecking=accept-new", "-o"])
            .arg(format!("UserKnownHostsFile={}/known", self.dir.display()))
            .arg("-i")
            .arg(self.dir.join("client"))
            .args(["-p", &self.port.to_string()])
            .args(options)
            .arg("127.0.0.1")
            .args(line)
            .stdin(Stdio::null())
            .output()
            .unwrap()
    }
}

const SETTINGS: &str = r#"{"services":[{"name":"shop","unit":"kepler-test-no-such.service"}]}"#;

#[test]
fn a_key_of_kepler_reads_the_server_and_opens_nothing_else() {
    let Some(server) = server(SETTINGS) else {
        eprintln!("skipped: no sshd or ssh-keygen here");
        return;
    };
    let said = server.ask(&[], &["status"]);
    assert!(said.status.success(), "{said:?}");
    let value: serde_json::Value = serde_json::from_slice(&said.stdout).expect("one JSON line");
    assert_eq!(value["services"][0]["name"], "shop");
    assert_ne!(value["services"][0]["running"], true);
    assert!(value["disk_percent"].is_number());

    // A command, a shell, a trick in the line, a service that is not in the list.
    for line in [
        &["id"][..],
        &[],
        &["status; id"],
        &["restart", "$(id)"],
        &["restart", "sshd"],
        &["backup"],
    ] {
        let said = server.ask(&[], line);
        let text = String::from_utf8_lossy(&said.stdout).to_string();
        assert_eq!(said.status.code(), Some(3), "{line:?}: {said:?}");
        assert!(
            text.contains("refused") && !text.contains("uid="),
            "{line:?}: {text}"
        );
    }

    // The key opens no way through the server either.
    let through = server.ask(&["-W", "127.0.0.1:1"], &[]);
    assert!(!through.status.success());
    let why = String::from_utf8_lossy(&through.stderr).to_string();
    assert!(why.contains("prohibited"), "{why}");
}

#[test]
fn settings_that_others_can_write_are_refused() {
    let Some(server) = server(SETTINGS) else {
        eprintln!("skipped: no sshd or ssh-keygen here");
        return;
    };
    let path = server.dir.join("settings.json");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o666)).unwrap();
    let said = server.ask(&[], &["status"]);
    assert_eq!(said.status.code(), Some(3), "{said:?}");
    assert!(String::from_utf8_lossy(&said.stdout).contains("written by others"));
}

#[test]
fn a_kept_key_asks_the_server_it_was_made_for_and_no_other() {
    use kepler_host::keys::{Address, Keys};
    use kepler_host::Order;

    let Some(server) = server(SETTINGS) else {
        eprintln!("skipped: no sshd or ssh-keygen here");
        return;
    };
    let store = server.dir.join("store");
    fs::create_dir(&store).unwrap();
    let keys = Keys::at(&store);
    let account =
        String::from_utf8(Command::new("id").arg("-un").output().unwrap().stdout).unwrap();
    let address = Address::read(&format!("{}@127.0.0.1:{}", account.trim(), server.port)).unwrap();
    let line = keys.add("app-1", &address).expect("add");
    assert!(
        line.starts_with("restrict,command=") && line.contains("SHA256:"),
        "{line}"
    );
    assert!(
        keys.add("app-1", &address).is_err(),
        "a server is not replaced"
    );
    assert_eq!(keys.list().unwrap(), ["app-1"]);
    let mode = fs::metadata(store.join("app-1/key"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);

    // Not let in until a person writes the line on the server.
    assert!(keys.ask("app-1", &Order::Status).is_err());
    let public = fs::read_to_string(store.join("app-1/key.pub")).unwrap();
    let at = server.dir.display();
    let program = env!("CARGO_BIN_EXE_kepler-host");
    private(
        &server.dir.join("authorized_keys"),
        &format!("restrict,command=\"{program} {at}/settings.json\" {public}"),
    );
    let (said, well) = keys.ask("app-1", &Order::Status).expect("status");
    assert!(well && said.contains("\"shop\""), "{said}");
    let (said, well) = keys
        .ask("app-1", &Order::Restart("sshd".to_string()))
        .unwrap();
    assert!(!well && said.contains("unknown_service"), "{said}");

    // Another machine at the same address is refused.
    let other = fs::read_to_string(server.dir.join("client.pub")).unwrap();
    let other = other.split(' ').take(2).collect::<Vec<_>>().join(" ");
    let known = store.join("app-1/known_hosts");
    fs::write(&known, format!("[127.0.0.1]:{} {other}\n", server.port)).unwrap();
    assert!(keys.ask("app-1", &Order::Status).is_err());
}
