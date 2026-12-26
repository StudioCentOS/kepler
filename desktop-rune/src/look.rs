//! The colours, letters and small pieces of Kepler, with the values its style sheets have today.

use crate::signs::written;
use rune::tok::TextStyle;
use rune::{Align, Color, Cycle, El, Icon, col, el, icon, row, text};

pub struct Look {
    pub back: Color,
    pub surface: Color,
    pub raised: Color,
    pub hover: Color,
    pub line: Color,
    pub ink: Color,
    pub quiet: Color,
    pub faint: Color,
    pub accent: Color,
    pub chosen: Color,
    pub ok: Color,
    pub warn: Color,
    pub danger: Color,
}

const WAITING: u32 = 0x89b4fa;

/// `kp-beat` in `calm.css`: 1.2 seconds, slow at both ends. It stays still for who asked for less motion.
const BEAT: Cycle = Cycle {
    period: 1.2,
    phase: 0.0,
    stops: &[
        (0.0, 1.0),
        (0.125, 0.916),
        (0.25, 0.675),
        (0.375, 0.434),
        (0.5, 0.35),
        (0.625, 0.434),
        (0.75, 0.675),
        (0.875, 0.916),
        (1.0, 1.0),
    ],
    still: 1.0,
    fps: 30.0,
};

const fn arrow(name: &'static str, body: &'static str) -> Icon {
    Icon {
        name,
        view: 24.0,
        body,
    }
}

pub static BACK: Icon = arrow(
    "back",
    r#"<path d="M12 19L5 12L12 5M19 12H5" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/>"#,
);
pub static SEND: Icon = arrow(
    "send",
    r#"<path d="M5 12L12 5L19 12M12 19V5" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/>"#,
);
pub static OPENS: Icon = arrow(
    "opens",
    r#"<path d="M6 9L12 15L18 9" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/>"#,
);

impl Look {
    /// `catppuccin-mocha` and `catppuccin-latte` in `commandCenter.css`.
    pub fn of(dark: bool) -> Look {
        let c = Color::srgb;
        if dark {
            Look {
                back: c(0x20213a),
                surface: c(0x1b1c31),
                raised: c(0x303253),
                hover: c(0x3b3e63),
                line: c(0xd0d6f0).alpha(0.12),
                ink: c(0xe4e8f8),
                quiet: c(0xbcc3e2),
                faint: c(0xa3a9cc),
                accent: c(0xf2b566),
                chosen: c(0xf2b566).alpha(0.14),
                ok: c(0xa3dba0),
                warn: c(0xf2d29b),
                danger: c(0xf08ca6),
            }
        } else {
            Look {
                back: c(0xf5f0e8),
                surface: c(0xece6dd),
                raised: c(0xe2dbd2),
                hover: c(0xd6cec3),
                line: c(0x45425f).alpha(0.18),
                ink: c(0x2f2c47),
                quiet: c(0x565370),
                faint: c(0x5f5b78),
                accent: c(0x8f4e06),
                chosen: c(0xb3650b).alpha(0.14),
                ok: c(0x2a6a2e),
                warn: c(0x8c5307),
                danger: c(0xa91f3f),
            }
        }
    }

    pub fn state(&self, state: crate::agents::Attention) -> Color {
        use crate::agents::Attention::*;
        match state {
            NeedsYou => self.danger,
            Working => self.warn,
            Waiting => Color::srgb(WAITING),
            Done => self.ok,
            Idle => self.faint,
        }
    }

    /// The dot that tells a state. An idle one is only a ring.
    pub fn dot(&self, state: crate::agents::Attention) -> El {
        let dot = el().size(8.0, 8.0).radius(4.0).shrink_by(0.0);
        if state == crate::agents::Attention::Idle {
            dot.border(1.5, self.faint)
        } else if state == crate::agents::Attention::Working {
            dot.fill(self.state(state)).cycle(BEAT)
        } else {
            dot.fill(self.state(state))
        }
    }

    pub fn problem(&self, said: &str) -> El {
        text(said.to_string())
            .font(SMALL)
            .color(self.danger)
            .wrap()
            .role("alert")
    }

    pub fn button(&self, key: String, name: &str) -> El {
        row()
            .key(key)
            .role("button")
            .label(name)
            .focusable(true)
            .focus_ring(2.0, -2.0, self.accent)
            .w_full()
            .min_h(44.0)
            .px(14.0)
            .py(8.0)
            .items_center()
            .radius(10.0)
            .border(1.0, self.line)
            .fill(self.raised)
            .hover_fill(self.hover)
            .child(written(name.to_string(), BODY, self.ink).wrap())
    }

    /// A square button with a drawing instead of words. `name` is what a screen reader says.
    pub fn icon(&self, key: &str, name: &str, drawing: &'static Icon) -> El {
        row()
            .key(key.to_string())
            .role("button")
            .label(name)
            .focusable(true)
            .focus_ring(2.0, -2.0, self.accent)
            .size(44.0, 44.0)
            .shrink_by(0.0)
            .center()
            .radius(10.0)
            .hover_fill(self.hover)
            .child(icon(drawing, 16.0).color(self.quiet))
    }

    /// What a side shows when there is nothing in it.
    pub fn nothing(&self, title: &str, about: &str) -> El {
        col().w_full().grow(1.0).center().padding(24.0).child(
            col()
                .max_w(320.0)
                .items_center()
                .gap(6.0)
                .child(text(title.to_string()).font(LARGE).color(self.ink))
                .child(
                    text(about.to_string())
                        .font(SMALL)
                        .color(self.quiet)
                        .wrap()
                        .align(Align::Center),
                ),
        )
    }
}

// The steps of `--cc-fs-*`, in points, with lines one and a half times as tall. An even height keeps
// the dot beside them on whole pixels.
pub const TINY: TextStyle = TextStyle::new(12.0, 400.0).lh(18.0);
pub const TINY_STRONG: TextStyle = TextStyle::new(12.0, 600.0).lh(18.0);
pub const SMALL: TextStyle = TextStyle::new(13.0, 400.0).lh(20.0);
pub const BODY: TextStyle = TextStyle::new(14.0, 400.0).lh(21.0);
pub const NAME: TextStyle = TextStyle::new(14.0, 550.0).lh(22.0);
pub const LARGE: TextStyle = TextStyle::new(18.0, 600.0).lh(27.0);
pub const TITLE: TextStyle = TextStyle::new(24.0, 650.0).lh(36.0);
pub const CODE: TextStyle = TextStyle::new(13.0, 400.0).mono().lh(19.5);

pub const FONTS: &[&[u8]] = &[
    include_bytes!("../../desktop/src/renderer/src/assets/fonts/PlusJakartaSans.woff2"),
    include_bytes!("../../desktop/src/renderer/src/assets/fonts/JetBrainsMono.woff2"),
];
pub const FAMILIES: (&str, &str) = ("Plus Jakarta Sans", "JetBrains Mono");
