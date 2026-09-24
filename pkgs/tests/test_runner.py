#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.11"
# dependencies = ["pytest"]
# ///
"""Runner: concurrency, error isolation, loose-last ordering, claimed set."""
import os
import pathlib
import sys
import time

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import pytest  # noqa: E402
from _load import pkgs  # noqa: E402


def pkg(source, name, path=None, bins=()):
    return pkgs.Package(name=name, version="1", source=source, scope="user", path=path,
                        bins=list(bins), installed_at=None, installed_at_basis="unknown",
                        requested=True, origin=None, commands={}, extra={})


class Good(pkgs.Adapter):
    id, label = "good", "Good"
    def available(self): return True
    def collect(self): time.sleep(0.2); return {"n": 2}
    def parse(self, raw): return [pkg("good", "b", "/x/bin/b", ["b"]), pkg("good", "a", "/x/bin/a", ["a"])]


class Slow(pkgs.Adapter):
    id, label = "slow", "Slow"
    def available(self): return True
    def collect(self): time.sleep(0.2); return {}
    def parse(self, raw): return [pkg("slow", "z")]


class Broken(pkgs.Adapter):
    id, label = "broken", "Broken"
    def available(self): return True
    def collect(self): raise pkgs.AdapterError("manager exploded")
    def parse(self, raw): return []


class Crashy(pkgs.Adapter):
    id, label = "crashy", "Crashy"
    def available(self): return True
    def collect(self): return {"x": None}
    def parse(self, raw): return raw["x"]["y"]  # TypeError


class Absent(pkgs.Adapter):
    id, label = "absent", "Absent"
    def available(self): return False
    def collect(self): raise AssertionError("must not be called")
    def parse(self, raw): return []


class FakeLoose(pkgs.Adapter):
    id, label = "loose", "Loose"
    def available(self): return True
    def collect(self): return {"claimed": sorted(self.ctx.claimed)}
    def parse(self, raw): return [pkg("loose", "claimed:" + ",".join(raw["claimed"]))]


def ctx():
    return pkgs.Context(config=pkgs.Config())


def test_runs_concurrently_and_sorts():
    c = ctx()
    t0 = time.perf_counter()
    sources, packages = pkgs.run_adapters([Good(c), Slow(c)], c)
    assert time.perf_counter() - t0 < 0.35  # both 0.2 s sleeps overlapped
    assert [p.key() for p in packages] == [("good", "a"), ("good", "b"), ("slow", "z")]
    assert [s.id for s in sources] == ["good", "slow"]
    assert sources[0].count == 2 and sources[0].duration_ms >= 200 and sources[0].error is None


def test_errors_are_isolated():
    c = ctx()
    sources, packages = pkgs.run_adapters([Broken(c), Good(c), Crashy(c)], c)
    by = {s.id: s for s in sources}
    assert by["broken"].error == "manager exploded" and by["broken"].count == 0
    assert "TypeError" in by["crashy"].error
    assert by["good"].count == 2
    assert len(packages) == 2


def test_unavailable_is_not_an_error():
    c = ctx()
    sources, packages = pkgs.run_adapters([Absent(c)], c)
    assert sources[0].available is False and sources[0].error is None and packages == []


def test_loose_runs_last_with_claimed_paths(tmp_path):
    c = ctx()
    for b in ("a", "b"):
        f = tmp_path / b
        f.write_text("#!/bin/sh\n")

    class Owned(pkgs.Adapter):
        id, label = "owned", "Owned"
        def available(self): return True
        def collect(self): return {}
        def parse(self, raw): return [pkg("owned", "a", str(tmp_path / "a"), ["a"]),
                                      pkg("owned", "b", str(tmp_path / "b"), ["b"])]

    order = []
    def on_source(src, pk): order.append(src.id)
    sources, packages = pkgs.run_adapters([FakeLoose(c), Owned(c)], c, on_source=on_source)
    assert order[-1] == "loose"
    loose = [p for p in packages if p.source == "loose"][0]
    # the exact exposed paths of the owning packages
    assert loose.name == "claimed:" + ",".join(sorted({str(tmp_path / "a"), str(tmp_path / "b")}))


def test_claiming_follows_exposed_paths_not_basenames(tmp_path):
    # R02 regression: an apt package exposing <usrbin>/tool must not suppress
    # an unrelated loose file <localbin>/tool that merely shares the basename.
    c = ctx()
    usr_bin, loc_bin = tmp_path / "usrbin", tmp_path / "localbin"
    usr_bin.mkdir(); loc_bin.mkdir()
    (usr_bin / "tool").write_text("#!/bin/sh\n")
    (loc_bin / "tool").write_text("#!/bin/sh\n")

    class AptTool(pkgs.Adapter):
        id, label = "apt", "APT"
        def available(self): return True
        def collect(self): return {}
        def parse(self, raw): return [pkg("apt", "tool", str(usr_bin / "tool"), ["tool"])]

    c.config.loose_dirs = [str(loc_bin)]
    sources, packages = pkgs.run_adapters([AptTool(c), FakeLoose(c)], c)
    claimed = [p for p in packages if p.source == "loose"][0].name
    assert str(usr_bin / "tool") in claimed
    assert str(loc_bin / "tool") not in claimed


def test_disabled_adapter_reported_not_run():
    c = pkgs.Context(config=pkgs.Config(disabled=["good"]))
    sources, packages = pkgs.run_adapters([Good(c)], c)
    assert sources[0].enabled is False and packages == []


def test_build_adapters_respects_disabled_and_registry():
    c = pkgs.Context(config=pkgs.Config(disabled=["snap"]))
    ids = [a.id for a in pkgs.build_adapters(c)]
    assert "snap" not in ids or not [a for a in pkgs.build_adapters(c) if a.id == "snap"][0].enabled


def test_build_adapters_adds_declared_and_replaces_builtin():
    cfg = pkgs.Config(sources={
        "mise": {"label": "mise", "list": "mise ls --json", "format": "json", "items": ".", "name": "$key", "version": "0.version", "scope": "user"},
        "snap": {"label": "my snap", "list": "snap list", "format": "lines", "regex": r"^(?P<name>\S+)\s+(?P<version>\S+)", "scope": "system"},
    })
    ads = pkgs.build_adapters(pkgs.Context(config=cfg))
    ids = [a.id for a in ads]
    assert ids.count("snap") == 1 and isinstance([a for a in ads if a.id == "snap"][0], pkgs.DeclarativeAdapter)
    assert "mise" in ids and ids[-1] == "loose"


if __name__ == "__main__":
    sys.exit(pytest.main([__file__, "-v"]))
