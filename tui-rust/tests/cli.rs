mod common;

use std::process::Command;

fn bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_pkgs-tui"))
}

#[test]
fn version_prints_and_exits_zero() {
    let out = bin().arg("--version").output().unwrap();
    assert!(out.status.success());
    assert!(String::from_utf8_lossy(&out.stdout).starts_with("pkgs-tui 0.1.0"));
}

#[test]
fn bad_flag_exits_one() {
    let out = bin().arg("--bogus").output().unwrap();
    assert_eq!(out.status.code(), Some(1), "{}", String::from_utf8_lossy(&out.stderr));
}

#[test]
fn bad_since_value_exits_one() {
    let out = bin().args(["--since", "2w"]).output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("1h|24h|7d|30d"));
}

#[test]
fn helping_does_not_open_a_terminal() {
    let out = bin().arg("--help").output().unwrap();
    assert!(out.status.success());
    let s = String::from_utf8_lossy(&out.stdout);
    for flag in ["--pkgs-bin", "--clipboard", "--no-cache", "--source", "--view", "--since", "--ascii"] {
        assert!(s.contains(flag), "{flag} missing from --help");
    }
}

#[test]
fn missing_pkgs_exits_four_when_not_a_tty() {
    let out = bin()
        .env("PATH", "/nonexistent")
        .env_remove("PKGS_BIN")
        .args(["--pkgs-bin", "/nonexistent/pkgs"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(4), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(String::from_utf8_lossy(&out.stderr).contains("pkgs not found"));
}