mod common;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use pkgs_tui::app::{App, SourceState};
use pkgs_tui::clipboard::Recording;
use pkgs_tui::model::Envelope;
use pkgs_tui::pkgs::{self, Event, Observation};
use pkgs_tui::state::State;
use pkgs_tui::ui;
use ratatui::backend::TestBackend;
use ratatui::Terminal;
use std::sync::mpsc;
use std::time::Duration;

fn key(c: char) -> KeyEvent { KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE) }

fn stream_all(app: &mut App, fixture: &str) {
    let envs = vec![("PKGS_FAKE_FIXTURE".to_string(), fixture.to_string())];
    let (tx, rx) = mpsc::channel();
    let h = pkgs::spawn_jsonl_env(&common::fake_pkgs(), &envs, tx).unwrap();
    while let Ok(ev) = rx.recv_timeout(Duration::from_secs(5)) {
        let last = matches!(ev, Event::Done | Event::Failed { .. });
        app.apply_event(ev);
        if last { break; }
    }
    h.join().unwrap();
}

#[test]
fn live_stream_confirms_rows_and_copy_works_on_live_data() {
    let mut app = App::new(Box::new(Recording::default()), State::default(), common::fake_pkgs(), None);
    stream_all(&mut app, "jsonl-full.txt");
    assert!(app.live_done);
    assert!(app.rows().iter().all(|r| r.confirmed));
    // sources that reported are done; unavailable ones reported too (count 0)
    assert!(app.sources.iter().filter(|s| s.count.is_some()).all(|s| matches!(s.state, SourceState::Done | SourceState::Unavailable)));
    // filter to a snap package that exists in the fixture and copy remove
    let (bkey, want) = {
        let p = app.packages.iter().find(|p| p.name == "btop").unwrap().clone();
        (p.key(), p.commands.remove.clone().unwrap())
    };
    app.selected = Some(bkey);
    app.handle_key(key('x'));
    assert_eq!(app.copied_log, vec![want.clone()]);
    let mut term = Terminal::new(TestBackend::new(100, 30)).unwrap();
    term.draw(|f| ui::render(&app, f)).unwrap();
    let s = ui::buffer_to_string(term.backend().buffer());
    assert!(s.contains(&format!("copied: {want}")), "{s}");
}

#[test]
fn adapter_error_shows_red_badge_and_error_in_details() {
    let mut app = App::new(Box::new(Recording::default()), State::default(), common::fake_pkgs(), None);
    stream_all(&mut app, "jsonl-adapter-error.txt");
    let failed = app.sources.iter().find(|s| matches!(s.state, SourceState::Error(_))).expect("one failed source");
    let msg = match &failed.state { SourceState::Error(e) => e.clone(), _ => unreachable!() };
    assert!(!msg.is_empty());
    assert!(!app.rows().is_empty(), "other sources still live");
    let mut term = Terminal::new(TestBackend::new(100, 30)).unwrap();
    term.draw(|f| ui::render(&app, f)).unwrap();
    let s = ui::buffer_to_string(term.backend().buffer());
    // SPEC-tui §4 item 5: the failed source's error text is reachable in render
    assert!(s.contains(&msg), "error text {msg:?} not rendered:\n{s}");
}

#[test]
fn schema_mismatch_keeps_cache_and_reports() {
    let mut app = App::new(Box::new(Recording::default()), State::default(), common::fake_pkgs(), None);
    let env: Envelope = serde_json::from_str(&common::fixture_text("envelope-full.json")).unwrap();
    app.load_cache(env);
    let n = app.rows().len();
    stream_all(&mut app, "start-schema-2.txt");
    assert_eq!(app.rows().len(), n);
    assert_eq!(app.status_error.as_deref(), Some("pkgs schema 2, this TUI speaks 1"));
}

#[test]
fn diff_and_snapshot_use_the_observation_args() {
    // SPEC-tui §4 item 8: d/w name what they act on via the argv the fake logs.
    let dir = tempfile::tempdir().unwrap();
    let _log = dir.path().join("argv.log");
    let mut app = App::new(
        Box::new(Recording::default()), State::default(), common::fake_pkgs(), None);
    stream_all(&mut app, "jsonl-full.txt");
    app.pkgs_bin = common::fake_pkgs();
    // old pkgs (no run_id): legacy observation passes no extra args
    assert_eq!(app.observation(), Observation::Legacy);
    // a run store-era start supplies run_id; the end switches to --run
    app.stream_run_id = Some("20260923T154012-3f9a1c2e".into());
    app.diff_requested = true;
    app.write_snapshot_requested = true;
    let obs = app.observation();
    let env_log = dir.path().join("argv2.log");
    let envs = vec![("PKGS_FAKE_LOG".to_string(), env_log.display().to_string())];
    let _ = pkgs::run_diff_env(&app.pkgs_bin, &obs, &envs);
    let _ = pkgs::run_snapshot_env(&app.pkgs_bin, &obs, &envs);
    let lines = std::fs::read_to_string(&env_log).unwrap();
    assert!(lines.contains("diff --json --run 20260923T154012-3f9a1c2e"), "{lines}");
    assert!(lines.contains("snapshot --json --run 20260923T154012-3f9a1c2e"), "{lines}");
}