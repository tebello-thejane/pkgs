# pkgs

One inventory over every package manager on a Linux box: where each installed program came
from, when it arrived, and the command that removes or upgrades it.

Two programs:

- **`pkgs`** (`pkgs/pkgs.py`): the inventory. A single Python script, standard library only.
  Prints tables or JSON.
- **`pkgs-tui`** (`tui-rust/`): a full-screen terminal browser over that inventory, built with
  Rust and ratatui.

Neither ever installs, removes or upgrades anything. `pkgs` prints the manager's command;
`pkgs-tui` copies it to the clipboard. Running it is up to you.

Built-in sources: apt, snap, flatpak, brew, cargo, uv, npm, pnpm, go, pipx, webi, and loose
files in `~/.local/bin`, `/usr/local/bin` and `~/bin`. More can be declared in the config file.

## Install

Needs [uv](https://docs.astral.sh/uv/) (which fetches Python 3.14 if it is missing) and, for
the browser, a Rust toolchain that supports edition 2024. From the repository root:

```bash
ln -sfn "$PWD/pkgs/pkgs.py" ~/.local/bin/pkgs
(cd tui-rust && cargo build --release)
ln -sfn "$PWD/tui-rust/target/release/pkgs-tui" ~/.local/bin/pkgs-tui
pkgs --smoke    # runs every available source once
```

## Use

```bash
pkgs                         # open the browser
pkgs ekph                    # open it filtered by "ekph"
pkgs --view recent           # open it on the recent view

pkgs list --wide             # the whole table, as text
pkgs list fzf                # rows matching "fzf"
pkgs which zoxide            # which package owns the executable that runs
pkgs recent --since 24h      # what was installed or updated lately
pkgs snapshot --label before # save the inventory
pkgs diff --since before     # what changed since then
pkgs cmd remove ripgrep      # print the removal command
pkgs sources                 # per-source counts, timings and errors
```

A first word that is not a subcommand goes to the browser, so a mistyped subcommand opens it
with that word as the filter. Bare `pkgs list` opens it too; add a query or a flag to print
the table.

`--json` prints one JSON document; `pkgs list --jsonl` streams each source as it finishes.
`pkgs --help` and `pkgs SUBCOMMAND --help` cover the flags, exit codes and file locations. The
browser's keys are in [tui-rust/README.md](tui-rust/README.md).

apt and snap report the last install *or refresh*, so `recent` shows their upgrades as well.

## Configure

Optional, in `$XDG_CONFIG_HOME/pkgs/config.toml` (default `~/.config/pkgs/config.toml`):

```toml
[general]
disabled = ["flatpak"]
loose_dirs = ["~/.local/bin", "/usr/local/bin", "~/bin"]
adapter_timeout_s = 15

[sources.mise]                    # a source of your own
requires = "mise"
list     = "mise ls --json"
format   = "json"                 # or "lines", with a regex
name     = "$key"
version  = "0.version"
remove   = "mise uninstall {name}"
upgrade  = "mise upgrade {name}"
```

All the keys: [SPEC-pkgs.md §7](SPEC-pkgs.md#7-configuration).

## Status

The specs are ahead of `pkgs` 0.1.0. Not implemented yet: the `duplicates` subcommand, the
`instance_id`, `run_id` and `duplicates` JSON fields, and `--cached` / `--run` on `diff` and
`snapshot`. The browser works without them; its duplicates view stays empty until `pkgs` emits
the data.

## Repository

| path | holds |
|---|---|
| `SPEC-pkgs.md` | specification of `pkgs`, including the JSON contract |
| `SPEC-tui.md` | specification of the browser |
| `pkgs/` | the script and its tests |
| `tui-rust/` | the browser |
| `tui-haskell/` | a spike of the same browser in Haskell, not installed |
| `tui-fixtures/` | a fake `pkgs` and captured output, for testing a browser |
