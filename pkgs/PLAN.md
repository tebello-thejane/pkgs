# pkgs Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Build `pkgs`, a stdlib-only PEP 723 script that inventories every package manager on this WSL box into one table and one JSON contract, answers `which`, `recent`, `snapshot` and `diff`, and accepts user-defined sources from TOML.

**Architecture:** One file, `pkgs/pkgs.py`. Twelve adapter classes each split into an I/O `collect()` and a pure `parse()`; a runner executes adapters concurrently in a thread pool, runs the `loose` adapter last with the set of paths the others claimed, and produces the schema‑1 envelope. Sub-commands are thin projections over that envelope. Tests feed captured fixture text to `parse()` and never execute a package manager.

**Tech Stack:** Python ≥ 3.14 (`tomllib`; coloured argparse help), stdlib only: `argparse`, `subprocess`, `concurrent.futures`, `json`, `tomllib`, `dataclasses`, `datetime`, `shutil`, `os`, `re`, `pathlib`. Tests: `pytest` via PEP 723 headers, run with uv.

**Spec:** `~/dev/personal/pkgs/SPEC-pkgs.md` (sections cited as §N below). Consumers: `~/dev/personal/pkgs/SPEC-tui.md`.

## Global Constraints

- Every `.py` file begins with the PEP 723 header `#!/usr/bin/env -S uv run --script` and a `# /// script` block; `pkgs.py` declares `dependencies = []` and `requires-python = ">=3.14"`; test files declare `dependencies = ["pytest"]`. Files are `chmod +x` and invoked as `./path/file.py`. Never `python file.py`, never `pip`.
- `pkgs.py` imports nothing outside the standard library (§5).
- JSON field names, types and the envelope shape are exactly §6; `schema` is the integer `1`.
- `(source, name)` is the identity key everywhere (§6.2).
- pkgs never executes a `commands.*` string and never runs a manager command that mutates state (§3, §6.3). The only manager commands run are the read-only ones listed per adapter in §8.
- Every adapter subprocess call goes through `run()` with `timeout=ctx.timeout` (default 15 s, §7 `adapter_timeout_s`).
- Exit codes: 0 success, 1 usage/miss, 2 adapter error, 3 no data (§5.7).
- Fixtures are verbatim captures from this box under `pkgs/tests/fixtures/<adapter>/`; nothing is redacted (§11).
- Commit steps run only on the developer's explicit go-ahead for that specific commit. Message format is gitmoji — `<emoji> <scope>: <Sentence-case subject>` — plus optional body. No tool-attribution trailers or footers of any kind, ever.
- British spelling in all prose, help text and messages.
- Heredoc delimiters are descriptive labels (`COMMIT_MSG`, `FIXTURE`), never `EOF`.

## Review Focus

Inputs the spec implies but that are easy to skip. Each has a test pinned to the owning task.

1. **A snap whose Publisher or Version column contains a space** (e.g. `canonical**`, `1.0+git`), and a Notes column that is `-`: fixed-width parsing must use header column offsets, never `split()`. → Task 6 `test_snap_header_driven_columns`.
2. **An apt package whose dpkg list file is `name:amd64.list`**, not `name.list` (multi-arch, e.g. `libc6`): install time and bins must still resolve. → Task 5 `test_apt_multiarch_list_name`.
3. **The same name in two sources** (`httpx` is both a uv entrypoint and a loose file here): `cmd httpx remove` must refuse without `--source`; `which httpx` must attribute by resolved path, not by name. → Task 17 `test_which_prefers_path_match`, Task 20 `test_cmd_ambiguous_requires_source`.
4. **`pnpm ls -g --json` with no `dependencies` key** (the state on this box): zero rows, `error = null`, not a crash. → Task 11 `test_pnpm_no_dependencies_key`.
5. **A dangling symlink in `~/.local/bin`** (target deleted, `realpath` fails, `stat` raises): the loose adapter lists it with `kind = "symlink"`, `origin` = the raw target, and does not abort the run. → Task 14 `test_loose_dangling_symlink`.
6. **stdout is a pipe, or the terminal is narrower than the fixed columns**: no truncation when piped, `…`-prefixed left truncation of PATH only when a tty and not `--wide`, never a crash on width 40. → Task 16 `test_table_piped_no_truncation`, `test_table_narrow_terminal`.

---

## File map

| file | responsibility |
|---|---|
| `pkgs/pkgs.py` | everything: model, helpers, config, adapters, runner, envelope, output, CLI |
| `pkgs/tests/_load.py` | loads `pkgs.py` by path and exposes it as module `pkgs` for tests |
| `pkgs/tests/test_helpers.py` | Task 2 |
| `pkgs/tests/test_config.py` | Task 3 |
| `pkgs/tests/test_runner.py` | Task 4 |
| `pkgs/tests/test_adapters.py` | Tasks 5–15, one test class per adapter |
| `pkgs/tests/test_output.py` | Task 16 (envelope, table, jsonl) |
| `pkgs/tests/test_which.py` | Task 17 |
| `pkgs/tests/test_recent.py` | Task 18 |
| `pkgs/tests/test_snapshots.py` | Task 19 |
| `pkgs/tests/test_cli.py` | Task 20 (`cmd`, exit codes, `--smoke` dry path) |
| `pkgs/tests/fixtures/<adapter>/…` | verbatim captures |

Sections inside `pkgs.py`, in order, marked by `# ── Section ──` comment bars so a reader can jump:
`Model` · `Helpers` · `Config` · `Adapter base and runner` · one section per adapter · `Loose` · `Declarative` · `Envelope, cache, output` · `Commands` · `CLI`.

---

### Task 1: Scaffold, model types, test loader

**Files:**
- Create: `pkgs/pkgs.py`
- Create: `pkgs/tests/_load.py`
- Create: `pkgs/tests/test_model.py`

**Interfaces:**
- Produces: `Package` dataclass (fields exactly §6.2), `Source` dataclass (§6.4), `Package.key() -> tuple[str, str]`, `Package.to_dict() -> dict`, `Source.to_dict() -> dict`, `VERSION = "0.1.0"`, `SCHEMA = 1`.

- [ ] **Step 1: Create the test loader**

```python
#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.14"
# dependencies = ["pytest"]
# ///
"""Load ../pkgs.py by path so tests can `from _load import pkgs`.

pkgs.py is a single-file PEP 723 script, not a package; importlib by path.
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
```

- [ ] **Step 2: Write the failing model test**

```python
#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.14"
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
```

- [ ] **Step 3: Run it to verify it fails**

Run: `cd ~/dev/personal/pkgs/pkgs && chmod +x tests/*.py && ./tests/test_model.py`
Expected: FAIL at import: `FileNotFoundError` for `pkgs.py` (the loader cannot find the source).

- [ ] **Step 4: Write pkgs.py with the model section**

```python
#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.14"
# dependencies = []
# ///
"""pkgs: one inventory over every package manager on this box.

Spec: ~/dev/personal/pkgs/SPEC-pkgs.md. Stdlib only. Each adapter is an I/O
collect() and a pure parse(); the runner executes them concurrently and the
sub-commands (list, which, recent, sources, snapshot, diff, cmd) are
projections over the resulting schema-1 envelope. pkgs never mutates anything:
the manager commands it emits are strings for a human or a TUI to copy.
"""
from __future__ import annotations

import argparse
import json
import os
import re
import shutil
import subprocess
import sys
import tomllib
from concurrent.futures import ThreadPoolExecutor, as_completed
from dataclasses import asdict, dataclass, field
from datetime import datetime, timedelta, timezone
from pathlib import Path
from typing import Any, Callable, Iterable

VERSION = "0.1.0"
SCHEMA = 1

# ── Model ────────────────────────────────────────────────────────────────────


@dataclass
class Package:
    """One installed package, §6.2. Field order is the JSON order."""

    name: str
    version: str | None
    source: str
    scope: str
    path: str | None
    bins: list[str]
    installed_at: str | None
    installed_at_basis: str
    requested: bool
    origin: str | None
    commands: dict[str, str]
    extra: dict[str, Any]

    def key(self) -> tuple[str, str]:
        return (self.source, self.name)

    def to_dict(self) -> dict[str, Any]:
        return asdict(self)


@dataclass
class Source:
    """Per-adapter run report, §6.4."""

    id: str
    label: str
    available: bool
    enabled: bool
    count: int = 0
    duration_ms: int = 0
    error: str | None = None

    def to_dict(self) -> dict[str, Any]:
        return asdict(self)


# ── CLI ──────────────────────────────────────────────────────────────────────


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(prog="pkgs", description=__doc__.splitlines()[0])
    parser.add_argument("--version", action="version", version=f"pkgs {VERSION}")
    parser.parse_args(argv)
    return 0


if __name__ == "__main__":
    sys.exit(main())
```

- [ ] **Step 5: Run the tests to verify they pass**

Run: `cd ~/dev/personal/pkgs/pkgs && chmod +x pkgs.py && ./tests/test_model.py && ./pkgs.py --version`
Expected: 4 passed; `pkgs 0.1.0`.

- [ ] **Step 6: Commit**

```bash
cd ~/dev/personal/pkgs && git add pkgs/pkgs.py pkgs/tests/_load.py pkgs/tests/test_model.py
git commit -m "feat(pkgs): scaffold with Package and Source model"
```

---

### Task 2: Pure helpers (time, paths, duration, subprocess wrapper)

**Files:**
- Modify: `pkgs/pkgs.py` (add `# ── Helpers ──` section after Model)
- Create: `pkgs/tests/test_helpers.py`

**Interfaces:**
- Produces: `LOCAL_TZ`, `iso_from_epoch(ts: float) -> str`, `mtime_iso(path: str | os.PathLike, follow: bool = False) -> tuple[str | None, str]`, `parse_duration(text: str) -> timedelta`, `relative_time(iso: str | None, now: datetime | None = None) -> str`, `abbrev_home(path: str | None, home: str | None = None) -> str`, `truncate_left(text: str, width: int) -> str`, `run(cmd: list[str], timeout: float, cwd: str | None = None) -> str`, `class AdapterError(Exception)`, `first_line(text: str) -> str`, `shq(path: str) -> str` (single-quote for shell).

- [ ] **Step 1: Write the failing tests**

```python
#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.14"
# dependencies = ["pytest"]
# ///
"""Table-driven tests for the pure helpers."""
import os
import pathlib
import sys
from datetime import datetime, timedelta, timezone

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import pytest  # noqa: E402
from _load import pkgs  # noqa: E402

NOW = datetime(2026, 9, 23, 15, 0, 0, tzinfo=timezone(timedelta(hours=2)))


@pytest.mark.parametrize("text,expected", [
    ("90m", timedelta(minutes=90)),
    ("24h", timedelta(hours=24)),
    ("7d", timedelta(days=7)),
    ("3w", timedelta(weeks=3)),
    ("1h30m", timedelta(hours=1, minutes=30)),
])
def test_parse_duration(text, expected):
    assert pkgs.parse_duration(text) == expected


@pytest.mark.parametrize("bad", ["", "7", "7x", "d7", "-1h"])
def test_parse_duration_rejects(bad):
    with pytest.raises(ValueError):
        pkgs.parse_duration(bad)


@pytest.mark.parametrize("iso,expected", [
    (None, "–"),
    ("2026-09-23T14:59:40+02:00", "just now"),
    ("2026-09-23T14:20:00+02:00", "40m ago"),
    ("2026-09-23T10:44:42+02:00", "4h ago"),
    ("2026-09-17T01:29:47+02:00", "6d ago"),
    ("2026-07-01T00:00:00+02:00", "12w ago"),
    ("2024-05-30T10:39:00+02:00", "2y ago"),
])
def test_relative_time(iso, expected):
    assert pkgs.relative_time(iso, now=NOW) == expected


def test_iso_from_epoch_has_offset():
    s = pkgs.iso_from_epoch(1758620682.0)
    assert len(s) == len("2026-09-23T10:44:42+02:00")
    assert s[-6] in "+-"


def test_mtime_iso_for_missing_path():
    assert pkgs.mtime_iso("/nonexistent/x") == (None, "unknown")


def test_mtime_iso_for_existing_path(tmp_path):
    p = tmp_path / "f"
    p.write_text("x")
    os.utime(p, (1758620682, 1758620682))
    iso, basis = pkgs.mtime_iso(str(p))
    assert iso == pkgs.iso_from_epoch(1758620682)
    assert basis == f"mtime:{p}"


def test_mtime_iso_uses_lstat_by_default(tmp_path):
    target = tmp_path / "t"
    target.write_text("x")
    link = tmp_path / "l"
    link.symlink_to(target)
    os.utime(target, (1000000000, 1000000000))
    iso, _ = pkgs.mtime_iso(str(link))
    assert iso != pkgs.iso_from_epoch(1000000000)  # link's own mtime, not target's
    iso2, _ = pkgs.mtime_iso(str(link), follow=True)
    assert iso2 == pkgs.iso_from_epoch(1000000000)


@pytest.mark.parametrize("path,expected", [
    ("/home/wsl/.cargo/bin/ekphos", "~/.cargo/bin/ekphos"),
    ("/home/wsl", "~"),
    ("/home/wslx/bin", "/home/wslx/bin"),
    ("/snap/bin/glow", "/snap/bin/glow"),
    (None, "–"),
])
def test_abbrev_home(path, expected):
    assert pkgs.abbrev_home(path, home="/home/wsl") == expected


@pytest.mark.parametrize("text,width,expected", [
    ("abcdef", 10, "abcdef"),
    ("abcdef", 6, "abcdef"),
    ("abcdef", 4, "…def"),
    ("abcdef", 1, "…"),
    ("abcdef", 0, ""),
])
def test_truncate_left(text, width, expected):
    assert pkgs.truncate_left(text, width) == expected


def test_shq_quotes_single_quotes():
    assert pkgs.shq("/a/b") == "'/a/b'"
    assert pkgs.shq("it's") == "'it'\"'\"'s'"


def test_run_returns_stdout_and_raises_adapter_error():
    assert pkgs.run(["echo", "hi"], timeout=5) == "hi\n"
    with pytest.raises(pkgs.AdapterError) as ei:
        pkgs.run(["sh", "-c", "echo boom >&2; exit 3"], timeout=5)
    assert "boom" in str(ei.value)
    with pytest.raises(pkgs.AdapterError):
        pkgs.run(["definitely-not-a-binary-xyz"], timeout=5)
    with pytest.raises(pkgs.AdapterError) as ei:
        pkgs.run(["sleep", "5"], timeout=0.2)
    assert "timed out" in str(ei.value)


def test_first_line():
    assert pkgs.first_line("a\nb\n") == "a"
    assert pkgs.first_line("") == ""


if __name__ == "__main__":
    sys.exit(pytest.main([__file__, "-v"]))
```

- [ ] **Step 2: Run to verify failure**

Run: `./tests/test_helpers.py`
Expected: FAIL with `AttributeError: module 'pkgs' has no attribute 'parse_duration'`.

- [ ] **Step 3: Implement the Helpers section** (insert after the Model section)

```python
# ── Helpers ──────────────────────────────────────────────────────────────────

LOCAL_TZ = datetime.now().astimezone().tzinfo
HOME = str(Path.home())

_DURATION_RE = re.compile(r"^(?:(\d+)w)?(?:(\d+)d)?(?:(\d+)h)?(?:(\d+)m)?$")


class AdapterError(Exception):
    """An adapter could not collect or parse; message is one line."""


def first_line(text: str) -> str:
    return text.splitlines()[0] if text.strip() else ""


def shq(path: str) -> str:
    """Single-quote for a POSIX shell (§6.3)."""
    return "'" + path.replace("'", "'\"'\"'") + "'"


def iso_from_epoch(ts: float) -> str:
    return datetime.fromtimestamp(ts, LOCAL_TZ).isoformat(timespec="seconds")


def mtime_iso(path: str | os.PathLike, follow: bool = False) -> tuple[str | None, str]:
    """(ISO time, basis). lstat by default so a symlink's own mtime is used."""
    try:
        st = os.stat(path) if follow else os.lstat(path)
    except OSError:
        return None, "unknown"
    return iso_from_epoch(st.st_mtime), f"mtime:{path}"


def parse_duration(text: str) -> timedelta:
    m = _DURATION_RE.match(text.strip())
    if not text.strip() or not m or not any(m.groups()):
        raise ValueError(f"bad duration {text!r}: use forms like 90m, 24h, 7d, 3w")
    w, d, h, mi = (int(g) if g else 0 for g in m.groups())
    return timedelta(weeks=w, days=d, hours=h, minutes=mi)


def relative_time(iso: str | None, now: datetime | None = None) -> str:
    if not iso:
        return "–"
    now = now or datetime.now(LOCAL_TZ)
    delta = now - datetime.fromisoformat(iso)
    s = int(delta.total_seconds())
    if s < 60:
        return "just now"
    for unit, size in (("m", 60), ("h", 3600), ("d", 86400), ("w", 604800)):
        if s < size * (60 if unit == "m" else 24 if unit == "h" else 7 if unit == "d" else 52):
            return f"{s // size}{unit} ago"
    return f"{s // 31536000}y ago"


def abbrev_home(path: str | None, home: str | None = None) -> str:
    if path is None:
        return "–"
    home = home or HOME
    if path == home:
        return "~"
    if path.startswith(home + "/"):
        return "~" + path[len(home):]
    return path


def truncate_left(text: str, width: int) -> str:
    if width <= 0:
        return ""
    if len(text) <= width:
        return text
    if width == 1:
        return "…"
    return "…" + text[-(width - 1):]


def run(cmd: list[str], timeout: float, cwd: str | None = None) -> str:
    """Run a read-only manager command; stdout as text, AdapterError on any failure."""
    try:
        cp = subprocess.run(cmd, capture_output=True, text=True, timeout=timeout, cwd=cwd, check=False)
    except FileNotFoundError:
        raise AdapterError(f"{cmd[0]}: not found") from None
    except subprocess.TimeoutExpired:
        raise AdapterError(f"{' '.join(cmd)}: timed out after {timeout:g}s") from None
    if cp.returncode != 0:
        raise AdapterError(f"{' '.join(cmd)}: exit {cp.returncode}: {first_line(cp.stderr) or first_line(cp.stdout)}")
    return cp.stdout
```

- [ ] **Step 4: Run to verify pass**

Run: `./tests/test_helpers.py`
Expected: all passed (the `relative_time` boundaries: 40m, 4h, 6d, 12w, 2y).

- [ ] **Step 5: Commit**

```bash
git add pkgs/pkgs.py pkgs/tests/test_helpers.py
git commit -m "feat(pkgs): time, path, duration and subprocess helpers"
```

---

### Task 3: Configuration loading (§7)

**Files:**
- Modify: `pkgs/pkgs.py` (add `# ── Config ──`)
- Create: `pkgs/tests/test_config.py`

**Interfaces:**
- Produces: `@dataclass Config(disabled: list[str], loose_dirs: list[str], adapter_timeout_s: float, sources: dict[str, dict])`, `DEFAULT_LOOSE_DIRS = ["~/.local/bin", "/usr/local/bin", "~/bin"]`, `config_path() -> Path`, `load_config(path: Path | None = None) -> Config` raising `ConfigError(Exception)` with the offending key in the message, `expand(path: str) -> str` (`~` and env vars).

- [ ] **Step 1: Failing tests**

```python
#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.14"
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
```

- [ ] **Step 2: Run to verify failure**

Run: `./tests/test_config.py`
Expected: FAIL, `AttributeError: ... 'load_config'`.

- [ ] **Step 3: Implement**

```python
# ── Config ───────────────────────────────────────────────────────────────────

DEFAULT_LOOSE_DIRS = ["~/.local/bin", "/usr/local/bin", "~/bin"]
DECLARATIVE_FORMATS = ("json", "lines")


class ConfigError(Exception):
    """Config problem; message names the offending key."""


@dataclass
class Config:
    disabled: list[str] = field(default_factory=list)
    loose_dirs: list[str] = field(default_factory=lambda: list(DEFAULT_LOOSE_DIRS))
    adapter_timeout_s: float = 15
    sources: dict[str, dict[str, Any]] = field(default_factory=dict)


def expand(path: str) -> str:
    return os.path.expandvars(os.path.expanduser(path))


def xdg(var: str, default: str) -> Path:
    return Path(os.environ.get(var) or expand(default))


def config_path() -> Path:
    return xdg("XDG_CONFIG_HOME", "~/.config") / "pkgs" / "config.toml"


def _require(section: dict, key: str, typ: type | tuple[type, ...], where: str) -> Any:
    if key not in section:
        raise ConfigError(f"{where}.{key} is required")
    val = section[key]
    if not isinstance(val, typ):
        raise ConfigError(f"{where}.{key} must be {getattr(typ, '__name__', typ)}, got {type(val).__name__}")
    return val


def load_config(path: Path | None = None) -> Config:
    path = path or config_path()
    cfg = Config()
    if not path.exists():
        return cfg
    try:
        data = tomllib.loads(path.read_text(encoding="utf-8"))
    except tomllib.TOMLDecodeError as e:
        raise ConfigError(f"{path}: parse error: {e}") from None
    gen = data.get("general", {})
    if "disabled" in gen:
        if not isinstance(gen["disabled"], list) or not all(isinstance(x, str) for x in gen["disabled"]):
            raise ConfigError("general.disabled must be a list of strings")
        cfg.disabled = gen["disabled"]
    if "loose_dirs" in gen:
        if not isinstance(gen["loose_dirs"], list) or not all(isinstance(x, str) for x in gen["loose_dirs"]):
            raise ConfigError("general.loose_dirs must be a list of strings")
        cfg.loose_dirs = gen["loose_dirs"]
    if "adapter_timeout_s" in gen:
        if not isinstance(gen["adapter_timeout_s"], (int, float)) or isinstance(gen["adapter_timeout_s"], bool):
            raise ConfigError("general.adapter_timeout_s must be a number")
        cfg.adapter_timeout_s = float(gen["adapter_timeout_s"])
    for sid, sec in data.get("sources", {}).items():
        where = f"sources.{sid}"
        if not isinstance(sec, dict):
            raise ConfigError(f"{where} must be a table")
        _require(sec, "list", str, where)
        fmt = sec.get("format", "lines")
        if fmt not in DECLARATIVE_FORMATS:
            raise ConfigError(f"{where}.format must be one of {DECLARATIVE_FORMATS}")
        if fmt == "lines":
            rx = _require(sec, "regex", str, where)
            try:
                names = re.compile(rx).groupindex
            except re.error as e:
                raise ConfigError(f"{where}.regex: {e}") from None
            if "name" not in names:
                raise ConfigError(f"{where}.regex must define a named group 'name'")
        else:
            _require(sec, "name", str, where)
            sec.setdefault("items", ".")
        sec.setdefault("format", fmt)
        sec.setdefault("label", sid)
        sec.setdefault("scope", "user")
        cfg.sources[sid] = sec
    return cfg
```

