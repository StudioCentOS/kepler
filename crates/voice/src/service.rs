//! Joins the pieces: one loop owns the state, and threads own the microphone, the recognisers, the voice,
//! the agent and the socket.

use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Write};
use std::os::fd::AsRawFd;
use std::os::unix::net::{UnixListener, UnixStream};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, SyncSender};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use kepler_desktop_control as desktop;
use kepler_voice::audio::{self, Speaker};
use kepler_voice::brain::{self, Brain, Said};
use kepler_voice::config::Config;
use kepler_voice::engines::{self, Recogniser, SpeechDetector, Voice};
use kepler_voice::gate::{self, Verdict};
use kepler_voice::hands;
use kepler_voice::kokoro;
use kepler_voice::peer;
use kepler_voice::phrase::{Heard, Phrases, FRAME, RATE};
use kepler_voice::program::{self, Failure};
use kepler_voice::session::{Began, Do, Phase, Session};
use kepler_voice::speech::Sentences;
use kepler_voice::words::{self, Language};
use serde_json::{json, Value};

/// The large models leave the memory after this long without a request.
const IDLE: Duration = Duration::from_secs(300);

/// Requests kept for the console.
const PAST: usize = 40;

enum Event {
    PhraseStarted,
    PhraseEnded(Vec<f32>),
    /// How loud the room is, from 0 to 1, while somebody is expected to speak.
    Level(f32),
    Text {
        began: Began,
        text: String,
    },
    /// The voice said everything it was given, up to this silence number.
    Silence(usize),
    Brain(usize, Said),
    Fallback(usize, Option<String>),
    Command(String, SyncSender<String>),
    Watch(UnixStream),
    Problem(String),
}

// ---- Ears ----

fn start_microphone(
    config: &Config,
    environment: &ort::environment::Environment,
    open: Arc<AtomicBool>,
    measured: Arc<AtomicBool>,
    events: Sender<Event>,
) -> Result<(), String> {
    let mut detector = SpeechDetector::new(environment, &config.models)?;
    let mut phrases = Phrases::new(config.end_silence_seconds);
    audio::listen(config.microphone.clone(), open, move |frame| {
        let probability = detector.probability(frame).unwrap_or(0.0);
        if measured.load(Ordering::Relaxed) {
            let _ = events.send(Event::Level(audio::level(frame)));
        }
        let _ = match phrases.push(frame, probability) {
            Heard::Nothing => Ok(()),
            Heard::Started => events.send(Event::PhraseStarted),
            Heard::Phrase(samples) => events.send(Event::PhraseEnded(samples)),
        };
    });
    Ok(())
}

fn recogniser(config: &Config) -> Result<Recogniser, String> {
    Recogniser::new(
        &config.models.join("ear.bin"),
        &config.language,
        &Language::load(&config.language).hint(&config.names, &config.vocabulary),
    )
}

/// A phrase, and how it began.
type Phrase = (Began, Vec<f32>);

fn start_ear(config: &Config, events: Sender<Event>) -> Result<Sender<Phrase>, String> {
    let mut ear = recogniser(config)?;
    let (sender, phrases) = mpsc::channel::<Phrase>();
    thread::spawn(move || {
        for (began, samples) in phrases {
            let text = ear.text(&samples).unwrap_or_else(|e| {
                let _ = events.send(Event::Problem(e));
                String::new()
            });
            if events.send(Event::Text { began, text }).is_err() {
                return;
            }
        }
    });
    Ok(sender)
}

// ---- Voice ----

/// How long a sentence waits for the voice program, and how long that one rests after it was late.
const PROGRAM_LIMIT: Duration = Duration::from_secs(4);
const PROGRAM_REST: Duration = Duration::from_secs(60);
/// A conversation that saw something private ends after this long without a request.
const PRIVATE_FOR: Duration = Duration::from_secs(300);

enum Speech {
    /// Whether a program that sends it away may say it.
    Words(usize, String, bool),
    Chime(usize, bool),
    Warm,
}

