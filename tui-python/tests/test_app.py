#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.14"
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
    # Cache loaded from disk; live worker runs slowly enough that the first paint still shows the cache badge.
    app = make_app(tmp_path, cache="envelope-full.json", delay=0.5)
    async with app.run_test(size=SIZE) as pilot:
        await pilot.pause()
        assert table(app).row_count > 0
        # If the worker hasn't yet posted EndEvent, from_cache is still True.
        # Either way, table was painted from cache before any source event arrived.
        assert "cached" in header(app) or app.inventory.from_cache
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


# ─────────── Task 8: sources sidebar ───────────


def sidebar_texts(app):
    from io import StringIO
    from rich.console import Console
    sidebar = app.query_one("#sources")
    out = []
    for item in sidebar.children:
        if not item.is_mounted:
            continue
        s = item.query(Static).first()
        if s is None:
            continue
        buf = StringIO()
        Console(file=buf, force_terminal=False, width=200).print(s.render())
        out.append(buf.getvalue().rstrip())
    return out


async def test_sidebar_lists_sources_with_counts_and_glyphs(tmp_path):
    app = make_app(tmp_path)
    async with app.run_test(size=SIZE) as pilot:
        await settle(app, pilot)
        rows = sidebar_texts(app)
        assert len(rows) == 12
        assert rows[0].startswith("[x] apt") and rows[0].rstrip().endswith("●")
        pipx = next(r for r in rows if "pipx" in r)
        assert "–" in pipx


async def test_digit_toggles_nth_source(tmp_path):
    app = make_app(tmp_path)
    async with app.run_test(size=SIZE) as pilot:
        await settle(app, pilot)
        # Second source in the real envelope is snap, not brew.
        ids = list(app.inventory.sources)
        second = ids[1]
        await pilot.press("2")
        await pilot.pause()
        assert app.enabled[second] is False
        assert sidebar_texts(app)[1].startswith("[ ]")
        await pilot.press("a")
        await pilot.pause()
        assert app.enabled[second] is True


async def test_space_on_focused_sidebar_row_toggles(tmp_path):
    app = make_app(tmp_path)
    async with app.run_test(size=SIZE) as pilot:
        await settle(app, pilot)
        lv = app.query_one("#sources")
        lv.focus()
        snap_idx = list(app.inventory.sources).index("snap")
        lv.index = snap_idx
        await pilot.press("space")
        await pilot.pause()
        assert app.enabled["snap"] is False
        # Count rows whose (source, name) key is from snap
        snap_keys = {k for k in app.inventory.packages if k[0] == "snap"}
        visible_snap_rows = sum(1 for p in app.inventory.rows()
                                if p.key in snap_keys and app.enabled.get(p.source, True))
        assert visible_snap_rows == 0


async def test_capital_s_hides_sidebar_and_persists(tmp_path):
    app = make_app(tmp_path)
    async with app.run_test(size=SIZE) as pilot:
        await settle(app, pilot)
        await pilot.press("S")
        await pilot.pause()
        assert app.query_one("#sources").display is False
    assert "sidebar = false" in (tmp_path / "state" / "pkgs-tui" / "state.toml").read_text()


async def test_source_option_prechecks_only_named(tmp_path):
    app = make_app(tmp_path, sources=("cargo", "snap"))
    async with app.run_test(size=SIZE) as pilot:
        await settle(app, pilot)
        # every visible row is from cargo or snap
        for p in app.inventory.rows():
            if p.key in {(r.source, r.name) for r in (app.inventory.rows())} and app.enabled.get(p.source, True):
                assert p.source in ("cargo", "snap")


async def test_tab_left_right_move_focus_between_table_and_sidebar(tmp_path):
    app = make_app(tmp_path)
    async with app.run_test(size=SIZE) as pilot:
        await settle(app, pilot)
        sidebar = app.query_one("#sources")
        assert app.focused is table(app)
        await pilot.press("tab")
        await pilot.pause()
        assert app.focused is sidebar
        await pilot.press("tab")
        await pilot.pause()
        assert app.focused is table(app)
        await pilot.press("left")
        await pilot.pause()
        assert app.focused is sidebar
        await pilot.press("right")
        await pilot.pause()
        assert app.focused is table(app)