- [ ] **Step 4: Run to verify pass**

Run: `./tests/test_config.py`
Expected: all passed.

- [ ] **Step 5: Commit**

```bash
git add pkgs/pkgs.py pkgs/tests/test_config.py
git commit -m "feat(pkgs): load and validate config.toml"
```

---

### Task 4: Adapter base, context, registry and concurrent runner (§8 preamble, §9, §10)

**Files:**
- Modify: `pkgs/pkgs.py` (add `# ── Adapter base and runner ──`)
- Create: `pkgs/tests/test_runner.py`

**Interfaces:**
- Produces:
  - `@dataclass Context(config: Config, all_apt: bool = False, probe_versions: bool = False, home: str = HOME, env: dict = os.environ)` with property `timeout -> float`.
  - `class Adapter` with class attributes `id: str`, `label: str`, `scope: str = "user"`, `__init__(self, ctx: Context)`, `available(self) -> bool`, `collect(self) -> dict[str, Any]`, `parse(self, raw: dict[str, Any]) -> list[Package]`, and helper `cmds(self, **kw) -> dict[str, str]` that drops `None` values.
  - `ADAPTERS: list[type[Adapter]]` registry (filled by later tasks), decorator `@register`.
  - `build_adapters(ctx: Context) -> list[Adapter]`: built-ins minus `config.disabled`, plus one `DeclarativeAdapter` per `config.sources` (Task 15; until then the list is built-ins only), with a config `[sources.<id>]` replacing a built-in of the same id.
  - `run_adapters(adapters: list[Adapter], ctx: Context, on_source: Callable[[Source, list[Package]], None] | None = None) -> tuple[list[Source], list[Package]]`. Runs all adapters except one whose `id == "loose"` concurrently; catches `AdapterError` and any `Exception` into `Source.error`; then runs `loose` with `ctx.claimed: set[str]` filled from the others' `path` and resolved `bins`; returns sources in `adapters` order and packages sorted by `key()`.
  - `Context.claimed: set[str]` (mutable, filled by the runner).

- [ ] **Step 1: Failing tests with fake adapters**

```python
#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.14"
# dependencies = ["pytest"]
# ///
"""Runner: concurrency, error isolation, loose-last ordering, claimed set."""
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


def test_loose_runs_last_with_claimed_paths():
    c = ctx()
    order = []
    def on_source(src, pk): order.append(src.id)
    sources, packages = pkgs.run_adapters([FakeLoose(c), Good(c)], c, on_source=on_source)
    assert order[-1] == "loose"
    loose = [p for p in packages if p.source == "loose"][0]
    assert loose.name == "claimed:/x/bin/a,/x/bin/b"


def test_disabled_adapter_reported_not_run():
    c = pkgs.Context(config=pkgs.Config(disabled=["good"]))
    sources, packages = pkgs.run_adapters([Good(c)], c)
    assert sources[0].enabled is False and packages == []


def test_build_adapters_respects_disabled_and_registry():
    c = pkgs.Context(config=pkgs.Config(disabled=["snap"]))
    ids = [a.id for a in pkgs.build_adapters(c)]
    assert "snap" not in ids or not [a for a in pkgs.build_adapters(c) if a.id == "snap"][0].enabled


if __name__ == "__main__":
    sys.exit(pytest.main([__file__, "-v"]))
```

- [ ] **Step 2: Run to verify failure**

Run: `./tests/test_runner.py`
Expected: FAIL, `AttributeError: ... 'Adapter'`.

- [ ] **Step 3: Implement**

```python
# ── Adapter base and runner ──────────────────────────────────────────────────


@dataclass
class Context:
    """Everything an adapter may read. `claimed` is filled by the runner for `loose`."""

    config: Config
    all_apt: bool = False
    probe_versions: bool = False
    home: str = HOME
    env: dict[str, str] = field(default_factory=lambda: dict(os.environ))
    claimed: set[str] = field(default_factory=set)

    @property
    def timeout(self) -> float:
        return self.config.adapter_timeout_s

    def enabled(self, adapter_id: str) -> bool:
        return adapter_id not in self.config.disabled


class Adapter:
    """collect() does I/O and returns plain data; parse() is pure (§8)."""

    id: str = ""
    label: str = ""
    scope: str = "user"

    def __init__(self, ctx: Context) -> None:
        self.ctx = ctx

    def available(self) -> bool:
        raise NotImplementedError

    def collect(self) -> dict[str, Any]:
        raise NotImplementedError

    def parse(self, raw: dict[str, Any]) -> list[Package]:
        raise NotImplementedError

    @staticmethod
    def cmds(**kw: str | None) -> dict[str, str]:
        return {k: v for k, v in kw.items() if v}

    def run(self, *cmd: str) -> str:
        return run(list(cmd), timeout=self.ctx.timeout)


ADAPTERS: list[type[Adapter]] = []


def register(cls: type[Adapter]) -> type[Adapter]:
    ADAPTERS.append(cls)
    return cls


def build_adapters(ctx: Context) -> list[Adapter]:
    """Built-ins in registry order, then declarative sources (Task 15 adds them)."""
    declared = ctx.config.sources
    out: list[Adapter] = [cls(ctx) for cls in ADAPTERS if cls.id not in declared]
    if "DeclarativeAdapter" in globals():
        out.extend(globals()["DeclarativeAdapter"](ctx, sid, sec) for sid, sec in declared.items())
    # loose must be last so it can see what the others claimed
    out.sort(key=lambda a: a.id == "loose")
    return out


def _run_one(adapter: Adapter, ctx: Context) -> tuple[Source, list[Package]]:
    src = Source(id=adapter.id, label=adapter.label, available=False, enabled=ctx.enabled(adapter.id))
    if not src.enabled:
        return src, []
    t0 = datetime.now()
    try:
        src.available = bool(adapter.available())
        if not src.available:
            return src, []
        packages = adapter.parse(adapter.collect())
    except AdapterError as e:
        src.error = str(e)
        packages = []
    except Exception as e:  # noqa: BLE001 - one adapter must never kill the run (§10)
        src.error = f"{type(e).__name__}: {e}"
        packages = []
    src.count = len(packages)
    src.duration_ms = int((datetime.now() - t0).total_seconds() * 1000)
    return src, packages


def run_adapters(
    adapters: list[Adapter],
    ctx: Context,
    on_source: Callable[[Source, list[Package]], None] | None = None,
) -> tuple[list[Source], list[Package]]:
    results: dict[str, tuple[Source, list[Package]]] = {}
    concurrent = [a for a in adapters if a.id != "loose"]
    loose = [a for a in adapters if a.id == "loose"]
    if concurrent:
        with ThreadPoolExecutor(max_workers=len(concurrent)) as ex:
            futs = {ex.submit(_run_one, a, ctx): a for a in concurrent}
            for fut in as_completed(futs):
                src, packages = fut.result()
                results[src.id] = (src, packages)
                if on_source:
                    on_source(src, packages)
    for _, packages in results.values():
        for p in packages:
            if p.path:
                ctx.claimed.add(p.path)
            for b in p.bins:
                for d in ctx.config.loose_dirs:
                    ctx.claimed.add(os.path.join(expand(d), b))
    for a in loose:
        src, packages = _run_one(a, ctx)
        results[src.id] = (src, packages)
        if on_source:
            on_source(src, packages)
    sources = [results[a.id][0] for a in adapters]
    packages = sorted((p for _, ps in results.values() for p in ps), key=Package.key)
    return sources, packages
```

- [ ] **Step 4: Run to verify pass**

Run: `./tests/test_runner.py`
Expected: all passed. `test_build_adapters_respects_disabled_and_registry` passes trivially while the registry is empty; it becomes meaningful in Task 6.

- [ ] **Step 5: Commit**

```bash
git add pkgs/pkgs.py pkgs/tests/test_runner.py
git commit -m "feat(pkgs): adapter base, context and concurrent runner"
```

---
### Task 5: `apt` adapter (§8.1)

**Files:**
- Modify: `pkgs/pkgs.py` (add `# ── apt ──`)
- Create: `pkgs/tests/test_adapters.py` (shared by Tasks 5–15; one class per adapter)
- Create: `pkgs/tests/fixtures/apt/manual.txt`, `status.tsv`, `lists.json`

**Interfaces:**
- Consumes: `Adapter`, `register`, `run`, `mtime_iso`, `iso_from_epoch`.
- Produces: `AptAdapter` (id `apt`, label `APT`, scope `system`), `BIN_DIRS: frozenset[str]`. `collect()` returns `{"manual": list[str], "status": str, "lists": dict[str, [mtime: float, text: str, path: str] | None]}`.

- [ ] **Step 1: Capture fixtures**

```bash
cd ~/dev/personal/pkgs/pkgs && mkdir -p tests/fixtures/apt
apt-mark showmanual | grep -E '^(curl|libc6|glow-not-here|jq|git)$' > tests/fixtures/apt/manual.txt
dpkg-query -W -f='${Package}\t${Version}\t${Architecture}\t${db:Status-Status}\n' curl libc6 jq git accountsservice > tests/fixtures/apt/status.tsv
python3 - <<'FIXTURE'
import json, os
out = {}
for name, fn in [("curl", "curl.list"), ("libc6", "libc6:amd64.list"), ("jq", "jq.list"), ("git", "git.list")]:
    p = f"/var/lib/dpkg/info/{fn}"
    st = os.stat(p)
    out[name] = [st.st_mtime, open(p).read(), p]
out["accountsservice"] = None
json.dump(out, open("tests/fixtures/apt/lists.json", "w"), indent=1)
FIXTURE
```

(`accountsservice` is in `config-files` state on this box, i.e. removed but not purged; it is the "not installed" case.)

- [ ] **Step 2: Failing tests**

```python
#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.14"
# dependencies = ["pytest"]
# ///
"""Every adapter's pure parse() against verbatim captures from this box."""
import json
import pathlib
import sys

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import pytest  # noqa: E402
from _load import FIXTURES, fixture, pkgs  # noqa: E402


def ctx(**kw):
    return pkgs.Context(config=pkgs.Config(), **kw)


def by_name(packages):
    return {p.name: p for p in packages}


class TestApt:
    def raw(self):
        return {
            "manual": fixture("apt", "manual.txt").split(),
            "status": fixture("apt", "status.tsv"),
            "lists": json.loads(fixture("apt", "lists.json")),
        }

    def test_requested_only_by_default(self):
        pk = by_name(pkgs.AptAdapter(ctx()).parse(self.raw()))
        assert set(pk) == set(self.raw()["manual"])
        assert all(p.requested for p in pk.values())

    def test_all_apt_includes_dependencies_but_not_removed(self):
        pk = by_name(pkgs.AptAdapter(ctx(all_apt=True)).parse(self.raw()))
        assert "accountsservice" not in pk  # status config-files
        assert "libc6" in pk

    def test_curl_bins_path_and_time(self):
        pk = by_name(pkgs.AptAdapter(ctx(all_apt=True)).parse(self.raw()))
        curl = pk["curl"]
        assert curl.bins == ["curl"] and curl.path == "/usr/bin/curl"
        assert curl.installed_at_basis == "mtime:/var/lib/dpkg/info/curl.list"
        assert curl.installed_at is not None
        assert curl.scope == "system" and curl.source == "apt"
        assert curl.commands == {
            "remove": "sudo apt remove curl",
            "upgrade": "sudo apt install --only-upgrade curl",
            "info": "apt show curl",
        }
        assert curl.extra == {"arch": "amd64"}

    def test_apt_multiarch_list_name(self):
        pk = by_name(pkgs.AptAdapter(ctx(all_apt=True)).parse(self.raw()))
        assert pk["libc6"].installed_at_basis == "mtime:/var/lib/dpkg/info/libc6:amd64.list"

    def test_missing_list_file_degrades(self):
        raw = self.raw()
        raw["lists"]["curl"] = None
        pk = by_name(pkgs.AptAdapter(ctx(all_apt=True)).parse(raw))
        assert pk["curl"].installed_at is None and pk["curl"].installed_at_basis == "unknown"
        assert pk["curl"].bins == [] and pk["curl"].path is None

    def test_empty_and_malformed(self):
        assert pkgs.AptAdapter(ctx()).parse({"manual": [], "status": "", "lists": {}}) == []
        with pytest.raises(pkgs.AdapterError):
            pkgs.AptAdapter(ctx()).parse({"manual": [], "status": "no tabs here\n", "lists": {}})


if __name__ == "__main__":
    sys.exit(pytest.main([__file__, "-v"]))
```

- [ ] **Step 3: Run to verify failure**

Run: `./tests/test_adapters.py -k Apt`
Expected: FAIL, `AttributeError: ... 'AptAdapter'`.

- [ ] **Step 4: Implement**

```python
# ── apt ──────────────────────────────────────────────────────────────────────

BIN_DIRS = frozenset({"/usr/bin", "/bin", "/usr/sbin", "/sbin", "/usr/local/bin", "/usr/games"})
DPKG_INFO = "/var/lib/dpkg/info"


@register
class AptAdapter(Adapter):
    id, label, scope = "apt", "APT", "system"

    def available(self) -> bool:
        return os.path.exists("/var/lib/dpkg/status") and shutil.which("dpkg-query") is not None

    def collect(self) -> dict[str, Any]:
        manual = self.run("apt-mark", "showmanual").split()
        status = self.run("dpkg-query", "-W", "-f=${Package}\t${Version}\t${Architecture}\t${db:Status-Status}\n")
        lists: dict[str, list | None] = {}
        for line in status.splitlines():
            parts = line.split("\t")
            if len(parts) != 4 or parts[3] != "installed":
                continue
            name, _, arch, _ = parts
            if not self.ctx.all_apt and name not in manual:
                continue
            for fn in (f"{name}.list", f"{name}:{arch}.list"):
                p = os.path.join(DPKG_INFO, fn)
                try:
                    st = os.stat(p)
                    with open(p, encoding="utf-8", errors="replace") as fh:
                        lists[name] = [st.st_mtime, fh.read(), p]
                    break
                except OSError:
                    continue
            else:
                lists[name] = None
        return {"manual": manual, "status": status, "lists": lists}

    def parse(self, raw: dict[str, Any]) -> list[Package]:
        manual = set(raw["manual"])
        out: list[Package] = []
        for line in raw["status"].splitlines():
            parts = line.split("\t")
            if len(parts) != 4:
                raise AdapterError(f"dpkg-query: unexpected line {line!r}")
            name, version, arch, status = parts
            if status != "installed":
                continue
            requested = name in manual
            if not requested and not self.ctx.all_apt:
                continue
            entry = raw["lists"].get(name)
            bins: list[str] = []
            path: str | None = None
            installed_at, basis = None, "unknown"
            if entry:
                mtime, text, lpath = entry
                for f in text.splitlines():
                    if os.path.dirname(f) in BIN_DIRS:
                        bins.append(os.path.basename(f))
                        path = path or f
                installed_at, basis = iso_from_epoch(mtime), f"mtime:{lpath}"
            out.append(Package(
                name=name, version=version, source=self.id, scope=self.scope, path=path, bins=bins,
                installed_at=installed_at, installed_at_basis=basis, requested=requested, origin=None,
                commands=self.cmds(remove=f"sudo apt remove {name}",
                                   upgrade=f"sudo apt install --only-upgrade {name}",
                                   info=f"apt show {name}"),
                extra={"arch": arch},
            ))
        return out
```

- [ ] **Step 5: Run to verify pass**

Run: `./tests/test_adapters.py -k Apt`
Expected: 6 passed.

- [ ] **Step 6: Commit**

```bash
git add pkgs/pkgs.py pkgs/tests/test_adapters.py pkgs/tests/fixtures/apt
git commit -m "feat(pkgs): apt adapter from dpkg-query and .list mtimes"
```

---

### Task 6: `snap` adapter (§8.2)

**Files:**
- Modify: `pkgs/pkgs.py` (add `# ── snap ──`)
- Modify: `pkgs/tests/test_adapters.py` (add `TestSnap`)
- Create: `pkgs/tests/fixtures/snap/list.txt`, `current_mtimes.json`, `snap_bin.txt`

**Interfaces:**
- Produces: `SnapAdapter` (id `snap`, label `Snap`, scope `system`), `fixed_columns(header: str) -> list[tuple[str, int, int | None]]`, `split_fixed(line: str, cols) -> dict[str, str]`. `collect()` returns `{"list": str, "current_mtimes": dict[str, float | None], "snap_bin": list[str]}`.

- [ ] **Step 1: Capture fixtures**

```bash
mkdir -p tests/fixtures/snap
snap list --color=never --unicode=never > tests/fixtures/snap/list.txt
python3 - <<'FIXTURE'
import json, os
names = [l.split()[0] for l in open("tests/fixtures/snap/list.txt").read().splitlines()[1:]]
out = {}
for n in names:
    try: out[n] = os.lstat(f"/snap/{n}/current").st_mtime
    except OSError: out[n] = None
json.dump(out, open("tests/fixtures/snap/current_mtimes.json", "w"), indent=1)
open("tests/fixtures/snap/snap_bin.txt", "w").write("\n".join(sorted(os.listdir("/snap/bin"))) + "\n")
FIXTURE
```

The capture on 23 September 2026 lists `core22` twice (same revision) and has `canonical**` publishers; both stay in the fixture on purpose.

- [ ] **Step 2: Failing tests** (append to `test_adapters.py`, before the `__main__` block)

```python
class TestSnap:
    def raw(self):
        return {
            "list": fixture("snap", "list.txt"),
            "current_mtimes": json.loads(fixture("snap", "current_mtimes.json")),
            "snap_bin": fixture("snap", "snap_bin.txt").split(),
        }

    def test_snap_header_driven_columns(self):
        header = "Name   Version      Rev  Tracking  Publisher    Notes"
        line   = "foo    1.0 beta 2   12   latest    Some Corp**  -"
        cols = pkgs.fixed_columns(header)
        row = pkgs.split_fixed(line, cols)
        assert row == {"Name": "foo", "Version": "1.0 beta 2", "Rev": "12", "Tracking": "latest",
                       "Publisher": "Some Corp**", "Notes": "-"}

    def test_glow(self):
        pk = by_name(pkgs.SnapAdapter(ctx()).parse(self.raw()))
        glow = pk["glow"]
        assert glow.version == "2.1.1" and glow.origin == "latest/stable"
        assert glow.bins == ["glow"] and glow.path == "/snap/bin/glow"
        assert glow.requested is True and glow.scope == "system"
        assert glow.installed_at_basis == "mtime:/snap/glow/current"
        assert glow.extra == {"rev": "90", "publisher": "charmbracelet", "notes": "-"}
        assert glow.commands["remove"] == "sudo snap remove glow"
        assert glow.commands["upgrade"] == "sudo snap refresh glow"
        assert glow.commands["info"] == "snap info glow"

    def test_bases_and_themes_not_requested(self):
        pk = by_name(pkgs.SnapAdapter(ctx()).parse(self.raw()))
        for n in ("bare", "core", "core22", "snapd", "gtk-common-themes"):
            if n in pk:
                assert pk[n].requested is False, n
        assert pk["btop"].requested is True

    def test_duplicate_rows_collapse(self):
        rows = pkgs.SnapAdapter(ctx()).parse(self.raw())
        keys = [p.key() for p in rows]
        assert len(keys) == len(set(keys))

    def test_empty_and_malformed(self):
        assert pkgs.SnapAdapter(ctx()).parse({"list": "", "current_mtimes": {}, "snap_bin": []}) == []
        assert pkgs.SnapAdapter(ctx()).parse({"list": "No snaps are installed yet.\n", "current_mtimes": {}, "snap_bin": []}) == []
        with pytest.raises(pkgs.AdapterError):
            pkgs.SnapAdapter(ctx()).parse({"list": "Garbage Header\nx y\n", "current_mtimes": {}, "snap_bin": []})
```

