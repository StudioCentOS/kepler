//! The Agents page of Kepler, drawn with Rune and fed by the running service. A trial (issue 418): it stands
//! beside the page of today, with the same data, so that the two can be compared.

#![forbid(unsafe_code)]

mod agents;
mod look;
mod service;
mod signs;
mod work;

use rune::{App, AppSpec, TextEdit, Tx, Waker};
use service::{Screen, Service, Terminal, Terminals, Work};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const LIST_EVERY: Duration = Duration::from_secs(4);
const WORK_EVERY: Duration = Duration::from_secs(10);
const SCREEN_EVERY: Duration = Duration::from_millis(2500);

/// What a thread learned, to put in the state. True when something on screen changed.
type News = Box<dyn FnOnce(&mut State) -> bool + Send>;

/// The agent that is open: the address of its terminal, or the key of its line when it is one of Kepler.
#[derive(Clone, Debug, PartialEq)]
pub enum Open {
    Terminal(String),
    Kepler(String),
}

pub struct State {
    service: Service,
    inbox: Arc<Mutex<Vec<News>>>,
    wake: Option<Waker>,
    /// Goes up at each choice: the thread that reads the screen of the one before stops by itself.
    turn: Arc<AtomicU64>,
    terminals: Terminals,
    /// The list came at least once.
    read: bool,
    list_problem: String,
    work: Work,
    work_problem: String,
    /// The project a new agent starts in, and what it has to do.
    project: Option<String>,
    choosing: bool,
    task: TextEdit,
    starting: bool,
    start_problem: String,
    open: Option<Open>,
    screen: Option<Screen>,
    screen_problem: String,
    answer_problem: String,
    write_problem: String,
    words: TextEdit,
    busy: bool,
}

impl Default for State {
    fn default() -> Self {
        State {
            service: Service::from_env(),
            inbox: Arc::default(),
            wake: None,
            turn: Arc::default(),
            terminals: Terminals::default(),
            read: false,
            list_problem: String::new(),
            work: Work::default(),
            work_problem: String::new(),
            project: None,
            choosing: false,
            task: TextEdit::new(""),
            starting: false,
            start_problem: String::new(),
            open: None,
            screen: None,
            screen_problem: String::new(),
            answer_problem: String::new(),
            write_problem: String::new(),
            words: TextEdit::new(""),
            busy: false,
        }
    }
}

/// Puts a value in its place and says whether it was another one.
fn put<T: PartialEq>(place: &mut T, value: T) -> bool {
    let changed = *place != value;
    *place = value;
    changed
}

impl State {
    /// Runs `job` on a thread of its own until it has nothing more to say.
    fn ask(
        &self,
        mut job: impl FnMut(&Service) -> Option<News> + Send + 'static,
        every: Option<Duration>,
    ) {
        let Some(wake) = self.wake.clone() else {
            return;
        };
        let (service, inbox) = (self.service.clone(), Arc::clone(&self.inbox));
        std::thread::spawn(move || {
            while let Some(news) = job(&service) {
                inbox.lock().unwrap_or_else(|e| e.into_inner()).push(news);
                wake();
                match every {
                    Some(pause) => std::thread::sleep(pause),
                    None => break,
                }
            }
        });
    }

    fn follow_work(&self) {
        self.ask(
            |service| {
                let answer = service.work();
                Some(Box::new(move |s: &mut State| match answer {
                    Ok(now) => put(&mut s.work, now) | put(&mut s.work_problem, String::new()),
                    Err(why) => put(&mut s.work_problem, why),
                }))
            },
            Some(WORK_EVERY),
        );
    }

    fn follow_list(&self, every: Option<Duration>) {
        self.ask(
            |service| {
                let answer = service.terminals();
                Some(Box::new(move |s: &mut State| {
                    let first = put(&mut s.read, true);
                    first
                        | match answer {
                            Ok(now) => {
                                put(&mut s.terminals, now) | put(&mut s.list_problem, String::new())
                            }
                            Err(why) => put(&mut s.list_problem, why),
                        }
                }))
            },
            every,
        );
    }

