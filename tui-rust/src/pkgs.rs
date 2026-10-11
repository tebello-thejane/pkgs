//! The only place that talks to the `pkgs` executable (SPEC-tui §4, §2).
//! Every invocation names its subcommand explicitly; nothing else in the TUI
//! reads pkgs's files (SPEC-tui §13).

use crate::model::{DiffEnvelope, Envelope, JsonlEvent, Package, SnapshotResult, Source, SCHEMA};
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::Sender;
use std::thread::JoinHandle;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum PkgsError {
    #[error("pkgs not found: {0}")]
    NotFound(String),
    #[error("could not start pkgs: {0}")]
    Spawn(String),
    #[error("pkgs schema {0}, this TUI speaks {SCHEMA}")]
    Schema(u32),
    #[error("pkgs failed: {stderr}")]
    Failed { code: i32, stderr: String },
    #[error("No snapshot yet. Press w to write one.")]
    NoSnapshot,
    #[error("pkgs unreadable output: {0}")]
    Parse(String),
}

/// Which stored observation `diff`/`snapshot` act on (SPEC-tui §4 item 8,
/// SPEC-pkgs §5.5). `Run` when the stream supplied a `run_id` (pkgs with a run
/// store); when pkgs predates it there is no stored run and no `--cached`
/// support on those subcommands, so [`Observation::Legacy`] passes nothing.
#[derive(Debug, Clone, PartialEq)]
pub enum Observation {
    Cached,
    Run(String),
    Legacy,
}

impl Observation {
    pub fn argv(&self) -> Vec<String> {
        match self {
            Observation::Cached => vec!["--cached".to_string()],
            Observation::Run(id) => vec!["--run".to_string(), id.clone()],
            Observation::Legacy => vec![],
        }
    }
}

/// One event from a `pkgs list --jsonl` stream (SPEC-pkgs §6.5, review R09).
#[derive(Debug)]
pub enum Event {
    Start { sources: Vec<Source>, run_id: Option<String> },
    Source { source: Source, packages: Vec<Package> },
    End { exit: i32, duplicates: Option<crate::model::Duplicates> },
    /// An unparseable line; the stream continues (the line is shown, review R09).
    Malformed(String),
    Schema(u32),
    /// Stream ended without a usable `end` event: the child's exit code and
    /// the retained stderr tail.
    Failed { code: i32, stderr: String },
    /// Stream ended cleanly after `end`.
    Done,
}

/// What `main` needs to know once the reader thread finishes.
#[derive(Debug, Clone, Default)]
pub struct StreamResult {
    pub run_id: Option<String>,
    /// First ~64 KiB of the child's stderr, for failure diagnostics (review R07).
    pub stderr_tail: String,
}

/// Decide the closing event from the child's actual exit and its `end` event.
/// Exposed for unit tests; used by the reader thread (review R09).
pub fn reconcile(saw_end: bool, end_exit: Option<i32>, code: i32, stderr_tail: &str) -> Event {
    let first_err = stderr_tail.lines().last().unwrap_or("").to_string();
    match (saw_end, end_exit) {
        (true, Some(end)) if code == end => Event::Done,
        (true, Some(end)) => Event::Failed { code, stderr: format!("pkgs exited {code} but its end event said {end}") },
        // exit 2 with no end means an adapter failed before completion; the
        // reader already has whatever stdout carried. Exit 0/9 without `end`
        // is pkgs dying silently.
        _ => Event::Failed { code, stderr: first_err },
    }
}

const STDERR_TAIL_BYTES: usize = 64 * 1024;

/// A bounded stderr tail kept by the reader thread.
#[derive(Default)]
struct StderrTail {
    buf: Vec<u8>,
}

impl StderrTail {
    fn push(&mut self, chunk: &[u8]) {
        self.buf.extend_from_slice(chunk);
        if self.buf.len() > STDERR_TAIL_BYTES {
            let cut = self.buf.len() - STDERR_TAIL_BYTES;
            // we only ever show the tail as lossy text; cutting at a UTF-8
            // boundary avoids a permanent U+FFFD at the seam
            let cut = self.buf[cut..].iter().position(|b| (b & 0xC0) != 0x80).map(|o| cut + o).unwrap_or(cut);
            self.buf.drain(..cut);
        }
    }
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.buf).into_owned()
    }
}

