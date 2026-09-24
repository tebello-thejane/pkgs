# pkgs-tui (Python / Textual) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A single-file Textual application, `tui-python/pkgs-tui.py`, that implements every requirement in `../SPEC-tui.md` over the `pkgs --jsonl` contract in `../SPEC-pkgs.md` §6.

**Architecture:** One PEP 723 script with five layers stacked bottom-up: pure helpers (time, paths, fuzzy ranking, sort keys), the data model plus JSONL event parser, the process layer that drives `pkgs`, clipboard and state-file adapters, and the Textual `App` that only composes those. Tests load the script as a module by path (the `cc-picker` sibling pattern) and drive the app headlessly with `App.run_test()`; a fake `pkgs` replayer in `../tui-fixtures/bin/pkgs` stands in for the real tool.

**Tech Stack:** Python ≥ 3.11 (`tomllib`), Textual 8.x (8.2.8 verified on this box via `uvx`), Rich `Text` for cell styling, pytest + pytest-asyncio + pytest-textual-snapshot for tests, uv as the only runner.

**Spec:** `../SPEC-tui.md` (behaviour), `../SPEC-pkgs.md` §6 (JSON contract). Read both before any task.

## Global Constraints

- Every `.py` file starts with `#!/usr/bin/env -S uv run --script` and a `# /// script` block; it is `chmod +x` and invoked as `./path/file.py`. Never `python x.py`, never `pip`, never a virtualenv.
- App dependencies: exactly `["textual>=8.2.8,<9"]` (bounded: 8.2.8 is the verified version). Test dependencies: `["pytest", "pytest-asyncio", "pytest-textual-snapshot", "textual>=8.2.8,<9"]`.
- `requires-python = ">=3.11"` everywhere.
- The TUI never executes a `commands.*` string, never parses a package manager, never edits `~/.config/pkgs/config.toml` (SPEC-tui §2).
- JSON schema accepted: `1` only; any other value is reported as `pkgs schema N, this TUI speaks 1` (SPEC-tui §4.6).
- Identity of a row is `(source, name)` (SPEC-tui §7, §13).
- Key map is exactly SPEC-tui §7–§8; view set is exactly §6; clipboard backend order is exactly §8.
- Exit codes: 0 quit, 1 usage, 4 pkgs not found (SPEC-tui §9). `argparse` defaults to 2 on usage errors; it must be overridden to 1.
- Minimum terminal 80×24; below it sidebar and details collapse and the status bar carries only toasts (SPEC-tui §5).
- Installed name is `~/.local/bin/pkgs-tui-py`; this plan never creates `~/.local/bin/pkgs-tui` (SPEC-tui §3).
- Commits: each `Commit` step runs only after the developer gives an explicit go-ahead for that commit. Message format is gitmoji — `<emoji> <scope>: <Sentence-case subject>` — plus optional body. No tool-attribution trailer of any kind (no `Co-Authored-By`, no `Claude-Session`, no generated-with line).
- Heredoc delimiters are never `EOF`; use `COMMIT_MSG` or another descriptive label.
- British spelling in every string a user reads.
- Fixture shapes follow SPEC-pkgs §6 exactly. `pkgs diff --json` is SPEC-pkgs §5.5: `{"schema":1,"baseline":"<id>","added":[Package],"removed":[Package],"changed":[{"before":Package,"after":Package}]}`. `pkgs snapshot --json` is `{"schema":1,"id":"<stem>","path":"<file>","packages":<int>}`. Unavailable sources still emit a `source` event with `count` 0 and `packages` `[]`.
- The fake `pkgs` in `../tui-fixtures/bin/pkgs` is owned by this plan and consumed by `tui-rust/PLAN.md`; its contract is SPEC-tui §11 verbatim (`PKGS_FAKE_FIXTURE` name or absolute path, `PKGS_FAKE_NO_SNAPSHOT=1`, `--version` prints `pkgs 0.1.0`). Do not add knobs the Rust plan cannot see without updating SPEC-tui §11.
- Default sorts with no state file: `all` → `name`, `recent` → `installed`, `diff` → `source` (SPEC-tui §7).
- `--since` accepts only `1h|24h|7d|30d`; the `N` key still cycles through `all` (SPEC-tui §6, §9).
- Focus: `Tab` or `Left` moves focus from the table to the sidebar; `Tab`, `Right` or `Esc` moves it back; `Space` toggles the focused sidebar row (SPEC-tui §7).

## Review Focus

1. `installed_at` later than now (clock skew, restored snapshot): relative time must read `just now`, never a negative count. Pinned in Task 2.
2. Same `name` in two sources (`httpx` as uv entrypoint and loose file): two rows, both selectable, selection survives refresh. Pinned in Task 10.
3. Package with `path` null and `bins` empty (declarative TOML source): row renders the dash glyph, `y` toasts `no path for …`, nothing crashes. Pinned in Task 12.
4. `pkgs` dies mid-stream with no `end` event (killed, OOM): toast `pkgs failed: …`, cached rows stay, `r` works. Pinned in Task 4 and Task 7.
5. Terminal resized below 80×24 while the details pane is open: sidebar and details hide, status shows only toasts, resize back restores them. Pinned in Task 13.

---

### Task 1: Shared fixtures and the fake `pkgs` replayer

**Files:**
- Create: `../tui-fixtures/bin/pkgs`
- Create: `../tui-fixtures/envelope-full.json`, `../tui-fixtures/envelope-empty.json`, `../tui-fixtures/jsonl-full.txt`, `../tui-fixtures/jsonl-adapter-error.txt`, `../tui-fixtures/jsonl-malformed.txt`, `../tui-fixtures/start-schema-2.txt`, `../tui-fixtures/diff-full.json`
- Create: `tests/_load.py`
- Test: `tests/test_fake_pkgs.py`

**Interfaces:**
- Produces: executable `../tui-fixtures/bin/pkgs` honouring `--jsonl`, `--cached --json`, `diff --json`, `snapshot --json`, `--version` (prints `pkgs 0.1.0`). Environment knobs, all optional: `PKGS_FAKE_FIXTURE` (fixture name inside `tui-fixtures/` or an absolute path; default `jsonl-full.txt`; drives `--jsonl`), `PKGS_FAKE_CACHE` (envelope for `--cached --json`; default `envelope-full.json`), `PKGS_FAKE_DIFF` (default `diff-full.json`), `PKGS_FAKE_NO_SNAPSHOT=1` (`diff --json` exits 3 with `no snapshot yet` on stderr), `PKGS_FAKE_SNAPSHOT_ID`, `PKGS_FAKE_FAIL`, `PKGS_FAKE_LOG`, `PKGS_FAKE_DELAY`.
- Produces: `tests/_load.py` with `load_module() -> ModuleType`, constants `ROOT`, `FIXTURES`, `FAKE_PKGS`.

- [ ] **Step 1: Write the module loader used by every test**

`tests/_load.py`:

```python
#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.11"
# dependencies = []
# ///
"""Load ../pkgs-tui.py as module `pkgs_tui`. The filename is hyphenated, so importlib."""
from __future__ import annotations

import importlib.util
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent
FIXTURES = ROOT.parent / "tui-fixtures"
FAKE_PKGS = FIXTURES / "bin" / "pkgs"


def load_module():
    if "pkgs_tui" in sys.modules:
        return sys.modules["pkgs_tui"]
    spec = importlib.util.spec_from_file_location("pkgs_tui", ROOT / "pkgs-tui.py")
    assert spec is not None and spec.loader is not None
    mod = importlib.util.module_from_spec(spec)
    sys.modules["pkgs_tui"] = mod
    spec.loader.exec_module(mod)
    return mod
```

- [ ] **Step 2: Write the failing test for the fake**

`tests/test_fake_pkgs.py`:

```python
#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.11"
# dependencies = ["pytest"]
# ///
"""The fake pkgs replays fixtures exactly and exits with the code the fixture names."""
from __future__ import annotations

import json
import os
import subprocess
import sys

import pytest

from _load import FAKE_PKGS, FIXTURES

BASE_ENV = {"PATH": os.environ["PATH"], "HOME": os.environ["HOME"]}


def run(args, **env):
    return subprocess.run([str(FAKE_PKGS), *args], capture_output=True, text=True, env={**BASE_ENV, **env})


def test_jsonl_default_fixture_is_full_and_exits_zero():
    r = run(["--jsonl"])
    assert r.returncode == 0
    lines = [json.loads(l) for l in r.stdout.splitlines() if l.strip()]
    assert lines[0]["event"] == "start" and lines[0]["schema"] == 1
    assert lines[-1] == {"event": "end", "exit": 0}
    assert sum(len(l["packages"]) for l in lines if l["event"] == "source") == 9


def test_fixture_by_name_and_by_absolute_path_agree():
    by_name = run(["--jsonl"], PKGS_FAKE_FIXTURE="jsonl-full.txt")
    by_path = run(["--jsonl"], PKGS_FAKE_FIXTURE=str(FIXTURES / "jsonl-full.txt"))
    assert by_name.stdout == by_path.stdout and by_name.returncode == by_path.returncode == 0


def test_jsonl_adapter_error_exits_two():
    r = run(["--jsonl"], PKGS_FAKE_FIXTURE="jsonl-adapter-error.txt")
    assert r.returncode == 2
    snap = [json.loads(l) for l in r.stdout.splitlines() if '"id": "snap"' in l or '"id":"snap"' in l]
    assert any(l.get("event") == "source" and l["source"]["error"] for l in snap)


def test_jsonl_without_end_event_exits_nine():
    r = run(["--jsonl"], PKGS_FAKE_FIXTURE="jsonl-malformed.txt")
    assert r.returncode == 9
    assert "this is not json" in r.stdout


def test_cached_prints_envelope_fixture():
    r = run(["--cached", "--json"])
    assert r.returncode == 0
    assert json.loads(r.stdout)["schema"] == 1 and len(json.loads(r.stdout)["packages"]) == 9
    r = run(["--cached", "--json"], PKGS_FAKE_CACHE="envelope-empty.json")
    assert json.loads(r.stdout)["packages"] == []


def test_diff_prints_fixture_by_default():
    r = run(["diff", "--json"])
    d = json.loads(r.stdout)
    assert r.returncode == 0
    assert d["schema"] == 1 and d["baseline"] == "20260916T090000"
    assert {"added", "removed", "changed"} <= d.keys()


def test_diff_no_snapshot_knob_exits_three():
    r = run(["diff", "--json"], PKGS_FAKE_NO_SNAPSHOT="1")
    assert r.returncode == 3
    assert r.stderr.strip() == "no snapshot yet"


def test_snapshot_prints_shape_and_logs_argv(tmp_path):
    log = tmp_path / "log"
    r = run(["snapshot", "--json"], PKGS_FAKE_LOG=str(log), PKGS_FAKE_SNAPSHOT_ID="20260101T000000-t")
    d = json.loads(r.stdout)
    assert d == {"schema": 1, "id": "20260101T000000-t", "path": "/tmp/fake-snapshots/20260101T000000-t.json", "packages": 9}
    assert log.read_text().strip() == "snapshot --json"


def test_version():
    r = run(["--version"])
    assert r.returncode == 0 and r.stdout.strip() == "pkgs 0.1.0"


def test_fail_knob_fails_any_invocation():
    r = run(["--jsonl"], PKGS_FAKE_FAIL="7")
    assert r.returncode == 7
    assert "fake failure" in r.stderr


def test_every_fixture_file_parses():
    for name in ("envelope-full.json", "envelope-empty.json", "diff-full.json"):
        json.loads((FIXTURES / name).read_text())
    for name in ("jsonl-full.txt", "jsonl-adapter-error.txt", "start-schema-2.txt"):
        for line in (FIXTURES / name).read_text().splitlines():
            json.loads(line)


if __name__ == "__main__":
    sys.exit(pytest.main([__file__, "-v", *sys.argv[1:]]))
```

- [ ] **Step 3: Run it to verify it fails**

```bash
cd ~/dev/personal/pkgs/tui-python && chmod +x tests/_load.py tests/test_fake_pkgs.py && ./tests/test_fake_pkgs.py
```

Expected: every test errors with `FileNotFoundError` on `../tui-fixtures/bin/pkgs` or a missing fixture.

- [ ] **Step 4: Write the fake `pkgs`**

`../tui-fixtures/bin/pkgs`:

```python
#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.11"
# dependencies = []
# ///
"""Fake `pkgs` for TUI tests (contract: SPEC-tui §11). Replays fixture files from this directory's parent.

PKGS_FAKE_FIXTURE      fixture name or absolute path replayed for `pkgs --jsonl` (default jsonl-full.txt);
                       exit = the end event's "exit", 9 if there is no end event
PKGS_FAKE_CACHE        envelope printed for `pkgs --cached --json` (default envelope-full.json)
PKGS_FAKE_DIFF         file printed for `pkgs diff --json` (default diff-full.json)
PKGS_FAKE_NO_SNAPSHOT  "1" makes `pkgs diff --json` exit 3 with "no snapshot yet" on stderr
PKGS_FAKE_SNAPSHOT_ID  id printed by `pkgs snapshot --json` (default 20260923T154012-fake)
PKGS_FAKE_FAIL         exit with this code after writing "fake failure" to stderr, any argv
PKGS_FAKE_LOG          append argv (space-joined) to this file on every invocation
PKGS_FAKE_DELAY        seconds to sleep after each replayed line (progressive-load tests)
"""
from __future__ import annotations

import json
import os
import sys
import time
from pathlib import Path

FIXTURES = Path(__file__).resolve().parent.parent


def fixture(env_name: str, default: str) -> Path:
    value = os.environ.get(env_name, default)
    return Path(value) if "/" in value else FIXTURES / value


def main(argv: list[str]) -> int:
    env = os.environ
    if env.get("PKGS_FAKE_LOG"):
        with open(env["PKGS_FAKE_LOG"], "a", encoding="utf-8") as fh:
            fh.write(" ".join(argv) + "\n")
    if env.get("PKGS_FAKE_FAIL"):
        sys.stderr.write("fake failure\n")
        return int(env["PKGS_FAKE_FAIL"])
    if argv[:1] == ["--version"]:
        print("pkgs 0.1.0")
        return 0
    if argv[:1] == ["diff"]:
        if env.get("PKGS_FAKE_NO_SNAPSHOT") == "1":
            sys.stderr.write("no snapshot yet\n")
            return 3
        sys.stdout.write(fixture("PKGS_FAKE_DIFF", "diff-full.json").read_text(encoding="utf-8"))
        return 0
    if argv[:1] == ["snapshot"]:
        sid = env.get("PKGS_FAKE_SNAPSHOT_ID", "20260923T154012-fake")
        count = len(json.loads(fixture("PKGS_FAKE_CACHE", "envelope-full.json").read_text(encoding="utf-8"))["packages"])
        print(json.dumps({"schema": 1, "id": sid, "path": f"/tmp/fake-snapshots/{sid}.json", "packages": count}))
        return 0
    if "--cached" in argv:
        sys.stdout.write(fixture("PKGS_FAKE_CACHE", "envelope-full.json").read_text(encoding="utf-8"))
        return 0
    if "--jsonl" in argv:
        path = fixture("PKGS_FAKE_FIXTURE", "jsonl-full.txt")
        delay = float(env.get("PKGS_FAKE_DELAY", "0"))
        code = 9
        with open(path, encoding="utf-8") as fh:
            for line in fh:
                sys.stdout.write(line)
                sys.stdout.flush()
                if delay:
                    time.sleep(delay)
                try:
                    d = json.loads(line)
                except json.JSONDecodeError:
                    continue
                if isinstance(d, dict) and d.get("event") == "end":
                    code = int(d.get("exit", 0))
        return code
    sys.stderr.write(f"fake pkgs: unsupported argv {argv!r}\n")
    return 1


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
```

- [ ] **Step 5: Write `envelope-full.json`**

Nine packages across eight sources, values taken from the real box on 23 September 2026. Keep the `(source, name)` ordering.

