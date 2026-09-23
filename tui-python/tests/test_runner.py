#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.11"
# dependencies = ["pytest", "textual"]
# ///
"""Driving the (fake) pkgs binary: streaming, exit codes, diff, snapshot, cache (SPEC-tui §4)."""
from __future__ import annotations

import json
import os
import sys

import pytest

from _load import FAKE_PKGS, FIXTURES, load_module

m = load_module()


def env(**extra):
    return {"PATH": os.environ["PATH"], "HOME": os.environ["HOME"], **extra}


def kinds(events):
    return [type(e).__name__ for e in events]


def test_find_pkgs_bin_order(tmp_path):
    exe = tmp_path / "mypkgs"
    exe.write_text("#!/bin/sh\n")
    exe.chmod(0o755)
    assert m.find_pkgs_bin(str(exe), {}) == str(exe)
    assert m.find_pkgs_bin(None, {"PKGS_BIN": str(exe)}) == str(exe)
    assert m.find_pkgs_bin(None, {}, which=lambda name: "/usr/local/bin/pkgs" if name == "pkgs" else None) == "/usr/local/bin/pkgs"
    with pytest.raises(m.PkgsNotFound):
        m.find_pkgs_bin(None, {}, which=lambda name: None)
    with pytest.raises(m.PkgsNotFound):
        m.find_pkgs_bin(str(tmp_path / "absent"), {})


def test_stream_full_run():
    r = m.PkgsRunner(str(FAKE_PKGS), env(PKGS_FAKE_FIXTURE="jsonl-full.txt"))
    evs = list(r.stream())
    assert kinds(evs)[0] == "StartEvent" and kinds(evs)[-1] == "EndEvent"
    assert kinds(evs).count("SourceEvent") == 12
    assert evs[-1].exit == 0


def test_stream_adapter_error_is_a_normal_end_with_exit_two():
    r = m.PkgsRunner(str(FAKE_PKGS), env(PKGS_FAKE_FIXTURE="jsonl-adapter-error.txt"))
    evs = list(r.stream())
    assert evs[-1] == m.EndEvent(exit=2)
    snap = next(e for e in evs if isinstance(e, m.SourceEvent) and e.source.id == "snap")
    assert snap.source.error.startswith("snap list: exit 1")


def test_stream_stops_at_malformed_line_and_does_not_add_runfailed():
    r = m.PkgsRunner(str(FAKE_PKGS), env(PKGS_FAKE_FIXTURE="jsonl-malformed.txt"))
    evs = list(r.stream())
    assert "StartEvent" in kinds(evs) and "SourceEvent" in kinds(evs) and "MalformedLine" in kinds(evs)
    # no RunFailed for malformed lines — the spec treats them as a toast
    assert "RunFailed" not in kinds(evs)


def test_stream_process_failure_without_end_event():
    r = m.PkgsRunner(str(FAKE_PKGS), env(PKGS_FAKE_FAIL="9"))
    evs = list(r.stream())
    assert kinds(evs) == ["RunFailed"]
    assert evs[0].exit == 9 and evs[0].stderr == "fake failure"


def test_stream_missing_binary_yields_notfound(tmp_path):
    evs = list(m.PkgsRunner(str(tmp_path / "nope"), env()).stream())
    assert kinds(evs) == ["NotFound"]


def test_run_diff_ok():
    d = m.PkgsRunner(str(FAKE_PKGS), env()).run_diff()
    assert d.baseline_id == "20260916T090000"
    assert [p.name for p in d.added] == ["ekphos"] and [p.name for p in d.removed] == ["tokei"]
    before, after = d.changed[0]
    assert (before.version, after.version) == ("1.34.74", "1.34.75")


def test_run_diff_no_snapshot():
    with pytest.raises(m.NoSnapshot) as e:
        m.PkgsRunner(str(FAKE_PKGS), env(PKGS_FAKE_NO_SNAPSHOT="1")).run_diff()
    assert str(e.value) == "no snapshot yet"


def test_run_diff_failure():
    with pytest.raises(m.PkgsFailed) as e:
        m.PkgsRunner(str(FAKE_PKGS), env(PKGS_FAKE_FAIL="5")).run_diff()
    assert e.value.exit == 5 and e.value.stderr == "fake failure"


def test_run_snapshot_returns_id(tmp_path):
    log = tmp_path / "log"
    r = m.PkgsRunner(str(FAKE_PKGS), env(PKGS_FAKE_LOG=str(log), PKGS_FAKE_SNAPSHOT_ID="20260923T160000"))
    assert r.run_snapshot() == "20260923T160000"
    assert log.read_text().strip() == "snapshot --json"


def test_cache_path_honours_xdg_and_home():
    assert m.cache_path({"XDG_CACHE_HOME": "/x"}) == m.Path("/x/pkgs/last.json")
    assert m.cache_path({"HOME": "/home/wsl"}) == m.Path("/home/wsl/.cache/pkgs/last.json")


def test_load_cache(tmp_path):
    assert m.load_cache(tmp_path / "missing.json") is None
    p = tmp_path / "last.json"
    p.write_text((FIXTURES / "envelope-full.json").read_text())
    assert m.load_cache(p)["schema"] == 1
    p.write_text("{not json")
    with pytest.raises(json.JSONDecodeError):
        m.load_cache(p)


if __name__ == "__main__":
    sys.exit(pytest.main([__file__, "-v", *sys.argv[1:]]))