pub fn locate(explicit: Option<&Path>) -> Result<PathBuf, PkgsError> {
    if let Some(p) = explicit {
        return if p.is_file() { Ok(p.to_path_buf()) } else { Err(PkgsError::NotFound(p.display().to_string())) };
    }
    if let Some(p) = std::env::var_os("PKGS_BIN") {
        let p = PathBuf::from(p);
        return if p.is_file() { Ok(p) } else { Err(PkgsError::NotFound(p.display().to_string())) };
    }
    std::env::var_os("PATH")
        .and_then(|paths| std::env::split_paths(&paths).map(|d| d.join("pkgs")).find(|c| c.is_file()))
        .ok_or_else(|| PkgsError::NotFound("pkgs not on PATH".to_string()))
}

/// One `pkgs list --cached --json` child (SPEC-tui §4 item 1, SPEC-pkgs §5.1).
/// Ok(None) is the no-cache-yet case (exit 3). Never reads `last.json`
/// directly; the envelope's own `generated_at` dates it for the badge.
pub fn run_cached(bin: &Path) -> Result<Option<Envelope>, PkgsError> {
    run_cached_env(bin, &[])
}

pub fn run_cached_env(bin: &Path, envs: &[(String, String)]) -> Result<Option<Envelope>, PkgsError> {
    let argv: Vec<String> = vec!["list".into(), "--cached".into(), "--json".into()];
    run_json_opt(bin, argv, envs)
}

fn run_json_opt(bin: &Path, argv: Vec<String>, envs: &[(String, String)]) -> Result<Option<Envelope>, PkgsError> {
    let out = output_with(bin, argv, envs)?;
    let code = out.status.code().unwrap_or(-1);
    let stderr = first_stderr_line(&out.stderr);
    match code {
        0 => {
            let env: Envelope = serde_json::from_slice(&out.stdout).map_err(|e| PkgsError::Parse(e.to_string()))?;
            if env.schema != SCHEMA {
                return Err(PkgsError::Schema(env.schema));
            }
            Ok(Some(env))
        }
        3 => Ok(None),
        n => Err(PkgsError::Failed { code: n, stderr }),
    }
}

fn output_with(bin: &Path, argv: Vec<String>, envs: &[(String, String)]) -> Result<std::process::Output, PkgsError> {
    let mut cmd = Command::new(bin);
    cmd.args(&argv)
        .stdin(Stdio::null());
    for (k, v) in envs {
        cmd.env(k, v);
    }
    cmd.output().map_err(|e| PkgsError::Spawn(format!("{}: {e}: {argv:?}", bin.display())))
}

fn first_stderr_line(stderr: &[u8]) -> String {
    String::from_utf8_lossy(stderr).lines().next().unwrap_or("").to_string()
}

/// Spawn `pkgs list --jsonl`, inheriting the environment, and stream its
/// events into `tx` from a reader thread. The thread owns the child: it kills
/// it if it does not exit with the stream (review R05).
pub fn spawn_jsonl(bin: &Path, tx: Sender<Event>) -> Result<JoinHandle<()>, PkgsError> {
    spawn_jsonl_env(bin, &[], tx)
}

/// As [`spawn_jsonl`], with extra environment entries for the child (tests use
/// this to select fake fixtures without mutating process state).
pub fn spawn_jsonl_env(bin: &Path, envs: &[(String, String)], tx: Sender<Event>) -> Result<JoinHandle<()>, PkgsError> {
    let argv = vec![bin.display().to_string(), "list".to_string(), "--jsonl".to_string()];
    spawn_argv(argv, envs, tx)
}

/// The reader entry point for any `pkgs`-shaped child (tests use it for
/// deadlock pins; production uses [`spawn_jsonl_env`]).
pub fn spawn_argv(argv: Vec<String>, envs: &[(String, String)], tx: Sender<Event>) -> Result<JoinHandle<()>, PkgsError> {
    run_reader_thread(move || {
        let mut cmd = Command::new(&argv[0]);
        cmd.args(&argv[1..])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for (k, v) in envs {
            cmd.env(k, v);
        }
        cmd.spawn().map_err(|e| PkgsError::Spawn(format!("{}: {e}", argv[0])))
    }, tx)
}