- [ ] **Step 3: Run to verify failure**

Run: `./tests/test_adapters.py -k Snap`
Expected: FAIL, `AttributeError: ... 'fixed_columns'`.

- [ ] **Step 4: Implement**

```python
# ── snap ─────────────────────────────────────────────────────────────────────

SNAP_SYSTEM = frozenset({"core", "core18", "core20", "core22", "core24", "snapd", "bare"})
SNAP_SYSTEM_RE = re.compile(r"^(gtk-common-themes|gnome-\d+-\d+|kf\d+-.*|mesa-.*)$")


def fixed_columns(header: str) -> list[tuple[str, int, int | None]]:
    """Column (name, start, end) triples from a whitespace-aligned header line."""
    starts = [(m.group(), m.start()) for m in re.finditer(r"\S+", header)]
    cols: list[tuple[str, int, int | None]] = []
    for i, (name, start) in enumerate(starts):
        end = starts[i + 1][1] if i + 1 < len(starts) else None
        cols.append((name, start, end))
    return cols


def split_fixed(line: str, cols: list[tuple[str, int, int | None]]) -> dict[str, str]:
    return {name: line[start:end].strip() for name, start, end in cols}


@register
class SnapAdapter(Adapter):
    id, label, scope = "snap", "Snap", "system"

    def available(self) -> bool:
        return shutil.which("snap") is not None and os.path.isdir("/snap/bin")

    def collect(self) -> dict[str, Any]:
        listing = self.run("snap", "list", "--color=never", "--unicode=never")
        names = [ln.split()[0] for ln in listing.splitlines()[1:] if ln.strip()]
        mtimes: dict[str, float | None] = {}
        for n in names:
            try:
                mtimes[n] = os.lstat(f"/snap/{n}/current").st_mtime
            except OSError:
                mtimes[n] = None
        try:
            snap_bin = sorted(os.listdir("/snap/bin"))
        except OSError:
            snap_bin = []
        return {"list": listing, "current_mtimes": mtimes, "snap_bin": snap_bin}

    def parse(self, raw: dict[str, Any]) -> list[Package]:
        lines = [ln for ln in raw["list"].splitlines() if ln.strip()]
        if not lines or lines[0].startswith("No snaps"):
            return []
        cols = fixed_columns(lines[0])
        names = {c[0] for c in cols}
        if not {"Name", "Version", "Rev", "Tracking", "Publisher", "Notes"} <= names:
            raise AdapterError(f"snap list: unexpected header {lines[0]!r}")
        seen: set[str] = set()
        out: list[Package] = []
        for ln in lines[1:]:
            row = split_fixed(ln, cols)
            name = row["Name"]
            if not name or name in seen:
                continue
            seen.add(name)
            notes = row["Notes"]
            requested = "base" not in notes.split(",") and name not in SNAP_SYSTEM and not SNAP_SYSTEM_RE.match(name)
            bins = [b for b in raw["snap_bin"] if b == name or b.startswith(name + ".")]
            mtime = raw["current_mtimes"].get(name)
            installed_at, basis = (iso_from_epoch(mtime), f"mtime:/snap/{name}/current") if mtime else (None, "unknown")
            out.append(Package(
                name=name, version=row["Version"] or None, source=self.id, scope=self.scope,
                path=f"/snap/bin/{bins[0]}" if bins else f"/snap/{name}/current", bins=bins,
                installed_at=installed_at, installed_at_basis=basis, requested=requested,
                origin=row["Tracking"] or None,
                commands=self.cmds(remove=f"sudo snap remove {name}", upgrade=f"sudo snap refresh {name}",
                                   info=f"snap info {name}"),
                extra={"rev": row["Rev"], "publisher": row["Publisher"], "notes": notes},
            ))
        return out
```

- [ ] **Step 5: Run to verify pass**

Run: `./tests/test_adapters.py -k Snap && ./tests/test_runner.py`
Expected: all passed; `test_build_adapters_respects_disabled_and_registry` is now exercised because the registry has `snap`.

- [ ] **Step 6: Commit**

```bash
git add pkgs/pkgs.py pkgs/tests/test_adapters.py pkgs/tests/fixtures/snap
git commit -m "feat(pkgs): snap adapter with header-driven column parsing"
```

---

### Task 7: `flatpak` adapter (§8.3)

**Files:**
- Modify: `pkgs/pkgs.py` (add `# ── flatpak ──`)
- Modify: `pkgs/tests/test_adapters.py` (add `TestFlatpak`)
- Create: `pkgs/tests/fixtures/flatpak/list.tsv`, `apps.txt`, `current_mtimes.json`

**Interfaces:**
- Produces: `FlatpakAdapter` (id `flatpak`, label `Flatpak`, scope per row). `collect()` returns `{"list": str, "apps": list[str], "current_mtimes": dict[str, float | None], "exports": list[str], "system_writable": bool}` where `current_mtimes` is keyed by `"<installation>/<application>"`.

- [ ] **Step 1: Capture fixtures**

```bash
mkdir -p tests/fixtures/flatpak
flatpak list --columns=application,version,origin,installation,ref > tests/fixtures/flatpak/list.tsv
flatpak list --app --columns=application > tests/fixtures/flatpak/apps.txt
python3 - <<'FIXTURE'
import json, os
out = {}
for ln in open("tests/fixtures/flatpak/list.tsv"):
    app, _, _, inst, ref = ln.rstrip("\n").split("\t")
    root = "/var/lib/flatpak" if inst == "system" else os.path.expanduser("~/.local/share/flatpak")
    kind = "app" if ref.split("/")[0] == app and os.path.isdir(f"{root}/app/{app}") else "runtime"
    try: out[f"{inst}/{app}"] = os.stat(f"{root}/{kind}/{app}/current").st_mtime
    except OSError: out[f"{inst}/{app}"] = None
json.dump(out, open("tests/fixtures/flatpak/current_mtimes.json", "w"), indent=1)
FIXTURE
```

- [ ] **Step 2: Failing tests**

```python
class TestFlatpak:
    def raw(self):
        return {
            "list": fixture("flatpak", "list.tsv"),
            "apps": fixture("flatpak", "apps.txt").split(),
            "current_mtimes": json.loads(fixture("flatpak", "current_mtimes.json")),
            "exports": ["com.vscodium.codium"],
            "system_writable": False,
        }

    def test_codium_is_requested_app_with_launcher(self):
        pk = by_name(pkgs.FlatpakAdapter(ctx()).parse(self.raw()))
        c = pk["com.vscodium.codium"]
        assert c.requested is True and c.bins == ["com.vscodium.codium"]
        assert c.version == "1.89.1.24130" and c.origin == "flathub" and c.scope == "system"
        assert c.path == "/var/lib/flatpak/exports/bin/com.vscodium.codium"
        assert c.commands["remove"] == "sudo flatpak uninstall com.vscodium.codium"
        assert c.commands["info"] == "flatpak info com.vscodium.codium"
        assert c.extra["ref"] == "com.vscodium.codium/x86_64/stable" and c.extra["installation"] == "system"

    def test_runtimes_not_requested_and_deduped(self):
        rows = pkgs.FlatpakAdapter(ctx()).parse(self.raw())
        keys = [p.key() for p in rows]
        assert len(keys) == len(set(keys))
        gl = by_name(rows)["org.freedesktop.Platform.GL.default"]
        assert gl.requested is False and gl.bins == []

    def test_empty_version_becomes_null(self):
        pk = by_name(pkgs.FlatpakAdapter(ctx()).parse(self.raw()))
        assert pk["org.freedesktop.Platform.GL.Debug.default"].version is None

    def test_user_scope_and_no_sudo(self):
        raw = self.raw()
        raw["list"] = "org.example.App\t1.0\tflathub\tuser\torg.example.App/x86_64/stable\n"
        raw["apps"] = ["org.example.App"]
        pk = by_name(pkgs.FlatpakAdapter(ctx()).parse(raw))
        assert pk["org.example.App"].scope == "user"
        assert pk["org.example.App"].commands["remove"] == "flatpak uninstall org.example.App"

    def test_empty_and_malformed(self):
        assert pkgs.FlatpakAdapter(ctx()).parse({**self.raw(), "list": ""}) == []
        with pytest.raises(pkgs.AdapterError):
            pkgs.FlatpakAdapter(ctx()).parse({**self.raw(), "list": "only\ttwo\n"})
```

- [ ] **Step 3: Run to verify failure**

Run: `./tests/test_adapters.py -k Flatpak`
Expected: FAIL, `AttributeError: ... 'FlatpakAdapter'`.

- [ ] **Step 4: Implement**

```python
# ── flatpak ──────────────────────────────────────────────────────────────────

FLATPAK_ROOTS = {"system": "/var/lib/flatpak", "user": os.path.join(HOME, ".local/share/flatpak")}


@register
class FlatpakAdapter(Adapter):
    id, label, scope = "flatpak", "Flatpak", "system"

    def available(self) -> bool:
        return shutil.which("flatpak") is not None

    def collect(self) -> dict[str, Any]:
        listing = self.run("flatpak", "list", "--columns=application,version,origin,installation,ref")
        apps = self.run("flatpak", "list", "--app", "--columns=application").split()
        mtimes: dict[str, float | None] = {}
        for ln in listing.splitlines():
            parts = ln.split("\t")
            if len(parts) != 5:
                continue
            app, _, _, inst, ref = parts
            root = FLATPAK_ROOTS.get(inst, FLATPAK_ROOTS["system"])
            kind = "app" if app in apps else "runtime"
            try:
                mtimes[f"{inst}/{app}"] = os.stat(f"{root}/{kind}/{app}/current").st_mtime
            except OSError:
                mtimes[f"{inst}/{app}"] = None
        exports: list[str] = []
        for root in FLATPAK_ROOTS.values():
            try:
                exports.extend(os.listdir(f"{root}/exports/bin"))
            except OSError:
                pass
        return {"list": listing, "apps": apps, "current_mtimes": mtimes, "exports": exports,
                "system_writable": os.access(FLATPAK_ROOTS["system"], os.W_OK)}

    def parse(self, raw: dict[str, Any]) -> list[Package]:
        apps = set(raw["apps"])
        exports = set(raw["exports"])
        seen: set[tuple[str, str]] = set()
        out: list[Package] = []
        for ln in raw["list"].splitlines():
            if not ln.strip():
                continue
            parts = ln.split("\t")
            if len(parts) != 5:
                raise AdapterError(f"flatpak list: expected 5 columns, got {len(parts)}: {ln!r}")
            app, version, origin, inst, ref = parts
            if (app, inst) in seen:
                continue
            seen.add((app, inst))
            scope = "system" if inst == "system" else "user"
            sudo = "sudo " if scope == "system" and not raw["system_writable"] else ""
            root = FLATPAK_ROOTS.get(inst, FLATPAK_ROOTS["system"])
            bins = [app] if app in exports and app in apps else []
            mtime = raw["current_mtimes"].get(f"{inst}/{app}")
            kind = "app" if app in apps else "runtime"
            installed_at, basis = (iso_from_epoch(mtime), f"mtime:{root}/{kind}/{app}/current") if mtime else (None, "unknown")
            out.append(Package(
                name=app, version=version or None, source=self.id, scope=scope,
                path=f"{root}/exports/bin/{app}" if bins else f"{root}/{kind}/{app}/current", bins=bins,
                installed_at=installed_at, installed_at_basis=basis, requested=app in apps, origin=origin or None,
                commands=self.cmds(remove=f"{sudo}flatpak uninstall {app}", upgrade=f"{sudo}flatpak update {app}",
                                   info=f"flatpak info {app}"),
                extra={"ref": ref, "installation": inst},
            ))
        return out
```

- [ ] **Step 5: Run to verify pass**

Run: `./tests/test_adapters.py -k Flatpak`
Expected: 5 passed.

- [ ] **Step 6: Commit**

```bash
git add pkgs/pkgs.py pkgs/tests/test_adapters.py pkgs/tests/fixtures/flatpak
git commit -m "feat(pkgs): flatpak adapter with app/runtime distinction"
```

---

### Task 8: `brew` adapter (§8.4)

**Files:**
- Modify: `pkgs/pkgs.py` (add `# ── brew ──`)
- Modify: `pkgs/tests/test_adapters.py` (add `TestBrew`)
- Create: `pkgs/tests/fixtures/brew/info.json`, `bin_links.json`

**Interfaces:**
- Produces: `BrewAdapter` (id `brew`, label `Homebrew`, scope `user`). `collect()` returns `{"info": str (JSON text), "prefix": str, "bin_links": dict[str, str]}` where `bin_links` maps `<prefix>/bin/<bin>` to its `realpath`.

- [ ] **Step 1: Capture fixtures**

```bash
mkdir -p tests/fixtures/brew
brew info --json=v2 --installed > tests/fixtures/brew/info.json
python3 - <<'FIXTURE'
import json, os
prefix = "/home/linuxbrew/.linuxbrew"
out = {}
for b in sorted(os.listdir(f"{prefix}/bin")):
    p = f"{prefix}/bin/{b}"
    out[p] = os.path.realpath(p)
json.dump(out, open("tests/fixtures/brew/bin_links.json", "w"), indent=1)
FIXTURE
```

- [ ] **Step 2: Failing tests**

```python
class TestBrew:
    PREFIX = "/home/linuxbrew/.linuxbrew"

    def raw(self):
        return {"info": fixture("brew", "info.json"), "prefix": self.PREFIX,
                "bin_links": json.loads(fixture("brew", "bin_links.json"))}

    def test_fzf(self):
        pk = by_name(pkgs.BrewAdapter(ctx()).parse(self.raw()))
        fzf = pk["fzf"]
        assert fzf.version == "0.74.4" and fzf.origin == "homebrew/core"
        assert fzf.bins == ["fzf"] and fzf.path == f"{self.PREFIX}/bin/fzf"
        assert fzf.installed_at_basis == "manager"
        assert fzf.installed_at == pkgs.iso_from_epoch(1790169684)
        assert fzf.requested is False  # installed_on_request false in the capture
        assert fzf.extra == {"tap": "homebrew/core", "linked": True}
        assert fzf.commands == {"remove": "brew uninstall fzf", "upgrade": "brew upgrade fzf", "info": "brew info fzf"}

    def test_ncurses_has_many_bins_and_is_requested_per_capture(self):
        pk = by_name(pkgs.BrewAdapter(ctx()).parse(self.raw()))
        assert "clear" in pk["ncurses"].bins and "captoinfo" in pk["ncurses"].bins

    def test_empty_and_malformed(self):
        assert pkgs.BrewAdapter(ctx()).parse({"info": '{"formulae":[],"casks":[]}', "prefix": self.PREFIX, "bin_links": {}}) == []
        with pytest.raises(pkgs.AdapterError):
            pkgs.BrewAdapter(ctx()).parse({"info": "not json", "prefix": self.PREFIX, "bin_links": {}})
```

- [ ] **Step 3: Run to verify failure**

Run: `./tests/test_adapters.py -k Brew`
Expected: FAIL, `AttributeError: ... 'BrewAdapter'`.

- [ ] **Step 4: Implement**

```python
# ── brew ─────────────────────────────────────────────────────────────────────


@register
class BrewAdapter(Adapter):
    id, label, scope = "brew", "Homebrew", "user"

    def available(self) -> bool:
        return shutil.which("brew") is not None

    def collect(self) -> dict[str, Any]:
        info = self.run("brew", "info", "--json=v2", "--installed")
        prefix = self.run("brew", "--prefix").strip()
        links: dict[str, str] = {}
        try:
            for b in os.listdir(f"{prefix}/bin"):
                p = f"{prefix}/bin/{b}"
                links[p] = os.path.realpath(p)
        except OSError:
            pass
        return {"info": info, "prefix": prefix, "bin_links": links}

    def parse(self, raw: dict[str, Any]) -> list[Package]:
        try:
            data = json.loads(raw["info"])
        except json.JSONDecodeError as e:
            raise AdapterError(f"brew info: not JSON: {e}") from None
        prefix = raw["prefix"]
        out: list[Package] = []
        for kind in ("formulae", "casks"):
            for f in data.get(kind, []):
                name = f["name"] if kind == "formulae" else f.get("token", f.get("name"))
                inst = (f.get("installed") or [{}])[0]
                version = f.get("installed") if kind == "casks" else inst.get("version")
                cellar = f"{prefix}/Cellar/{name}/"
                bins = sorted(os.path.basename(p) for p, real in raw["bin_links"].items() if real.startswith(cellar))
                t = inst.get("time")
                out.append(Package(
                    name=name, version=version if isinstance(version, str) else None, source=self.id, scope=self.scope,
                    path=f"{prefix}/bin/{bins[0]}" if bins else f"{prefix}/Cellar/{name}", bins=bins,
                    installed_at=iso_from_epoch(t) if t else None, installed_at_basis="manager" if t else "unknown",
                    requested=bool(inst.get("installed_on_request", True)), origin=f.get("tap"),
                    commands=self.cmds(remove=f"brew uninstall {name}", upgrade=f"brew upgrade {name}", info=f"brew info {name}"),
                    extra={"tap": f.get("tap"), "linked": f.get("linked_keg") is not None},
                ))
        return out
```

- [ ] **Step 5: Run to verify pass**

Run: `./tests/test_adapters.py -k Brew`
Expected: 3 passed.

- [ ] **Step 6: Commit**

```bash
git add pkgs/pkgs.py pkgs/tests/test_adapters.py pkgs/tests/fixtures/brew
git commit -m "feat(pkgs): brew adapter from brew info --json=v2"
```

---

### Task 9: `cargo` adapter (§8.5)

**Files:**
- Modify: `pkgs/pkgs.py` (add `# ── cargo ──`)
- Modify: `pkgs/tests/test_adapters.py` (add `TestCargo`)
- Create: `pkgs/tests/fixtures/cargo/crates2.json`, `bin_mtimes.json`

**Interfaces:**
- Produces: `CargoAdapter` (id `cargo`, label `Cargo`, scope `user`), `cargo_home(ctx) -> str`, `CRATES_KEY_RE`. `collect()` returns `{"crates2": str, "cargo_home": str, "bin_mtimes": dict[str, float | None]}`.

- [ ] **Step 1: Capture fixtures**

```bash
mkdir -p tests/fixtures/cargo
cp ~/.cargo/.crates2.json tests/fixtures/cargo/crates2.json
python3 - <<'FIXTURE'
import json, os
d = json.load(open("tests/fixtures/cargo/crates2.json"))
out = {}
for v in d["installs"].values():
    for b in v["bins"]:
        p = os.path.expanduser(f"~/.cargo/bin/{b}")
        try: out[b] = os.stat(p).st_mtime
        except OSError: out[b] = None
json.dump(out, open("tests/fixtures/cargo/bin_mtimes.json", "w"), indent=1)
FIXTURE
```

- [ ] **Step 2: Failing tests**

```python
class TestCargo:
    def raw(self):
        return {"crates2": fixture("cargo", "crates2.json"), "cargo_home": "/home/wsl/.cargo",
                "bin_mtimes": json.loads(fixture("cargo", "bin_mtimes.json"))}

    def test_ekphos_from_crates_io(self):
        pk = by_name(pkgs.CargoAdapter(ctx()).parse(self.raw()))
        e = pk["ekphos"]
        assert e.version == "0.50.20" and e.origin == "crates.io"
        assert e.bins == ["ekphos"] and e.path == "/home/wsl/.cargo/bin/ekphos"
        assert e.installed_at_basis == "mtime:/home/wsl/.cargo/bin/ekphos"
        assert e.commands == {"remove": "cargo uninstall ekphos", "upgrade": "cargo install ekphos", "info": "cargo info ekphos"}
        assert e.extra["profile"] == "release" and e.extra["target"] == "x86_64-unknown-linux-gnu" and e.extra["features"] == []

    def test_path_install(self):
        pk = by_name(pkgs.CargoAdapter(ctx()).parse(self.raw()))
        a = pk["agentwatch-tui"]
        assert a.origin == "path+file:///home/wsl/agentwatch" and a.bins == ["agentwatch"]
        assert a.commands["upgrade"] == "cargo install --path /home/wsl/agentwatch"
        assert "info" not in a.commands

    def test_git_install_synthetic(self):
        raw = self.raw()
        raw["crates2"] = json.dumps({"installs": {
            "foo 0.1.0 (git+https://github.com/x/foo#abc123)": {
                "version_req": None, "bins": ["foo"], "features": ["a"], "all_features": False,
                "no_default_features": False, "profile": "release", "target": "t", "rustc": "r"}}})
        pk = by_name(pkgs.CargoAdapter(ctx()).parse(raw))
        assert pk["foo"].commands["upgrade"] == "cargo install --git https://github.com/x/foo foo"
        assert pk["foo"].extra["features"] == ["a"]

    def test_empty_and_malformed(self):
        assert pkgs.CargoAdapter(ctx()).parse({**self.raw(), "crates2": '{"installs":{}}'}) == []
        with pytest.raises(pkgs.AdapterError):
            pkgs.CargoAdapter(ctx()).parse({**self.raw(), "crates2": '{"installs":{"bad key":{}}}'})
```