    fn follow_screen(&self, id: String) {
        let (turn, mine) = (Arc::clone(&self.turn), self.turn.load(Ordering::Acquire));
        self.ask(
            move |service| {
                if turn.load(Ordering::Acquire) != mine {
                    return None;
                }
                let (answer, id) = (service.screen(&id), id.clone());
                Some(Box::new(move |s: &mut State| {
                    if s.open.as_ref() != Some(&Open::Terminal(id.clone())) {
                        return false;
                    }
                    match answer {
                        Ok(now) => {
                            put(&mut s.screen, Some(now))
                                | put(&mut s.screen_problem, String::new())
                        }
                        Err(why) => put(&mut s.screen_problem, why),
                    }
                }))
            },
            Some(SCREEN_EVERY),
        );
    }
}

/// Shows an agent, or none.
pub fn open(s: &mut State, to: Option<Open>) {
    if s.open == to {
        return;
    }
    s.turn.fetch_add(1, Ordering::AcqRel);
    s.open = to.clone();
    s.screen = None;
    s.words = TextEdit::new("");
    s.busy = false;
    for problem in [
        &mut s.screen_problem,
        &mut s.answer_problem,
        &mut s.write_problem,
    ] {
        problem.clear();
    }
    if let Some(Open::Terminal(id)) = to {
        s.follow_screen(id);
    }
}

/// Starts an agent in `project` and opens its terminal. The words stay when the server refuses them.
pub fn start(s: &mut State, project: String) {
    let task = s.task.text.to_string();
    if task.trim().is_empty() || s.starting {
        return;
    }
    s.starting = true;
    s.start_problem.clear();
    s.ask(
        move |service| {
            let answer = service.start(&project, &task);
            Some(Box::new(move |s: &mut State| {
                s.starting = false;
                match answer {
                    Ok(id) => {
                        s.task = TextEdit::new("");
                        open(s, Some(Open::Terminal(id)));
                        s.follow_list(None);
                    }
                    Err(why) => s.start_problem = why,
                }
                true
            }))
        },
        None,
    );
}

/// Sends the line written to the agent. The words stay when the server refuses them.
pub fn send(s: &mut State) {
    let words = s.words.text.to_string();
    let Some(Open::Terminal(id)) = s.open.clone() else {
        return;
    };
    if words.trim().is_empty() || s.busy {
        return;
    }
    s.busy = true;
    s.write_problem.clear();
    s.ask(
        move |service| {
            let (answer, id) = (service.write(&id, &words), id.clone());
            Some(Box::new(move |s: &mut State| {
                if s.open.as_ref() != Some(&Open::Terminal(id.clone())) {
                    return false;
                }
                s.busy = false;
                match answer {
                    Ok(()) => s.words = TextEdit::new(""),
                    Err(why) => s.write_problem = why,
                }
                true
            }))
        },
        None,
    );
}

/// Chooses a line of what the agent asks. The server compares the question with the one shown here.
pub fn answer(s: &mut State, option: usize) {
    let question = s.screen.as_ref().and_then(|now| now.question.as_ref());
    let (Some(Open::Terminal(id)), Some(mark)) = (s.open.clone(), question.map(|q| q.mark.clone()))
    else {
        return;
    };
    if s.busy {
        return;
    }
    s.busy = true;
    s.answer_problem.clear();
    s.ask(
        move |service| {
            let (answer, id) = (service.answer(&id, &mark, option), id.clone());
            Some(Box::new(move |s: &mut State| {
                if s.open.as_ref() != Some(&Open::Terminal(id.clone())) {
                    return false;
                }
                s.busy = false;
                match answer {
                    Ok(()) => {
                        if let Some(now) = &mut s.screen {
                            now.question = None;
                        }
                    }
                    Err(why) => s.answer_problem = why,
                }
                true
            }))
        },
        None,
    );
}