```json
{
  "schema": 1,
  "generated_at": "2026-09-23T14:00:00+02:00",
  "host": "wsl-box",
  "pkgs_version": "0.1.0",
  "sources": [
    {"id": "apt", "label": "APT", "available": true, "enabled": true, "count": 0, "duration_ms": 310, "error": null},
    {"id": "brew", "label": "Homebrew", "available": true, "enabled": true, "count": 1, "duration_ms": 900, "error": null},
    {"id": "cargo", "label": "Cargo", "available": true, "enabled": true, "count": 1, "duration_ms": 12, "error": null},
    {"id": "flatpak", "label": "Flatpak", "available": true, "enabled": true, "count": 1, "duration_ms": 220, "error": null},
    {"id": "go", "label": "Go", "available": true, "enabled": true, "count": 0, "duration_ms": 40, "error": null},
    {"id": "loose", "label": "Loose files", "available": true, "enabled": true, "count": 1, "duration_ms": 25, "error": null},
    {"id": "npm", "label": "npm", "available": true, "enabled": true, "count": 2, "duration_ms": 640, "error": null},
    {"id": "pipx", "label": "pipx", "available": false, "enabled": true, "count": 0, "duration_ms": 0, "error": null},
    {"id": "pnpm", "label": "pnpm", "available": true, "enabled": true, "count": 0, "duration_ms": 380, "error": null},
    {"id": "snap", "label": "Snap", "available": true, "enabled": true, "count": 1, "duration_ms": 410, "error": null},
    {"id": "uv", "label": "uv tool", "available": true, "enabled": true, "count": 1, "duration_ms": 130, "error": null},
    {"id": "webi", "label": "webi", "available": true, "enabled": true, "count": 1, "duration_ms": 8, "error": null}
  ],
  "packages": [
    {"name": "fzf", "version": "0.74.4", "source": "brew", "scope": "user", "path": "/home/linuxbrew/.linuxbrew/bin/fzf", "bins": ["fzf"], "installed_at": "2026-01-14T12:13:45+02:00", "installed_at_basis": "manager", "requested": true, "origin": "homebrew/core", "commands": {"remove": "brew uninstall fzf", "upgrade": "brew upgrade fzf", "info": "brew info fzf"}, "extra": {"tap": "homebrew/core", "linked": true}},
    {"name": "ekphos", "version": "0.50.20", "source": "cargo", "scope": "user", "path": "/home/wsl/.cargo/bin/ekphos", "bins": ["ekphos"], "installed_at": "2026-09-23T10:44:42+02:00", "installed_at_basis": "mtime:/home/wsl/.cargo/bin/ekphos", "requested": true, "origin": "crates.io", "commands": {"remove": "cargo uninstall ekphos", "upgrade": "cargo install ekphos", "info": "cargo info ekphos"}, "extra": {"profile": "release", "target": "x86_64-unknown-linux-gnu", "features": []}},
    {"name": "com.vscodium.codium", "version": "1.89.1.24130", "source": "flatpak", "scope": "system", "path": "/var/lib/flatpak/exports/bin/com.vscodium.codium", "bins": ["com.vscodium.codium"], "installed_at": "2024-05-30T10:39:00+02:00", "installed_at_basis": "mtime:/var/lib/flatpak/app/com.vscodium.codium/current", "requested": true, "origin": "flathub", "commands": {"remove": "sudo flatpak uninstall com.vscodium.codium", "upgrade": "sudo flatpak update com.vscodium.codium", "info": "flatpak info com.vscodium.codium"}, "extra": {"ref": "app/com.vscodium.codium/x86_64/stable", "installation": "system"}},
    {"name": "claude", "version": null, "source": "loose", "scope": "user", "path": "/home/wsl/.local/bin/claude", "bins": ["claude"], "installed_at": "2026-09-23T07:38:00+02:00", "installed_at_basis": "mtime:/home/wsl/.local/bin/claude", "requested": true, "origin": "/home/wsl/.local/share/claude/versions/2.1.280", "commands": {"remove": "rm -- '/home/wsl/.local/bin/claude'", "info": "file '/home/wsl/.local/bin/claude'"}, "extra": {"kind": "symlink", "target": "/home/wsl/.local/share/claude/versions/2.1.280"}},
    {"name": "codeburn", "version": "0.9.8", "source": "npm", "scope": "user", "path": "/home/wsl/.local/opt/node-v24.11.1/lib/node_modules/codeburn", "bins": ["codeburn"], "installed_at": "2026-05-14T11:35:47+02:00", "installed_at_basis": "mtime:/home/wsl/.local/opt/node-v24.11.1/lib/node_modules/codeburn/package.json", "requested": true, "origin": "npm", "commands": {"remove": "npm rm -g codeburn", "upgrade": "npm i -g codeburn@latest", "info": "npm view codeburn"}, "extra": {"root": "/home/wsl/.local/opt/node-v24.11.1/lib/node_modules"}},
    {"name": "npm", "version": "11.18.0", "source": "npm", "scope": "user", "path": "/home/wsl/.local/opt/node-v24.11.1/lib/node_modules/npm", "bins": ["npm", "npx"], "installed_at": "2026-05-14T11:30:00+02:00", "installed_at_basis": "mtime:/home/wsl/.local/opt/node-v24.11.1/lib/node_modules/npm/package.json", "requested": false, "origin": "npm", "commands": {"remove": "npm rm -g npm", "upgrade": "npm i -g npm@latest", "info": "npm view npm"}, "extra": {"root": "/home/wsl/.local/opt/node-v24.11.1/lib/node_modules"}},
    {"name": "glow", "version": "2.1.0", "source": "snap", "scope": "system", "path": "/snap/bin/glow", "bins": ["glow"], "installed_at": "2026-09-17T01:29:47+02:00", "installed_at_basis": "mtime:/snap/glow/current", "requested": true, "origin": "latest/stable", "commands": {"remove": "sudo snap remove glow", "upgrade": "sudo snap refresh glow", "info": "snap info glow"}, "extra": {"rev": "12", "publisher": "charmbracelet", "notes": "-"}},
    {"name": "aider-chat", "version": "0.86.1", "source": "uv", "scope": "user", "path": "/home/wsl/.local/bin/aider", "bins": ["aider"], "installed_at": "2025-05-23T09:12:00+02:00", "installed_at_basis": "mtime:/home/wsl/.local/share/uv/tools/aider-chat/uv-receipt.toml", "requested": true, "origin": "python3.12", "commands": {"remove": "uv tool uninstall aider-chat", "upgrade": "uv tool upgrade aider-chat", "info": "uv tool list"}, "extra": {"python": "python3.12", "requirements": ["aider-chat", "pip"]}},
    {"name": "lsd", "version": "1.2.0", "source": "webi", "scope": "user", "path": "/home/wsl/.local/bin/lsd", "bins": ["lsd"], "installed_at": "2026-03-02T18:20:11+02:00", "installed_at_basis": "mtime:/home/wsl/.local/bin/lsd", "requested": true, "origin": "webi", "commands": {"remove": "rm -- '/home/wsl/.local/bin/lsd' && rm -rf -- '/home/wsl/.local/opt/lsd-v1.2.0'", "upgrade": "webi lsd", "info": "ls -la '/home/wsl/.local/opt/lsd-v1.2.0'"}, "extra": {"versions": ["1.2.0"], "active": true, "dir": "lsd-v1.2.0"}}
  ]
}
```

- [ ] **Step 6: Write `envelope-empty.json`**

Same `sources` array as Step 5 with every `count` set to `0`, and `"packages": []`.

- [ ] **Step 7: Write `jsonl-full.txt`**

One JSON object per line, no blank lines. Line 1 is the `start` event with the twelve sources from Step 5 stripped to `id`, `label`, `available`, `enabled`. Then one `source` line per source in the order apt, brew, cargo, flatpak, go, loose, npm, pipx, pnpm, snap, uv, webi, each `{"event":"source","source":<Source as in Step 5>,"packages":[<that source's packages from Step 5>]}`. Last line `{"event":"end","exit":0}`. Fourteen lines total. Generate it rather than hand-typing:

```bash
cd ~/dev/personal/pkgs/tui-fixtures && python3 - <<'GEN'
import json
env = json.load(open("envelope-full.json"))
lines = [json.dumps({"event": "start", "schema": 1, "generated_at": env["generated_at"],
                     "sources": [{k: s[k] for k in ("id", "label", "available", "enabled")} for s in env["sources"]]})]
for s in env["sources"]:
    pk = [p for p in env["packages"] if p["source"] == s["id"]]
    lines.append(json.dumps({"event": "source", "source": s, "packages": pk}))
lines.append(json.dumps({"event": "end", "exit": 0}))
open("jsonl-full.txt", "w").write("\n".join(lines) + "\n")
GEN
```

(`python3` here is the system interpreter running an inline generator once; it is not a script file, so the PEP 723 rule does not apply. If you prefer, save it as `../tui-fixtures/gen-jsonl.py` with the header and `dependencies = []`.)

- [ ] **Step 8: Write `jsonl-adapter-error.txt`, `jsonl-malformed.txt`, `start-schema-2.txt`**

`jsonl-adapter-error.txt`: copy of `jsonl-full.txt` with the snap line replaced by

```json
{"event":"source","source":{"id":"snap","label":"Snap","available":true,"enabled":true,"count":0,"duration_ms":4012,"error":"snap list: exit 1: error: cannot communicate with server: timeout"},"packages":[]}
```

and the last line `{"event":"end","exit":2}`.

`jsonl-malformed.txt`: the first two lines of `jsonl-full.txt` (start, apt), then the literal line `this is not json`, then the remaining lines of `jsonl-full.txt` **without** the end line.

`start-schema-2.txt`: two lines,

```json
{"event":"start","schema":2,"generated_at":"2026-09-23T14:00:00+02:00","sources":[{"id":"apt","label":"APT","available":true,"enabled":true}]}
{"event":"end","exit":0}
```

- [ ] **Step 9: Write `diff-full.json`**

```json
{
  "schema": 1,
  "baseline": "20260916T090000",
  "added": [
    {"name": "ekphos", "version": "0.50.20", "source": "cargo", "scope": "user", "path": "/home/wsl/.cargo/bin/ekphos", "bins": ["ekphos"], "installed_at": "2026-09-23T10:44:42+02:00", "installed_at_basis": "mtime:/home/wsl/.cargo/bin/ekphos", "requested": true, "origin": "crates.io", "commands": {"remove": "cargo uninstall ekphos", "upgrade": "cargo install ekphos", "info": "cargo info ekphos"}, "extra": {"profile": "release", "target": "x86_64-unknown-linux-gnu", "features": []}}
  ],
  "removed": [
    {"name": "tokei", "version": "12.1.2", "source": "cargo", "scope": "user", "path": "/home/wsl/.cargo/bin/tokei", "bins": ["tokei"], "installed_at": "2025-11-02T09:00:00+02:00", "installed_at_basis": "mtime:/home/wsl/.cargo/bin/tokei", "requested": true, "origin": "crates.io", "commands": {"remove": "cargo uninstall tokei", "upgrade": "cargo install tokei", "info": "cargo info tokei"}, "extra": {"profile": "release", "target": "x86_64-unknown-linux-gnu", "features": []}}
  ],
  "changed": [
    {
      "before": {"name": "glow", "version": "2.0.0", "source": "snap", "scope": "system", "path": "/snap/bin/glow", "bins": ["glow"], "installed_at": "2026-08-01T01:00:00+02:00", "installed_at_basis": "mtime:/snap/glow/current", "requested": true, "origin": "latest/stable", "commands": {"remove": "sudo snap remove glow", "upgrade": "sudo snap refresh glow", "info": "snap info glow"}, "extra": {"rev": "11", "publisher": "charmbracelet", "notes": "-"}},
      "after": {"name": "glow", "version": "2.1.0", "source": "snap", "scope": "system", "path": "/snap/bin/glow", "bins": ["glow"], "installed_at": "2026-09-17T01:29:47+02:00", "installed_at_basis": "mtime:/snap/glow/current", "requested": true, "origin": "latest/stable", "commands": {"remove": "sudo snap remove glow", "upgrade": "sudo snap refresh glow", "info": "snap info glow"}, "extra": {"rev": "12", "publisher": "charmbracelet", "notes": "-"}}
    }
  ]
}
```

- [ ] **Step 10: Make the fake executable and run the tests**

```bash
chmod +x ~/dev/personal/pkgs/tui-fixtures/bin/pkgs && cd ~/dev/personal/pkgs/tui-python && ./tests/test_fake_pkgs.py
```

Expected: 12 passed.

- [ ] **Step 11: Commit**

```bash
cd ~/dev/personal/pkgs && git add tui-fixtures tui-python/tests/_load.py tui-python/tests/test_fake_pkgs.py
git commit -m "test(tui): add shared pkgs fixtures and fake replayer"
```

---

### Task 2: Pure helpers — glyphs, relative time, path abbreviation, fuzzy rank, sort keys

**Files:**
- Create: `pkgs-tui.py` (header, imports, helpers section)
- Test: `tests/test_helpers.py`

**Interfaces:**
- Produces: `Glyphs` dataclass, `UNICODE_GLYPHS`, `ASCII_GLYPHS`; `relative_time(when: datetime | None, now: datetime, glyphs=UNICODE_GLYPHS) -> str`; `absolute_time(when, glyphs) -> str`; `abbreviate_path(path: str | None, width: int, home: str, ellipsis: str = "…") -> str`; `RECENT_WINDOWS = ("1h","24h","7d","30d","all")`; `parse_since(s: str) -> timedelta | None`; `fuzzy_rank(query: str, candidates: Iterable[str]) -> int | None` with `RANK_EXACT=0 … RANK_SUBSEQUENCE=3`; `version_tuple(v: str) -> tuple`; `SORT_MODES = ("name","installed","source","version")`; `next_sort(mode) -> str`; `sort_key(mode) -> Callable[[Package], tuple]` (Package arrives in Task 3; `sort_key` only reads `.name .source .installed_at .version`, so it is tested here with a stub).

- [ ] **Step 1: Write the failing tests**

`tests/test_helpers.py`:

```python
#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.11"
# dependencies = ["pytest", "textual"]
# ///
"""Table-driven tests for the pure helpers (SPEC-tui §5 INSTALLED/PATH, §7 filter and sort)."""
from __future__ import annotations

import sys
from dataclasses import dataclass
from datetime import datetime, timedelta

import pytest

from _load import load_module

m = load_module()
NOW = datetime.fromisoformat("2026-09-23T16:00:00+02:00")


@pytest.mark.parametrize("delta,expected", [
    (timedelta(seconds=5), "just now"),
    (timedelta(seconds=-90), "just now"),            # clock skew: never negative
    (timedelta(minutes=3), "3m ago"),
    (timedelta(hours=5, minutes=20), "5h ago"),
    (timedelta(days=6, hours=14), "6d ago"),
    (timedelta(days=45), "1mo ago"),
    (timedelta(days=800), "2y ago"),
])
def test_relative_time(delta, expected):
    assert m.relative_time(NOW - delta, NOW) == expected


def test_relative_time_none_is_dash_in_both_glyph_sets():
    assert m.relative_time(None, NOW) == "–"
    assert m.relative_time(None, NOW, m.ASCII_GLYPHS) == "-"


def test_absolute_time():
    assert m.absolute_time(datetime.fromisoformat("2026-09-23T10:44:42+02:00"), m.UNICODE_GLYPHS) == "23 Sep 2026 10:44"
    assert m.absolute_time(None, m.ASCII_GLYPHS) == "-"


@pytest.mark.parametrize("path,width,expected", [
    ("/home/wsl/.cargo/bin/ekphos", 80, "~/.cargo/bin/ekphos"),
    ("/home/wsl", 80, "~"),
    ("/home/wslx/bin", 80, "/home/wslx/bin"),          # prefix must be a path component
    ("/snap/bin/glow", 80, "/snap/bin/glow"),
    ("/home/wsl/.local/opt/node-v24.11.1/lib/node_modules/codeburn", 20, "…b_modules/codeburn"),
    ("/snap/bin/glow", 0, "/snap/bin/glow"),           # 0 = unlimited
    ("/snap/bin/glow", 1, "…"),
    (None, 20, "–"),
])
def test_abbreviate_path(path, width, expected):
    assert m.abbreviate_path(path, width, "/home/wsl") == expected


def test_abbreviate_path_ascii_ellipsis():
    assert m.abbreviate_path("/snap/bin/glow", 8, "/home/wsl", ellipsis="...") == ".../glow"


@pytest.mark.parametrize("s,expected", [
    ("1h", timedelta(hours=1)), ("24h", timedelta(hours=24)), ("7d", timedelta(days=7)),
    ("30d", timedelta(days=30)), ("all", None),
])
def test_parse_since(s, expected):
    assert m.parse_since(s) == expected


def test_parse_since_rejects_garbage():
    with pytest.raises(ValueError):
        m.parse_since("fortnight")


@pytest.mark.parametrize("query,cands,expected", [
    ("", ["anything"], m.RANK_EXACT),
    ("glow", ["glow"], m.RANK_EXACT),
    ("GLOW", ["glow"], m.RANK_EXACT),
    ("  glow ", ["glow"], m.RANK_EXACT),
    ("gl", ["glow"], m.RANK_PREFIX),
    ("low", ["glow"], m.RANK_SUBSTRING),
    ("ekp", ["ekphos"], m.RANK_PREFIX),
    ("cmn", ["claude-monitor"], m.RANK_SUBSEQUENCE),
    ("aider", ["aider-chat", "aider"], m.RANK_EXACT),   # best over candidates
    ("zzz", ["glow", "ekphos"], None),
])
def test_fuzzy_rank(query, cands, expected):
    assert m.fuzzy_rank(query, cands) == expected


def test_version_tuple_orders_numerically():
    vs = ["0.9.8", "0.10.0", "0.9.10", "1.0.0-rc1", "1.0.0"]
    assert sorted(vs, key=m.version_tuple) == ["0.9.8", "0.9.10", "0.10.0", "1.0.0", "1.0.0-rc1"]


@dataclass
class Stub:
    name: str
    source: str
    installed_at: datetime | None
    version: str | None


ROWS = [
    Stub("glow", "snap", NOW - timedelta(days=6), "2.1.0"),
    Stub("ekphos", "cargo", NOW - timedelta(hours=5), "0.50.20"),
    Stub("claude", "loose", None, None),
    Stub("Aider", "uv", NOW - timedelta(days=400), "0.86.1"),
]


def names(rows, mode):
    return [r.name for r in sorted(rows, key=m.sort_key(mode))]


def test_sort_modes():
    assert names(ROWS, "name") == ["Aider", "claude", "ekphos", "glow"]          # case-insensitive
    assert names(ROWS, "installed") == ["ekphos", "glow", "Aider", "claude"]     # newest first, nulls last
    assert names(ROWS, "source") == ["ekphos", "claude", "glow", "Aider"]
    assert names(ROWS, "version") == ["ekphos", "Aider", "glow", "claude"]       # nulls last


def test_next_sort_cycles():
    seq = ["name"]
    for _ in range(4):
        seq.append(m.next_sort(seq[-1]))
    assert seq == ["name", "installed", "source", "version", "name"]


if __name__ == "__main__":
    sys.exit(pytest.main([__file__, "-v", *sys.argv[1:]]))
```

- [ ] **Step 2: Run to verify it fails**

```bash
cd ~/dev/personal/pkgs/tui-python && chmod +x tests/test_helpers.py && ./tests/test_helpers.py
```

Expected: `FileNotFoundError` for `pkgs-tui.py` (module missing).

- [ ] **Step 3: Write the script header and helpers**

`pkgs-tui.py`:

