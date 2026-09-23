#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.11"
# dependencies = ["pytest", "textual"]
# ///
"""state.toml round-trip; missing or corrupt files are ignored (SPEC-tui §7)."""
from __future__ import annotations

import sys

import pytest

from _load import load_module

m = load_module()


def test_defaults():
    s = m.UiState()
    assert s.sort == {"all": "name", "recent": "installed", "diff": "source"}
    assert s.sidebar is True and s.recent_window == "7d"


def test_state_path():
    assert m.state_path({"XDG_STATE_HOME": "/st"}) == m.Path("/st/pkgs-tui/state.toml")
    assert m.state_path({"HOME": "/home/wsl"}) == m.Path("/home/wsl/.local/state/pkgs-tui/state.toml")


def test_round_trip(tmp_path):
    p = tmp_path / "deep" / "state.toml"
    s = m.UiState(sort={"all": "source", "recent": "installed", "diff": "version"}, sidebar=False, recent_window="24h")
    m.save_state(p, s)
    assert m.load_state(p) == s
    text = p.read_text()
    assert "sidebar = false" in text and 'recent_window = "24h"' in text and "[sort]" in text


def test_missing_or_corrupt_gives_defaults(tmp_path):
    assert m.load_state(tmp_path / "none.toml") == m.UiState()
    bad = tmp_path / "bad.toml"
    bad.write_text("this = [is not\n")
    assert m.load_state(bad) == m.UiState()
    odd = tmp_path / "odd.toml"
    odd.write_text('sidebar = "yes"\nrecent_window = "fortnight"\n[sort]\nall = "colour"\n')
    s = m.load_state(odd)
    assert s.sidebar is True and s.recent_window == "7d" and s.sort["all"] == "name"


if __name__ == "__main__":
    sys.exit(pytest.main([__file__, "-v", *sys.argv[1:]]))
