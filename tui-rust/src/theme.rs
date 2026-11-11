//! Colours and glyphs.
//!
//! Colour only reinforces: every state also has its own glyph (SPEC-tui §10), so the
//! 16-colour and no-colour modes lose nothing but polish. Body text keeps the terminal's
//! own foreground, so the palette reads on light and dark backgrounds alike.

use ratatui::style::{Color, Modifier, Style};
use ratatui::symbols::border;

use crate::cli::ColorMode;
use crate::timefmt::Recency;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Depth {
    Rgb,
    Ansi,
    Mono,
}

/// The facts colour detection depends on.
#[derive(Debug, Clone, Default)]
pub struct ColorEnv {
    pub no_color: bool,
    pub colorterm: String,
    pub term: String,
    pub wt_session: bool,
}

impl ColorEnv {
    pub fn from_system() -> ColorEnv {
        let var = |n: &str| std::env::var(n).unwrap_or_default();
        ColorEnv {
            no_color: !var("NO_COLOR").is_empty(),
            colorterm: var("COLORTERM"),
            term: var("TERM"),
            wt_session: !var("WT_SESSION").is_empty(),
        }
    }
}

/// Decide the colour depth. An explicit `--color` wins; `NO_COLOR` wins over detection.
pub fn depth(mode: ColorMode, env: &ColorEnv) -> Depth {
    match mode {
        ColorMode::Rgb => Depth::Rgb,
        ColorMode::Ansi => Depth::Ansi,
        ColorMode::None => Depth::Mono,
        ColorMode::Auto => {
            if env.no_color || env.term == "dumb" {
                Depth::Mono
            } else if env.colorterm == "truecolor"
                || env.colorterm == "24bit"
                || env.wt_session
                || env.term.ends_with("-direct")
            {
                Depth::Rgb
            } else {
                Depth::Ansi
            }
        }
    }
}