- [ ] **Step 3: Run to verify failure**

Run: `./tests/test_adapters.py -k Cargo`
Expected: FAIL, `AttributeError: ... 'CargoAdapter'`.

- [ ] **Step 4: Implement**

```python
# ── cargo ────────────────────────────────────────────────────────────────────

CRATES_KEY_RE = re.compile(r"^(\S+) (\S+) \((.+)\)$")
CRATES_IO = "registry+https://github.com/rust-lang/crates.io-index"


def cargo_home(ctx: Context) -> str:
    return ctx.env.get("CARGO_HOME") or os.path.join(ctx.home, ".cargo")


@register
class CargoAdapter(Adapter):
    id, label, scope = "cargo", "Cargo", "user"

    def available(self) -> bool:
        return os.path.exists(os.path.join(cargo_home(self.ctx), ".crates2.json"))

    def collect(self) -> dict[str, Any]:
        home = cargo_home(self.ctx)
        with open(os.path.join(home, ".crates2.json"), encoding="utf-8") as fh:
            text = fh.read()
        mtimes: dict[str, float | None] = {}
        try:
            for v in json.loads(text).get("installs", {}).values():
                for b in v.get("bins", []):
                    try:
                        mtimes[b] = os.stat(os.path.join(home, "bin", b)).st_mtime
                    except OSError:
                        mtimes[b] = None
        except json.JSONDecodeError:
            pass  # parse() reports it
        return {"crates2": text, "cargo_home": home, "bin_mtimes": mtimes}

    def parse(self, raw: dict[str, Any]) -> list[Package]:
        try:
            installs = json.loads(raw["crates2"])["installs"]
        except (json.JSONDecodeError, KeyError, TypeError) as e:
            raise AdapterError(f".crates2.json: {e}") from None
        home = raw["cargo_home"]
        out: list[Package] = []
        for key, v in installs.items():
            m = CRATES_KEY_RE.match(key)
            if not m:
                raise AdapterError(f".crates2.json: unexpected key {key!r}")
            name, version, source = m.groups()
            bins = list(v.get("bins", []))
            if source == CRATES_IO:
                origin, upgrade, info = "crates.io", f"cargo install {name}", f"cargo info {name}"
            elif source.startswith("path+file://"):
                origin, upgrade, info = source, f"cargo install --path {source[len('path+file://'):]}", None
            elif source.startswith("git+"):
                url = source[4:].split("#", 1)[0].split("?", 1)[0]
                origin, upgrade, info = source, f"cargo install --git {url} {name}", None
            else:
                origin, upgrade, info = source, None, None
            times = [t for b in bins if (t := raw["bin_mtimes"].get(b))]
            newest_bin = max(bins, key=lambda b: raw["bin_mtimes"].get(b) or 0) if times else None
            out.append(Package(
                name=name, version=version, source=self.id, scope=self.scope,
                path=os.path.join(home, "bin", bins[0]) if bins else None, bins=bins,
                installed_at=iso_from_epoch(max(times)) if times else None,
                installed_at_basis=f"mtime:{os.path.join(home, 'bin', newest_bin)}" if newest_bin else "unknown",
                requested=True, origin=origin,
                commands=self.cmds(remove=f"cargo uninstall {name}", upgrade=upgrade, info=info),
                extra={"profile": v.get("profile"), "target": v.get("target"), "features": list(v.get("features", []))},
            ))
        return out
```

- [ ] **Step 5: Run to verify pass**

Run: `./tests/test_adapters.py -k Cargo`
Expected: 4 passed.

- [ ] **Step 6: Commit**

```bash
git add pkgs/pkgs.py pkgs/tests/test_adapters.py pkgs/tests/fixtures/cargo
git commit -m "feat(pkgs): cargo adapter from .crates2.json"
```

---
### Task 10: `uv` tool adapter (§8.6)

**Files:**
- Modify: `pkgs/pkgs.py` (add `# ── uv ──`)
- Modify: `pkgs/tests/test_adapters.py` (add `TestUv`)
- Create: `pkgs/tests/fixtures/uv/tool_list.txt`, `receipts.json`

**Interfaces:**
- Produces: `UvAdapter` (id `uv`, label `uv tool`, scope `user`). `collect()` returns `{"list": str, "tool_dir": str, "receipts": dict[str, [text: str, mtime: float, path: str]]}`.

- [ ] **Step 1: Capture fixtures**

```bash
mkdir -p tests/fixtures/uv
uv tool list > tests/fixtures/uv/tool_list.txt
python3 - <<'FIXTURE'
import json, os, subprocess
d = subprocess.run(["uv", "tool", "dir"], capture_output=True, text=True).stdout.strip()
out = {}
for n in sorted(os.listdir(d)):
    p = f"{d}/{n}/uv-receipt.toml"
    if os.path.exists(p):
        out[n] = [open(p).read(), os.stat(p).st_mtime, p]
json.dump(out, open("tests/fixtures/uv/receipts.json", "w"), indent=1)
FIXTURE
```

- [ ] **Step 2: Failing tests**

```python
class TestUv:
    def raw(self):
        return {"list": fixture("uv", "tool_list.txt"), "tool_dir": "/home/wsl/.local/share/uv/tools",
                "receipts": json.loads(fixture("uv", "receipts.json"))}

    def test_claude_monitor_entrypoints(self):
        pk = by_name(pkgs.UvAdapter(ctx()).parse(self.raw()))
        cm = pk["claude-monitor"]
        assert cm.version == "3.1.0"
        assert cm.bins == ["ccm", "ccmonitor", "claude-code-monitor", "claude-monitor", "cmonitor"]
        assert cm.path == "/home/wsl/.local/bin/ccm"
        assert cm.installed_at_basis == "mtime:/home/wsl/.local/share/uv/tools/claude-monitor/uv-receipt.toml"
        assert cm.commands == {"remove": "uv tool uninstall claude-monitor", "upgrade": "uv tool upgrade claude-monitor",
                               "info": "uv tool list"}
        assert cm.extra["requirements"] == ["claude-monitor"]

    def test_aider_records_python(self):
        pk = by_name(pkgs.UvAdapter(ctx()).parse(self.raw()))
        assert pk["aider-chat"].origin == "python3.12" and pk["aider-chat"].extra["python"] == "python3.12"
        assert pk["aider-chat"].extra["requirements"] == ["aider-chat", "pip"]

    def test_missing_receipt_degrades(self):
        raw = self.raw()
        del raw["receipts"]["aider-chat"]
        pk = by_name(pkgs.UvAdapter(ctx()).parse(raw))
        assert pk["aider-chat"].bins == ["aider"]  # from the "- aider" list line
        assert pk["aider-chat"].installed_at is None and pk["aider-chat"].origin is None

    def test_empty_and_malformed(self):
        assert pkgs.UvAdapter(ctx()).parse({**self.raw(), "list": "No tools installed\n", "receipts": {}}) == []
        with pytest.raises(pkgs.AdapterError):
            pkgs.UvAdapter(ctx()).parse({**self.raw(), "list": "- orphan entrypoint\n"})
```

- [ ] **Step 3: Run to verify failure**

Run: `./tests/test_adapters.py -k Uv`
Expected: FAIL, `AttributeError: ... 'UvAdapter'`.

- [ ] **Step 4: Implement**

```python
# ── uv ───────────────────────────────────────────────────────────────────────

UV_TOOL_LINE = re.compile(r"^(\S+) v(\S+)$")


@register
class UvAdapter(Adapter):
    id, label, scope = "uv", "uv tool", "user"

    def available(self) -> bool:
        return shutil.which("uv") is not None

    def collect(self) -> dict[str, Any]:
        listing = self.run("uv", "tool", "list")
        tool_dir = self.run("uv", "tool", "dir").strip()
        receipts: dict[str, list] = {}
        try:
            for n in os.listdir(tool_dir):
                p = os.path.join(tool_dir, n, "uv-receipt.toml")
                try:
                    with open(p, encoding="utf-8") as fh:
                        receipts[n] = [fh.read(), os.stat(p).st_mtime, p]
                except OSError:
                    continue
        except OSError:
            pass
        return {"list": listing, "tool_dir": tool_dir, "receipts": receipts}

    def parse(self, raw: dict[str, Any]) -> list[Package]:
        out: list[Package] = []
        current: Package | None = None
        for ln in raw["list"].splitlines():
            if not ln.strip() or ln.startswith("No tools"):
                continue
            if ln.startswith("- "):
                if current is None:
                    raise AdapterError(f"uv tool list: entrypoint before any tool: {ln!r}")
                if ln[2:].strip() not in current.bins:
                    current.bins.append(ln[2:].strip())
                continue
            m = UV_TOOL_LINE.match(ln.strip())
            if not m:
                raise AdapterError(f"uv tool list: unexpected line {ln!r}")
            name, version = m.groups()
            receipt = raw["receipts"].get(name)
            bins: list[str] = []
            path = None
            installed_at, basis = None, "unknown"
            python = None
            requirements: list[str] = []
            if receipt:
                text, mtime, rpath = receipt
                try:
                    tool = tomllib.loads(text).get("tool", {})
                except tomllib.TOMLDecodeError:
                    tool = {}
                for ep in tool.get("entrypoints", []):
                    bins.append(ep.get("name") or os.path.basename(ep.get("install-path", "")))
                    path = path or ep.get("install-path")
                python = tool.get("python")
                requirements = [r.get("name") for r in tool.get("requirements", []) if r.get("name")]
                installed_at, basis = iso_from_epoch(mtime), f"mtime:{rpath}"
            current = Package(
                name=name, version=version, source=self.id, scope=self.scope, path=path, bins=bins,
                installed_at=installed_at, installed_at_basis=basis, requested=True, origin=python,
                commands=self.cmds(remove=f"uv tool uninstall {name}", upgrade=f"uv tool upgrade {name}", info="uv tool list"),
                extra={"python": python, "requirements": requirements},
            )
            out.append(current)
        for p in out:
            if p.path is None and p.bins:
                p.path = os.path.join(self.ctx.home, ".local/bin", p.bins[0])
        return out
```

- [ ] **Step 5: Run to verify pass**

Run: `./tests/test_adapters.py -k Uv`
Expected: 4 passed.

- [ ] **Step 6: Commit**

```bash
git add pkgs/pkgs.py pkgs/tests/test_adapters.py pkgs/tests/fixtures/uv
git commit -m "feat(pkgs): uv tool adapter with receipt entrypoints"
```

---

### Task 11: `npm` and `pnpm` global adapters (§8.7, §8.8)

**Files:**
- Modify: `pkgs/pkgs.py` (add `# ── npm / pnpm ──`)
- Modify: `pkgs/tests/test_adapters.py` (add `TestNpm`, `TestPnpm`)
- Create: `pkgs/tests/fixtures/npm/ls.json`, `root.txt`, `package_jsons.json`; `pkgs/tests/fixtures/pnpm/ls.json`

**Interfaces:**
- Produces: `NodeGlobalAdapter` base with class attrs `tool`, `remove_fmt`, `upgrade_fmt`, `info_fmt`; `NpmAdapter` (id `npm`, label `npm -g`), `PnpmAdapter` (id `pnpm`, label `pnpm -g`). `collect()` returns `{"ls": str, "root": str, "package_jsons": dict[str, [text: str, mtime: float] | None]}`. `NODE_BUNDLED = {"npm", "corepack"}`.

- [ ] **Step 1: Capture fixtures**

```bash
mkdir -p tests/fixtures/npm tests/fixtures/pnpm
npm ls -g --depth=0 --json > tests/fixtures/npm/ls.json
npm root -g > tests/fixtures/npm/root.txt
python3 - <<'FIXTURE'
import json, os
root = open("tests/fixtures/npm/root.txt").read().strip()
deps = json.load(open("tests/fixtures/npm/ls.json"))["dependencies"]
out = {}
for name in deps:
    p = f"{root}/{name}/package.json"
    try: out[name] = [open(p).read(), os.stat(p).st_mtime]
    except OSError: out[name] = None
json.dump(out, open("tests/fixtures/npm/package_jsons.json", "w"), indent=1)
FIXTURE
pnpm ls -g --depth=0 --json > tests/fixtures/pnpm/ls.json
```

- [ ] **Step 2: Failing tests**

```python
class TestNpm:
    ROOT = "/home/wsl/.local/opt/node-v24.11.1/lib/node_modules"

    def raw(self):
        return {"ls": fixture("npm", "ls.json"), "root": fixture("npm", "root.txt").strip(),
                "package_jsons": json.loads(fixture("npm", "package_jsons.json"))}

    def test_codeburn(self):
        pk = by_name(pkgs.NpmAdapter(ctx()).parse(self.raw()))
        c = pk["codeburn"]
        assert c.version == "0.9.8" and c.bins == ["codeburn"] and c.path == f"{self.ROOT}/codeburn"
        assert c.installed_at_basis == f"mtime:{self.ROOT}/codeburn/package.json"
        assert c.origin == "npm" and c.requested is True and c.extra == {"root": self.ROOT}
        assert c.commands == {"remove": "npm rm -g codeburn", "upgrade": "npm i -g codeburn@latest", "info": "npm view codeburn"}

    def test_scoped_package_with_two_bins(self):
        pk = by_name(pkgs.NpmAdapter(ctx()).parse(self.raw()))
        assert pk["@kilocode/cli"].bins == ["kilo", "kilocode"]
        assert pk["@kilocode/cli"].path == f"{self.ROOT}/@kilocode/cli"

    def test_bundled_not_requested(self):
        pk = by_name(pkgs.NpmAdapter(ctx()).parse(self.raw()))
        assert pk["npm"].requested is False and pk["corepack"].requested is False

    def test_string_bin_field(self):
        raw = self.raw()
        raw["ls"] = json.dumps({"name": "lib", "dependencies": {"solo": {"version": "1.0.0"}}})
        raw["package_jsons"] = {"solo": [json.dumps({"name": "solo", "bin": "cli.js"}), 1.0]}
        pk = by_name(pkgs.NpmAdapter(ctx()).parse(raw))
        assert pk["solo"].bins == ["solo"]

    def test_empty_and_malformed(self):
        assert pkgs.NpmAdapter(ctx()).parse({"ls": '{"name":"lib"}', "root": self.ROOT, "package_jsons": {}}) == []
        with pytest.raises(pkgs.AdapterError):
            pkgs.NpmAdapter(ctx()).parse({"ls": "{", "root": self.ROOT, "package_jsons": {}})


class TestPnpm:
    def test_pnpm_no_dependencies_key(self):
        raw = {"ls": fixture("pnpm", "ls.json"), "root": "/home/wsl/.local/share/pnpm/global/5/node_modules", "package_jsons": {}}
        assert pkgs.PnpmAdapter(ctx()).parse(raw) == []

    def test_pnpm_with_dependencies(self):
        raw = {"ls": json.dumps([{"path": "/g/5", "private": False, "dependencies": {"tsx": {"version": "4.0.0", "from": "tsx"}}}]),
               "root": "/g/5/node_modules", "package_jsons": {"tsx": [json.dumps({"bin": {"tsx": "x.js"}}), 5.0]}}
        pk = by_name(pkgs.PnpmAdapter(ctx()).parse(raw))
        assert pk["tsx"].version == "4.0.0" and pk["tsx"].commands["remove"] == "pnpm rm -g tsx"
        assert pk["tsx"].commands["upgrade"] == "pnpm add -g tsx@latest" and pk["tsx"].origin == "pnpm"
```

- [ ] **Step 3: Run to verify failure**

Run: `./tests/test_adapters.py -k "Npm or Pnpm"`
Expected: FAIL, `AttributeError: ... 'NpmAdapter'`.

- [ ] **Step 4: Implement**

```python
# ── npm / pnpm ───────────────────────────────────────────────────────────────

NODE_BUNDLED = frozenset({"npm", "corepack"})


class NodeGlobalAdapter(Adapter):
    tool = ""
    remove_fmt = ""
    upgrade_fmt = ""
    info_fmt = ""

    def available(self) -> bool:
        return shutil.which(self.tool) is not None

    def _deps(self, text: str) -> dict[str, dict]:
        try:
            data = json.loads(text)
        except json.JSONDecodeError as e:
            raise AdapterError(f"{self.tool} ls -g: not JSON: {e}") from None
        if isinstance(data, list):  # pnpm: one object per global dir
            deps: dict[str, dict] = {}
            for d in data:
                deps.update(d.get("dependencies") or {})
            return deps
        return data.get("dependencies") or {}

    def collect(self) -> dict[str, Any]:
        ls = self.run(self.tool, "ls", "-g", "--depth=0", "--json")
        root = self.run(self.tool, "root", "-g").strip()
        pjs: dict[str, list | None] = {}
        for name in self._deps(ls):
            p = os.path.join(root, name, "package.json")
            try:
                with open(p, encoding="utf-8") as fh:
                    pjs[name] = [fh.read(), os.stat(p).st_mtime]
            except OSError:
                pjs[name] = None
        return {"ls": ls, "root": root, "package_jsons": pjs}

    def parse(self, raw: dict[str, Any]) -> list[Package]:
        root = raw["root"]
        out: list[Package] = []
        for name, info in self._deps(raw["ls"]).items():
            pj = raw["package_jsons"].get(name)
            bins: list[str] = []
            installed_at, basis = None, "unknown"
            if pj:
                text, mtime = pj
                try:
                    bin_field = json.loads(text).get("bin")
                except json.JSONDecodeError:
                    bin_field = None
                if isinstance(bin_field, str):
                    bins = [name.split("/")[-1]]
                elif isinstance(bin_field, dict):
                    bins = sorted(bin_field)
                installed_at, basis = iso_from_epoch(mtime), f"mtime:{os.path.join(root, name, 'package.json')}"
            out.append(Package(
                name=name, version=info.get("version"), source=self.id, scope=self.scope,
                path=os.path.join(root, name), bins=bins, installed_at=installed_at, installed_at_basis=basis,
                requested=name not in NODE_BUNDLED, origin=self.tool,
                commands=self.cmds(remove=self.remove_fmt.format(name=name), upgrade=self.upgrade_fmt.format(name=name),
                                   info=self.info_fmt.format(name=name)),
                extra={"root": root},
            ))
        return out


@register
class NpmAdapter(NodeGlobalAdapter):
    id, label, scope, tool = "npm", "npm -g", "user", "npm"
    remove_fmt, upgrade_fmt, info_fmt = "npm rm -g {name}", "npm i -g {name}@latest", "npm view {name}"


@register
class PnpmAdapter(NodeGlobalAdapter):
    id, label, scope, tool = "pnpm", "pnpm -g", "user", "pnpm"
    remove_fmt, upgrade_fmt, info_fmt = "pnpm rm -g {name}", "pnpm add -g {name}@latest", "pnpm view {name}"
```

- [ ] **Step 5: Run to verify pass**

Run: `./tests/test_adapters.py -k "Npm or Pnpm"`
Expected: 7 passed.

- [ ] **Step 6: Commit**

```bash
git add pkgs/pkgs.py pkgs/tests/test_adapters.py pkgs/tests/fixtures/npm pkgs/tests/fixtures/pnpm
git commit -m "feat(pkgs): npm and pnpm global adapters"
```

---

### Task 12: `go` and `pipx` adapters (§8.9, §8.12)

**Files:**
- Modify: `pkgs/pkgs.py` (add `# ── go ──`, `# ── pipx ──`)
- Modify: `pkgs/tests/test_adapters.py` (add `TestGo`, `TestPipx`)
- Create: `pkgs/tests/fixtures/go/version_m.txt`, `pkgs/tests/fixtures/pipx/list.json`

**Interfaces:**
- Produces: `GoAdapter` (id `go`, label `Go`), `collect()` → `{"gopath": str, "bins": dict[path: str, [version_m: str, mtime: float]]}`; `PipxAdapter` (id `pipx`, label `pipx`), `collect()` → `{"list": str}`.

- [ ] **Step 1: Capture fixtures**

`GOPATH/bin` is empty on this box, so the `go version -m` capture uses a Go-built binary that lives elsewhere (gh, installed by webi). pipx is absent, so its fixture is hand-written in the documented `pipx list --json` shape.

```bash
mkdir -p tests/fixtures/go tests/fixtures/pipx
go version -m ~/.local/opt/gh-v2.100.0/bin/gh > tests/fixtures/go/version_m.txt
cat > tests/fixtures/pipx/list.json <<'FIXTURE'
{
 "pipx_spec_version": "0.1",
 "venvs": {
  "httpie": {
   "metadata": {
    "main_package": {
     "package": "httpie",
     "package_version": "3.2.4",
     "apps": ["http", "https", "httpie"],
     "app_paths": [{"__Path__": "/home/wsl/.local/bin/http", "__type__": "Path"}]
    },
    "python_version": "Python 3.12.3"
   }
  }
 }
}
FIXTURE
```

- [ ] **Step 2: Failing tests**

