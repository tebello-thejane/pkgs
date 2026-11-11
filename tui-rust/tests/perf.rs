//! SPEC-tui §10: a filter keystroke redraws within 16 ms with 2 000 rows.
//!
//! The bound is asserted as written in a release build (`cargo test --release`). A debug
//! build is several times slower by construction, so it gets a looser bound that still
//! catches an accidental quadratic.

mod common;

use std::time::{Duration, Instant};

use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::KeyCode;

use common::*;
use pkgs_tui::model::parse_envelope;
use pkgs_tui::pkgs::{CacheOutcome, PkgsMsg};
use pkgs_tui::theme::{Depth, Glyphs, Theme};
use pkgs_tui::ui::Ui;

fn big_envelope(n: usize) -> String {
    let sources = ["apt", "cargo", "npm", "loose"];
    let packages: Vec<String> = (0..n)
        .map(|i| {
            let source = sources[i % sources.len()];
            format!(
                r#"{{"name":"package-{i:04}-{source}","version":"1.{}.{}","source":"{source}","scope":"user","path":"/home/wsl/.local/share/{source}/bin/tool-{i}","bins":["tool-{i}","t{i}"],"installed_at":"2026-0{}-1{}T10:44:00+02:00","installed_at_basis":"manager","requested":{},"origin":null,"commands":{{"remove":"x {i}"}},"extra":{{}},"instance_id":"id-{i}"}}"#,
                i % 40,
                i % 7,
                1 + i % 9,
                i % 10,
                i % 5 != 0
            )
        })
        .collect();
    let source_rows: Vec<String> = sources
        .iter()
        .map(|s| format!(r#"{{"id":"{s}","label":"{s}","available":true,"enabled":true}}"#))
        .collect();
    format!(
        r#"{{"schema":1,"generated_at":"2026-09-23T15:40:12+02:00","sources":[{}],"packages":[{}]}}"#,
        source_rows.join(","),
        packages.join(",")
    )
}

#[test]
fn a_filter_keystroke_redraws_two_thousand_rows_inside_a_frame() {
    let mut h = Harness::new();
    let env = parse_envelope(&big_envelope(2000)).unwrap();
    h.app
        .on_pkgs(PkgsMsg::Cache(CacheOutcome::Loaded(Box::new(env))));
    assert_eq!(h.app.rows.len(), 2000);

    let ui = Ui::new(Theme::new(Depth::Rgb), Glyphs::new(false));
    let mut terminal = Terminal::new(TestBackend::new(200, 60)).unwrap();
    terminal.draw(|f| ui.render(f, &mut h.app)).unwrap();
    h.app.on_key(key(KeyCode::Char('/')));

    let mut worst = Duration::ZERO;
    for c in "pk1t".chars() {
        let start = Instant::now();
        h.app.on_key(key(KeyCode::Char(c)));
        terminal.draw(|f| ui.render(f, &mut h.app)).unwrap();
        worst = worst.max(start.elapsed());
    }
    assert!(!h.app.visible.is_empty() && h.app.visible.len() < 2000);

    let bound = if cfg!(debug_assertions) {
        Duration::from_millis(120)
    } else {
        Duration::from_millis(16)
    };
    eprintln!("worst keystroke-to-redraw with 2000 rows: {worst:?} (bound {bound:?})");
    assert!(worst <= bound, "{worst:?} exceeds {bound:?}");
}
