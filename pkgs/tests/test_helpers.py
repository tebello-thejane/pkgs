#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.14"
# dependencies = ["pytest"]
# ///
"""Table-driven tests for the pure helpers."""
import os
import pathlib
import sys
from datetime import datetime, timedelta, timezone

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import pytest  # noqa: E402
from _load import pkgs  # noqa: E402

NOW = datetime(2026, 9, 23, 15, 0, 0, tzinfo=timezone(timedelta(hours=2)))


@pytest.mark.parametrize("text,expected", [
    ("90m", timedelta(minutes=90)),
    ("24h", timedelta(hours=24)),
    ("7d", timedelta(days=7)),
    ("3w", timedelta(weeks=3)),
    ("1h30m", timedelta(hours=1, minutes=30)),
])
def test_parse_duration(text, expected):
    assert pkgs.parse_duration(text) == expected


@pytest.mark.parametrize("bad", ["", "7", "7x", "d7", "-1h"])
def test_parse_duration_rejects(bad):
    with pytest.raises(ValueError):
        pkgs.parse_duration(bad)


@pytest.mark.parametrize("iso,expected", [
    (None, "–"),
    ("2026-09-23T14:59:40+02:00", "just now"),
    ("2026-09-23T14:20:00+02:00", "40m ago"),
    ("2026-09-23T10:44:42+02:00", "4h ago"),
    ("2026-09-17T01:29:47+02:00", "6d ago"),
    ("2026-07-01T00:00:00+02:00", "12w ago"),
    ("2024-05-30T10:39:00+02:00", "2y ago"),
])
def test_relative_time(iso, expected):
    assert pkgs.relative_time(iso, now=NOW) == expected


def test_iso_from_epoch_has_offset():
    s = pkgs.iso_from_epoch(1758620682.0)
    assert len(s) == len("2026-09-23T10:44:42+02:00")
    assert s[-6] in "+-"


def test_mtime_iso_for_missing_path():
    assert pkgs.mtime_iso("/nonexistent/x") == (None, "unknown")


def test_mtime_iso_for_existing_path(tmp_path):
    p = tmp_path / "f"
    p.write_text("x")
    os.utime(p, (1758620682, 1758620682))
    iso, basis = pkgs.mtime_iso(str(p))
    assert iso == pkgs.iso_from_epoch(1758620682)
    assert basis == f"mtime:{p}"


def test_mtime_iso_uses_lstat_by_default(tmp_path):
    target = tmp_path / "t"
    target.write_text("x")
    link = tmp_path / "l"
    link.symlink_to(target)
    os.utime(target, (1000000000, 1000000000))
    iso, _ = pkgs.mtime_iso(str(link))
    assert iso != pkgs.iso_from_epoch(1000000000)  # link's own mtime, not target's
    iso2, _ = pkgs.mtime_iso(str(link), follow=True)
    assert iso2 == pkgs.iso_from_epoch(1000000000)


@pytest.mark.parametrize("path,expected", [
    ("/home/wsl/.cargo/bin/ekphos", "~/.cargo/bin/ekphos"),
    ("/home/wsl", "~"),
    ("/home/wslx/bin", "/home/wslx/bin"),
    ("/snap/bin/glow", "/snap/bin/glow"),
    (None, "–"),
])
def test_abbrev_home(path, expected):
    assert pkgs.abbrev_home(path, home="/home/wsl") == expected


@pytest.mark.parametrize("text,width,expected", [
    ("abcdef", 10, "abcdef"),
    ("abcdef", 6, "abcdef"),
    ("abcdef", 4, "…def"),
    ("abcdef", 1, "…"),
    ("abcdef", 0, ""),
])
def test_truncate_left(text, width, expected):
    assert pkgs.truncate_left(text, width) == expected


def test_shq_quotes_single_quotes():
    assert pkgs.shq("/a/b") == "'/a/b'"
    assert pkgs.shq("it's") == "'it'\"'\"'s'"


def test_run_returns_stdout_and_raises_adapter_error():
    assert pkgs.run(["echo", "hi"], timeout=5) == "hi\n"
    with pytest.raises(pkgs.AdapterError) as ei:
        pkgs.run(["sh", "-c", "echo boom >&2; exit 3"], timeout=5)
    assert "boom" in str(ei.value)
    with pytest.raises(pkgs.AdapterError):
        pkgs.run(["definitely-not-a-binary-xyz"], timeout=5)
    with pytest.raises(pkgs.AdapterError) as ei:
        pkgs.run(["sleep", "5"], timeout=0.2)
    assert "timed out" in str(ei.value)


def test_first_line():
    assert pkgs.first_line("a\nb\n") == "a"
    assert pkgs.first_line("") == ""


if __name__ == "__main__":
    sys.exit(pytest.main([__file__, "-v"]))
