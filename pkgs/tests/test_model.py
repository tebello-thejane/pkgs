#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.11"
# dependencies = ["pytest"]
# ///
"""Package/Source dataclasses serialise to exactly the §6 field set."""
import sys
import pathlib

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import pytest  # noqa: E402
from _load import pkgs  # noqa: E402

PACKAGE_FIELDS = [
    "name", "version", "source", "scope", "path", "bins", "installed_at",
    "installed_at_basis", "requested", "origin", "commands", "extra",
]
SOURCE_FIELDS = ["id", "label", "available", "enabled", "count", "duration_ms", "error"]


def make_pkg(**over):
    base = dict(
        name="glow", version="2.1.0", source="snap", scope="system",
        path="/snap/bin/glow", bins=["glow"],
        installed_at="2026-09-17T01:29:47+02:00",
        installed_at_basis="mtime:/snap/glow/current", requested=True,
        origin="latest/stable",
        commands={"remove": "sudo snap remove glow", "upgrade": "sudo snap refresh glow", "info": "snap info glow"},
        extra={"rev": "1058"},
    )
    base.update(over)
    return pkgs.Package(**base)


def test_package_to_dict_has_exact_field_order():
    assert list(make_pkg().to_dict().keys()) == PACKAGE_FIELDS


def test_package_key_is_source_then_name():
    assert make_pkg().key() == ("snap", "glow")


def test_source_to_dict_fields_and_defaults():
    s = pkgs.Source(id="snap", label="Snap", available=True, enabled=True)
    d = s.to_dict()
    assert list(d.keys()) == SOURCE_FIELDS
    assert d["count"] == 0 and d["duration_ms"] == 0 and d["error"] is None


def test_constants():
    assert pkgs.SCHEMA == 1
    assert pkgs.VERSION == "0.1.0"


if __name__ == "__main__":
    sys.exit(pytest.main([__file__, "-v"]))
