#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.11"
# dependencies = ["pytest"]
# ///
"""~/.config/pkgs/config.toml parsing and validation (§7)."""
import pathlib
import sys

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import pytest  # noqa: E402
from _load import pkgs  # noqa: E402


def test_missing_file_gives_defaults(tmp_path):
    cfg = pkgs.load_config(tmp_path / "nope.toml")
    assert cfg.disabled == []
    assert cfg.loose_dirs == pkgs.DEFAULT_LOOSE_DIRS
    assert cfg.adapter_timeout_s == 15
    assert cfg.sources == {}


def test_full_config(tmp_path):
    p = tmp_path / "config.toml"
    p.write_text('''
[general]
disabled = ["flatpak"]
loose_dirs = ["~/.local/bin"]
adapter_timeout_s = 3

[sources.mise]
label = "mise"
requires = "mise"
scope = "user"
list = "mise ls --json"
format = "json"
items = "."
name = "$key"
version = "0.version"
remove = "mise uninstall {name}"
''')
    cfg = pkgs.load_config(p)
    assert cfg.disabled == ["flatpak"]
    assert cfg.loose_dirs == ["~/.local/bin"]
    assert cfg.adapter_timeout_s == 3
    assert cfg.sources["mise"]["list"] == "mise ls --json"


@pytest.mark.parametrize("body,needle", [
    ('[general]\ndisabled = "flatpak"\n', "general.disabled"),
    ('[general]\nadapter_timeout_s = "x"\n', "general.adapter_timeout_s"),
    ('[sources.x]\nlabel = "x"\n', "sources.x.list"),
    ('[sources.x]\nlist = "x ls"\nformat = "lines"\n', "sources.x.regex"),
    ('[sources.x]\nlist = "x ls"\nformat = "json"\n', "sources.x.name"),
    ('[sources.x]\nlist = "x ls"\nformat = "csv"\n', "sources.x.format"),
    ('[sources.x]\nlist = "x ls"\nformat = "lines"\nregex = "^(?P<nom>.*)$"\n', "name"),
    ('this is not toml\n', "parse"),
])
def test_config_errors_name_the_key(tmp_path, body, needle):
    p = tmp_path / "config.toml"
    p.write_text(body)
    with pytest.raises(pkgs.ConfigError) as ei:
        pkgs.load_config(p)
    assert needle in str(ei.value)


def test_config_path_respects_xdg(monkeypatch, tmp_path):
    monkeypatch.setenv("XDG_CONFIG_HOME", str(tmp_path))
    assert pkgs.config_path() == tmp_path / "pkgs" / "config.toml"


def test_expand(monkeypatch):
    monkeypatch.setenv("HOME", "/home/wsl")
    assert pkgs.expand("~/.local/bin") == "/home/wsl/.local/bin"
    monkeypatch.setenv("CARGO_HOME", "/x/cargo")
    assert pkgs.expand("$CARGO_HOME/bin") == "/x/cargo/bin"


if __name__ == "__main__":
    sys.exit(pytest.main([__file__, "-v"]))
