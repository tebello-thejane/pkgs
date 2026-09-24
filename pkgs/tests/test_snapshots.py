#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.11"
# dependencies = ["pytest"]
# ///
"""Snapshots: naming, baseline selection, diff semantics, exit 3."""
import json
import pathlib
import sys
from datetime import datetime, timedelta, timezone

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import pytest  # noqa: E402
from _load import pkgs  # noqa: E402

TZ = timezone(timedelta(hours=2))
NOW = datetime(2026, 9, 23, 15, 0, 0, tzinfo=TZ)


def pk(source, name, version):
    return pkgs.Package(name=name, version=version, source=source, scope="user", path=None, bins=[], installed_at=None,
                        installed_at_basis="unknown", requested=True, origin=None, commands={}, extra={})


def env(*rows):
    return pkgs.envelope([], list(rows))


def test_snapshot_id_and_label_validation():
    assert pkgs.snapshot_id(NOW, None) == "20260923T150000"
    assert pkgs.snapshot_id(NOW, "pre-upgrade") == "20260923T150000-pre-upgrade"
    with pytest.raises(ValueError):
        pkgs.snapshot_id(NOW, "bad label!")
    with pytest.raises(ValueError):
        pkgs.snapshot_id(NOW, "x" * 33)


def test_write_and_list(monkeypatch, tmp_path):
    monkeypatch.setenv("XDG_STATE_HOME", str(tmp_path))
    # list_snapshots stamps snapshot times with machine-derived LOCAL_TZ; pin
    # it so the NOW equality check is not environment-coupled.
    monkeypatch.setattr(pkgs, "LOCAL_TZ", TZ)
    p = pkgs.write_snapshot(env(pk("snap", "glow", "2.1.1")), "a", now=NOW)
    assert p == tmp_path / "pkgs" / "snapshots" / "20260923T150000-a.json"
    pkgs.write_snapshot(env(), None, now=NOW - timedelta(days=3))
    snaps = pkgs.list_snapshots()
    assert [s[0] for s in snaps] == ["20260920T150000", "20260923T150000-a"]
    assert snaps[1][1] == NOW


def test_pick_baseline(monkeypatch, tmp_path):
    monkeypatch.setenv("XDG_STATE_HOME", str(tmp_path))
    for days, label in [(10, "old"), (3, None), (0, "now")]:
        pkgs.write_snapshot(env(), label, now=NOW - timedelta(days=days))
    snaps = pkgs.list_snapshots()
    assert pkgs.pick_baseline(snaps, None, NOW)[0] == "20260923T150000-now"
    assert pkgs.pick_baseline(snaps, "2d", NOW)[0] == "20260920T150000"
    assert pkgs.pick_baseline(snaps, "7d", NOW)[0] == "20260913T150000-old"
    assert pkgs.pick_baseline(snaps, "30d", NOW) is None
    assert pkgs.pick_baseline(snaps, "old", NOW)[0] == "20260913T150000-old"
    assert pkgs.pick_baseline(snaps, "20260920T150000", NOW)[0] == "20260920T150000"
    assert pkgs.pick_baseline(snaps, "2026-09-21", NOW)[0] == "20260920T150000"
    assert pkgs.pick_baseline([], None, NOW) is None


def test_diff_envelopes():
    old = env(pk("snap", "glow", "2.1.0"), pk("cargo", "gone", "1"), pk("uv", "same", "1"), pk("uv", "httpx", "1"))
    new = env(pk("snap", "glow", "2.1.1"), pk("cargo", "ekphos", "0.50.20"), pk("uv", "same", "1"), pk("loose", "httpx", None))
    d = pkgs.diff_envelopes(old, new)
    assert [p["name"] for p in d["added"]] == ["ekphos", "httpx"]  # (cargo, ekphos), (loose, httpx)
    assert [(p["source"], p["name"]) for p in d["removed"]] == [("cargo", "gone"), ("uv", "httpx")]
    assert d["schema"] == 1 and len(d["changed"]) == 1
    assert d["changed"][0]["before"]["version"] == "2.1.0" and d["changed"][0]["after"]["version"] == "2.1.1"
    assert d["changed"][0]["after"]["name"] == "glow"


def test_diff_refuses_other_schema(tmp_path):
    with pytest.raises(pkgs.SchemaError):
        pkgs.load_envelope_text('{"schema": 2, "packages": []}', "x")


def test_cmd_diff_exit_3_without_snapshots(monkeypatch, tmp_path, capsys):
    monkeypatch.setenv("XDG_STATE_HOME", str(tmp_path))
    monkeypatch.setattr(pkgs, "inventory", lambda ctx, on_source=None: ([], []))
    monkeypatch.setattr(pkgs, "write_cache", lambda e: None)
    class A:
        since, json, source, all_apt, probe_versions = None, False, None, False, False
    rc = pkgs.cmd_diff(A(), pkgs.Context(config=pkgs.Config()))
    assert rc == 3 and "no snapshot" in capsys.readouterr().err.lower()


def test_cmd_diff_names_oldest_when_window_too_old(monkeypatch, tmp_path, capsys):
    monkeypatch.setenv("XDG_STATE_HOME", str(tmp_path))
    pkgs.write_snapshot(env(), None, now=NOW - timedelta(days=1))
    monkeypatch.setattr(pkgs, "inventory", lambda ctx, on_source=None: ([], []))
    monkeypatch.setattr(pkgs, "write_cache", lambda e: None)
    class A:
        since, json, source, all_apt, probe_versions = "30d", False, None, False, False
    rc = pkgs.cmd_diff(A(), pkgs.Context(config=pkgs.Config()))
    err = capsys.readouterr().err
    assert rc == 3 and "20260922T150000" in err


if __name__ == "__main__":
    sys.exit(pytest.main([__file__, "-v"]))
