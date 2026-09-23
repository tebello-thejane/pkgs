#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.11"
# dependencies = ["pytest"]
# ///
"""Load ../pkgs.py by path so tests can `from _load import pkgs`.

pkgs.py is a single-file PEP 723 script, not a package; importlib by path is
how the sibling project cc-picker does the same thing.
"""
from __future__ import annotations

import importlib.util
import pathlib
import sys

SRC = pathlib.Path(__file__).resolve().parents[1] / "pkgs.py"
FIXTURES = pathlib.Path(__file__).resolve().parent / "fixtures"

_spec = importlib.util.spec_from_file_location("pkgs", SRC)
assert _spec and _spec.loader
pkgs = importlib.util.module_from_spec(_spec)
sys.modules["pkgs"] = pkgs
_spec.loader.exec_module(pkgs)


def fixture(*parts: str) -> str:
    """Read a fixture file as text."""
    return (FIXTURES.joinpath(*parts)).read_text(encoding="utf-8")
