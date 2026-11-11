//! The process layer against the fake pkgs in `tui-fixtures/bin/pkgs` (SPEC-tui §11).
//! Each test gets its own wrapper script, so no test changes the process environment.

mod common;

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use common::*;
use pkgs_tui::pkgs::{self, CacheOutcome, DiffOutcome, Observation, PkgsMsg, SnapshotOutcome};

static NEXT: AtomicUsize = AtomicUsize::new(0);

struct Fake {
    dir: PathBuf,
    bin: PathBuf,
    log: PathBuf,
}

impl Drop for Fake {
    /// The directory is this test's own; leave nothing in the temp directory.
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl Fake {
    /// A `pkgs` that execs the shared fake with these variables set.
    fn new(vars: &[(&str, &str)]) -> Fake {
        let dir = std::env::temp_dir().join(format!(
            "pkgs-tui-fake-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::SeqCst)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let bin = dir.join("pkgs");
        let log = dir.join("argv.log");
        let mut script = String::from("#!/bin/sh\n");
        script.push_str(&format!("export PKGS_FAKE_LOG='{}'\n", log.display()));
        for (k, v) in vars {
            script.push_str(&format!("export {k}='{v}'\n"));
        }
        script.push_str(&format!("exec '{}' \"$@\"\n", shared("bin/pkgs").display()));
        // The script is written by a child process, never by this one. Tests run on
        // threads: a descriptor this process held open for writing would be inherited by
        // a fork on another thread, and executing the script while that fork still held
        // it fails with "Text file busy" (seen in 4 of 30 runs).
        let written = std::process::Command::new("sh")
            .args([
                "-c",
                "printf '%s' \"$1\" > \"$2\" && chmod 755 \"$2\"",
                "sh",
            ])
            .arg(&script)
            .arg(&bin)
            .status()
            .unwrap();
        assert!(written.success(), "could not write {}", bin.display());
        assert!(
            std::fs::metadata(&bin).unwrap().permissions().mode() & 0o111 != 0,
            "{} is not executable",
            bin.display()
        );
        Fake { dir, bin, log }
    }

    fn file(&self, name: &str, content: &str) -> PathBuf {
        let path = self.dir.join(name);
        std::fs::write(&path, content).unwrap();
        path
    }

    /// Every invocation's argv, one line each.
    fn argv(&self) -> Vec<String> {
        std::fs::read_to_string(&self.log)
            .unwrap_or_default()
            .lines()
            .map(String::from)
            .collect()
    }
}

fn collect(bin: &Path) -> Vec<PkgsMsg> {
    let mut out = Vec::new();
    pkgs::stream_live(bin, 1, |m| out.push(m));
    out
}

#[test]
fn the_cache_is_read_by_asking_pkgs_and_naming_the_subcommand() {
    let fake = Fake::new(&[]);
    match pkgs::read_cache(&fake.bin) {
        CacheOutcome::Loaded(env) => {
            assert_eq!(env.packages.len(), 499);
            assert_eq!(env.sources.len(), 12);
            assert_eq!(
                env.generated_at.as_deref(),
                Some("2026-09-23T18:21:41+02:00")
            );
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(fake.argv(), ["list --cached --json"]);
}

#[test]
fn exit_3_means_no_cache_yet() {
    let fake = Fake::new(&[("PKGS_FAKE_FAIL", "3")]);
    assert_eq!(pkgs::read_cache(&fake.bin), CacheOutcome::NoCache);
}

#[test]
fn any_other_exit_reports_the_first_line_of_stderr() {
    let fake = Fake::new(&[("PKGS_FAKE_FAIL", "7")]);
    assert_eq!(
        pkgs::read_cache(&fake.bin),
        CacheOutcome::Failed("fake failure".into())
    );
}

#[test]
fn a_cache_in_another_schema_is_refused_and_a_broken_one_does_not_crash() {
    let fake = Fake::new(&[]);
    let other = fake.file("schema2.json", r#"{"schema": 2, "packages": "whatever"}"#);
    let fake2 = Fake::new(&[("PKGS_FAKE_CACHE", other.to_str().unwrap())]);
    assert_eq!(pkgs::read_cache(&fake2.bin), CacheOutcome::Schema(2));

    let broken = fake.file("broken.json", "{ this is not json");
    let fake3 = Fake::new(&[("PKGS_FAKE_CACHE", broken.to_str().unwrap())]);
    match pkgs::read_cache(&fake3.bin) {
        CacheOutcome::Failed(m) => assert!(m.starts_with("unreadable cache"), "{m}"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn the_live_run_streams_start_sources_and_end() {
    let fake = Fake::new(&[]);
    let msgs = collect(&fake.bin);
    assert_eq!(msgs.len(), 14);
    assert!(matches!(&msgs[0], PkgsMsg::Start { run: 1, sources, .. } if sources.len() == 12));
    let packages: usize = msgs
        .iter()
        .map(|m| match m {
            PkgsMsg::Source { packages, .. } => packages.len(),
            _ => 0,
        })
        .sum();
    assert_eq!(packages, 499);
    assert_eq!(
        msgs.last(),
        Some(&PkgsMsg::End {
            run: 1,
            exit: 0,
            duplicates: None
        })
    );
    assert_eq!(fake.argv(), ["list --jsonl"]);
}

#[test]
fn an_adapter_failure_still_ends_with_exit_2() {
    let fake = Fake::new(&[("PKGS_FAKE_FIXTURE", "jsonl-adapter-error.txt")]);
    let msgs = collect(&fake.bin);
    assert!(matches!(msgs.last(), Some(PkgsMsg::End { exit: 2, .. })));
    let failed = msgs.iter().any(|m| {
        matches!(m, PkgsMsg::Source { source, .. } if source.id == "snap" && source.error.is_some())
    });
    assert!(failed);
}

#[test]
fn a_malformed_line_fails_the_run_after_what_came_before_it() {
    let fake = Fake::new(&[("PKGS_FAKE_FIXTURE", "jsonl-malformed.txt")]);
    let msgs = collect(&fake.bin);
    assert!(matches!(msgs[0], PkgsMsg::Start { .. }));
    assert!(matches!(msgs[1], PkgsMsg::Source { .. }));
    assert_eq!(
        msgs.last(),
        Some(&PkgsMsg::StreamFailed {
            run: 1,
            message: "malformed line: this is not json".into()
        })
    );
    assert_eq!(msgs.len(), 3, "nothing after the bad line is delivered");
}

#[test]
fn a_stream_in_another_schema_delivers_nothing_but_the_mismatch() {
    let fake = Fake::new(&[("PKGS_FAKE_FIXTURE", "start-schema-2.txt")]);
    assert_eq!(
        collect(&fake.bin),
        [PkgsMsg::StreamSchema { run: 1, schema: 2 }]
    );
}

#[test]
fn a_run_without_an_end_event_is_a_failure_with_the_exit_code() {
    let fake = Fake::new(&[]);
    let cut = fake.file(
        "cut.txt",
        "{\"event\":\"start\",\"schema\":1,\"sources\":[{\"id\":\"apt\"}]}\n",
    );
    let fake2 = Fake::new(&[("PKGS_FAKE_FIXTURE", cut.to_str().unwrap())]);
    let msgs = collect(&fake2.bin);
    assert_eq!(
        msgs.last(),
        Some(&PkgsMsg::StreamFailed {
            run: 1,
            message: "exit 9".into()
        })
    );

    let fake3 = Fake::new(&[("PKGS_FAKE_FAIL", "5")]);
    assert_eq!(
        collect(&fake3.bin),
        [PkgsMsg::StreamFailed {
            run: 1,
            message: "fake failure".into()
        }]
    );
}

#[test]
fn a_pkgs_that_cannot_be_started_is_a_failure_not_a_panic() {
    let msgs = collect(Path::new("/nonexistent/pkgs"));
    assert!(
        matches!(&msgs[..], [PkgsMsg::StreamFailed { message, .. }] if message.contains("/nonexistent/pkgs"))
    );
    assert!(matches!(
        pkgs::read_cache(Path::new("/nonexistent/pkgs")),
        CacheOutcome::Failed(_)
    ));
}

#[test]
fn diff_names_the_observation_it_was_given() {
    let fake = Fake::new(&[]);
    for observation in [
        Observation::Fresh,
        Observation::Cached,
        Observation::Run("20260923T154012-3f9a1c2e".into()),
    ] {
        match pkgs::diff(&fake.bin, &observation) {
            DiffOutcome::Loaded(d) => {
                assert_eq!(d.baseline.as_deref(), Some("20260916T090000"));
                assert_eq!((d.added.len(), d.removed.len(), d.changed.len()), (1, 1, 1));
            }
            other => panic!("{other:?}"),
        }
    }
    assert_eq!(
        fake.argv(),
        [
            "diff --json",
            "diff --json --cached",
            "diff --json --run 20260923T154012-3f9a1c2e"
        ]
    );
}

#[test]
fn diff_without_a_snapshot_is_its_own_outcome() {
    let fake = Fake::new(&[("PKGS_FAKE_NO_SNAPSHOT", "1")]);
    assert_eq!(
        pkgs::diff(&fake.bin, &Observation::Cached),
        DiffOutcome::NoSnapshot("no snapshot yet".into())
    );
    let fake = Fake::new(&[("PKGS_FAKE_FAIL", "1")]);
    assert_eq!(
        pkgs::diff(&fake.bin, &Observation::Cached),
        DiffOutcome::Failed("fake failure".into())
    );
}

#[test]
fn snapshot_names_the_observation_and_reports_what_was_written() {
    let fake = Fake::new(&[]);
    match pkgs::snapshot(&fake.bin, &Observation::Run("r-1".into())) {
        SnapshotOutcome::Written(s) => {
            assert_eq!(s.id, "20260923T154012-fake");
            assert_eq!(s.packages, Some(499));
            assert!(s.complete, "an absent `complete` reads as complete");
        }
        other => panic!("{other:?}"),
    }
    assert!(matches!(
        pkgs::snapshot(&fake.bin, &Observation::Cached),
        SnapshotOutcome::Written(_)
    ));
    assert_eq!(
        fake.argv(),
        ["snapshot --json --run r-1", "snapshot --json --cached"]
    );

    let fake = Fake::new(&[("PKGS_FAKE_FAIL", "1")]);
    assert_eq!(
        pkgs::snapshot(&fake.bin, &Observation::Cached),
        SnapshotOutcome::Failed("fake failure".into())
    );
}

#[test]
fn no_invocation_relies_on_the_default_subcommand() {
    let fake = Fake::new(&[]);
    let cache = pkgs::read_cache(&fake.bin);
    assert!(matches!(cache, CacheOutcome::Loaded(_)), "{cache:?}");
    let live = collect(&fake.bin);
    assert!(
        matches!(live.last(), Some(PkgsMsg::End { .. })),
        "{:?}",
        live.last()
    );
    let diff = pkgs::diff(&fake.bin, &Observation::Fresh);
    assert!(matches!(diff, DiffOutcome::Loaded(_)), "{diff:?}");
    let snapshot = pkgs::snapshot(&fake.bin, &Observation::Fresh);
    assert!(
        matches!(snapshot, SnapshotOutcome::Written(_)),
        "{snapshot:?}"
    );
    let argv = fake.argv();
    assert_eq!(argv.len(), 4, "{argv:?}");
    for line in argv {
        let first = line.split(' ').next().unwrap();
        assert!(["list", "diff", "snapshot"].contains(&first), "{line}");
    }
}

/// The real pkgs on PATH, when there is one. Run with `cargo test -- --ignored`.
#[test]
#[ignore = "needs the real pkgs on PATH and takes seconds"]
fn the_real_pkgs_speaks_the_contract() {
    let bin = pkgs::locate(None, None, std::env::var_os("PATH").as_deref()).expect("pkgs on PATH");
    let msgs = collect(&bin);
    assert!(
        matches!(msgs.first(), Some(PkgsMsg::Start { .. })),
        "{:?}",
        msgs.first()
    );
    assert!(
        matches!(msgs.last(), Some(PkgsMsg::End { .. })),
        "{:?}",
        msgs.last()
    );
    match pkgs::read_cache(&bin) {
        CacheOutcome::Loaded(env) => assert!(!env.packages.is_empty()),
        CacheOutcome::NoCache => {}
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_file_name_that_is_not_utf8_does_not_fail_the_live_run_or_the_cache() {
    // Review R-03: what pkgs (Python) writes for a file called `caf\xe9`.
    let fake = Fake::new(&[]);
    let lines = [
        r#"{"event":"start","schema":1,"sources":[{"id":"loose"}]}"#,
        r#"{"event":"source","source":{"id":"loose"},"packages":[{"name":"caf\udce9","source":"loose","path":"/x/caf\udce9"}]}"#,
        r#"{"event":"end","exit":0}"#,
    ];
    let stream = fake.file("surrogate.txt", &(lines.join("\n") + "\n"));
    let cache = fake.file(
        "surrogate.json",
        r#"{"schema":1,"sources":[{"id":"loose"}],"packages":[{"name":"caf\udce9","source":"loose"}]}"#,
    );
    let fake = Fake::new(&[
        ("PKGS_FAKE_FIXTURE", stream.to_str().unwrap()),
        ("PKGS_FAKE_CACHE", cache.to_str().unwrap()),
    ]);
    let msgs = collect(&fake.bin);
    assert!(
        matches!(msgs.last(), Some(PkgsMsg::End { exit: 0, .. })),
        "{msgs:?}"
    );
    match &msgs[1] {
        PkgsMsg::Source { packages, .. } => assert_eq!(packages[0].name, "caf\u{fffd}"),
        other => panic!("{other:?}"),
    }
    match pkgs::read_cache(&fake.bin) {
        CacheOutcome::Loaded(env) => assert_eq!(env.packages[0].name, "caf\u{fffd}"),
        other => panic!("{other:?}"),
    }
}