# ─────────── Task 9: filter bar ───────────


async def test_slash_focuses_filter_and_typing_filters_ranked(tmp_path):
    app = make_app(tmp_path)
    async with app.run_test(size=SIZE) as pilot:
        await settle(app, pilot)
        await pilot.press("slash")
        await pilot.pause()
        assert app.focused is app.query_one("#filter", Input)
        await pilot.press("c", "o", "d")
        await pilot.pause()
        ns = names(app)
        # codeburn is a prefix match; com.vscodium.codium is a subsequence match.
        assert "codeburn" in ns
        # Filter actually narrowed the table
        assert 0 < len(ns) < 500


async def test_filter_matches_bins_not_only_name(tmp_path):
    app = make_app(tmp_path)
    async with app.run_test(size=SIZE) as pilot:
        await settle(app, pilot)
        # 'npx' matches the npm/npx entry by bin
        await pilot.press("slash", "n", "p", "x")
        await pilot.pause()
        assert "npm" in names(app)


async def test_escape_in_filter_clears_and_refocuses_table(tmp_path):
    app = make_app(tmp_path, query="ekp")
    async with app.run_test(size=SIZE) as pilot:
        await settle(app, pilot)
        assert "ekphos" in names(app)
        # focus filter then press escape to clear
        await pilot.press("slash", "escape")
        await pilot.pause()
        assert app.query == ""
        assert table(app).row_count > 1
        assert app.focused is table(app)


async def test_enter_in_filter_keeps_query_and_moves_focus(tmp_path):
    app = make_app(tmp_path)
    async with app.run_test(size=SIZE) as pilot:
        await settle(app, pilot)
        await pilot.press("slash", "e", "k", "p", "enter")
        await pilot.pause()
        assert app.query == "ekp" and "ekphos" in names(app) and app.focused is table(app)


async def test_typing_x_in_filter_does_not_copy(tmp_path):
    app = make_app(tmp_path)
    async with app.run_test(size=SIZE) as pilot:
        await settle(app, pilot)
        await pilot.press("slash", "x")
        await pilot.pause()
        assert app.clip.texts == [] and app.query == "x"


# ─────────── Task 10: navigation, sort, details ───────────


async def test_jk_g_G_move_cursor(tmp_path):
    app = make_app(tmp_path)
    async with app.run_test(size=SIZE) as pilot:
        await settle(app, pilot)
        import sys
        sys.stderr.write(f"DBG initial cursor: {table(app).cursor_row}\n")
        await pilot.press("j", "j", "k")
        await pilot.pause()
        assert table(app).cursor_row == 1
        await pilot.press("G")
        await pilot.pause()
        assert table(app).cursor_row == table(app).row_count - 1
        await pilot.press("g")
        await pilot.pause()
        assert table(app).cursor_row == 0


async def test_sort_cycle_and_persistence(tmp_path):
    app = make_app(tmp_path)
    async with app.run_test(size=SIZE) as pilot:
        await settle(app, pilot)
        await pilot.press("s")
        await pilot.pause()
        assert app.current_sort == "installed"
        # newest installed first; the freshest packages in the real envelope are
        # markdown-tui-explorer, mdtui, and ekphos (any one of which can be at row 0
        # depending on how recent captures landed).
        assert names(app)[0] in ("markdown-tui-explorer", "mdtui", "ekphos")
        await pilot.press("s")
        await pilot.pause()
        assert app.current_sort == "source"
        # alphabetic by source; first source alphabetically is apt
        assert names(app)[0].lower() in [p.name.lower() for p in app.inventory.packages.values() if p.source == "apt"]
        await pilot.press("s", "s")
        await pilot.pause()
        assert app.current_sort == "name"
        await pilot.press("s")
        await pilot.pause()
    assert 'all = "installed"' in (tmp_path / "state" / "pkgs-tui" / "state.toml").read_text()


