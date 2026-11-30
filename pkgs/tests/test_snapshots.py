#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.14"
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
    srcs = [pkgs.Source("apt", "APT", True, True, 0, 1), pkgs.Source("snap", "Snap", True, True, 0, 1),
            pkgs.Source("cargo", "Cargo", True, True, 0, 1), pkgs.Source("uv", "uv", True, True, 0, 1),
            pkgs.Source("loose", "Loose", True, True, 0, 1)]
    return pkgs.envelope(srcs, list(rows))


def src_dict(sid, label="Src", **kw):
    s = pkgs.Source(sid, label, True, True, 0, 1)
    for k, v in kw.items():
        setattr(s, k, v)
    return s.to_dict()


def with_state(envl, sid, **kw):
    """Replace one source report in an envelope, leaving the rest healthy."""
    envl["sources"] = [src_dict(s["id"], **kw) if s["id"] == sid else s for s in envl["sources"]]
    return envl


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
    assert d["unobserved"] == []


def test_diff_failed_source_never_becomes_removals():
    # R01 regression: a baseline with one snap package and a fresh run whose
    # snap adapter timed out must not report that package as removed.
    old = env(pk("snap", "glow", "2.1.0"))
    new = env()
    with_state(new, "snap", error="timeout")
    d = pkgs.diff_envelopes(old, new)
    assert d["removed"] == [] and d["added"] == [] and d["changed"] == []
    assert d["unobserved"] == [{"source": "snap", "baseline": "ok", "current": "error"}]


def test_diff_recovered_source_never_becomes_additions():
    # R01 regression: packages missing from a failed baseline must not appear
    # as additions when the source recovers.
    old = env()
    with_state(old, "snap", error="timeout")
    new = env(pk("snap", "glow", "2.1.0"))
    d = pkgs.diff_envelopes(old, new)
    assert d["removed"] == [] and d["added"] == []
    assert d["unobserved"] == [{"source": "snap", "baseline": "error", "current": "ok"}]


def test_diff_disabled_source_is_not_compared():
    old = env(pk("snap", "glow", "1"))
    new = env(pk("snap", "glow", "1"))
    with_state(new, "snap", enabled=False)
    d = pkgs.diff_envelopes(old, new)
    assert d["removed"] == [] and d["unobserved"][0]["current"] == "disabled"
    with_state(old, "snap", enabled=False)
    with_state(new, "snap")
    d = pkgs.diff_envelopes(old, new)
    assert d["added"] == [] and d["unobserved"][0]["baseline"] == "disabled"


def test_diff_scope_change_is_reported_not_fabricated():
    # R01 regression: snapshot with --all-apt diffed without it must not show
    # every dependency as removed.
    old = env(pk("apt", "curl", "1"))
    with_state(old, "apt")
    old["options"] = {"all_apt": True, "probe_versions": False}
    new = env()
    with_state(new, "apt")
    d = pkgs.diff_envelopes(old, new)
    assert d["removed"] == [] and d["added"] == []
    assert d["scope_changed"] == {"all_apt": {"baseline": True, "current": False}}
    assert d["unobserved"][0]["source"] == "apt"


def test_diff_probe_versions_change_excludes_loose_from_changed_only():
    old = env(pk("loose", "tool", None))
    old["options"] = {"all_apt": False, "probe_versions": True}
    new = env(pk("loose", "tool", "1.2"))
    new["options"] = {"all_apt": False, "probe_versions": False}
    d = pkgs.diff_envelopes(old, new)
    assert d["changed"] == [] and d["removed"] == [] and d["added"] == []
    assert d["scope_changed"]["probe_versions"] == {"baseline": True, "current": False}
    assert all(u["source"] != "loose" for u in d["unobserved"])  # still comparable, versions excluded


def test_write_cache_when_complete(monkeypatch, tmp_path):
    # R01 regression: a failed run must not replace a good cache with partial data.
    monkeypatch.setenv("XDG_CACHE_HOME", str(tmp_path))
    monkeypatch.setattr(pkgs, "LOCAL_TZ", TZ)
    good = env(pk("snap", "glow", "2.1.0"))
    pkgs.write_cache(good)
    ctx = pkgs.Context(config=pkgs.Config())
    failed = [pkgs.Source("snap", "Snap", True, True, 0, 0, error="boom")]
    pkgs.write_cache_when_complete(failed, [], ctx)
    assert pkgs.read_cache()["packages"][0]["name"] == "glow"  # unchanged
    healthy = [pkgs.Source("snap", "Snap", True, True, 1, 0)]
    pkgs.write_cache_when_complete(healthy, [pk("snap", "new", "1")], ctx)
    assert pkgs.read_cache()["packages"][0]["name"] == "new"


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
    monkeypatch.setattr(pkgs, "LOCAL_TZ", TZ)
    # Pin pkgs's clock like the pick_baseline tests do: the snapshot stamp is
    # fixed in time, and its pass window must not depend on the wall clock
    # (this test went red on 22 October 2026, when --since 30d began to
    # include the frozen September snapshot; F-01).
    monkeypatch.setattr(pkgs, "_now", lambda: NOW)
    pkgs.write_snapshot(env(), None, now=NOW - timedelta(days=1))
    monkeypatch.setattr(pkgs, "inventory", lambda ctx, on_source=None: ([], []))
    monkeypatch.setattr(pkgs, "write_cache", lambda e: None)
    class A:
        since, json, source, all_apt, probe_versions = "30d", False, None, False, False
    rc = pkgs.cmd_diff(A(), pkgs.Context(config=pkgs.Config()))
    err = capsys.readouterr().err
    assert rc == 3 and "20260922T150000" in err


def test_cmd_snapshot_json_reports_incomplete(monkeypatch, tmp_path, capsys):
    monkeypatch.setenv("XDG_STATE_HOME", str(tmp_path))
    monkeypatch.setenv("XDG_CACHE_HOME", str(tmp_path))
    failed = [pkgs.Source("snap", "Snap", True, True, 0, 0, error="timeout")]
    monkeypatch.setattr(pkgs, "inventory", lambda ctx, on_source=None: (failed, []))
    class A:
        label, json = None, True
    rc = pkgs.cmd_snapshot(A(), pkgs.Context(config=pkgs.Config()))
    out = json.loads(capsys.readouterr().out)
    assert out["complete"] is False and out["errors"] == {"snap": "timeout"}
    assert rc == 2


if __name__ == "__main__":
    sys.exit(pytest.main([__file__, "-v"]))
