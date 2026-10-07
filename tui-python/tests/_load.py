#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.14"
# dependencies = []
# ///
"""Load ../pkgs-tui.py as module `pkgs_tui`. The filename is hyphenated, so importlib."""
from __future__ import annotations

import importlib.util
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent
FIXTURES = ROOT.parent / "tui-fixtures"
FAKE_PKGS = FIXTURES / "bin" / "pkgs"


def load_module():
    if "pkgs_tui" in sys.modules:
        return sys.modules["pkgs_tui"]
    spec = importlib.util.spec_from_file_location("pkgs_tui", ROOT / "pkgs-tui.py")
    assert spec is not None and spec.loader is not None
    mod = importlib.util.module_from_spec(spec)
    sys.modules["pkgs_tui"] = mod
    spec.loader.exec_module(mod)
    return mod
