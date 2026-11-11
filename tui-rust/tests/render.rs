//! Golden renders: one frame per situation, drawn without colour into a test backend
//! and compared with `tests/golden/*.txt`. Regenerate deliberately:
//! `UPDATE_GOLDEN=1 cargo test --test render`.

mod common;

use ratatui::crossterm::event::KeyCode;

use common::*;
use pkgs_tui::app::View;
use pkgs_tui::model::parse_diff;
use pkgs_tui::pkgs::{DiffOutcome, PkgsMsg};
use pkgs_tui::state::UiState;
use pkgs_tui::text::width;

/// No line of a frame may be wider than the terminal it was drawn for.
fn check(name: &str, screen: &str, w: usize) {
    for line in screen.lines() {
        assert!(width(line) <= w, "{name}: line wider than {w}: {line:?}");
    }
    golden(name, screen);
}

#[test]
fn all_view() {
    let mut h = Harness::loaded();
    check("all", &h.screen(120, 30), 120);
}

#[test]
fn all_view_from_the_cache_only() {
    let mut h = Harness::new();
    h.cache(&shared("envelope-full.json"));
    check("all_cached", &h.screen(120, 30), 120);
}

#[test]
fn all_view_filtered() {
    let mut h = Harness::loaded();
    h.keys("/rg");
    check("all_filter_rg", &h.screen(120, 30), 120);
}

#[test]
fn all_view_scrolled_to_the_end() {
    let mut h = Harness::loaded();
    h.keys("G");
    check("all_end", &h.screen(120, 30), 120);
}

#[test]
fn recent_view() {
    let mut h = Harness::loaded();
    h.keys("n");
    check("recent", &h.screen(120, 30), 120);
}

#[test]
fn diff_view() {
    let mut h = Harness::loaded();
    h.keys("d");
    let diff = parse_diff(&read(&shared("diff-full.json"))).unwrap();
    h.app.on_pkgs(PkgsMsg::Diff {
        request: 1,
        outcome: DiffOutcome::Loaded(Box::new(diff)),
    });
    h.keys("j");
    check("diff", &h.screen(120, 30), 120);
}

#[test]
fn dups_view() {
    let mut h = Harness::loaded_spec();
    h.keys("D");
    h.key(KeyCode::End);
    check("dups", &h.screen(120, 30), 120);
}

#[test]
fn dups_view_on_a_copy_no_source_owns() {
    let mut h = Harness::loaded_spec();
    h.keys("Djjjj");
    check("dups_unowned", &h.screen(120, 30), 120);
}

#[test]
fn duplicate_markers_in_the_all_view() {
    let mut h = Harness::loaded_spec();
    h.key(KeyCode::End);
    check("all_spec_markers", &h.screen(120, 30), 120);
}

#[test]
fn details_dock_right_on_a_wide_terminal() {
    let mut h = Harness::loaded_spec();
    h.key(KeyCode::End);
    check("wide", &h.screen(170, 30), 170);
}

#[test]
fn adapter_error_with_the_failed_source_focused() {
    let mut h = Harness::new();
    h.cache(&shared("envelope-full.json"));
    h.live(&shared("jsonl-adapter-error.txt"));
    h.key(KeyCode::Tab);
    h.keys("j");
    check("adapter_error", &h.screen(120, 30), 120);
}

#[test]
fn help_overlay() {
    let mut h = Harness::loaded();
    h.keys("?");
    check("help", &h.screen(120, 34), 120);
}

#[test]
fn snapshot_prompt() {
    let mut h = Harness::loaded_spec();
    h.keys("w");
    check("snapshot_prompt", &h.screen(120, 30), 120);
}

#[test]
fn below_80_by_24_the_sidebar_and_details_collapse() {
    let mut h = Harness::loaded();
    let screen = h.screen(70, 20);
    assert!(!screen.contains("Sources") && !screen.contains("Details"));
    check("compact", &screen, 70);

    // The status bar shows only the toast.
    h.keys("Y");
    let screen = h.screen(70, 20);
    let last = screen.lines().last().unwrap();
    assert_eq!(last.trim(), "copied: @agentclientprotocol/claude-agent-acp");
}

#[test]
fn ascii_mode_draws_no_non_ascii_glyph_of_its_own() {
    let mut h = Harness::loaded_spec();
    h.keys("D");
    let dups = render(&mut h.app, 120, 30, true);
    h.key(KeyCode::Esc);
    h.keys("?");
    let help = render(&mut h.app, 120, 34, true);
    h.keys("q");
    let all = render(&mut h.app, 120, 30, true);
    for (name, screen) in [("dups", &dups), ("help", &help), ("all", &all)] {
        assert!(screen.is_ascii(), "{name} has non-ASCII:\n{screen}");
    }
    golden("ascii_all", &all);
    golden("ascii_dups", &dups);
}

#[test]
fn an_empty_inventory() {
    let mut h = Harness::new();
    h.cache(&shared("envelope-empty.json"));
    check("empty", &h.screen(120, 30), 120);
}

#[test]
fn every_size_from_tiny_to_huge_draws_without_panicking() {
    let mut h = Harness::loaded_spec();
    for view in ["", "n", "d", "D"] {
        h.key(KeyCode::Esc);
        h.keys(view);
        for (w, hgt) in [
            (1, 1),
            (19, 4),
            (20, 5),
            (40, 10),
            (79, 23),
            (80, 24),
            (149, 40),
            (150, 40),
            (300, 90),
        ] {
            let screen = h.screen(w, hgt);
            for line in screen.lines() {
                assert!(width(line) <= w as usize, "{view:?} at {w}x{hgt}: {line:?}");
            }
        }
    }
    let mut h = Harness::with(options(), UiState::default(), View::Dups);
    h.screen(120, 30);
}
