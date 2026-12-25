//! The whole way, on a home made for the test: transcripts in, messages out.

use std::{fs, io::Write, path::PathBuf};

use kepler_agent_history::{
    report::Author,
    score::scores,
    store::{Settings, Store},
    Kind,
};
use serde_json::{json, Value};

struct Place {
    home: PathBuf,
    store: Store,
}

impl Place {
    fn new(name: &str, settings: Value) -> Self {
        let home =
            std::env::temp_dir().join(format!("kepler-history-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&home);
        let store = Store::open(&home.join("kept")).expect("store");
        serde_json::from_value::<Settings>(settings.clone()).expect("settings");
        fs::write(home.join("kept/settings.json"), settings.to_string()).expect("settings");
        Self { home, store }
    }

    fn write(&self, session: &str, records: &[Value]) {
        let folder = self.home.join(".claude/projects/work");
        fs::create_dir_all(&folder).expect("folder");
        let file = folder.join(format!("{session}.jsonl"));
        let mut file = fs::OpenOptions::new()
            .append(true)
            .create(true)
            .open(file)
            .expect("file");
        for record in records {
            let mut record = record.clone();
            record["sessionId"] = json!(session);
            writeln!(file, "{record}").expect("line");
        }
    }

    fn kept(&self) -> String {
        fs::read_to_string(self.home.join("kept/events.jsonl")).unwrap_or_default()
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.home);
    }
}

fn at(minute: u32) -> String {
    format!("2026-03-01T10:{minute:02}:00.000Z")
}

fn typed(id: &str, minute: u32, folder: &str, words: &str) -> Value {
    json!({"type": "user", "uuid": id, "timestamp": at(minute), "cwd": folder, "promptSource": "typed",
        "message": {"role": "user", "content": words}})
}

fn bash(id: &str, minute: u32, folder: &str, command: &str) -> Value {
    json!({"type": "assistant", "uuid": id, "timestamp": at(minute), "cwd": folder,
        "message": {"content": [{"type": "tool_use", "id": format!("call-{id}"), "name": "Bash", "input": {"command": command}}]}})
}

fn result(id: &str, minute: u32, folder: &str, output: &str, failed: bool) -> Value {
    json!({"type": "user", "uuid": format!("{id}-result"), "timestamp": at(minute), "cwd": folder,
        "message": {"content": [{"type": "tool_result", "tool_use_id": format!("call-{id}"), "content": output, "is_error": failed}]}})
}

fn open() -> Value {
    json!({"machine": "desk", "policy": {"text": ["/work"], "private": ["clinic"], "privateWords": ["Acme"], "signatures": ["^From (t[0-9a-z]+)\\b"]}})
}

#[test]
fn a_message_counts_once_and_knows_its_answer() {
    let place = Place::new("once", open());
    place.write(
        "aaaa",
        &[
            typed("a1", 0, "/work/shop", "Fix the shop"),
            bash("a2", 1, "/work/shop", "hc send t2 \"is the test green?\""),
            typed("a3", 9, "/work/shop", "<hc from=\"t2\">yes, 12 of 12</hc>"),
        ],
    );
    let words =
        "<pasted_content id=\"1\">\n<hc from=\"t1\">is the test green?</hc>\n</pasted_content>";
    place.write("bbbb", &[
        json!({"type": "queue-operation", "operation": "enqueue", "timestamp": at(1), "content": words}),
        json!({"type": "queue-operation", "operation": "remove", "timestamp": at(2), "content": words}),
        json!({"type": "attachment", "uuid": "b1", "timestamp": at(2), "cwd": "/work/shop",
            "attachment": {"type": "queued_command", "commandMode": "prompt", "source_uuid": "q1", "prompt": words}}),
        json!({"type": "api-request-blob", "hash": "x", "message": {"role": "user", "content": words}}),
        bash("b2", 8, "/work/shop", "hc send t1 'yes, 12 of 12' | tail -1"),
    ]);
    let history = place.store.collect(&place.home).expect("read");
    let told: Vec<_> = history
        .messages
        .iter()
        .map(|m| {
            (
                m.from.as_deref(),
                m.to.as_deref(),
                m.text.as_deref(),
                m.arrived,
                m.answered_after,
            )
        })
        .collect();
    assert_eq!(
        told,
        [
            (
                Some("desk/t1"),
                Some("desk/t2"),
                Some("is the test green?"),
                true,
                Some(7 * 60)
            ),
            (
                Some("desk/t2"),
                Some("desk/t1"),
                Some("yes, 12 of 12"),
                true,
                None
            ),
        ]
    );
    assert_eq!(history.pairs().len(), 1);

    // Nothing is new, and then one line is, of which only a half is there at first.
    let before = place.kept();
    place.store.collect(&place.home).expect("again");
    assert_eq!(place.kept(), before);
    let file = place.home.join(".claude/projects/work/aaaa.jsonl");
    let mut late = typed(
        "a4",
        20,
        "/work/shop",
        "<hc from=\"t2\">one more thing</hc>",
    );
    late["sessionId"] = json!("aaaa");
    let late = late.to_string();
    let (half, rest) = late.split_at(90);
    let mut file = fs::OpenOptions::new()
        .append(true)
        .open(file)
        .expect("file");
    file.write_all(half.as_bytes()).expect("half");
    assert_eq!(
        place
            .store
            .collect(&place.home)
            .expect("half")
            .messages
            .len(),
        2
    );
    writeln!(file, "{rest}").expect("rest");
    assert_eq!(
        place
            .store
            .collect(&place.home)
            .expect("whole")
            .messages
            .len(),
        3
    );
}

#[test]
fn no_key_is_written_and_a_closed_folder_gives_numbers_alone() {
    let place = Place::new("closed", open());
    // Put together here, so that no scanner takes them for real ones.
    let keys = [
        ["gh", "p_", "0Ab1Cd2Ef3Gh4Ij5Kl6Mn7Op"].concat(),
        ["whs", "ec_", "0Ab1Cd2Ef3Gh4Ij5Kl6Mn7Op"].concat(),
    ];
    place.write(
        "aaaa",
        &[
            typed("a1", 0, "/work/shop", &format!("the key is {}", keys[0])),
            bash(
                "a2",
                1,
                "/work/shop",
                &format!("hc send far/t9 'use {}'", keys[1]),
            ),
            bash(
                "a3",
                2,
                "/work/shop",
                "hc send far/t9 'the invoice of acme'",
            ),
            bash(
                "a4",
                3,
                "/work/shop",
                "hc send t3 'what does the patient have?'",
            ),
            typed("a5", 6, "/work/shop", "<hc from=\"t3\">a sore throat</hc>"),
        ],
    );
    place.write(
        "cccc",
        &[
            typed(
                "c1",
                4,
                "/work/clinic-site",
                "<hc from=\"t1\">what does the patient have?</hc>",
            ),
            bash("c2", 5, "/work/clinic-site", "hc send t1 'a sore throat'"),
        ],
    );
    place.write("dddd", &[typed("d1", 4, "/elsewhere", "private words")]);
    let history = place.store.collect(&place.home).expect("read");
    let kept = place.kept();
    for secret in [
        &keys[0],
        &keys[1],
        "invoice",
        "patient",
        "throat",
        "private words",
    ] {
        assert!(!kept.contains(secret), "{secret} is in the file");
    }
    assert!(kept.contains("the key is [REDACTED"));
    assert_eq!(history.messages.len(), 4);
    assert_eq!(
        history.messages[2].letters,
        Some("what does the patient have?".len())
    );

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |name: &str| {
            fs::metadata(place.home.join(name))
                .expect("there")
                .permissions()
                .mode()
                & 0o777
        };
        assert_eq!(
            (
                mode("kept"),
                mode("kept/events.jsonl"),
                mode("kept/state.json")
            ),
            (0o700, 0o600, 0o600)
        );
    }
}