const fn rgb(hex: u32) -> Color {
    Color::Rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

/// One hue per known source, in the order pkgs lists them. Unknown ids hash onto the wheel.
const SOURCE_HUES: [(&str, u32, Color); 12] = [
    ("apt", 0xf7768e, Color::Red),
    ("snap", 0xff9e64, Color::LightRed),
    ("flatpak", 0x7aa2f7, Color::Blue),
    ("brew", 0xe0af68, Color::Yellow),
    ("cargo", 0xbb9af7, Color::Magenta),
    ("uv", 0x9ece6a, Color::Green),
    ("npm", 0x7dcfff, Color::Cyan),
    ("pnpm", 0x2ac3de, Color::LightCyan),
    ("go", 0x73daca, Color::LightGreen),
    ("pipx", 0xc3e88d, Color::LightYellow),
    ("webi", 0xf5a9d0, Color::LightMagenta),
    ("loose", 0xa9b1d6, Color::Gray),
];

#[derive(Debug, Clone)]
pub struct Theme {
    pub depth: Depth,
    muted: Color,
    border: Color,
    accent: Color,
    accent2: Color,
    ok: Color,
    warn: Color,
    err: Color,
    sel_bg: Color,
    on_accent: Color,
    chip_bg: Color,
}

impl Theme {
    pub fn new(depth: Depth) -> Theme {
        match depth {
            Depth::Rgb => Theme {
                depth,
                muted: rgb(0x7f88ad),
                border: rgb(0x4a5275),
                accent: rgb(0x7aa2f7),
                accent2: rgb(0xbb9af7),
                ok: rgb(0x9ece6a),
                warn: rgb(0xe0af68),
                err: rgb(0xf7768e),
                sel_bg: rgb(0x2c3a66),
                on_accent: rgb(0x16161e),
                chip_bg: rgb(0x2a2f45),
            },
            Depth::Ansi => Theme {
                depth,
                muted: Color::DarkGray,
                border: Color::DarkGray,
                accent: Color::Blue,
                accent2: Color::Magenta,
                ok: Color::Green,
                warn: Color::Yellow,
                err: Color::Red,
                sel_bg: Color::Reset,
                on_accent: Color::Black,
                chip_bg: Color::Reset,
            },
            Depth::Mono => Theme {
                depth,
                muted: Color::Reset,
                border: Color::Reset,
                accent: Color::Reset,
                accent2: Color::Reset,
                ok: Color::Reset,
                warn: Color::Reset,
                err: Color::Reset,
                sel_bg: Color::Reset,
                on_accent: Color::Reset,
                chip_bg: Color::Reset,
            },
        }
    }

    fn mono(&self) -> bool {
        self.depth == Depth::Mono
    }

    fn fg(&self, color: Color) -> Style {
        if self.mono() {
            Style::default()
        } else {
            Style::default().fg(color)
        }
    }

    /// Body text: the terminal's own foreground.
    pub fn text(&self) -> Style {
        Style::default()
    }

    pub fn bold(&self) -> Style {
        Style::default().add_modifier(Modifier::BOLD)
    }

    /// Secondary text: labels, units, hints.
    pub fn muted(&self) -> Style {
        if self.mono() {
            Style::default().add_modifier(Modifier::DIM)
        } else {
            self.fg(self.muted)
        }
    }

    /// A row that is not `requested`: a dependency, a runtime.
    pub fn dimmed(&self) -> Style {
        self.muted()
    }

    /// A row from the cache that the live run has not confirmed yet.
    pub fn stale(&self) -> Style {
        self.muted().add_modifier(Modifier::ITALIC)
    }

    pub fn border(&self) -> Style {
        if self.mono() {
            Style::default().add_modifier(Modifier::DIM)
        } else {
            self.fg(self.border)
        }
    }

    pub fn border_focus(&self) -> Style {
        self.fg(self.accent).add_modifier(Modifier::BOLD)
    }

    pub fn accent(&self) -> Style {
        self.fg(self.accent)
    }

    pub fn accent2(&self) -> Style {
        self.fg(self.accent2)
    }

    pub fn ok(&self) -> Style {
        self.fg(self.ok)
    }

    pub fn warn(&self) -> Style {
        self.fg(self.warn)
    }

    pub fn err(&self) -> Style {
        self.fg(self.err).add_modifier(Modifier::BOLD)
    }

    /// The brand chip and the active tab: text on the accent colour.
    pub fn chip(&self) -> Style {
        match self.depth {
            Depth::Mono => Style::default().add_modifier(Modifier::REVERSED | Modifier::BOLD),
            _ => Style::default()
                .fg(self.on_accent)
                .bg(self.accent)
                .add_modifier(Modifier::BOLD),
        }
    }

    /// A key cap in the footer and the details pane.
    pub fn key(&self) -> Style {
        match self.depth {
            Depth::Rgb => Style::default()
                .fg(self.accent)
                .bg(self.chip_bg)
                .add_modifier(Modifier::BOLD),
            Depth::Ansi => self.fg(self.accent).add_modifier(Modifier::BOLD),
            Depth::Mono => Style::default().add_modifier(Modifier::BOLD),
        }
    }

    /// The selected row. Patched over the row's own spans, so their colours survive.
    pub fn selected(&self) -> Style {
        match self.depth {
            Depth::Rgb => Style::default()
                .bg(self.sel_bg)
                .add_modifier(Modifier::BOLD),
            _ => Style::default().add_modifier(Modifier::REVERSED),
        }
    }

    /// The selection marker in a panel that does not have the focus.
    pub fn selected_unfocused(&self) -> Style {
        match self.depth {
            Depth::Rgb => Style::default().bg(self.chip_bg),
            _ => Style::default().add_modifier(Modifier::UNDERLINED),
        }
    }

    /// Characters the filter matched.
    pub fn matched(&self) -> Style {
        match self.depth {
            Depth::Mono => Style::default().add_modifier(Modifier::BOLD | Modifier::UNDERLINED),
            _ => self.fg(self.warn).add_modifier(Modifier::BOLD),
        }
    }

    pub fn header(&self) -> Style {
        self.fg(self.accent2).add_modifier(Modifier::BOLD)
    }

    /// The colour that belongs to a source id.
    pub fn source(&self, id: &str) -> Style {
        if self.mono() {
            return Style::default();
        }
        let slot = SOURCE_HUES
            .iter()
            .position(|(name, _, _)| *name == id)
            .unwrap_or_else(|| {
                id.bytes()
                    .fold(7usize, |h, b| h.wrapping_mul(31).wrapping_add(b as usize))
                    % SOURCE_HUES.len()
            });
        let (_, hex, ansi) = SOURCE_HUES[slot];
        match self.depth {
            Depth::Rgb => self.fg(rgb(hex)),
            _ => self.fg(ansi),
        }
    }

    pub fn recency(&self, r: Recency) -> Style {
        match r {
            Recency::Day => self.fg(self.ok).add_modifier(Modifier::BOLD),
            Recency::Week => self.fg(self.ok),
            Recency::Month => self.text(),
            Recency::Older => self.muted(),
        }
    }
}

/// Every glyph the UI draws, in a Unicode and an ASCII (`--ascii`) set.
#[derive(Debug, Clone)]
pub struct Glyphs {
    pub ascii: bool,
    pub ellipsis: &'static str,
    pub checked: &'static str,
    pub unchecked: &'static str,
    pub error: &'static str,
    pub done: &'static str,
    pub none: &'static str,
    pub dup_runs: &'static str,
    pub dup_hidden: &'static str,
    pub cursor: &'static str,
    pub asc: &'static str,
    pub desc: &'static str,
    pub arrow: &'static str,
    pub dot: &'static str,
    pub added: &'static str,
    pub removed: &'static str,
    pub changed: &'static str,
    pub live: &'static str,
    pub caret: &'static str,
    pub thumb: &'static str,
    pub track: &'static str,
    pub rule: &'static str,
    pub spinner: &'static [&'static str],
    pub border: border::Set<'static>,
}