struct Mouth {
    to_voice: Sender<Speech>,
    speaker: Speaker,
    /// Goes up at every stop: older sentences are dropped.
    turn: Arc<AtomicUsize>,
    waiting: Arc<AtomicUsize>,
}

impl Mouth {
    fn start(
        config: &Config,
        environment: Arc<ort::environment::Environment>,
        events: Sender<Event>,
    ) -> Self {
        let (to_voice, speeches) = mpsc::channel::<Speech>();
        let (to_speaker, sounds) = mpsc::sync_channel::<(usize, Vec<f32>)>(2);
        let mouth = Self {
            to_voice,
            speaker: Speaker::default(),
            turn: Arc::default(),
            waiting: Arc::default(),
        };
        let (turn, config_voice, problems) = (mouth.turn.clone(), config.clone(), events.clone());
        thread::spawn(move || {
            let mut voice: Option<Voice> = None;
            let mut late: Option<Instant> = None;
            let mut given = program::Given::default();
            loop {
                let speech = match speeches.recv_timeout(IDLE) {
                    Ok(speech) => speech,
                    Err(RecvTimeoutError::Timeout) => {
                        voice = None;
                        continue;
                    }
                    Err(RecvTimeoutError::Disconnected) => return,
                };
                let c = &config_voice;
                if let Speech::Words(number, words, true) = &speech {
                    let rested = late.is_none_or(|since| since.elapsed() > PROGRAM_REST);
                    if *number == turn.load(Ordering::SeqCst)
                        && !c.voice_program.is_empty()
                        && rested
                        && given.allows(words, Instant::now())
                    {
                        match program::speak(&c.voice_program, words, PROGRAM_LIMIT) {
                            Ok(sound) => {
                                if to_speaker.send((*number, sound)).is_err() {
                                    return;
                                }
                                continue;
                            }
                            Err(Failure::Late) => late = Some(Instant::now()),
                            Err(Failure::Refused) => {}
                        }
                    }
                }
                if voice.is_none() && !matches!(speech, Speech::Chime(..)) {
                    match Voice::new(&environment, &c.models, &c.voice, &c.language, c.speed) {
                        Ok(loaded) => voice = Some(loaded),
                        Err(e) => drop(problems.send(Event::Problem(e))),
                    }
                }
                let sound = match speech {
                    Speech::Warm => continue,
                    Speech::Chime(number, up) => (number, audio::chime(up, kokoro::RATE)),
                    Speech::Words(number, ..) if number != turn.load(Ordering::SeqCst) => {
                        (number, vec![])
                    }
                    Speech::Words(number, words, _) => {
                        let spoken = voice.as_mut().map_or(Ok(vec![]), |v| v.speak(&words));
                        (
                            number,
                            spoken.unwrap_or_else(|e| {
                                let _ = problems.send(Event::Problem(e));
                                vec![]
                            }),
                        )
                    }
                };
                if to_speaker.send(sound).is_err() {
                    return;
                }
            }
        });
        let (turn, waiting, speaker) = (
            mouth.turn.clone(),
            mouth.waiting.clone(),
            mouth.speaker.clone(),
        );
        let (line, volume) = (config.speaker.clone(), config.volume);
        thread::spawn(move || {
            let mut open = None;
            for (number, sound) in sounds {
                if number == turn.load(Ordering::SeqCst) && !sound.is_empty() {
                    if open.as_ref().is_none_or(|(old, _)| *old != number) {
                        open = speaker
                            .start(&line)
                            .map_err(|e| events.send(Event::Problem(e)))
                            .ok()
                            .map(|input| (number, input));
                    }
                    if let Some((_, input)) = open.as_mut() {
                        if audio::write_samples(input, &sound, volume).is_err() {
                            open = None;
                        }
                    }
                }
                if waiting.fetch_sub(1, Ordering::SeqCst) == 1 {
                    open = None; // Closes the pipe: the speaker plays the rest and ends.
                    speaker.finish();
                    if events.send(Event::Silence(number)).is_err() {
                        return;
                    }
                }
            }
        });
        mouth
    }

