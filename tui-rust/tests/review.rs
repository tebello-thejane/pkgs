//! Regression tests for the defects the independent review of 12 November 2026 proved.
//! Each test is named for the review entry it pins (`R-NN`); the entries are described
//! in `FINDINGS.md`.

mod common;

use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::KeyCode;

use common::*;
use pkgs_tui::app::{DiffState, Effect, Focus, View};
use pkgs_tui::model::{Diff, Envelope, Package, Source, parse_diff, parse_envelope};
use pkgs_tui::pkgs::{
    CacheOutcome, DiffOutcome, Observation, PkgsMsg, SnapshotOutcome, Step, step,
};
use pkgs_tui::state::UiState;
use pkgs_tui::theme::{Depth, Glyphs, Theme};
use pkgs_tui::ui::Ui;

fn select(h: &mut Harness, name: &str) {
    h.key(KeyCode::Home);
    for _ in 0..h.app.visible.len() {
        if h.selected_name() == name {
            return;
        }
        h.keys("j");
    }
    panic!("{name} is not on screen");
}

fn load(h: &mut Harness, env: Envelope) {
    h.app
        .on_pkgs(PkgsMsg::Cache(CacheOutcome::Loaded(Box::new(env))));
    h.drain();
}

fn package(name: &str, source: &str) -> Package {
    Package {
        name: name.to_string(),
        source: source.to_string(),
        requested: true,
        ..Default::default()
    }
}

fn source(id: &str) -> Source {
    Source {
        id: id.to_string(),
        available: true,
        enabled: true,
        ..Default::default()
    }
}

fn last_diff(h: &Harness) -> (u64, Observation) {
    h.effects
        .iter()
        .rev()
        .find_map(|e| match e {
            Effect::RunDiff {
                request,
                observation,
            } => Some((*request, observation.clone())),
            _ => None,
        })
        .expect("a diff was requested")
}

fn full_diff() -> Diff {
    parse_diff(&read(&shared("diff-full.json"))).unwrap()
}

#[test]
fn r01_the_selection_holds_its_row_at_every_step_of_a_refresh() {
    let mut h = Harness::loaded();
    select(&mut h, "cron");
    h.keys("r");
    for (n, msg) in stream(&shared("jsonl-full.txt"), 2).into_iter().enumerate() {
        h.app.on_pkgs(msg);
        assert_eq!(h.selected_name(), "cron", "after stream message {n}");
    }
}

#[test]
fn r01_the_selection_holds_its_row_when_a_source_disappears() {
    let mut env = parse_envelope(&read(&shared("envelope-full.json"))).unwrap();
    // A source the live run will not list, whose rows sit in front of everything else.
    env.sources.insert(0, source("ghost"));
    for i in 0..5 {
        env.packages
            .insert(0, package(&format!("ghost-{i}"), "ghost"));
    }
    let mut h = Harness::new();
    load(&mut h, env);
    select(&mut h, "parted");
    h.live(&shared("jsonl-full.txt"));
    assert!(h.app.sources.iter().all(|s| s.id != "ghost"));
    assert_eq!(h.selected_name(), "parted");
}

#[test]
fn r02_a_diff_reply_for_a_superseded_observation_is_dropped() {
    let mut h = Harness::new();
    h.cache(&own("envelope-spec.json"));
    h.keys("d");
    let (stale_request, observation) = last_diff(&h);
    assert_eq!(observation, Observation::Cached);
    h.key(KeyCode::Esc);

    // The live run ends: the observation on screen is now the run, not the cache.
    h.live(&own("jsonl-spec.txt"));
    h.app.on_pkgs(PkgsMsg::Diff {
        request: stale_request,
        outcome: DiffOutcome::Loaded(Box::new(full_diff())),
    });
    assert_eq!(
        h.app.diff,
        DiffState::NotLoaded,
        "the cache's diff is not shown"
    );

    h.keys("d");
    let (request, observation) = last_diff(&h);
    assert!(request > stale_request);
    assert_eq!(
        observation,
        Observation::Run("20260923T154012-3f9a1c2e".into())
    );
}