```python
#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.11"
# dependencies = ["textual"]
# ///
"""pkgs-tui: full-screen browser over the pkgs inventory. Behaviour: ../SPEC-tui.md.

Data comes only from `pkgs --jsonl` (live) and $XDG_CACHE_HOME/pkgs/last.json (cache).
Action keys copy manager commands to the clipboard. Nothing is ever executed.
"""
from __future__ import annotations

import argparse
import base64
import json
import os
import re
import shutil
import subprocess
import sys
import tomllib
from collections.abc import Callable, Iterable, Iterator, Mapping
from dataclasses import dataclass, field
from datetime import datetime, timedelta
from pathlib import Path
from typing import Any

from rich.text import Text
from textual import events, work
from textual.app import App, ComposeResult
from textual.binding import Binding
from textual.containers import Horizontal, Vertical
from textual.message import Message
from textual.screen import ModalScreen
from textual.widgets import DataTable, Input, Label, ListItem, ListView, Static
from textual.widgets.data_table import RowDoesNotExist

__version__ = "0.1.0"
SCHEMA = 1

# ───────────────────────── glyphs and pure helpers ─────────────────────────


@dataclass(frozen=True)
class Glyphs:
    ellipsis: str
    dash: str
    pending: str
    done: str
    error: str
    unavailable: str
    checked: str
    unchecked: str


UNICODE_GLYPHS = Glyphs("…", "–", "◌", "●", "✗", "–", "[x]", "[ ]")
ASCII_GLYPHS = Glyphs("...", "-", "o", "*", "x", "-", "[x]", "[ ]")


def relative_time(when: datetime | None, now: datetime, glyphs: Glyphs = UNICODE_GLYPHS) -> str:
    if when is None:
        return glyphs.dash
    secs = int((now - when).total_seconds())
    if secs < 60:
        return "just now"
    minutes = secs // 60
    if minutes < 60:
        return f"{minutes}m ago"
    hours = minutes // 60
    if hours < 24:
        return f"{hours}h ago"
    days = hours // 24
    if days < 30:
        return f"{days}d ago"
    if days < 365:
        return f"{days // 30}mo ago"
    return f"{days // 365}y ago"


def absolute_time(when: datetime | None, glyphs: Glyphs) -> str:
    return glyphs.dash if when is None else when.strftime("%d %b %Y %H:%M")


def abbreviate_path(path: str | None, width: int, home: str, ellipsis: str = "…") -> str:
    if path is None:
        return "–" if ellipsis == "…" else "-"
    shown = path
    if home and (path == home or path.startswith(home.rstrip("/") + "/")):
        shown = "~" + path[len(home.rstrip("/")):]
    if width <= 0 or len(shown) <= width:
        return shown
    keep = width - len(ellipsis)
    return ellipsis if keep <= 0 else ellipsis + shown[-keep:]


RECENT_WINDOWS = ("1h", "24h", "7d", "30d", "all")


def parse_since(s: str) -> timedelta | None:
    if s == "all":
        return None
    match = re.fullmatch(r"(\d+)([hdw])", s)
    if not match:
        raise ValueError(f"bad window {s!r}; use one of {', '.join(RECENT_WINDOWS)}")
    n, unit = int(match.group(1)), match.group(2)
    return timedelta(**{"h": "hours", "d": "days", "w": "weeks"}[unit] and {"hours": n} if unit == "h" else {"days": n * (7 if unit == "w" else 1)})


RANK_EXACT, RANK_PREFIX, RANK_SUBSTRING, RANK_SUBSEQUENCE = 0, 1, 2, 3


def _rank_one(q: str, candidate: str) -> int | None:
    s = candidate.lower()
    if s == q:
        return RANK_EXACT
    if s.startswith(q):
        return RANK_PREFIX
    if q in s:
        return RANK_SUBSTRING
    it = iter(s)
    if all(ch in it for ch in q):
        return RANK_SUBSEQUENCE
    return None


def fuzzy_rank(query: str, candidates: Iterable[str]) -> int | None:
    q = query.strip().lower()
    if not q:
        return RANK_EXACT
    ranks = [r for r in (_rank_one(q, c) for c in candidates) if r is not None]
    return min(ranks) if ranks else None


def version_tuple(v: str) -> tuple:
    parts = [p for p in re.split(r"[^0-9A-Za-z]+", v.strip()) if p]
    return tuple((0, int(p)) if p.isdigit() else (1, p.lower()) for p in parts)


SORT_MODES = ("name", "installed", "source", "version")


def next_sort(mode: str) -> str:
    return SORT_MODES[(SORT_MODES.index(mode) + 1) % len(SORT_MODES)]


def sort_key(mode: str) -> Callable[[Any], tuple]:
    def by_name(p: Any) -> tuple:
        return (p.name.lower(), p.source)

    if mode == "name":
        return by_name
    if mode == "installed":
        return lambda p: (p.installed_at is None, -(p.installed_at.timestamp()) if p.installed_at else 0.0, by_name(p))
    if mode == "source":
        return lambda p: (p.source, by_name(p))
    if mode == "version":
        return lambda p: (p.version is None, version_tuple(p.version or ""), by_name(p))
    raise ValueError(f"unknown sort mode {mode!r}")
```

Then simplify `parse_since` (the one-liner above is deliberately unreadable; replace it before running):

```python
def parse_since(s: str) -> timedelta | None:
    if s == "all":
        return None
    match = re.fullmatch(r"(\d+)([hdw])", s)
    if not match:
        raise ValueError(f"bad window {s!r}; use one of {', '.join(RECENT_WINDOWS)}")
    n, unit = int(match.group(1)), match.group(2)
    if unit == "h":
        return timedelta(hours=n)
    return timedelta(days=n * (7 if unit == "w" else 1))
```

- [ ] **Step 4: Run the tests**

```bash
cd ~/dev/personal/pkgs/tui-python && chmod +x pkgs-tui.py && ./tests/test_helpers.py
```

Expected: all pass. If `version_tuple` ordering of `1.0.0-rc1` fails, note that `(1, "rc1")` sorts after the shorter tuple only when the shorter is a strict prefix; that is the intended behaviour and matches the test.

- [ ] **Step 5: Commit**

```bash
cd ~/dev/personal/pkgs && git add tui-python/pkgs-tui.py tui-python/tests/test_helpers.py
git commit -m "feat(tui-python): pure helpers for time, paths, fuzzy rank and sort"
```

---

### Task 3: Data model, JSONL event parser, `Inventory`

**Files:**
- Modify: `pkgs-tui.py` (append model section after helpers)
- Test: `tests/test_model.py`

**Interfaces:**
- Produces: `parse_iso(s: str | None) -> datetime | None`; `Package` frozen dataclass with `.key -> tuple[str, str]` and `Package.from_dict(d) -> Package`; `Source` dataclass with `Source.from_dict(d)`, `.reported: bool`, `.state() -> "pending"|"done"|"error"|"unavailable"`; events `StartEvent(schema, generated_at, sources)`, `SourceEvent(source, packages)`, `EndEvent(exit)`, `MalformedLine(line)`, `RunFailed(exit, stderr)`, `NotFound(hint)`; `Event` union; `parse_event(line: str) -> Event`; `SchemaMismatch(Exception)` with `.schema`; `Inventory` with `load_envelope(env: dict)`, `apply_start(ev)`, `apply_source(ev)`, `finish_live(generated_at: datetime)`, `rows() -> list[Package]`, `is_confirmed(pkg) -> bool`, attributes `sources: dict[str, Source]`, `packages: dict[tuple[str,str], Package]`, `generated_at`, `from_cache`.

- [ ] **Step 1: Write the failing tests**

`tests/test_model.py`:

```python
#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.11"
# dependencies = ["pytest", "textual"]
# ///
"""Package/Source parsing, JSONL events and Inventory state transitions (SPEC-tui §4, SPEC-pkgs §6)."""
from __future__ import annotations

import json
import sys
from datetime import datetime

import pytest

from _load import FIXTURES, load_module

m = load_module()
ENVELOPE = json.loads((FIXTURES / "envelope-full.json").read_text())
JSONL = (FIXTURES / "jsonl-full.txt").read_text().splitlines()


def test_package_from_dict_round_trips_fields():
    p = m.Package.from_dict(ENVELOPE["packages"][1])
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


def test_parse_event_kinds():
    assert isinstance(m.parse_event(JSONL[0]), m.StartEvent)
    ev = m.parse_event(JSONL[2])
    assert isinstance(ev, m.SourceEvent) and ev.source.id == "brew" and ev.source.reported is True
    assert [p.name for p in ev.packages] == ["fzf"]
    assert m.parse_event(JSONL[-1]) == m.EndEvent(exit=0)


@pytest.mark.parametrize("line", ["this is not json", "[1,2]", '{"event":"start"}', '{"event":"weird"}', '{"event":"end","exit":"x"}'])
def test_parse_event_malformed(line):
    ev = m.parse_event(line)
    assert isinstance(ev, m.MalformedLine) and ev.line == line


def test_inventory_from_cache_then_live_confirms_per_source():
    inv = m.Inventory()
    inv.load_envelope(ENVELOPE)
    assert inv.from_cache is True and len(inv.rows()) == 9
    ekphos = inv.packages[("cargo", "ekphos")]
    assert inv.is_confirmed(ekphos) is False
    inv.apply_start(m.parse_event(JSONL[0]))
    assert inv.is_confirmed(ekphos) is False and len(inv.rows()) == 9      # cache rows kept
    inv.apply_source(m.parse_event(JSONL[3]))                              # cargo reports
    assert inv.is_confirmed(inv.packages[("cargo", "ekphos")]) is True
    assert inv.is_confirmed(inv.packages[("snap", "glow")]) is False
    inv.finish_live(datetime.fromisoformat("2026-09-23T16:00:00+02:00"))
    assert inv.from_cache is False


def test_inventory_source_event_replaces_that_source_only():
    inv = m.Inventory()
    inv.load_envelope(ENVELOPE)
    ev = m.parse_event(JSONL[3])                                            # cargo
    ev.packages = [m.Package.from_dict({"name": "just", "source": "cargo", "version": "1.58.0"})]
    inv.apply_source(ev)
    assert ("cargo", "ekphos") not in inv.packages and ("cargo", "just") in inv.packages
    assert ("snap", "glow") in inv.packages


def test_inventory_start_drops_sources_no_longer_listed():
    inv = m.Inventory()
    inv.load_envelope(ENVELOPE)
    start = m.parse_event(JSONL[0])
    start.sources = [s for s in start.sources if s.id != "snap"]
    inv.apply_start(start)
    assert ("snap", "glow") not in inv.packages and "snap" not in inv.sources


def test_inventory_rejects_other_schema():
    inv = m.Inventory()
    with pytest.raises(m.SchemaMismatch) as e:
        inv.load_envelope({**ENVELOPE, "schema": 2})
    assert str(e.value) == "pkgs schema 2, this TUI speaks 1"
    with pytest.raises(m.SchemaMismatch):
        inv.apply_start(m.parse_event((FIXTURES / "start-schema-2.txt").read_text().splitlines()[0]))


if __name__ == "__main__":
    sys.exit(pytest.main([__file__, "-v", *sys.argv[1:]]))
```

- [ ] **Step 2: Run to verify it fails**

```bash
cd ~/dev/personal/pkgs/tui-python && chmod +x tests/test_model.py && ./tests/test_model.py
```

Expected: `AttributeError: module 'pkgs_tui' has no attribute 'Package'`.

- [ ] **Step 3: Append the model section to `pkgs-tui.py`**

```python
# ───────────────────────── data model (SPEC-pkgs §6) ─────────────────────────


def parse_iso(s: str | None) -> datetime | None:
    if not s:
        return None
    try:
        return datetime.fromisoformat(s)
    except ValueError:
        return None


@dataclass(frozen=True)
class Package:
    name: str
    source: str
    version: str | None = None
    scope: str = "user"
    path: str | None = None
    bins: tuple[str, ...] = ()
    installed_at: datetime | None = None
    installed_at_basis: str = "unknown"
    requested: bool = True
    origin: str | None = None
    commands: dict[str, str] = field(default_factory=dict, compare=False)
    extra: dict[str, Any] = field(default_factory=dict, compare=False)

    @property
    def key(self) -> tuple[str, str]:
        return (self.source, self.name)

    @classmethod
    def from_dict(cls, d: Mapping[str, Any]) -> "Package":
        return cls(
            name=str(d["name"]),
            source=str(d["source"]),
            version=d.get("version"),
            scope=d.get("scope") or "user",
            path=d.get("path"),
            bins=tuple(d.get("bins") or ()),
            installed_at=parse_iso(d.get("installed_at")),
            installed_at_basis=d.get("installed_at_basis") or "unknown",
            requested=bool(d.get("requested", True)),
            origin=d.get("origin"),
            commands={k: v for k, v in (d.get("commands") or {}).items() if isinstance(v, str)},
            extra=dict(d.get("extra") or {}),
        )


@dataclass
class Source:
    id: str
    label: str
    available: bool = True
    enabled: bool = True
    count: int | None = None
    duration_ms: int | None = None
    error: str | None = None
    reported: bool = False

    @classmethod
    def from_dict(cls, d: Mapping[str, Any]) -> "Source":
        return cls(
            id=str(d["id"]), label=str(d.get("label") or d["id"]),
            available=bool(d.get("available", True)), enabled=bool(d.get("enabled", True)),
            count=d.get("count"), duration_ms=d.get("duration_ms"), error=d.get("error"),
        )

    def state(self) -> str:
        if not self.available:
            return "unavailable"
        if self.error:
            return "error"
        return "done" if self.reported else "pending"


@dataclass
class StartEvent:
    schema: int
    generated_at: str | None
    sources: list[Source]


@dataclass
class SourceEvent:
    source: Source
    packages: list[Package]


@dataclass
class EndEvent:
    exit: int


@dataclass
class MalformedLine:
    line: str


@dataclass
class RunFailed:
    exit: int
    stderr: str


@dataclass
class NotFound:
    hint: str


Event = StartEvent | SourceEvent | EndEvent | MalformedLine | RunFailed | NotFound


def parse_event(line: str) -> Event:
    try:
        d = json.loads(line)
    except json.JSONDecodeError:
        return MalformedLine(line)
    if not isinstance(d, dict):
        return MalformedLine(line)
    kind = d.get("event")
    try:
        if kind == "start":
            return StartEvent(int(d["schema"]), d.get("generated_at"), [Source.from_dict(s) for s in d["sources"]])
        if kind == "source":
            src = Source.from_dict(d["source"])
            src.reported = True
            return SourceEvent(src, [Package.from_dict(p) for p in d["packages"]])
        if kind == "end":
            return EndEvent(int(d["exit"]))
    except (KeyError, TypeError, ValueError):
        pass
    return MalformedLine(line)


class SchemaMismatch(Exception):
    def __init__(self, schema: Any) -> None:
        super().__init__(f"pkgs schema {schema}, this TUI speaks {SCHEMA}")
        self.schema = schema


class Inventory:
    """Rows keyed by (source, name); knows which sources the live run has confirmed."""

    def __init__(self) -> None:
        self.sources: dict[str, Source] = {}
        self.packages: dict[tuple[str, str], Package] = {}
        self.generated_at: datetime | None = None
        self.from_cache = False

    def load_envelope(self, env: Mapping[str, Any]) -> None:
        if env.get("schema") != SCHEMA:
            raise SchemaMismatch(env.get("schema"))
        self.sources = {s["id"]: Source.from_dict(s) for s in env.get("sources", [])}
        self.packages = {p.key: p for p in (Package.from_dict(d) for d in env.get("packages", []))}
        self.generated_at = parse_iso(env.get("generated_at"))
        self.from_cache = True

    def apply_start(self, ev: StartEvent) -> None:
        if ev.schema != SCHEMA:
            raise SchemaMismatch(ev.schema)
        fresh: dict[str, Source] = {}
        for s in ev.sources:
            old = self.sources.get(s.id)
            if old is not None:
                s.count = old.count
            fresh[s.id] = s
        self.sources = fresh
        self.packages = {k: p for k, p in self.packages.items() if k[0] in fresh}

    def apply_source(self, ev: SourceEvent) -> None:
        self.packages = {k: p for k, p in self.packages.items() if k[0] != ev.source.id}
        for p in ev.packages:
            self.packages[p.key] = p
        self.sources[ev.source.id] = ev.source

    def finish_live(self, generated_at: datetime) -> None:
        self.from_cache = False
        self.generated_at = generated_at

    def rows(self) -> list[Package]:
        return list(self.packages.values())

    def is_confirmed(self, pkg: Package) -> bool:
        s = self.sources.get(pkg.source)
        return bool(s and s.reported)
```

- [ ] **Step 4: Run the tests**

```bash
cd ~/dev/personal/pkgs/tui-python && ./tests/test_model.py && ./tests/test_helpers.py
```

Expected: all pass.

- [ ] **Step 5: Commit**

```bash
cd ~/dev/personal/pkgs && git add tui-python/pkgs-tui.py tui-python/tests/test_model.py
git commit -m "feat(tui-python): package model, JSONL events and inventory"
```

---

### Task 4: Process layer — finding and driving `pkgs`

**Files:**
- Modify: `pkgs-tui.py` (append runner section)
- Test: `tests/test_runner.py`

**Interfaces:**
- Produces: `PkgsNotFound(Exception)`; `find_pkgs_bin(explicit: str | None, env: Mapping[str, str], which=shutil.which) -> str`; `PkgsRunner(pkgs_bin: str, env: Mapping[str, str] | None = None)` with `stream() -> Iterator[Event]`, `run_diff() -> DiffResult`, `run_snapshot() -> str`; `DiffResult(baseline_id, added, removed, changed: list[tuple[Package, Package]])`; `NoSnapshot(Exception)`; `PkgsFailed(Exception)` with `.exit`, `.stderr`; `cache_path(env) -> Path`; `load_cache(path) -> dict | None`.