fn poll(s: &mut State, _now: f64, _: &mut Tx) -> bool {
    let news = std::mem::take(&mut *s.inbox.lock().unwrap_or_else(|e| e.into_inner()));
    news.into_iter()
        .fold(false, |changed, apply| apply(s) | changed)
}

/// A name and what it puts on screen.
type Scene = (&'static str, fn(&mut State));

/// States to look at without a server: `--scene NAME --snap`.
const SCENES: &[Scene] = &[
    ("busy", |s| example(s, "working")),
    ("asking", |s| {
        example(s, "blocked");
        if let Some(now) = &mut s.screen {
            now.question = Some(service::Question {
                options: vec![
                    "Yes".into(),
                    "Yes, and do not ask again".into(),
                    "No, tell it what to do".into(),
                ],
                mark: "example".into(),
            });
        }
    }),
    ("kepler", |s| {
        example(s, "working");
        s.open = Some(Open::Kepler("c2".into()));
        s.choosing = true;
    }),
    ("nobody", |s| s.read = true),
    ("refused", |s| {
        s.read = true;
        s.list_problem = "The server did not answer".into();
    }),
];

fn example(s: &mut State, status: &str) {
    let terminal = |id: &str, name: &str, status: &str| Terminal {
        id: id.into(),
        name: Some(name.into()),
        place: Some("shop / 1".into()),
        folder: Some("/home/me/work/shop".into()),
        status: Some(status.into()),
    };
    // Italian on purpose: its accents and the width of its words are part of what is compared.
    let (name, text) = include_str!("i18n/example.txt")
        .split_once('\n')
        .unwrap_or_default();
    s.read = true;
    s.terminals = Terminals {
        writable: true,
        terminals: vec![
            terminal(
                "t1",
                "prices-of-the-spring-catalogue-with-a-very-long-name",
                status,
            ),
            terminal("t2", "invoices", "working"),
            terminal("t3", name, "done"),
            terminal("far/t4", "photos", "idle"),
        ],
    };
    s.work = serde_json::from_str(include_str!("i18n/example.json")).unwrap_or_default();
    s.open = Some(Open::Terminal("t1".into()));
    s.screen = Some(Screen {
        text: text.into(),
        question: None,
    });
}

fn main() {
    rune::set_app_id("kepler-rune-trial");
    App::new(AppSpec::<State> {
        min_size: Some((360.0, 480.0)),
        fonts: look::FONTS,
        families: look::FAMILIES,
        scenes: SCENES,
        setup: Some(|s, wake| {
            s.wake = Some(wake);
            // A scene brings its own terminals: a server would write over them.
            if !s.read {
                s.follow_list(Some(LIST_EVERY));
                s.follow_work();
            }
        }),
        poll: Some(poll),
        ..AppSpec::new("Kepler", (1280.0, 800.0), State::default, agents::view)
    })
    .run();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_example_is_whole() {
        let mut s = State::default();
        example(&mut s, "working");
        assert!(s.work.projects.iter().any(|p| p.has_home()));
        assert_eq!(work::rows(&s.work, std::time::SystemTime::now()).len(), 2);
    }

    #[test]
    fn another_terminal_starts_clean() {
        let mut s = State::default();
        example(&mut s, "working");
        s.words = TextEdit::new("half a line");
        s.write_problem = "refused".into();
        let before = s.turn.load(Ordering::Acquire);
        open(&mut s, Some(Open::Terminal("t2".into())));
        assert!(s.screen.is_none() && s.write_problem.is_empty() && s.words.text.is_empty());
        assert_eq!(
            s.turn.load(Ordering::Acquire),
            before + 1,
            "the reader of the first one has to stop"
        );
        open(&mut s, Some(Open::Terminal("t2".into())));
        assert_eq!(
            s.turn.load(Ordering::Acquire),
            before + 1,
            "the same choice starts no second reader"
        );
    }
}