#[test]
fn r02_a_diff_reply_from_before_a_snapshot_is_dropped() {
    let mut h = Harness::loaded_spec();
    h.keys("d");
    let (stale_request, _) = last_diff(&h);
    h.keys("wy");
    h.app.on_pkgs(PkgsMsg::Snapshot(SnapshotOutcome::Written(
        Default::default(),
    )));
    h.drain();
    h.app.on_pkgs(PkgsMsg::Diff {
        request: stale_request,
        outcome: DiffOutcome::NoSnapshot("no snapshot yet".into()),
    });
    assert_eq!(
        h.app.diff,
        DiffState::Loading,
        "the view waits for the diff against the new snapshot"
    );
}

#[test]
fn r03_a_file_name_that_is_not_utf8_does_not_fail_the_run_and_is_not_copied() {
    // What pkgs (Python) writes for a file called `caf\xe9`.
    let line = r#"{"event":"source","source":{"id":"loose","available":true,"enabled":true},"packages":[{"name":"caf\udce9","source":"loose","path":"/x/caf\udce9","commands":{"remove":"rm -- '/x/caf\udce9'"}}]}"#;
    let msg = match step(1, line) {
        Step::Send(m) => m,
        other => panic!("{other:?}"),
    };
    let mut h = Harness::new();
    h.app.on_pkgs(msg);
    assert_eq!(h.selected_name(), "caf\u{fffd}");

    h.keys("x");
    assert_eq!(
        h.toast(),
        "not copied: the text holds bytes that are not UTF-8"
    );
    h.keys("yY");
    assert!(
        h.copied.borrow().is_empty(),
        "a path with a replaced byte is not the real path"
    );
}

#[test]
fn r04_ctrl_w_survives_a_multibyte_separator() {
    let mut h = Harness::loaded();
    h.keys("/a\u{a0}b");
    h.ctrl('w');
    assert_eq!(h.app.filter, "a\u{a0}");
    h.ctrl('w');
    assert_eq!(h.app.filter, "");

    h.keys("日本\u{3000}語");
    h.ctrl('w');
    assert_eq!(h.app.filter, "日本\u{3000}");
}

#[test]
fn r05_help_names_the_clipboard_backend_at_80_by_24() {
    let mut h = Harness::loaded();
    h.keys("?");
    for (w, hgt) in [(80, 24), (80, 20), (120, 30)] {
        let screen = h.screen(w, hgt);
        assert!(screen.contains("clipboard recorder"), "{w}x{hgt}\n{screen}");
    }
    let screen = h.screen(80, 24);
    for needle in ["Move", "Views", "Sources", "Other", "quit"] {
        assert!(
            screen.contains(needle),
            "{needle} missing at 80x24\n{screen}"
        );
    }
}

#[test]
fn r06_the_duplicates_block_fits_the_details_pane() {
    let mut h = Harness::loaded_spec();
    h.key(KeyCode::End);
    h.keys("k");
    assert_eq!(h.app.selected_package().unwrap().source, "cargo");
    for (w, hgt) in [(80, 24), (100, 30), (120, 30), (170, 40)] {
        let screen = h.screen(w, hgt);
        for needle in ["zoxide runs", "(loose)", "also cargo 0.9.9", ", shadowed"] {
            assert!(screen.contains(needle), "{needle:?} at {w}x{hgt}\n{screen}");
        }
    }
}

#[test]
fn r07_the_diff_view_keeps_its_selection_across_a_refresh() {
    let mut h = Harness::loaded();
    h.keys("d");
    let (request, _) = last_diff(&h);
    h.app.on_pkgs(PkgsMsg::Diff {
        request,
        outcome: DiffOutcome::Loaded(Box::new(full_diff())),
    });
    select(&mut h, "tokei");

    h.keys("r");
    h.live_as(&shared("jsonl-full.txt"), 2);
    let (again, _) = last_diff(&h);
    assert!(again > request, "the finished run reloads the diff");
    h.app.on_pkgs(PkgsMsg::Diff {
        request: again,
        outcome: DiffOutcome::Loaded(Box::new(full_diff())),
    });
    assert_eq!(h.selected_name(), "tokei");
}

