//! Who is working, who waits for the person and what is finished, with the terminal of the chosen one beside it.
//! It follows `AgentsNow.tsx`: same words, same measures, same order.

use crate::look::*;
use crate::service::{Project, Terminal};
use crate::signs::written;
use crate::work::{Row, names, rows};
use crate::{Open, State, answer, open, send, start};
use rune::{Cx, El, ScrollSpec, Tx, col, el, icon, row, text, text_input};
use std::time::SystemTime;

/// One vocabulary for every screen, the most urgent first (`agentStatus.ts`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Attention {
    NeedsYou,
    Working,
    Waiting,
    Done,
    Idle,
}

impl Attention {
    const ALL: [Attention; 5] = [
        Attention::NeedsYou,
        Attention::Working,
        Attention::Waiting,
        Attention::Done,
        Attention::Idle,
    ];

    /// A program asking something, or stopped by an error, waits for a person.
    fn of(status: Option<&str>) -> Attention {
        match status {
            Some("blocked" | "error") => Attention::NeedsYou,
            Some("working") => Attention::Working,
            Some("done") => Attention::Done,
            _ => Attention::Idle,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Attention::NeedsYou => "Needs you",
            Attention::Working => "Working",
            Attention::Waiting => "Waiting",
            Attention::Done => "Done",
            Attention::Idle => "Idle",
        }
    }
}

const LIST: f32 = 340.0;
/// Under this width one side is on screen at a time.
const NARROW: f32 = 700.0;

pub fn view(s: &State, cx: &mut Cx<State>) -> El {
    // Return presses a button, as in the page of today: Rune alone gives that to Space.
    cx.press_on_return();
    let look = Look::of(cx.system_dark());
    let (width, _) = cx.window_size();
    let kepler = rows(&s.work, SystemTime::now());
    let chosen = match &s.open {
        Some(Open::Terminal(id)) => s
            .terminals
            .terminals
            .iter()
            .find(|t| t.id == *id)
            .map(Shown::Terminal),
        Some(Open::Kepler(key)) => kepler.iter().find(|r| r.key == *key).map(Shown::Kepler),
        None => None,
    };
    let mut page = row().w_full().h_full().fill(look.back).color(look.ink);
    let one = width < NARROW;
    if !one || chosen.is_none() {
        let side = list(s, &look, &kepler, one);
        page = page.child(if one {
            side.w_full()
        } else {
            side.w(LIST).shrink_by(0.0)
        });
    }
    if !one {
        page = page.child(el().w(1.0).self_stretch().fill(look.line));
    }
    if !one || chosen.is_some() {
        page = page.child(match chosen {
            Some(Shown::Terminal(terminal)) => screen(s, &look, terminal, one),
            Some(Shown::Kepler(row)) => work(&look, row, one),
            None => col().grow(1.0).min_w(0.0).h_full().child(look.nothing(
                "Pick an agent",
                "One in a terminal shows its screen here, as it moves. One of Kepler says where its work is.",
            )),
        });
    }
    page
}

