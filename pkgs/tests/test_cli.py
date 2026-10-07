#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.14"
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


def test_every_option_and_argument_has_help():
    # The help text is the user's only manual at a shell prompt: no bare flags.
    parser = pkgs.build_parser()
    subs = next(a for a in parser._actions if isinstance(a, pkgs.argparse._SubParsersAction))  # noqa: SLF001
    missing = [f"pkgs {name} {a.option_strings or a.dest}"
               for name, sp in [("", parser), *subs.choices.items()]
               for a in sp._actions  # noqa: SLF001
               if not isinstance(a, (pkgs.argparse._HelpAction, pkgs.argparse._SubParsersAction))  # noqa: SLF001
               and not a.help]
    assert missing == []
    assert all(sp.description for sp in subs.choices.values())


def test_top_level_help_documents_formats_ids_exit_codes_files():
    text = pkgs.build_parser().format_help()
    for needle in ("--json", "--jsonl", "exit codes:", "config.toml", "last.json", "snapshots",
                   "never installs, removes or upgrades"):
        assert needle in text, needle
    for cls in pkgs.ADAPTERS:
        assert cls.id in text


def test_help_fits_80_columns(capsys):
    parser = pkgs.build_parser()
    subs = next(a for a in parser._actions if isinstance(a, pkgs.argparse._SubParsersAction))  # noqa: SLF001
    for sp in [parser, *subs.choices.values()]:
        assert all(len(ln) <= 79 for ln in sp.format_help().splitlines()), sp.prog


def test_main_routes_global_options_then_default_list(monkeypatch, tmp_path):
    # R18 regression: `pkgs --config FILE` alone used to reach cmd_list without
    # list's arguments (AttributeError); `--config FILE --json` was rejected.
    cfg = tmp_path / "c.toml"
    cfg.write_text("")
    seen = {}

    def fake_list(args, ctx):
        seen.update(json=args.json, query=args.query)
        return 0

    monkeypatch.setattr(pkgs, "cmd_list", fake_list)
    assert pkgs.main(["--config", str(cfg)]) == 0 and seen == {"json": False, "query": []}
    assert pkgs.main(["--config", str(cfg), "--json"]) == 0 and seen["json"] is True
    assert pkgs.main([f"--config={cfg}", "--json"]) == 0 and seen["json"] is True


@pytest.mark.parametrize("argv", [
    ["list", "--json", "--jsonl"],        # mutually exclusive
    ["list", "--jsonl", "glow"],          # --jsonl streams the whole run
    ["list", "--jsonl", "--source", "apt"],
    ["list", "--jsonl", "--sort", "name"],
    ["list", "--jsonl", "--cached"],
    ["which", "--source", "apt", "ls"],   # --source was accepted and ignored
    ["snapshot", "--source", "apt"],
])
def test_rejected_combinations_exit_2(argv, capsys):
    with pytest.raises(SystemExit) as ei:
        pkgs.main(argv)
    assert ei.value.code == 2


def test_sources_honours_source_filter(monkeypatch, capsys):
    srcs = [pkgs.Source("apt", "APT", True, True, 3, 10), pkgs.Source("snap", "Snap", True, True, 2, 5)]
    monkeypatch.setattr(pkgs, "load_inventory", lambda args, ctx: (srcs, [], 0))
    ctx = pkgs.Context(config=pkgs.Config())
    class A:
        json, cached, source = True, True, ["snap"]
    assert pkgs.cmd_sources(A(), ctx) == 0
    assert [s["id"] for s in json.loads(capsys.readouterr().out)] == ["snap"]
    A.json, A.source = False, ["nothing-matches"]
    assert pkgs.cmd_sources(A(), ctx) == 0  # empty table, no crash
    assert capsys.readouterr().out.startswith("ID")


def test_script_runs_end_to_end(tmp_path):
    cp = subprocess.run([str(SRC), "--version"], capture_output=True, text=True)
    assert cp.returncode == 0 and cp.stdout.strip() == f"pkgs {pkgs.VERSION}"
    # point XDG_CACHE_HOME at a writable but empty dir; --cached must exit 3, not run adapters
    env = {**__import__('os').environ, "XDG_CACHE_HOME": str(tmp_path)}
    cp = subprocess.run([str(SRC), "--cached", "--json"], capture_output=True, text=True, env=env)
    assert cp.returncode == 3, (cp.stdout, cp.stderr)


if __name__ == "__main__":
    sys.exit(pytest.main([__file__, "-v"]))
