#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.11"
# dependencies = ["pytest"]
# ///
"""The fake pkgs replays fixtures exactly and exits with the code the fixture names."""
from __future__ import annotations

import json
import os
import subprocess
import sys

import pytest

from _load import FAKE_PKGS, FIXTURES

BASE_ENV = {"PATH": os.environ["PATH"], "HOME": os.environ["HOME"]}


def run(args, **env):
    return subprocess.run([str(FAKE_PKGS), *args], capture_output=True, text=True, env={**BASE_ENV, **env})


def test_jsonl_default_fixture_is_full_and_exits_zero():
    r = run(["--jsonl"])
    assert r.returncode == 0
    lines = [json.loads(l) for l in r.stdout.splitlines() if l.strip()]
    assert lines[0]["event"] == "start" and lines[0]["schema"] == 1
    assert lines[-1] == {"event": "end", "exit": 0}
    # Real jsonl-full.txt has one source event per source.
    source_lines = [l for l in lines if l["event"] == "source"]
    assert len(source_lines) == 12
    assert sum(len(l["packages"]) for l in source_lines) > 0


def test_fixture_by_name_and_by_absolute_path_agree():
    by_name = run(["--jsonl"], PKGS_FAKE_FIXTURE="jsonl-full.txt")
    by_path = run(["--jsonl"], PKGS_FAKE_FIXTURE=str(FIXTURES / "jsonl-full.txt"))
    assert by_name.stdout == by_path.stdout and by_name.returncode == by_path.returncode == 0


def test_jsonl_adapter_error_exits_two():
    r = run(["--jsonl"], PKGS_FAKE_FIXTURE="jsonl-adapter-error.txt")
    assert r.returncode == 2
    lines = [json.loads(l) for l in r.stdout.splitlines() if l.strip()]
    snap = next(l for l in lines if l["event"] == "source" and l["source"]["id"] == "snap")
    assert snap["source"]["error"].startswith("snap list: exit 1")


def test_jsonl_without_end_event_exits_nine():
    r = run(["--jsonl"], PKGS_FAKE_FIXTURE="jsonl-malformed.txt")
    assert r.returncode == 9
    assert "this is not json" in r.stdout


def test_cached_prints_envelope_fixture():
    r = run(["--cached", "--json"])
    assert r.returncode == 0
    env = json.loads(r.stdout)
    assert env["schema"] == 1 and len(env["packages"]) > 0
    r = run(["--cached", "--json"], PKGS_FAKE_CACHE="envelope-empty.json")
    assert json.loads(r.stdout)["packages"] == []


def test_diff_prints_fixture_by_default():
    r = run(["diff", "--json"])
    d = json.loads(r.stdout)
    assert r.returncode == 0
    assert d["schema"] == 1 and d["baseline"] == "20260916T090000"
    assert {"added", "removed", "changed"} <= d.keys()
    assert len(d["added"]) >= 1 and len(d["removed"]) >= 1 and len(d["changed"]) >= 1


def test_diff_no_snapshot_knob_exits_three():
    r = run(["diff", "--json"], PKGS_FAKE_NO_SNAPSHOT="1")
    assert r.returncode == 3
    assert r.stderr.strip() == "no snapshot yet"


def test_snapshot_prints_shape_and_logs_argv(tmp_path):
    log = tmp_path / "log"
    env_cache_count = len(json.loads((FIXTURES / "envelope-full.json").read_text())["packages"])
    r = run(["snapshot", "--json"], PKGS_FAKE_LOG=str(log), PKGS_FAKE_SNAPSHOT_ID="20260101T000000-t")
    d = json.loads(r.stdout)
    assert d == {"schema": 1, "id": "20260101T000000-t",
                 "path": "/tmp/fake-snapshots/20260101T000000-t.json",
                 "packages": env_cache_count}
    assert log.read_text().strip() == "snapshot --json"


def test_version():
    r = run(["--version"])
    assert r.returncode == 0 and r.stdout.strip() == "pkgs 0.1.0"


def test_fail_knob_fails_any_invocation():
    r = run(["--jsonl"], PKGS_FAKE_FAIL="7")
    assert r.returncode == 7
    assert "fake failure" in r.stderr


def test_every_fixture_file_parses():
    for name in ("envelope-full.json", "envelope-empty.json", "diff-full.json"):
        json.loads((FIXTURES / name).read_text())
    for name in ("jsonl-full.txt", "jsonl-adapter-error.txt", "start-schema-2.txt"):
        for line in (FIXTURES / name).read_text().splitlines():
            if line.strip():
                json.loads(line)


if __name__ == "__main__":
    sys.exit(pytest.main([__file__, "-v", *sys.argv[1:]]))
