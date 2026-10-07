#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.14"
# dependencies = ["pytest"]
# ///
"""`pkgs recent`: window filter, ordering, absolute times."""
import pathlib
import sys
from datetime import datetime, timedelta, timezone

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import pytest  # noqa: E402
from _load import pkgs  # noqa: E402

TZ = timezone(timedelta(hours=2))
NOW = datetime(2026, 9, 23, 15, 0, tzinfo=TZ)


def pkg(name, iso):
    return pkgs.Package(name=name, version="1", source="s", scope="user", path=None, bins=[], installed_at=iso,
                        installed_at_basis="unknown" if iso is None else "manager", requested=True, origin=None, commands={}, extra={})


ROWS = [pkg("old", "2026-01-01T00:00:00+02:00"), pkg("today", "2026-09-23T10:44:42+02:00"),
        pkg("week", "2026-09-17T01:29:47+02:00"), pkg("unknown", None), pkg("hour", "2026-09-23T14:30:00+02:00")]


def test_window_and_order():
    got = [p.name for p in pkgs.recent_packages(ROWS, timedelta(days=7), now=NOW)]
    assert got == ["hour", "today", "week"]
    assert [p.name for p in pkgs.recent_packages(ROWS, timedelta(hours=1), now=NOW)] == ["hour"]
    assert "unknown" not in [p.name for p in pkgs.recent_packages(ROWS, timedelta(days=3650), now=NOW)]


def test_absolute_time(monkeypatch):
    # LOCAL_TZ is machine-derived; pin it so the expectation is not
    # environment-coupled (the review ran this at UTC−04:00 and it failed).
    monkeypatch.setattr(pkgs, "LOCAL_TZ", TZ)
    assert pkgs.absolute_time("2026-09-23T10:44:42+02:00") == "23 Sep 10:44"
    assert pkgs.absolute_time(None) == "–"


def test_bad_since_is_usage_error(capsys):
    class A:
        since, source, json, cached, query = "sevendays", None, False, True, []
    rc = pkgs.cmd_recent(A(), pkgs.Context(config=pkgs.Config()))
    assert rc == 1 and "bad duration" in capsys.readouterr().err


if __name__ == "__main__":
    sys.exit(pytest.main([__file__, "-v"]))
