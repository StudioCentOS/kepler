//! The keys of the other servers, kept by an account that is not the one of Kepler and its agents.
//!
//! `pkexec` starts this program as that account. The rules in `system/dev.kepler.keys.policy` let
//! anybody read, ask the person for their password before a restart or a backup, and an administrator before a
//! new server. Kepler and its agents share one account, so nothing Kepler holds could tell them apart.

use std::fs;
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::order::plain;
use crate::Order;

pub const STORE: &str = "/var/lib/kepler-keys";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ask {
    List,
    Status { server: String },
    Restart { server: String, service: String },
    Backup { server: String },
    Add { server: String, address: Address },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Address {
    pub account: String,
    pub host: String,
    pub port: u16,
}

impl Address {
    /// `account@host` or `account@host:port`.
    pub fn read(text: &str) -> Option<Self> {
        let (account, rest) = text.split_once('@')?;
        let (host, port) = match rest.split_once(':') {
            Some((host, port)) => (host, port.parse().ok().filter(|port| *port > 0)?),
            None => (rest, 22),
        };
        (plain(account) && plain(host)).then(|| Self {
            account: account.to_string(),
            host: host.to_string(),
            port,
        })
    }
}

impl Ask {
    pub fn read(args: &[String]) -> Option<Self> {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        match args[..] {
            ["list"] => Some(Self::List),
            ["status", server] if plain(server) => Some(Self::Status {
                server: server.to_string(),
            }),
            ["backup", server] if plain(server) => Some(Self::Backup {
                server: server.to_string(),
            }),
            ["restart", server, service] if plain(server) && plain(service) => {
                Some(Self::Restart {
                    server: server.to_string(),
                    service: service.to_string(),
                })
            }
            ["add", server, address] if plain(server) => Some(Self::Add {
                server: server.to_string(),
                address: Address::read(address)?,
            }),
            _ => None,
        }
    }
}

pub struct Keys {
    store: PathBuf,
}

impl Keys {
    pub fn at(store: impl Into<PathBuf>) -> Self {
        Self {
            store: store.into(),
        }
    }

    fn folder(&self, server: &str) -> PathBuf {
        self.store.join(server)
    }

    pub fn list(&self) -> io::Result<Vec<String>> {
        let mut names: Vec<_> = fs::read_dir(&self.store)?
            .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
            .filter(|name| self.folder(name).join("address").is_file())
            .collect();
        names.sort();
        Ok(names)
    }

    /// Makes a key for one server and writes down who answers at its address. Gives the line for
    /// `authorized_keys` and the fingerprint that a person compares with the server's own.
    pub fn add(&self, server: &str, address: &Address) -> io::Result<String> {
        let folder = self.folder(server);
        if folder.exists() {
            return Err(io::Error::other(format!("{server} is already there")));
        }
        let scan = Command::new("ssh-keyscan")
            .args(["-T", "10", "-t", "ed25519", "-p", &address.port.to_string()])
            .args(["--", &address.host])
            .stderr(Stdio::null())
            .output()?;
        if scan.stdout.is_empty() {
            return Err(io::Error::other("the server did not answer"));
        }
        fs::DirBuilder::new().mode(0o700).create(&folder)?;
        let made = self.fill(&folder, address, &scan.stdout);
        if made.is_err() {
            let _ = fs::remove_dir_all(&folder);
        }
        made
    }

    fn fill(&self, folder: &Path, address: &Address, known: &[u8]) -> io::Result<String> {
        private(&folder.join("known_hosts"), known)?;
        let key = folder.join("key");
        run(Command::new("ssh-keygen")
            .args(["-q", "-t", "ed25519", "-N", "", "-C", "kepler", "-f"])
            .arg(&key))?;
        let fingerprint = run(Command::new("ssh-keygen")
            .arg("-lf")
            .arg(folder.join("known_hosts")))?;
        let Address {
            account,
            host,
            port,
        } = address;
        // Written last: a folder without it is not a server.
        private(
            &folder.join("address"),
            format!("{account}@{host}:{port}").as_bytes(),
        )?;
        let public = fs::read_to_string(folder.join("key.pub"))?;
        Ok(format!(
            "restrict,command=\"/usr/local/bin/kepler-host /etc/kepler-host.json\" {}\n{}",
            public.trim(),
            fingerprint.trim()
        ))
    }

    /// Sends one order and gives back the line of the server.
    pub fn ask(&self, server: &str, order: &Order) -> io::Result<(String, bool)> {
        let folder = self.folder(server);
        let address = fs::read_to_string(folder.join("address"))
            .ok()
            .and_then(|text| Address::read(text.trim()))
            .ok_or_else(|| io::Error::other(format!("no server {server}")))?;
        let line = match order {
            Order::Status => "status".to_string(),
            Order::Restart(service) => format!("restart {service}"),
            Order::Backup => "backup".to_string(),
        };
        let output = Command::new("ssh")
            .args(["-F", "none", "-T", "-o", "BatchMode=yes"])
            .args(["-o", "IdentitiesOnly=yes", "-o", "IdentityAgent=none"])
            .args(["-o", "StrictHostKeyChecking=yes"])
            .args(["-o", "GlobalKnownHostsFile=none", "-o"])
            .arg(format!(
                "UserKnownHostsFile={}",
                folder.join("known_hosts").display()
            ))
            .args(["-o", "ConnectTimeout=8", "-o", "ServerAliveInterval=5"])
            .arg("-i")
            .arg(folder.join("key"))
            .args(["-p", &address.port.to_string(), "-l", &address.account])
            .args(["--", &address.host, &line])
            .stdin(Stdio::null())
            .output()?;
        let said = String::from_utf8_lossy(&output.stdout).trim().to_string();
        // 255 is ssh itself: the order may not have arrived.
        if output.status.code() == Some(255) || said.is_empty() {
            let why = String::from_utf8_lossy(&output.stderr);
            let why = why.trim().lines().last().unwrap_or("no answer");
            return Err(io::Error::other(format!("{server}: {why}")));
        }
        Ok((said, output.status.success()))
    }
}

fn private(path: &Path, text: &[u8]) -> io::Result<()> {
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)?
        .write_all(text)
}

fn run(command: &mut Command) -> io::Result<String> {
    let output = command.stdin(Stdio::null()).output()?;
    if !output.status.success() {
        return Err(io::Error::other(
            String::from_utf8_lossy(&output.stderr).trim().to_string(),
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(line: &str) -> Option<Ask> {
        Ask::read(&line.split(' ').map(str::to_string).collect::<Vec<_>>())
    }

    #[test]
    fn only_plain_names_and_addresses_are_read() {
        assert_eq!(read("list"), Some(Ask::List));
        assert!(read("restart app-1 shop").is_some());
        assert!(read("backup app-1").is_some());
        assert!(read("add app-1 kepler@app.example.com:2222").is_some());
        for line in [
            "",
            "status",
            "status ../x",
            "status .",
            "status -oProxyCommand=x",
            "restart app-1",
            "backup",
            "backup app-1 shop",
            "restart app-1 a;b",
            "add app-1 host",
            "add app-1 -l@host",
            "add app-1 kepler@-oProxyCommand=x",
            "add app-1 kepler@host:0",
            "add app-1 kepler@host:x",
        ] {
            assert_eq!(read(line), None, "{line}");
        }
    }
}
