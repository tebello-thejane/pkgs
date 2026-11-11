//! The built binary: exit codes, and a real run inside a pseudo-terminal.

mod common;

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use common::shared;

const BIN: &str = env!("CARGO_BIN_EXE_pkgs-tui");

#[test]
fn version_and_help_exit_0() {
    let out = Command::new(BIN).arg("--version").output().unwrap();
    assert!(out.status.success());
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).trim(),
        format!("pkgs-tui {}", env!("CARGO_PKG_VERSION"))
    );

    let out = Command::new(BIN).arg("--help").output().unwrap();
    assert!(out.status.success());
    let text = String::from_utf8_lossy(&out.stdout);
    for needle in [
        "usage: pkgs-tui",
        "--pkgs-bin",
        "--clipboard",
        "--since",
        "--ascii",
    ] {
        assert!(text.contains(needle), "{needle}");
    }
}

#[test]
fn a_usage_error_exits_1_with_the_usage_on_stderr() {
    for args in [
        vec!["--since", "all"],
        vec!["--view", "tree"],
        vec!["--nope"],
        vec!["one", "two"],
    ] {
        let out = Command::new(BIN).args(&args).output().unwrap();
        assert_eq!(out.status.code(), Some(1), "{args:?}");
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(err.starts_with("pkgs-tui: "), "{err}");
        assert!(err.contains("usage: pkgs-tui"), "{err}");
        assert!(out.stdout.is_empty());
    }
}

#[test]
fn without_a_terminal_it_refuses_to_start() {
    let out = Command::new(BIN).output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("stdout is not a terminal"));
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("pkgs-tui-cli-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Run the TUI under `script`, which gives it a pseudo-terminal, type `keys`, and return
/// the exit code and everything it drew. Skipped (None) where `script` is not installed.
fn in_pty(args: &[&str], keys: &str, state_home: &Path) -> Option<(Option<i32>, String)> {
    let script = Path::new("/usr/bin/script");
    if !script.exists() {
        eprintln!("skipped: /usr/bin/script is not installed");
        return None;
    }
    // A pty made by `script` has no size until it is given one.
    let mut command = format!("stty cols 120 rows 30; exec '{BIN}'");
    for a in args {
        command.push_str(&format!(" '{a}'"));
    }
    let mut child = Command::new(script)
        .args(["-qec", &command, "/dev/null"])
        .env("XDG_STATE_HOME", state_home)
        .env("TERM", "xterm-256color")
        .env("COLUMNS", "120")
        .env("LINES", "30")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    {
        let stdin = child.stdin.as_mut().unwrap();
        // Give the first frame time to be drawn before the keys arrive.
        std::thread::sleep(std::time::Duration::from_millis(1500));
        stdin.write_all(keys.as_bytes()).unwrap();
        stdin.flush().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
    let out = child.wait_with_output().unwrap();
    Some((
        out.status.code(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
    ))
}

#[test]
fn a_real_run_draws_the_inventory_and_quits_with_0() {
    let state = scratch("run");
    let fake = shared("bin/pkgs");
    let Some((code, screen)) = in_pty(
        &[
            "--pkgs-bin",
            fake.to_str().unwrap(),
            "--color",
            "none",
            "--no-mouse",
        ],
        "sq",
        &state,
    ) else {
        return;
    };
    assert_eq!(code, Some(0), "{screen}");
    assert!(screen.contains("Sources"), "{screen}");
    assert!(
        screen.contains("adduser"),
        "a row from the fixture inventory is on screen"
    );

    // `s` changed the sort, so the state file was written on the way out.
    let saved = std::fs::read_to_string(state.join("pkgs-tui").join("state.toml")).unwrap();
    assert!(saved.contains("all = \"installed\""), "{saved}");
    let _ = std::fs::remove_dir_all(&state);
}

#[test]
fn a_missing_pkgs_exits_4() {
    let state = scratch("missing");
    let Some((code, screen)) = in_pty(
        &["--pkgs-bin", "/nonexistent/pkgs", "--color", "none"],
        "q",
        &state,
    ) else {
        return;
    };
    assert_eq!(code, Some(4), "{screen}");
    assert!(screen.contains("pkgs not found on PATH."), "{screen}");
    assert!(
        !state.join("pkgs-tui").join("state.toml").exists(),
        "an unchanged state is not written"
    );
    let _ = std::fs::remove_dir_all(&state);
}