fn run_reader_thread(
    spawn: impl FnOnce() -> Result<std::process::Child, PkgsError>,
    tx: Sender<Event>,
) -> Result<JoinHandle<()>, PkgsError> {
    let mut child = spawn()?;
    let stdout = child.stdout.take().expect("piped stdout");
    let stderr = child.stderr.take().expect("piped stderr");

    // A child that fills the stderr pipe before closing stdout must not
    // deadlock us: stderr is drained concurrently into a bounded tail
    // (review R07, SPEC-pkgs's pipe-buffer deadlock class).
    let stderr_thread = std::thread::spawn(move || {
        let mut tail = StderrTail::default();
        let mut reader = BufReader::new(stderr);
        let mut chunk = [0u8; 4096];
        loop {
            match reader.read(&mut chunk) {
                Ok(0) | Err(_) => break,
                Ok(n) => tail.push(&chunk[..n]),
            }
        }
        tail
    });

    Ok(std::thread::spawn(move || {
        let mut saw_end = false;
        let mut end_exit: Option<i32> = None;
        let mut schema_sent = false;
        let mut seen_sources: std::collections::HashSet<String> = std::collections::HashSet::new();
        let mut started = false;
        let reader = BufReader::new(stdout);
        'outer: for line in reader.lines().map_while(Result::ok) {
            if line.trim().is_empty() {
                continue;
            }
            // Unknown event kinds are skipped, not errors: adding an event
            // kind is an additive change and must not break this TUI
            // (SPEC-pkgs §6.5, review F02).
            let Ok(v) = serde_json::from_str::<serde_json::Value>(&line) else {
                let _ = tx.send(Event::Malformed(shorten(&line)));
                continue;
            };
            let Some(kind) = v.get("event").and_then(serde_json::Value::as_str) else {
                let _ = tx.send(Event::Malformed(shorten(&line)));
                continue;
            };
            let ev = match kind {
                "start" => match serde_json::from_value::<JsonlEvent>(v) {
                    Ok(JsonlEvent::Start { schema, sources, .. }) => {
                        if schema != SCHEMA {
                            let _ = tx.send(Event::Schema(schema));
                            let _ = child.kill();
                            schema_sent = true;
                            break 'outer;
                        }
                        if started {
                            let _ = tx.send(Event::Malformed(shorten(&line)));
                            let _ = child.kill();
                            break 'outer;
                        }
                        started = true;
                        let run_id = parse_start_run_id(&line);
                        Event::Start { sources, run_id }
                    }
                    Ok(_) | Err(_) => {
                        let _ = tx.send(Event::Malformed(shorten(&line)));
                        continue;
                    }
                },
                "source" => match serde_json::from_value::<JsonlEvent>(v) {
                    Ok(JsonlEvent::Source { source, packages }) => {
                        if !started || !seen_sources.insert(source.id.clone()) {
                            let _ = tx.send(Event::Malformed(shorten(&line)));
                            let _ = child.kill();
                            break 'outer;
                        }
                        Event::Source { source, packages }
                    }
                    Ok(_) | Err(_) => {
                        let _ = tx.send(Event::Malformed(shorten(&line)));
                        continue;
                    }
                },
                "end" => match serde_json::from_value::<JsonlEvent>(v) {
                    Ok(JsonlEvent::End { exit, duplicates }) => {
                        saw_end = true;
                        end_exit = Some(exit);
                        Event::End { exit, duplicates }
                    }
                    Ok(_) | Err(_) => {
                        let _ = tx.send(Event::Malformed(shorten(&line)));
                        continue;
                    }
                },
                _ => continue, // unknown event kind: ignored
            };
            if tx.send(ev).is_err() {
                break; // the UI is gone; stop reading and let the child die
            }
        }
        // Whatever the reason we stopped reading, drain the child: readers are
        // gone, so the child may be blocked on stdout; kill it so the pipes close.
        let _ = child.stdout.take();
        let status = child.wait().ok();
        let code = status.and_then(|s| s.code()).unwrap_or(-1);
        let tail = stderr_thread.join().map(|t| t.text()).unwrap_or_default();
        // a schema stop is terminal on its own; a Failed after it would only
        // clobber the message the app kept (review R09's ordering rule)
        if schema_sent {
            return;
        }
        if tx.send(reconcile(saw_end, end_exit, code, &tail)).is_err() {
            // nothing to do; the receiver is gone
        }
    }))
}

