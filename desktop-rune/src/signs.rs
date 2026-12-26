//! The signs that agents write in their terminals and that the letters of Kepler do not have, drawn as shapes of
//! our own. So they look the same on every computer, with no other font. Copying gives the sign as it was written.

use rune::tok::TextStyle;
use rune::{Color, El, Icon, IconSource, InlineBox, OwnedIcon, icon, text};
use std::sync::LazyLock;

/// A letter of the fixed-width font is this much of its size.
const ADVANCE: f32 = 0.6;
/// How far under the line the drawing goes, as part of its size.
const UNDER: f32 = 0.08;

const fn sign(name: &'static str, body: &'static str) -> Icon {
    Icon {
        name,
        view: 16.0,
        body,
    }
}

const RING: &str =
    r#"<circle cx="8" cy="8" r="5.5" fill="none" stroke="currentColor" stroke-width="2"/>"#;

static SIGNS: [(&str, Icon); 21] = [
    (
        "✓✔",
        sign(
            "check",
            r#"<path d="M2 9l4 4.5L14 3" fill="none" stroke="currentColor" stroke-width="2.4"/>"#,
        ),
    ),
    (
        "✗✘✖",
        sign(
            "cross",
            r#"<path d="M3 3l10 10M13 3L3 13" fill="none" stroke="currentColor" stroke-width="2.4"/>"#,
        ),
    ),
    (
        "☐",
        sign(
            "box",
            r#"<path d="M2 2h12v12H2Z" fill="none" stroke="currentColor" stroke-width="1.8"/>"#,
        ),
    ),
    (
        "☑",
        sign(
            "box-check",
            r#"<path d="M2 2h12v12H2ZM4.5 8l2.5 3 4.5-6" fill="none" stroke="currentColor" stroke-width="1.8"/>"#,
        ),
    ),
    (
        "☒",
        sign(
            "box-cross",
            r#"<path d="M2 2h12v12H2ZM5 5l6 6M11 5l-6 6" fill="none" stroke="currentColor" stroke-width="1.8"/>"#,
        ),
    ),
    (
        "⏺",
        sign(
            "disc",
            r#"<circle cx="8" cy="8" r="6.5" fill="currentColor"/>"#,
        ),
    ),
    ("○", sign("ring", RING)),
    (
        "◦",
        sign(
            "ring-small",
            r#"<circle cx="8" cy="8" r="3.5" fill="none" stroke="currentColor" stroke-width="2"/>"#,
        ),
    ),
    (
        "◉⊙",
        sign(
            "target",
            r#"<circle cx="8" cy="8" r="6.5" fill="none" stroke="currentColor" stroke-width="1.8"/><circle cx="8" cy="8" r="3" fill="currentColor"/>"#,
        ),
    ),
    (
        "⎿",
        sign(
            "corner",
            r#"<path d="M4 0V12H15" fill="none" stroke="currentColor" stroke-width="2"/>"#,
        ),
    ),
    (
        "⏵",
        sign("play", r#"<path d="M3 2L14 8L3 14Z" fill="currentColor"/>"#),
    ),
    (
        "⏸",
        sign(
            "pause",
            r#"<path d="M3 2h3.5v12H3ZM9.5 2H13v12H9.5Z" fill="currentColor"/>"#,
        ),
    ),
    (
        "⏹",
        sign("stop", r#"<path d="M2 2h12v12H2Z" fill="currentColor"/>"#),
    ),
    (
        "↵",
        sign(
            "return",
            r#"<path d="M14 3v6H3M7 5L3 9l4 4" fill="none" stroke="currentColor" stroke-width="2"/>"#,
        ),
    ),
    (
        "★",
        sign(
            "star",
            r#"<path d="M8 1l2.1 4.8 5.2.5-3.9 3.5 1.1 5.1L8 12.2 3.5 14.9l1.1-5.1L.7 6.3l5.2-.5Z" fill="currentColor"/>"#,
        ),
    ),
    (
        "☆",
        sign(
            "star-empty",
            r#"<path d="M8 2l1.8 4.1 4.5.4-3.4 3 1 4.4L8 11.6 4.1 13.9l1-4.4-3.4-3 4.5-.4Z" fill="none" stroke="currentColor" stroke-width="1.4"/>"#,
        ),
    ),
    (
        "ℹ",
        sign(
            "info",
            r#"<path d="M6.5 1.5h3v3h-3ZM5 6.5h4.5v6H12V15H4v-2.5h2.5V9H5Z" fill="currentColor"/>"#,
        ),
    ),
    (
        "✢",
        sign(
            "rays-4",
            r#"<path d="M8 1v14M1 8h14" fill="none" stroke="currentColor" stroke-width="2.2"/>"#,
        ),
    ),
    (
        "✻✽✶",
        sign(
            "rays-6",
            r#"<path d="M8 1v14M2 4.5l12 7M14 4.5l-12 7" fill="none" stroke="currentColor" stroke-width="2.2"/>"#,
        ),
    ),
    (
        "✳",
        sign(
            "rays-8",
            r#"<path d="M8 1v14M1 8h14M3 3l10 10M13 3L3 13" fill="none" stroke="currentColor" stroke-width="1.8"/>"#,
        ),
    ),
    (
        "✦",
        sign(
            "spark",
            r#"<path d="M8 0L10 6L16 8L10 10L8 16L6 10L0 8L6 6Z" fill="currentColor"/>"#,
        ),
    ),
];

/// The braille letters, which programs turn into a wheel while they work: one dot for each bit.
static BRAILLE: LazyLock<Vec<OwnedIcon>> = LazyLock::new(|| {
    const DOTS: [(u8, u8); 8] = [
        (0, 0),
        (0, 1),
        (0, 2),
        (1, 0),
        (1, 1),
        (1, 2),
        (0, 3),
        (1, 3),
    ];
    (0..=255u8)
        .map(|bits| {
            let body: String = (0..8)
                .filter(|dot| bits & (1 << dot) != 0)
                .map(|dot| {
                    let (x, y) = DOTS[dot];
                    let (x, y) = (5 + 6 * x, 2 + 4 * y);
                    format!(r#"<circle cx="{x}" cy="{y}" r="1.7" fill="currentColor"/>"#)
                })
                .collect();
            OwnedIcon::from_parts(format!("braille-{bits}"), 16.0, body)
        })
        .collect()
});

fn drawing(letter: char) -> Option<IconSource> {
    if let Some(bits) = u32::from(letter).checked_sub(0x2801).filter(|b| *b < 0xff) {
        return BRAILLE.get(bits as usize + 1).cloned().map(Into::into);
    }
    SIGNS
        .iter()
        .find(|(letters, _)| letters.contains(letter))
        .map(|(_, icon)| icon.into())
}

/// `words` with the signs drawn. It asks for nothing else than `text` does.
pub fn written(words: String, font: TextStyle, color: Color) -> El {
    let mut drawn = Vec::new();
    let mut hidden = Vec::new();
    let mut after_sign = false;
    for (at, letter) in words.char_indices() {
        // It only says how to draw the sign before it.
        let shape = drawing(letter);
        if shape.is_some() || (after_sign && letter == '\u{fe0f}') {
            hidden.push(at..at + letter.len_utf8());
        }
        after_sign = shape.is_some();
        drawn.extend(shape.map(|shape| (at, shape)));
    }
    let side = font.size * ADVANCE;
    let place = InlineBox::new(side, side).baseline(side * (1.0 - UNDER));
    let line = text(words).font(font).color(color).conceal(hidden);
    drawn.into_iter().fold(line, |line, (at, shape)| {
        line.inline(at, place, icon(shape, side).color(color).a11y_hidden())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sign_the_letters_lack_is_drawn_and_a_letter_is_not() {
        for letter in "✓✗☐☒⏺⎿✻✳⠋⠿⣿".chars() {
            assert!(drawing(letter).is_some(), "{letter} would be an empty box");
        }
        for letter in "aè│❯→●\u{2800}\u{2900}".chars() {
            assert!(
                drawing(letter).is_none(),
                "{letter} is in the font, or is nothing"
            );
        }
    }
}