const ASCII_BORDER: border::Set<'static> = border::Set {
    top_left: "+",
    top_right: "+",
    bottom_left: "+",
    bottom_right: "+",
    vertical_left: "|",
    vertical_right: "|",
    horizontal_top: "-",
    horizontal_bottom: "-",
};

impl Glyphs {
    pub fn new(ascii: bool) -> Glyphs {
        if ascii {
            Glyphs {
                ascii,
                ellipsis: "...",
                checked: "[x]",
                unchecked: "[ ]",
                error: "!",
                done: " ",
                none: "-",
                dup_runs: "*",
                dup_hidden: "~",
                cursor: ">",
                asc: "^",
                desc: "v",
                arrow: "->",
                dot: "|",
                added: "+",
                removed: "-",
                changed: "~",
                live: "*",
                caret: "_",
                thumb: "#",
                track: "|",
                rule: "-",
                spinner: &["|", "/", "-", "\\"],
                border: ASCII_BORDER,
            }
        } else {
            Glyphs {
                ascii,
                ellipsis: "…",
                checked: "●",
                unchecked: "○",
                error: "✗",
                done: " ",
                none: "–",
                dup_runs: "◆",
                dup_hidden: "◇",
                cursor: "▌",
                asc: "▲",
                desc: "▼",
                arrow: "→",
                dot: "·",
                added: "+",
                removed: "−",
                changed: "~",
                live: "●",
                caret: "▏",
                thumb: "┃",
                track: "│",
                rule: "─",
                spinner: &["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"],
                border: border::ROUNDED,
            }
        }
    }

    /// The spinner frame for a monotonic clock reading.
    pub fn spin(&self, mono_ms: u64) -> &'static str {
        self.spinner[(mono_ms / 80) as usize % self.spinner.len()]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(colorterm: &str, term: &str, wt: bool, no_color: bool) -> ColorEnv {
        ColorEnv {
            no_color,
            colorterm: colorterm.into(),
            term: term.into(),
            wt_session: wt,
        }
    }

    #[test]
    fn depth_detection() {
        let cases = [
            (
                ColorMode::Auto,
                env("truecolor", "xterm-256color", false, false),
                Depth::Rgb,
            ),
            (
                ColorMode::Auto,
                env("24bit", "xterm", false, false),
                Depth::Rgb,
            ),
            (
                ColorMode::Auto,
                env("", "xterm-256color", true, false),
                Depth::Rgb,
            ),
            (
                ColorMode::Auto,
                env("", "xterm-direct", false, false),
                Depth::Rgb,
            ),
            (
                ColorMode::Auto,
                env("", "xterm-256color", false, false),
                Depth::Ansi,
            ),
            (
                ColorMode::Auto,
                env("truecolor", "xterm", true, true),
                Depth::Mono,
            ),
            (ColorMode::Auto, env("", "dumb", false, false), Depth::Mono),
            (ColorMode::Rgb, env("", "dumb", false, true), Depth::Rgb),
            (
                ColorMode::Ansi,
                env("truecolor", "xterm", true, false),
                Depth::Ansi,
            ),
            (
                ColorMode::None,
                env("truecolor", "xterm", true, false),
                Depth::Mono,
            ),
        ];
        for (mode, e, want) in cases {
            assert_eq!(depth(mode, &e), want, "{mode:?} {e:?}");
        }
    }

    #[test]
    fn mono_uses_no_colour_at_all() {
        let t = Theme::new(Depth::Mono);
        for style in [
            t.text(),
            t.muted(),
            t.accent(),
            t.err(),
            t.chip(),
            t.key(),
            t.selected(),
            t.matched(),
            t.source("apt"),
            t.source("something-new"),
        ] {
            assert_eq!(style.fg, None, "{style:?}");
            assert_eq!(style.bg, None, "{style:?}");
        }
    }

    #[test]
    fn unknown_sources_get_a_stable_colour() {
        let t = Theme::new(Depth::Rgb);
        assert_eq!(t.source("my-own-source"), t.source("my-own-source"));
        assert!(t.source("my-own-source").fg.is_some());
        assert_ne!(t.source("apt"), t.source("cargo"));
    }

    #[test]
    fn ascii_glyphs_are_ascii() {
        let g = Glyphs::new(true);
        let all = [
            g.ellipsis,
            g.checked,
            g.unchecked,
            g.error,
            g.done,
            g.none,
            g.dup_runs,
            g.dup_hidden,
            g.cursor,
            g.asc,
            g.desc,
            g.arrow,
            g.dot,
            g.added,
            g.removed,
            g.changed,
            g.live,
            g.caret,
            g.thumb,
            g.track,
            g.rule,
            g.border.top_left,
            g.border.horizontal_top,
            g.border.vertical_left,
        ];
        for s in all.iter().chain(g.spinner.iter()) {
            assert!(s.is_ascii(), "{s:?}");
        }
    }
}