    fn send(&self, make: impl FnOnce(usize) -> Speech) {
        self.waiting.fetch_add(1, Ordering::SeqCst);
        let _ = self.to_voice.send(make(self.turn.load(Ordering::SeqCst)));
    }

    fn stop(&self) {
        self.turn.fetch_add(1, Ordering::SeqCst);
        self.speaker.stop();
    }

    fn silent(&self, number: usize) -> bool {
        number == self.turn.load(Ordering::SeqCst) && self.waiting.load(Ordering::SeqCst) == 0
    }
}

// ---- Socket ----

/// Whether the program at the other end was started by this service, that is by the agent.
fn is_ours(socket: &UnixStream) -> bool {
    let mut peer = libc::ucred {
        pid: 0,
        uid: 0,
        gid: 0,
    };
    let mut size = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    // SAFETY: `peer` and `size` are valid for the call and have the type that SO_PEERCRED writes.
    let read = unsafe {
        libc::getsockopt(
            socket.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            (&raw mut peer).cast(),
            &raw mut size,
        )
    };
    read != 0 || peer::started_by(peer.pid as u32, std::process::id())
}

fn start_socket(folder: &Path, events: Sender<Event>) -> Result<(), String> {
    let path = folder.join("socket");
    if UnixStream::connect(&path).is_ok() {
        return Err("it is already running".into());
    }
    let _ = std::fs::remove_file(&path);
    let listener = UnixListener::bind(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    thread::spawn(move || {
        for mut socket in listener.incoming().map_while(Result::ok) {
            let _ = socket.set_read_timeout(Some(Duration::from_secs(2)));
            let mut line = String::new();
            if BufReader::new(&socket).read_line(&mut line).is_err() {
                continue;
            }
            let line = line.trim().to_string();
            if line == "watch" {
                let _ = socket.set_write_timeout(Some(Duration::from_millis(200)));
                if events.send(Event::Watch(socket)).is_err() {
                    return;
                }
                continue;
            }
            let answer = if line != "status" && is_ours(&socket) {
                "the agent cannot command its own voice".to_string()
            } else {
                let (reply, wait) = mpsc::sync_channel(1);
                if events.send(Event::Command(line, reply)).is_err() {
                    return;
                }
                wait.recv_timeout(Duration::from_secs(2))
                    .unwrap_or_default()
            };
            let _ = writeln!(socket, "{answer}");
        }
    });
    Ok(())
}

// ---- The loop ----

enum Question {
    Tool { id: String, input: Value },
    Desktop(Vec<String>),
}

struct Service {
    config: Config,
    language: Language,
    events: Sender<Event>,
    /// Cards on the screen: each gets the state at every change.
    watchers: Vec<UnixStream>,
    /// Asks the microphone for its level: a card is there and it listens.
    measured: Arc<AtomicBool>,
    /// What was asked and answered, for the console. In memory only, the last ones.
    past: VecDeque<Value>,
    begun: Instant,
    session: Session,
    microphone: Arc<AtomicBool>,
    ear: Sender<Phrase>,
    mouth: Mouth,
    brain: Option<Brain>,
    /// Counts the agents started: the last words of a replaced one are recognised and dropped.
    brain_number: usize,
    conversation: Option<String>,
    /// The last request since the agent used a tool outside `open_tools`: what it says stays on this machine.
    private: Option<Instant>,
    /// This conversation has read something private: nothing it says may go out to be looked up.
    read_private: bool,
    /// The agent was given a request and did not say it finished.
    busy: bool,
    /// The turn that was stopped still has to end, until then what comes belongs to it.
    stopping: Option<Instant>,
    /// A request that waits for the stopped turn to end.
    next: Option<String>,
    sentences: Sentences,
    said: bool,
    acted: bool,
    question: Option<Question>,
    /// The request on the card is not in the console yet.
    open: bool,
    fallback_number: usize,
    card: Value,
}

impl Service {
    fn now(&self) -> u64 {
        self.begun.elapsed().as_millis() as u64
    }

    fn show(&mut self, changes: &[(&str, Value)]) {
        for (key, value) in changes {
            self.card[*key] = value.clone();
        }
        self.card["phase"] = json!(match self.session.phase {
            Phase::Asleep => "asleep",
            Phase::Listening => "listening",
            Phase::Working => "working",
            Phase::Asking => "asking",
        });
        self.card["muted"] = json!(!self.microphone.load(Ordering::Relaxed));
        self.card["speaking"] = json!(self.session.speaking());
        self.tell(&self.card.to_string());
        let listening = matches!(self.session.phase, Phase::Listening | Phase::Asking);
        self.measured
            .store(listening && !self.watchers.is_empty(), Ordering::Relaxed);
    }

    fn tell(&mut self, line: &str) {
        self.watchers
            .retain_mut(|watcher| writeln!(watcher, "{line}").is_ok());
    }

    /// Puts the request that ended in the console. A stopped one keeps what was already said.
    fn remember(&mut self) {
        if self.card["heard"] == "" || !std::mem::take(&mut self.open) {
            return;
        }
        if self.past.len() == PAST {
            self.past.pop_front();
        }
        self.past
            .push_back(json!({ "heard": self.card["heard"], "answer": self.card["answer"] }));
        let line = json!({ "past": self.past }).to_string();
        self.tell(&line);
    }

    fn say(&mut self, sentence: String) {
        self.said = true;
        let shown = self.card["answer"].as_str().unwrap_or_default();
        let shown = format!("{shown} {sentence}").trim().to_string();
        self.session.speech_started();
        let open = self.private.is_none();
        self.mouth.send(|turn| Speech::Words(turn, sentence, open));
        self.show(&[("answer", json!(shown))]);
    }

    fn chime(&mut self, up: bool) {
        self.mouth.send(|turn| Speech::Chime(turn, up));
    }

    fn brain(&mut self) -> Result<&mut Brain, String> {
        if self.brain.is_none() {
            self.brain_number += 1;
            let number = self.brain_number;
            let own = self
                .config
                .agent
                .instructions
                .as_ref()
                .map(std::fs::read_to_string);
            let own = own
                .transpose()
                .map_err(|e| format!("the instructions of the agent: {e}"))?
                .unwrap_or_default();
            let rules = brain::instructions(&self.language.prompt, &own, self.config.autonomy);
            let (agent, old) = (&self.config.agent, self.conversation.as_deref());
            let wrap = move |said| Event::Brain(number, said);
            self.brain = Some(Brain::start(
                agent,
                &self.config.secrets,
                &rules,
                old,
                self.events.clone(),
                wrap,
            )?);
        }
        self.brain.as_mut().ok_or_else(|| "no agent".into())
    }

    fn drop_brain(&mut self) {
        self.brain = None;
        self.brain_number += 1;
        self.busy = false;
        self.stopping = None;
    }

    /// The agent remembers what a private tool gave it, so only a new conversation is open again.
    fn forget_private(&mut self) {
        let Some(since) = self.private else { return };
        if since.elapsed() > PRIVATE_FOR && !self.busy && self.stopping.is_none() {
            self.drop_brain();
            (self.conversation, self.private) = (None, None);
            self.read_private = false;
        } else {
            self.private = Some(Instant::now());
        }
    }

    fn submit(&mut self, text: &str) {
        self.sentences = Sentences::default();
        self.remember();
        self.forget_private();
        program::get_ready(&self.config.voice_program);
        (self.said, self.acted, self.open) = (false, false, true);
        self.show(&[
            ("heard", json!(text)),
            ("answer", json!("")),
            ("doing", json!("")),
            ("detail", json!("")),
            ("problem", json!("")),
        ]);
        eprintln!("kepler-voice: request of {} letters", text.chars().count());
        if let Some(name) =
            words::app_to_open(&self.language, self.config.apps.keys(), text).cloned()
        {
            let line = self.config.apps[&name].clone();
            let done = launch(&line).map(|()| self.language.say_with("opened", &name));
            return self.finish_direct(done);
        }
        let action = if self.language.code == "it" {
            desktop::parse(text)
        } else {
            None
        };
        if let Some(action) = action {
            if action.needs_confirmation() {
                let line = action.command();
                return self.ask(
                    self.language.say("close"),
                    line.join(" "),
                    Question::Desktop(line),
                );
            }
            let done = launch(&action.command()).map(|()| self.language.say("done"));
            return self.finish_direct(done);
        }
        if self.stopping.is_some() {
            self.next = Some(text.to_string());
            return;
        }
        self.send_to_brain(text);
    }

    fn send_to_brain(&mut self, text: &str) {
        // A program that died while nobody spoke is started again once.
        let mut sent = self.brain().and_then(|b| b.ask(text));
        if sent.is_err() {
            self.drop_brain();
            sent = self.brain().and_then(|b| b.ask(text));
        }
        match sent {
            Ok(()) => self.busy = true,
            Err(e) => self.fall_back(&e),
        }
    }

    fn finish_direct(&mut self, done: Result<String, String>) {
        match done {
            Ok(sentence) => self.say(sentence),
            Err(e) => {
                self.show(&[("problem", json!(e))]);
                self.say(self.language.say("broken"));
            }
        }
        self.end_turn();
    }

    fn ask(&mut self, what: String, detail: String, question: Question) {
        let now = self.now();
        self.question = Some(question);
        self.session.ask(now);
        let sentence = self.language.say_with("confirm", &what);
        self.show(&[("question", json!(what)), ("detail", json!(detail))]);
        self.say(sentence);
    }

    fn answer(&mut self, yes: bool) {
        self.show(&[
            ("answer", json!("")),
            ("question", json!("")),
            ("detail", json!("")),
        ]);
        match self.question.take() {
            Some(Question::Tool { id, input }) => {
                let refusal = (!yes).then_some("The owner said no. Do not try another way.");
                if let Some(Err(e)) = self.brain.as_mut().map(|b| b.permit(&id, &input, refusal)) {
                    self.fall_back(&e);
                }
            }
            Some(Question::Desktop(line)) => {
                let done = if yes {
                    launch(&line).map(|()| self.language.say("done"))
                } else {
                    Ok(self.language.say("refused"))
                };
                self.finish_direct(done);
            }
            None => {}
        }
    }

    fn end_turn(&mut self) {
        let now = self.now();
        let todo = self.session.turn_ended(self.said, now);
        self.show(&[("doing", json!(""))]);
        self.remember();
        self.perform(todo);
    }

    /// The agent failed: a free model answers, and the owner is told.
    fn fall_back(&mut self, why: &str) {
        eprintln!("kepler-voice: agent: {why}");
        self.drop_brain();
        self.show(&[("problem", json!(why))]);
        let fallback = self.config.fallback.clone();
        let Some((program, arguments)) = fallback.split_first() else {
            self.say(self.language.say("broken"));
            return self.end_turn();
        };
        self.say(self.language.say("fallback"));
        let request = self.card["heard"].as_str().unwrap_or_default();
        let mut command = Command::new(program);
        command
            .args(arguments)
            .arg(format!("{} {request}", self.language.prompt))
            // It answers and does not act: its calls would not pass through the gate.
            .env(
                "OPENCODE_CONFIG_CONTENT",
                r#"{"permissions":[{"action":"*","resource":"*","effect":"deny"}]}"#,
            )
            .stdin(Stdio::null())
            .stderr(Stdio::null());
        let (events, number) = (self.events.clone(), self.fallback_number);
        thread::spawn(move || {
            let output = command.output().ok().filter(|o| o.status.success());
            let answer = output
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                .filter(|t| !t.is_empty());
            let _ = events.send(Event::Fallback(number, answer));
        });
    }

    fn stop(&mut self) {
        self.mouth.stop();
        self.fallback_number += 1;
        self.next = None;
        let refused = "The owner stopped you.";
        let mut failed = false;
        let open = std::mem::take(&mut self.busy) && self.stopping.is_none();
        if let Some(brain) = self.brain.as_mut().filter(|_| open) {
            if let Some(Question::Tool { id, input }) = self.question.take() {
                failed |= brain.permit(&id, &input, Some(refused)).is_err();
            }
            failed |= brain.interrupt().is_err();
            self.stopping = Some(Instant::now());
        }
        if failed {
            self.drop_brain();
        }
        self.remember();
        self.question = None;
        self.show(&[
            ("question", json!("")),
            ("detail", json!("")),
            ("doing", json!("")),
        ]);
    }

    fn perform(&mut self, todo: Vec<Do>) {
        for step in todo {
            match step {
                Do::Listen => {
                    let _ = self.mouth.to_voice.send(Speech::Warm);
                    self.chime(true);
                    self.show(&[
                        ("heard", json!("")),
                        ("answer", json!("")),
                        ("problem", json!("")),
                    ]);
                }
                Do::Submit(text) => self.submit(&text),
                Do::Answer(yes) => self.answer(yes),
                Do::AskAgain => self.say(self.language.say("again")),
                Do::Stop => self.stop(),
                Do::Sleep => {
                    self.chime(false);
                    self.show(&[]);
                }
            }
        }
    }

    fn brain_said(&mut self, said: Said) {
        if let Said::Conversation(id) = said {
            self.conversation = Some(id);
            return;
        }
        // Also while a turn is being stopped: what a tool gave back stays in the conversation.
        match &said {
            Said::Doing { tools, .. } => tools.iter().for_each(|tool| self.used(tool)),
            Said::Permission { tool, .. } => self.used(tool),
            _ => {}
        }
        if self.stopping.is_some() {
            if matches!(said, Said::Done { .. } | Said::Gone) {
                self.stopping = None;
                self.busy = false;
                if said == Said::Gone {
                    self.drop_brain();
                }
                if let Some(text) = self.next.take() {
                    self.send_to_brain(&text);
                }
            } else if let Said::Permission { id, input, .. } = said {
                if let Some(brain) = self.brain.as_mut() {
                    let _ = brain.permit(&id, &input, Some("The owner stopped you."));
                }
            }
            return;
        }
        match said {
            Said::Conversation(_) => {}
            Said::Text(piece) => {
                for sentence in self.sentences.push(&piece) {
                    self.say(sentence);
                }
            }
            Said::Doing { what, .. } => {
                self.acted = true;
                self.show(&[("doing", json!(what))]);
            }
            Said::Permission { id, tool, input } => self.permission(id, &tool, input),
            Said::Done { failed, text } => {
                self.busy = false;
                if let Some(last) = self.sentences.finish() {
                    self.say(last);
                }
                if failed && !self.said {
                    return self.fall_back(&text);
                }
                if self.acted && !self.said {
                    self.say(self.language.say("done"));
                }
                self.end_turn();
            }
            Said::Gone => {
                let working =
                    self.session.phase == Phase::Working || self.session.phase == Phase::Asking;
                self.drop_brain();
                if working {
                    // Perhaps the old conversation cannot be continued: the next one starts clean.
                    self.conversation = None;
                    self.question = None;
                    self.fall_back("the agent ended");
                }
            }
        }
    }

    /// What a tool gives back stays on this machine, unless the owner opened it.
    fn used(&mut self, tool: &str) {
        self.read_private |= gate::reads_private(tool);
        if !program::is_open(&self.config.open_tools, tool) {
            self.private = Some(Instant::now());
        }
    }

    fn permission(&mut self, id: String, tool: &str, mut input: Value) {
        let front = gate::looks_at_the_screen(&self.config, tool, &input)
            .then(hands::front)
            .flatten();
        let verdict = gate::judge_in(
            &self.config,
            self.read_private,
            front.as_ref(),
            tool,
            &input,
        );
        let refusal = match verdict {
            Verdict::Run => {
                input = gate::as_judged(&self.config, tool, &input);
                None
            }
            Verdict::Refuse(why) => Some(self.language.say(&format!("deny.{why}"))),
            Verdict::Ask(kind) => {
                let mut what = self
                    .language
                    .say_with(&format!("action.{kind}"), &gate::question(tool, &input));
                if gate::compound(tool, &input) {
                    what = format!("{what} {}", self.language.say("compound"));
                }
                let detail = input["command"]
                    .as_str()
                    .map_or_else(|| format!("{tool} {input}"), str::to_string);
                return self.ask(
                    what,
                    detail.chars().take(600).collect(),
                    Question::Tool { id, input },
                );
            }
        };
        if let Some(Err(e)) = self
            .brain
            .as_mut()
            .map(|b| b.permit(&id, &input, refusal.as_deref()))
        {
            self.fall_back(&e);
        }
    }

    fn command(&mut self, line: &str) -> String {
        let now = self.now();
        let todo = match line {
            "status" => return self.card.to_string(),
            "tap" => self.session.tap(now),
            "stop" => self.session.stop_all(now),
            "yes" => self.session.answer(true),
            "no" => self.session.answer(false),
            "mute" | "unmute" => {
                self.microphone.store(line == "unmute", Ordering::Relaxed);
                self.show(&[]);
                vec![]
            }
            _ => match line.strip_prefix("ask ") {
                Some(text) => self.session.typed(text.trim(), now),
                None => return format!("unknown command: {line}"),
            },
        };
        self.perform(todo);
        "ok".into()
    }

    fn event(&mut self, event: Event) {
        let now = self.now();
        match event {
            Event::PhraseStarted => self.session.phrase_started(now),
            Event::Level(level) => {
                // Two digits are enough for a moving line.
                self.tell(&format!("{{\"level\":{level:.2}}}"));
            }
            Event::PhraseEnded(samples) => {
                let began = self.session.phrase_ended();
                let _ = self.ear.send((began, samples));
            }
            Event::Text { began, text } => {
                let todo = self.session.heard(&self.language, began, &text, now);
                self.perform(todo);
            }
            Event::Silence(number) => {
                if self.mouth.silent(number) {
                    self.session.speech_ended(now);
                    self.show(&[]);
                }
            }
            Event::Brain(number, said) => {
                if number == self.brain_number {
                    self.brain_said(said);
                }
            }
            Event::Fallback(number, answer) => {
                if number == self.fallback_number {
                    let mut sentences = Sentences::default();
                    let text = answer.unwrap_or_else(|| self.language.say("broken"));
                    let mut all = sentences.push(&text);
                    all.extend(sentences.finish());
                    all.into_iter().for_each(|s| self.say(s));
                    self.end_turn();
                }
            }
            Event::Command(line, reply) => {
                let answer = self.command(&line);
                let _ = reply.send(answer);
            }
            Event::Watch(socket) => {
                self.watchers.push(socket);
                let line = json!({ "past": self.past }).to_string();
                self.tell(&line);
                self.show(&[]);
            }
            Event::Problem(what) => {
                eprintln!("kepler-voice: {what}");
                self.show(&[("problem", json!(what))]);
            }
        }
    }

    fn tick(&mut self) {
        let now = self.now();
        let todo = self.session.tick(now);
        self.perform(todo);
        if self
            .stopping
            .is_some_and(|since| since.elapsed() > Duration::from_secs(5))
        {
            self.drop_brain();
            if let Some(text) = self.next.take() {
                self.send_to_brain(&text);
            }
        }
    }
}

/// Starts a program that outlives this one. One that fails at once did not do it, and "done" would be a lie.
fn launch(line: &[String]) -> Result<(), String> {
    let (program, arguments) = line.split_first().ok_or("an empty command")?;
    let mut command = Command::new(program);
    command
        .args(arguments)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0);
    let mut child = command.spawn().map_err(|e| format!("{program}: {e}"))?;
    for _ in 0..15 {
        match child.try_wait() {
            Ok(Some(end)) if end.success() => return Ok(()),
            Ok(Some(end)) => return Err(format!("{program}: {end}")),
            _ => thread::sleep(Duration::from_millis(20)),
        }
    }
    thread::spawn(move || child.wait());
    Ok(())
}