- [ ] **Step 1: Write the failing tests**

`tests/test_runner.py`:

```python
#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.11"
# dependencies = ["pytest", "textual"]
# ///
"""Driving the (fake) pkgs binary: streaming, exit codes, diff, snapshot, cache (SPEC-tui §4)."""
from __future__ import annotations

import json
import os
import sys

import pytest

from _load import FAKE_PKGS, FIXTURES, load_module

m = load_module()


def env(**extra):
    return {"PATH": os.environ["PATH"], "HOME": os.environ["HOME"], **extra}


def kinds(events):
    return [type(e).__name__ for e in events]


def test_find_pkgs_bin_order(tmp_path):
    exe = tmp_path / "mypkgs"
    exe.write_text("#!/bin/sh\n")
    exe.chmod(0o755)
    assert m.find_pkgs_bin(str(exe), {}) == str(exe)
    assert m.find_pkgs_bin(None, {"PKGS_BIN": str(exe)}) == str(exe)
    assert m.find_pkgs_bin(None, {}, which=lambda name: "/usr/local/bin/pkgs" if name == "pkgs" else None) == "/usr/local/bin/pkgs"
    with pytest.raises(m.PkgsNotFound):
        m.find_pkgs_bin(None, {}, which=lambda name: None)
    with pytest.raises(m.PkgsNotFound):
        m.find_pkgs_bin(str(tmp_path / "absent"), {})


def test_stream_full_run():
    r = m.PkgsRunner(str(FAKE_PKGS), env(PKGS_FAKE_FIXTURE="jsonl-full.txt"))
    evs = list(r.stream())
    assert kinds(evs)[0] == "StartEvent" and kinds(evs)[-1] == "EndEvent"
    assert kinds(evs).count("SourceEvent") == 12
    assert evs[-1].exit == 0


def test_stream_adapter_error_is_a_normal_end_with_exit_two():
    r = m.PkgsRunner(str(FAKE_PKGS), env(PKGS_FAKE_FIXTURE="jsonl-adapter-error.txt"))
    evs = list(r.stream())
    assert evs[-1] == m.EndEvent(exit=2)
    snap = next(e for e in evs if isinstance(e, m.SourceEvent) and e.source.id == "snap")
    assert snap.source.error.startswith("snap list: exit 1")


def test_stream_stops_at_malformed_line_and_does_not_add_runfailed():
    r = m.PkgsRunner(str(FAKE_PKGS), env(PKGS_FAKE_FIXTURE="jsonl-malformed.txt"))
    evs = list(r.stream())
    assert kinds(evs) == ["StartEvent", "SourceEvent", "MalformedLine"]


def test_stream_process_failure_without_end_event():
    r = m.PkgsRunner(str(FAKE_PKGS), env(PKGS_FAKE_FAIL="9"))
    evs = list(r.stream())
    assert kinds(evs) == ["RunFailed"]
    assert evs[0].exit == 9 and evs[0].stderr == "fake failure"


def test_stream_missing_binary_yields_notfound(tmp_path):
    evs = list(m.PkgsRunner(str(tmp_path / "nope"), env()).stream())
    assert kinds(evs) == ["NotFound"]


def test_run_diff_ok():
    d = m.PkgsRunner(str(FAKE_PKGS), env()).run_diff()
    assert d.baseline_id == "20260916T090000"
    assert [p.name for p in d.added] == ["ekphos"] and [p.name for p in d.removed] == ["tokei"]
    before, after = d.changed[0]
    assert (before.version, after.version) == ("2.0.0", "2.1.0")


def test_run_diff_no_snapshot():
    with pytest.raises(m.NoSnapshot) as e:
        m.PkgsRunner(str(FAKE_PKGS), env(PKGS_FAKE_NO_SNAPSHOT="1")).run_diff()
    assert str(e.value) == "no snapshot yet"


def test_run_diff_failure():
    with pytest.raises(m.PkgsFailed) as e:
        m.PkgsRunner(str(FAKE_PKGS), env(PKGS_FAKE_FAIL="5")).run_diff()
    assert e.value.exit == 5 and e.value.stderr == "fake failure"


def test_run_snapshot_returns_id(tmp_path):
    log = tmp_path / "log"
    r = m.PkgsRunner(str(FAKE_PKGS), env(PKGS_FAKE_LOG=str(log), PKGS_FAKE_SNAPSHOT_ID="20260923T160000"))
    assert r.run_snapshot() == "20260923T160000"
    assert log.read_text().strip() == "snapshot --json"


def test_cache_path_honours_xdg_and_home():
    assert m.cache_path({"XDG_CACHE_HOME": "/x"}) == m.Path("/x/pkgs/last.json")
    assert m.cache_path({"HOME": "/home/wsl"}) == m.Path("/home/wsl/.cache/pkgs/last.json")


def test_load_cache(tmp_path):
    assert m.load_cache(tmp_path / "missing.json") is None
    p = tmp_path / "last.json"
    p.write_text((FIXTURES / "envelope-full.json").read_text())
    assert m.load_cache(p)["schema"] == 1
    p.write_text("{not json")
    with pytest.raises(json.JSONDecodeError):
        m.load_cache(p)


if __name__ == "__main__":
    sys.exit(pytest.main([__file__, "-v", *sys.argv[1:]]))
```

- [ ] **Step 2: Run to verify it fails**

```bash
cd ~/dev/personal/pkgs/tui-python && chmod +x tests/test_runner.py && ./tests/test_runner.py
```

Expected: `AttributeError: … has no attribute 'find_pkgs_bin'`.

- [ ] **Step 3: Append the runner section**

```python
# ───────────────────────── process layer (SPEC-tui §4) ─────────────────────────


class PkgsNotFound(Exception):
    pass


class NoSnapshot(Exception):
    pass


class PkgsFailed(Exception):
    def __init__(self, exit_code: int, stderr: str) -> None:
        super().__init__(f"pkgs exited {exit_code}: {stderr}")
        self.exit = exit_code
        self.stderr = stderr


def _first_line(text: str, fallback: str) -> str:
    lines = [l for l in text.strip().splitlines() if l.strip()]
    return lines[0].strip() if lines else fallback


def find_pkgs_bin(explicit: str | None, env: Mapping[str, str], which: Callable[[str], str | None] = shutil.which) -> str:
    candidate = explicit or env.get("PKGS_BIN") or "pkgs"
    if "/" in candidate:
        found = candidate if os.access(candidate, os.X_OK) else None
    else:
        found = which(candidate)
    if found is None:
        raise PkgsNotFound(candidate)
    return found


@dataclass
class DiffResult:
    baseline_id: str | None
    added: list[Package]
    removed: list[Package]
    changed: list[tuple[Package, Package]]


class PkgsRunner:
    def __init__(self, pkgs_bin: str, env: Mapping[str, str] | None = None) -> None:
        self.pkgs_bin = pkgs_bin
        self.env = dict(env) if env is not None else None

    def stream(self) -> Iterator[Event]:
        try:
            proc = subprocess.Popen([self.pkgs_bin, "--jsonl"], stdout=subprocess.PIPE,
                                    stderr=subprocess.PIPE, text=True, env=self.env)
        except (FileNotFoundError, PermissionError):
            yield NotFound(self.pkgs_bin)
            return
        assert proc.stdout is not None and proc.stderr is not None
        ended = False
        for raw in proc.stdout:
            line = raw.rstrip("\n")
            if not line.strip():
                continue
            ev = parse_event(line)
            yield ev
            if isinstance(ev, EndEvent):
                ended = True
            if isinstance(ev, MalformedLine):
                proc.kill()
                proc.wait()
                return
        stderr = proc.stderr.read()
        code = proc.wait()
        if not ended:
            yield RunFailed(code, _first_line(stderr, f"pkgs exited {code} without an end event"))

    def _run(self, *args: str) -> subprocess.CompletedProcess[str]:
        try:
            return subprocess.run([self.pkgs_bin, *args], capture_output=True, text=True, env=self.env)
        except (FileNotFoundError, PermissionError) as e:
            raise PkgsFailed(127, str(e)) from e

    def run_diff(self) -> DiffResult:
        proc = self._run("diff", "--json")
        if proc.returncode == 3:
            raise NoSnapshot(_first_line(proc.stderr, "no snapshot"))
        if proc.returncode != 0:
            raise PkgsFailed(proc.returncode, _first_line(proc.stderr, f"exit {proc.returncode}"))
        d = json.loads(proc.stdout)
        if d.get("schema") != SCHEMA:
            raise SchemaMismatch(d.get("schema"))
        baseline = d.get("baseline")
        return DiffResult(
            baseline_id=str(baseline) if isinstance(baseline, str) else None,
            added=[Package.from_dict(p) for p in d.get("added", [])],
            removed=[Package.from_dict(p) for p in d.get("removed", [])],
            changed=[(Package.from_dict(c["before"]), Package.from_dict(c["after"])) for c in d.get("changed", [])],
        )

    def run_snapshot(self) -> str:
        proc = self._run("snapshot", "--json")
        if proc.returncode != 0:
            raise PkgsFailed(proc.returncode, _first_line(proc.stderr, f"exit {proc.returncode}"))
        return str(json.loads(proc.stdout)["id"])


def cache_path(env: Mapping[str, str]) -> Path:
    base = env.get("XDG_CACHE_HOME") or os.path.join(env.get("HOME", os.path.expanduser("~")), ".cache")
    return Path(base) / "pkgs" / "last.json"


def load_cache(path: Path) -> dict | None:
    if not path.exists():
        return None
    with path.open(encoding="utf-8") as fh:
        return json.load(fh)
```

- [ ] **Step 4: Run the tests**

```bash
cd ~/dev/personal/pkgs/tui-python && ./tests/test_runner.py
```

Expected: 12 passed.

- [ ] **Step 5: Commit**

```bash
cd ~/dev/personal/pkgs && git add tui-python/pkgs-tui.py tui-python/tests/test_runner.py
git commit -m "feat(tui-python): pkgs runner with streaming, diff, snapshot and cache"
```

---

### Task 5: Clipboard backends

**Files:**
- Modify: `pkgs-tui.py` (append clipboard section)
- Test: `tests/test_clipboard.py`

**Interfaces:**
- Produces: `ProcessClipboard(name, argv)`, `Osc52Clipboard(write: Callable[[str], None])`, `RecordingClipboard()` with `.texts: list[str]`; all have `.name: str` and `.copy(text: str) -> None`; `CLIP_EXE = "/mnt/c/Windows/System32/clip.exe"`; `choose_clipboard(env, exists=os.path.exists, which=shutil.which, force: str | None = None, write=None) -> ProcessClipboard | Osc52Clipboard`; raises `ValueError` for an unknown `force` name.

- [ ] **Step 1: Write the failing tests**

`tests/test_clipboard.py`:

```python
#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.11"
# dependencies = ["pytest", "textual"]
# ///
"""Clipboard backend selection order and payloads (SPEC-tui §8)."""
from __future__ import annotations

import base64
import sys

import pytest

from _load import load_module

m = load_module()


def choose(env, present=(), force=None):
    present = set(present)
    return m.choose_clipboard(env, exists=lambda p: p in present, which=lambda n: f"/usr/bin/{n}" if n in present else None, force=force, write=lambda s: None)


def test_wsl_prefers_clip_exe():
    c = choose({"WSL_INTEROP": "/run/WSL/1_interop", "WAYLAND_DISPLAY": "wayland-0", "DISPLAY": ":0"}, present={m.CLIP_EXE, "wl-copy", "xclip"})
    assert c.name == "clip" and c.argv == [m.CLIP_EXE]


def test_wsl_detected_by_binfmt_file_too():
    c = choose({}, present={m.CLIP_EXE, "/proc/sys/fs/binfmt_misc/WSLInterop"})
    assert c.name == "clip"


def test_wayland_then_x_then_osc52():
    assert choose({"WAYLAND_DISPLAY": "wayland-0", "DISPLAY": ":0"}, present={"wl-copy", "xclip"}).name == "wl"
    assert choose({"DISPLAY": ":0"}, present={"xclip"}).argv == ["/usr/bin/xclip", "-selection", "clipboard"]
    assert choose({"DISPLAY": ":0"}, present={"xsel"}).argv == ["/usr/bin/xsel", "--clipboard", "--input"]
    assert choose({"DISPLAY": ":0"}, present=set()).name == "osc52"
    assert choose({}, present={"wl-copy", "xclip"}).name == "osc52"     # no display vars: skip both


def test_force_overrides_detection_and_rejects_unknown():
    assert choose({"WSL_INTEROP": "x"}, present={m.CLIP_EXE, "xclip"}, force="osc52").name == "osc52"
    assert choose({}, present={"xclip"}, force="x").name == "x"
    with pytest.raises(ValueError):
        choose({}, force="pbcopy")


def test_osc52_payload_is_base64_in_escape_sequence():
    out = []
    c = m.Osc52Clipboard(write=out.append)
    c.copy("sudo snap remove glow\n")
    assert out == ["\x1b]52;c;" + base64.b64encode(b"sudo snap remove glow").decode() + "\x07"]


def test_process_clipboard_strips_trailing_newline(tmp_path):
    sink = tmp_path / "sink"
    script = tmp_path / "catit"
    script.write_text(f"#!/bin/sh\ncat > '{sink}'\n")
    script.chmod(0o755)
    m.ProcessClipboard("test", [str(script)]).copy("cargo uninstall ekphos\n")
    assert sink.read_bytes() == b"cargo uninstall ekphos"


def test_recording_clipboard():
    c = m.RecordingClipboard()
    c.copy("a")
    c.copy("b")
    assert c.texts == ["a", "b"] and c.name == "recording"


if __name__ == "__main__":
    sys.exit(pytest.main([__file__, "-v", *sys.argv[1:]]))
```

- [ ] **Step 2: Run to verify it fails**

```bash
cd ~/dev/personal/pkgs/tui-python && chmod +x tests/test_clipboard.py && ./tests/test_clipboard.py
```

Expected: `AttributeError: … 'choose_clipboard'`.

- [ ] **Step 3: Append the clipboard section**

```python
# ───────────────────────── clipboard (SPEC-tui §8) ─────────────────────────

CLIP_EXE = "/mnt/c/Windows/System32/clip.exe"
WSL_INTEROP_FILE = "/proc/sys/fs/binfmt_misc/WSLInterop"


@dataclass
class ProcessClipboard:
    name: str
    argv: list[str]

    def copy(self, text: str) -> None:
        subprocess.run(self.argv, input=text.rstrip("\n").encode("utf-8"), check=True,
                       stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)


@dataclass
class Osc52Clipboard:
    write: Callable[[str], None]
    name: str = "osc52"

    def copy(self, text: str) -> None:
        payload = base64.b64encode(text.rstrip("\n").encode("utf-8")).decode("ascii")
        self.write(f"\x1b]52;c;{payload}\x07")


class RecordingClipboard:
    name = "recording"

    def __init__(self) -> None:
        self.texts: list[str] = []

    def copy(self, text: str) -> None:
        self.texts.append(text)


def _stdout_write(s: str) -> None:
    sys.__stdout__.write(s)
    sys.__stdout__.flush()


def choose_clipboard(env: Mapping[str, str], exists: Callable[[str], bool] = os.path.exists,
                     which: Callable[[str], str | None] = shutil.which, force: str | None = None,
                     write: Callable[[str], None] | None = None) -> ProcessClipboard | Osc52Clipboard:
    write = write or _stdout_write
    is_wsl = bool(env.get("WSL_INTEROP")) or exists(WSL_INTEROP_FILE)
    candidates: list[tuple[str, Callable[[], ProcessClipboard | Osc52Clipboard | None]]] = [
        ("clip", lambda: ProcessClipboard("clip", [CLIP_EXE]) if is_wsl and exists(CLIP_EXE) else None),
        ("wl", lambda: ProcessClipboard("wl", [which("wl-copy") or ""]) if env.get("WAYLAND_DISPLAY") and which("wl-copy") else None),
        ("x", lambda: _x_clipboard(env, which)),
        ("osc52", lambda: Osc52Clipboard(write)),
    ]
    names = [n for n, _ in candidates]
    if force is not None:
        if force not in names:
            raise ValueError(f"unknown clipboard backend {force!r}; choose from {', '.join(names)}")
        if force == "clip":
            return ProcessClipboard("clip", [CLIP_EXE])
        if force == "wl":
            return ProcessClipboard("wl", [which("wl-copy") or "wl-copy"])
        if force == "x":
            return _x_clipboard(env, which, forced=True) or ProcessClipboard("x", ["xclip", "-selection", "clipboard"])
        return Osc52Clipboard(write)
    for _, make in candidates:
        found = make()
        if found is not None:
            return found
    return Osc52Clipboard(write)


def _x_clipboard(env: Mapping[str, str], which: Callable[[str], str | None], forced: bool = False) -> ProcessClipboard | None:
    if not forced and not env.get("DISPLAY"):
        return None
    xclip = which("xclip")
    if xclip:
        return ProcessClipboard("x", [xclip, "-selection", "clipboard"])
    xsel = which("xsel")
    if xsel:
        return ProcessClipboard("x", [xsel, "--clipboard", "--input"])
    return None
```

- [ ] **Step 4: Run the tests**

```bash
cd ~/dev/personal/pkgs/tui-python && ./tests/test_clipboard.py
```

Expected: 7 passed.

- [ ] **Step 5: Commit**

```bash
cd ~/dev/personal/pkgs && git add tui-python/pkgs-tui.py tui-python/tests/test_clipboard.py
git commit -m "feat(tui-python): clipboard backends in spec order"
```

---

### Task 6: UI state file

**Files:**
- Modify: `pkgs-tui.py` (append state section)
- Test: `tests/test_state.py`

