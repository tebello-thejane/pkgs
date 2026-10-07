#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.14"
# dependencies = ["pytest"]
# ///
"""Envelope shape, cache round-trip, filtering, sorting, table rendering, jsonl."""
import io
import json
import pathlib
import sys

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import pytest  # noqa: E402
from _load import pkgs  # noqa: E402


def pkg(source, name, version="1", path=None, bins=(), installed_at=None, requested=True):
    return pkgs.Package(name=name, version=version, source=source, scope="user", path=path, bins=list(bins),
                        installed_at=installed_at, installed_at_basis="unknown" if not installed_at else f"mtime:{path}",
                        requested=requested, origin=None, commands={"remove": f"x rm {name}"}, extra={})


ROWS = [
    pkg("snap", "glow", "2.1.1", "/snap/bin/glow", ["glow"], "2026-09-17T01:29:47+02:00"),
    pkg("cargo", "ekphos", "0.50.20", "/home/wsl/.cargo/bin/ekphos", ["ekphos"], "2026-09-23T10:44:42+02:00"),
    pkg("uv", "httpx", "0.27.0", "/home/wsl/.local/bin/httpx", ["httpx"], "2026-01-10T09:00:00+02:00"),
    pkg("loose", "httpx", None, "/home/wsl/.local/bin/httpx-old", ["httpx-old"]),
    pkg("uv", "claude-monitor", "3.1.0", "/home/wsl/.local/bin/ccm", ["ccm", "cmonitor"], "2026-02-04T12:00:00+02:00"),
]
SOURCES = [pkgs.Source("snap", "Snap", True, True, 1, 10), pkgs.Source("cargo", "Cargo", True, True, 1, 5),
           pkgs.Source("uv", "uv tool", True, True, 2, 7), pkgs.Source("loose", "Loose files", True, True, 1, 3),
           pkgs.Source("pipx", "pipx", False, True)]


def test_envelope_shape():
    env = pkgs.envelope(SOURCES, ROWS)
    assert list(env.keys()) == ["schema", "generated_at", "host", "pkgs_version", "options", "sources", "packages"]
    assert env["schema"] == 1 and env["pkgs_version"] == pkgs.VERSION
    assert [p["name"] for p in env["packages"]] == [p.name for p in sorted(ROWS, key=pkgs.Package.key)]
    json.dumps(env)  # serialisable


def test_cache_round_trip_and_schema_check(monkeypatch, tmp_path):
    monkeypatch.setenv("XDG_CACHE_HOME", str(tmp_path))
    assert pkgs.read_cache() is None
    pkgs.write_cache(pkgs.envelope(SOURCES, ROWS))
    assert pkgs.cache_path() == tmp_path / "pkgs" / "last.json"
    assert pkgs.read_cache()["schema"] == 1
    pkgs.cache_path().write_text('{"schema": 2}')
    with pytest.raises(pkgs.SchemaError):
        pkgs.read_cache()


def test_filter_substring_and_on_bins_and_sources():
    names = lambda rows: sorted(p.key() for p in rows)  # noqa: E731
    assert names(pkgs.filter_packages(ROWS, ["glo"], None)) == [("snap", "glow")]
    assert names(pkgs.filter_packages(ROWS, ["CMON"], None)) == [("uv", "claude-monitor")]
    assert names(pkgs.filter_packages(ROWS, ["httpx"], None)) == [("loose", "httpx"), ("uv", "httpx")]
    assert names(pkgs.filter_packages(ROWS, ["httpx"], ["uv"])) == [("uv", "httpx")]
    assert names(pkgs.filter_packages(ROWS, ["http", "old"], None)) == [("loose", "httpx")]  # AND
    assert names(pkgs.filter_packages(ROWS, ["cargo"], None)) == [("cargo", "ekphos")]  # source matches too
    assert len(pkgs.filter_packages(ROWS, [], None)) == 5


def test_sort_modes():
    assert [p.name for p in pkgs.sort_packages(ROWS, "name")][:2] == ["claude-monitor", "ekphos"]
    inst = pkgs.sort_packages(ROWS, "installed")
    assert inst[0].name == "ekphos" and inst[-1].source == "loose"  # newest first, nulls last
    src = pkgs.sort_packages(ROWS, "source")
    assert [p.key() for p in src][:2] == [("cargo", "ekphos"), ("loose", "httpx")]
    ver = pkgs.sort_packages(ROWS, "version")
    assert ver[-1].version is None


