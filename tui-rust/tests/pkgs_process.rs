mod common;

use pkgs_tui::model::SCHEMA;
use pkgs_tui::pkgs::{self, Event, Observation, PkgsError};
use std::sync::mpsc;
use std::time::Duration;

/// Stream a fixture to completion. Fixture selection goes through the child
/// env, never process env (tests run in parallel threads).
fn drain_env(fixture: &str, extra: &[(&str, String)]) -> Vec<Event> {
    let mut envs: Vec<(String, String)> = vec![("PKGS_FAKE_FIXTURE".into(), fixture.to_string())];
    for (k, v) in extra {
        envs.push((k.to_string(), v.clone()));
    }
    let envs: Vec<(String, String)> = envs.into_iter().collect();
    let (tx, rx) = mpsc::channel();
    let handle = pkgs::spawn_jsonl_env(&common::fake_pkgs(), &envs, tx).expect("spawn fake pkgs");
    let mut got = Vec::new();
    while let Ok(ev) = rx.recv_timeout(Duration::from_secs(5)) {
        let last = matches!(ev, Event::Done | Event::Failed { .. });
        got.push(ev);
        if last { break; }
    }
    handle.join().unwrap();
    got
}

fn drain(fixture: &str) -> Vec<Event> {
    drain_env(fixture, &[])
}

#[test]
fn full_stream_yields_start_sources_end_done() {
    let evs = drain("jsonl-full.txt");
    assert!(matches!(evs.first(), Some(Event::Start { .. })));
    assert!(evs.iter().any(|e| matches!(e, Event::Source { .. })));
    assert!(evs.iter().any(|e| matches!(e, Event::End { exit: 0, .. })));
    assert!(matches!(evs.last(), Some(Event::Done)));
}

#[test]
fn start_event_reports_run_id_only_when_present() {
    let evs = drain("jsonl-full.txt");
    match evs.first() {
        Some(Event::Start { run_id, .. }) => assert_eq!(run_id, &None, "fixture predates run_id; fallback applies"),
        other => panic!("start first: {other:?}"),
    }
}

#[test]
fn adapter_error_stream_is_exit_2_not_failure() {
    let evs = drain("jsonl-adapter-error.txt");
    assert!(evs.iter().any(|e| matches!(e, Event::Source { source, .. } if source.error.is_some())));
    assert!(evs.iter().any(|e| matches!(e, Event::End { exit: 2, .. })));
    assert!(matches!(evs.last(), Some(Event::Done)));
    assert!(!evs.iter().any(|e| matches!(e, Event::Failed { .. })));
}

#[test]
fn schema_2_start_is_reported_and_stream_stops() {
    let evs = drain("start-schema-2.txt");
    assert!(matches!(evs.first(), Some(Event::Schema(2))));
    assert!(!evs.iter().any(|e| matches!(e, Event::Source { .. })));
    // Schema is terminal on its own: no End, no extra Failed that would clobber
    // the schema message (review R09's ordering rule). The child is reaped.
    assert!(!evs.iter().any(|e| matches!(e, Event::End { .. })));
    assert_eq!(evs.len(), 1);
}

#[test]
fn malformed_line_is_reported_and_stream_continues() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("bad.txt");
    let full = common::fixture_text("jsonl-full.txt");
    let mut lines: Vec<&str> = full.lines().collect();
    lines.insert(1, "{this is not json");
    std::fs::write(&f, lines.join("\n")).unwrap();
    let evs = drain(f.to_str().unwrap());
    assert!(evs.iter().any(|e| matches!(e, Event::Malformed(_))));
    assert!(evs.iter().any(|e| matches!(e, Event::End { .. })));
}

#[test]
fn stream_without_end_reports_failure_not_done() {
    // review: pkgs dies mid-stream with no `end` event. The fixture contract
    // exits 9, and reconcile() must say Failed so the app marks pending
    // sources failed instead of spinning.
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("cut.txt");
    let full = common::fixture_text("jsonl-full.txt");
    let cut: Vec<&str> = full.lines().take(2).collect();
    std::fs::write(&f, cut.join("\n")).unwrap();
    let evs = drain(f.to_str().unwrap());
    assert!(!evs.iter().any(|e| matches!(e, Event::End { .. })));
    let f = evs.last().expect("terminal event");
    if let Event::Failed { code, .. } = f {
        assert_eq!(*code, 9);
    } else {
        panic!("expected Failed, got {f:?}");
    }
}

#[test]
fn unknown_event_kinds_are_ignored_not_malformed() {
    // review F02: adding an event kind must be additive for consumers.
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("extra.txt");
    let full = common::fixture_text("jsonl-full.txt");
    let mut lines: Vec<String> = full.lines().map(str::to_string).collect();
    let cut = lines.len() - 1; // before the end line
    lines.insert(cut, r#"{"event":"progress","done":3}"#.to_string());
    std::fs::write(&f, lines.join("\n")).unwrap();
    let evs = drain(f.to_str().unwrap());
    assert!(!evs.iter().any(|e| matches!(e, Event::Malformed(_))));
    assert!(evs.iter().any(|e| matches!(e, Event::End { exit: 0, .. })));
}

#[test]
fn repeated_start_and_duplicate_source_are_protocol_errors() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("dup.txt");
    let full = common::fixture_text("jsonl-full.txt");
    let start = full.lines().next().unwrap().to_string();
    let src = full.lines().nth(1).unwrap().to_string();
    std::fs::write(&f, format!("{start}\n{src}\n{src}\n")).unwrap();
    let evs = drain(f.to_str().unwrap());
    assert!(evs.iter().any(|e| matches!(e, Event::Source { .. })));
    assert!(evs.iter().any(|e| matches!(e, Event::Malformed(_))));
    assert!(!evs.iter().any(|e| matches!(e, Event::Done)));
}

