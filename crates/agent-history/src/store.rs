//! The folder where the history is kept: only its owner opens it.
//!
//! `settings.json` is written by the owner, `events.jsonl` has one event a line, and `state.json` says where each
//! source was left. Nothing goes into the database of the server, so no member, export or backup of it has the words.

use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    fs::{self, File, OpenOptions},
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use anyhow::{bail, Context, Result};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::{
    ledger::{self, Requests, Votes},
    report::{History, People},
    scan, Cursors, Event, Fresh, Order, Policy,
};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct Settings {
    /// The name other machines give to this one.
    pub machine: String,
    pub machines: Vec<Machine>,
    pub policy: Policy,
    /// The agents whose messages are orders.
    pub leads: Vec<String>,
    pub requests: Option<Requests>,
    pub votes: Option<Votes>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Machine {
    pub name: String,
    /// What `ssh` calls it.
    pub ssh: String,
    /// The program there.
    #[serde(default = "program")]
    pub run: String,
}

impl Settings {
    /// A command says what `ssh` calls a machine, and a message the name it has among the terminals.
    fn rename(&self, address: &mut String) {
        let Some((place, terminal)) = address.split_once('/') else {
            return;
        };
        if let Some(machine) = self.machines.iter().find(|machine| machine.ssh == place) {
            *address = format!("{}/{terminal}", machine.name);
        }
    }
}

fn program() -> String {
    "kepler".to_string()
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    pub machines: BTreeMap<String, Read>,
    /// Sessions that give numbers alone, as `machine/session`.
    pub closed: BTreeSet<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Read {
    /// The last time it was read whole.
    pub at: Option<DateTime<Utc>>,
    /// Why the last reading was not whole. Its numbers are then unknown, not zero.
    pub problems: Vec<String>,
    pub cursors: Cursors,
}

pub struct Store {
    folder: PathBuf,
}

impl Store {
    /// Opens the folder, and makes it when it is not there.
    pub fn open(folder: &Path) -> Result<Self> {
        let mut make = fs::DirBuilder::new();
        make.recursive(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
            make.mode(0o700).create(folder)?;
            if fs::metadata(folder)?.permissions().mode() & 0o077 != 0 {
                bail!("Other people can open the folder of the history. Close it with chmod 700.");
            }
        }
        #[cfg(not(unix))]
        make.create(folder)?;
        Ok(Self {
            folder: folder.to_path_buf(),
        })
    }

    pub fn settings(&self) -> Result<Settings> {
        let settings: Settings = self.json("settings.json")?.unwrap_or_default();
        if settings.machine.is_empty() || settings.machine.contains('/') {
            bail!("settings.json does not say the name of this machine.");
        }
        Ok(settings)
    }

    pub fn state(&self) -> Result<State> {
        Ok(self.json("state.json")?.unwrap_or_default())
    }

    fn json<T: serde::de::DeserializeOwned>(&self, name: &str) -> Result<Option<T>> {
        match fs::read(self.folder.join(name)) {
            Ok(text) => serde_json::from_slice(&text)
                .with_context(|| format!("{name} has a shape that is not known"))
                .map(Some),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error).with_context(|| format!("{name} was not read")),
        }
    }

    pub fn events(&self) -> Result<Vec<Event>> {
        let file = match File::open(self.folder.join("events.jsonl")) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error.into()),
        };
        let (mut events, mut seen) = (Vec::new(), HashSet::new());
        for line in BufReader::new(file).lines() {
            // A line cut by a power failure is read again from its source: the state was not moved.
            let Ok(event) = serde_json::from_str::<Event>(&line?) else {
                continue;
            };
            if seen.insert(event.id.clone()) {
                events.push(event);
            }
        }
        Ok(events)
    }

    /// Reads what is new on every machine and keeps it. A machine that does not answer is left where it was.
    pub fn collect(&self, home: &Path) -> Result<History> {
        let settings = self.settings()?;
        let _alone = Lock::take(&self.folder.join("lock"))?;
        let mut state = self.state()?;
        let mut events = self.events()?;
        let mut seen: HashSet<String> = events.iter().map(|event| event.id.clone()).collect();
        let old = events.len();

        let order = |name: &str| Order {
            machine: name.to_string(),
            policy: settings.policy.clone(),
            cursors: state
                .machines
                .get(name)
                .map(|read| read.cursors.clone())
                .unwrap_or_default(),
        };
        let readings: Vec<(String, Result<Fresh>)> = std::thread::scope(|scope| {
            let far: Vec<_> = settings
                .machines
                .iter()
                .map(|machine| {
                    let order = order(&machine.name);
                    let reading = scope.spawn(move || far_scan(machine, &order));
                    (machine.name.clone(), reading)
                })
                .collect();
            let here = Ok(scan(home, order(&settings.machine)));
            let lost = |_| Err(anyhow::anyhow!("the reading stopped"));
            let far = far
                .into_iter()
                .map(|(name, r)| (name, r.join().unwrap_or_else(lost)));
            std::iter::once((settings.machine.clone(), here))
                .chain(far)
                .collect()
        });

        for (name, reading) in readings {
            let read = state.machines.entry(name.clone()).or_default();
            let fresh = match reading {
                Ok(fresh) => fresh,
                Err(error) => {
                    read.problems = vec![error.to_string()];
                    continue;
                }
            };
            if fresh.problems.is_empty() {
                read.at = Some(Utc::now());
            }
            read.problems = fresh.problems;
            read.cursors = fresh.cursors;
            let closed = fresh
                .closed
                .iter()
                .map(|session| format!("{name}/{session}"));
            state.closed.extend(closed);
            for mut event in fresh.events {
                if event.machine != name || !seen.insert(event.id.clone()) {
                    continue;
                }
                for end in [&mut event.from, &mut event.to].into_iter().flatten() {
                    settings.rename(end);
                }
                // The program there may be older than this filter.
                event.text = event
                    .text
                    .as_deref()
                    .map(kepler_secret_filter::redact_secrets);
                events.push(event);
            }
        }

        let mut ledgers = Vec::new();
        if let Some(requests) = &settings.requests {
            ledgers.push(ledger::requests(&settings.machine, requests));
        }
        if let Some(votes) = &settings.votes {
            ledgers.push(ledger::votes(&settings.machine, votes));
        }
        for read in ledgers {
            match read {
                Ok(fresh) => {
                    for mut event in fresh {
                        if seen.insert(event.id.clone()) {
                            let open = !settings.policy.closes(&event.project);
                            let text = event.text.take().filter(|_| open);
                            event.text = text.and_then(|text| settings.policy.clean(&text));
                            events.push(event);
                        }
                    }
                }
                Err(error) => {
                    let here = state.machines.entry(settings.machine.clone()).or_default();
                    here.problems.push(error.to_string());
                }
            }
        }

        let people = People::of(&events);
        let mut changed = false;
        for (index, event) in events.iter_mut().enumerate() {
            if event.text.is_some() && people.private(event, &state.closed) {
                event.text = None;
                changed |= index < old;
            }
        }
        if changed {
            self.replace("events.jsonl", &lines(&events)?)?;
        } else if events.len() > old {
            let mut file = private_file(OpenOptions::new().append(true).create(true))
                .open(self.folder.join("events.jsonl"))?;
            // It may end with half a line.
            file.write_all(b"\n")?;
            file.write_all(&lines(&events[old..])?)?;
            file.sync_all()?;
        }
        // Last, so that what was not written is read again.
        self.replace("state.json", &serde_json::to_vec(&state)?)?;
        Ok(History::of(&events))
    }

    pub fn history(&self) -> Result<History> {
        Ok(History::of(&self.events()?))
    }

    fn replace(&self, name: &str, bytes: &[u8]) -> Result<()> {
        let beside = self.folder.join(format!("{name}.new"));
        let mut file = private_file(OpenOptions::new().write(true).create(true).truncate(true))
            .open(&beside)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        fs::rename(beside, self.folder.join(name))?;
        Ok(())
    }
}

