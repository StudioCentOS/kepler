//! The mission-grant filesystem mailbox: Node `workflows/missionGrant.ts`
//! ported. A grant hands one published workflow run to a Herdr mission pane
//! through two files in a per-grant directory: the pane writes `input.json`
//! (atomically, by temp file + rename), the control plane consumes it,
//! starts the run and reports status into `result.json` (also atomic, mode
//! 0600 on Unix). Node minted the directory with `mkdtemp` under the OS
//! temp dir; the Rust slice persists the grant row and derives the
//! directory as `<temp>/kepler-mission-grants/<org8>/<grant>/`, where
//! `<temp>` is `std::env::temp_dir()` (honouring `TMPDIR` exactly as Node's
//! `tmpdir()` does) and `<org8>` is the first eight characters of the
//! organization id. Input confinement mirrors Node: symlinks and
//! non-regular files are refused and removed, the size cap is 8 KB read
//! through a bounded take, and malformed JSON answers Node's strings.

use std::collections::HashSet;
use std::io::Read;
use std::path::{Component, Path, PathBuf};

use serde_json::{json, Value};
use uuid::Uuid;

pub const MAX_INPUT_BYTES: usize = 8000;

fn grant_id_ok(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= 64
        && text
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '-')
}

/// The per-grant mailbox directory under `base`, confined by construction:
/// both path segments are validated plain names, so the result always sits
/// directly under `base/kepler-mission-grants/<org8>/`.
pub fn mailbox_dir(base: &Path, organization_id: Uuid, grant_id: &str) -> Result<PathBuf, String> {
    if !grant_id_ok(grant_id) {
        return Err("invalid grant id".to_string());
    }
    let org_text = organization_id.to_string();
    let org8 = &org_text[..8];
    let dir = base.join("kepler-mission-grants").join(org8).join(grant_id);
    if !dir.starts_with(base) {
        return Err("grant mailbox escapes its base".to_string());
    }
    Ok(dir)
}

/// The mailbox directory for a grant under the process temp dir.
pub fn grant_mailbox_dir(organization_id: Uuid, grant_id: &str) -> Result<PathBuf, String> {
    mailbox_dir(&std::env::temp_dir(), organization_id, grant_id)
}

pub fn input_path(dir: &Path) -> PathBuf {
    dir.join("input.json")
}

pub fn result_path(dir: &Path) -> PathBuf {
    dir.join("result.json")
}

/// Node's `writeResult`: serialize, write a fresh temp file in the same
/// directory, rename it over `result.json`.
pub fn write_result(dir: &Path, result: &Value) -> Result<(), String> {
    let serialized = serde_json::to_string(result).map_err(|error| error.to_string())?;
    let temporary = dir.join(Uuid::new_v4().to_string());
    let write = (|| -> std::io::Result<()> {
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&temporary)?;
        use std::io::Write;
        file.write_all(serialized.as_bytes())?;
        Ok(())
    })();
    if let Err(error) = write {
        let _ = std::fs::remove_file(&temporary);
        return Err(error.to_string());
    }
    std::fs::rename(&temporary, result_path(dir)).map_err(|error| {
        let _ = std::fs::remove_file(&temporary);
        error.to_string()
    })
}

#[derive(Debug, PartialEq)]
pub enum InputRead {
    /// No input file yet: the pane has not submitted.
    Waiting,
    /// The submission was refused; this value is written to `result.json`.
    Refused(Value),
    /// The parsed workflow input.
    Ready(Value),
}

fn refused(message: &str) -> InputRead {
    InputRead::Refused(json!({ "error": message }))
}

/// One mailbox tick's read of `input.json`, Node's `tick` read path: a
/// missing file waits, anything that is not a regular file at most 8 KB of
/// JSON is refused with Node's result string (and removed), a good file is
/// consumed (unlinked before reading, as Node unlinks its descriptor path)
/// and returned parsed.
pub fn read_input(dir: &Path) -> InputRead {
    let path = input_path(dir);
    let metadata = match std::fs::symlink_metadata(&path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return InputRead::Waiting,
        Err(_) => {
            let _ = std::fs::remove_file(&path);
            return refused("Place a regular JSON file at the input path.");
        }
    };
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        let _ = std::fs::remove_file(&path);
        return refused("Place a regular JSON file at the input path.");
    }
    let file = match std::fs::File::open(&path) {
        Ok(file) => file,
        Err(_) => {
            let _ = std::fs::remove_file(&path);
            return refused("Place a regular JSON file at the input path.");
        }
    };
    // Consume the path before reading, mirroring Node's unlink-then-read.
    let _ = std::fs::remove_file(&path);
    if !file.metadata().map(|meta| meta.is_file()).unwrap_or(false) {
        return refused("Place a regular JSON file at the input path.");
    }
    let mut contents = Vec::new();
    let mut limited = file.take((MAX_INPUT_BYTES + 1) as u64);
    if limited.read_to_end(&mut contents).is_err() {
        return refused("Place a regular JSON file at the input path.");
    }
    if contents.len() > MAX_INPUT_BYTES {
        return refused("Workflow input exceeds 8 KB.");
    }
    match serde_json::from_slice::<Value>(&contents) {
        Ok(value) => InputRead::Ready(value),
        Err(_) => refused("Workflow input must be JSON."),
    }
}

