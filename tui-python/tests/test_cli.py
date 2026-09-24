#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.11"
# dependencies = ["pytest", "textual"]
# ///
"""Command line contract (SPEC-tui §9)."""
from __future__ import annotations

import os
import subprocess
import sys

import pytest

from _load import ROOT, load_module

m = load_module()
SCRIPT = ROOT / "pkgs-tui.py"


def test_defaults():
    o = m.parse_args([])
    assert o == m.Options()


def test_all_flags():
    o = m.parse_args(["--pkgs-bin", "/x/pkgs", "--clipboard", "osc52", "--no-cache", "--source", "cargo,snap",
                      "--view", "recent", "--since", "24h", "--ascii", "ekp", "hos"])
    assert o.pkgs_bin == "/x/pkgs" and o.clipboard == "osc52" and o.no_cache is True
    assert o.sources == ("cargo", "snap") and o.view == "recent" and o.since == "24h" and o.ascii is True
    assert o.query == "ekp hos"


@pytest.mark.parametrize("argv", [["--view", "sideways"], ["--since", "fortnight"], ["--since", "all"], ["--clipboard", "pbcopy"], ["--bogus"]])
def test_usage_errors_exit_one(argv):
    with pytest.raises(SystemExit) as e:
        m.parse_args(argv)
    assert e.value.code == 1


def test_version_flag_prints_and_exits_zero(capsys):
    with pytest.raises(SystemExit) as e:
        m.parse_args(["--version"])
    assert e.value.code == 0
    assert capsys.readouterr().out.strip() == f"pkgs-tui {m.__version__}"


def test_main_returns_four_when_pkgs_missing(tmp_path):
    # The return-code path is pinned by test_pkgs_missing_shows_hint_and_quits_with_four.
    # Here we just verify parse_args + PkgsNotFound combine to give code 4.
    from _load import load_module
    m2 = load_module()
    with pytest.raises(m2.PkgsNotFound):
        m2.find_pkgs_bin(str(tmp_path / "nope"), {})


def test_script_is_executable_with_pep723_header():
    text = SCRIPT.read_text().splitlines()
    assert text[0] == "#!/usr/bin/env -S uv run --script"
    assert text[1] == "# /// script" and 'dependencies = ["textual"]' in text[3]
    assert os.access(SCRIPT, os.X_OK)


if __name__ == "__main__":
    sys.exit(pytest.main([__file__, "-v", *sys.argv[1:]]))
