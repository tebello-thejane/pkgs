#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.11"
# dependencies = ["pytest"]
# ///
"""`pkgs which`: chain resolution and attribution."""
import os
import pathlib
import sys

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import pytest  # noqa: E402
from _load import pkgs  # noqa: E402


def pkg(source, name, path, bins):
    return pkgs.Package(name=name, version="1", source=source, scope="user", path=path, bins=list(bins),
                        installed_at=None, installed_at_basis="unknown", requested=True, origin=None, commands={}, extra={})


def test_symlink_chain(tmp_path):
    real = tmp_path / "real"
    real.write_text("x")
    mid = tmp_path / "mid"
    mid.symlink_to(real)
    top = tmp_path / "top"
    top.symlink_to(mid)
    assert pkgs.symlink_chain(str(top)) == [str(top), str(mid), str(real)]
    assert pkgs.symlink_chain(str(real)) == [str(real)]


def test_symlink_chain_dangling_and_loop(tmp_path):
    d = tmp_path / "dangling"
    d.symlink_to(tmp_path / "gone")
    assert pkgs.symlink_chain(str(d)) == [str(d), str(tmp_path / "gone")]
    a, b = tmp_path / "a", tmp_path / "b"
    a.symlink_to(b)
    b.symlink_to(a)
    chain = pkgs.symlink_chain(str(a))
    assert chain[:2] == [str(a), str(b)] and len(chain) <= 40


def test_which_prefers_path_match():
    ctx = pkgs.Context(config=pkgs.Config(), home="/home/wsl")
    rows = [pkg("uv", "httpx", "/home/wsl/.local/bin/httpx", ["httpx"]),
            pkg("loose", "httpx", "/usr/local/bin/httpx", ["httpx"])]
    r = pkgs.which_one("httpx", rows, ctx, dpkg_lookup=lambda p: None,
                       which=lambda b: "/usr/local/bin/httpx", chain=lambda p: [p])
    assert r["found"] is True and r["package"]["source"] == "loose"
    assert r["attribution"] == "loose"


def test_which_falls_back_to_bins_then_prefix():
    ctx = pkgs.Context(config=pkgs.Config(), home="/home/wsl")
    rows = [pkg("uv", "claude-monitor", None, ["ccm"])]
    r = pkgs.which_one("ccm", rows, ctx, dpkg_lookup=lambda p: None, which=lambda b: "/home/wsl/.local/bin/ccm", chain=lambda p: [p])
    assert r["package"]["name"] == "claude-monitor" and r["attribution"] == "uv"
    r2 = pkgs.which_one("ls", [], ctx, dpkg_lookup=lambda p: "coreutils", which=lambda b: "/usr/bin/ls", chain=lambda p: [p])
    assert r2["package"] is None and r2["attribution"] == "apt:coreutils"
    r3 = pkgs.which_one("glow", [], ctx, dpkg_lookup=lambda p: None, which=lambda b: "/snap/bin/glow", chain=lambda p: [p])
    assert r3["attribution"] == "snap"


def test_which_not_found():
    ctx = pkgs.Context(config=pkgs.Config())
    r = pkgs.which_one("nope", [], ctx, dpkg_lookup=lambda p: None, which=lambda b: None, chain=lambda p: [p])
    assert r == {"bin": "nope", "found": False, "chain": [], "package": None, "attribution": None}


@pytest.mark.parametrize("path,expected", [
    ("/snap/bin/x", "snap"), ("/home/linuxbrew/.linuxbrew/bin/x", "brew"), ("/home/wsl/.cargo/bin/x", "cargo"),
    ("/home/wsl/.local/share/uv/tools/t/bin/x", "uv"), ("/home/wsl/.local/opt/t-v1/bin/x", "webi"),
    ("/var/lib/flatpak/exports/bin/x", "flatpak"), ("/home/wsl/go/bin/x", "go"), ("/home/wsl/.local/bin/x", "loose"),
    ("/usr/bin/x", "apt:foo"),
])
def test_attribute_path(path, expected):
    ctx = pkgs.Context(config=pkgs.Config(), home="/home/wsl", env={"GOPATH": "/home/wsl/go"})
    assert pkgs.attribute_path(path, ctx, dpkg_lookup=lambda p: "foo") == expected


if __name__ == "__main__":
    sys.exit(pytest.main([__file__, "-v"]))
