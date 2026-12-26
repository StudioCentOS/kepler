//! When to listen, when a phrase is a request, and what stops everything. Pure: the caller owns the
//! microphone, the recognisers, the agent and the voice, and does what [`Do`] says.

use crate::words::{self, Language};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// Only the wake name is heard.
    Asleep,
    Listening,
    Working,
    /// Waits for a yes or a no.
    Asking,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Do {
    /// Show and sound that it listens.
    Listen,
    Submit(String),
    Answer(bool),
    AskAgain,
    /// Stop the voice and the agent.
    Stop,
    Sleep,
}

/// What a phrase may do, settled when it began.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Began {
    /// It was being listened to: no name is needed.
    Awaited,
    /// It needs the name.
    Unasked,
    /// The voice was speaking, and this may be the voice itself: the name wakes, "stop" stops, and any other word
    /// is thrown away.
    OverTheVoice,
}

pub struct Session {
    pub phase: Phase,
    names: Vec<String>,
    follow_up: u64,
    until: u64,
    speaking: bool,
    /// Until when what is heard may still be the voice itself.
    echo: u64,
    hearing: bool,
    /// The phrase being heard.
    began: Began,
    asked_again: bool,
}

/// After a tap there is more time to start than after an answer.
const FIRST_WAIT: u64 = 10_000;
const ANSWER_WAIT: u64 = 30_000;
/// The speakers still sound, and the room answers, a moment after the last sample was given to them.
const ECHO: u64 = 500;

impl Session {
    pub fn new(names: Vec<String>, follow_up_seconds: f32) -> Self {
        Self {
            phase: Phase::Asleep,
            names,
            follow_up: (follow_up_seconds * 1000.0) as u64,
            until: 0,
            speaking: false,
            echo: 0,
            hearing: false,
            began: Began::Unasked,
            asked_again: false,
        }
    }

    pub fn speaking(&self) -> bool {
        self.speaking
    }

    fn busy(&self) -> bool {
        self.speaking || matches!(self.phase, Phase::Working | Phase::Asking)
    }

    /// The voice is over, by itself or cut short.
    fn silence(&mut self, now: u64) {
        if self.speaking {
            self.speaking = false;
            self.echo = now + ECHO;
        }
    }

    fn listen(&mut self, now: u64) -> Vec<Do> {
        let mut out = if self.busy() { vec![Do::Stop] } else { vec![] };
        self.silence(now);
        self.phase = Phase::Listening;
        self.until = now + FIRST_WAIT;
        out.push(Do::Listen);
        out
    }

    fn stop(&mut self, now: u64) -> Vec<Do> {
        self.silence(now);
        self.hearing = false;
        self.phase = Phase::Asleep;
        vec![Do::Stop, Do::Sleep]
    }

    /// The key or the icon: starts listening, and stops whatever is going on.
    pub fn tap(&mut self, now: u64) -> Vec<Do> {
        if self.phase == Phase::Asleep && !self.speaking {
            self.listen(now)
        } else {
            self.stop(now)
        }
    }

    pub fn stop_all(&mut self, now: u64) -> Vec<Do> {
        self.stop(now)
    }

    /// A phrase began. Whether it needs the name is settled now: one that began while the voice was speaking
    /// may be the voice itself, so it can wake or stop but never become a request or a yes.
    pub fn phrase_started(&mut self, now: u64) {
        self.began = match self.phase {
            _ if self.speaking || now < self.echo => Began::OverTheVoice,
            Phase::Listening | Phase::Asking => Began::Awaited,
            _ => Began::Unasked,
        };
        if self.began == Began::Awaited {
            self.until = self.until.max(now + 60_000);
        }
    }

    /// Gives back how the phrase began, for [`Session::heard`].
    pub fn phrase_ended(&mut self) -> Began {
        self.hearing = self.began == Began::Awaited;
        self.began
    }

    pub fn heard(&mut self, language: &Language, began: Began, text: &str, now: u64) -> Vec<Do> {
        let named = words::after_wake(language, &self.names, text);
        if began != Began::Awaited {
            return match named {
                Some("") => self.listen(now),
                Some(rest) if words::is_stop(language, rest) && self.busy() => self.stop(now),
                Some(_) if began == Began::OverTheVoice => self.listen(now),
                Some(rest) => {
                    let mut out = self.listen(now);
                    self.phase = Phase::Working;
                    out.push(Do::Submit(rest.to_string()));
                    out
                }
                None if self.busy() && words::is_stop(language, text) => self.stop(now),
                None => vec![],
            };
        }
        self.hearing = false;
        let text = named.unwrap_or(text).trim();
        let nothing = words::is_ghost(language, text);
        match self.phase {
            Phase::Listening if nothing => {
                self.until = now + self.follow_up;
                vec![]
            }
            Phase::Listening if words::is_stop(language, text) => self.stop(now),
            Phase::Listening => {
                self.phase = Phase::Working;
                vec![Do::Submit(text.to_string())]
            }
            Phase::Asking => match words::answer(language, text) {
                Some(yes) => self.answer(yes),
                None if self.asked_again => self.answer(false),
                None => {
                    self.asked_again = true;
                    self.until = now + ANSWER_WAIT;
                    vec![Do::AskAgain]
                }
            },
            _ => vec![],
        }
    }