#[test]
fn r08_rows_sharing_a_name_and_a_path_are_still_told_apart() {
    let twin = |r: &str| {
        let mut p = package("org.freedesktop.Platform.GL.default", "flatpak");
        p.path = Some("/var/lib/flatpak/runtime/gl/current".into());
        p.extra
            .insert("ref".into(), serde_json::Value::String(r.into()));
        p
    };
    let env = Envelope {
        schema: 1,
        sources: vec![source("flatpak")],
        packages: vec![twin("x86_64/23.08"), twin("x86_64/24.08")],
        ..Default::default()
    };
    let mut h = Harness::new();
    load(&mut h, env);
    h.keys("j");
    let chosen = h.app.selected_package().unwrap().extra["ref"].clone();
    h.keys("a");
    h.keys("s");
    assert_eq!(h.app.selected_package().unwrap().extra["ref"], chosen);
}

#[test]
fn r09_the_hidden_sources_list_cannot_take_the_focus() {
    let mut h = Harness::loaded();
    h.screen(70, 24);
    h.key(KeyCode::Left);
    assert_eq!(h.app.focus, Focus::Table);
    assert_eq!(h.toast(), "no room for the sources list at this size");
    h.keys("j");
    assert_eq!(h.app.sel, 1, "the table still answers");

    // Focused at a normal size, then the terminal shrinks.
    h.screen(120, 30);
    h.key(KeyCode::Tab);
    assert_eq!(h.app.focus, Focus::Sidebar);
    h.screen(70, 20);
    assert_eq!(h.app.focus, Focus::Table);
}

#[test]
fn r10_ascii_mode_stays_ascii_in_toasts_and_alerts() {
    let mut h = Harness::loaded_spec();
    h.keys("wy");
    h.app.on_pkgs(PkgsMsg::Snapshot(SnapshotOutcome::Written(
        pkgs_tui::model::SnapshotResult {
            id: "20260923T154012".into(),
            packages: Some(9),
            complete: true,
            ..Default::default()
        },
    )));
    assert_eq!(h.toast(), "snapshot 20260923T154012 written, 9 packages");
    let screen = render(&mut h.app, 120, 30, true);
    assert!(screen.is_ascii(), "{screen}");

    let long = "x".repeat(200);
    let message = match step(1, &long) {
        Step::Malformed(m) => m,
        other => panic!("{other:?}"),
    };
    assert!(message.is_ascii() && message.ends_with("..."), "{message}");

    let mut h = Harness::loaded_spec();
    for keys in ["x", "u", "Y", "r", "w"] {
        h.keys(keys);
        let screen = render(&mut h.app, 120, 30, true);
        assert!(screen.is_ascii(), "after {keys:?}\n{screen}");
    }
}

#[test]
fn r11_a_ctrl_chord_is_not_the_plain_key() {
    let mut h = Harness::loaded();
    for c in ['x', 'u', 'i', 'y', 'Y', 'q', 'r', 's', 'w', 'a', '1'] {
        h.ctrl(c);
    }
    assert!(h.copied.borrow().is_empty());
    assert!(!h.app.quit);
    assert_eq!(h.app.visible.len(), 499);
    assert_eq!(
        h.effects,
        [Effect::ReadCache, Effect::StartLive { run: 1 }],
        "no refresh, no snapshot"
    );

    h.screen(120, 30);
    let half = (h.app.page / 2).max(1);
    h.ctrl('d');
    assert_eq!(h.app.sel, half, "Ctrl-D is half a page");
    h.ctrl('u');
    assert_eq!(h.app.sel, 0);
}

/// The screen column where `needle` starts on row `y`.
fn column_of(terminal: &Terminal<TestBackend>, y: u16, needle: &str) -> Option<u16> {
    let buffer = terminal.backend().buffer();
    let first: Vec<String> = needle.chars().map(String::from).collect();
    (0..buffer.area.width).find(|x| {
        first
            .iter()
            .enumerate()
            .all(|(i, ch)| buffer[(x + i as u16, y)].symbol() == ch)
    })
}