pub fn run(folder: PathBuf) -> Result<(), String> {
    let config = Config::load()?;
    std::fs::create_dir_all(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    let (events, inbox): (Sender<Event>, Receiver<Event>) = mpsc::channel();
    start_socket(&folder, events.clone())?;
    let environment = Arc::new(engines::runtime(&config.models)?);
    let microphone = Arc::new(AtomicBool::new(true));
    let measured = Arc::new(AtomicBool::new(false));
    start_microphone(
        &config,
        &environment,
        microphone.clone(),
        measured.clone(),
        events.clone(),
    )?;
    let mut service = Service {
        language: Language::load(&config.language),
        session: Session::new(config.names.clone(), config.follow_up_seconds),
        ear: start_ear(&config, events.clone())?,
        mouth: Mouth::start(&config, environment, events.clone()),
        begun: Instant::now(),
        events,
        watchers: vec![],
        measured,
        past: VecDeque::new(),
        microphone,
        brain: None,
        brain_number: 0,
        conversation: None,
        private: None,
        read_private: false,
        busy: false,
        stopping: None,
        next: None,
        sentences: Sentences::default(),
        said: false,
        acted: false,
        question: None,
        open: false,
        fallback_number: 0,
        card: json!({ "heard": "", "answer": "", "doing": "", "question": "", "detail": "", "problem": "" }),
        config,
    };
    // Started now, so the first request does not wait for it.
    if let Err(e) = service.brain().map(|_| ()) {
        eprintln!("kepler-voice: agent: {e}");
    }
    service.show(&[]);
    eprintln!("kepler-voice: guards: {}", service.config.guards());
    eprintln!("kepler-voice: ready");
    loop {
        match inbox.recv_timeout(Duration::from_millis(100)) {
            Ok(event) => service.event(event),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return Ok(()),
        }
        service.tick();
    }
}

fn read_samples(path: &str) -> Result<Vec<f32>, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{path}: {e}"))?;
    Ok(audio::samples(&bytes))
}

