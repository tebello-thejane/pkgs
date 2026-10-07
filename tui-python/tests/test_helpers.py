#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.14"
# dependencies = ["pytest", "textual"]
# ///
"""Table-driven tests for the pure helpers (SPEC-tui §5 INSTALLED/PATH, §7 filter and sort)."""
from __future__ import annotations

import sys
from dataclasses import dataclass
from datetime import datetime, timedelta

import pytest

from _load import load_module

m = load_module()
NOW = datetime.fromisoformat("2026-09-23T16:00:00+02:00")


@pytest.mark.parametrize("delta,expected", [
    (timedelta(seconds=5), "just now"),
    (timedelta(seconds=-90), "just now"),            # clock skew: never negative
    (timedelta(minutes=3), "3m ago"),
    (timedelta(hours=5, minutes=20), "5h ago"),
    (timedelta(days=6, hours=14), "6d ago"),
    (timedelta(days=45), "1mo ago"),
    (timedelta(days=800), "2y ago"),
])
def test_relative_time(delta, expected):
    assert m.relative_time(NOW - delta, NOW) == expected


def test_relative_time_none_is_dash_in_both_glyph_sets():
    assert m.relative_time(None, NOW) == "–"
    assert m.relative_time(None, NOW, m.ASCII_GLYPHS) == "-"


def test_absolute_time():
    assert m.absolute_time(datetime.fromisoformat("2026-09-23T10:44:42+02:00"), m.UNICODE_GLYPHS) == "23 Sep 2026 10:44"
    assert m.absolute_time(None, m.ASCII_GLYPHS) == "-"


@pytest.mark.parametrize("path,width,expected", [
    ("/home/wsl/.cargo/bin/ekphos", 80, "~/.cargo/bin/ekphos"),
    ("/home/wsl", 80, "~"),
    ("/home/wslx/bin", 80, "/home/wslx/bin"),          # prefix must be a path component
    ("/snap/bin/glow", 80, "/snap/bin/glow"),
    ("/home/wsl/.local/opt/node-v24.11.1/lib/node_modules/codeburn", 20, "…de_modules/codeburn"),
    ("/snap/bin/glow", 0, "/snap/bin/glow"),           # 0 = unlimited
    ("/snap/bin/glow", 1, "…"),
    (None, 20, "–"),
])
def test_abbreviate_path(path, width, expected):
    assert m.abbreviate_path(path, width, "/home/wsl") == expected


def test_abbreviate_path_ascii_ellipsis():
    assert m.abbreviate_path("/snap/bin/glow", 8, "/home/wsl", ellipsis="...") == ".../glow"


@pytest.mark.parametrize("s,expected", [
    ("1h", timedelta(hours=1)), ("24h", timedelta(hours=24)), ("7d", timedelta(days=7)),
    ("30d", timedelta(days=30)), ("all", None),
])
def test_parse_since(s, expected):
    assert m.parse_since(s) == expected


def test_parse_since_rejects_garbage():
    with pytest.raises(ValueError):
        m.parse_since("fortnight")


@pytest.mark.parametrize("query,cands,expected", [
    ("", ["anything"], m.RANK_EXACT),
    ("glow", ["glow"], m.RANK_EXACT),
    ("GLOW", ["glow"], m.RANK_EXACT),
    ("  glow ", ["glow"], m.RANK_EXACT),
    ("gl", ["glow"], m.RANK_PREFIX),
    ("low", ["glow"], m.RANK_SUBSTRING),
    ("ekp", ["ekphos"], m.RANK_PREFIX),
    ("cmn", ["claude-monitor"], m.RANK_SUBSEQUENCE),
    ("aider", ["aider-chat", "aider"], m.RANK_EXACT),   # best over candidates
    ("zzz", ["glow", "ekphos"], None),
])
def test_fuzzy_rank(query, cands, expected):
    assert m.fuzzy_rank(query, cands) == expected


def test_version_tuple_orders_numerically():
    vs = ["0.9.8", "0.10.0", "0.9.10", "1.0.0-rc1", "1.0.0"]
    assert sorted(vs, key=m.version_tuple) == ["0.9.8", "0.9.10", "0.10.0", "1.0.0", "1.0.0-rc1"]


@dataclass
class Stub:
    name: str
    source: str
    installed_at: datetime | None
    version: str | None


ROWS = [
    Stub("glow", "snap", NOW - timedelta(days=6), "2.1.0"),
    Stub("ekphos", "cargo", NOW - timedelta(hours=5), "0.50.20"),
    Stub("claude", "loose", None, None),
    Stub("Aider", "uv", NOW - timedelta(days=400), "0.86.1"),
]


def names(rows, mode):
    return [r.name for r in sorted(rows, key=m.sort_key(mode))]


def test_sort_modes():
    assert names(ROWS, "name") == ["Aider", "claude", "ekphos", "glow"]
    assert names(ROWS, "installed") == ["ekphos", "glow", "Aider", "claude"]
    assert names(ROWS, "source") == ["ekphos", "claude", "glow", "Aider"]
    assert names(ROWS, "version") == ["ekphos", "Aider", "glow", "claude"]


def test_next_sort_cycles():
    seq = ["name"]
    for _ in range(4):
        seq.append(m.next_sort(seq[-1]))
    assert seq == ["name", "installed", "source", "version", "name"]


if __name__ == "__main__":
    sys.exit(pytest.main([__file__, "-v", *sys.argv[1:]]))