#[test]
fn r12_a_variation_selector_does_not_shift_the_columns_after_it() {
    let env = Envelope {
        schema: 1,
        sources: vec![source("zsrc")],
        packages: vec![package("❤\u{fe0f}heart", "zsrc"), package("plain", "zsrc")],
        ..Default::default()
    };
    let mut h = Harness::new();
    load(&mut h, env);
    let ui = Ui::new(Theme::new(Depth::Mono), Glyphs::new(false));
    let mut terminal = Terminal::new(TestBackend::new(120, 30)).unwrap();
    terminal.draw(|f| ui.render(f, &mut h.app)).unwrap();
    // Rows start at y = 4: header, filter line, panel border, column titles.
    let a = column_of(&terminal, 4, "zsrc");
    let b = column_of(&terminal, 5, "zsrc");
    assert!(a.is_some(), "the source column is on screen");
    assert_eq!(a, b);
}

#[test]
fn r13_an_error_toast_also_fades_after_three_seconds() {
    let mut h = Harness::loaded();
    h.app.on_pkgs(PkgsMsg::Snapshot(SnapshotOutcome::Failed(
        "disk full".into(),
    )));
    assert_eq!(h.toast(), "snapshot failed: disk full");
    let now = pkgs_tui::timefmt::parse_ts(NOW).unwrap();
    h.app.tick(now + 2, 2_999);
    assert!(h.app.toast.is_some());
    h.app.tick(now + 3, 3_000);
    assert!(h.app.toast.is_none());
}

#[test]
fn r14_the_details_pane_shows_instance_id_when_it_adds_something() {
    let mut h = Harness::loaded_spec();
    select(&mut h, "haskell-stack");
    assert!(h.screen(120, 30).contains("id haskell-stack:amd64"));
    assert!(h.screen(170, 40).contains("haskell-stack:amd64"));

    // For a loose file the id is the path, which is already on screen.
    h.key(KeyCode::End);
    assert_eq!(h.app.selected_package().unwrap().source, "loose");
    assert!(!h.screen(120, 30).contains(" id "));
}

#[test]
fn r15_a_long_name_does_not_push_the_change_off_a_narrow_diff() {
    let mut diff = full_diff();
    diff.added[0].name = "a-package-with-a-name-far-longer-than-any-column".into();
    let mut h = Harness::loaded();
    h.keys("d");
    let (request, _) = last_diff(&h);
    h.app.on_pkgs(PkgsMsg::Diff {
        request,
        outcome: DiffOutcome::Loaded(Box::new(diff)),
    });
    for w in [80, 90, 100] {
        let screen = h.screen(w, 24);
        for needle in ["+ added 0.50.20", "~ 1.34.74 → 1.34.75", "− removed"] {
            assert!(
                screen.contains(needle),
                "{needle:?} at {w} columns\n{screen}"
            );
        }
    }
}

#[test]
fn r16_every_view_draws_at_every_size_with_odd_names_and_a_loaded_diff() {
    let odd = [
        "❤\u{fe0f}heart",
        "日本語のパッケージ名",
        "e\u{301}accent",
        "a-package-with-a-name-far-longer-than-any-column-could-hold-on-any-terminal",
        "",
    ];
    let mut env = parse_envelope(&read(&own("envelope-spec.json"))).unwrap();
    for (i, name) in odd.iter().enumerate() {
        let mut p = package(name, "cargo");
        p.instance_id = Some(format!("odd-{i}"));
        p.version = Some("1.0.0-with-a-very-long-version-string+build.12345".into());
        p.path = Some(format!("/home/wsl/{name}/bin/{name}"));
        p.bins = vec![name.to_string()];
        env.packages.push(p);
    }
    let mut diff = full_diff();
    diff.added[0].name = odd[1].into();
    diff.removed[0].name = odd[3].into();

    let mut h = Harness::with(options(), UiState::default(), View::All);
    load(&mut h, env);
    h.keys("jj");
    for view in ["", "n", "d", "D"] {
        h.key(KeyCode::Esc);
        h.keys(view);
        if view == "d" {
            let (request, _) = last_diff(&h);
            h.app.on_pkgs(PkgsMsg::Diff {
                request,
                outcome: DiffOutcome::Loaded(Box::new(diff.clone())),
            });
            assert!(matches!(h.app.diff, DiffState::Loaded(_)));
        }
        for w in (1..=200).step_by(11) {
            for hgt in (1..=60).step_by(7) {
                h.screen(w, hgt);
                render(&mut h.app, w, hgt, true);
            }
        }
        h.key(KeyCode::End);
        h.screen(80, 24);
        h.screen(170, 40);
    }
}
