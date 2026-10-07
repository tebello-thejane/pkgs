#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.14"
# dependencies = ["pytest", "textual"]
# ///
"""Package/Source parsing, JSONL events and Inventory state transitions (SPEC-tui §4, SPEC-pkgs §6).

Tests are written against the real captured fixtures (12 sources, 499 packages), not the
plan's hand-written 9-package sample. Real packages are referenced by source/name.
"""
from __future__ import annotations

import json
import sys
from datetime import datetime

import pytest

from _load import FIXTURES, load_module

m = load_module()
ENVELOPE = json.loads((FIXTURES / "envelope-full.json").read_text())
JSONL = (FIXTURES / "jsonl-full.txt").read_text().splitlines()
PARSED = [json.loads(l) for l in JSONL if l.strip()]


def find_pkg(name: str, source: str) -> dict:
    for p in ENVELOPE["packages"]:
        if p["name"] == name and p["source"] == source:
            return p
    raise KeyError(f"no {source}/{name} in envelope")


def find_source_line(source_id: str) -> int:
    for i, ev in enumerate(PARSED):
        if ev.get("event") == "source" and ev.get("source", {}).get("id") == source_id:
            return i
    raise KeyError(f"no source event for {source_id}")


def test_package_from_dict_round_trips_fields():
    raw = find_pkg("ekphos", "cargo")
    p = m.Package.from_dict(raw)
    assert p.key == ("cargo", "ekphos")
    assert p.version == "0.50.20" and p.scope == "user" and p.requested is True
    assert p.bins == ("ekphos",)
    assert p.installed_at == datetime.fromisoformat("2026-09-23T10:44:42+02:00")
    assert p.commands["remove"] == "cargo uninstall ekphos"
    assert p.extra["profile"] == "release"


def test_package_tolerates_missing_optional_fields():
    p = m.Package.from_dict({"name": "x", "source": "custom"})
    assert p.version is None and p.path is None and p.bins == () and p.installed_at is None
    assert p.installed_at_basis == "unknown" and p.requested is True and p.commands == {} and p.extra == {}


def test_package_bad_timestamp_becomes_none():
    assert m.Package.from_dict({"name": "x", "source": "s", "installed_at": "yesterday"}).installed_at is None


def test_source_states():
    s = m.Source.from_dict({"id": "snap", "label": "Snap", "available": True, "enabled": True})
    assert s.state() == "pending"
    s.reported = True
    assert s.state() == "done"
    s.error = "boom"
    assert s.state() == "error"
    assert m.Source.from_dict({"id": "pipx", "label": "pipx", "available": False, "enabled": True}).state() == "unavailable"


def test_parse_event_start_and_end():
    assert isinstance(m.parse_event(JSONL[0]), m.StartEvent)
    assert m.parse_event(JSONL[-1]) == m.EndEvent(exit=0)


def test_parse_event_source():
    i = find_source_line("cargo")
    ev = m.parse_event(JSONL[i])
    assert isinstance(ev, m.SourceEvent) and ev.source.id == "cargo" and ev.source.reported is True
    names = [p.name for p in ev.packages]
    assert "ekphos" in names and "just" in names and "tokei" in names


@pytest.mark.parametrize("line", ["this is not json", "[1,2]", '{"event":"start"}', '{"event":"weird"}', '{"event":"end","exit":"x"}'])
def test_parse_event_malformed(line):
    ev = m.parse_event(line)
    assert isinstance(ev, m.MalformedLine) and ev.line == line


def test_inventory_from_cache_then_live_confirms_per_source():
    inv = m.Inventory()
    inv.load_envelope(ENVELOPE)
    assert inv.from_cache is True and len(inv.rows()) > 0
    ekphos = inv.packages[("cargo", "ekphos")]
    assert inv.is_confirmed(ekphos) is False
    inv.apply_start(m.parse_event(JSONL[0]))
    assert inv.is_confirmed(ekphos) is False and len(inv.rows()) > 0
    cargo_i = find_source_line("cargo")
    inv.apply_source(m.parse_event(JSONL[cargo_i]))
    assert inv.is_confirmed(inv.packages[("cargo", "ekphos")]) is True
    snap_i = find_source_line("snap")
    inv.apply_source(m.parse_event(JSONL[snap_i]))
    assert inv.is_confirmed(inv.packages[("snap", "btop")]) is True
    brew_i = find_source_line("brew")
    assert inv.is_confirmed(inv.packages[("brew", "fzf")]) is False  # not yet reported
    inv.finish_live(datetime.fromisoformat("2026-09-23T16:00:00+02:00"))
    assert inv.from_cache is False


def test_inventory_source_event_replaces_that_source_only():
    inv = m.Inventory()
    inv.load_envelope(ENVELOPE)
    cargo_i = find_source_line("cargo")
    ev = m.parse_event(JSONL[cargo_i])
    ev.packages = [m.Package.from_dict({"name": "just", "source": "cargo", "version": "1.58.0"})]
    inv.apply_source(ev)
    assert ("cargo", "ekphos") not in inv.packages and ("cargo", "just") in inv.packages
    assert ("cargo", "tokei") not in inv.packages
    # snap untouched
    assert ("snap", "btop") in inv.packages


def test_inventory_start_drops_sources_no_longer_listed():
    inv = m.Inventory()
    inv.load_envelope(ENVELOPE)
    start = m.parse_event(JSONL[0])
    start.sources = [s for s in start.sources if s.id != "snap"]
    inv.apply_start(start)
    assert "snap" not in inv.sources
    assert all(k[0] != "snap" for k in inv.packages)


def test_inventory_rejects_other_schema():
    inv = m.Inventory()
    with pytest.raises(m.SchemaMismatch) as e:
        inv.load_envelope({**ENVELOPE, "schema": 2})
    assert str(e.value) == "pkgs schema 2, this TUI speaks 1"
    with pytest.raises(m.SchemaMismatch):
        inv.apply_start(m.parse_event((FIXTURES / "start-schema-2.txt").read_text().splitlines()[0]))


if __name__ == "__main__":
    sys.exit(pytest.main([__file__, "-v", *sys.argv[1:]]))