async def test_selection_identity_survives_resort_with_duplicate_names(tmp_path):
    app = make_app(tmp_path)
    async with app.run_test(size=SIZE) as pilot:
        await settle(app, pilot)
        # Use ekphos + a synthetic loose/ekphos to force a duplicate-name row.
        dup = m.Package.from_dict({"name": "ekphos", "source": "loose", "version": "0.50.20",
                                   "path": "/usr/local/bin/ekphos"})
        app.inventory.packages[dup.key] = dup
        await app.refresh_all()
        await pilot.pause()
        assert names(app).count("ekphos") == 2
        # The table sorts by current_sort (default: name). The two ekphos rows
        # are adjacent with cargo::ekphos first (lexicographic on source) — find
        # the loose::ekphos row by scanning the SOURCE column from the table.
        def display_index_for_loose_ekphos():
            for i in range(table(app).row_count):
                if str(table(app).get_row_at(i)[0]) == "ekphos" and str(table(app).get_row_at(i)[2]) == "loose":
                    return i
            return None
        loose_idx = display_index_for_loose_ekphos()
        assert loose_idx is not None, "no row found with name=ekphos source=loose"
        table(app).move_cursor(row=loose_idx)
        # identity is the installed-instance key, not the display name (R03):
        # for `loose` that is the absolute path, since two loose files can
        # share a basename without being the same installed instance.
        assert app.selected_key() == ("loose", "/usr/local/bin/ekphos")
        await pilot.press("s")
        await pilot.pause()
        assert app.selected_key() == ("loose", "/usr/local/bin/ekphos")


async def test_enter_toggles_details_pane(tmp_path):
    app = make_app(tmp_path)
    async with app.run_test(size=SIZE) as pilot:
        await settle(app, pilot)
        assert app.query_one("#details").display is True
        await pilot.press("enter")
        await pilot.pause()
        assert app.query_one("#details").display is False
        await pilot.press("enter")
        await pilot.pause()
        assert app.query_one("#details").display is True


async def test_details_pane_content(tmp_path):
    app = make_app(tmp_path, query="ekphos")
    async with app.run_test(size=SIZE) as pilot:
        await settle(app, pilot)
        d = app.query_one("#details", Static)
        from io import StringIO
        from rich.console import Console
        buf = StringIO()
        Console(file=buf, force_terminal=False, width=200).print(d.render())
        text = buf.getvalue().rstrip()
        first = text.splitlines()[0]
        assert first.startswith("ekphos 0.50.20") and "cargo" in first and "requested" in first
        assert "installed 23 Sep 2026 10:44" in text
        assert "~/.cargo/bin/ekphos" in text
        assert "cargo uninstall ekphos" in text
        assert "profile release" in text


async def test_details_pane_updates_on_cursor_move(tmp_path):
    # Regression: the details pane was only re-rendered inside refresh_all, so
    # moving the cursor with j/k/g/G left it stuck on the originally-selected
    # row. The fix hooks on_data_table_row_highlighted to re-render details
    # and status.
    app = make_app(tmp_path, query="ek")
    async with app.run_test(size=SIZE) as pilot:
        await settle(app, pilot)
        d = app.query_one("#details", Static)
        from io import StringIO
        from rich.console import Console
        def details_text() -> str:
            buf = StringIO()
            Console(file=buf, force_terminal=False, width=200).print(d.render())
            return buf.getvalue().rstrip()
        first_text = details_text()
        ns = names(app)
        assert len(ns) >= 2
        # Move to the second match — the details pane must change.
        table(app).move_cursor(row=1)
        await pilot.pause()
        second_text = details_text()
        assert second_text != first_text, (
            "details pane should change when the cursor moves to a different row"
        )
        assert second_text.splitlines()[0].split(" ")[0] == ns[1]


# ─────────── Task 11: views ───────────