**Interfaces:**
- Produces: `UiState` dataclass (`sort: dict[str, str]` defaulting to `{"all": "name", "recent": "installed", "diff": "source"}`, `sidebar: bool = True`, `recent_window: str = "7d"`); `state_path(env) -> Path` (`$XDG_STATE_HOME/pkgs-tui/state.toml`, default `~/.local/state/pkgs-tui/state.toml`); `load_state(path) -> UiState`; `save_state(path, state) -> None`.

- [ ] **Step 1: Write the failing tests**

`tests/test_state.py`:

```python
#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.11"
# dependencies = ["pytest", "textual"]
# ///
"""state.toml round-trip; missing or corrupt files are ignored (SPEC-tui §7)."""
from __future__ import annotations

import sys

import pytest

from _load import load_module

m = load_module()


def test_defaults():
    s = m.UiState()
    assert s.sort == {"all": "name", "recent": "installed", "diff": "source"}      # SPEC-tui §7
    assert s.sidebar is True and s.recent_window == "7d"


def test_state_path():
    assert m.state_path({"XDG_STATE_HOME": "/st"}) == m.Path("/st/pkgs-tui/state.toml")
    assert m.state_path({"HOME": "/home/wsl"}) == m.Path("/home/wsl/.local/state/pkgs-tui/state.toml")


def test_round_trip(tmp_path):
    p = tmp_path / "deep" / "state.toml"
    s = m.UiState(sort={"all": "source", "recent": "installed", "diff": "version"}, sidebar=False, recent_window="24h")
    m.save_state(p, s)
    assert m.load_state(p) == s
    text = p.read_text()
    assert "sidebar = false" in text and 'recent_window = "24h"' in text and "[sort]" in text


def test_missing_or_corrupt_gives_defaults(tmp_path):
    assert m.load_state(tmp_path / "none.toml") == m.UiState()
    bad = tmp_path / "bad.toml"
    bad.write_text("this = [is not\n")
    assert m.load_state(bad) == m.UiState()
    odd = tmp_path / "odd.toml"
    odd.write_text('sidebar = "yes"\nrecent_window = "fortnight"\n[sort]\nall = "colour"\n')
    s = m.load_state(odd)
    assert s.sidebar is True and s.recent_window == "7d" and s.sort["all"] == "name"


if __name__ == "__main__":
    sys.exit(pytest.main([__file__, "-v", *sys.argv[1:]]))
```

- [ ] **Step 2: Run to verify it fails**

```bash
cd ~/dev/personal/pkgs/tui-python && chmod +x tests/test_state.py && ./tests/test_state.py
```

Expected: `AttributeError: … 'UiState'`.

- [ ] **Step 3: Append the state section**

```python
# ───────────────────────── persisted UI state (SPEC-tui §7) ─────────────────────────


def _default_sort() -> dict[str, str]:
    return {"all": "name", "recent": "installed", "diff": "source"}


@dataclass
class UiState:
    sort: dict[str, str] = field(default_factory=_default_sort)
    sidebar: bool = True
    recent_window: str = "7d"


def state_path(env: Mapping[str, str]) -> Path:
    base = env.get("XDG_STATE_HOME") or os.path.join(env.get("HOME", os.path.expanduser("~")), ".local", "state")
    return Path(base) / "pkgs-tui" / "state.toml"


def load_state(path: Path) -> UiState:
    state = UiState()
    try:
        data = tomllib.loads(path.read_text(encoding="utf-8"))
    except (OSError, tomllib.TOMLDecodeError, UnicodeDecodeError):
        return state
    if isinstance(data.get("sidebar"), bool):
        state.sidebar = data["sidebar"]
    if data.get("recent_window") in RECENT_WINDOWS:
        state.recent_window = data["recent_window"]
    sort = data.get("sort")
    if isinstance(sort, dict):
        for view, mode in sort.items():
            if view in state.sort and mode in SORT_MODES:
                state.sort[view] = mode
    return state


def save_state(path: Path, state: UiState) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    lines = [f"sidebar = {'true' if state.sidebar else 'false'}", f'recent_window = "{state.recent_window}"', "", "[sort]"]
    lines += [f'{view} = "{mode}"' for view, mode in state.sort.items()]
    path.write_text("\n".join(lines) + "\n", encoding="utf-8")
```

- [ ] **Step 4: Run the tests**

```bash
cd ~/dev/personal/pkgs/tui-python && ./tests/test_state.py
```

Expected: 4 passed.

- [ ] **Step 5: Commit**

```bash
cd ~/dev/personal/pkgs && git add tui-python/pkgs-tui.py tui-python/tests/test_state.py
git commit -m "feat(tui-python): persist sort, sidebar and recent window in state.toml"
```

---

### Task 7: App skeleton — layout, cache-first load, live stream, error states

**Files:**
- Modify: `pkgs-tui.py` (append app section: `Options`, messages, widgets, `PkgsTuiApp` with layout, data flow and error handling; no filter/sort/view/copy actions yet)
- Test: `tests/test_app.py` (new; grows in Tasks 8–12)

**Interfaces:**
- Produces: `Options` dataclass (`pkgs_bin`, `clipboard`, `no_cache`, `sources: tuple[str, ...] | None`, `view`, `since`, `query`, `ascii`); `PkgsEvent(Message)` with `.event`; `SourceToggled(Message)` with `.source_id`; `SourcesSidebar(ListView)`; `HelpScreen`, `ConfirmScreen`; `DiffRow`; `PkgsTuiApp(runner, clipboard, options=None, env=None, now=None, not_found_hint=None, cache_file=None, state_file=None)` with `inventory`, `enabled`, `view`, `state`, `query`, `last_toast`, `toast(text)`, `visible_rows()`, `selected_key()`, `selected_package()`, `refresh_all()` (async), `start_live()`, `action_refresh()`, `action_quit()`, `row_key`/`unrow_key` helpers.
- Consumes: everything from Tasks 2–6.

- [ ] **Step 1: Write the failing tests**

`tests/test_app.py`:

```python
#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.11"
# dependencies = ["pytest", "pytest-asyncio", "textual"]
# ///
"""Headless app tests via App.run_test() and the fake pkgs (SPEC-tui §4–§9)."""
from __future__ import annotations

import json
import os
import shutil
import sys
from datetime import datetime

import pytest
from textual.widgets import DataTable, Input, Static

from _load import FAKE_PKGS, FIXTURES, load_module

m = load_module()
NOW = datetime.fromisoformat("2026-09-23T16:00:00+02:00")
SIZE = (120, 40)


def make_app(tmp_path, fixture="jsonl-full.txt", cache=None, runner=True, fail=None, no_snapshot=False, delay=None, **opts):
    env = {
        "HOME": "/home/wsl",
        "PATH": os.environ["PATH"],
        "XDG_CACHE_HOME": str(tmp_path / "cache"),
        "XDG_STATE_HOME": str(tmp_path / "state"),
        "PKGS_FAKE_FIXTURE": fixture,
        "PKGS_FAKE_LOG": str(tmp_path / "pkgs.log"),
    }
    if fail:
        env["PKGS_FAKE_FAIL"] = str(fail)
    if no_snapshot:
        env["PKGS_FAKE_NO_SNAPSHOT"] = "1"
    if delay:
        env["PKGS_FAKE_DELAY"] = str(delay)
    if cache:
        p = tmp_path / "cache" / "pkgs" / "last.json"
        p.parent.mkdir(parents=True)
        shutil.copy(FIXTURES / cache, p)
    r = m.PkgsRunner(str(FAKE_PKGS), env=env) if runner else None
    return m.PkgsTuiApp(runner=r, clipboard=m.RecordingClipboard(), options=m.Options(**opts), env=env,
                        now=lambda: NOW, not_found_hint=None if runner else "pkgs")


async def settle(app, pilot):
    await app.workers.wait_for_complete()
    await pilot.pause()
    await pilot.pause()


def table(app):
    return app.query_one("#table", DataTable)


def header(app):
    return str(app.query_one("#header", Static).renderable)


def names(app):
    return [str(table(app).get_row_at(i)[0]) for i in range(table(app).row_count)]


async def test_cold_start_without_cache_fills_from_live(tmp_path):
    app = make_app(tmp_path)
    async with app.run_test(size=SIZE) as pilot:
        await settle(app, pilot)
        assert table(app).row_count == 9
        assert "cached" not in header(app) and "9 pkgs" in header(app)
        assert names(app) == sorted(names(app), key=str.lower)


async def test_cache_first_then_live_confirms(tmp_path):
    app = make_app(tmp_path, cache="envelope-full.json", delay=0.05)
    async with app.run_test(size=SIZE) as pilot:
        await pilot.pause()
        assert table(app).row_count == 9                 # painted from cache before the worker finishes
        assert "cached 2h ago" in header(app)
        await settle(app, pilot)
        assert "cached" not in header(app)
        assert all(app.inventory.is_confirmed(p) for p in app.inventory.rows())


async def test_no_cache_flag_skips_cache(tmp_path):
    app = make_app(tmp_path, cache="envelope-full.json", no_cache=True)
    async with app.run_test(size=SIZE) as pilot:
        await pilot.pause()
        assert app.inventory.from_cache is False
        await settle(app, pilot)
        assert table(app).row_count == 9


async def test_adapter_error_marks_source_red_and_keeps_rest(tmp_path):
    app = make_app(tmp_path, fixture="jsonl-adapter-error.txt")
    async with app.run_test(size=SIZE) as pilot:
        await settle(app, pilot)
        assert app.inventory.sources["snap"].state() == "error"
        assert table(app).row_count == 8
        assert app.last_toast is None                       # exit 2 is normal, not a failure


async def test_process_failure_keeps_cache_and_toasts(tmp_path):
    app = make_app(tmp_path, cache="envelope-full.json", fail=9)
    async with app.run_test(size=SIZE) as pilot:
        await settle(app, pilot)
        assert table(app).row_count == 9
        assert app.last_toast == "pkgs failed: fake failure"


async def test_malformed_line_toasts_and_keeps_rows(tmp_path):
    app = make_app(tmp_path, fixture="jsonl-malformed.txt")
    async with app.run_test(size=SIZE) as pilot:
        await settle(app, pilot)
        assert app.last_toast == "pkgs failed: malformed output line"
        assert table(app).row_count == 0                    # apt reported zero rows before the bad line


async def test_schema_mismatch_loads_nothing(tmp_path):
    app = make_app(tmp_path, fixture="start-schema-2.txt")
    async with app.run_test(size=SIZE) as pilot:
        await settle(app, pilot)
        assert "pkgs schema 2, this TUI speaks 1" in header(app)
        assert table(app).row_count == 0


async def test_pkgs_missing_shows_hint_and_quits_with_four(tmp_path):
    app = make_app(tmp_path, runner=False)
    async with app.run_test(size=SIZE) as pilot:
        text = str(app.query_one("#notfound", Static).renderable)
        assert "pkgs not found on PATH" in text and "ln -s ~/dev/personal/pkgs/pkgs/pkgs.py ~/.local/bin/pkgs" in text and "--pkgs-bin" in text
        await pilot.press("q")
    assert app.return_code == 4


async def test_refresh_keeps_selection(tmp_path):
    app = make_app(tmp_path)
    async with app.run_test(size=SIZE) as pilot:
        await settle(app, pilot)
        table(app).move_cursor(row=3)
        key = app.selected_key()
        await pilot.press("r")
        await settle(app, pilot)
        assert app.selected_key() == key
        assert (tmp_path / "pkgs.log").read_text().count("--jsonl") == 2


if __name__ == "__main__":
    sys.exit(pytest.main([__file__, "-v", "-o", "asyncio_mode=auto", *sys.argv[1:]]))
```

- [ ] **Step 2: Run to verify it fails**

```bash
cd ~/dev/personal/pkgs/tui-python && chmod +x tests/test_app.py && ./tests/test_app.py
```

Expected: `AttributeError: … 'PkgsTuiApp'`.

- [ ] **Step 3: Append the app section (skeleton)**