fn shorten(line: &str) -> String {
    line.chars().take(80).collect()
}

/// The `run_id` of the run, from the raw start line (SPEC-pkgs §6.5, §4 item 8).
pub fn parse_start_run_id(line: &str) -> Option<String> {
    serde_json::from_str::<serde_json::Value>(line)
        .ok()?
        .get("run_id")
        .and_then(serde_json::Value::as_str)
        .map(str::to_string)
}

fn run_json<T: serde::de::DeserializeOwned>(bin: &Path, argv: Vec<String>, envs: &[(String, String)])
    -> Result<(i32, Result<T, String>, String), PkgsError>
{
    let out = output_with(bin, argv, envs)?;
    let code = out.status.code().unwrap_or(-1);
    let stderr = first_stderr_line(&out.stderr);
    let parsed = serde_json::from_slice::<T>(&out.stdout).map_err(|e| e.to_string());
    Ok((code, parsed, stderr))
}

pub fn run_diff(bin: &Path, obs: &Observation) -> Result<DiffEnvelope, PkgsError> {
    run_diff_env(bin, obs, &[])
}

pub fn run_diff_env(bin: &Path, obs: &Observation, envs: &[(String, String)]) -> Result<DiffEnvelope, PkgsError> {
    let mut argv: Vec<String> = vec!["diff".into(), "--json".into()];
    argv.extend(obs.argv());
    let (code, parsed, stderr) = run_json::<DiffEnvelope>(bin, argv, envs)?;
    match code {
        0 | 2 | 3 => {
            if code == 3 { return Err(PkgsError::NoSnapshot); }
            let d = parsed.map_err(PkgsError::Parse)?;
            if d.schema != SCHEMA { Err(PkgsError::Schema(d.schema)) } else { Ok(d) }
        }
        _ => Err(PkgsError::Failed { code, stderr }),
    }
}

pub fn run_snapshot(bin: &Path, obs: &Observation) -> Result<SnapshotResult, PkgsError> {
    run_snapshot_env(bin, obs, &[])
}

pub fn run_snapshot_env(bin: &Path, obs: &Observation, envs: &[(String, String)]) -> Result<SnapshotResult, PkgsError> {
    let mut argv: Vec<String> = vec!["snapshot".into(), "--json".into()];
    argv.extend(obs.argv());
    let (code, parsed, stderr) = run_json::<SnapshotResult>(bin, argv, envs)?;
    match code {
        0 | 2 => parsed.map_err(PkgsError::Parse),
        _ => Err(PkgsError::Failed { code, stderr }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reconcile_matches_end_exit() {
        assert!(matches!(reconcile(true, Some(0), 0, ""), Event::Done));
        assert!(matches!(reconcile(true, Some(2), 2, ""), Event::Done));
        let f = reconcile(true, Some(0), 9, "boom\nmore");
        assert!(matches!(&f, Event::Failed { code: 9, .. }));
        let f = reconcile(false, None, 9, "first\nsecond");
        assert!(matches!(&f, Event::Failed { code: 9, stderr } if stderr == "second"));
    }

    #[test]
    fn stderr_tail_stays_bounded() {
        let mut t = StderrTail::default();
        let chunk = [b'x'; 4096];
        for _ in 0..40 {
            t.push(&chunk);
        }
        assert!(t.buf.len() <= STDERR_TAIL_BYTES);
        assert!(t.text().len() <= STDERR_TAIL_BYTES);
    }

    #[test]
    fn observation_argv_shapes() {
        assert_eq!(Observation::Cached.argv(), vec!["--cached"]);
        assert_eq!(Observation::Run("20260923T154012-3f9a1c2e".into()).argv(),
                   vec!["--run", "20260923T154012-3f9a1c2e"]);
        assert_eq!(Observation::Legacy.argv(), Vec::<String>::new());
    }

    #[test]
    fn parse_start_run_id_reads_field() {
        let l = r#"{"event":"start","schema":1,"run_id":"20260923T154012-3f9a1c2e","sources":[]}"#;
        assert_eq!(parse_start_run_id(l), Some("20260923T154012-3f9a1c2e".to_string()));
        assert_eq!(parse_start_run_id(r#"{"event":"start","schema":1}"#), None);
    }
}