/// Node's grant `status()`: before the run starts the pane reads
/// `awaiting_input`; afterwards the run id, status and the output-node /
/// failed events only.
pub fn grant_status(run: Option<&Value>, output_node_ids: &HashSet<String>) -> Value {
    match run {
        None => json!({ "status": "awaiting_input" }),
        Some(run) => {
            let events: Vec<Value> = run
                .get("events")
                .and_then(Value::as_array)
                .map(|events| {
                    events
                        .iter()
                        .filter(|event| {
                            let node = event
                                .get("nodeId")
                                .and_then(Value::as_str)
                                .unwrap_or_default();
                            output_node_ids.contains(node)
                                || event.get("status").and_then(Value::as_str) == Some("failed")
                        })
                        .cloned()
                        .collect()
                })
                .unwrap_or_default();
            json!({
                "runId": run.get("id").cloned().unwrap_or(Value::Null),
                "status": run.get("status").cloned().unwrap_or(Value::Null),
                "events": events,
            })
        }
    }
}

/// True when `path` stays inside `base` after normalizing `.`/`..`
/// components textually (the mailbox confinement predicate the tests pin).
pub fn confined_under(base: &Path, path: &Path) -> bool {
    fn normalized(path: &Path) -> PathBuf {
        let mut out = PathBuf::new();
        for component in path.components() {
            match component {
                Component::CurDir => {}
                Component::ParentDir => {
                    out.pop();
                }
                other => out.push(other.as_os_str()),
            }
        }
        out
    }
    normalized(path).starts_with(normalized(base))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch_dir(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "kepler-mission-test-{label}-{}",
            Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).expect("scratch dir");
        dir
    }

    #[test]
    fn mailbox_dir_is_confined_and_shaped_like_the_contract() {
        let base = PathBuf::from("/tmp/base");
        let org = Uuid::parse_str("12345678-9abc-def0-1234-567890abcdef").expect("org");
        let grant = Uuid::new_v4().to_string();
        let dir = mailbox_dir(&base, org, &grant).expect("mailbox dir");
        assert_eq!(
            dir,
            base.join("kepler-mission-grants")
                .join("12345678")
                .join(&grant)
        );
        assert!(confined_under(&base, &dir));
        assert!(confined_under(&base, &input_path(&dir)));
        assert!(!confined_under(&base, &base.join("../escape")));
        for bad in ["../evil", "a/b", "", "a.b", ".", ".."] {
            assert!(
                mailbox_dir(&base, org, bad).is_err(),
                "grant id {bad:?} refused"
            );
        }
    }

    #[test]
    fn result_write_round_trips_through_result_json() {
        let dir = scratch_dir("roundtrip");
        write_result(&dir, &json!({ "status": "awaiting_input" })).expect("write result");
        let text = std::fs::read_to_string(result_path(&dir)).expect("result file");
        assert_eq!(text, r#"{"status":"awaiting_input"}"#);
        write_result(&dir, &json!({ "status": "running", "runId": "r1" })).expect("rewrite");
        let second: Value =
            serde_json::from_str(&std::fs::read_to_string(result_path(&dir)).expect("result file"))
                .expect("result parses");
        assert_eq!(second["status"], "running");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(result_path(&dir))
                .expect("metadata")
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600, "result.json keeps Node's 0600 mode");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn input_read_consumes_valid_json_and_refuses_the_node_shapes() {
        let dir = scratch_dir("input");
        assert_eq!(read_input(&dir), InputRead::Waiting);

        std::fs::write(input_path(&dir), r#"{"answer":1}"#).expect("seed input");
        assert_eq!(read_input(&dir), InputRead::Ready(json!({ "answer": 1 })));
        assert!(!input_path(&dir).exists(), "input is consumed");
        assert_eq!(read_input(&dir), InputRead::Waiting);

        std::fs::write(input_path(&dir), "not json").expect("seed bad json");
        assert_eq!(read_input(&dir), refused("Workflow input must be JSON."));

        std::fs::write(input_path(&dir), "x".repeat(MAX_INPUT_BYTES + 1)).expect("seed oversize");
        assert_eq!(read_input(&dir), refused("Workflow input exceeds 8 KB."));

        std::fs::create_dir(input_path(&dir)).expect("seed a directory");
        assert_eq!(
            read_input(&dir),
            refused("Place a regular JSON file at the input path.")
        );

        #[cfg(unix)]
        {
            let _ = std::fs::remove_dir_all(input_path(&dir));
            let target = dir.join("elsewhere.json");
            std::fs::write(&target, "{}").expect("symlink target");
            std::os::unix::fs::symlink(&target, input_path(&dir)).expect("symlink input");
            assert_eq!(
                read_input(&dir),
                refused("Place a regular JSON file at the input path.")
            );
            assert!(!input_path(&dir).exists(), "the symlink itself is removed");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn grant_status_filters_to_output_and_failed_events() {
        let mut outputs = HashSet::new();
        outputs.insert("out-1".to_string());
        assert_eq!(
            grant_status(None, &outputs),
            json!({ "status": "awaiting_input" })
        );
        let run = json!({
            "id": "run-1",
            "status": "running",
            "events": [
                { "nodeId": "field-1", "status": "succeeded", "output": 1 },
                { "nodeId": "out-1", "status": "succeeded", "output": 2 },
                { "nodeId": "field-1", "status": "failed", "error": "boom" },
            ],
        });
        let status = grant_status(Some(&run), &outputs);
        assert_eq!(status["runId"], "run-1");
        assert_eq!(status["events"].as_array().expect("events").len(), 2);
    }
}
