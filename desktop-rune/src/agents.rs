//! Who is working, who waits for the person and what is finished, with the terminal of the chosen one beside it.
//! It follows `AgentsNow.tsx`: same words, same measures, same order.

use crate::look::*;
use crate::service::Terminal;
use crate::{State, answer, open, send};
use rune::{Cx, El, ScrollSpec, Tx, col, el, row, text, text_input};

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

/// Its name, or the place it is in, and then where that is (`nowItems` in `agentsNow.ts`).
fn names(terminal: &Terminal) -> (String, String) {
    let filled = |value: &Option<String>| value.clone().filter(|v| !v.is_empty());
    let machine = terminal
        .id
        .rsplit_once('/')
        .map_or("", |(machine, _)| machine);
    let folder = terminal.folder.as_deref().unwrap_or("");
    let folder = folder
        .rsplit('/')
        .find(|part| !part.is_empty())
        .unwrap_or("");
    let place = terminal.place.as_deref().unwrap_or("");
    let place = place.split(" / ").next().unwrap_or("").to_string();
    let title = filled(&terminal.name)
        .or_else(|| filled(&Some(place)))
        .or_else(|| filled(&Some(folder.to_string())))
        .unwrap_or_else(|| terminal.id.clone());
    let folder = if folder == title { "" } else { folder };
    let place: Vec<&str> = [folder, machine]
        .into_iter()
        .filter(|p| !p.is_empty())
        .collect();
    let place = if place.is_empty() {
        terminal.id.clone()
    } else {
        place.join(" · ")
    };
    (title, place)
}

const LIST: f32 = 340.0;
/// Under this width one side is on screen at a time.
const NARROW: f32 = 700.0;

pub fn view(s: &State, cx: &mut Cx<State>) -> El {
    let look = Look::of(cx.system_dark());
    let (width, _) = cx.window_size();
    let chosen = s.chosen();
    let mut page = row().w_full().h_full().fill(look.back).color(look.ink);
    let one = width < NARROW;
    if !one || chosen.is_none() {
        let side = list(s, &look);
        page = page.child(if one {
            side.w_full()
        } else {
            side.w(LIST).shrink(0.0)
        });
    }
    if !one {
        page = page.child(el().w(1.0).self_stretch().fill(look.line));
    }
    if !one || chosen.is_some() {
        page = page.child(match chosen {
            Some(terminal) => screen(s, &look, terminal, one),
            None => col().grow(1.0).min_w(0.0).h_full().child(look.nothing(
                "Pick an agent",
                "One in a terminal shows its screen here, as it moves. One of Kepler opens where its work is.",
            )),
        });
    }
    page
}

fn list(s: &State, look: &Look) -> El {
    let states: Vec<(Attention, &Terminal)> = s
        .terminals
        .terminals
        .iter()
        .map(|t| (Attention::of(t.status.as_deref()), t))
        .collect();
    let count = |state| states.iter().filter(|(at, _)| *at == state).count();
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
        .pl(28.0)
        .pr(12.0)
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
    for state in Attention::ALL {
        let mut group = states.iter().filter(|(at, _)| *at == state).peekable();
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
        side = side.children(group.map(|(_, terminal)| line(s, look, state, terminal)));
    }
    if s.read && s.list_problem.is_empty() && states.is_empty() {
        side = side.child(look.nothing(
            "Nobody is at work",
            "An agent shows here as soon as you ask for something in a chat.",
        ));
    }
    side
}

fn line(s: &State, look: &Look, state: Attention, terminal: &Terminal) -> El {
    let (title, place) = names(terminal);
    let on = s.open.as_deref() == Some(terminal.id.as_str());
    let id = terminal.id.clone();
    let line = row()
        .key(format!("terminal:{}", terminal.id))
        .role("button")
        .label(format!("{}, {title}, {place}", state.label()))
        .a11y_selected(on)
        .focusable(true)
        .focus_ring(2.0, -2.0, look.accent)
        .w_full()
        .min_h(44.0)
        .px(8.0)
        .py(8.0)
        .gap(12.0)
        .items_center()
        .radius(10.0)
        .hover_fill(look.surface)
        .on_press(move |s: &mut State| open(s, Some(id.clone())))
        .child(look.dot(state))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(
                    text(title)
                        .font(NAME)
                        .color(look.ink)
                        .wrap_anywhere()
                        .max_lines(2),
                )
                .child(text(place).font(TINY).color(look.quiet).truncate()),
        );
    if on { line.fill(look.chosen) } else { line }
}

fn screen(s: &State, look: &Look, terminal: &Terminal, one: bool) -> El {
    let (title, place) = names(terminal);
    let state = Attention::of(terminal.status.as_deref());
    let mut head = row()
        .w_full()
        .px(16.0)
        .py(12.0)
        .gap(12.0)
        .items_center()
        .shrink(0.0);
    if one {
        let back = look
            .button("back".into(), "Back to the agents")
            .w(170.0)
            .on_press(|s: &mut State| open(s, None));
        head = head.child(back);
    }
    head = head
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(
                    text(title.clone())
                        .font(LARGE)
                        .color(look.ink)
                        .truncate()
                        .role("heading"),
                )
                .child(text(place).font(TINY).color(look.quiet).truncate()),
        )
        .child(
            row()
                .gap(8.0)
                .items_center()
                .child(look.dot(state))
                .child(text(state.label()).font(TINY).color(look.state(state))),
        );
    let rule = || el().w_full().h(1.0).shrink(0.0).fill(look.line);
    let mut side = col()
        // Each terminal is a tree of its own: its place in the text is not the one of another.
        .key(format!("screen:{}", terminal.id))
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .child(head)
        .child(rule());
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
                text(words.to_string())
                    .font(CODE)
                    .color(look.ink)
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
            .shrink(0.0)
            .px(16.0)
            .py(12.0)
            .gap(8.0);
        if !s.answer_problem.is_empty() {
            box_ = box_.child(look.problem(&s.answer_problem));
        }
        side = side
            .child(rule())
            .child(
                box_.children(question.options.iter().enumerate().map(|(index, option)| {
                    let button = look.button(format!("option-{index}"), option);
                    if s.busy {
                        button.disabled(true).opacity(0.5)
                    } else {
                        button.on_press(move |s: &mut State| answer(s, index))
                    }
                })),
            );
    }
    side.child(rule()).child(writing(s, look, &title, state))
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
    let button = look.button("send".into(), "Send").w(72.0).justify_center();
    let mut all = col().w_full().shrink(0.0).px(16.0).py(12.0).gap(8.0);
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

    fn terminal(id: &str, name: &str, place: &str, folder: &str) -> Terminal {
        let some = |v: &str| Some(v.to_string());
        Terminal {
            id: id.into(),
            name: some(name),
            place: some(place),
            folder: some(folder),
            status: None,
        }
    }

    #[test]
    fn a_terminal_is_called_as_on_the_page_of_today() {
        let named = terminal("far/t9", "prices", "shop / 1", "/home/me/shop");
        assert_eq!(names(&named), ("prices".into(), "shop · far".into()));
        let placed = terminal("t9", "", "shop / 1", "/home/me/shop");
        assert_eq!(names(&placed), ("shop".into(), "t9".into()));
        assert_eq!(
            names(&terminal("t9", "", "", "/")),
            ("t9".into(), "t9".into())
        );
    }

    #[test]
    fn a_program_stopped_by_an_error_waits_for_a_person() {
        assert_eq!(Attention::of(Some("error")), Attention::NeedsYou);
        assert_eq!(Attention::of(Some("something new")), Attention::Idle);
        assert_eq!(Attention::of(None), Attention::Idle);
    }
}