/// What the wide side shows.
enum Shown<'a> {
    Terminal(&'a Terminal),
    Kepler(&'a Row),
}

fn list(s: &State, look: &Look, kepler: &[Row], one: bool) -> El {
    let terminals = s.terminals.terminals.iter().map(|t| {
        let (title, place) = names(t, &s.work.projects);
        let state = Attention::of(t.status.as_deref());
        (Open::Terminal(t.id.clone()), state, title, place)
    });
    let items: Vec<(Open, Attention, String, String)> = kepler
        .iter()
        .map(|r| {
            (
                Open::Kepler(r.key.clone()),
                r.state,
                r.title.clone(),
                r.place.clone(),
            )
        })
        .chain(terminals)
        .collect();
    let count = |state| items.iter().filter(|item| item.1 == state).count();
    let told = [Attention::NeedsYou, Attention::Working].map(|state| {
        let words = format!("{} {}", count(state), state.label().to_lowercase());
        row()
            .gap(8.0)
            .items_center()
            .child(look.dot(state))
            .child(text(words).font(SMALL).color(look.quiet))
    });
    let mut side = col()
        .key("agents")
        .label("Agents")
        .h_full()
        .pt(32.0)
        .pb(24.0)
        .pl(if one { 16.0 } else { 28.0 })
        .pr(if one { 16.0 } else { 12.0 })
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .child(
            col()
                .w_full()
                .px(8.0)
                .pb(12.0)
                .gap(8.0)
                .child(text("Agents").font(TITLE).color(look.ink).role("heading"))
                .child(row().gap(16.0).flex_wrap().children(told)),
        );
    if !s.list_problem.is_empty() {
        side = side.child(look.problem(&s.list_problem).px(8.0));
    }
    if !s.work_problem.is_empty() && s.work_problem != s.list_problem {
        side = side.child(look.problem(&s.work_problem).px(8.0));
    }
    let homes: Vec<&Project> = s.work.projects.iter().filter(|p| p.has_home()).collect();
    if s.terminals.writable && !homes.is_empty() {
        side = side.child(starting(s, look, &homes));
    }
    for state in Attention::ALL {
        let mut group = items.iter().filter(|item| item.1 == state).peekable();
        if group.peek().is_none() {
            continue;
        }
        side = side.child(
            row()
                .key(format!("group-{}", state.label()))
                .role("heading")
                .gap(8.0)
                .px(8.0)
                .pt(12.0)
                .pb(4.0)
                .child(text(state.label()).font(TINY_STRONG).color(look.quiet))
                .child(
                    text(count(state).to_string())
                        .font(TINY_STRONG)
                        .color(look.quiet),
                ),
        );
        side = side
            .children(group.map(|(to, _, title, place)| line(s, look, state, to, title, place)));
    }
    if s.read && s.list_problem.is_empty() && items.is_empty() {
        side = side.child(look.nothing(
            "Nobody is at work",
            "An agent shows here as soon as you ask for something in a chat.",
        ));
    }
    side
}

/// Work for a new agent, in the project that is chosen. It starts where that project lives and goes on alone.
fn starting(s: &State, look: &Look, homes: &[&Project]) -> El {
    let called = |p: &Project| match p.home_machine.as_deref().filter(|m| !m.is_empty()) {
        Some(machine) => format!("{} · {machine}", p.name),
        None => p.name.clone(),
    };
    let chosen = homes.iter().find(|p| Some(&p.id) == s.project.as_ref());
    let chosen = chosen.unwrap_or(&homes[0]);
    let mut form = col()
        .key("start")
        .w_full()
        .shrink_by(0.0)
        .px(8.0)
        .pb(12.0)
        .gap(8.0);
    if !s.start_problem.is_empty() {
        form = form.child(look.problem(&s.start_problem));
    }
    let name = called(chosen);
    form = form.child(
        row()
            .key("project")
            .role("button")
            .label(format!("Project: {name}"))
            .expanded(s.choosing)
            .focusable(true)
            .focus_ring(2.0, -1.0, look.accent)
            .w_full()
            .min_h(44.0)
            .px(12.0)
            .gap(8.0)
            .items_center()
            .radius(10.0)
            .border(1.0, look.line)
            .fill(look.surface)
            .hover_fill(look.hover)
            .on_press(|s: &mut State| s.choosing = !s.choosing)
            .on_key(|s: &mut State, key, _: &mut Tx| {
                let closes = s.choosing && key.key == rune::Key::Escape;
                s.choosing &= !closes;
                closes
            })
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .child(text(name).font(BODY).color(look.ink).truncate()),
            )
            .child(icon(&OPENS, 16.0).color(look.quiet)),
    );
    if s.choosing {
        form = form.child(
            col()
                .key("projects")
                .label("Projects")
                .w_full()
                .max_h(220.0)
                .shrink_by(0.0)
                .gap(4.0)
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .children(homes.iter().map(|p| {
                    let id = p.id.clone();
                    look.button(format!("project:{}", p.id), &called(p))
                        .shrink_by(0.0)
                        .a11y_selected(p.id == chosen.id)
                        .on_press(move |s: &mut State, tx: &mut Tx| {
                            s.project = Some(id.clone());
                            s.choosing = false;
                            tx.focus("project", tx.by_keys());
                        })
                })),
        );
    }
    let ask = "What should the agent do?";
    let id = chosen.id.clone();
    let free = !s.starting && !s.task.text.trim().is_empty();
    let button = row()
        .key("start-agent")
        .role("button")
        .label("Start an agent")
        .focusable(true)
        .focus_ring(2.0, 1.0, look.accent)
        .w_full()
        .min_h(44.0)
        .center()
        .radius(6.0)
        .fill(look.accent)
        .child(
            text(if s.starting {
                "Starting…"
            } else {
                "Start an agent"
            })
            .font(TINY_STRONG)
            .color(look.back),
        );
    form.child(
        text_input(&s.task, BODY)
            .key("task")
            .label(ask)
            .placeholder(ask, look.faint)
            .wrap()
            .return_inserts_newline(true)
            .w_full()
            .min_h(62.0)
            .max_h(160.0)
            .padding(12.0)
            .color(look.ink)
            .fill(look.surface)
            .border(1.0, look.line)
            .radius(10.0)
            .on_edit(|s: &mut State| &mut s.task),
    )
    .child(if free {
        button.on_press(move |s: &mut State| start(s, id.clone()))
    } else {
        button.disabled(true).opacity(0.5)
    })
}