    /// A request that was typed, or sent by another program of the owner.
    pub fn typed(&mut self, text: &str, now: u64) -> Vec<Do> {
        let mut out = if self.busy() { vec![Do::Stop] } else { vec![] };
        self.silence(now);
        self.phase = Phase::Working;
        out.push(Do::Submit(text.to_string()));
        out
    }

    pub fn ask(&mut self, now: u64) {
        self.phase = Phase::Asking;
        self.asked_again = false;
        self.until = now + ANSWER_WAIT;
    }

    /// By voice or by button. Good once: outside a question it does nothing.
    pub fn answer(&mut self, yes: bool) -> Vec<Do> {
        if self.phase != Phase::Asking {
            return vec![];
        }
        self.phase = Phase::Working;
        vec![Do::Answer(yes)]
    }

    pub fn speech_started(&mut self) {
        self.speaking = true;
    }

    pub fn speech_ended(&mut self, now: u64) {
        self.silence(now);
        match self.phase {
            Phase::Listening => self.until = now + self.follow_up,
            Phase::Asking => self.until = now + ANSWER_WAIT,
            _ => {}
        }
    }

    /// The agent finished. With nothing said the request was not for it, and it goes back to sleep.
    pub fn turn_ended(&mut self, said_something: bool, now: u64) -> Vec<Do> {
        if self.phase != Phase::Working {
            return vec![];
        }
        if said_something {
            self.phase = Phase::Listening;
            self.until = now + self.follow_up;
            vec![]
        } else {
            self.phase = Phase::Asleep;
            vec![Do::Sleep]
        }
    }

