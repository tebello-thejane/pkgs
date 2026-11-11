//! Running `pkgs` (SPEC-tui §4). This is the TUI's only source of data: four invocations,
//! each naming its subcommand, none reading a pkgs file.
//!
//! Every function here blocks; the caller runs it on its own thread and receives
//! [`PkgsMsg`] values.

use std::ffi::{OsStr, OsString};
use std::io::{BufRead, BufReader, Read};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::model::{
    Diff, Duplicates, Envelope, Package, ParseError, SnapshotResult, Source, StreamEvent,
    parse_diff, parse_envelope, parse_event, parse_snapshot,
};
use crate::text::first_line;

/// Which observation `diff` and `snapshot` act on (SPEC-tui §4 item 8).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Observation {
    /// The live run whose `start` event carried this id: `--run ID`.
    Run(String),
    /// The cache: `--cached`.
    Cached,
    /// No flag. pkgs collects again. Used only with a pkgs that predates run ids and
    /// rejects both flags above.
    Fresh,
}

impl Observation {
    pub fn args(&self) -> Vec<String> {
        match self {
            Observation::Run(id) => vec!["--run".into(), id.clone()],
            Observation::Cached => vec!["--cached".into()],
            Observation::Fresh => Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum CacheOutcome {
    Loaded(Box<Envelope>),
    /// Exit 3: no cache yet.
    NoCache,
    Schema(u64),
    Failed(String),
}

#[derive(Debug, Clone, PartialEq)]
pub enum DiffOutcome {
    Loaded(Box<Diff>),
    /// Exit 3 naming snapshots: there is no baseline to compare with.
    NoSnapshot(String),
    Schema(u64),
    Failed(String),
}

#[derive(Debug, Clone, PartialEq)]
pub enum SnapshotOutcome {
    Written(SnapshotResult),
    Failed(String),
}

/// Everything the process layer reports to the app.
#[derive(Debug, Clone, PartialEq)]
pub enum PkgsMsg {
    Cache(CacheOutcome),
    Start {
        run: u64,
        generated_at: Option<String>,
        run_id: Option<String>,
        sources: Vec<Source>,
    },
    Source {
        run: u64,
        source: Source,
        packages: Vec<Package>,
    },
    End {
        run: u64,
        exit: i32,
        duplicates: Option<Duplicates>,
    },
    StreamSchema {
        run: u64,
        schema: u64,
    },
    StreamFailed {
        run: u64,
        message: String,
    },
    Diff {
        request: u64,
        outcome: DiffOutcome,
    },
    Snapshot(SnapshotOutcome),
}

fn is_executable(path: &Path) -> bool {
    std::fs::metadata(path)
        .map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

fn search_path(name: &OsStr, path_var: Option<&OsStr>) -> Option<PathBuf> {
    std::env::split_paths(path_var?)
        .filter(|dir| !dir.as_os_str().is_empty())
        .map(|dir| dir.join(name))
        .find(|candidate| is_executable(candidate))
}

/// Find the pkgs executable: `--pkgs-bin`, then `PKGS_BIN`, then `pkgs` on PATH. A value
/// with a `/` is a path and must be an executable file; a bare name is looked up on PATH.
pub fn locate(
    explicit: Option<&Path>,
    env_bin: Option<&OsStr>,
    path_var: Option<&OsStr>,
) -> Option<PathBuf> {
    let wanted: OsString = match (explicit, env_bin.filter(|v| !v.is_empty())) {
        (Some(p), _) => p.as_os_str().to_owned(),
        (None, Some(v)) => v.to_owned(),
        (None, None) => OsString::from("pkgs"),
    };
    let as_path = Path::new(&wanted);
    if as_path.components().count() > 1 {
        is_executable(as_path).then(|| as_path.to_path_buf())
    } else {
        search_path(&wanted, path_var)
    }
}

struct Output {
    code: Option<i32>,
    stdout: String,
    stderr: String,
}

fn run(bin: &Path, args: &[String]) -> Result<Output, String> {
    let out = Command::new(bin)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("{}: {e}", bin.display()))?;
    Ok(Output {
        code: out.status.code(),
        stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
    })
}

/// The line of stderr worth showing: pkgs's own `pkgs: …` line when there is one (argparse
/// prints a usage line first), otherwise the first line, otherwise the exit code.
fn error_line(stderr: &str, code: Option<i32>) -> String {
    let own = stderr
        .lines()
        .map(str::trim)
        .find(|l| l.starts_with("pkgs:") || l.starts_with("pkgs "));
    let line = own.unwrap_or_else(|| first_line(stderr));
    if !line.is_empty() {
        line.to_string()
    } else {
        match code {
            Some(c) => format!("exit {c}"),
            None => "killed by a signal".to_string(),
        }
    }
}

fn args(items: &[&str], observation: Option<&Observation>) -> Vec<String> {
    let mut v: Vec<String> = items.iter().map(|s| s.to_string()).collect();
    if let Some(o) = observation {
        v.extend(o.args());
    }
    v
}

/// `pkgs list --cached --json`.
pub fn read_cache(bin: &Path) -> CacheOutcome {
    let out = match run(bin, &args(&["list", "--cached", "--json"], None)) {
        Ok(o) => o,
        Err(e) => return CacheOutcome::Failed(e),
    };
    match out.code {
        Some(0) => match parse_envelope(&out.stdout) {
            Ok(env) => CacheOutcome::Loaded(Box::new(env)),
            Err(ParseError::Schema(n)) => CacheOutcome::Schema(n),
            Err(ParseError::Malformed(m)) => CacheOutcome::Failed(format!("unreadable cache: {m}")),
        },
        Some(3) => CacheOutcome::NoCache,
        code => CacheOutcome::Failed(error_line(&out.stderr, code)),
    }
}

/// `pkgs diff --json [--run ID | --cached]`.
pub fn diff(bin: &Path, observation: &Observation) -> DiffOutcome {
    let out = match run(bin, &args(&["diff", "--json"], Some(observation))) {
        Ok(o) => o,
        Err(e) => return DiffOutcome::Failed(e),
    };
    match out.code {
        // Exit 2 is "an adapter failed"; the diff itself is still printed.
        Some(0) | Some(2) if !out.stdout.trim().is_empty() => match parse_diff(&out.stdout) {
            Ok(d) => DiffOutcome::Loaded(Box::new(d)),
            Err(ParseError::Schema(n)) => DiffOutcome::Schema(n),
            Err(ParseError::Malformed(m)) => DiffOutcome::Failed(format!("unreadable diff: {m}")),
        },
        Some(3) => {
            let line = error_line(&out.stderr, Some(3));
            // Exit 3 also means "that run id is gone"; only a missing baseline is the
            // empty state.
            if line.to_lowercase().contains("snapshot") || out.stderr.trim().is_empty() {
                DiffOutcome::NoSnapshot(line)
            } else {
                DiffOutcome::Failed(line)
            }
        }
        code => DiffOutcome::Failed(error_line(&out.stderr, code)),
    }
}

/// `pkgs snapshot --json [--run ID | --cached]`.
pub fn snapshot(bin: &Path, observation: &Observation) -> SnapshotOutcome {
    let out = match run(bin, &args(&["snapshot", "--json"], Some(observation))) {
        Ok(o) => o,
        Err(e) => return SnapshotOutcome::Failed(e),
    };
    match out.code {
        Some(0) | Some(2) if !out.stdout.trim().is_empty() => match parse_snapshot(&out.stdout) {
            Ok(s) => SnapshotOutcome::Written(s),
            Err(ParseError::Schema(n)) => SnapshotOutcome::Failed(format!("pkgs schema {n}")),
            Err(ParseError::Malformed(m)) => {
                SnapshotOutcome::Failed(format!("unreadable reply: {m}"))
            }
        },
        code => SnapshotOutcome::Failed(error_line(&out.stderr, code)),
    }
}

fn clip(line: &str) -> String {
    let short: String = line.chars().take(60).collect();
    if short.len() < line.len() {
        // Three dots, not an ellipsis: this text is shown under `--ascii` too.
        format!("{short}...")
    } else {
        short
    }
}

/// What one line of the `--jsonl` stream means.
#[derive(Debug, Clone, PartialEq)]
pub enum Step {
    Send(PkgsMsg),
    /// A blank line, or an event kind this TUI does not know.
    Skip,
    Schema(u64),
    Malformed(String),
}

/// Interpret one line of `pkgs list --jsonl` for run `run`.
pub fn step(run: u64, line: &str) -> Step {
    if line.trim().is_empty() {
        return Step::Skip;
    }
    match parse_event(line) {
        Ok(StreamEvent::Start {
            generated_at,
            run_id,
            sources,
            ..
        }) => Step::Send(PkgsMsg::Start {
            run,
            generated_at,
            run_id,
            sources,
        }),
        Ok(StreamEvent::Source { source, packages }) => Step::Send(PkgsMsg::Source {
            run,
            source,
            packages,
        }),
        Ok(StreamEvent::End { exit, duplicates }) => Step::Send(PkgsMsg::End {
            run,
            exit,
            duplicates,
        }),
        Ok(StreamEvent::Unknown) => Step::Skip,
        Err(ParseError::Schema(schema)) => Step::Schema(schema),
        Err(ParseError::Malformed(_)) => Step::Malformed(format!("malformed line: {}", clip(line))),
    }
}

/// `pkgs list --jsonl`: forward each event as it arrives. Returns when the child has
/// exited. A run that never reaches `end` reports [`PkgsMsg::StreamFailed`].
pub fn stream_live(bin: &Path, run: u64, mut send: impl FnMut(PkgsMsg)) {
    let spawned = Command::new(bin)
        .args(["list", "--jsonl"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn();
    let mut child = match spawned {
        Ok(c) => c,
        Err(e) => {
            send(PkgsMsg::StreamFailed {
                run,
                message: format!("{}: {e}", bin.display()),
            });
            return;
        }
    };
    // Drain stderr on its own thread so a chatty child can never block on a full pipe.
    let stderr = child.stderr.take();
    let stderr_reader = std::thread::spawn(move || {
        let mut text = String::new();
        if let Some(mut pipe) = stderr {
            let _ = pipe.read_to_string(&mut text);
        }
        text
    });

    let mut ended = false;
    let mut problem: Option<String> = None;
    if let Some(stdout) = child.stdout.take() {
        for line in BufReader::new(stdout).lines() {
            let line = match line {
                Ok(l) => l,
                Err(e) => {
                    problem = Some(format!("reading pkgs output: {e}"));
                    break;
                }
            };
            match step(run, &line) {
                Step::Send(msg) => {
                    ended |= matches!(msg, PkgsMsg::End { .. });
                    send(msg);
                }
                Step::Skip => {}
                Step::Schema(schema) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = stderr_reader.join();
                    send(PkgsMsg::StreamSchema { run, schema });
                    return;
                }
                Step::Malformed(what) => {
                    if !ended {
                        problem = Some(what);
                    }
                    break;
                }
            }
        }
    }
    if problem.is_some() {
        let _ = child.kill();
    }
    let code = child.wait().ok().and_then(|s| s.code());
    let stderr_text = stderr_reader.join().unwrap_or_default();
    if !ended {
        // A problem found in the stream is the cause. Once the child has been killed for
        // it, whatever it wrote to stderr is only the consequence (a broken pipe).
        let message = problem.unwrap_or_else(|| error_line(&stderr_text, code));
        send(PkgsMsg::StreamFailed { run, message });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn observation_flags() {
        assert_eq!(Observation::Run("r1".into()).args(), ["--run", "r1"]);
        assert_eq!(Observation::Cached.args(), ["--cached"]);
        assert!(Observation::Fresh.args().is_empty());
    }

    #[test]
    fn error_line_prefers_pkgs_own_message() {
        let argparse =
            "usage: pkgs [-h] COMMAND ...\npkgs: error: unrecognized arguments: --cached\n";
        assert_eq!(
            error_line(argparse, Some(2)),
            "pkgs: error: unrecognized arguments: --cached"
        );
        assert_eq!(error_line("fake failure\n", Some(7)), "fake failure");
        assert_eq!(error_line("", Some(7)), "exit 7");
        assert_eq!(error_line("  \n", None), "killed by a signal");
    }

    #[test]
    fn locate_rejects_a_missing_explicit_path() {
        assert_eq!(
            locate(Some(Path::new("/nonexistent/pkgs")), None, None),
            None
        );
        assert_eq!(
            locate(None, Some(OsStr::new("/nonexistent/pkgs")), None),
            None
        );
    }

    #[test]
    fn locate_searches_path_for_a_bare_name() {
        let found = locate(
            None,
            Some(OsStr::new("sh")),
            Some(OsStr::new("/nonexistent:/bin")),
        );
        assert_eq!(found, Some(PathBuf::from("/bin/sh")));
        assert_eq!(
            locate(None, None, Some(OsStr::new("/nonexistent"))),
            None,
            "no pkgs in an empty PATH"
        );
        assert_eq!(locate(None, None, None), None);
    }

    #[test]
    fn explicit_wins_over_the_environment() {
        let found = locate(
            Some(Path::new("/bin/sh")),
            Some(OsStr::new("/nonexistent/pkgs")),
            None,
        );
        assert_eq!(found, Some(PathBuf::from("/bin/sh")));
    }
}
