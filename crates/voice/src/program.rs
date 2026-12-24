//! A voice from another program, for example one that asks a service: it gets a sentence on its standard input
//! and writes raw 32-bit float audio, one channel, at the rate of the local voice.
//!
//! The sentence may leave the machine, so the service sends one only while the conversation used no tool
//! outside `open_tools`. Whatever goes wrong here, the local voice says the sentence.

use std::io::{Read, Write};
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

#[derive(Debug, PartialEq, Eq)]
pub enum Failure {
    /// It said no, or gave no sound.
    Refused,
    /// It did not end in time: the next sentences should not wait for it either.
    Late,
}

/// The longest sentence that is given away, and how many letters in a stretch of time.
const SENTENCE: usize = 400;
const LETTERS: usize = 6_000;
const STRETCH: Duration = Duration::from_secs(600);
/// The most sound for one sentence: a minute, at four bytes a sample.
const SOUND: u64 = 60 * crate::kokoro::RATE as u64 * 4;

/// How much was given to the program lately. Over the limit the local voice speaks: an agent that talks without end
/// must not send it all away, nor use up a service.
#[derive(Default)]
pub struct Given {
    begun: Option<Instant>,
    letters: usize,
}

impl Given {
    pub fn allows(&mut self, sentence: &str, now: Instant) -> bool {
        let letters = sentence.chars().count();
        if self
            .begun
            .is_none_or(|begun| now.duration_since(begun) >= STRETCH)
        {
            (self.begun, self.letters) = (Some(now), 0);
        }
        if letters > SENTENCE || self.letters + letters > LETTERS {
            return false;
        }
        self.letters += letters;
        true
    }
}

/// Whether what a tool gives back may be said by a program that sends it away. A name ends where the tool's
/// name ends or at `__`, so `mcp__mail` does not open `mcp__mailbox`.
pub fn is_open(open_tools: &[String], tool: &str) -> bool {
    open_tools.iter().any(|open| {
        tool.strip_prefix(open.as_str())
            .is_some_and(|rest| !open.is_empty() && (rest.is_empty() || rest.starts_with("__")))
    })
}

/// An empty sentence while the agent still thinks: the program renews what it needs, such as a permission.
pub fn get_ready(line: &[String]) {
    if line.is_empty() {
        return;
    }
    let line = line.to_vec();
    thread::spawn(move || drop(speak(&line, "", Duration::from_secs(20))));
}

pub fn speak(line: &[String], sentence: &str, limit: Duration) -> Result<Vec<f32>, Failure> {
    let (program, arguments) = line.split_first().ok_or(Failure::Refused)?;
    let mut child = Command::new(program)
        .args(arguments)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        // Its own group, so what it started ends with it.
        .process_group(0)
        .spawn()
        .map_err(|_| Failure::Refused)?;
    let group = child.id() as libc::pid_t;
    let (mut input, output) = (child.stdin.take(), child.stdout.take());
    let sentence = sentence.to_string();
    let (done, sound) = mpsc::channel();
    thread::spawn(move || {
        if let Some(input) = input.as_mut() {
            let _ = input.write_all(sentence.as_bytes());
        }
        drop(input);
        let mut bytes = vec![];
        let read = output.map(|o| o.take(SOUND + 1).read_to_end(&mut bytes));
        let _ = done.send(matches!(read, Some(Ok(_))).then_some(bytes));
    });
    let end = Instant::now() + limit;
    let bytes = sound.recv_timeout(limit);
    let too_much = matches!(&bytes, Ok(Some(b)) if b.len() as u64 > SOUND);
    // It may close its output and go on: its end is waited for no longer than its sound.
    let mut ended = None;
    while bytes.is_ok() && !too_much && ended.is_none() && Instant::now() < end {
        ended = child.try_wait().ok().flatten();
        if ended.is_none() {
            thread::sleep(Duration::from_millis(5));
        }
    }
    let Some(ended) = ended else {
        // SAFETY: a signal to the group of a child that was not waited for, so its number is still its own.
        unsafe { libc::kill(-group, libc::SIGKILL) };
        let _ = child.wait();
        return Err(if too_much {
            Failure::Refused
        } else {
            Failure::Late
        });
    };
    match bytes {
        Ok(Some(bytes)) if ended.success() && bytes.len() >= 4 => Ok(crate::audio::samples(&bytes)),
        _ => Err(Failure::Refused),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shell(script: &str) -> Vec<String> {
        ["sh", "-c", script].map(String::from).to_vec()
    }

    #[test]
    fn the_sound_of_the_program_comes_back() {
        // "abcd" is one float.
        let sound = speak(&shell("cat"), "abcdabcd", Duration::from_secs(5)).unwrap();
        assert_eq!(sound, vec![f32::from_le_bytes(*b"abcd"); 2]);
    }

    #[test]
    fn a_refusal_or_silence_leaves_the_sentence_to_the_local_voice() {
        let limit = Duration::from_secs(5);
        for script in ["cat; exit 3", "true", "exit 4"] {
            assert_eq!(speak(&shell(script), "abcd", limit), Err(Failure::Refused));
        }
        assert_eq!(
            speak(&["/no/such".into()], "a", limit),
            Err(Failure::Refused)
        );
        assert_eq!(speak(&[], "a", limit), Err(Failure::Refused));
    }

    #[test]
    fn a_slow_program_ends_with_what_it_started() {
        let begun = Instant::now();
        let slow = speak(
            &shell("sleep 20 & sleep 20"),
            "a",
            Duration::from_millis(200),
        );
        assert_eq!(slow, Err(Failure::Late));
        assert!(begun.elapsed() < Duration::from_secs(5));
        // Its sound is over and it stays.
        let begun = Instant::now();
        let stays = shell("printf abcd; exec >&- 2>&-; sleep 20");
        let stayed = speak(&stays, "a", Duration::from_millis(500));
        assert_eq!(stayed, Err(Failure::Late));
        assert!(begun.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn a_sound_without_end_is_refused() {
        let endless = speak(&shell("cat /dev/zero"), "a", Duration::from_secs(20));
        assert_eq!(endless, Err(Failure::Refused));
    }

    #[test]
    fn a_long_sentence_and_too_many_of_them_stay_here() {
        let (mut given, now) = (Given::default(), Instant::now());
        assert!(!given.allows(&"a".repeat(SENTENCE + 1), now));
        let sentence = "ü".repeat(SENTENCE);
        for _ in 0..LETTERS / SENTENCE {
            assert!(given.allows(&sentence, now));
        }
        assert!(!given.allows("a", now));
        assert!(given.allows("a", now + STRETCH));
    }

    #[test]
    fn only_the_named_tools_are_open() {
        let open = ["mcp__kepler".to_string(), String::new()];
        assert!(is_open(&open, "mcp__kepler"));
        assert!(is_open(&open, "mcp__kepler__status"));
        for tool in ["mcp__keplerish__x", "mcp__office__mail", "Read", "Bash", ""] {
            assert!(!is_open(&open, tool), "{tool}");
        }
        assert!(!is_open(&[], "Bash"));
    }
}