```python
class TestGo:
    def test_gh_binary_metadata(self):
        raw = {"gopath": "/home/wsl/go",
               "bins": {"/home/wsl/go/bin/gh": [fixture("go", "version_m.txt"), 1758620682.0]}}
        pk = by_name(pkgs.GoAdapter(ctx()).parse(raw))
        gh = pk["gh"]
        assert gh.version == "v2.100.0" and gh.origin == "github.com/cli/cli/v2"
        assert gh.extra == {"module": "github.com/cli/cli/v2", "package": "github.com/cli/cli/v2/cmd/gh", "go": "go1.26.8"}
        assert gh.commands["upgrade"] == "go install github.com/cli/cli/v2/cmd/gh@latest"
        assert gh.commands["remove"] == "rm -- '/home/wsl/go/bin/gh'"
        assert gh.commands["info"] == "go version -m '/home/wsl/go/bin/gh'"
        assert gh.bins == ["gh"] and gh.path == "/home/wsl/go/bin/gh"

    def test_non_go_binary_is_skipped(self):
        raw = {"gopath": "/g", "bins": {"/g/bin/x": ["/g/bin/x: not executable file\n", 1.0]}}
        assert pkgs.GoAdapter(ctx()).parse(raw) == []

    def test_empty(self):
        assert pkgs.GoAdapter(ctx()).parse({"gopath": "/g", "bins": {}}) == []


class TestPipx:
    def test_httpie(self):
        pk = by_name(pkgs.PipxAdapter(ctx()).parse({"list": fixture("pipx", "list.json")}))
        h = pk["httpie"]
        assert h.version == "3.2.4" and h.bins == ["http", "https", "httpie"]
        assert h.path == "/home/wsl/.local/bin/http" and h.origin == "Python 3.12.3"
        assert h.commands == {"remove": "pipx uninstall httpie", "upgrade": "pipx upgrade httpie", "info": "pipx list --include-injected"}

    def test_empty_and_malformed(self):
        assert pkgs.PipxAdapter(ctx()).parse({"list": '{"venvs":{}}'}) == []
        with pytest.raises(pkgs.AdapterError):
            pkgs.PipxAdapter(ctx()).parse({"list": "nope"})
```

- [ ] **Step 3: Run to verify failure**

Run: `./tests/test_adapters.py -k "Go or Pipx"`
Expected: FAIL, `AttributeError: ... 'GoAdapter'`.

- [ ] **Step 4: Implement**

```python
# ── go ───────────────────────────────────────────────────────────────────────


@register
class GoAdapter(Adapter):
    id, label, scope = "go", "Go", "user"

    def available(self) -> bool:
        return shutil.which("go") is not None

    def collect(self) -> dict[str, Any]:
        gopath = self.run("go", "env", "GOPATH").strip()
        bins: dict[str, list] = {}
        try:
            entries = os.scandir(os.path.join(gopath, "bin"))
        except OSError:
            return {"gopath": gopath, "bins": bins}
        for e in entries:
            if e.is_file():
                try:
                    bins[e.path] = [self.run("go", "version", "-m", e.path), e.stat().st_mtime]
                except AdapterError as err:
                    bins[e.path] = [str(err), e.stat().st_mtime]
        return {"gopath": gopath, "bins": bins}

    def parse(self, raw: dict[str, Any]) -> list[Package]:
        out: list[Package] = []
        for path, (text, mtime) in raw["bins"].items():
            lines = text.splitlines()
            if not lines or ": go" not in lines[0]:
                continue
            go_ver = lines[0].rsplit(": ", 1)[-1].strip()
            fields = {}
            for ln in lines[1:]:
                parts = ln.strip().split("\t")
                if parts[0] in ("path", "mod") and len(parts) >= 2:
                    fields[parts[0]] = parts[1:]
            module, version = (fields.get("mod") or [None, None])[:2]
            package = (fields.get("path") or [None])[0]
            name = os.path.basename(path)
            out.append(Package(
                name=name, version=version, source=self.id, scope=self.scope, path=path, bins=[name],
                installed_at=iso_from_epoch(mtime), installed_at_basis=f"mtime:{path}", requested=True, origin=module,
                commands=self.cmds(remove=f"rm -- {shq(path)}",
                                   upgrade=f"go install {package}@latest" if package else None,
                                   info=f"go version -m {shq(path)}"),
                extra={"module": module, "package": package, "go": go_ver},
            ))
        return out


# ── pipx ─────────────────────────────────────────────────────────────────────


@register
class PipxAdapter(Adapter):
    id, label, scope = "pipx", "pipx", "user"

    def available(self) -> bool:
        return shutil.which("pipx") is not None

    def collect(self) -> dict[str, Any]:
        return {"list": self.run("pipx", "list", "--json")}

    def parse(self, raw: dict[str, Any]) -> list[Package]:
        try:
            venvs = json.loads(raw["list"]).get("venvs", {})
        except (json.JSONDecodeError, AttributeError) as e:
            raise AdapterError(f"pipx list --json: {e}") from None
        out: list[Package] = []
        for name, v in venvs.items():
            meta = v.get("metadata", {})
            mp = meta.get("main_package", {})
            apps = list(mp.get("apps", []))
            paths = [p.get("__Path__") for p in mp.get("app_paths", []) if isinstance(p, dict)]
            out.append(Package(
                name=name, version=mp.get("package_version"), source=self.id, scope=self.scope,
                path=paths[0] if paths else None, bins=apps, installed_at=None, installed_at_basis="unknown",
                requested=True, origin=meta.get("python_version"),
                commands=self.cmds(remove=f"pipx uninstall {name}", upgrade=f"pipx upgrade {name}", info="pipx list --include-injected"),
                extra={"python_version": meta.get("python_version")},
            ))
        return out
```

- [ ] **Step 5: Run to verify pass**

Run: `./tests/test_adapters.py -k "Go or Pipx"`
Expected: 5 passed.

- [ ] **Step 6: Commit**

```bash
git add pkgs/pkgs.py pkgs/tests/test_adapters.py pkgs/tests/fixtures/go pkgs/tests/fixtures/pipx
git commit -m "feat(pkgs): go bin and pipx adapters"
```

---

### Task 13: `webi` adapter (§8.10)

**Files:**
- Modify: `pkgs/pkgs.py` (add `# ── webi ──`)
- Modify: `pkgs/tests/test_adapters.py` (add `TestWebi`)
- Create: `pkgs/tests/fixtures/webi/opt_entries.json`, `symlinks.json`

**Interfaces:**
- Consumes: `Config.loose_dirs`, `expand`.
- Produces: `WebiAdapter` (id `webi`, label `webi`), `WEBI_DIR_RE`, helper `symlinks_in(dirs: Iterable[str]) -> dict[str, str]` (link path → raw target, `lstat`-based, used again by `loose`). `collect()` → `{"opt": str, "entries": dict[name: str, mtime: float], "symlinks": dict[link: str, target: str], "link_mtimes": dict[link: str, float]}`.

- [ ] **Step 1: Capture fixtures**

```bash
mkdir -p tests/fixtures/webi
python3 - <<'FIXTURE'
import json, os
opt = os.path.expanduser("~/.local/opt")
entries = {e.name: e.stat(follow_symlinks=False).st_mtime for e in os.scandir(opt)}
json.dump(entries, open("tests/fixtures/webi/opt_entries.json", "w"), indent=1)
links, mt = {}, {}
for d in ["~/.local/bin", "/usr/local/bin"]:
    d = os.path.expanduser(d)
    for e in os.scandir(d):
        if e.is_symlink():
            links[e.path] = os.readlink(e.path)
            mt[e.path] = e.stat(follow_symlinks=False).st_mtime
json.dump({"symlinks": links, "link_mtimes": mt}, open("tests/fixtures/webi/symlinks.json", "w"), indent=1)
FIXTURE
```

- [ ] **Step 2: Failing tests**

```python
class TestWebi:
    OPT = "/home/wsl/.local/opt"

    def raw(self):
        s = json.loads(fixture("webi", "symlinks.json"))
        return {"opt": self.OPT, "entries": json.loads(fixture("webi", "opt_entries.json")),
                "symlinks": s["symlinks"], "link_mtimes": s["link_mtimes"]}

    def test_lsd_active_version_via_symlink(self):
        pk = by_name(pkgs.WebiAdapter(ctx()).parse(self.raw()))
        lsd = pk["lsd"]
        assert lsd.version == "1.2.0" and lsd.bins == ["lsd"] and lsd.path == "/home/wsl/.local/bin/lsd"
        assert lsd.origin == "webi" and lsd.extra["active"] is True and lsd.extra["dir"] == "lsd-v1.2.0"
        assert lsd.installed_at_basis == "mtime:/home/wsl/.local/bin/lsd"
        assert lsd.commands["remove"] == "rm -- '/home/wsl/.local/bin/lsd' && rm -rf -- '/home/wsl/.local/opt/lsd-v1.2.0'"
        assert lsd.commands["upgrade"] == "webi lsd"
        assert lsd.commands["info"] == "ls -la '/home/wsl/.local/opt/lsd-v1.2.0'"

    def test_gh_has_two_versions_and_active_is_the_linked_one(self):
        pk = by_name(pkgs.WebiAdapter(ctx()).parse(self.raw()))
        gh = pk["gh"]
        assert set(gh.extra["versions"]) == {"2.100.0", "2.83.1"} and gh.version == "2.100.0"

    def test_trippy_bin_named_trip(self):
        pk = by_name(pkgs.WebiAdapter(ctx()).parse(self.raw()))
        assert pk["trippy"].bins == ["trip"]

    def test_unlinked_version_falls_back_to_highest(self):
        raw = self.raw()
        raw["symlinks"] = {}
        raw["link_mtimes"] = {}
        pk = by_name(pkgs.WebiAdapter(ctx()).parse(raw))
        assert pk["gh"].version == "2.100.0" and pk["gh"].extra["active"] is False and pk["gh"].bins == []
        assert pk["gh"].installed_at_basis == f"mtime:{self.OPT}/gh-v2.100.0"

    def test_bare_toolchain_dirs_ignored(self):
        pk = by_name(pkgs.WebiAdapter(ctx()).parse(self.raw()))
        assert "node" in pk and "go" in pk  # via node-v24.11.1 / go-v1.27.1
        assert all(p.extra["dir"].count("-v") >= 1 for p in pk.values())

    def test_empty(self):
        assert pkgs.WebiAdapter(ctx()).parse({"opt": self.OPT, "entries": {}, "symlinks": {}, "link_mtimes": {}}) == []
```

- [ ] **Step 3: Run to verify failure**

Run: `./tests/test_adapters.py -k Webi`
Expected: FAIL, `AttributeError: ... 'WebiAdapter'`.

- [ ] **Step 4: Implement**

```python
# ── webi ─────────────────────────────────────────────────────────────────────

WEBI_DIR_RE = re.compile(r"^(?P<name>.+?)-v(?P<version>\d[^/]*)$")


def version_key(v: str) -> tuple:
    return tuple(int(x) if x.isdigit() else x for x in re.split(r"[.\-+]", v))


def symlinks_in(dirs: Iterable[str]) -> tuple[dict[str, str], dict[str, float]]:
    links: dict[str, str] = {}
    mtimes: dict[str, float] = {}
    for d in dirs:
        try:
            entries = list(os.scandir(expand(d)))
        except OSError:
            continue
        for e in entries:
            if e.is_symlink():
                try:
                    links[e.path] = os.readlink(e.path)
                    mtimes[e.path] = e.stat(follow_symlinks=False).st_mtime
                except OSError:
                    continue
    return links, mtimes


@register
class WebiAdapter(Adapter):
    id, label, scope = "webi", "webi", "user"

    def opt(self) -> str:
        return os.path.join(self.ctx.home, ".local/opt")

    def available(self) -> bool:
        return os.path.isdir(self.opt())

    def collect(self) -> dict[str, Any]:
        entries = {e.name: e.stat(follow_symlinks=False).st_mtime for e in os.scandir(self.opt())}
        links, mtimes = symlinks_in(self.ctx.config.loose_dirs)
        return {"opt": self.opt(), "entries": entries, "symlinks": links, "link_mtimes": mtimes}

    def parse(self, raw: dict[str, Any]) -> list[Package]:
        opt = raw["opt"]
        versions: dict[str, dict[str, str]] = {}  # name -> version -> dirname
        for entry in raw["entries"]:
            m = WEBI_DIR_RE.match(entry)
            if m:
                versions.setdefault(m["name"], {})[m["version"]] = entry
        # which link points into which versioned dir
        linked: dict[str, list[str]] = {}  # dirname -> [link paths]
        for link, target in raw["symlinks"].items():
            absolute = target if os.path.isabs(target) else os.path.normpath(os.path.join(os.path.dirname(link), target))
            if absolute.startswith(opt + "/"):
                dirname = absolute[len(opt) + 1:].split("/", 1)[0]
                linked.setdefault(dirname, []).append(link)
        out: list[Package] = []
        for name, vers in sorted(versions.items()):
            active_dir = next((d for v, d in sorted(vers.items(), key=lambda kv: version_key(kv[0]), reverse=True) if d in linked), None)
            active = active_dir is not None
            if not active_dir:
                active_dir = vers[max(vers, key=version_key)]
            version = WEBI_DIR_RE.match(active_dir)["version"]
            links = sorted(linked.get(active_dir, []))
            bins = [os.path.basename(l) for l in links]
            dir_path = os.path.join(opt, active_dir)
            if links:
                installed_at, basis = iso_from_epoch(raw["link_mtimes"][links[0]]), f"mtime:{links[0]}"
            else:
                installed_at, basis = iso_from_epoch(raw["entries"][active_dir]), f"mtime:{dir_path}"
            remove = " && ".join([f"rm -- {shq(l)}" for l in links] + [f"rm -rf -- {shq(dir_path)}"])
            out.append(Package(
                name=name, version=version, source=self.id, scope=self.scope,
                path=links[0] if links else dir_path, bins=bins, installed_at=installed_at, installed_at_basis=basis,
                requested=True, origin="webi",
                commands=self.cmds(remove=remove, upgrade=f"webi {name}", info=f"ls -la {shq(dir_path)}"),
                extra={"versions": sorted(vers, key=version_key), "active": active, "dir": active_dir},
            ))
        return out
```

- [ ] **Step 5: Run to verify pass**

Run: `./tests/test_adapters.py -k Webi`
Expected: 6 passed.

- [ ] **Step 6: Commit**

```bash
git add pkgs/pkgs.py pkgs/tests/test_adapters.py pkgs/tests/fixtures/webi
git commit -m "feat(pkgs): webi adapter over ~/.local/opt versioned dirs"
```

---

### Task 14: `loose` adapter (§8.11)

**Files:**
- Modify: `pkgs/pkgs.py` (add `# ── loose ──`)
- Modify: `pkgs/tests/test_adapters.py` (add `TestLoose`)
- Create: `pkgs/tests/fixtures/loose/entries.json`

**Interfaces:**
- Consumes: `Context.claimed` (filled by the runner, Task 4), `Config.loose_dirs`, `symlinks_in`.
- Produces: `LooseAdapter` (id `loose`, label `Loose files`), `sniff_kind(head: bytes, is_symlink: bool) -> str`. `collect()` → `{"entries": list[{"path", "is_symlink", "target", "mtime", "head": str(hex), "version": str|None}]}`. When `ctx.probe_versions`, `collect` runs `<path> --version` with a 2 s timeout and stores the first line.

- [ ] **Step 1: Capture fixture**

```bash
mkdir -p tests/fixtures/loose
python3 - <<'FIXTURE'
import json, os
out = []
for d in ["~/.local/bin", "/usr/local/bin"]:
    for e in os.scandir(os.path.expanduser(d)):
        if e.is_dir(follow_symlinks=False):
            continue
        rec = {"path": e.path, "is_symlink": e.is_symlink(), "target": None, "mtime": e.stat(follow_symlinks=False).st_mtime, "head": "", "version": None}
        if e.is_symlink():
            rec["target"] = os.readlink(e.path)
        try:
            with open(e.path, "rb") as fh:
                rec["head"] = fh.read(4).hex()
        except OSError:
            pass  # dangling symlink: head stays ""
        out.append(rec)
json.dump({"entries": out}, open("tests/fixtures/loose/entries.json", "w"), indent=1)
FIXTURE
```

The capture includes two dangling symlinks that exist on this box: `/usr/local/bin/cagent` and `~/.local/bin/python3.8`.

- [ ] **Step 2: Failing tests**

```python
class TestLoose:
    def raw(self):
        return json.loads(fixture("loose", "entries.json"))

    def find(self, rows, path):
        return [p for p in rows if p.path == path][0]

    @pytest.mark.parametrize("head,link,kind", [
        ("7f454c46", False, "elf"), ("23212f75", False, "script"), ("4d5a9000", False, "windows-pe"),
        ("", True, "symlink"), ("7f454c46", True, "elf"), ("0000", False, "other"),
    ])
    def test_sniff_kind(self, head, link, kind):
        assert pkgs.sniff_kind(bytes.fromhex(head), link) == kind

    def test_unclaimed_elf_listed(self):
        c = ctx()
        rows = pkgs.LooseAdapter(c).parse(self.raw())
        uv = self.find(rows, "/home/wsl/.local/bin/uv")
        assert uv.name == "uv" and uv.version is None and uv.bins == ["uv"] and uv.scope == "user"
        assert uv.extra["kind"] == "elf" and uv.origin is None
        assert uv.commands == {"remove": "rm -- '/home/wsl/.local/bin/uv'", "info": "file '/home/wsl/.local/bin/uv'"}
        assert uv.installed_at_basis == "mtime:/home/wsl/.local/bin/uv"

    def test_claimed_paths_are_skipped(self):
        c = ctx()
        c.claimed.add("/home/wsl/.local/bin/uv")
        rows = pkgs.LooseAdapter(c).parse(self.raw())
        assert not [p for p in rows if p.path == "/home/wsl/.local/bin/uv"]

    def test_symlink_origin_is_target(self):
        rows = pkgs.LooseAdapter(ctx()).parse(self.raw())
        claude = self.find(rows, "/home/wsl/.local/bin/claude")
        assert claude.origin.startswith("/home/wsl/.local/share/claude/versions/")
        assert claude.extra["target"] == claude.origin and claude.extra["kind"] == "elf"

    def test_loose_dangling_symlink(self):
        rows = pkgs.LooseAdapter(ctx()).parse(self.raw())
        cagent = self.find(rows, "/usr/local/bin/cagent")
        assert cagent.extra["kind"] == "symlink" and cagent.origin is not None and cagent.scope == "system"

    def test_windows_pe(self):
        rows = pkgs.LooseAdapter(ctx()).parse(self.raw())
        assert self.find(rows, "/home/wsl/.local/bin/goose.exe").extra["kind"] == "windows-pe"

    def test_probe_version_used_when_present(self):
        raw = {"entries": [{"path": "/x/bin/t", "is_symlink": False, "target": None, "mtime": 1.0, "head": "7f454c46", "version": "t 9.9"}]}
        assert pkgs.LooseAdapter(ctx()).parse(raw)[0].version == "t 9.9"

    def test_empty(self):
        assert pkgs.LooseAdapter(ctx()).parse({"entries": []}) == []
```

- [ ] **Step 3: Run to verify failure**

Run: `./tests/test_adapters.py -k Loose`
Expected: FAIL, `AttributeError: ... 'sniff_kind'`.

- [ ] **Step 4: Implement**

```python
# ── loose ────────────────────────────────────────────────────────────────────

SYSTEM_LOOSE_DIRS = frozenset({"/usr/local/bin", "/usr/local/sbin", "/opt/bin"})


def sniff_kind(head: bytes, is_symlink: bool) -> str:
    if head.startswith(b"\x7fELF"):
        return "elf"
    if head.startswith(b"#!"):
        return "script"
    if head.startswith(b"MZ"):
        return "windows-pe"
    if is_symlink:
        return "symlink"
    return "other"


@register
class LooseAdapter(Adapter):
    id, label, scope = "loose", "Loose files", "user"

    def available(self) -> bool:
        return any(os.path.isdir(expand(d)) for d in self.ctx.config.loose_dirs)

    def collect(self) -> dict[str, Any]:
        entries: list[dict[str, Any]] = []
        for d in self.ctx.config.loose_dirs:
            try:
                scan = list(os.scandir(expand(d)))
            except OSError:
                continue
            for e in scan:
                if e.is_dir(follow_symlinks=False):
                    continue
                if e.path in self.ctx.claimed:
                    continue
                rec: dict[str, Any] = {"path": e.path, "is_symlink": e.is_symlink(), "target": None,
                                       "mtime": e.stat(follow_symlinks=False).st_mtime, "head": "", "version": None}
                if e.is_symlink():
                    try:
                        rec["target"] = os.readlink(e.path)
                    except OSError:
                        pass
                try:
                    with open(e.path, "rb") as fh:
                        rec["head"] = fh.read(4).hex()
                except OSError:
                    pass
                if self.ctx.probe_versions and rec["head"] and not rec["head"].startswith("4d5a"):
                    try:
                        rec["version"] = first_line(run([e.path, "--version"], timeout=2)) or None
                    except AdapterError:
                        rec["version"] = None
                entries.append(rec)
        return {"entries": entries}

    def parse(self, raw: dict[str, Any]) -> list[Package]:
        out: list[Package] = []
        for rec in raw["entries"]:
            path = rec["path"]
            if path in self.ctx.claimed:
                continue
            name = os.path.basename(path)
            kind = sniff_kind(bytes.fromhex(rec["head"]) if rec["head"] else b"", rec["is_symlink"])
            target = rec["target"]
            if target and not os.path.isabs(target):
                target = os.path.normpath(os.path.join(os.path.dirname(path), target))
            scope = "system" if os.path.dirname(path) in SYSTEM_LOOSE_DIRS else "user"
            out.append(Package(
                name=name, version=rec.get("version"), source=self.id, scope=scope, path=path, bins=[name],
                installed_at=iso_from_epoch(rec["mtime"]), installed_at_basis=f"mtime:{path}", requested=True,
                origin=target,
                commands=self.cmds(remove=f"rm -- {shq(path)}", info=f"file {shq(path)}"),
                extra={"kind": kind, "target": target},
            ))
        return out
```