#[test]
fn words_kept_before_their_session_closed_are_taken_out() {
    let place = Place::new("later", open());
    place.write("aaaa", &[typed("a1", 0, "/work/shop", "a harmless line")]);
    place.store.collect(&place.home).expect("read");
    assert!(place.kept().contains("a harmless line"));
    place.write("aaaa", &[typed("a2", 1, "/work/clinic-site", "more")]);
    place.store.collect(&place.home).expect("read");
    assert!(!place.kept().contains("a harmless line"));
}

#[test]
fn an_order_is_of_a_person_only_when_nothing_says_otherwise() {
    let place = Place::new("orders", open());
    place.write(
        "aaaa",
        &[
            typed("a1", 0, "/work/shop", "The first words of the session"),
            typed("a2", 1, "/work/shop", "Now fix the door"),
            typed("a3", 2, "/work/shop", "From t9: the door is mine"),
            typed("a4", 3, "/work/shop", "Save where you are"),
            typed("a5", 4, "/work/shop", "Save where you are"),
            typed("a6", 5, "/work/shop", "Save where you are"),
        ],
    );
    let history = place.store.collect(&place.home).expect("read");
    let authors: Vec<_> = history.words.iter().map(|words| words.author).collect();
    assert_eq!(
        authors,
        [
            Author::Unknown,
            Author::Person,
            Author::Program,
            Author::Program,
            Author::Program
        ]
    );
    assert_eq!(history.messages[0].from.as_deref(), Some("?/t9"));
}

#[test]
fn turns_commits_and_errors_are_read() {
    let place = Place::new("work", open());
    place.write("aaaa", &[
        bash("a1", 1, "/work/shop", "git add a && git commit -m 'a door'"),
        result("a1", 1, "/work/shop", "[main 1a2b3c4] a door\n 1 file changed", false),
        bash("a2", 2, "/work/shop", "git commit -m 'nothing'"),
        result("a2", 2, "/work/shop", "nothing to commit", true),
        json!({"type": "system", "subtype": "turn_duration", "uuid": "a3", "timestamp": at(3), "cwd": "/work/shop", "durationMs": 125_000}),
    ]);
    place.store.collect(&place.home).expect("read");
    let events = place.store.events().expect("events");
    let told: Vec<_> = events
        .iter()
        .map(|e| (e.kind, e.what.as_deref(), e.seconds))
        .collect();
    assert_eq!(
        told,
        [
            (Kind::Commit, Some("1a2b3c4"), None),
            (Kind::ToolError, Some("Bash"), None),
            (Kind::Turn, None, Some(125)),
        ]
    );
}