#[test]
fn locate_prefers_explicit_then_env() {
    let fake = common::fake_pkgs();
    assert_eq!(pkgs::locate(Some(&fake)).unwrap(), fake);
    unsafe { std::env::set_var("PKGS_BIN", &fake) };
    assert_eq!(pkgs::locate(None).unwrap(), fake);
    unsafe { std::env::remove_var("PKGS_BIN") };
    let missing = std::path::Path::new("/nonexistent/pkgs");
    assert!(matches!(pkgs::locate(Some(missing)), Err(PkgsError::NotFound(_))));
}

#[test]
fn cached_child_streams_the_envelope() {
    // SPEC-tui §4 item 1: the cache comes from a `pkgs list --cached --json`
    // child, not from a direct read of last.json.
    let envs : Vec<(String, String)> = vec![];  // fake defaults to envelope-full.json
    let env = pkgs::run_cached_env(&common::fake_pkgs(), &envs).unwrap().expect("cache present");
    assert_eq!(env.schema, SCHEMA);
    assert!(!env.packages.is_empty());
}

#[test]
fn cached_child_schema_mismatch_is_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("schema2.json");
    std::fs::write(&f, r#"{"schema":2,"generated_at":"x","sources":[],"packages":[]}"#).unwrap();
    let envs = vec![("PKGS_FAKE_CACHE".to_string(), f.display().to_string())];
    let got = pkgs::run_cached_env(&common::fake_pkgs(), &envs);
    assert!(matches!(got, Err(PkgsError::Schema(2))));
}

#[test]
fn diff_and_snapshot_round_trip_and_exit_3() {
    let fake = common::fake_pkgs();
    let d = pkgs::run_diff(&fake, &Observation::Legacy).unwrap();
    assert_eq!(d.schema, SCHEMA);
    let s = pkgs::run_snapshot(&fake, &Observation::Cached).unwrap();
    assert!(!s.id.is_empty());
    let envs = vec![("PKGS_FAKE_NO_SNAPSHOT".to_string(), "1".to_string())];
    assert!(matches!(pkgs::run_diff_env(&fake, &Observation::Legacy, &envs), Err(PkgsError::NoSnapshot)));
}

#[test]
fn argv_names_the_subcommand_and_observation() {
    // SPEC-tui §13 / review F06/F23: every invocation names its subcommand,
    // and diff/snapshot carry --cached or --run ID.
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("argv.log");
    let log_s = log.display().to_string();
    let fake = common::fake_pkgs();
    let envs = vec![("PKGS_FAKE_LOG".to_string(), log_s.clone())];
    let _ = pkgs::run_snapshot_env(&fake, &Observation::Run("20260923T154012-3f9a1c2e".into()), &envs);
    let _ = pkgs::run_diff_env(&fake, &Observation::Cached, &envs);
    let _ = pkgs::run_cached_env(&fake, &envs);
    let lines = std::fs::read_to_string(&log).unwrap();
    let want = ["snapshot --json --run 20260923T154012-3f9a1c2e",
                "diff --json --cached",
                "list --cached --json"];
    for w in want {
        assert!(lines.contains(w), "argv log missing {w:?}:\n{lines}");
    }
}

#[test]
fn stream_from_arbitrary_command_flooded_stderr_completes() {
    // review R07: a command that fills the stderr pipe before closing stdout
    // must not block the reader of stdout. The reader entry point takes any
    // argv; here a shell script stands in for a noisy pkgs wrapper.
    let script = r##"#!/bin/sh
for i in $(seq 1 64); do printf 'x%.0s' $(seq 1 16384); done >&2
echo '{"event":"start","schema":1,"generated_at":"2026-09-24T00:00:00Z","sources":[]}'
echo '{"event":"end","exit":0}'
"##;
    let dir = tempfile::tempdir().unwrap();
    let bin = dir.path().join("flood-pkgs");
    std::fs::write(&bin, script).unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();

    let (tx, rx) = mpsc::channel();
    let argv = vec![bin.display().to_string()];
    let handle = pkgs::spawn_argv(argv, &[], tx).unwrap();
    let mut got = Vec::new();
    while let Ok(ev) = rx.recv_timeout(Duration::from_secs(10)) {
        let last = matches!(ev, Event::Done | Event::Failed { .. });
        got.push(ev);
        if last { break; }
    }
    handle.join().unwrap();
    assert!(got.iter().any(|e| matches!(e, Event::Start { .. })));
    assert!(got.iter().any(|e| matches!(e, Event::End { exit: 0, .. })));
    assert!(matches!(got.last(), Some(Event::Done)));
}