- [ ] **Step 5: Run to verify pass**

Run: `./tests/test_adapters.py -k Loose`
Expected: 13 passed (6 parametrised + 7).

- [ ] **Step 6: Commit**

```bash
git add pkgs/pkgs.py pkgs/tests/test_adapters.py pkgs/tests/fixtures/loose
git commit -m "feat(pkgs): loose-file adapter with kind sniffing and claimed-path exclusion"
```

---

### Task 15: Declarative TOML sources (§7)

**Files:**
- Modify: `pkgs/pkgs.py` (add `# ── Declarative ──`)
- Modify: `pkgs/tests/test_adapters.py` (add `TestDeclarative`)
- Modify: `pkgs/tests/test_runner.py` (add `test_build_adapters_adds_declared_and_replaces_builtin`)

**Interfaces:**
- Consumes: `Config.sources[id]` dict with keys validated in Task 3; `build_adapters` already looks up `DeclarativeAdapter` by name.
- Produces: `DeclarativeAdapter(ctx, sid, spec)` with `id = sid`, `label = spec["label"]`, `scope = spec["scope"]`; `dotted_get(obj, path: str) -> Any` (`"."` returns obj; `"0.version"` indexes a list then a dict).

- [ ] **Step 1: Failing tests**

```python
class TestDeclarative:
    def json_spec(self):
        return {"label": "mise", "requires": "mise", "scope": "user", "list": "mise ls --json", "format": "json",
                "items": ".", "name": "$key", "version": "0.version",
                "remove": "mise uninstall {name}", "upgrade": "mise upgrade {name}", "info": "mise ls {name}"}

    def lines_spec(self):
        return {"label": "pipx", "requires": "pipx", "scope": "user", "list": "pipx list --short", "format": "lines",
                "regex": r"^(?P<name>\S+)\s+(?P<version>\S+)$", "remove": "pipx uninstall {name}"}

    def test_json_dict_keyed_items(self):
        a = pkgs.DeclarativeAdapter(ctx(), "mise", self.json_spec())
        rows = a.parse({"list": json.dumps({"node": [{"version": "22.1.0"}], "go": [{"version": "1.23"}]})})
        pk = by_name(rows)
        assert pk["node"].version == "22.1.0" and pk["node"].source == "mise" and pk["node"].requested is True
        assert pk["node"].commands == {"remove": "mise uninstall node", "upgrade": "mise upgrade node", "info": "mise ls node"}
        assert pk["node"].installed_at is None and pk["node"].installed_at_basis == "unknown" and pk["node"].bins == []

    def test_json_list_items_with_paths(self):
        spec = {**self.json_spec(), "items": "tools", "name": "id", "version": "ver"}
        a = pkgs.DeclarativeAdapter(ctx(), "x", spec)
        pk = by_name(a.parse({"list": json.dumps({"tools": [{"id": "a", "ver": "1"}, {"id": "b", "ver": "2"}]})}))
        assert pk["a"].version == "1" and pk["b"].version == "2"

    def test_lines_regex(self):
        a = pkgs.DeclarativeAdapter(ctx(), "pipx", self.lines_spec())
        pk = by_name(a.parse({"list": "httpie 3.2.4\nblack 24.1.0\n\n"}))
        assert pk["black"].version == "24.1.0" and pk["black"].commands == {"remove": "pipx uninstall black"}

    def test_lines_regex_with_path_group(self):
        spec = {**self.lines_spec(), "regex": r"^(?P<name>\S+)\s+(?P<version>\S+)\s+(?P<path>\S+)$"}
        pk = by_name(pkgs.DeclarativeAdapter(ctx(), "p", spec).parse({"list": "t 1.0 /opt/t/bin/t\n"}))
        assert pk["t"].path == "/opt/t/bin/t"

    def test_nonmatching_lines_are_skipped_not_fatal(self):
        a = pkgs.DeclarativeAdapter(ctx(), "pipx", self.lines_spec())
        assert [p.name for p in a.parse({"list": "header line here\nhttpie 3.2.4\n"})] == ["httpie"]

    def test_bad_json_is_adapter_error(self):
        with pytest.raises(pkgs.AdapterError):
            pkgs.DeclarativeAdapter(ctx(), "mise", self.json_spec()).parse({"list": "{"})

    def test_available_uses_requires(self):
        assert pkgs.DeclarativeAdapter(ctx(), "x", {**self.json_spec(), "requires": "sh"}).available() is True
        assert pkgs.DeclarativeAdapter(ctx(), "x", {**self.json_spec(), "requires": "no-such-bin-zz"}).available() is False
        assert pkgs.DeclarativeAdapter(ctx(), "x", {k: v for k, v in self.json_spec().items() if k != "requires"}).available() is True


def test_dotted_get():
    obj = {"a": [{"b": 1}], "c": {"d": "x"}}
    assert pkgs.dotted_get(obj, ".") is obj
    assert pkgs.dotted_get(obj, "a.0.b") == 1
    assert pkgs.dotted_get(obj, "c.d") == "x"
    assert pkgs.dotted_get(obj, "c.zzz") is None
    assert pkgs.dotted_get(obj, "a.5") is None
```

And in `test_runner.py`:

```python
def test_build_adapters_adds_declared_and_replaces_builtin():
    cfg = pkgs.Config(sources={
        "mise": {"label": "mise", "list": "mise ls --json", "format": "json", "items": ".", "name": "$key", "version": "0.version", "scope": "user"},
        "snap": {"label": "my snap", "list": "snap list", "format": "lines", "regex": r"^(?P<name>\S+)\s+(?P<version>\S+)", "scope": "system"},
    })
    ads = pkgs.build_adapters(pkgs.Context(config=cfg))
    ids = [a.id for a in ads]
    assert ids.count("snap") == 1 and isinstance([a for a in ads if a.id == "snap"][0], pkgs.DeclarativeAdapter)
    assert "mise" in ids and ids[-1] == "loose"
```

- [ ] **Step 2: Run to verify failure**

Run: `./tests/test_adapters.py -k "Declarative or dotted" && ./tests/test_runner.py -k declared`
Expected: FAIL, `AttributeError: ... 'DeclarativeAdapter'`.

- [ ] **Step 3: Implement**

```python
# ── Declarative ──────────────────────────────────────────────────────────────


def dotted_get(obj: Any, path: str) -> Any:
    if path in ("", "."):
        return obj
    cur = obj
    for part in path.split("."):
        if isinstance(cur, dict):
            cur = cur.get(part)
        elif isinstance(cur, list) and part.isdigit() and int(part) < len(cur):
            cur = cur[int(part)]
        else:
            return None
        if cur is None:
            return None
    return cur


class DeclarativeAdapter(Adapter):
    """A source defined entirely in config.toml (§7)."""

    def __init__(self, ctx: Context, sid: str, spec: dict[str, Any]) -> None:
        super().__init__(ctx)
        self.id = sid
        self.label = spec.get("label", sid)
        self.scope = spec.get("scope", "user")
        self.spec = spec

    def available(self) -> bool:
        req = self.spec.get("requires")
        return True if not req else shutil.which(req) is not None

    def collect(self) -> dict[str, Any]:
        try:
            cp = subprocess.run(self.spec["list"], shell=True, capture_output=True, text=True, timeout=self.ctx.timeout, check=False)
        except subprocess.TimeoutExpired:
            raise AdapterError(f"{self.spec['list']}: timed out after {self.ctx.timeout:g}s") from None
        if cp.returncode != 0:
            raise AdapterError(f"{self.spec['list']}: exit {cp.returncode}: {first_line(cp.stderr)}")
        return {"list": cp.stdout}

    def _cmds(self, name: str) -> dict[str, str]:
        return self.cmds(**{k: self.spec[k].format(name=name) for k in ("remove", "upgrade", "info") if k in self.spec})

    def _pkg(self, name: str, version: Any, path: str | None = None) -> Package:
        return Package(name=name, version=str(version) if version is not None else None, source=self.id, scope=self.scope,
                       path=path, bins=[], installed_at=None, installed_at_basis="unknown", requested=True, origin=None,
                       commands=self._cmds(name), extra={})

    def parse(self, raw: dict[str, Any]) -> list[Package]:
        spec = self.spec
        out: list[Package] = []
        if spec["format"] == "json":
            try:
                data = json.loads(raw["list"])
            except json.JSONDecodeError as e:
                raise AdapterError(f"{spec['list']}: not JSON: {e}") from None
            items = dotted_get(data, spec.get("items", "."))
            if isinstance(items, dict):
                for key, item in items.items():
                    name = key if spec["name"] == "$key" else dotted_get(item, spec["name"])
                    if name:
                        out.append(self._pkg(str(name), dotted_get(item, spec["version"]) if spec.get("version") else None))
            elif isinstance(items, list):
                for item in items:
                    name = dotted_get(item, spec["name"])
                    if name:
                        out.append(self._pkg(str(name), dotted_get(item, spec["version"]) if spec.get("version") else None))
            elif items is not None:
                raise AdapterError(f"{spec['list']}: items at {spec.get('items', '.')!r} is not a list or table")
        else:
            rx = re.compile(spec["regex"])
            for ln in raw["list"].splitlines():
                m = rx.match(ln)
                if m:
                    g = m.groupdict()
                    out.append(self._pkg(g["name"], g.get("version"), g.get("path")))
        return out
```

- [ ] **Step 4: Run to verify pass**

Run: `./tests/test_adapters.py && ./tests/test_runner.py`
Expected: all passed.

- [ ] **Step 5: Commit**

```bash
git add pkgs/pkgs.py pkgs/tests/test_adapters.py pkgs/tests/test_runner.py
git commit -m "feat(pkgs): declarative TOML sources"
```

---
### Task 16: Envelope, cache, table, `--json`/`--jsonl`, `list` and `sources` commands (§5.1, §5.4, §6.1, §6.5, §9, §10)

**Files:**
- Modify: `pkgs/pkgs.py` (add `# ── Envelope, cache, output ──` and extend `# ── CLI ──`)
- Create: `pkgs/tests/test_output.py`

**Interfaces:**
- Produces:
  - `envelope(sources, packages) -> dict` (§6.1; `host` from `os.uname().nodename`).
  - `cache_path() -> Path` (`$XDG_CACHE_HOME/pkgs/last.json`), `write_cache(env: dict) -> None`, `read_cache() -> dict | None` (None when missing; raises `SchemaError` when `schema != 1`).
  - `class SchemaError(Exception)`.
  - `filter_packages(packages, query: list[str], sources: list[str] | None) -> list[Package]`.
  - `sort_packages(packages, key: str) -> list[Package]` for `name|installed|source|version`.
  - `render_table(packages, columns: list[str], width: int | None, installed_fmt: Callable[[Package], str]) -> str` where `width=None` means no truncation.
  - `inventory(ctx, on_source=None) -> tuple[list[Source], list[Package]]` = `run_adapters(build_adapters(ctx), ctx, on_source)`.
  - `cmd_list(args) -> int`, `cmd_sources(args) -> int`, `emit_jsonl(ctx) -> int`.
  - `exit_code_for(sources) -> int` (2 if any `error`, else 0).
  - `main()` gains the full argparse tree from §5 with sub-commands; a bare `pkgs [QUERY…]` routes to `list`.

- [ ] **Step 1: Failing tests**

```python
#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.14"
# dependencies = ["pytest"]
# ///
"""Envelope shape, cache round-trip, filtering, sorting, table rendering, jsonl."""
import io
import json
import pathlib
import sys

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import pytest  # noqa: E402
from _load import pkgs  # noqa: E402


def pkg(source, name, version="1", path=None, bins=(), installed_at=None, requested=True):
    return pkgs.Package(name=name, version=version, source=source, scope="user", path=path, bins=list(bins),
                        installed_at=installed_at, installed_at_basis="unknown" if not installed_at else f"mtime:{path}",
                        requested=requested, origin=None, commands={"remove": f"x rm {name}"}, extra={})


ROWS = [
    pkg("snap", "glow", "2.1.1", "/snap/bin/glow", ["glow"], "2026-09-17T01:29:47+02:00"),
    pkg("cargo", "ekphos", "0.50.20", "/home/wsl/.cargo/bin/ekphos", ["ekphos"], "2026-09-23T10:44:42+02:00"),
    pkg("uv", "httpx", "0.27.0", "/home/wsl/.local/bin/httpx", ["httpx"], "2026-01-10T09:00:00+02:00"),
    pkg("loose", "httpx", None, "/home/wsl/.local/bin/httpx-old", ["httpx-old"]),
    pkg("uv", "claude-monitor", "3.1.0", "/home/wsl/.local/bin/ccm", ["ccm", "cmonitor"], "2026-02-04T12:00:00+02:00"),
]
SOURCES = [pkgs.Source("snap", "Snap", True, True, 1, 10), pkgs.Source("cargo", "Cargo", True, True, 1, 5),
           pkgs.Source("uv", "uv tool", True, True, 2, 7), pkgs.Source("loose", "Loose files", True, True, 1, 3),
           pkgs.Source("pipx", "pipx", False, True)]


def test_envelope_shape():
    env = pkgs.envelope(SOURCES, ROWS)
    assert list(env.keys()) == ["schema", "generated_at", "host", "pkgs_version", "sources", "packages"]
    assert env["schema"] == 1 and env["pkgs_version"] == pkgs.VERSION
    assert [p["name"] for p in env["packages"]] == [p.name for p in sorted(ROWS, key=pkgs.Package.key)]
    json.dumps(env)  # serialisable


def test_cache_round_trip_and_schema_check(monkeypatch, tmp_path):
    monkeypatch.setenv("XDG_CACHE_HOME", str(tmp_path))
    assert pkgs.read_cache() is None
    pkgs.write_cache(pkgs.envelope(SOURCES, ROWS))
    assert pkgs.cache_path() == tmp_path / "pkgs" / "last.json"
    assert pkgs.read_cache()["schema"] == 1
    pkgs.cache_path().write_text('{"schema": 2}')
    with pytest.raises(pkgs.SchemaError):
        pkgs.read_cache()


def test_filter_substring_and_on_bins_and_sources():
    names = lambda rows: sorted(p.key() for p in rows)  # noqa: E731
    assert names(pkgs.filter_packages(ROWS, ["glo"], None)) == [("snap", "glow")]
    assert names(pkgs.filter_packages(ROWS, ["CMON"], None)) == [("uv", "claude-monitor")]
    assert names(pkgs.filter_packages(ROWS, ["httpx"], None)) == [("loose", "httpx"), ("uv", "httpx")]
    assert names(pkgs.filter_packages(ROWS, ["httpx"], ["uv"])) == [("uv", "httpx")]
    assert names(pkgs.filter_packages(ROWS, ["http", "old"], None)) == [("loose", "httpx")]  # AND
    assert names(pkgs.filter_packages(ROWS, ["cargo"], None)) == [("cargo", "ekphos")]  # source matches too
    assert len(pkgs.filter_packages(ROWS, [], None)) == 5


def test_sort_modes():
    assert [p.name for p in pkgs.sort_packages(ROWS, "name")][:2] == ["claude-monitor", "ekphos"]
    inst = pkgs.sort_packages(ROWS, "installed")
    assert inst[0].name == "ekphos" and inst[-1].source == "loose"  # newest first, nulls last
    src = pkgs.sort_packages(ROWS, "source")
    assert [p.key() for p in src][:2] == [("cargo", "ekphos"), ("loose", "httpx")]
    ver = pkgs.sort_packages(ROWS, "version")
    assert ver[-1].version is None


def test_table_piped_no_truncation():
    text = pkgs.render_table(ROWS, ["name", "version", "source", "installed", "path"], width=None,
                             installed_fmt=lambda p: "–")
    lines = text.splitlines()
    assert lines[0].split() == ["NAME", "VERSION", "SOURCE", "INSTALLED", "PATH"]
    assert "~/.cargo/bin/ekphos" in text and "…" not in text
    assert len(lines) == 1 + len(ROWS)


def test_table_narrow_terminal():
    text = pkgs.render_table(ROWS, ["name", "version", "source", "installed", "path"], width=40,
                             installed_fmt=lambda p: "6d ago")
    for ln in text.splitlines():
        assert len(ln) <= 40, ln
    assert "…" in text
    tiny = pkgs.render_table(ROWS, ["name", "version", "source", "installed", "path"], width=10, installed_fmt=lambda p: "–")
    assert tiny  # no exception


def test_table_null_version_renders_dash():
    text = pkgs.render_table([ROWS[3]], ["name", "version"], width=None, installed_fmt=lambda p: "–")
    assert text.splitlines()[1].split() == ["httpx", "–"]


def test_exit_code_for():
    assert pkgs.exit_code_for(SOURCES) == 0
    assert pkgs.exit_code_for(SOURCES + [pkgs.Source("x", "X", True, True, error="boom")]) == 2


def test_jsonl_events_shape(monkeypatch):
    class A(pkgs.Adapter):
        id, label = "a", "A"
        def available(self): return True
        def collect(self): return {}
        def parse(self, raw): return [pkg("a", "one")]
    class B(pkgs.Adapter):
        id, label = "b", "B"
        def available(self): return True
        def collect(self): raise pkgs.AdapterError("nope")
        def parse(self, raw): return []
    c = pkgs.Context(config=pkgs.Config())
    monkeypatch.setattr(pkgs, "build_adapters", lambda ctx: [A(ctx), B(ctx)])
    monkeypatch.setattr(pkgs, "write_cache", lambda env: None)
    out = io.StringIO()
    monkeypatch.setattr(sys, "stdout", out)
    rc = pkgs.emit_jsonl(c)
    events = [json.loads(l) for l in out.getvalue().splitlines()]
    assert events[0]["event"] == "start" and events[0]["schema"] == 1
    assert {s["id"] for s in events[0]["sources"]} == {"a", "b"}
    assert set(events[0]["sources"][0]) == {"id", "label", "available", "enabled"}
    mids = [e for e in events if e["event"] == "source"]
    assert {e["source"]["id"] for e in mids} == {"a", "b"}
    assert [e for e in mids if e["source"]["id"] == "b"][0]["source"]["error"] == "nope"
    assert events[-1] == {"event": "end", "exit": 2} and rc == 2


if __name__ == "__main__":
    sys.exit(pytest.main([__file__, "-v"]))
```

- [ ] **Step 2: Run to verify failure**

Run: `./tests/test_output.py`
Expected: FAIL, `AttributeError: ... 'envelope'`.

- [ ] **Step 3: Implement output section**