```python
# ───────────────────────── Textual app (SPEC-tui §4–§9) ─────────────────────────


@dataclass
class Options:
    pkgs_bin: str | None = None
    clipboard: str | None = None
    no_cache: bool = False
    sources: tuple[str, ...] | None = None
    view: str = "all"
    since: str | None = None
    query: str = ""
    ascii: bool = False


class PkgsEvent(Message):
    def __init__(self, event: Event) -> None:
        super().__init__()
        self.event = event


class SourceToggled(Message):
    def __init__(self, source_id: str) -> None:
        super().__init__()
        self.source_id = source_id


class SourcesSidebar(ListView):
    BINDINGS = [
        Binding("space", "toggle", "Toggle source", show=False),
        Binding("right", "app.focus_table", show=False),
    ]

    def action_toggle(self) -> None:
        item = self.highlighted_child
        if item is not None and item.id:
            self.post_message(SourceToggled(item.id.removeprefix("src-")))


class PackageTable(DataTable):
    """DataTable that hands `Left` to the app (focus sidebar) instead of moving a row cursor."""

    BINDINGS = [Binding("left", "app.focus_sidebar", show=False)]


class HelpScreen(ModalScreen[None]):
    def __init__(self, text: str) -> None:
        super().__init__()
        self.text = text

    def compose(self) -> ComposeResult:
        yield Static(self.text, id="help")

    def on_key(self, event: events.Key) -> None:
        event.stop()
        self.dismiss(None)


class ConfirmScreen(ModalScreen[bool]):
    def __init__(self, prompt: str) -> None:
        super().__init__()
        self.prompt = prompt

    def compose(self) -> ComposeResult:
        yield Static(self.prompt, id="confirm")

    def on_key(self, event: events.Key) -> None:
        event.stop()
        self.dismiss(event.character in ("y", "Y"))


@dataclass
class DiffRow:
    package: Package
    change: str                      # "added" | "removed" | "changed"
    before: Package | None = None

    @property
    def label(self) -> str:
        if self.change == "changed" and self.before is not None:
            return f"changed {self.before.version}→{self.package.version}"
        return self.change


VIEWS = ("all", "recent", "diff")
MIN_WIDTH, MIN_HEIGHT = 80, 24
NOT_FOUND_TEXT = (
    "pkgs not found on PATH ({hint}).\n\n"
    "Install: ln -s ~/dev/personal/pkgs/pkgs/pkgs.py ~/.local/bin/pkgs\n"
    "or run:  pkgs-tui --pkgs-bin /path/to/pkgs.py\n\n"
    "q to quit"
)


def row_key(key: tuple[str, str]) -> str:
    return f"{key[0]}\x1f{key[1]}"


def unrow_key(s: str) -> tuple[str, str]:
    source, _, name = s.partition("\x1f")
    return (source, name)


class PkgsTuiApp(App[None]):
    CSS = """
    Screen { layout: vertical; }
    #header { height: 1; padding: 0 1; background: $primary; color: $text; }
    #filter { height: 3; }
    #body { height: 1fr; }
    #sources { width: 20; border-right: solid $secondary; }
    #main { width: 1fr; }
    #table { height: 2fr; }
    #details { height: 1fr; border-top: solid $secondary; padding: 0 1; overflow-y: auto; }
    #status { height: 1; padding: 0 1; background: $surface; }
    #notfound { padding: 2 4; }
    HelpScreen, ConfirmScreen { align: center middle; }
    #help { width: 72; border: round $accent; padding: 1 2; background: $surface; }
    #confirm { width: 40; border: round $warning; padding: 1 2; background: $surface; }
    """
    BINDINGS = [
        Binding("r", "refresh", "Refresh"),
        Binding("q", "quit", "Quit"),
    ]

    def __init__(self, runner: PkgsRunner | None, clipboard: Any, options: Options | None = None,
                 env: Mapping[str, str] | None = None, now: Callable[[], datetime] | None = None,
                 not_found_hint: str | None = None, cache_file: Path | None = None, state_file: Path | None = None) -> None:
        super().__init__()
        self.runner = runner
        self.clipboard = clipboard
        self.options = options or Options()
        self.env = dict(env) if env is not None else dict(os.environ)
        self.now = now or (lambda: datetime.now().astimezone())
        self.not_found_hint = not_found_hint
        self.glyphs = ASCII_GLYPHS if self.options.ascii else UNICODE_GLYPHS
        self.home = self.env.get("HOME", str(Path.home()))
        self.cache_file = cache_file or cache_path(self.env)
        self.state_file = state_file or state_path(self.env)
        self.state = load_state(self.state_file)
        if self.options.since:
            self.state.recent_window = self.options.since
        self.inventory = Inventory()
        self.enabled: dict[str, bool] = {}
        self.view = self.options.view
        self.query = self.options.query
        self.details_visible = True
        self.compact = False
        self.diff: DiffResult | None = None
        self.diff_error: str | None = None
        self.schema_error: str | None = None
        self.ignore_run = False
        self.live_running = False
        self.last_toast: str | None = None
        self._row_index: dict[tuple[str, str], Package] = {}

    # ── composition ──
    def compose(self) -> ComposeResult:
        if self.not_found_hint is not None:
            yield Static(NOT_FOUND_TEXT.format(hint=self.not_found_hint), id="notfound")
            return
        yield Static("pkgs-tui", id="header")
        yield Input(placeholder="/ filter (fuzzy on name and bins)", id="filter")
        with Horizontal(id="body"):
            yield SourcesSidebar(id="sources")
            with Vertical(id="main"):
                yield PackageTable(id="table", cursor_type="row", zebra_stripes=True)
                yield Static("", id="details")
        yield Static("", id="status")

    async def on_mount(self) -> None:
        if self.not_found_hint is not None:
            return
        self._set_columns()
        if not self.options.no_cache:
            self._load_cache()
        self.query_one("#filter", Input).value = self.query
        self.query_one("#table", DataTable).focus()
        self._sync_enabled()
        self._apply_layout()
        if self.view == "diff":                      # --view diff: load the baseline before first paint
            self._load_diff()
        await self.refresh_all()
        self.start_live()

    # ── data flow (SPEC-tui §4) ──
    def _load_cache(self) -> None:
        try:
            env = load_cache(self.cache_file)
        except (OSError, json.JSONDecodeError):
            return
        if env is None:
            return
        try:
            self.inventory.load_envelope(env)
        except SchemaMismatch as e:
            self.schema_error = str(e)

    def _load_diff(self) -> None:                    # replaced by the full version in Task 11
        self.diff = None
        self.diff_error = None

    def start_live(self) -> None:
        if self.runner is None:
            return
        self.ignore_run = False
        self.live_running = True
        self._stream_pkgs()

    @work(thread=True, group="pkgs")
    def _stream_pkgs(self) -> None:
        assert self.runner is not None
        for ev in self.runner.stream():
            self.post_message(PkgsEvent(ev))

    async def on_pkgs_event(self, message: PkgsEvent) -> None:
        ev = message.event
        if self.ignore_run and not isinstance(ev, EndEvent):
            return
        if isinstance(ev, StartEvent):
            try:
                self.inventory.apply_start(ev)
                self.schema_error = None
            except SchemaMismatch as e:
                self.schema_error = str(e)
                self.ignore_run = True
                self.toast(str(e))
            self._sync_enabled()
        elif isinstance(ev, SourceEvent):
            self.inventory.apply_source(ev)
        elif isinstance(ev, EndEvent):
            self.live_running = False
            if not self.ignore_run:
                self.inventory.finish_live(self.now())
        elif isinstance(ev, MalformedLine):
            self.live_running = False
            self.toast("pkgs failed: malformed output line")
        elif isinstance(ev, RunFailed):
            self.live_running = False
            self.toast(f"pkgs failed: {ev.stderr}")
        elif isinstance(ev, NotFound):
            self.live_running = False
            self.toast(f"pkgs not found: {ev.hint}")
        await self.refresh_all()

    def _sync_enabled(self) -> None:
        for sid in self.inventory.sources:
            self.enabled.setdefault(sid, self.options.sources is None or sid in self.options.sources)

    def toast(self, text: str) -> None:
        self.last_toast = text
        self.notify(text, timeout=3)

    # ── derived rows ──
    @property
    def current_sort(self) -> str:
        return self.state.sort.get(self.view, "name")

    def diff_rows(self) -> list[DiffRow]:
        if self.diff is None:
            return []
        return ([DiffRow(p, "added") for p in self.diff.added]
                + [DiffRow(p, "removed") for p in self.diff.removed]
                + [DiffRow(after, "changed", before) for before, after in self.diff.changed])

    def _diff_row_for(self, pkg: Package) -> DiffRow | None:
        return next((r for r in self.diff_rows() if r.package.key == pkg.key), None)

    def visible_rows(self) -> list[Package]:
        rows = [r.package for r in self.diff_rows()] if self.view == "diff" else self.inventory.rows()
        rows = [p for p in rows if self.enabled.get(p.source, True)]
        if self.view == "recent":
            window = parse_since(self.state.recent_window)
            now = self.now()
            rows = [p for p in rows if p.installed_at is not None and (window is None or p.installed_at >= now - window)]
        key = sort_key(self.current_sort)
        ranked = []
        for p in rows:
            rank = fuzzy_rank(self.query, [p.name, *p.bins])
            if rank is not None:
                ranked.append((rank, key(p), p))
        ranked.sort(key=lambda t: (t[0], t[1]))
        return [p for _, _, p in ranked]

    # ── selection ──
    def selected_key(self) -> tuple[str, str] | None:
        table = self.query_one("#table", DataTable)
        if table.row_count == 0:
            return None
        try:
            rk = table.coordinate_to_cell_key(table.cursor_coordinate).row_key
        except Exception:
            return None
        return unrow_key(rk.value) if rk.value else None

    def selected_package(self) -> Package | None:
        key = self.selected_key()
        return self._row_index.get(key) if key else None

    # ── rendering ──
    def _set_columns(self) -> None:
        table = self.query_one("#table", DataTable)
        table.clear(columns=True)
        third = "CHANGE" if self.view == "diff" else "INSTALLED"
        table.add_column("NAME", width=24, key="name")
        table.add_column("VERSION", width=14, key="version")
        table.add_column("SOURCE", width=8, key="source")
        table.add_column(third, width=14, key="third")
        table.add_column("PATH", key="path")

    async def refresh_all(self) -> None:
        if self.not_found_hint is not None:
            return
        await self.refresh_sidebar()
        self.refresh_table()
        self.refresh_details()
        self.refresh_header()
        self.refresh_status()

    def refresh_table(self) -> None:
        table = self.query_one("#table", DataTable)
        selected = self.selected_key()
        table.clear()
        width = table.size.width or 120
        path_width = max(12, width - (24 + 14 + 8 + 14) - 5 * 3)
        now = self.now()
        g = self.glyphs
        self._row_index = {}
        for p in self.visible_rows():
            self._row_index[p.key] = p
            stale = self.view != "diff" and not self.inventory.is_confirmed(p)
            styles = [s for s, on in (("dim", stale or not p.requested), ("italic", stale)) if on]
            style = " ".join(styles)
            if self.view == "diff":
                row = self._diff_row_for(p)
                third = row.label if row else g.dash
            else:
                third = relative_time(p.installed_at, now, g)
            cells = (p.name, p.version or g.dash, p.source, third, abbreviate_path(p.path, path_width, self.home, g.ellipsis))
            table.add_row(*(Text(c, style=style) for c in cells), key=row_key(p.key))
        if selected is not None:
            try:
                table.move_cursor(row=table.get_row_index(row_key(selected)))
            except RowDoesNotExist:
                pass

    async def refresh_sidebar(self) -> None:
        lv = self.query_one("#sources", SourcesSidebar)
        highlighted = lv.index
        await lv.clear()
        g = self.glyphs
        glyph_for = {"pending": g.pending, "done": g.done, "error": g.error, "unavailable": g.unavailable}
        for src in self.inventory.sources.values():
            chk = g.checked if self.enabled.get(src.id, True) else g.unchecked
            state = src.state()
            count = g.unavailable if not src.available else ("" if src.count is None else str(src.count))
            text = Text(f"{chk} {src.id:<8}{count:>4} {glyph_for[state]}")
            if state == "error":
                text.stylize("red")
            elif state == "pending":
                text.stylize("dim")
            await lv.append(ListItem(Label(text), id=f"src-{src.id}"))
        if highlighted is not None and lv.children:
            lv.index = min(highlighted, len(lv.children) - 1)

    def refresh_details(self) -> None:
        pane = self.query_one("#details", Static)
        p = self.selected_package()
        g = self.glyphs
        if p is None:
            pane.update(Text(self.diff_error or "" if self.view == "diff" else ""))
            return
        lines = [
            f"{p.name} {p.version or g.dash} · {p.source} · {p.scope} · {'requested' if p.requested else 'dependency'}",
            f"installed {absolute_time(p.installed_at, g)} ({p.installed_at_basis})",
            f"path   {abbreviate_path(p.path, 0, self.home, g.ellipsis)}   bins  {', '.join(p.bins) or g.dash}",
            f"origin {p.origin or g.dash}",
        ]
        if self.view == "diff":
            row = self._diff_row_for(p)
            if row is not None:
                lines.append(f"change {row.label}" + (f" (baseline {row.before.version})" if row.before else ""))
        for action, key in (("remove", "x"), ("upgrade", "u"), ("info", "i")):
            lines.append(f"{action:<8}{p.commands.get(action) or g.dash}  [{key}]")
        lines += [f"{k}: {v}" for k, v in p.extra.items()]
        pane.update(Text("\n".join(lines)))

    def refresh_header(self) -> None:
        parts = ["pkgs-tui"]
        if self.view == "recent":
            parts.append(f"recent · {self.state.recent_window}")
        elif self.view == "diff":
            parts.append(f"diff vs {self.diff.baseline_id}" if self.diff else "diff")
        if self.inventory.from_cache and self.inventory.generated_at is not None:
            parts.append(f"cached {relative_time(self.inventory.generated_at, self.now(), self.glyphs)}")
        if self.schema_error:
            parts.append(self.schema_error)
        parts.append(f"{len(self._row_index)} pkgs")
        self.query_one("#header", Static).update(" · ".join(parts))

    def refresh_status(self) -> None:
        if self.compact:
            self.query_one("#status", Static).update("")
            return
        table = self.query_one("#table", DataTable)
        pos = table.cursor_row + 1 if table.row_count else 0
        self.query_one("#status", Static).update(
            f"{pos} of {table.row_count} · sort {self.current_sort} · view {self.view} · "
            "?:help  /:filter  x:copy remove  u:copy upgrade  n:recent  d:diff  w:snapshot  q:quit"
        )

    def _apply_layout(self) -> None:
        self.compact = self.size.width < MIN_WIDTH or self.size.height < MIN_HEIGHT
        self.query_one("#sources").display = self.state.sidebar and not self.compact
        self.query_one("#details").display = self.details_visible and not self.compact
        self.refresh_status()

    def on_resize(self, event: events.Resize) -> None:
        if self.not_found_hint is None:
            self._apply_layout()

    def on_data_table_row_highlighted(self, event: DataTable.RowHighlighted) -> None:
        self.refresh_details()
        self.refresh_status()

    # ── actions ──
    def action_refresh(self) -> None:
        if self.live_running:
            self.toast("refresh already running")
            return
        self.start_live()

    def action_quit(self) -> None:
        self.exit(return_code=4 if self.not_found_hint is not None else 0)
```

- [ ] **Step 4: Run the tests**

```bash
cd ~/dev/personal/pkgs/tui-python && ./tests/test_app.py
```

Expected: 9 passed. `test_cache_first_then_live_confirms` passes `delay=0.05` so the live run is measurably slower than the cache paint; raise it to `0.2` if the assertion on `cached 2h ago` is flaky on a loaded box.

- [ ] **Step 5: Commit**

```bash
cd ~/dev/personal/pkgs && git add tui-python/pkgs-tui.py tui-python/tests/test_app.py
git commit -m "feat(tui-python): app skeleton with cache-first load, live stream and error states"
```

---

### Task 8: Sources sidebar — toggles, `1`–`9`, `a`, `Space`, `S`

**Files:**
- Modify: `pkgs-tui.py` (add bindings and actions)
- Test: `tests/test_app.py` (append)

**Interfaces:**
- Produces: actions `toggle_source(n: int)`, `enable_all_sources`, `toggle_sidebar`; handler `on_source_toggled`; helper `_toggle(source_id)`; `_save_state()`.

- [ ] **Step 1: Append the failing tests**

```python
def sidebar_texts(app):
    from textual.widgets import Label
    return [str(lbl.renderable) for lbl in app.query("#sources Label")]


async def test_sidebar_lists_sources_with_counts_and_glyphs(tmp_path):
    app = make_app(tmp_path)
    async with app.run_test(size=SIZE) as pilot:
        await settle(app, pilot)
        rows = sidebar_texts(app)
        assert len(rows) == 12
        assert rows[0].startswith("[x] apt") and rows[0].rstrip().endswith("●")
        pipx = next(r for r in rows if "pipx" in r)
        assert "–" in pipx                                   # unavailable count and glyph


async def test_digit_toggles_nth_source(tmp_path):
    app = make_app(tmp_path)
    async with app.run_test(size=SIZE) as pilot:
        await settle(app, pilot)
        await pilot.press("2")                                # brew
        await pilot.pause()
        assert app.enabled["brew"] is False
        assert "fzf" not in names(app) and sidebar_texts(app)[1].startswith("[ ] brew")
        await pilot.press("a")
        await pilot.pause()
        assert app.enabled["brew"] is True and "fzf" in names(app)


async def test_space_on_focused_sidebar_row_toggles(tmp_path):
    app = make_app(tmp_path)
    async with app.run_test(size=SIZE) as pilot:
        await settle(app, pilot)
        lv = app.query_one("#sources")
        lv.focus()
        lv.index = 10                                          # snap
        await pilot.press("space")
        await pilot.pause()
        assert app.enabled["snap"] is False and "glow" not in names(app)


async def test_capital_s_hides_sidebar_and_persists(tmp_path):
    app = make_app(tmp_path)
    async with app.run_test(size=SIZE) as pilot:
        await settle(app, pilot)
        await pilot.press("S")
        await pilot.pause()
        assert app.query_one("#sources").display is False
    assert "sidebar = false" in (tmp_path / "state" / "pkgs-tui" / "state.toml").read_text()


async def test_source_option_prechecks_only_named(tmp_path):
    app = make_app(tmp_path, sources=("cargo", "snap"))
    async with app.run_test(size=SIZE) as pilot:
        await settle(app, pilot)
        assert names(app) == ["ekphos", "glow"]


async def test_tab_left_right_move_focus_between_table_and_sidebar(tmp_path):
    app = make_app(tmp_path)
    async with app.run_test(size=SIZE) as pilot:
        await settle(app, pilot)
        sidebar = app.query_one("#sources")
        assert app.focused is table(app)
        await pilot.press("tab")
        assert app.focused is sidebar
        await pilot.press("tab")
        assert app.focused is table(app)
        await pilot.press("left")
        assert app.focused is sidebar
        await pilot.press("right")
        assert app.focused is table(app)
        await pilot.press("left", "escape")
        await pilot.pause()
        assert app.focused is table(app) and app.view == "all"
```

- [ ] **Step 2: Run to verify the new tests fail**

```bash
cd ~/dev/personal/pkgs/tui-python && ./tests/test_app.py -k "sidebar or digit or space or capital_s or source_option"
```

Expected: FAIL (bindings not defined; `enabled` unchanged).

- [ ] **Step 3: Add bindings and actions**

In `PkgsTuiApp.BINDINGS`, add before `r`:

```python
        Binding("S", "toggle_sidebar", "Sidebar"),
        Binding("a", "enable_all_sources", "All sources", show=False),
        Binding("tab", "focus_toggle", "Sidebar/table", show=False, priority=True),
        *[Binding(str(n), f"toggle_source({n})", show=False) for n in range(1, 10)],
```

`priority=True` on `tab` overrides Textual's default focus-next so `Tab` only ever moves between the table and the sidebar (SPEC-tui §7). `Left`/`Right` are bound on `PackageTable` and `SourcesSidebar` (Task 7) and call `app.focus_sidebar` / `app.focus_table`; the `escape` case for the sidebar is handled in Task 9's `action_escape`.

Add to the class (actions section):

```python
    def action_focus_sidebar(self) -> None:
        sidebar = self.query_one("#sources", SourcesSidebar)
        if sidebar.display:
            sidebar.focus()

    def action_focus_table(self) -> None:
        self.query_one("#table", DataTable).focus()

    def action_focus_toggle(self) -> None:
        if self.focused is self.query_one("#sources", SourcesSidebar):
            self.action_focus_table()
        else:
            self.action_focus_sidebar()

    def _save_state(self) -> None:
        try:
            save_state(self.state_file, self.state)
        except OSError:
            pass

    async def _toggle(self, source_id: str) -> None:
        self.enabled[source_id] = not self.enabled.get(source_id, True)
        await self.refresh_all()

    async def action_toggle_source(self, n: int) -> None:
        ids = list(self.inventory.sources)
        if 1 <= n <= len(ids):
            await self._toggle(ids[n - 1])

    async def on_source_toggled(self, message: SourceToggled) -> None:
        await self._toggle(message.source_id)

    async def action_enable_all_sources(self) -> None:
        for sid in self.enabled:
            self.enabled[sid] = True
        await self.refresh_all()

    def action_toggle_sidebar(self) -> None:
        self.state.sidebar = not self.state.sidebar
        self._save_state()
        self._apply_layout()
```

- [ ] **Step 4: Run the tests**

```bash
cd ~/dev/personal/pkgs/tui-python && ./tests/test_app.py
```

Expected: all pass. If `pilot.press("S")` does not trigger the binding, run `uvx --from textual textual keys`, press Shift+S, and use the key name it prints in both the `Binding` and the test (the same applies to `N`, `G`, `Y` in later tasks).

- [ ] **Step 5: Commit**

```bash
cd ~/dev/personal/pkgs && git add tui-python/pkgs-tui.py tui-python/tests/test_app.py
git commit -m "feat(tui-python): sources sidebar with per-source toggles"
```

---

### Task 9: Filter bar

**Files:**
- Modify: `pkgs-tui.py`
- Test: `tests/test_app.py` (append)

**Interfaces:**
- Produces: actions `focus_filter`, `escape`; handlers `on_input_changed`, `on_input_submitted`.

- [ ] **Step 1: Append the failing tests**

```python
async def test_slash_focuses_filter_and_typing_filters_ranked(tmp_path):
    app = make_app(tmp_path)
    async with app.run_test(size=SIZE) as pilot:
        await settle(app, pilot)
        await pilot.press("slash")
        assert app.focused is app.query_one("#filter", Input)
        await pilot.press("c", "o", "d")
        await pilot.pause()
        assert names(app) == ["codeburn", "com.vscodium.codium"]      # prefix before subsequence
        assert "2 pkgs" in header(app)


async def test_filter_matches_bins_not_only_name(tmp_path):
    app = make_app(tmp_path)
    async with app.run_test(size=SIZE) as pilot:
        await settle(app, pilot)
        await pilot.press("slash", "n", "p", "x")
        await pilot.pause()
        assert names(app) == ["npm"]


async def test_escape_in_filter_clears_and_refocuses_table(tmp_path):
    app = make_app(tmp_path, query="glow")
    async with app.run_test(size=SIZE) as pilot:
        await settle(app, pilot)
        assert names(app) == ["glow"]
        await pilot.press("slash", "escape")
        await pilot.pause()
        assert app.query == "" and table(app).row_count == 9
        assert app.focused is table(app)


async def test_enter_in_filter_keeps_query_and_moves_focus(tmp_path):
    app = make_app(tmp_path)
    async with app.run_test(size=SIZE) as pilot:
        await settle(app, pilot)
        await pilot.press("slash", "e", "k", "p", "enter")
        await pilot.pause()
        assert app.query == "ekp" and names(app) == ["ekphos"] and app.focused is table(app)


async def test_typing_x_in_filter_does_not_copy(tmp_path):
    app = make_app(tmp_path)
    async with app.run_test(size=SIZE) as pilot:
        await settle(app, pilot)
        await pilot.press("slash", "x")
        await pilot.pause()
        assert app.clipboard.texts == [] and app.query == "x"
```