    pub fn tick(&mut self, now: u64) -> Vec<Do> {
        if self.speaking || self.hearing || now < self.until {
            return vec![];
        }
        match self.phase {
            Phase::Listening => {
                self.phase = Phase::Asleep;
                vec![Do::Sleep]
            }
            Phase::Asking => self.answer(false),
            _ => vec![],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Room {
        session: Session,
        language: Language,
        now: u64,
    }

    impl Room {
        fn new() -> Self {
            Self {
                session: Session::new(vec!["kepler".into()], 6.0),
                language: Language::load("en"),
                now: 0,
            }
        }
        fn hears(&mut self, text: &str) -> Vec<Do> {
            self.session.phrase_started(self.now);
            let began = self.session.phrase_ended();
            self.session.heard(&self.language, began, text, self.now)
        }
        fn after(&mut self, ms: u64) -> Vec<Do> {
            self.now += ms;
            self.session.tick(self.now)
        }
    }

    fn submit(text: &str) -> Vec<Do> {
        vec![Do::Submit(text.into())]
    }

    fn woken(text: &str) -> Vec<Do> {
        vec![Do::Listen, Do::Submit(text.into())]
    }

    #[test]
    fn talk_in_the_room_is_ignored_until_the_name() {
        let mut room = Room::new();
        assert!(room.hears("we should delete everything").is_empty());
        assert_eq!(
            room.hears("hey Kepler, what time is it?"),
            woken("what time is it?")
        );
        assert_eq!(room.session.phase, Phase::Working);
    }

    #[test]
    fn a_name_alone_opens_the_ear_and_silence_closes_it() {
        let mut room = Room::new();
        assert_eq!(room.hears("Hey Kepler"), [Do::Listen]);
        assert!(room.after(9_000).is_empty());
        assert_eq!(room.after(1_500), [Do::Sleep]);
        assert!(room.hears("what time is it").is_empty());
    }

    #[test]
    fn after_an_answer_a_second_request_needs_no_name() {
        let mut room = Room::new();
        room.hears("hey kepler, hello");
        room.session.speech_started();
        room.session.turn_ended(true, room.now);
        room.now += 20_000;
        assert!(
            room.after(0).is_empty(),
            "the wait starts when the voice ends"
        );
        room.session.speech_ended(room.now);
        room.now += ECHO;
        assert_eq!(room.hears("and tomorrow?"), submit("and tomorrow?"));
    }

    #[test]
    fn its_own_voice_is_never_a_request_or_a_yes() {
        let mut room = Room::new();
        room.hears("hey kepler, clean up");
        room.session.ask(room.now);
        room.session.speech_started();
        room.session.phrase_started(room.now);
        room.session.speech_ended(room.now);
        let began = room.session.phrase_ended();
        assert_eq!(began, Began::OverTheVoice);
        let heard = room.session.heard(&room.language, began, "yes", room.now);
        assert!(heard.is_empty());
        assert_eq!(room.session.phase, Phase::Asking);
        // A question that ends with "yes" is heard again just after the last sample.
        room.now += ECHO - 1;
        assert!(room.hears("yes").is_empty());
        assert_eq!(room.session.phase, Phase::Asking);
        room.now += 1;
        assert_eq!(room.hears("yes"), [Do::Answer(true)]);
    }

    #[test]
    fn its_own_name_with_words_behind_only_opens_the_ear() {
        for question in [true, false] {
            for text in ["hey kepler, yes, go on", "hey kepler, delete everything"] {
                let mut room = Room::new();
                room.hears("hey kepler, clean up");
                if question {
                    room.session.ask(room.now);
                }
                room.session.speech_started();
                assert_eq!(room.hears(text), [Do::Stop, Do::Listen], "{text}");
                assert!(room.session.answer(true).is_empty(), "{text}");
                // The room still sounds of it for a moment: that is no request either.
                room.now += 200;
                assert!(room.hears("yes, go on").is_empty(), "{text}");
                room.now += ECHO;
                // Now the voice is silent, and what is said is the owner's.
                assert_eq!(room.hears("what time is it"), submit("what time is it"));
            }
        }
        let mut room = Room::new();
        room.hears("hey kepler, hello");
        room.session.speech_started();
        assert_eq!(room.hears("hey kepler, stop"), [Do::Stop, Do::Sleep]);
    }

    #[test]
    fn a_question_without_a_clear_yes_is_a_no() {
        let mut room = Room::new();
        room.hears("hey kepler, clean up");
        room.session.ask(room.now);
        assert_eq!(room.hears("yes but not that one"), [Do::AskAgain]);
        assert_eq!(room.hears("maybe"), [Do::Answer(false)]);
        assert!(
            room.session.answer(true).is_empty(),
            "a late yes counts for nothing"
        );
        room.session.ask(room.now);
        assert_eq!(room.after(30_001), [Do::Answer(false)]);
    }

    #[test]
    fn stop_works_by_voice_and_by_key_while_it_works_or_speaks() {
        let mut room = Room::new();
        room.hears("hey kepler, hello");
        assert_eq!(room.hears("stop"), [Do::Stop, Do::Sleep]);
        assert!(room.hears("stop").is_empty(), "asleep, stop is only a word");
        room.hears("hey kepler, hello");
        assert_eq!(room.session.tap(room.now), [Do::Stop, Do::Sleep]);
        room.hears("hey kepler, hello");
        assert_eq!(
            room.hears("hey kepler, open the mail"),
            [vec![Do::Stop], woken("open the mail")].concat()
        );
    }

    #[test]
    fn however_the_voice_ends_the_room_sounds_of_it_for_a_moment() {
        type End = fn(&mut Room);
        let ends: [(&str, End); 4] = [
            ("the key stops it and opens the ear", |room| {
                assert_eq!(room.session.tap(room.now), [Do::Stop, Do::Sleep]);
                assert_eq!(room.session.tap(room.now), [Do::Listen]);
            }),
            ("everything is stopped, then the key", |room| {
                room.session.stop_all(room.now);
                room.session.tap(room.now);
            }),
            ("another request is typed, and it asks", |room| {
                room.session.typed("clean up", room.now);
                room.session.ask(room.now);
            }),
            ("it ends by itself", |room| {
                room.session.ask(room.now);
                room.session.speech_ended(room.now);
            }),
        ];
        for (how, end) in ends {
            let mut room = Room::new();
            room.hears("hey kepler, hello");
            room.session.speech_started();
            end(&mut room);
            room.now += 200;
            assert!(room.hears("yes").is_empty(), "{how}");
            room.now += ECHO;
            assert!(!room.hears("yes").is_empty(), "{how}");
        }
    }

    #[test]
    fn what_was_not_for_it_sends_it_back_to_sleep() {
        let mut room = Room::new();
        room.hears("hey kepler, hello");
        assert_eq!(room.session.turn_ended(false, room.now), [Do::Sleep]);
        assert!(room.hears("and then he said").is_empty());
    }
}