fn lines(events: &[Event]) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    for event in events {
        serde_json::to_writer(&mut bytes, event)?;
        bytes.push(b'\n');
    }
    Ok(bytes)
}

fn private_file(options: &mut OpenOptions) -> &mut OpenOptions {
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(options, 0o600);
    options
}

/// Runs the same reading on another machine. Its transcripts stay there: only the events come.
fn far_scan(machine: &Machine, order: &Order) -> Result<Fresh> {
    let mut child = Command::new("ssh")
        .args(["-o", "BatchMode=yes", "-o", "ConnectTimeout=8"])
        .args([
            "-o",
            "ServerAliveInterval=15",
            "-o",
            "ServerAliveCountMax=4",
        ])
        .args([
            "--",
            &machine.ssh,
            &format!("nice {} history scan", machine.run),
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .context("ssh did not start")?;
    let mut input = child.stdin.take().context("ssh has no input")?;
    // It reads the whole order before it prints, so nothing waits for the other side. When it is not there, the
    // answer below says so.
    let _ = input.write_all(&serde_json::to_vec(order)?);
    drop(input);
    let told = child.wait_with_output()?;
    if !told.status.success() {
        bail!("it did not answer");
    }
    serde_json::from_slice(&told.stdout).context("it answered in a shape that is not known")
}

/// One reading at a time. A lock whose process is gone is nobody's.
struct Lock(PathBuf);

impl Lock {
    fn take(path: &Path) -> Result<Self> {
        for _ in 0..2 {
            match private_file(OpenOptions::new().write(true).create_new(true)).open(path) {
                Ok(mut file) => {
                    write!(file, "{}", std::process::id())?;
                    return Ok(Self(path.to_path_buf()));
                }
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                    let owner = fs::read_to_string(path).unwrap_or_default();
                    if Path::new("/proc").join(owner.trim()).exists() {
                        bail!("Another reading is going on.");
                    }
                    let _ = fs::remove_file(path);
                }
                Err(error) => return Err(error.into()),
            }
        }
        bail!("Another reading is going on.")
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}