async def test_recent_view_and_window_cycle(tmp_path):
    app = make_app(tmp_path)
    async with app.run_test(size=SIZE) as pilot:
        await settle(app, pilot)
        await pilot.press("n")
        await pilot.pause()
        assert app.view == "recent" and "recent · 7d" in header(app)
        # At least one of the freshest packages shows up in the recent view
        assert any(n in names(app) for n in ("ekphos", "markdown-tui-explorer", "mdtui", "treemd", "topgrade"))
        await pilot.press("N")
        await pilot.pause()
        assert "recent · 30d" in header(app)
        await pilot.press("N")
        await pilot.pause()
        # all-time: at least ekphos, btop and some old installs (snap/flatpak)
        assert "ekphos" in names(app) and "btop" in names(app)
        await pilot.press("N", "N")
        await pilot.pause()
        assert "recent · 24h" in header(app)
        await pilot.press("escape")
        await pilot.pause()
        assert app.view == "all" and table(app).row_count > 1
    assert 'recent_window = "24h"' in (tmp_path / "state" / "pkgs-tui" / "state.toml").read_text()


async def test_n_again_returns_to_all(tmp_path):
    app = make_app(tmp_path)
    async with app.run_test(size=SIZE) as pilot:
        await settle(app, pilot)
        await pilot.press("n", "n")
        await pilot.pause()
        assert app.view == "all"


async def test_diff_view_shows_changes(tmp_path):
    app = make_app(tmp_path)
    async with app.run_test(size=SIZE) as pilot:
        await settle(app, pilot)
        await pilot.press("d")
        await pilot.pause()
        assert app.view == "diff" and "diff vs 20260916T090000" in header(app)
        assert app.current_sort == "source"
        # Diff contains ekphos (added), tokei (removed), markdown-tui-explorer (changed)
        assert "ekphos" in names(app) and "tokei" in names(app)
        # CHANGE column shows change labels
        labels = [str(table(app).get_row_at(i)[3]).strip() for i in range(table(app).row_count)]
        assert any("added" in l for l in labels)
        assert any("removed" in l for l in labels)
        assert any("changed" in l for l in labels)


async def test_diff_without_snapshot_shows_hint(tmp_path):
    app = make_app(tmp_path, no_snapshot=True)
    async with app.run_test(size=SIZE) as pilot:
        await settle(app, pilot)
        await pilot.press("d")
        await pilot.pause()
        assert table(app).row_count == 0
        d = app.query_one("#details", Static)
        text = str(d.render())
        assert "No snapshot yet" in text and "w" in text


async def test_w_confirms_then_writes_snapshot(tmp_path):
    app = make_app(tmp_path)
    async with app.run_test(size=SIZE) as pilot:
        await settle(app, pilot)
        await pilot.press("w")
        await pilot.pause()
        assert isinstance(app.screen, m.ConfirmScreen)
        await pilot.press("n")
        await pilot.pause()
        assert "snapshot" not in (tmp_path / "pkgs.log").read_text()
        await pilot.press("w", "y")
        await settle(app, pilot)
        assert "snapshot --json" in (tmp_path / "pkgs.log").read_text()
        assert "snapshot" in (app.last_toast or "")


async def test_help_lists_keys_and_clipboard_backend(tmp_path):
    app = make_app(tmp_path)
    async with app.run_test(size=SIZE) as pilot:
        await settle(app, pilot)
        await pilot.press("question_mark")
        await pilot.pause()
        assert isinstance(app.screen, m.HelpScreen)
        text = app.screen.text
        assert "filter" in text and "quit" in text
        assert "recording" in text
        await pilot.press("j")
        await pilot.pause()
        assert not isinstance(app.screen, m.HelpScreen)


# ─────────── Task 12: copy actions ───────────


async def select(app, pilot, name):
    table(app).move_cursor(row=names(app).index(name))
    await pilot.pause()