fn line(s: &State, look: &Look, state: Attention, to: &Open, title: &str, place: &str) -> El {
    let on = s.open.as_ref() == Some(to);
    let key = match to {
        Open::Terminal(id) => format!("terminal:{id}"),
        Open::Kepler(key) => format!("kepler:{key}"),
    };
    let to = to.clone();
    let line = col()
        .key(key)
        .role("button")
        .label(format!("{}, {title}, {place}", state.label()))
        .a11y_selected(on)
        .focusable(true)
        .focus_ring(2.0, -2.0, look.accent)
        .w_full()
        .min_h(44.0)
        .px(8.0)
        .py(8.0)
        .gap(2.0)
        .justify_center()
        .radius(10.0)
        .hover_fill(if on { look.chosen } else { look.surface })
        .on_press(move |s: &mut State| open(s, Some(to.clone())))
        // The dot stands beside the name, as today, and not between the name and the place.
        .child(
            row()
                .w_full()
                .gap(12.0)
                .items_center()
                .child(look.dot(state))
                .child(
                    written(title.to_string(), NAME, look.ink)
                        .grow(1.0)
                        .min_w(0.0)
                        .wrap_anywhere()
                        .max_lines(2),
                ),
        )
        .child(
            text(place.to_string())
                .font(TINY)
                .color(look.quiet)
                .pl(20.0)
                .truncate(),
        );
    if on { line.fill(look.chosen) } else { line }
}

/// Who it is and how it goes, over the wide side.
fn head(look: &Look, title: &str, place: &str, state: Attention, one: bool) -> El {
    let mut head = row()
        .w_full()
        .px(16.0)
        .py(12.0)
        .gap(12.0)
        .items_center()
        .shrink_by(0.0);
    if one {
        let back = look
            .icon("back", "Back to the agents", &BACK)
            .on_press(|s: &mut State| open(s, None));
        head = head.child(back);
    }
    head.child(
        col()
            .grow(1.0)
            .min_w(0.0)
            .gap(2.0)
            .child(
                written(title.to_string(), LARGE, look.ink)
                    .truncate()
                    .role("heading"),
            )
            .child(
                text(place.to_string())
                    .font(TINY)
                    .color(look.quiet)
                    .truncate(),
            ),
    )
    .child(
        row()
            .gap(8.0)
            .items_center()
            .child(look.dot(state))
            .child(text(state.label()).font(TINY).color(look.state(state))),
    )
}

fn rule(look: &Look) -> El {
    el().w_full().h(1.0).shrink_by(0.0).fill(look.line)
}

/// An agent of Kepler has no terminal to show.
fn work(look: &Look, row: &Row, one: bool) -> El {
    col()
        .key(format!("work:{}", row.key))
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .child(head(look, &row.title, &row.place, row.state, one))
        .child(rule(look))
        .child(look.nothing(
            "Its work is on the board",
            "Open the board of its project in Kepler to read it or to answer.",
        ))
}

