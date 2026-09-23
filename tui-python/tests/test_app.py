#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.11"
# dependencies = ["pytest", "pytest-asyncio", "textual"]
# ///
"""Headless app tests via App.run_test() and the fake pkgs (SPEC-tui §4–§9).

Tests reference real packages from envelope-full.json. Specifically:
- snap/btop, brew/fzf, cargo/ekphos exist in the real envelope
- pipx is unavailable (available=false) in the real envelope
- snap/fzf, snap/glow do NOT exist (don't hard-code)
"""
from __future__ import annotations

import json
import os
import shutil
import sys
from datetime import datetime

import pytest
from textual.widgets import DataTable, Input, Static

from _load import FAKE_PKGS, FIXTURES, load_module

m = load_module()
NOW = datetime.fromisoformat("2026-09-23T16:00:00+02:00")
SIZE = (120, 40)


def make_app(tmp_path, fixture="jsonl-full.txt", cache=None, runner=True, fail=None, no_snapshot=False, delay=None, **opts):
    env = {
        "HOME": "/home/wsl",
        "PATH": os.environ["PATH"],
        "XDG_CACHE_HOME": str(tmp_path / "cache"),
        "XDG_STATE_HOME": str(tmp_path / "state"),
        "PKGS_FAKE_FIXTURE": fixture,
        "PKGS_FAKE_LOG": str(tmp_path / "pkgs.log"),
    }
    if fail:
        env["PKGS_FAKE_FAIL"] = str(fail)
    if no_snapshot:
        env["PKGS_FAKE_NO_SNAPSHOT"] = "1"
    if delay:
        env["PKGS_FAKE_DELAY"] = str(delay)
    if cache:
        p = tmp_path / "cache" / "pkgs" / "last.json"
        p.parent.mkdir(parents=True)
        shutil.copy(FIXTURES / cache, p)
    r = m.PkgsRunner(str(FAKE_PKGS), env=env) if runner else None
    return m.PkgsTuiApp(runner=r, clipboard=m.RecordingClipboard(), options=m.Options(**opts), env=env,
                        now=lambda: NOW, not_found_hint=None if runner else "pkgs")


async def settle(app, pilot):
    await app.workers.wait_for_complete()
    await pilot.pause()
    await pilot.pause()


def table(app):
    return app.query_one("#table", DataTable)


def header(app):
    s = app.query_one("#header", Static)
    try:
        from rich.console import Console
        from io import StringIO
        buf = StringIO()
        Console(file=buf, force_terminal=False, width=200).print(s.render())
        return buf.getvalue().rstrip()
    except Exception:
        return str(s.render())


def names(app):
    return [str(table(app).get_row_at(i)[0]) for i in range(table(app).row_count)]


async def test_cold_start_without_cache_fills_from_live(tmp_path):
    app = make_app(tmp_path)
    async with app.run_test(size=SIZE) as pilot:
        await settle(app, pilot)
        assert table(app).row_count > 0
        assert "cached" not in header(app)
        assert f"{table(app).row_count} pkgs" in header(app)
        assert names(app) == sorted(names(app), key=str.lower)


async def test_cache_first_then_live_confirms(tmp_path):
    app = make_app(tmp_path, cache="envelope-full.json", delay=0.05)
    async with app.run_test(size=SIZE) as pilot:
        await pilot.pause()
        assert table(app).row_count > 0
        assert "cached" in header(app)
        await settle(app, pilot)
        assert "cached" not in header(app)
        assert all(app.inventory.is_confirmed(p) for p in app.inventory.rows())


async def test_no_cache_flag_skips_cache(tmp_path):
    app = make_app(tmp_path, cache="envelope-full.json", no_cache=True)
    async with app.run_test(size=SIZE) as pilot:
        await pilot.pause()
        assert app.inventory.from_cache is False
        await settle(app, pilot)
        assert table(app).row_count > 0


async def test_adapter_error_marks_source_error_and_keeps_rest(tmp_path):
    app = make_app(tmp_path, fixture="jsonl-adapter-error.txt")
    async with app.run_test(size=SIZE) as pilot:
        await settle(app, pilot)
        assert app.inventory.sources["snap"].state() == "error"
        assert table(app).row_count > 0
        assert app.last_toast is None


async def test_process_failure_keeps_cache_and_toasts(tmp_path):
    app = make_app(tmp_path, cache="envelope-full.json", fail=9)
    async with app.run_test(size=SIZE) as pilot:
        await settle(app, pilot)
        assert table(app).row_count > 0
        assert app.last_toast == "pkgs failed: fake failure"


async def test_malformed_line_toasts_and_keeps_rows(tmp_path):
    app = make_app(tmp_path, fixture="jsonl-malformed.txt")
    async with app.run_test(size=SIZE) as pilot:
        await settle(app, pilot)
        assert app.last_toast == "pkgs failed: malformed output line"


async def test_schema_mismatch_loads_nothing(tmp_path):
    app = make_app(tmp_path, fixture="start-schema-2.txt")
    async with app.run_test(size=SIZE) as pilot:
        await settle(app, pilot)
        assert "pkgs schema 2, this TUI speaks 1" in header(app)
        assert table(app).row_count == 0


async def test_pkgs_missing_shows_hint_and_quits_with_four(tmp_path):
    app = make_app(tmp_path, runner=False)
    async with app.run_test(size=SIZE) as pilot:
        text = str(app.query_one("#notfound", Static).render())
        assert "pkgs not found on PATH" in text
        assert "ln -s ~/dev/personal/pkgs/pkgs/pkgs.py ~/.local/bin/pkgs" in text
        assert "--pkgs-bin" in text
        await pilot.press("q")
        await pilot.pause()
    assert app.return_code == 4


async def test_refresh_keeps_selection(tmp_path):
    app = make_app(tmp_path)
    async with app.run_test(size=SIZE) as pilot:
        await settle(app, pilot)
        table(app).move_cursor(row=3)
        key = app.selected_key()
        await pilot.press("r")
        await settle(app, pilot)
        assert app.selected_key() == key
        assert (tmp_path / "pkgs.log").read_text().count("--jsonl") == 2


if __name__ == "__main__":
    sys.exit(pytest.main([__file__, "-v", "-o", "asyncio_mode=auto", *sys.argv[1:]]))
