#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.11"
# dependencies = ["pytest"]
# ///
"""`pkgs cmd`, main() routing, exit codes, --smoke."""
import json
import pathlib
import subprocess
import sys

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import pytest  # noqa: E402
from _load import SRC, pkgs  # noqa: E402


def pk(source, name, commands):
    return pkgs.Package(name=name, version="1", source=source, scope="user", path=None, bins=[], installed_at=None,
                        installed_at_basis="unknown", requested=True, origin=None, commands=commands, extra={})


ROWS = [pk("uv", "httpx", {"remove": "uv tool uninstall httpx"}), pk("loose", "httpx", {"remove": "rm -- '/x/httpx'"}),
        pk("snap", "glow", {"remove": "sudo snap remove glow", "info": "snap info glow"})]


def test_find_package():
    assert pkgs.find_package(ROWS, "glow", None).source == "snap"
    assert pkgs.find_package(ROWS, "httpx", "loose").source == "loose"
    with pytest.raises(LookupError):
        pkgs.find_package(ROWS, "nope", None)


def test_cmd_ambiguous_requires_source():
    with pytest.raises(pkgs.AmbiguityError) as ei:
        pkgs.find_package(ROWS, "httpx", None)
    assert "loose" in str(ei.value) and "uv" in str(ei.value)


def test_cmd_cmd_outputs_and_exit_codes(monkeypatch, capsys):
    monkeypatch.setattr(pkgs, "load_inventory", lambda args, ctx: ([], ROWS, 0))
    ctx = pkgs.Context(config=pkgs.Config())
    class A:
        def __init__(self, action, name, source=None, json=False):
            self.action, self.name, self.source, self.json, self.cached = action, name, source, json, True
    assert pkgs.cmd_cmd(A("remove", "glow"), ctx) == 0 and capsys.readouterr().out == "sudo snap remove glow\n"
    assert pkgs.cmd_cmd(A("upgrade", "glow"), ctx) == 1 and "no upgrade command" in capsys.readouterr().err
    assert pkgs.cmd_cmd(A("remove", "httpx"), ctx) == 1 and "--source" in capsys.readouterr().err
    assert pkgs.cmd_cmd(A("remove", "httpx", "uv"), ctx) == 0 and capsys.readouterr().out == "uv tool uninstall httpx\n"
    assert pkgs.cmd_cmd(A("remove", "glow", json=True), ctx) == 0
    assert json.loads(capsys.readouterr().out) == {"name": "glow", "source": "snap", "action": "remove", "command": "sudo snap remove glow"}


def test_main_routes_bare_invocation_to_list(monkeypatch):
    # `pkgs` (no args) and `pkgs --json` both default to `pkgs list`. `pkgs <query>`
    # does NOT — an unknown first argument is an argparse error, not a
    # silently-filtered list. Filter via `pkgs list <query>`.
    seen = {}

    def fake_list(args, ctx):
        seen["q"] = args.query
        seen["json"] = args.json
        return 0

    monkeypatch.setattr(pkgs, "cmd_list", fake_list)
    assert pkgs.main([]) == 0 and seen["q"] == []
    assert pkgs.main(["--json"]) == 0 and seen["json"] is True and seen["q"] == []
    assert pkgs.main(["list", "glow"]) == 0 and seen["q"] == ["glow"]


def test_main_rejects_unknown_subcommand():
    # `pkgs ls` used to be silently treated as `pkgs list ls` (filter substring
    # "ls"). That was a footgun; now argparse exits with code 2 on choice error.
    with pytest.raises(SystemExit) as ei:
        pkgs.main(["ls"])
    assert ei.value.code == 2
    with pytest.raises(SystemExit) as ei:
        pkgs.main(["glow"])
    assert ei.value.code == 2


def test_main_config_error_exits_1(tmp_path, capsys):
    bad = tmp_path / "c.toml"
    bad.write_text("[general]\ndisabled = 3\n")
    assert pkgs.main(["--config", str(bad), "sources"]) == 1
    assert "general.disabled" in capsys.readouterr().err


def test_script_runs_end_to_end(tmp_path):
    cp = subprocess.run([str(SRC), "--version"], capture_output=True, text=True)
    assert cp.returncode == 0 and cp.stdout.strip() == f"pkgs {pkgs.VERSION}"
    # point XDG_CACHE_HOME at a writable but empty dir; --cached must exit 3, not run adapters
    env = {**__import__('os').environ, "XDG_CACHE_HOME": str(tmp_path)}
    cp = subprocess.run([str(SRC), "--cached", "--json"], capture_output=True, text=True, env=env)
    assert cp.returncode == 3, (cp.stdout, cp.stderr)


if __name__ == "__main__":
    sys.exit(pytest.main([__file__, "-v"]))
