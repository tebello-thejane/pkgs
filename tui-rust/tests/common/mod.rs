//! Shared test support: fixtures, a recording clipboard, key helpers, text renders.
#![allow(dead_code)]

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use pkgs_tui::app::{App, Effect, Options, View};
use pkgs_tui::clipboard::Clipboard;
use pkgs_tui::model::parse_envelope;
use pkgs_tui::pkgs::{CacheOutcome, PkgsMsg, Step, step};
use pkgs_tui::state::UiState;
use pkgs_tui::theme::{Depth, Glyphs, Theme};
use pkgs_tui::timefmt::parse_ts;
use pkgs_tui::ui::Ui;

/// The instant every test pretends it is.
pub const NOW: &str = "2026-09-23T18:30:00+02:00";

/// `tui-fixtures/` at the project root, shared with the Python TUI.
pub fn shared(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("tui-fixtures")
        .join(name)
}

/// This crate's own fixtures: the spec's newer shapes (run ids, duplicates).
pub fn own(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join(name)
}

pub fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

pub struct Recorder(pub Rc<RefCell<Vec<String>>>);

impl Clipboard for Recorder {
    fn name(&self) -> String {
        "recorder".to_string()
    }

    fn copy(&mut self, text: &str) -> Result<(), String> {
        self.0.borrow_mut().push(text.to_string());
        Ok(())
    }
}

pub struct FailingClipboard;

impl Clipboard for FailingClipboard {
    fn name(&self) -> String {
        "broken".to_string()
    }

    fn copy(&mut self, _: &str) -> Result<(), String> {
        Err("no clipboard here".to_string())
    }
}

pub struct Harness {
    pub app: App,
    pub copied: Rc<RefCell<Vec<String>>>,
    /// Every effect the app has asked for, in order.
    pub effects: Vec<Effect>,
}

pub fn options() -> Options {
    Options {
        home: "/home/dev".to_string(),
        only_sources: None,
        use_cache: true,
        query: String::new(),
        pkgs_bin: Some("/home/dev/.local/bin/pkgs".to_string()),
    }
}

impl Harness {
    pub fn new() -> Harness {
        Harness::with(options(), UiState::default(), View::All)
    }

    pub fn with(opts: Options, state: UiState, view: View) -> Harness {
        let copied = Rc::new(RefCell::new(Vec::new()));
        let mut app = App::new(opts, Box::new(Recorder(copied.clone())), state, view);
        app.tick(parse_ts(NOW).unwrap(), 0);
        app.start();
        let mut h = Harness {
            app,
            copied,
            effects: Vec::new(),
        };
        h.drain();
        h
    }

    /// Collect the effects the app queued since the last call.
    pub fn drain(&mut self) -> Vec<Effect> {
        let new = self.app.take_effects();
        self.effects.extend(new.clone());
        new
    }

    pub fn cache(&mut self, path: &Path) {
        let env = parse_envelope(&read(path)).expect("fixture envelope");
        self.app
            .on_pkgs(PkgsMsg::Cache(CacheOutcome::Loaded(Box::new(env))));
        self.drain();
    }

    /// Replay a `--jsonl` fixture as run 1, the way the process layer would deliver it.
    pub fn live(&mut self, path: &Path) {
        self.live_as(path, 1);
    }

    pub fn live_as(&mut self, path: &Path, run: u64) {
        for msg in stream(path, run) {
            self.app.on_pkgs(msg);
        }
        self.drain();
    }

    /// Cache, then the full live run, from the shared fixtures.
    pub fn loaded() -> Harness {
        let mut h = Harness::new();
        h.cache(&shared("envelope-full.json"));
        h.live(&shared("jsonl-full.txt"));
        h
    }

    /// Cache, then the full live run, from the spec-shaped fixtures.
    pub fn loaded_spec() -> Harness {
        let mut h = Harness::new();
        h.cache(&own("envelope-spec.json"));
        h.live(&own("jsonl-spec.txt"));
        h
    }

    pub fn keys(&mut self, text: &str) {
        for c in text.chars() {
            self.app.on_key(key(KeyCode::Char(c)));
        }
        self.drain();
    }

    pub fn key(&mut self, code: KeyCode) {
        self.app.on_key(key(code));
        self.drain();
    }

    pub fn ctrl(&mut self, c: char) {
        self.app
            .on_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL));
        self.drain();
    }

    pub fn selected_name(&self) -> String {
        self.app
            .selected_package()
            .map(|p| p.name.clone())
            .unwrap_or_default()
    }

    pub fn toast(&self) -> String {
        self.app
            .toast
            .as_ref()
            .map(|t| t.text.clone())
            .unwrap_or_default()
    }

    pub fn screen(&mut self, w: u16, h: u16) -> String {
        render(&mut self.app, w, h, false)
    }
}

pub fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

/// The messages a `--jsonl` fixture produces, ending the way `pkgs::stream_live` does.
pub fn stream(path: &Path, run: u64) -> Vec<PkgsMsg> {
    let mut out = Vec::new();
    let mut ended = false;
    for line in read(path).lines() {
        match step(run, line) {
            Step::Send(msg) => {
                ended |= matches!(msg, PkgsMsg::End { .. });
                out.push(msg);
            }
            Step::Skip => {}
            Step::Schema(schema) => {
                out.push(PkgsMsg::StreamSchema { run, schema });
                return out;
            }
            Step::Malformed(message) => {
                out.push(PkgsMsg::StreamFailed { run, message });
                return out;
            }
        }
    }
    if !ended {
        out.push(PkgsMsg::StreamFailed {
            run,
            message: "exit 9".to_string(),
        });
    }
    out
}

/// Draw one frame without colour and return it as text, trailing spaces trimmed.
pub fn render(app: &mut App, w: u16, h: u16, ascii: bool) -> String {
    let ui = Ui::new(Theme::new(Depth::Mono), Glyphs::new(ascii));
    let mut terminal = Terminal::new(TestBackend::new(w, h)).expect("test terminal");
    terminal.draw(|frame| ui.render(frame, app)).expect("draw");
    let buffer = terminal.backend().buffer();
    let mut out = String::new();
    for y in 0..buffer.area.height {
        let mut line = String::new();
        for x in 0..buffer.area.width {
            line.push_str(buffer[(x, y)].symbol());
        }
        out.push_str(line.trim_end());
        out.push('\n');
    }
    out
}

/// Compare a render with `tests/golden/<name>.txt`. Goldens are regenerated only on
/// request: `UPDATE_GOLDEN=1 cargo test`.
pub fn golden(name: &str, actual: &str) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("golden")
        .join(format!("{name}.txt"));
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        std::fs::write(&path, actual).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        return;
    }
    let expected = std::fs::read_to_string(&path).unwrap_or_else(|_| {
        panic!(
            "no golden at {}; create it with UPDATE_GOLDEN=1 cargo test",
            path.display()
        )
    });
    if expected != actual {
        panic!(
            "render differs from {}\n--- expected\n{expected}\n--- actual\n{actual}",
            path.display()
        );
    }
}