#[test]
fn the_same_words_to_two_agents_do_not_make_them_one() {
    let place = Place::new("both", open());
    let words = "stop the builds until ten";
    let wrote = format!("for t in far/t9 t2; do hc send $t '{words}'; done");
    place.write("aaaa", &[bash("a1", 1, "/work/shop", &wrote)]);
    let tagged = |id, minute, words: &str| {
        typed(
            id,
            minute,
            "/work/shop",
            &format!("<hc from=\"far/t9\">{words}</hc>"),
        )
    };
    place.write(
        "bbbb",
        &[
            typed(
                "b1",
                2,
                "/work/shop",
                &format!("<hc from=\"t1\">{words}</hc>"),
            ),
            tagged("b2", 3, "all quiet here"),
        ],
    );
    let history = place.store.collect(&place.home).expect("read");
    let told: Vec<_> = history
        .messages
        .iter()
        .map(|m| (m.from.as_deref(), m.to.as_deref(), m.arrived))
        .collect();
    assert_eq!(
        told,
        [
            (Some("desk/t1"), Some("far/t9"), false),
            (Some("desk/t1"), Some("desk/t2"), true),
            (Some("far/t9"), Some("desk/t2"), true),
        ]
    );
}

#[test]
fn every_agent_is_measured_the_same_way_and_a_gap_is_not_a_zero() {
    let mut settings = open();
    settings["leads"] = json!(["desk/t1"]);
    let place = Place::new("score", settings.clone());
    let ledger = place.home.join("requests.json");
    settings["requests"] = json!({"file": ledger, "closed": ["proven"]});
    let votes = place.home.join("votes.jsonl");
    settings["votes"] =
        json!({"file": votes, "agent": "who", "vote": "vote", "day": "day", "id": "id"});
    fs::write(place.home.join("kept/settings.json"), settings.to_string()).expect("settings");
    let ask = |state: &str, changed: &str, proof: &str| {
        let one = json!({"text": "a door", "owner": "t2", "state": state, "when": "2026-03-01T10:00:00Z",
            "changed": changed, "proof": proof, "project": "shop"});
        // Closed by a word alone: without a proof it is still open.
        let two = json!({"text": "a wall", "owner": "t2", "state": "proven", "when": "2026-03-01T10:00:00Z"});
        fs::write(
            &ledger,
            json!({"items": {"r1": one, "r2": two}}).to_string(),
        )
        .expect("ledger");
    };
    fs::write(&votes, "{\"id\":1,\"who\":\"t2\",\"vote\":9,\"day\":\"2026-03-01\"}\n{\"id\":2,\"vote\":3,\"day\":\"2026-03-01\"}\n")
        .expect("votes");
    place.write(
        "aaaa",
        &[bash("a1", 1, "/work/shop", "hc send t2 'make a door'")],
    );
    place.write(
        "bbbb",
        &[
            typed("b1", 2, "/work/shop", "<hc from=\"t1\">make a door</hc>"),
            typed("b2", 3, "/work/shop", "And paint it"),
            typed(
                "b3",
                4,
                "/work/shop",
                "<hc from=\"far/t9\">are you there?</hc>",
            ),
            bash("b4", 5, "/work/shop", "false"),
            result("b4", 5, "/work/shop", "no", true),
        ],
    );
    ask("proven", "2026-03-01T10:30:00Z", "seen open and shut");
    place.store.collect(&place.home).expect("read");
    ask("open", "2026-03-01T11:00:00Z", "");
    let history = place.store.collect(&place.home).expect("read");

    let day = |day: &str| day.parse().expect("time");
    let day = (day("2026-03-01T00:00:00Z"), day("2026-03-02T00:00:00Z"));
    let scores = scores(
        &history,
        day,
        &["desk".to_string()].into(),
        &["desk/t1".to_string()],
    );
    let of = |agent: &str| {
        scores
            .iter()
            .find(|score| score.agent == agent)
            .expect(agent)
    };
    let door = of("desk/t2");
    let told = [
        &door.orders,
        &door.closed,
        &door.reopened,
        &door.proof,
        &door.unanswered,
        &door.errors,
        &door.votes,
    ];
    assert_eq!(
        told.map(|measure| measure.value),
        [
            Some(2.0),
            Some(1.0),
            Some(1.0),
            Some(1800.0),
            Some(2.0),
            Some(1.0),
            Some(9.0)
        ]
    );
    assert_eq!(door.closed.events[0].text.as_deref(), Some("a door"));
    // Nobody reads that machine, and nobody asked the other one for anything in the ledger.
    assert_eq!(
        (of("far/t9").errors.value, of("far/t9").unanswered.value),
        (None, None)
    );
    assert_eq!(
        (of("desk/t1").errors.value, of("desk/t1").closed.value),
        (Some(0.0), None)
    );
}