/// Every phrase of a sound file: what was heard, what was asked, and how long it took.
pub fn try_file(path: &str) -> Result<String, String> {
    let config = Config::load()?;
    let language = Language::load(&config.language);
    let environment = engines::runtime(&config.models)?;
    let mut detector = SpeechDetector::new(&environment, &config.models)?;
    let mut phrases = Phrases::new(config.end_silence_seconds);
    let mut samples = read_samples(path)?;
    samples.resize(samples.len() + RATE * 2, 0.0);
    let mut ear = recogniser(&config)?;
    let mut found = Vec::new();
    for frame in samples.as_chunks::<FRAME>().0 {
        if let Heard::Phrase(phrase) = phrases.push(frame, detector.probability(frame)?) {
            let begun = Instant::now();
            let text = ear.text(&phrase)?;
            let ms = begun.elapsed().as_millis();
            let request = words::after_wake(&language, &config.names, &text);
            let seconds = phrase.len() as f32 / RATE as f32;
            found.push(json!({ "seconds": seconds, "text": text, "request": request, "ms": ms }));
        }
    }
    Ok(json!(found).to_string())
}

pub fn say_to_file(sentence: &str, path: &str) -> Result<String, String> {
    let config = Config::load()?;
    let environment = engines::runtime(&config.models)?;
    let mut voice = Voice::new(
        &environment,
        &config.models,
        &config.voice,
        &config.language,
        config.speed,
    )?;
    let begun = Instant::now();
    let sound = voice.speak(sentence)?;
    let ms = begun.elapsed().as_millis();
    let mut file = std::fs::File::create(path).map_err(|e| format!("{path}: {e}"))?;
    audio::write_samples(&mut file, &sound, 1.0).map_err(|e| e.to_string())?;
    let seconds = sound.len() as f32 / kokoro::RATE as f32;
    Ok(json!({ "phonemes": voice.phonemes(sentence)?, "seconds": seconds, "ms": ms }).to_string())
}

#[cfg(test)]
mod tests {
    use super::launch;

    #[test]
    fn a_program_that_fails_at_once_is_not_done() {
        let line = |words: &str| words.split(' ').map(str::to_string).collect::<Vec<_>>();
        assert!(launch(&line("false")).is_err());
        assert!(launch(&line("no-such-program-here")).is_err());
        assert!(launch(&line("true")).is_ok());
        assert!(launch(&line("sleep 1")).is_ok(), "still at work");
    }
}