def test_sort_version_mixed_tokens_total_order():
    # R06 regression: int/text token mixes must not raise TypeError.
    rows = [pkg("s", f"p{i}", v) for i, v in enumerate(
        ["v1.1.1", "5.37.0", "v5.37.0", "1:2.0", "1.0rc1", "1.0", "", None, "0.9"])]
    ordered = pkgs.sort_packages(rows, "version")
    assert ordered[-1].version is None
    keys = [pkgs.version_key(p.version or "") for p in ordered[:-1]]
    assert keys == sorted(keys)


def test_sort_version_on_shipped_full_fixture():
    # R06 regression: the shipped 499-package envelope contains both numeric
    # and 'v'-prefixed versions; sorting it must not crash.
    env = json.loads((pathlib.Path(__file__).resolve().parents[2]
                     / "tui-fixtures" / "envelope-full.json").read_text())
    rows = [pkgs.package_from_dict(d) for d in env["packages"]]
    ordered = pkgs.sort_packages(rows, "version")
    assert len(ordered) == len(rows)


def test_table_piped_no_truncation(monkeypatch):
    # Paths in ROWS are literal /home/wsl/... captures; pin HOME so the
    # abbreviation assertion is not environment-coupled.
    monkeypatch.setattr(pkgs, "HOME", "/home/wsl")
    text = pkgs.render_table(ROWS, ["name", "version", "source", "installed", "path"], width=None,
                             installed_fmt=lambda p: "–")
    lines = text.splitlines()
    assert lines[0].split() == ["NAME", "VERSION", "SOURCE", "INSTALLED", "PATH"]
    assert "~/.cargo/bin/ekphos" in text and "…" not in text
    assert len(lines) == 1 + len(ROWS)


def test_table_narrow_terminal():
    # With a width budget, the path column is left-truncated so every data
    # line fits the budget; the long loose path gains a leading ellipsis.
    width = 60
    text = pkgs.render_table(ROWS, ["name", "version", "source", "installed", "path"], width=width,
                             installed_fmt=lambda p: "6d ago")
    lines = text.splitlines()
    assert lines[0].startswith("NAME")
    data = lines[1:]
    assert all(len(ln.rstrip()) <= width for ln in data)
    assert any("…" in ln for ln in data)
    # the ellipsis is leading truncation, not tail: the tail of the long path survives
    long_row = next(ln for ln in data if "…" in ln and "ekphos" in ln)
    assert long_row.endswith("bin/ekphos")
    # Pathological narrow case must still return something
    tiny = pkgs.render_table(ROWS, ["name", "version", "source", "installed", "path"], width=10, installed_fmt=lambda p: "–")
    assert tiny  # no exception


def test_table_null_version_renders_dash():
    text = pkgs.render_table([ROWS[3]], ["name", "version"], width=None, installed_fmt=lambda p: "–")
    assert text.splitlines()[1].split() == ["httpx", "–"]


def test_exit_code_for():
    assert pkgs.exit_code_for(SOURCES) == 0
    assert pkgs.exit_code_for(SOURCES + [pkgs.Source("x", "X", True, True, error="boom")]) == 2


def test_jsonl_events_shape(monkeypatch):
    class A(pkgs.Adapter):
        id, label = "a", "A"
        def available(self): return True
        def collect(self): return {}
        def parse(self, raw): return [pkg("a", "one")]
    class B(pkgs.Adapter):
        id, label = "b", "B"
        def available(self): return True
        def collect(self): raise pkgs.AdapterError("nope")
        def parse(self, raw): return []
    c = pkgs.Context(config=pkgs.Config())
    monkeypatch.setattr(pkgs, "build_adapters", lambda ctx: [A(c), B(c)])
    monkeypatch.setattr(pkgs, "write_cache", lambda env: None)
    out = io.StringIO()
    monkeypatch.setattr(sys, "stdout", out)
    rc = pkgs.emit_jsonl(c)
    events = [json.loads(l) for l in out.getvalue().splitlines()]
    assert events[0]["event"] == "start" and events[0]["schema"] == 1
    assert {s["id"] for s in events[0]["sources"]} == {"a", "b"}
    assert set(events[0]["sources"][0]) == {"id", "label", "available", "enabled"}
    mids = [e for e in events if e["event"] == "source"]
    assert {e["source"]["id"] for e in mids} == {"a", "b"}
    assert [e for e in mids if e["source"]["id"] == "b"][0]["source"]["error"] == "nope"
    assert events[-1] == {"event": "end", "exit": 2} and rc == 2


if __name__ == "__main__":
    sys.exit(pytest.main([__file__, "-v"]))