fn screen(s: &State, look: &Look, terminal: &Terminal, one: bool) -> El {
    let (title, place) = names(terminal, &s.work.projects);
    let state = Attention::of(terminal.status.as_deref());
    let mut side = col()
        // Each terminal is a tree of its own: its place in the text is not the one of another.
        .key(format!("screen:{}", terminal.id))
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .child(head(look, &title, &place, state, one))
        .child(rule(look));
    if !s.screen_problem.is_empty() {
        side = side.child(look.problem(&s.screen_problem).padding(8.0));
    }
    let words = match &s.screen {
        Some(now) => now.text.trim_end(),
        None if s.screen_problem.is_empty() => "Reading the screen…",
        None => "",
    };
    // It follows the end, until the person scrolls up to read.
    side = side.child(
        col()
            .key("text")
            .label(format!("Screen of {title}"))
            .focusable(true)
            .focus_ring(2.0, -2.0, look.accent)
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .padding(16.0)
            .scroll(ScrollSpec { stick_bottom: true })
            .child(
                written(words.to_string(), CODE, look.ink)
                    .w_full()
                    .wrap_anywhere()
                    .selectable(true),
            ),
    );
    if !s.terminals.writable {
        return side;
    }
    if let Some(question) = s.screen.as_ref().and_then(|now| now.question.as_ref()) {
        let mut box_ = col()
            .key(format!("answer:{}", question.mark))
            .label("Your answer")
            .w_full()
            .shrink_by(0.0)
            .px(16.0)
            .py(12.0)
            .gap(8.0);
        if !s.answer_problem.is_empty() {
            box_ = box_.child(look.problem(&s.answer_problem));
        }
        side =
            side.child(rule(look))
                .child(box_.children(question.options.iter().enumerate().map(
                    |(index, option)| {
                        let button = look.button(format!("option-{index}"), option);
                        if s.busy {
                            button.disabled(true).opacity(0.5)
                        } else {
                            button.on_press(move |s: &mut State| answer(s, index))
                        }
                    },
                )));
    }
    side.child(rule(look))
        .child(writing(s, look, &title, state))
}

/// A line to the agent. What it asks is answered with a line of its question, never with words from here.
fn writing(s: &State, look: &Look, title: &str, state: Attention) -> El {
    let asks = state == Attention::NeedsYou;
    let hint = if asks {
        "It is asking something. Choose an answer above, or open its terminal.".to_string()
    } else {
        format!("Write to {title}")
    };
    let field = text_input(&s.words, BODY)
        .key("write")
        .label(format!("Write to {title}"))
        .placeholder(hint, look.faint)
        .w_full()
        .min_h(62.0)
        .max_h(160.0)
        .padding(12.0)
        .color(look.ink)
        .fill(look.surface)
        .border(1.0, look.line)
        .radius(10.0)
        .on_edit(|s: &mut State| &mut s.words)
        .on_submit(|s: &mut State, _: &mut Tx| send(s));
    let free = !asks && !s.busy && !s.words.text.trim().is_empty();
    let button = look.icon("send", "Send", &SEND);
    let mut all = col().w_full().shrink_by(0.0).px(16.0).py(12.0).gap(8.0);
    if !s.write_problem.is_empty() {
        all = all.child(look.problem(&s.write_problem));
    }
    all.child(
        row()
            .w_full()
            .gap(8.0)
            .items_end()
            .child(col().grow(1.0).min_w(0.0).child(if asks {
                field.disabled(true)
            } else {
                field
            }))
            .child(if free {
                button.on_press(|s: &mut State| send(s))
            } else {
                button.disabled(true).opacity(0.5)
            }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_program_stopped_by_an_error_waits_for_a_person() {
        assert_eq!(Attention::of(Some("error")), Attention::NeedsYou);
        assert_eq!(Attention::of(Some("something new")), Attention::Idle);
        assert_eq!(Attention::of(None), Attention::Idle);
    }
}
