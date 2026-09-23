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
    if unit == "h":
        return timedelta(hours=n)
    return timedelta(days=n * (7 if unit == "w" else 1))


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


def choose_clipboard(env: Mapping[str, str], exists: Callable[[str], bool] = os.path.exists,
                     which: Callable[[str], str | None] = shutil.which, force: str | None = None,
                     write: Callable[[str], None] | None = None) -> ProcessClipboard | Osc52Clipboard:
    write = write or _stdout_write
    is_wsl = bool(env.get("WSL_INTEROP")) or exists(WSL_INTEROP_FILE)
    if force is not None:
        if force == "clip":
            return ProcessClipboard("clip", [CLIP_EXE])
        if force == "wl":
            return ProcessClipboard("wl", [which("wl-copy") or "wl-copy"])
        if force == "x":
            return _x_clipboard(env, which, forced=True) or ProcessClipboard("x", ["xclip", "-selection", "clipboard"])
        if force == "osc52":
            return Osc52Clipboard(write)
        raise ValueError(f"unknown clipboard backend {force!r}; choose from clip, wl, x, osc52")
    if is_wsl and exists(CLIP_EXE):
        return ProcessClipboard("clip", [CLIP_EXE])
    if env.get("WAYLAND_DISPLAY") and which("wl-copy"):
        return ProcessClipboard("wl", [which("wl-copy") or "wl-copy"])
    x = _x_clipboard(env, which)
    if x is not None:
        return x
    return Osc52Clipboard(write)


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
    lines = [f"sidebar = {'true' if state.sidebar else 'false'}",
             f'recent_window = "{state.recent_window}"',
             "",
             "[sort]"]
    lines += [f'{view} = "{mode}"' for view, mode in state.sort.items()]
    path.write_text("\n".join(lines) + "\n", encoding="utf-8")