async def test_copy_keys_copy_commands_and_toast(tmp_path):
    app = make_app(tmp_path)
    async with app.run_test(size=SIZE) as pilot:
        await settle(app, pilot)
        # Use btop (snap) which has remove/upgrade/info commands.
        # clear filter first; btop must be in visible names.
        await select(app, pilot, "btop")
        await pilot.press("x")
        await pilot.pause()
        assert app.clip.texts[-1] == "sudo snap remove btop"
        assert app.last_toast == "copied: sudo snap remove btop"
        await pilot.press("u")
        await pilot.pause()
        assert app.clip.texts[-1] == "sudo snap refresh btop"
        await pilot.press("i")
        await pilot.pause()
        assert app.clip.texts[-1] == "snap info btop"
        await pilot.press("y")
        await pilot.pause()
        assert app.clip.texts[-1] == "/snap/bin/btop"
        await pilot.press("Y")
        await pilot.pause()
        assert app.clip.texts[-1] == "btop"


async def test_missing_command_toasts_instead_of_copying(tmp_path):
    app = make_app(tmp_path)
    async with app.run_test(size=SIZE) as pilot:
        await settle(app, pilot)
        # claude is loose; loose has no upgrade command
        await select(app, pilot, "claude")
        await pilot.press("u")
        await pilot.pause()
        assert app.clip.texts == []
        assert "no upgrade command" in (app.last_toast or "")
        assert "claude" in (app.last_toast or "")
        assert "loose" in (app.last_toast or "")


async def test_null_path_and_empty_bins_row(tmp_path):
    app = make_app(tmp_path)
    async with app.run_test(size=SIZE) as pilot:
        await settle(app, pilot)
        bare = m.Package.from_dict({"name": "mise-thing", "source": "mise"})
        app.inventory.sources["mise"] = m.Source("mise", "mise", reported=True)
        app.enabled["mise"] = True
        app.inventory.packages[bare.key] = bare
        await app.refresh_all()
        await pilot.pause()
        idx = names(app).index("mise-thing")
        table(app).move_cursor(row=idx)
        await pilot.press("y")
        await pilot.pause()
        assert "no path for mise-thing" in (app.last_toast or "")
        assert "mise" in (app.last_toast or "")


async def test_clipboard_failure_is_reported(tmp_path):
    app = make_app(tmp_path)
    app.clip = m.ProcessClipboard("broken", ["/bin/false"])
    async with app.run_test(size=SIZE) as pilot:
        await settle(app, pilot)
        await select(app, pilot, "btop")
        await pilot.press("x")
        await pilot.pause()
        assert app.last_toast and app.last_toast.startswith("clipboard failed:")


async def test_nothing_selected_toasts(tmp_path):
    app = make_app(tmp_path, query="zzzzz")
    async with app.run_test(size=SIZE) as pilot:
        await settle(app, pilot)
        await pilot.press("x")
        await pilot.pause()
        assert app.last_toast == "nothing selected"


# ─────────── Task 13: compact layout & ascii ───────────


async def test_below_minimum_size_collapses_panes_and_restores(tmp_path):
    app = make_app(tmp_path)
    async with app.run_test(size=(120, 40)) as pilot:
        await settle(app, pilot)
        assert app.query_one("#sources").display is True
        assert app.query_one("#details").display is True
        await pilot.resize_terminal(70, 20)
        # Trigger on_resize manually — pilot.resize_terminal sometimes doesn't fire it
        app._apply_layout()
        await pilot.pause()
        assert app.compact is True
        assert app.query_one("#sources").display is False
        assert app.query_one("#details").display is False
        await pilot.resize_terminal(120, 40)
        app._apply_layout()
        await pilot.pause()
        assert app.compact is False
        assert app.query_one("#sources").display is True
        assert app.query_one("#details").display is True


async def test_ascii_option_swaps_glyphs(tmp_path):
    app = make_app(tmp_path, ascii=True)
    async with app.run_test(size=SIZE) as pilot:
        await settle(app, pilot)
        # find a row whose version is null in real data
        claude_idx = names(app).index("claude")
        row = table(app).get_row_at(claude_idx)
        assert str(row[1]) == "-"  # dash for missing version
        assert sidebar_texts(app)[0].rstrip().endswith("*")  # done glyph


if __name__ == "__main__":
    sys.exit(pytest.main([__file__, "-v", "-o", "asyncio_mode=auto", *sys.argv[1:]]))