- [ ] **Step 2: Run to verify they fail**

```bash
cd ~/dev/personal/pkgs/tui-python && ./tests/test_app.py -k "filter or escape_in or enter_in or typing_x"
```

Expected: FAIL (`slash` unbound, `query` never updates).

- [ ] **Step 3: Add bindings and handlers**

Bindings (add to `BINDINGS`):

```python
        Binding("slash", "focus_filter", "Filter"),
        Binding("escape", "escape", "Back", show=False),
```

Methods:

```python
    def action_focus_filter(self) -> None:
        self.query_one("#filter", Input).focus()

    async def action_escape(self) -> None:
        inp = self.query_one("#filter", Input)
        sidebar = self.query_one("#sources", SourcesSidebar)
        if self.focused is inp:                       # SPEC-tui §7: clear filter, back to table
            inp.value = ""
            self.query = ""
            self.query_one("#table", DataTable).focus()
        elif self.focused is sidebar:                 # SPEC-tui §7: focus back to table
            self.query_one("#table", DataTable).focus()
            return
        elif self.view != "all":                      # SPEC-tui §6: Esc returns to the all view
            await self.set_view("all")
            return
        await self.refresh_all()

    async def on_input_changed(self, event: Input.Changed) -> None:
        self.query = event.value
        await self.refresh_all()

    def on_input_submitted(self, event: Input.Submitted) -> None:
        self.query_one("#table", DataTable).focus()
```

`set_view` arrives in Task 11; until then add a minimal version so `action_escape` resolves:

```python
    async def set_view(self, view: str) -> None:
        self.view = view
        self._set_columns()
        await self.refresh_all()
```

- [ ] **Step 4: Run the tests**

```bash
cd ~/dev/personal/pkgs/tui-python && ./tests/test_app.py
```

Expected: all pass.

- [ ] **Step 5: Commit**

```bash
cd ~/dev/personal/pkgs && git add tui-python/pkgs-tui.py tui-python/tests/test_app.py
git commit -m "feat(tui-python): fuzzy filter bar with ranked results"
```

---

### Task 10: Table navigation, sort cycle, selection identity, details toggle

**Files:**
- Modify: `pkgs-tui.py`
- Test: `tests/test_app.py` (append)

**Interfaces:**
- Produces: actions `cursor_down`, `cursor_up`, `cursor_first`, `cursor_last`, `toggle_details`, `cycle_sort`; handler `on_data_table_row_selected`.

- [ ] **Step 1: Append the failing tests**

```python
async def test_jk_g_G_move_cursor(tmp_path):
    app = make_app(tmp_path)
    async with app.run_test(size=SIZE) as pilot:
        await settle(app, pilot)
        await pilot.press("j", "j", "k")
        assert table(app).cursor_row == 1
        await pilot.press("G")
        assert table(app).cursor_row == 8
        await pilot.press("g")
        assert table(app).cursor_row == 0


async def test_sort_cycle_and_persistence(tmp_path):
    app = make_app(tmp_path)
    async with app.run_test(size=SIZE) as pilot:
        await settle(app, pilot)
        await pilot.press("s")
        await pilot.pause()
        assert app.current_sort == "installed" and names(app)[:2] == ["ekphos", "claude"]
        await pilot.press("s")
        await pilot.pause()
        assert app.current_sort == "source" and names(app)[0] == "fzf"
        await pilot.press("s", "s")
        await pilot.pause()
        assert app.current_sort == "name"
        await pilot.press("s")
    assert 'all = "installed"' in (tmp_path / "state" / "pkgs-tui" / "state.toml").read_text()


async def test_selection_identity_survives_resort_with_duplicate_names(tmp_path):
    app = make_app(tmp_path)
    async with app.run_test(size=SIZE) as pilot:
        await settle(app, pilot)
        dup = m.Package.from_dict({"name": "codeburn", "source": "loose", "path": "/usr/local/bin/codeburn"})
        app.inventory.packages[dup.key] = dup
        await app.refresh_all()
        assert names(app).count("codeburn") == 2
        table(app).move_cursor(row=names(app).index("codeburn") + 1)     # the loose one
        assert app.selected_key() == ("loose", "codeburn")
        await pilot.press("s")
        await pilot.pause()
        assert app.selected_key() == ("loose", "codeburn")


async def test_enter_toggles_details_pane(tmp_path):
    app = make_app(tmp_path)
    async with app.run_test(size=SIZE) as pilot:
        await settle(app, pilot)
        assert app.query_one("#details").display is True
        await pilot.press("enter")
        await pilot.pause()
        assert app.query_one("#details").display is False
        await pilot.press("enter")
        await pilot.pause()
        assert app.query_one("#details").display is True


async def test_details_pane_content(tmp_path):
    app = make_app(tmp_path, query="ekphos")
    async with app.run_test(size=SIZE) as pilot:
        await settle(app, pilot)
        text = str(app.query_one("#details", Static).renderable)
        assert text.splitlines()[0] == "ekphos 0.50.20 · cargo · user · requested"
        assert "installed 23 Sep 2026 10:44 (mtime:/home/wsl/.cargo/bin/ekphos)" in text
        assert "path   ~/.cargo/bin/ekphos   bins  ekphos" in text
        assert "remove  cargo uninstall ekphos  [x]" in text
        assert "profile: release" in text


async def test_dependency_rows_are_dimmed(tmp_path):
    app = make_app(tmp_path)
    async with app.run_test(size=SIZE) as pilot:
        await settle(app, pilot)
        row = table(app).get_row_at(names(app).index("npm"))
        assert "dim" in str(row[0].style)
        row = table(app).get_row_at(names(app).index("glow"))
        assert "dim" not in str(row[0].style)
```

- [ ] **Step 2: Run to verify they fail**

```bash
cd ~/dev/personal/pkgs/tui-python && ./tests/test_app.py -k "jk or sort_cycle or identity or enter_toggles or details_pane or dimmed"
```

Expected: navigation/sort tests FAIL; `details_pane_content` and `dimmed` may already pass (they exercise Task 7 rendering).

- [ ] **Step 3: Add bindings and actions**

Bindings:

```python
        Binding("j", "cursor_down", show=False),
        Binding("k", "cursor_up", show=False),
        Binding("g", "cursor_first", show=False),
        Binding("G", "cursor_last", show=False),
        Binding("enter", "toggle_details", "Details", show=False),
        Binding("s", "cycle_sort", "Sort"),
```

Methods:

```python
    def _table(self) -> DataTable:
        return self.query_one("#table", DataTable)

    def action_cursor_down(self) -> None:
        self._table().action_cursor_down()

    def action_cursor_up(self) -> None:
        self._table().action_cursor_up()

    def action_cursor_first(self) -> None:
        if self._table().row_count:
            self._table().move_cursor(row=0)

    def action_cursor_last(self) -> None:
        t = self._table()
        if t.row_count:
            t.move_cursor(row=t.row_count - 1)

    def action_toggle_details(self) -> None:
        self.details_visible = not self.details_visible
        self._apply_layout()

    def on_data_table_row_selected(self, event: DataTable.RowSelected) -> None:
        self.action_toggle_details()

    async def action_cycle_sort(self) -> None:
        self.state.sort[self.view] = next_sort(self.current_sort)
        self._save_state()
        await self.refresh_all()
```

`enter` while the table is focused is consumed by `DataTable` itself and arrives as `RowSelected`; the `enter` binding covers the case where nothing focusable holds it.

- [ ] **Step 4: Run the tests**

```bash
cd ~/dev/personal/pkgs/tui-python && ./tests/test_app.py
```

Expected: all pass.

- [ ] **Step 5: Commit**

```bash
cd ~/dev/personal/pkgs && git add tui-python/pkgs-tui.py tui-python/tests/test_app.py
git commit -m "feat(tui-python): table navigation, sort cycle and stable selection"
```

---

### Task 11: Views — recent (`n`/`N`), diff (`d`/`w` with confirm), help (`?`)

**Files:**
- Modify: `pkgs-tui.py`
- Test: `tests/test_app.py` (append)

**Interfaces:**
- Produces: `set_view(view)` (full version), actions `view_recent`, `cycle_window`, `view_diff`, `write_snapshot`, `help`; `_load_diff()`; `_write_snapshot()` thread worker; `_snapshot_written(sid)`; `help_text() -> str`.

- [ ] **Step 1: Append the failing tests**

```python
async def test_recent_view_and_window_cycle(tmp_path):
    app = make_app(tmp_path)
    async with app.run_test(size=SIZE) as pilot:
        await settle(app, pilot)
        await pilot.press("n")
        await pilot.pause()
        assert app.view == "recent" and "recent · 7d" in header(app)
        assert names(app) == ["ekphos", "claude", "glow"]                    # newest first, within 7d
        await pilot.press("N")                                               # 7d -> 30d
        await pilot.pause()
        assert "recent · 30d" in header(app) and names(app) == ["ekphos", "claude", "glow"]
        await pilot.press("N")                                               # 30d -> all
        await pilot.pause()
        assert names(app)[-1] == "com.vscodium.codium" and len(names(app)) == 9
        await pilot.press("N", "N")                                          # all -> 1h -> 24h
        await pilot.pause()
        assert "recent · 24h" in header(app) and names(app) == ["ekphos", "claude"]
        await pilot.press("escape")
        await pilot.pause()
        assert app.view == "all" and table(app).row_count == 9
    assert 'recent_window = "24h"' in (tmp_path / "state" / "pkgs-tui" / "state.toml").read_text()


async def test_n_again_returns_to_all(tmp_path):
    app = make_app(tmp_path)
    async with app.run_test(size=SIZE) as pilot:
        await settle(app, pilot)
        await pilot.press("n", "n")
        await pilot.pause()
        assert app.view == "all"


async def test_diff_view_shows_changes(tmp_path):
    app = make_app(tmp_path)
    async with app.run_test(size=SIZE) as pilot:
        await settle(app, pilot)
        await pilot.press("d")
        await pilot.pause()
        assert app.view == "diff" and "diff vs 20260916T090000" in header(app)
        assert app.current_sort == "source"                                  # default diff sort, SPEC-tui §7
        assert names(app) == ["ekphos", "tokei", "glow"]
        labels = [str(table(app).get_row_at(i)[3]) for i in range(3)]
        assert labels == ["added", "removed", "changed 2.0.0→2.1.0"]
        assert str(table(app).columns[list(table(app).columns)[3]].label) == "CHANGE"
        table(app).move_cursor(row=2)
        await pilot.pause()
        assert "change changed 2.0.0→2.1.0 (baseline 2.0.0)" in str(app.query_one("#details", Static).renderable)


async def test_diff_without_snapshot_shows_hint(tmp_path):
    app = make_app(tmp_path, no_snapshot=True)
    async with app.run_test(size=SIZE) as pilot:
        await settle(app, pilot)
        await pilot.press("d")
        await pilot.pause()
        assert table(app).row_count == 0
        assert str(app.query_one("#details", Static).renderable) == "No snapshot yet. Press w to write one."


async def test_w_confirms_then_writes_snapshot(tmp_path):
    app = make_app(tmp_path)
    async with app.run_test(size=SIZE) as pilot:
        await settle(app, pilot)
        await pilot.press("w")
        await pilot.pause()
        assert isinstance(app.screen, m.ConfirmScreen)
        await pilot.press("n")
        await pilot.pause()
        assert "snapshot" not in (tmp_path / "pkgs.log").read_text()
        await pilot.press("w", "y")
        await settle(app, pilot)
        assert "snapshot --json" in (tmp_path / "pkgs.log").read_text()
        assert app.last_toast == "snapshot 20260923T154012-fake written"


async def test_help_lists_keys_and_clipboard_backend(tmp_path):
    app = make_app(tmp_path)
    async with app.run_test(size=SIZE) as pilot:
        await settle(app, pilot)
        await pilot.press("question_mark")
        await pilot.pause()
        assert isinstance(app.screen, m.HelpScreen)
        text = app.screen.text
        for key in ("/", "x", "u", "i", "y", "Y", "w", "n", "N", "d", "s", "S", "1-9", "a", "r", "q"):
            assert f"{key} " in text or f"{key}:" in text or f" {key} " in text
        assert "clipboard: recording" in text
        await pilot.press("j")
        await pilot.pause()
        assert not isinstance(app.screen, m.HelpScreen)
```

- [ ] **Step 2: Run to verify they fail**

```bash
cd ~/dev/personal/pkgs/tui-python && ./tests/test_app.py -k "recent or diff or snapshot or help"
```

Expected: FAIL.

- [ ] **Step 3: Add bindings, replace `set_view`, add view actions**

Bindings:

```python
        Binding("n", "view_recent", "Recent"),
        Binding("N", "cycle_window", "Window", show=False),
        Binding("d", "view_diff", "Diff"),
        Binding("w", "write_snapshot", "Snapshot"),
        Binding("question_mark", "help", "Help"),
```

Replace the Task 9 `set_view` and the Task 7 `_load_diff` stub with:

```python
    async def set_view(self, view: str) -> None:
        self.view = view
        self._set_columns()
        if view == "diff":
            self._load_diff()
        await self.refresh_all()

    def _load_diff(self) -> None:
        self.diff = None
        self.diff_error = None
        if self.runner is None:
            return
        try:
            self.diff = self.runner.run_diff()
        except NoSnapshot:
            self.diff_error = "No snapshot yet. Press w to write one."
        except PkgsFailed as e:
            self.diff_error = f"pkgs failed: {e.stderr}"
        except (SchemaMismatch, json.JSONDecodeError, KeyError) as e:
            self.diff_error = str(e) if isinstance(e, SchemaMismatch) else "pkgs failed: unreadable diff output"

    async def action_view_recent(self) -> None:
        await self.set_view("all" if self.view == "recent" else "recent")

    async def action_cycle_window(self) -> None:
        i = RECENT_WINDOWS.index(self.state.recent_window)
        self.state.recent_window = RECENT_WINDOWS[(i + 1) % len(RECENT_WINDOWS)]
        self._save_state()
        await self.refresh_all()

    async def action_view_diff(self) -> None:
        await self.set_view("diff")

    def action_write_snapshot(self) -> None:
        if self.runner is None:
            return

        def decided(yes: bool | None) -> None:
            if yes:
                self.run_worker(self._write_snapshot, thread=True, group="snapshot")

        self.push_screen(ConfirmScreen("Write snapshot? [y/N]"), decided)

    def _write_snapshot(self) -> None:
        assert self.runner is not None
        try:
            sid = self.runner.run_snapshot()
        except PkgsFailed as e:
            self.call_from_thread(self.toast, f"pkgs failed: {e.stderr}")
            return
        self.call_from_thread(self._snapshot_written, sid)

    async def _snapshot_written(self, sid: str) -> None:
        self.toast(f"snapshot {sid} written")
        if self.view == "diff":
            self._load_diff()
        await self.refresh_all()

    def help_text(self) -> str:
        return (
            "pkgs-tui keys\n\n"
            "/ filter        Esc clear filter / back to all view\n"
            "j k ↑ ↓ move    g G first/last    PgUp PgDn    Enter toggle details\n"
            "s cycle sort    S toggle sidebar    1-9 toggle source    a all sources\n"
            "Tab / ← focus sidebar    Tab / → / Esc back to table    Space toggle focused source\n"
            "n recent view   N cycle window (1h 24h 7d 30d all)\n"
            "d diff vs last snapshot    w write snapshot (asks first)\n"
            "x copy remove   u copy upgrade   i copy info   y copy path   Y copy name\n"
            "r refresh       ? this help      q quit\n\n"
            f"clipboard: {self.clipboard.name}\n"
            "Nothing is ever executed; action keys only copy text."
        )

    def action_help(self) -> None:
        self.push_screen(HelpScreen(self.help_text()))
```

The `recent` view's `INSTALLED` column stays relative (SPEC-tui §5); the absolute time is in the details pane.

- [ ] **Step 4: Run the tests**

```bash
cd ~/dev/personal/pkgs/tui-python && ./tests/test_app.py
```

Expected: all pass.

- [ ] **Step 5: Commit**

```bash
cd ~/dev/personal/pkgs && git add tui-python/pkgs-tui.py tui-python/tests/test_app.py
git commit -m "feat(tui-python): recent, diff and help views with snapshot confirm"
```

---

### Task 12: Copy actions and toasts

**Files:**
- Modify: `pkgs-tui.py`
- Test: `tests/test_app.py` (append)

**Interfaces:**
- Produces: actions `copy_remove`, `copy_upgrade`, `copy_info`, `copy_path`, `copy_name`; helper `_copy(label, text)`.

- [ ] **Step 1: Append the failing tests**

