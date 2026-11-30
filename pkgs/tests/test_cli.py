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


def test_main_routes_bare_invocation_to_the_tui(monkeypatch):
    # Bare `pkgs` and bare `pkgs list` are the TUI's entries (30 November
    # 2026). Only --json/--jsonl, and a named subcommand with its own arguments
    # or QUERY, keep pkgs plumbing: `pkgs --json` and `pkgs list glow` reach the
    # table, while a bare QUERY and a bare list flag are the TUI's.
    self_bin = str(pathlib.Path(pkgs.__file__).resolve())
    called = []

    def fake_exec(args):
        called.append(list(args))
        raise SystemExit(0)  # stand-in: exec never returns

    monkeypatch.setattr(pkgs, "_tui_exec", fake_exec)
    with pytest.raises(SystemExit):
        pkgs.main([])
    assert called == [["--pkgs-bin", self_bin]]
    with pytest.raises(SystemExit):
        pkgs.main(["list"])
    assert len(called) == 2

    seen = {}

    def fake_list(args, ctx):
        seen["q"] = args.query
        seen["json"] = args.json
        return 0

    monkeypatch.setattr(pkgs, "cmd_list", fake_list)
    monkeypatch.setattr(pkgs, "_tui_exec", lambda a: called.append(list(a)))
    assert pkgs.main(["--json"]) == 0 and seen["json"] is True and seen["q"] == []
    assert pkgs.main(["list", "glow"]) == 0 and seen["q"] == ["glow"]
    assert len(called) == 2  # the two hand-offs above; --json and `list glow` ran cmd_list


def test_main_forwards_bare_words_to_the_tui(monkeypatch):
    # The front slot is the TUI's (30 November 2026): any words that are not a
    # subcommand, --json/--jsonl, or --config/--smoke are the TUI's command
    # line, typo'd or not. `pkgs ekph` filters; `pkgs --view recent` selects.
    self_bin = str(pathlib.Path(pkgs.__file__).resolve())
    called = []

    def fake_exec(args):
        called.append(list(args))
        raise SystemExit(0)  # stand-in: exec never returns

    monkeypatch.setattr(pkgs, "_tui_exec", fake_exec)
    for argv, forwarded in ((["ls"], ["ls"]),
                            (["ekph", "--view", "recent"], ["ekph", "--view", "recent"]),
                            (["--config", "/c.toml", "--view", "recent"], ["--view", "recent"]),
                            (["--no-cache", "--ascii"], ["--no-cache", "--ascii"])):
        with pytest.raises(SystemExit):
            pkgs.main(argv)
        assert called[-1] == ["--pkgs-bin", self_bin, *forwarded]
    # a subcommand's own bad arguments still exit 2 through argparse
    monkeypatch.setattr(pkgs, "_tui_exec", lambda a: called.append(list(a)))
    monkeypatch.setattr(pkgs, "cmd_list", lambda a, c: 0)
    with pytest.raises(SystemExit) as ei:
        pkgs.main(["list", "--sort", "zzz"])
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
    # point XDG_CACHE_HOME at a writable but empty dir; --cached must exit 3, not run adapters.
    # The subcommand word is required: bare `--cached` now belongs to the TUI (30 Nov 2026).
    env = {**__import__('os').environ, "XDG_CACHE_HOME": str(tmp_path)}
    cp = subprocess.run([str(SRC), "list", "--cached", "--json"], capture_output=True, text=True, env=env)
    assert cp.returncode == 3, (cp.stdout, cp.stderr)


def test_handoff_argv_passes_this_pkgs_as_pkgs_bin():
    # `pkgs --tui` must leave the TUI driving the pkgs that launched it.
    self_bin = str(pathlib.Path(pkgs.__file__).resolve())
    assert pkgs._handoff_argv([]) == ["--pkgs-bin", self_bin]
    args = ["ekph", "--view", "recent", "--pkgs-bin", "/other/pkgs"]
    assert pkgs._handoff_argv(args) == ["--pkgs-bin", self_bin, *args]


def test_handoff_tui_not_found_exits_1(monkeypatch, capsys):
    monkeypatch.setattr(pkgs.shutil, "which", lambda name: None)
    with pytest.raises(SystemExit) as ei:
        pkgs._tui_exec(["--pkgs-bin", "/x"])
    assert ei.value.code == 1
    assert "pkgs-tui not found on PATH" in capsys.readouterr().err


def test_handoff_execs_tui_with_forwarded_args(monkeypatch):
    seen = {}

    def fake_which(name):
        assert name == "pkgs-tui"
        return str(SRC)  # any path; never really executed

    def fake_execvp(file, argv):
        seen["file"], seen["argv"] = file, argv
        raise SystemExit(0)  # stand-in: exec never returns

    monkeypatch.setattr(pkgs.shutil, "which", fake_which)
    monkeypatch.setattr(pkgs.os, "execvp", fake_execvp)
    with pytest.raises(SystemExit):
        pkgs.main(["--tui", "ekph", "--view", "recent"])
    assert seen["file"] == str(SRC)
    assert seen["argv"] == [str(SRC), "--pkgs-bin", str(pathlib.Path(pkgs.__file__).resolve()),
                            "ekph", "--view", "recent"]


def test_handoff_only_in_global_slot(monkeypatch):
    # `pkgs list --tui` is not a hand-off: list's parser rejects --tui.
    called = []
    monkeypatch.setattr(pkgs, "_tui_exec", lambda a: called.append(a))
    seen = {}

    def fake_list(args, ctx):
        seen["ran"] = True
        return 0

    monkeypatch.setattr(pkgs, "cmd_list", fake_list)
    with pytest.raises(SystemExit) as ei:
        pkgs.main(["list", "--tui"])
    assert ei.value.code == 2 and called == [] and not seen
    # globals before --tui are walked over: hand-off still happens after them;
    # main() stops at the hand-off even if the exec stub returns
    monkeypatch.setattr(pkgs, "_tui_exec", lambda a: called.append(a))
    assert pkgs.main(["--config", "/tmp/c.toml", "--tui"]) == 0
    assert called == [["--pkgs-bin", str(pathlib.Path(pkgs.__file__).resolve())]]


def test_main_reports_a_config_without_a_value(monkeypatch):
    # `pkgs --config` with no value is argparse's error, not the TUI's: the
    # front-slot walk breaks on it so _route_default returns it unchanged
    # (a line holding only globals would otherwise reach list, and a value-less
    # --config used to be forwarded to the TUI, which rejected it with exit 1).
    called = []
    monkeypatch.setattr(pkgs, "_tui_exec", lambda a: called.append(a))
    with pytest.raises(SystemExit) as ei:
        pkgs.main(["--config"])
    assert ei.value.code == 2 and called == []


if __name__ == "__main__":
    sys.exit(pytest.main([__file__, "-v"]))