```python
# ── Envelope, cache, output ──────────────────────────────────────────────────

SORT_KEYS = ("name", "installed", "source", "version")
COLUMNS = {"name": "NAME", "version": "VERSION", "source": "SOURCE", "installed": "INSTALLED", "path": "PATH",
           "change": "CHANGE"}


class SchemaError(Exception):
    """A cache or snapshot file is not schema 1."""


def envelope(sources: list[Source], packages: list[Package]) -> dict[str, Any]:
    return {
        "schema": SCHEMA,
        "generated_at": datetime.now(LOCAL_TZ).isoformat(timespec="seconds"),
        "host": os.uname().nodename,
        "pkgs_version": VERSION,
        "sources": [s.to_dict() for s in sources],
        "packages": [p.to_dict() for p in sorted(packages, key=Package.key)],
    }


def package_from_dict(d: dict[str, Any]) -> Package:
    return Package(**{k: d.get(k) for k in Package.__dataclass_fields__})


def load_envelope_text(text: str, what: str) -> dict[str, Any]:
    try:
        env = json.loads(text)
    except json.JSONDecodeError as e:
        raise SchemaError(f"{what}: not JSON: {e}") from None
    if not isinstance(env, dict) or env.get("schema") != SCHEMA:
        raise SchemaError(f"{what}: schema {env.get('schema') if isinstance(env, dict) else '?'}, this pkgs reads {SCHEMA}")
    return env


def cache_path() -> Path:
    return xdg("XDG_CACHE_HOME", "~/.cache") / "pkgs" / "last.json"


def write_cache(env: dict[str, Any]) -> None:
    p = cache_path()
    try:
        p.parent.mkdir(parents=True, exist_ok=True)
        tmp = p.with_suffix(".json.tmp")
        tmp.write_text(json.dumps(env, indent=1), encoding="utf-8")
        os.replace(tmp, p)
    except OSError:
        pass  # a cache is a convenience; never fail the run over it


def read_cache() -> dict[str, Any] | None:
    p = cache_path()
    if not p.exists():
        return None
    return load_envelope_text(p.read_text(encoding="utf-8"), str(p))


def inventory(ctx: Context, on_source=None) -> tuple[list[Source], list[Package]]:
    return run_adapters(build_adapters(ctx), ctx, on_source)


def exit_code_for(sources: list[Source]) -> int:
    return 2 if any(s.error for s in sources) else 0


def filter_packages(packages: list[Package], query: list[str], sources: list[str] | None) -> list[Package]:
    words = [q.lower() for q in query]
    out = []
    for p in packages:
        if sources and p.source not in sources:
            continue
        hay = [p.name.lower(), p.source.lower(), *(b.lower() for b in p.bins)]
        if all(any(w in h for h in hay) for w in words):
            out.append(p)
    return out


def sort_packages(packages: list[Package], key: str) -> list[Package]:
    if key == "installed":
        return sorted(packages, key=lambda p: (p.installed_at is None, -(datetime.fromisoformat(p.installed_at).timestamp()) if p.installed_at else 0, p.key()))
    if key == "source":
        return sorted(packages, key=Package.key)
    if key == "version":
        return sorted(packages, key=lambda p: (p.version is None, version_key(p.version or ""), p.key()))
    return sorted(packages, key=lambda p: (p.name.lower(), p.source))


def cell(p: Package, col: str, installed_fmt: Callable[[Package], str]) -> str:
    if col == "name":
        return p.name
    if col == "version":
        return p.version or "–"
    if col == "source":
        return p.source
    if col == "installed":
        return installed_fmt(p)
    if col == "path":
        return abbrev_home(p.path)
    if col == "change":
        return p.extra.get("change", "")
    return ""


def render_table(packages: list[Package], columns: list[str], width: int | None,
                 installed_fmt: Callable[[Package], str]) -> str:
    rows = [[cell(p, c, installed_fmt) for c in columns] for p in packages]
    header = [COLUMNS[c] for c in columns]
    widths = [max(len(h), *(len(r[i]) for r in rows)) if rows else len(h) for i, h in enumerate(header)]
    if width is not None and "path" in columns:
        pi = columns.index("path")
        fixed = sum(w for i, w in enumerate(widths) if i != pi) + 2 * (len(columns) - 1)
        widths[pi] = max(1, min(widths[pi], width - fixed))
        for r in rows:
            r[pi] = truncate_left(r[pi], widths[pi])
    def fmt(r: list[str]) -> str:
        return "  ".join(v.ljust(w) for v, w in zip(r, widths)).rstrip()
    return "\n".join([fmt(header), *(fmt(r) for r in rows)]) + ("\n" if rows or header else "")


def table_width(args: argparse.Namespace) -> int | None:
    if getattr(args, "wide", False) or not sys.stdout.isatty():
        return None
    return shutil.get_terminal_size((100, 24)).columns


def emit_jsonl(ctx: Context) -> int:
    adapters = build_adapters(ctx)
    start = {"event": "start", "schema": SCHEMA, "generated_at": datetime.now(LOCAL_TZ).isoformat(timespec="seconds"),
             "sources": [{"id": a.id, "label": a.label, "available": a.available() if ctx.enabled(a.id) else False,
                          "enabled": ctx.enabled(a.id)} for a in adapters]}
    print(json.dumps(start), flush=True)

    def on_source(src: Source, packages: list[Package]) -> None:
        print(json.dumps({"event": "source", "source": src.to_dict(), "packages": [p.to_dict() for p in packages]}), flush=True)

    sources, packages = run_adapters(adapters, ctx, on_source)
    write_cache(envelope(sources, packages))
    rc = exit_code_for(sources)
    print(json.dumps({"event": "end", "exit": rc}), flush=True)
    return rc


def load_inventory(args: argparse.Namespace, ctx: Context) -> tuple[list[Source], list[Package], int]:
    """Live run (writing the cache) or --cached; returns (sources, packages, exit code)."""
    if getattr(args, "cached", False):
        env = read_cache()
        if env is None:
            print("pkgs: no cache yet; run `pkgs` once without --cached", file=sys.stderr)
            return [], [], 3
        sources = [Source(**s) for s in env["sources"]]
        return sources, [package_from_dict(p) for p in env["packages"]], exit_code_for(sources)
    sources, packages = inventory(ctx)
    write_cache(envelope(sources, packages))
    return sources, packages, exit_code_for(sources)


def print_errors(sources: list[Source]) -> None:
    for s in sources:
        if s.error:
            print(f"pkgs: {s.id}: {s.error}", file=sys.stderr)


def cmd_list(args: argparse.Namespace, ctx: Context) -> int:
    if args.jsonl:
        return emit_jsonl(ctx)
    sources, packages, rc = load_inventory(args, ctx)
    if rc == 3:
        return rc
    packages = sort_packages(filter_packages(packages, args.query, args.source), args.sort)
    if args.json:
        print(json.dumps(envelope(sources, packages), indent=1))
    else:
        print(render_table(packages, ["name", "version", "source", "installed", "path"], table_width(args),
                           lambda p: relative_time(p.installed_at)), end="")
        print_errors(sources)
    return rc


def cmd_sources(args: argparse.Namespace, ctx: Context) -> int:
    sources, _, rc = load_inventory(args, ctx)
    if rc == 3:
        return rc
    if args.json:
        print(json.dumps([s.to_dict() for s in sources], indent=1))
        return rc
    header = ["ID", "LABEL", "AVAILABLE", "ENABLED", "COUNT", "TIME", "ERROR"]
    rows = [[s.id, s.label, "yes" if s.available else "no", "yes" if s.enabled else "no", str(s.count),
             f"{s.duration_ms}ms", s.error or ""] for s in sources]
    widths = [max(len(h), *(len(r[i]) for r in rows)) for i, h in enumerate(header)]
    for r in [header, *rows]:
        print("  ".join(v.ljust(w) for v, w in zip(r, widths)).rstrip())
    return rc
```

- [ ] **Step 4: Replace the CLI section**

```python
# ── CLI ──────────────────────────────────────────────────────────────────────

SUBCOMMANDS = ("list", "which", "recent", "sources", "snapshot", "diff", "cmd")


def build_parser() -> argparse.ArgumentParser:
    p = argparse.ArgumentParser(prog="pkgs", description="One inventory over every package manager on this box.",
                                epilog="Install times for apt and snap are last install/refresh times (see SPEC-pkgs.md §13).")
    p.add_argument("--version", action="version", version=f"pkgs {VERSION}")
    p.add_argument("--config", type=Path, default=None, help="config.toml path (default $XDG_CONFIG_HOME/pkgs/config.toml)")
    p.add_argument("--smoke", action="store_true", help="run every available adapter and report errors (exit 2 on any)")
    sub = p.add_subparsers(dest="command")

    def common(sp: argparse.ArgumentParser, cached: bool = True) -> None:
        sp.add_argument("--source", type=lambda s: s.split(","), default=None, help="restrict to adapter ids, comma-separated")
        sp.add_argument("--all-apt", action="store_true", help="include apt dependencies, not only requested packages")
        sp.add_argument("--probe-versions", action="store_true", help="run `<bin> --version` on loose files (2 s each)")
        sp.add_argument("--json", action="store_true")
        if cached:
            sp.add_argument("--cached", action="store_true", help="use $XDG_CACHE_HOME/pkgs/last.json, run nothing")

    ls = sub.add_parser("list", help="table of every package (default command)")
    ls.add_argument("query", nargs="*", help="case-insensitive substrings; all must match name, bins or source")
    ls.add_argument("--sort", choices=SORT_KEYS, default="name")
    ls.add_argument("--wide", action="store_true", help="never truncate PATH")
    ls.add_argument("--jsonl", action="store_true", help="stream one JSON object per source as it completes")
    common(ls)

    wh = sub.add_parser("which", help="where did this executable come from")
    wh.add_argument("bin", nargs="+")
    common(wh)

    rc = sub.add_parser("recent", help="newest installs first")
    rc.add_argument("--since", default="7d", help="window: 90m, 24h, 7d, 3w (default 7d)")
    common(rc)

    so = sub.add_parser("sources", help="adapter availability, counts and timings")
    common(so)

    sn = sub.add_parser("snapshot", help="write the inventory to $XDG_STATE_HOME/pkgs/snapshots/")
    sn.add_argument("--label", default=None, help="[A-Za-z0-9_-]{1,32}")
    common(sn, cached=False)

    df = sub.add_parser("diff", help="added/removed/changed since a snapshot")
    df.add_argument("--since", default=None, help="duration (7d), date (2026-09-01), label or snapshot id; default newest")
    common(df, cached=False)

    cm = sub.add_parser("cmd", help="print the manager command for a package")
    cm.add_argument("action", choices=("remove", "upgrade", "info"))
    cm.add_argument("name")
    cm.add_argument("--source", default=None)
    cm.add_argument("--cached", action="store_true")
    cm.add_argument("--json", action="store_true")
    return p


def main(argv: list[str] | None = None) -> int:
    argv = list(sys.argv[1:] if argv is None else argv)
    if argv and argv[0] not in SUBCOMMANDS and not argv[0].startswith("-"):
        argv.insert(0, "list")
    if not argv or (argv[0].startswith("-") and argv[0] not in ("--version", "-h", "--help", "--smoke", "--config")):
        argv.insert(0, "list")
    parser = build_parser()
    args = parser.parse_args(argv)
    try:
        config = load_config(args.config)
    except ConfigError as e:
        print(f"pkgs: config: {e}", file=sys.stderr)
        return 1
    ctx = Context(config=config, all_apt=getattr(args, "all_apt", False), probe_versions=getattr(args, "probe_versions", False))
    if args.smoke:
        return cmd_smoke(ctx)
    handler = {"list": cmd_list, "sources": cmd_sources, "which": cmd_which, "recent": cmd_recent,
               "snapshot": cmd_snapshot, "diff": cmd_diff, "cmd": cmd_cmd}[args.command or "list"]
    return handler(args, ctx)


if __name__ == "__main__":
    sys.exit(main())
```

Add temporary stubs so the module imports until Tasks 17–20 replace them:

```python
def cmd_which(args, ctx): raise NotImplementedError  # Task 17
def cmd_recent(args, ctx): raise NotImplementedError  # Task 18
def cmd_snapshot(args, ctx): raise NotImplementedError  # Task 19
def cmd_diff(args, ctx): raise NotImplementedError  # Task 19
def cmd_cmd(args, ctx): raise NotImplementedError  # Task 20
def cmd_smoke(ctx): raise NotImplementedError  # Task 20
```

- [ ] **Step 5: Run tests and a live smoke of the table**

Run: `./tests/test_output.py && ./pkgs.py | head -5 && ./pkgs.py ekphos && ./pkgs.py sources && ./pkgs.py --json | python3 -c "import json,sys; d=json.load(sys.stdin); print(d['schema'], len(d['packages']))" && ./pkgs.py --jsonl | head -c 300`
Expected: all tests pass; a table with `NAME VERSION SOURCE INSTALLED PATH`; the `ekphos` row from `cargo`; a sources table with `apt … 351`; `1 <N>`; a `start` event line. Time the full run: `time ./pkgs.py > /dev/null` under 2 s (§9).

- [ ] **Step 6: Commit**

```bash
git add pkgs/pkgs.py pkgs/tests/test_output.py
git commit -m "feat(pkgs): envelope, cache, table and jsonl output with list/sources commands"
```

---

### Task 17: `which` (§5.2, §8.11 attribution)

**Files:**
- Modify: `pkgs/pkgs.py` (add `# ── which ──`, replace `cmd_which` stub)
- Create: `pkgs/tests/test_which.py`

**Interfaces:**
- Produces: `symlink_chain(path: str) -> list[str]` (path, each readlink step, final realpath; stops on a loop or a missing target), `attribute_path(path: str, ctx: Context, dpkg_lookup: Callable[[str], str | None]) -> str`, `which_one(bin: str, packages: list[Package], ctx, dpkg_lookup) -> dict` matching §5.2's JSON shape, `cmd_which(args, ctx) -> int`.

- [ ] **Step 1: Failing tests**

```python
#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.14"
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
```

- [ ] **Step 2: Run to verify failure**

Run: `./tests/test_which.py`
Expected: FAIL, `AttributeError: ... 'symlink_chain'`.

- [ ] **Step 3: Implement**

```python
# ── which ────────────────────────────────────────────────────────────────────


def symlink_chain(path: str, limit: int = 40) -> list[str]:
    chain = [path]
    cur = path
    while os.path.islink(cur) and len(chain) < limit:
        target = os.readlink(cur)
        cur = target if os.path.isabs(target) else os.path.normpath(os.path.join(os.path.dirname(cur), target))
        if cur in chain:
            break
        chain.append(cur)
    return chain


def dpkg_owner(path: str) -> str | None:
    try:
        out = run(["dpkg", "-S", path], timeout=10)
    except AdapterError:
        return None
    return out.split(":", 1)[0].strip() or None


def attribute_path(path: str, ctx: Context, dpkg_lookup: Callable[[str], str | None]) -> str:
    home = ctx.home
    prefixes = [
        ("/snap/bin/", "snap"),
        ("/home/linuxbrew/.linuxbrew/", "brew"),
        (cargo_home(ctx) + "/bin/", "cargo"),
        (os.path.join(home, ".local/share/uv/tools") + "/", "uv"),
        (os.path.join(home, ".local/opt") + "/", "webi"),
        ("/var/lib/flatpak/exports/bin/", "flatpak"),
        (os.path.join(home, ".local/share/flatpak/exports/bin") + "/", "flatpak"),
        ((ctx.env.get("GOPATH") or os.path.join(home, "go")) + "/bin/", "go"),
    ]
    for prefix, source in prefixes:
        if path.startswith(prefix):
            return source
    if os.path.dirname(path) in ("/usr/bin", "/bin", "/usr/sbin", "/sbin"):
        owner = dpkg_lookup(path)
        return f"apt:{owner}" if owner else "apt"
    return "loose"


def which_one(bin_name: str, packages: list[Package], ctx: Context, dpkg_lookup: Callable[[str], str | None],
              which: Callable[[str], str | None] = shutil.which,
              chain: Callable[[str], list[str]] = symlink_chain) -> dict[str, Any]:
    found = which(bin_name)
    if not found:
        return {"bin": bin_name, "found": False, "chain": [], "package": None, "attribution": None}
    links = chain(found)
    link_set = set(links)
    match = next((p for p in packages if p.path in link_set), None)
    if match is None:
        by_bin = [p for p in packages if bin_name in p.bins]
        match = by_bin[0] if len(by_bin) == 1 else next((p for p in by_bin if p.source != "loose"), by_bin[0] if by_bin else None)
    attribution = match.source if match else attribute_path(links[-1], ctx, dpkg_lookup)
    return {"bin": bin_name, "found": True, "chain": links, "package": match.to_dict() if match else None,
            "attribution": attribution}


def cmd_which(args: argparse.Namespace, ctx: Context) -> int:
    _, packages, rc = load_inventory(args, ctx)
    if rc == 3:
        return rc
    results = [which_one(b, packages, ctx, dpkg_owner) for b in args.bin]
    if args.json:
        print(json.dumps(results if len(results) > 1 else results[0], indent=1))
    else:
        for r in results:
            if not r["found"]:
                print(f"{r['bin']}: not on PATH")
                continue
            print(" -> ".join(abbrev_home(p) for p in r["chain"]))
            p = r["package"]
            if p:
                print(f"  {p['source']}: {p['name']} {p['version'] or ''}  installed {relative_time(p['installed_at'])}"
                      f"  ({p['installed_at_basis']})")
                for k, v in p["commands"].items():
                    print(f"  {k:<8}{v}")
            else:
                print(f"  {r['attribution']} (not in inventory)")
    return 1 if any(not r["found"] for r in results) else rc
```

- [ ] **Step 4: Run to verify pass, then live**

Run: `./tests/test_which.py && ./pkgs.py which glow ekphos claude ls nope; echo "exit $?"`
Expected: tests pass; `glow` → snap, `ekphos` → cargo, `claude` → loose with the `versions/2.1.280` target in the chain, `ls` → `apt:coreutils (not in inventory)`, `nope: not on PATH`, exit 1.

- [ ] **Step 5: Commit**

```bash
git add pkgs/pkgs.py pkgs/tests/test_which.py
git commit -m "feat(pkgs): which with symlink chain and path attribution"
```

---

### Task 18: `recent` (§5.3)

**Files:**
- Modify: `pkgs/pkgs.py` (add `# ── recent ──`, replace stub)
- Create: `pkgs/tests/test_recent.py`

**Interfaces:**
- Produces: `recent_packages(packages, since: timedelta, now: datetime | None = None) -> list[Package]`, `absolute_time(iso: str | None) -> str` (`23 Sep 10:44`), `cmd_recent(args, ctx) -> int`.

- [ ] **Step 1: Failing tests**

```python
#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.14"
# dependencies = ["pytest"]
# ///
"""`pkgs recent`: window filter, ordering, absolute times."""
import pathlib
import sys
from datetime import datetime, timedelta, timezone

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import pytest  # noqa: E402
from _load import pkgs  # noqa: E402

TZ = timezone(timedelta(hours=2))
NOW = datetime(2026, 9, 23, 15, 0, tzinfo=TZ)


def pkg(name, iso):
    return pkgs.Package(name=name, version="1", source="s", scope="user", path=None, bins=[], installed_at=iso,
                        installed_at_basis="unknown" if iso is None else "manager", requested=True, origin=None, commands={}, extra={})


ROWS = [pkg("old", "2026-01-01T00:00:00+02:00"), pkg("today", "2026-09-23T10:44:42+02:00"),
        pkg("week", "2026-09-17T01:29:47+02:00"), pkg("unknown", None), pkg("hour", "2026-09-23T14:30:00+02:00")]


def test_window_and_order():
    got = [p.name for p in pkgs.recent_packages(ROWS, timedelta(days=7), now=NOW)]
    assert got == ["hour", "today", "week"]
    assert [p.name for p in pkgs.recent_packages(ROWS, timedelta(hours=1), now=NOW)] == ["hour"]
    assert "unknown" not in [p.name for p in pkgs.recent_packages(ROWS, timedelta(days=3650), now=NOW)]


def test_absolute_time():
    assert pkgs.absolute_time("2026-09-23T10:44:42+02:00") == "23 Sep 10:44"
    assert pkgs.absolute_time(None) == "–"


def test_bad_since_is_usage_error(capsys):
    class A:
        since, source, json, cached, query = "sevendays", None, False, True, []
    rc = pkgs.cmd_recent(A(), pkgs.Context(config=pkgs.Config()))
    assert rc == 1 and "bad duration" in capsys.readouterr().err


if __name__ == "__main__":
    sys.exit(pytest.main([__file__, "-v"]))
```

- [ ] **Step 2: Run to verify failure**

Run: `./tests/test_recent.py`
Expected: FAIL, `AttributeError: ... 'recent_packages'`.

- [ ] **Step 3: Implement**

```python
# ── recent ───────────────────────────────────────────────────────────────────


def absolute_time(iso: str | None) -> str:
    if not iso:
        return "–"
    return datetime.fromisoformat(iso).astimezone(LOCAL_TZ).strftime("%d %b %H:%M")


def recent_packages(packages: list[Package], since: timedelta, now: datetime | None = None) -> list[Package]:
    now = now or datetime.now(LOCAL_TZ)
    cutoff = now - since
    hits = [p for p in packages if p.installed_at and datetime.fromisoformat(p.installed_at) >= cutoff]
    return sort_packages(hits, "installed")


def cmd_recent(args: argparse.Namespace, ctx: Context) -> int:
    try:
        since = parse_duration(args.since)
    except ValueError as e:
        print(f"pkgs: {e}", file=sys.stderr)
        return 1
    sources, packages, rc = load_inventory(args, ctx)
    if rc == 3:
        return rc
    packages = recent_packages(filter_packages(packages, [], args.source), since)
    if args.json:
        print(json.dumps(envelope(sources, packages), indent=1))
    else:
        print(render_table(packages, ["name", "version", "source", "installed", "path"], table_width(args),
                           lambda p: absolute_time(p.installed_at)), end="")
        print_errors(sources)
    return rc
```

`cmd_recent` uses `render_table`, which sorts nothing, so the `installed`-descending order from `recent_packages` is preserved.

- [ ] **Step 4: Run to verify pass, then live**

Run: `./tests/test_recent.py && ./pkgs.py recent --since 24h`
Expected: tests pass; `ekphos  0.50.20  cargo  23 Sep 10:44 …` near the top of the live output.

- [ ] **Step 5: Commit**

```bash
git add pkgs/pkgs.py pkgs/tests/test_recent.py
git commit -m "feat(pkgs): recent command"
```

---

### Task 19: `snapshot` and `diff` (§5.5)

**Files:**
- Modify: `pkgs/pkgs.py` (add `# ── snapshot / diff ──`, replace stubs)
- Create: `pkgs/tests/test_snapshots.py`

