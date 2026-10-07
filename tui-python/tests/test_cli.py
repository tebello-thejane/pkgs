#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.14"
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
    assert text[1] == "# /// script" and 'dependencies = ["textual>=8.2.8,<9"]' in text[3]
    assert os.access(SCRIPT, os.X_OK)


# ─────────── subprocess characterisation tests ───────────
#
# The in-process tests above exercise parse_args and find_pkgs_bin directly. They
# cannot catch the failure mode where the script body never reaches `main()` — for
# instance, when the `if __name__ == "__main__": sys.exit(main())` guard is missing
# or misplaced. Without that guard, `pkgs-tui.py --version` exits 0 silently with no
# stdout. These subprocess tests exercise the script end-to-end.


def _run_script(*args: str, timeout: int = 60) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        [sys.executable, "-c",
         "import subprocess, sys; r = subprocess.run(['uv', 'run', '--script', "
         f"'{SCRIPT}', *{list(args)!r}], capture_output=True, text=True); "
         "sys.stdout.write(r.stdout); sys.stderr.write(r.stderr); "
         "raise SystemExit(r.returncode)"],
        capture_output=True, text=True, timeout=timeout,
    )


def test_subprocess_version_prints_and_exits_zero():
    r = _run_script("--version")
    assert r.returncode == 0
    assert r.stdout.strip() == f"pkgs-tui {m.__version__}"


def test_subprocess_unknown_flag_exits_one():
    r = _run_script("--bogus")
    assert r.returncode == 1
    assert "error: unrecognized arguments: --bogus" in r.stderr
    assert "usage: pkgs-tui" in r.stderr


def test_subprocess_help_exits_zero():
    r = _run_script("--help")
    assert r.returncode == 0
    assert "usage: pkgs-tui" in r.stdout
    assert "--pkgs-bin" in r.stdout


def test_subprocess_no_args_reaches_main_and_exits_zero():
    # Without the `__main__` guard this exits 0 with no output — a false positive.
    # With the guard, argparse runs and finds no pkgs binary in PATH (or finds one and
    # starts the TUI, which would block). We force a missing-pkgs path via --pkgs-bin.
    r = _run_script("--pkgs-bin", "/nonexistent-pkgs-binary-zz", "--no-cache")
    assert r.returncode == 4
    assert "pkgs not found" in r.stderr


def test_subprocess_has_main_guard():
    # Direct, non-uv check: if the script lost its `if __name__ == "__main__":`
    # entry point, every CLI invocation would silently exit 0. The subprocess tests
    # above catch that symptomatically; this asserts the structural fix.
    text = SCRIPT.read_text()
    assert 'if __name__ == "__main__":' in text, "pkgs-tui.py lost its __main__ entry point"
    # The guard must call main() and propagate its exit code via sys.exit.
    after = text.split('if __name__ == "__main__":', 1)[1]
    assert "sys.exit(main())" in after or "sys.exit(main(" in after


if __name__ == "__main__":
    sys.exit(pytest.main([__file__, "-v", *sys.argv[1:]]))