```python
async def select(app, pilot, name):
    table(app).move_cursor(row=names(app).index(name))
    await pilot.pause()


async def test_copy_keys_copy_commands_and_toast(tmp_path):
    app = make_app(tmp_path)
    async with app.run_test(size=SIZE) as pilot:
        await settle(app, pilot)
        await select(app, pilot, "glow")
        await pilot.press("x")
        assert app.clipboard.texts[-1] == "sudo snap remove glow"
        assert app.last_toast == "copied: sudo snap remove glow"
        await pilot.press("u")
        assert app.clipboard.texts[-1] == "sudo snap refresh glow"
        await pilot.press("i")
        assert app.clipboard.texts[-1] == "snap info glow"
        await pilot.press("y")
        assert app.clipboard.texts[-1] == "/snap/bin/glow"
        await pilot.press("Y")
        assert app.clipboard.texts[-1] == "glow"


async def test_missing_command_toasts_instead_of_copying(tmp_path):
    app = make_app(tmp_path)
    async with app.run_test(size=SIZE) as pilot:
        await settle(app, pilot)
        await select(app, pilot, "claude")                                   # loose: no upgrade command
        await pilot.press("u")
        assert app.clipboard.texts == []
        assert app.last_toast == "no upgrade command for claude (loose)"


async def test_null_path_and_empty_bins_row(tmp_path):
    app = make_app(tmp_path)
    async with app.run_test(size=SIZE) as pilot:
        await settle(app, pilot)
        bare = m.Package.from_dict({"name": "mise-thing", "source": "mise"})
        app.inventory.sources["mise"] = m.Source("mise", "mise", reported=True)
        app.enabled["mise"] = True
        app.inventory.packages[bare.key] = bare
        await app.refresh_all()
        await select(app, pilot, "mise-thing")
        row = table(app).get_row_at(names(app).index("mise-thing"))
        assert [str(c) for c in row] == ["mise-thing", "–", "mise", "–", "–"]
        await pilot.press("y")
        assert app.last_toast == "no path for mise-thing (mise)" and app.clipboard.texts == []


async def test_clipboard_failure_is_reported(tmp_path):
    app = make_app(tmp_path)
    app.clipboard = m.ProcessClipboard("broken", ["/bin/false"])
    async with app.run_test(size=SIZE) as pilot:
        await settle(app, pilot)
        await select(app, pilot, "glow")
        await pilot.press("x")
        assert app.last_toast.startswith("clipboard failed:")


async def test_nothing_selected_toasts(tmp_path):
    app = make_app(tmp_path, query="zzzz")
    async with app.run_test(size=SIZE) as pilot:
        await settle(app, pilot)
        await pilot.press("x")
        assert app.last_toast == "nothing selected"
```

- [ ] **Step 2: Run to verify they fail**

```bash
cd ~/dev/personal/pkgs/tui-python && ./tests/test_app.py -k "copy or missing_command or null_path or clipboard_failure or nothing_selected"
```

Expected: FAIL.

- [ ] **Step 3: Add bindings and actions**

Bindings:

```python
        Binding("x", "copy_remove", "Copy remove"),
        Binding("u", "copy_upgrade", "Copy upgrade"),
        Binding("i", "copy_info", "Copy info", show=False),
        Binding("y", "copy_path", "Copy path", show=False),
        Binding("Y", "copy_name", "Copy name", show=False),
```

Methods:

```python
    def _copy(self, label: str, text: str | None) -> None:
        p = self.selected_package()
        if p is None:
            self.toast("nothing selected")
            return
        if not text:
            self.toast(f"no {label} for {p.name} ({p.source})")
            return
        try:
            self.clipboard.copy(text)
        except (OSError, subprocess.CalledProcessError) as e:
            self.toast(f"clipboard failed: {e}")
            return
        self.toast(f"copied: {text}")

    def action_copy_remove(self) -> None:
        p = self.selected_package()
        self._copy("remove command", p.commands.get("remove") if p else None)

    def action_copy_upgrade(self) -> None:
        p = self.selected_package()
        self._copy("upgrade command", p.commands.get("upgrade") if p else None)

    def action_copy_info(self) -> None:
        p = self.selected_package()
        self._copy("info command", p.commands.get("info") if p else None)

    def action_copy_path(self) -> None:
        p = self.selected_package()
        self._copy("path", p.path if p else None)

    def action_copy_name(self) -> None:
        p = self.selected_package()
        self._copy("name", p.name if p else None)
```

- [ ] **Step 4: Run the tests**

```bash
cd ~/dev/personal/pkgs/tui-python && ./tests/test_app.py
```

Expected: all pass.

- [ ] **Step 5: Commit**

```bash
cd ~/dev/personal/pkgs && git add tui-python/pkgs-tui.py tui-python/tests/test_app.py
git commit -m "feat(tui-python): clipboard copy actions with toasts"
```

---

### Task 13: Command line, `main()`, compact layout, rendering snapshots

**Files:**
- Modify: `pkgs-tui.py` (append CLI section and `__main__`)
- Test: `tests/test_cli.py`, `tests/test_snapshots.py`, `tests/test_app.py` (append compact test)

**Interfaces:**
- Produces: `parse_args(argv: list[str]) -> Options` (exit 1 on usage error); `main(argv: list[str] | None = None) -> int`.

- [ ] **Step 1: Write the failing CLI tests**

`tests/test_cli.py`:

```python
#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.11"
# dependencies = ["pytest", "textual"]
# ///
"""Command line contract (SPEC-tui §9)."""
from __future__ import annotations

import os
import subprocess
import sys

import pytest

from _load import ROOT, load_module

m = load_module()
SCRIPT = ROOT / "pkgs-tui.py"


def test_defaults():
    o = m.parse_args([])
    assert o == m.Options()


def test_all_flags():
    o = m.parse_args(["--pkgs-bin", "/x/pkgs", "--clipboard", "osc52", "--no-cache", "--source", "cargo,snap",
                      "--view", "recent", "--since", "24h", "--ascii", "ekp", "hos"])
    assert o.pkgs_bin == "/x/pkgs" and o.clipboard == "osc52" and o.no_cache is True
    assert o.sources == ("cargo", "snap") and o.view == "recent" and o.since == "24h" and o.ascii is True
    assert o.query == "ekp hos"


@pytest.mark.parametrize("argv", [["--view", "sideways"], ["--since", "fortnight"], ["--since", "all"], ["--clipboard", "pbcopy"], ["--bogus"]])
def test_usage_errors_exit_one(argv):
    with pytest.raises(SystemExit) as e:
        m.parse_args(argv)
    assert e.value.code == 1


def test_version_flag_prints_and_exits_zero(capsys):
    with pytest.raises(SystemExit) as e:
        m.parse_args(["--version"])
    assert e.value.code == 0
    assert capsys.readouterr().out.strip() == f"pkgs-tui {m.__version__}"


def test_main_returns_four_when_pkgs_missing(tmp_path):
    r = subprocess.run([str(SCRIPT), "--pkgs-bin", str(tmp_path / "nope")], capture_output=True, text=True,
                       env={**os.environ, "TEXTUAL_HEADLESS": "1"}, input="q", timeout=60)
    assert r.returncode == 4


def test_script_is_executable_with_pep723_header():
    text = SCRIPT.read_text().splitlines()
    assert text[0] == "#!/usr/bin/env -S uv run --script"
    assert text[1] == "# /// script" and 'dependencies = ["textual"]' in text[3]
    assert os.access(SCRIPT, os.X_OK)


if __name__ == "__main__":
    sys.exit(pytest.main([__file__, "-v", *sys.argv[1:]]))
```

If `test_main_returns_four_when_pkgs_missing` hangs because headless Textual ignores stdin, replace it with an in-process test: build the app via `make_app(tmp_path, runner=False)` pattern and assert `main` wiring separately by calling `m.find_pkgs_bin` inside `main`'s try block; the return-code path is already pinned by `test_pkgs_missing_shows_hint_and_quits_with_four` in `tests/test_app.py`.

- [ ] **Step 2: Write the failing compact-layout test (append to `tests/test_app.py`)**

```python
async def test_below_minimum_size_collapses_panes_and_restores(tmp_path):
    app = make_app(tmp_path)
    async with app.run_test(size=(70, 20)) as pilot:
        await settle(app, pilot)
        assert app.query_one("#sources").display is False and app.query_one("#details").display is False
        assert str(app.query_one("#status", Static).renderable) == ""
        await pilot.resize_terminal(120, 40)
        await pilot.pause()
        assert app.query_one("#sources").display is True and app.query_one("#details").display is True
        assert "sort name" in str(app.query_one("#status", Static).renderable)


async def test_ascii_option_swaps_glyphs(tmp_path):
    app = make_app(tmp_path, ascii=True)
    async with app.run_test(size=SIZE) as pilot:
        await settle(app, pilot)
        row = table(app).get_row_at(names(app).index("claude"))
        assert str(row[1]) == "-"
        assert sidebar_texts(app)[0].rstrip().endswith("*")
```

- [ ] **Step 3: Write the failing rendering snapshot tests**

`tests/test_snapshots.py`:

```python
#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.11"
# dependencies = ["pytest", "pytest-asyncio", "pytest-textual-snapshot", "textual"]
# ///
"""Golden renders. Regenerate deliberately with `./tests/test_snapshots.py --snapshot-update`."""
from __future__ import annotations

import sys

import pytest

from test_app import make_app


async def wait_live(pilot):
    await pilot.app.workers.wait_for_complete()
    await pilot.pause()
    await pilot.pause()


def test_all_view_full(snap_compare, tmp_path):
    assert snap_compare(make_app(tmp_path), terminal_size=(120, 40), run_before=wait_live)


def test_recent_view(snap_compare, tmp_path):
    assert snap_compare(make_app(tmp_path, view="recent"), terminal_size=(120, 40), run_before=wait_live)


def test_diff_view(snap_compare, tmp_path):
    assert snap_compare(make_app(tmp_path, view="diff"), terminal_size=(120, 40), run_before=wait_live)


def test_adapter_error_sidebar(snap_compare, tmp_path):
    assert snap_compare(make_app(tmp_path, fixture="jsonl-adapter-error.txt"), terminal_size=(120, 40), run_before=wait_live)


def test_not_found_screen(snap_compare, tmp_path):
    assert snap_compare(make_app(tmp_path, runner=False), terminal_size=(80, 24))


def test_compact_70x20(snap_compare, tmp_path):
    assert snap_compare(make_app(tmp_path), terminal_size=(70, 20), run_before=wait_live)


if __name__ == "__main__":
    sys.exit(pytest.main([__file__, "-v", "-o", "asyncio_mode=auto", *sys.argv[1:]]))
```

- [ ] **Step 4: Run to verify they fail**

```bash
cd ~/dev/personal/pkgs/tui-python && chmod +x tests/test_cli.py tests/test_snapshots.py && ./tests/test_cli.py; ./tests/test_app.py -k "minimum_size or ascii"; ./tests/test_snapshots.py
```

Expected: CLI tests `AttributeError: … 'parse_args'`; snapshot tests fail with "no snapshot exists" (expected on first run).

- [ ] **Step 5: Append the CLI section**

```python
# ───────────────────────── command line (SPEC-tui §9) ─────────────────────────


class _Parser(argparse.ArgumentParser):
    def error(self, message: str) -> None:              # type: ignore[override]
        self.print_usage(sys.stderr)
        sys.stderr.write(f"{self.prog}: error: {message}\n")
        sys.exit(1)


def parse_args(argv: list[str]) -> Options:
    p = _Parser(prog="pkgs-tui", description="Browse the pkgs inventory. Action keys copy commands; nothing runs.")
    p.add_argument("--pkgs-bin", metavar="PATH", help="pkgs executable (default: PKGS_BIN or `pkgs` on PATH)")
    p.add_argument("--clipboard", choices=["clip", "wl", "x", "osc52"], help="force a clipboard backend")
    p.add_argument("--no-cache", action="store_true", help="skip $XDG_CACHE_HOME/pkgs/last.json")
    p.add_argument("--source", metavar="S[,S…]", help="pre-check only these sources")
    p.add_argument("--view", choices=list(VIEWS), default="all")
    p.add_argument("--since", choices=[w for w in RECENT_WINDOWS if w != "all"], help="recent-view window (N key also reaches `all`)")
    p.add_argument("--ascii", action="store_true", help="ASCII glyphs instead of box/ellipsis characters")
    p.add_argument("--version", action="version", version=f"pkgs-tui {__version__}")
    p.add_argument("query", nargs="*", help="pre-fill the filter")
    ns = p.parse_args(argv)
    sources = tuple(s for s in (ns.source or "").split(",") if s) or None
    return Options(pkgs_bin=ns.pkgs_bin, clipboard=ns.clipboard, no_cache=ns.no_cache, sources=sources,
                   view=ns.view, since=ns.since, query=" ".join(ns.query), ascii=ns.ascii)


def main(argv: list[str] | None = None) -> int:
    options = parse_args(sys.argv[1:] if argv is None else argv)
    env = dict(os.environ)
    hint: str | None = None
    runner: PkgsRunner | None
    try:
        runner = PkgsRunner(find_pkgs_bin(options.pkgs_bin, env))
    except PkgsNotFound as e:
        runner, hint = None, str(e)
    try:
        clipboard = choose_clipboard(env, force=options.clipboard)
    except ValueError as e:
        sys.stderr.write(f"pkgs-tui: {e}\n")
        return 1
    app = PkgsTuiApp(runner=runner, clipboard=clipboard, options=options, env=env, not_found_hint=hint)
    app.run()
    return app.return_code or 0


if __name__ == "__main__":
    sys.exit(main())
```

- [ ] **Step 6: Run everything, then create the goldens**

```bash
cd ~/dev/personal/pkgs/tui-python && ./tests/test_cli.py && ./tests/test_app.py && ./tests/test_snapshots.py --snapshot-update && ./tests/test_snapshots.py
```

Expected: CLI and app tests pass; the first snapshot run writes `tests/__snapshots__/…svg`; the second run passes. Open one SVG in a browser and check it against the SPEC-tui §5 wireframe before committing: header, filter, sidebar with 12 rows, table, details, status.

- [ ] **Step 7: Commit**

```bash
cd ~/dev/personal/pkgs && git add tui-python/pkgs-tui.py tui-python/tests
git commit -m "feat(tui-python): command line, compact layout and golden renders"
```

---

### Task 14: Install as `pkgs-tui-py` and smoke-run against the real `pkgs`

**Files:**
- Create: symlink `~/.local/bin/pkgs-tui-py`
- Create: `tui-python/README.md`

- [ ] **Step 1: Install**

```bash
chmod +x ~/dev/personal/pkgs/tui-python/pkgs-tui.py
ln -sfn ~/dev/personal/pkgs/tui-python/pkgs-tui.py ~/.local/bin/pkgs-tui-py
readlink -f ~/.local/bin/pkgs-tui-py
```

Expected: prints `/home/wsl/dev/personal/pkgs/tui-python/pkgs-tui.py`. Do not create `~/.local/bin/pkgs-tui`.

- [ ] **Step 2: Smoke-run**

If `pkgs` is installed (pkgs plan complete): `pkgs-tui-py`, then press `n`, `d`, `?`, `x` on a row, `q`. Confirm the toast text appears in the Windows clipboard (`powershell.exe Get-Clipboard`). If `pkgs` is not yet installed: `PKGS_FAKE_FIXTURE=~/dev/personal/pkgs/tui-fixtures/jsonl-full.txt pkgs-tui-py --pkgs-bin ~/dev/personal/pkgs/tui-fixtures/bin/pkgs` and repeat the same keys.

Expected: first frame before the live run completes when `last.json` exists; header loses `cached` after the run; `q` exits 0 (`echo $?`).

- [ ] **Step 3: Write the README**

`tui-python/README.md`:

```markdown
# pkgs-tui (Python / Textual)

Browser over the `pkgs` inventory. Spec: `../SPEC-tui.md`. Plan: `PLAN.md`.

Run: `pkgs-tui-py [QUERY]` (symlink to `pkgs-tui.py`). Tests: `./tests/test_*.py`;
golden renders regenerate with `./tests/test_snapshots.py --snapshot-update`.

Action keys copy commands to the clipboard; nothing is executed.
```

- [ ] **Step 4: Commit**

```bash
cd ~/dev/personal/pkgs && git add tui-python/README.md
git commit -m "docs(tui-python): README and install notes"
```

---

## Self-review

**Spec coverage (SPEC-tui.md):** §3 naming/install → Task 14. §4.1–4.3 cache-first, cold start, refresh keeps selection → Task 7. §4.4 pkgs missing + exit 4 → Task 7, Task 13. §4.5 exit 2 normal, other failures toast, cache kept → Task 7. §4.6 schema mismatch → Task 3, Task 7. §5 regions, dimming, compact collapse → Tasks 7, 13. §6 views recent/diff/help, `N` cycle, no-snapshot hint → Task 11. §7 fuzzy ranking, checkboxes, `1–9`/`a`/`Space`, `Tab`/`Left`/`Right`/`Esc` focus movement, default sorts (`diff` → `source`), sort cycle and persistence, selection identity, `g`/`G`/`Enter` → Tasks 2, 6, 8, 9, 10. §8 copy keys, toasts, missing-command message, `w` confirm, backend order, `--clipboard` → Tasks 5, 11, 12. §9 CLI flags and exit codes → Task 13. §10 `--ascii` → Tasks 2, 13; 16-colour safety is met by using only `dim`/`italic`/`red` styles. §11 fixtures, fake pkgs, pure-logic tables, snapshot renders, key-driving tests, injected clipboard → Tasks 1, 2, 13, throughout. PgUp/PgDn (§7) are DataTable defaults and need no binding.

**Placeholder scan:** none. Every code step is complete code.

**Type consistency:** `Package.key`, `row_key`/`unrow_key`, `Inventory.is_confirmed`, `PkgsRunner.stream/run_diff/run_snapshot`, `DiffResult.changed: list[tuple[Package, Package]]`, `Options` field names, `UiState.sort/sidebar/recent_window`, `RecordingClipboard.texts`, `toast`/`last_toast` are used with the same names and shapes in Tasks 3–13.

**Review Focus:** (1) negative delta → Task 2 `test_relative_time`. (2) duplicate names → Task 10 `test_selection_identity_survives_resort_with_duplicate_names`. (3) null path / empty bins → Task 12 `test_null_path_and_empty_bins_row`. (4) process dies without end → Task 4 `test_stream_process_failure_without_end_event`, Task 7 `test_process_failure_keeps_cache_and_toasts`. (5) resize below minimum → Task 13 `test_below_minimum_size_collapses_panes_and_restores`.