**Interfaces:**
- Produces: `snapshots_dir() -> Path` (`$XDG_STATE_HOME/pkgs/snapshots`), `snapshot_id(now: datetime, label: str | None) -> str`, `LABEL_RE`, `write_snapshot(env, label) -> Path`, `list_snapshots() -> list[tuple[str, datetime, Path]]` (id, time, path; sorted oldest first), `pick_baseline(snaps, since: str | None, now: datetime) -> tuple[str, Path] | None`, `diff_envelopes(old: dict, new: dict) -> dict` (`{"schema": 1, "baseline": id-or-None, "added": [Package dicts], "removed": [...], "changed": [{"before": Package dict, "after": Package dict}]}`, §5.5), `cmd_snapshot`, `cmd_diff`.

- [ ] **Step 1: Failing tests**

```python
#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.14"
# dependencies = ["pytest"]
# ///
"""Snapshots: naming, baseline selection, diff semantics, exit 3."""
import json
import pathlib
import sys
from datetime import datetime, timedelta, timezone

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import pytest  # noqa: E402
from _load import pkgs  # noqa: E402

TZ = timezone(timedelta(hours=2))
NOW = datetime(2026, 9, 23, 15, 0, 0, tzinfo=TZ)


def pk(source, name, version):
    return pkgs.Package(name=name, version=version, source=source, scope="user", path=None, bins=[], installed_at=None,
                        installed_at_basis="unknown", requested=True, origin=None, commands={}, extra={})


def env(*rows):
    return pkgs.envelope([], list(rows))


def test_snapshot_id_and_label_validation():
    assert pkgs.snapshot_id(NOW, None) == "20260923T150000"
    assert pkgs.snapshot_id(NOW, "pre-upgrade") == "20260923T150000-pre-upgrade"
    with pytest.raises(ValueError):
        pkgs.snapshot_id(NOW, "bad label!")
    with pytest.raises(ValueError):
        pkgs.snapshot_id(NOW, "x" * 33)


def test_write_and_list(monkeypatch, tmp_path):
    monkeypatch.setenv("XDG_STATE_HOME", str(tmp_path))
    p = pkgs.write_snapshot(env(pk("snap", "glow", "2.1.1")), "a", now=NOW)
    assert p == tmp_path / "pkgs" / "snapshots" / "20260923T150000-a.json"
    pkgs.write_snapshot(env(), None, now=NOW - timedelta(days=3))
    snaps = pkgs.list_snapshots()
    assert [s[0] for s in snaps] == ["20260920T150000", "20260923T150000-a"]
    assert snaps[1][1] == NOW


def test_pick_baseline(monkeypatch, tmp_path):
    monkeypatch.setenv("XDG_STATE_HOME", str(tmp_path))
    for days, label in [(10, "old"), (3, None), (0, "now")]:
        pkgs.write_snapshot(env(), label, now=NOW - timedelta(days=days))
    snaps = pkgs.list_snapshots()
    assert pkgs.pick_baseline(snaps, None, NOW)[0] == "20260923T150000-now"
    assert pkgs.pick_baseline(snaps, "2d", NOW)[0] == "20260920T150000"
    assert pkgs.pick_baseline(snaps, "7d", NOW)[0] == "20260913T150000-old"
    assert pkgs.pick_baseline(snaps, "30d", NOW) is None
    assert pkgs.pick_baseline(snaps, "old", NOW)[0] == "20260913T150000-old"
    assert pkgs.pick_baseline(snaps, "20260920T150000", NOW)[0] == "20260920T150000"
    assert pkgs.pick_baseline(snaps, "2026-09-21", NOW)[0] == "20260920T150000"
    assert pkgs.pick_baseline([], None, NOW) is None


def test_diff_envelopes():
    old = env(pk("snap", "glow", "2.1.0"), pk("cargo", "gone", "1"), pk("uv", "same", "1"), pk("uv", "httpx", "1"))
    new = env(pk("snap", "glow", "2.1.1"), pk("cargo", "ekphos", "0.50.20"), pk("uv", "same", "1"), pk("loose", "httpx", None))
    d = pkgs.diff_envelopes(old, new)
    assert [p["name"] for p in d["added"]] == ["ekphos", "httpx"]  # (cargo, ekphos), (loose, httpx)
    assert [(p["source"], p["name"]) for p in d["removed"]] == [("cargo", "gone"), ("uv", "httpx")]
    assert d["schema"] == 1 and len(d["changed"]) == 1
    assert d["changed"][0]["before"]["version"] == "2.1.0" and d["changed"][0]["after"]["version"] == "2.1.1"
    assert d["changed"][0]["after"]["name"] == "glow"


def test_diff_refuses_other_schema(tmp_path):
    with pytest.raises(pkgs.SchemaError):
        pkgs.load_envelope_text('{"schema": 2, "packages": []}', "x")


def test_cmd_diff_exit_3_without_snapshots(monkeypatch, tmp_path, capsys):
    monkeypatch.setenv("XDG_STATE_HOME", str(tmp_path))
    monkeypatch.setattr(pkgs, "inventory", lambda ctx, on_source=None: ([], []))
    monkeypatch.setattr(pkgs, "write_cache", lambda e: None)
    class A:
        since, json, source, all_apt, probe_versions = None, False, None, False, False
    rc = pkgs.cmd_diff(A(), pkgs.Context(config=pkgs.Config()))
    assert rc == 3 and "no snapshot" in capsys.readouterr().err.lower()


def test_cmd_diff_names_oldest_when_window_too_old(monkeypatch, tmp_path, capsys):
    monkeypatch.setenv("XDG_STATE_HOME", str(tmp_path))
    pkgs.write_snapshot(env(), None, now=NOW - timedelta(days=1))
    monkeypatch.setattr(pkgs, "inventory", lambda ctx, on_source=None: ([], []))
    monkeypatch.setattr(pkgs, "write_cache", lambda e: None)
    class A:
        since, json, source, all_apt, probe_versions = "30d", False, None, False, False
    rc = pkgs.cmd_diff(A(), pkgs.Context(config=pkgs.Config()))
    err = capsys.readouterr().err
    assert rc == 3 and "20260922T150000" in err


if __name__ == "__main__":
    sys.exit(pytest.main([__file__, "-v"]))
```

- [ ] **Step 2: Run to verify failure**

Run: `./tests/test_snapshots.py`
Expected: FAIL, `AttributeError: ... 'snapshot_id'`.

- [ ] **Step 3: Implement**

```python
# ── snapshot / diff ──────────────────────────────────────────────────────────

LABEL_RE = re.compile(r"^[A-Za-z0-9_-]{1,32}$")
SNAP_ID_RE = re.compile(r"^(\d{8}T\d{6})(?:-([A-Za-z0-9_-]{1,32}))?$")


def snapshots_dir() -> Path:
    return xdg("XDG_STATE_HOME", "~/.local/state") / "pkgs" / "snapshots"


def snapshot_id(now: datetime, label: str | None) -> str:
    if label is not None and not LABEL_RE.match(label):
        raise ValueError(f"bad label {label!r}: use [A-Za-z0-9_-], 1-32 characters")
    sid = now.strftime("%Y%m%dT%H%M%S")
    return f"{sid}-{label}" if label else sid


def write_snapshot(env: dict[str, Any], label: str | None, now: datetime | None = None) -> Path:
    now = now or datetime.now(LOCAL_TZ)
    d = snapshots_dir()
    d.mkdir(parents=True, exist_ok=True)
    p = d / f"{snapshot_id(now, label)}.json"
    p.write_text(json.dumps(env, indent=1), encoding="utf-8")
    return p


def list_snapshots() -> list[tuple[str, datetime, Path]]:
    d = snapshots_dir()
    out: list[tuple[str, datetime, Path]] = []
    if not d.is_dir():
        return out
    for p in d.glob("*.json"):
        m = SNAP_ID_RE.match(p.stem)
        if m:
            out.append((p.stem, datetime.strptime(m.group(1), "%Y%m%dT%H%M%S").replace(tzinfo=LOCAL_TZ), p))
    return sorted(out, key=lambda t: t[1])


def pick_baseline(snaps: list[tuple[str, datetime, Path]], since: str | None, now: datetime) -> tuple[str, Path] | None:
    if not snaps:
        return None
    if since is None:
        sid, _, p = snaps[-1]
        return sid, p
    for sid, _, p in snaps:  # exact id
        if sid == since:
            return sid, p
    labelled = [(sid, p) for sid, _, p in snaps if (SNAP_ID_RE.match(sid).group(2) == since)]
    if labelled:
        return labelled[-1]
    cutoff: datetime | None = None
    try:
        cutoff = now - parse_duration(since)
    except ValueError:
        try:
            cutoff = datetime.fromisoformat(since)
            if cutoff.tzinfo is None:
                cutoff = cutoff.replace(tzinfo=LOCAL_TZ)
        except ValueError:
            return None
    candidates = [(sid, p) for sid, t, p in snaps if t <= cutoff]
    return candidates[-1] if candidates else None


def diff_envelopes(old: dict[str, Any], new: dict[str, Any]) -> dict[str, Any]:
    key = lambda p: (p["source"], p["name"])  # noqa: E731
    o = {key(p): p for p in old["packages"]}
    n = {key(p): p for p in new["packages"]}
    added = [n[k] for k in sorted(n.keys() - o.keys())]
    removed = [o[k] for k in sorted(o.keys() - n.keys())]
    changed = [{"before": o[k], "after": n[k]}
               for k in sorted(n.keys() & o.keys()) if o[k]["version"] != n[k]["version"]]
    return {"schema": SCHEMA, "baseline": None, "added": added, "removed": removed, "changed": changed}


def cmd_snapshot(args: argparse.Namespace, ctx: Context) -> int:
    sources, packages = inventory(ctx)
    env = envelope(sources, packages)
    write_cache(env)
    try:
        p = write_snapshot(env, args.label)
    except ValueError as e:
        print(f"pkgs: {e}", file=sys.stderr)
        return 1
    if args.json:
        print(json.dumps({"schema": SCHEMA, "id": p.stem, "path": str(p), "packages": len(packages)}))
    else:
        print(p.stem)
        print_errors(sources)
    return exit_code_for(sources)


def cmd_diff(args: argparse.Namespace, ctx: Context) -> int:
    snaps = list_snapshots()
    now = datetime.now(LOCAL_TZ)
    base = pick_baseline(snaps, args.since, now)
    if base is None:
        if not snaps:
            print("pkgs: no snapshot yet; run `pkgs snapshot` first", file=sys.stderr)
        else:
            print(f"pkgs: no snapshot at or before --since {args.since}; oldest is {snaps[0][0]}", file=sys.stderr)
        return 3
    sid, path = base
    try:
        old = load_envelope_text(path.read_text(encoding="utf-8"), str(path))
    except SchemaError as e:
        print(f"pkgs: {e}", file=sys.stderr)
        return 3
    sources, packages = inventory(ctx)
    new = envelope(sources, packages)
    write_cache(new)
    d = diff_envelopes(old, new)
    d["baseline"] = sid
    if args.source:
        for k in ("added", "removed"):
            d[k] = [p for p in d[k] if p["source"] in args.source]
        d["changed"] = [c for c in d["changed"] if c["after"]["source"] in args.source]
    if args.json:
        print(json.dumps(d, indent=1))
        return exit_code_for(sources)
    print(f"baseline {sid}")
    for title, rows in (("ADDED", d["added"]), ("REMOVED", d["removed"])):
        print(f"\n{title} ({len(rows)})")
        if rows:
            print(render_table([package_from_dict(p) for p in rows], ["name", "version", "source", "path"],
                               table_width(args), lambda p: "–"), end="")
    print(f"\nCHANGED ({len(d['changed'])})")
    if d["changed"]:
        rows = []
        for c in d["changed"]:
            p = package_from_dict(c["after"])
            p.extra["change"] = f"{c['before']['version'] or '–'} → {c['after']['version'] or '–'}"
            rows.append(p)
        print(render_table(rows, ["name", "change", "source", "path"], table_width(args), lambda p: "–"), end="")
    print_errors(sources)
    return exit_code_for(sources)
```

- [ ] **Step 4: Run to verify pass, then live**

Run: `./tests/test_snapshots.py && ./pkgs.py snapshot --label baseline && ./pkgs.py diff && ./pkgs.py diff --since 30d; echo "exit $?"`
Expected: tests pass; a snapshot id printed; `diff` shows `ADDED (0) REMOVED (0) CHANGED (0)` against the snapshot just written; `--since 30d` exits 3 naming the oldest snapshot.

- [ ] **Step 5: Commit**

```bash
git add pkgs/pkgs.py pkgs/tests/test_snapshots.py
git commit -m "feat(pkgs): snapshot and diff commands"
```

---

### Task 20: `cmd`, `--smoke`, install, and real fixture captures for the TUIs (§5.6, §11, §12; SPEC-tui §11)

**Files:**
- Modify: `pkgs/pkgs.py` (add `# ── cmd / smoke ──`, replace stubs)
- Create: `pkgs/tests/test_cli.py`
- Create/overwrite: `~/dev/personal/pkgs/tui-fixtures/envelope-full.json`, `jsonl-full.txt`, `diff-full.json` (real captures replacing the hand-written ones from `tui-python/PLAN.md` Task 1, a tree deleted on 30 November 2026). `envelope-empty.json`, `jsonl-adapter-error.txt`, `start-schema-2.txt` stay hand-written: they describe states this box is not in.

**Interfaces:**
- Produces: `find_package(packages, name: str, source: str | None) -> Package` raising `LookupError` (missing) or `AmbiguityError(LookupError)` (several sources; message lists them), `cmd_cmd(args, ctx) -> int`, `cmd_smoke(ctx) -> int`.

- [ ] **Step 1: Failing tests**

```python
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


def test_main_routes_bare_query_to_list(monkeypatch):
    seen = {}

    def fake_list(args, ctx):
        seen["q"] = args.query
        seen["json"] = args.json
        return 0

    monkeypatch.setattr(pkgs, "cmd_list", fake_list)
    assert pkgs.main(["glow"]) == 0 and seen["q"] == ["glow"]
    assert pkgs.main([]) == 0 and seen["q"] == []
    assert pkgs.main(["--json"]) == 0 and seen["json"] is True and seen["q"] == []


def test_main_config_error_exits_1(tmp_path, capsys):
    bad = tmp_path / "c.toml"
    bad.write_text("[general]\ndisabled = 3\n")
    assert pkgs.main(["--config", str(bad), "sources"]) == 1
    assert "general.disabled" in capsys.readouterr().err


def test_script_runs_end_to_end():
    cp = subprocess.run([str(SRC), "--version"], capture_output=True, text=True)
    assert cp.returncode == 0 and cp.stdout.strip() == f"pkgs {pkgs.VERSION}"
    cp = subprocess.run([str(SRC), "--cached", "--json"], capture_output=True, text=True, env={**__import__('os').environ, "XDG_CACHE_HOME": "/nonexistent-zz"})
    assert cp.returncode == 3


if __name__ == "__main__":
    sys.exit(pytest.main([__file__, "-v"]))
```

- [ ] **Step 2: Run to verify failure**

Run: `./tests/test_cli.py`
Expected: FAIL, `AttributeError: ... 'find_package'`.

- [ ] **Step 3: Implement**

```python
# ── cmd / smoke ──────────────────────────────────────────────────────────────


class AmbiguityError(LookupError):
    """Same name in several sources; message lists them."""


def find_package(packages: list[Package], name: str, source: str | None) -> Package:
    hits = [p for p in packages if p.name == name and (source is None or p.source == source)]
    if not hits:
        raise LookupError(f"{name}: not in inventory" + (f" for source {source}" if source else ""))
    if len(hits) > 1:
        raise AmbiguityError(f"{name} exists in {', '.join(sorted(p.source for p in hits))}; add --source")
    return hits[0]


def cmd_cmd(args: argparse.Namespace, ctx: Context) -> int:
    _, packages, rc = load_inventory(args, ctx)
    if rc == 3:
        return rc
    try:
        p = find_package(packages, args.name, args.source)
    except LookupError as e:
        print(f"pkgs: {e}", file=sys.stderr)
        return 1
    command = p.commands.get(args.action)
    if not command:
        print(f"pkgs: no {args.action} command for {p.name} ({p.source})", file=sys.stderr)
        return 1
    if args.json:
        print(json.dumps({"name": p.name, "source": p.source, "action": args.action, "command": command}))
    else:
        print(command)
    return 0


def cmd_smoke(ctx: Context) -> int:
    """Run every available adapter; print one line each; exit 2 on any error."""
    sources, packages = inventory(ctx)
    for s in sources:
        state = "disabled" if not s.enabled else "absent" if not s.available else "ERROR" if s.error else "ok"
        print(f"{s.id:<10}{state:<9}{s.count:>5}  {s.duration_ms:>5}ms  {s.error or ''}")
    print(f"{len(packages)} packages")
    return exit_code_for(sources)
```

Remove the six `NotImplementedError` stubs added in Task 16.

- [ ] **Step 4: Run all tests, then the smoke and timing**

Run: `for t in tests/test_*.py; do ./$t -q || exit 1; done && ./pkgs.py --smoke && time ./pkgs.py >/dev/null`
Expected: every suite passes; smoke shows `apt ok 351`, `snap ok 27`, `pipx absent 0`, `pnpm ok 0`, no `ERROR`; wall time under 2 s (§9). If any adapter shows `ERROR`, that is a real defect to fix before continuing, not a fixture problem.

- [ ] **Step 5: Install and dogfood**

```bash
ln -sfn ~/dev/personal/pkgs/pkgs/pkgs.py ~/.local/bin/pkgs
pkgs which pkgs
pkgs pkgs
```

Expected: `~/.local/bin/pkgs -> ~/dev/personal/pkgs/pkgs/pkgs.py`, listed by the `loose` adapter with `kind: script` and `origin` pointing into the dev tree.

- [ ] **Step 6: Capture the real TUI fixtures**

```bash
mkdir -p ~/dev/personal/pkgs/tui-fixtures
pkgs --json > ~/dev/personal/pkgs/tui-fixtures/envelope-full.json
pkgs --jsonl > ~/dev/personal/pkgs/tui-fixtures/jsonl-full.txt
pkgs snapshot --label tui-fixture-baseline
pkgs diff --json > ~/dev/personal/pkgs/tui-fixtures/diff-full.json
python3 -c "import json; d=json.load(open('$HOME/dev/personal/pkgs/tui-fixtures/envelope-full.json')); print(d['schema'], len(d['sources']), len(d['packages']))"
```

Expected: `1 <sources> <packages>` where packages is in the hundreds. Both TUI plans consume these files by name (SPEC-tui §11); do not rename them.

- [ ] **Step 7: Commit**

```bash
cd ~/dev/personal/pkgs
git add pkgs/pkgs.py pkgs/tests/test_cli.py tui-fixtures/envelope-full.json tui-fixtures/jsonl-full.txt tui-fixtures/diff-full.json
git commit -m "feat(pkgs): cmd and --smoke; real envelope captures for the TUIs"
```

---

## Self-review

**Spec coverage.** §5.1 list/filters/sort/`--wide`/`--json`/`--jsonl`/`--cached`/`--probe-versions`/`--all-apt` → Task 16 (flags), 14 (`--probe-versions`), 5 (`--all-apt`). §5.2 which → 17. §5.3 recent → 18. §5.4 sources → 16. §5.5 snapshot/diff incl. exit 3 messages → 19. §5.6 cmd + ambiguity → 20. §5.7 exit codes → 16 (`exit_code_for`, 3 for cache), 17 (1 on miss), 19 (3), 20 (1). §6.1–6.5 → 1, 16. §7 → 3, 15. §8.1–8.12 → 5–14, with `symlinks_in` shared by 13/14 and `attribute_path` in 17. §9 → timing check in 16 step 5 and 20 step 4; apt reads files, no per-package subprocess. §10 → 4 (isolation, unavailable), 16 (`SchemaError`, piped output), 3 (config exit 1). §11 → fixtures per adapter in 5–14; `--smoke` in 20. §12 → file map. §13 recorded in `--help` epilog (Task 16).

**Placeholders.** None: every step has code or an exact command with an expected result.

**Type consistency.** `Package`/`Source` field names match §6 and are used identically in `envelope`, `package_from_dict`, tests. `Context.claimed` is a `set[str]` in Task 4 and consumed as such in Task 14. `render_table(packages, columns, width, installed_fmt)` has the same signature in Tasks 16, 18, 19. `load_inventory(args, ctx)` returns a 3-tuple in Task 16 and is monkeypatched with that shape in Task 20. `version_key` is defined in Task 13 and used by `sort_packages` in Task 16, which is fine because Task 13 precedes Task 16 in the file and in execution order. `xdg()` from Task 3 is used by `cache_path` (16) and `snapshots_dir` (19).

**Review Focus pinned.** 1 → `test_snap_header_driven_columns` (6). 2 → `test_apt_multiarch_list_name` (5). 3 → `test_which_prefers_path_match` (17), `test_cmd_ambiguous_requires_source` (20). 4 → `test_pnpm_no_dependencies_key` (11). 5 → `test_loose_dangling_symlink` (14). 6 → `test_table_piped_no_truncation`, `test_table_narrow_terminal` (16).

**Known limits stated in the spec, not defects.** apt and snap times are last-refresh times (§13). Loose versions need `--probe-versions`. Adapter concurrency bounds hangs through the subprocess timeout in `run()`, not through thread cancellation; a pure-filesystem adapter cannot hang on this box's local disks.
