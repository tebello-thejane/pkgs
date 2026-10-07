#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.14"
# dependencies = ["textual>=8.2.8,<9"]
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
from textual.coordinate import Coordinate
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
        """Identity key of the installed instance (SPEC-pkgs §6.2), not the
        display name: user+system installs of one app, two loose files sharing
        a basename, Flatpak branches, and apt architectures are distinct."""
        return (self.source, self.instance_id)

    @property
    def instance_id(self) -> str:
        # mirrors pkgs.instance_id in the CLI; derivation from fields every
        # record already carries, so old envelopes need no migration
        if self.source == "flatpak":
            return f"{self.extra.get('installation', '?')}/{self.extra.get('ref', self.name)}"
        if self.source == "loose":
            return self.path or self.name
        if self.source == "apt":
            return f"{self.name}:{self.extra['arch']}" if self.extra.get("arch") else self.name
        return self.name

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
    """Rows keyed by installed-instance identity (source, instance_id); knows
    which sources the live run has confirmed."""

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
    return f"{key[0]}::{key[1]}"


def unrow_key(s: str) -> tuple[str, str]:
    source, _, name = s.partition("::")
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
        Binding("S", "toggle_sidebar", "Sidebar"),
        Binding("a", "enable_all_sources", "All sources", show=False),
        Binding("tab", "focus_toggle", "Sidebar/table", show=False, priority=True),
        Binding("slash", "focus_filter", "Filter"),
        Binding("escape", "escape", "Back", show=False),
        Binding("n", "view_recent", "Recent"),
        Binding("N", "cycle_window", "Window", show=False),
        Binding("d", "view_diff", "Diff"),
        Binding("w", "write_snapshot", "Snapshot"),
        Binding("question_mark", "help", "Help"),
        Binding("x", "copy_remove", "Copy remove"),
        Binding("u", "copy_upgrade", "Copy upgrade", show=False),
        Binding("i", "copy_info", "Copy info", show=False),
        Binding("y", "copy_path", "Copy path", show=False),
        Binding("Y", "copy_name", "Copy name", show=False),
        Binding("enter", "toggle_details", "Details", show=False),
        Binding("s", "cycle_sort", "Sort"),
        Binding("r", "refresh", "Refresh"),
        Binding("q", "quit", "Quit"),
    ]

    async def on_key(self, event: events.Key) -> None:
        if event.key in ("1", "2", "3", "4", "5", "6", "7", "8", "9"):
            await self._toggle_nth(int(event.key))
            event.stop()
        elif event.key == "escape":
            try:
                sidebar = self.query_one("#sources", SourcesSidebar)
            except Exception:
                return
            if self.focused is sidebar:
                self.action_focus_table()
                event.stop()
        elif event.key == "j":
            self.action_cursor_down()
            self._anchor_key = None
            event.stop()
        elif event.key == "k":
            self.action_cursor_up()
            self._anchor_key = None
            event.stop()
        elif event.key == "g":
            self.action_cursor_first()
            self._anchor_key = None
            event.stop()
        elif event.key == "G":
            self.action_cursor_last()
            self._anchor_key = None
            event.stop()

    def __init__(self, runner: PkgsRunner | None, clipboard: Any, options: Options | None = None,
                 env: Mapping[str, str] | None = None, now: Callable[[], datetime] | None = None,
                 not_found_hint: str | None = None, cache_file: Path | None = None, state_file: Path | None = None) -> None:
        super().__init__()
        self.runner = runner
        self.clip = clipboard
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
        self._refresh_worker_running = False
        # (source, name) key to restore as the cursor target across renders
        # until the user moves the cursor or the anchor row is no longer visible.
        # Set by `r` (refresh) and `s` (cycle sort). Cleared by user cursor movement.
        self._anchor_key: tuple[str, str] | None = None
        self._programmatic_cursor = False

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
        if self.view == "diff":
            self._load_diff()
        await self.refresh_all()
        self.start_live()

    def _set_columns(self) -> None:
        tbl = self.query_one("#table", DataTable)
        tbl.clear(columns=True)
        if self.view == "diff":
            tbl.add_columns("NAME", "VERSION", "SOURCE", "CHANGE", "PATH")
        else:
            tbl.add_columns("NAME", "VERSION", "SOURCE", "INSTALLED", "PATH")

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

    @property
    def current_sort(self) -> str:
        return self.state.sort.get(self.view, "name")

    def diff_rows(self) -> list[DiffRow]:
        if self.diff is None:
            return []
        return ([DiffRow(p, "added") for p in self.diff.added]
                + [DiffRow(p, "removed") for p in self.diff.removed]
                + [DiffRow(after, "changed", before) for before, after in self.diff.changed])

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

    async def refresh_all(self) -> None:
        self._render_header()
        await self._render_sidebar()
        await self._render_table()
        self._render_details()
        self._render_status()

    def _render_header(self) -> None:
        h = self.query_one("#header", Static)
        from_cache = self.inventory.from_cache
        total = len(self.visible_rows())
        if from_cache and self.inventory.generated_at is not None:
            age = relative_time(self.inventory.generated_at, self.now(), self.glyphs)
            badge = f"cached {age}"
        elif self.schema_error:
            badge = self.schema_error
        elif self.live_running:
            badge = "live…"
        else:
            badge = "live"
        view_label = ""
        if self.view == "recent":
            view_label = f" · recent · {self.state.recent_window}"
        elif self.view == "diff":
            bid = self.diff.baseline_id if self.diff else "?"
            view_label = f" · diff vs {bid}"
        h.update(f"pkgs-tui ─ {badge}{view_label} · {total} pkgs")

    async def _render_sidebar(self) -> None:
        sb = self.query_one("#sources", SourcesSidebar)
        previous_index = sb.index
        for sid in self.inventory.sources:
            src = self.inventory.sources[sid]
            row_id = f"src-{sid}"
            label = self.glyphs.checked if self.enabled.get(sid, True) else self.glyphs.unchecked
            count = src.count if src.count is not None else self.glyphs.dash
            state_glyph = {"pending": self.glyphs.pending, "done": self.glyphs.done,
                           "error": self.glyphs.error, "unavailable": self.glyphs.unavailable}[src.state()]
            text = f"{label} {sid} {count} {state_glyph}"
            try:
                item = sb.get_child_by_id(row_id)
            except Exception:
                item = None
            if item is not None:
                static = item.query(Static).first()
                if static is not None:
                    static.update(Text(text, no_wrap=True))
                else:
                    await sb.remove_children([item])
                    await sb.append(ListItem(Static(self._sidebar_renderable(text)), id=row_id))
            else:
                await sb.append(ListItem(Static(self._sidebar_renderable(text)), id=row_id))
        ids_present = {f"src-{sid}" for sid in self.inventory.sources}
        for child in list(sb.children):
            if child.id not in ids_present:
                await sb.remove_children([child])
        if previous_index is not None and 0 <= previous_index < len(sb.children):
            sb.index = previous_index

    def _sidebar_renderable(self, text: str) -> Text:
        # Plain Text — no markup interpretation so [x]/[ ] render literally.
        return Text(text, no_wrap=True)

    async def _render_table(self) -> None:
        tbl = self.query_one("#table", DataTable)
        anchor = self._anchor_key
        visible = self.visible_rows()
        new_keys = {p.key for p in visible}
        # If the anchor row is no longer in the visible set (e.g. filtered out),
        # give up on the anchor and let the cursor fall where it may.
        if anchor is not None and anchor not in new_keys:
            self._anchor_key = None
        tbl.clear()
        self._row_index = {}
        diff_map = {r.package.key: r for r in self.diff_rows()}
        for p in visible:
            t_name = Text(p.name)
            t_ver = Text(str(p.version) if p.version else self.glyphs.dash, no_wrap=True)
            t_src = Text(p.source)
            if self.view == "diff":
                dr = diff_map.get(p.key)
                t_change = Text(dr.label if dr else self.glyphs.dash, no_wrap=True)
            else:
                t_change = Text(relative_time(p.installed_at, self.now(), self.glyphs), no_wrap=True)
            t_path = Text(abbreviate_path(p.path, 0, self.home, self.glyphs.ellipsis), no_wrap=True)
            tbl.add_row(t_name, t_ver, t_src, t_change, t_path, key=row_key(p.key))
            self._row_index[p.key] = p
        # Restore the anchor cursor so the highlighted row stays put
        # across the multiple renders a refresh triggers, and across sort cycles.
        if self._anchor_key is not None:
            new_row_idx = next((i for i, p in enumerate(visible) if p.key == self._anchor_key), None)
            if new_row_idx is not None and tbl.cursor_row != new_row_idx:
                # mark the move as programmatic so the RowHighlighted it triggers
                # doesn't clear the anchor we're in the middle of restoring.
                self._programmatic_cursor = True
                tbl.move_cursor(row=new_row_idx)
                self._programmatic_cursor = False

    def _render_details(self) -> None:
        d = self.query_one("#details", Static)
        p = self.selected_package()
        if p is None:
            if self.view == "diff" and self.diff_error:
                d.update(self.diff_error)
            else:
                d.update("")
            return
        lines = [
            f"{p.name} {p.version or self.glyphs.dash} · {p.source} · {p.scope} · {'requested' if p.requested else 'auto'}",
            f"installed {absolute_time(p.installed_at, self.glyphs)} ({p.installed_at_basis})",
            f"path   {abbreviate_path(p.path, 0, self.home, self.glyphs.ellipsis):<60}  bins  {', '.join(p.bins) if p.bins else self.glyphs.dash}",
            f"origin {p.origin or self.glyphs.dash}",
        ]
        # Diff view: prepend baseline info if changed/removed
        if self.view == "diff":
            for r in self.diff_rows():
                if r.package.key == p.key and r.change == "changed" and r.before is not None:
                    lines.insert(0, f"change {r.label} (baseline {r.before.version})")
                    break
        for key, cmd in p.commands.items():
            hint = {"remove": "x", "upgrade": "u", "info": "i"}.get(key, "?")
            lines.append(f"{key:<7} {cmd:<60} [{hint}]")
        for k, v in (p.extra or {}).items():
            lines.append(f"{k:<7} {v}")
        d.update("\n".join(lines))

    def _render_status(self) -> None:
        s = self.query_one("#status", Static)
        if self.not_found_hint is not None:
            s.update("")
            return
        tbl = self.query_one("#table", DataTable)
        n = tbl.row_count
        if n == 0:
            sel = "0 of 0"
        else:
            cursor = tbl.cursor_row if hasattr(tbl, "cursor_row") else 0
            sel = f"{cursor + 1} of {n}"
        s.update(f"{sel} · sort {self.current_sort} · view {self.view}"
                 f"  ? for help · q quit · / filter · r refresh · x/u/i copy · n recent · d diff")

    def selected_key(self) -> tuple[str, str] | None:
        tbl = self.query_one("#table", DataTable)
        if tbl.row_count == 0:
            return None
        try:
            return unrow_key(str(tbl.coordinate_to_cell_key(tbl.cursor_coordinate).row_key.value))
        except (RowDoesNotExist, AttributeError, KeyError):
            return None

    def selected_package(self) -> Package | None:
        k = self.selected_key()
        return self._row_index.get(k) if k else None

    def _apply_layout(self) -> None:
        try:
            size = self.screen.size
        except Exception:
            size = self.size
        self.compact = size.width < MIN_WIDTH or size.height < MIN_HEIGHT
        sidebar = self.query_one("#sources", SourcesSidebar) if self.not_found_hint is None else None
        details = self.query_one("#details", Static) if self.not_found_hint is None else None
        if sidebar is None:
            return
        sidebar.display = not self.compact and self.state.sidebar
        details.display = not self.compact and self.details_visible

    def on_resize(self, event) -> None:
        self._apply_layout()

    def action_refresh(self) -> None:
        if self.runner is None:
            return
        self.workers.cancel_group(self, "pkgs")
        self._row_index = {}
        if self.view == "diff":
            self._load_diff()
        self.start_live()
        # Anchor on the currently-selected package so every render in this
        # refresh round places the cursor on the same row.
        anchor = self.selected_key()
        if anchor is not None:
            self._anchor_key = anchor

    def action_quit(self) -> None:
        self.exit(return_code=4 if self.not_found_hint is not None else 0)

    def action_focus_sidebar(self) -> None:
        sidebar = self.query_one("#sources", SourcesSidebar)
        if sidebar.display:
            sidebar.focus()

    def action_focus_table(self) -> None:
        self.query_one("#table", DataTable).focus()

    def action_focus_toggle(self) -> None:
        try:
            sidebar = self.query_one("#sources", SourcesSidebar)
        except Exception:
            return
        if self.focused is sidebar:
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

    async def _toggle_nth(self, n: int) -> None:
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

    def action_focus_filter(self) -> None:
        self.query_one("#filter", Input).focus()

    async def action_escape(self) -> None:
        inp = self.query_one("#filter", Input)
        sidebar = self.query_one("#sources", SourcesSidebar)
        if self.focused is inp:
            inp.value = ""
            self.query = ""
            self.query_one("#table", DataTable).focus()
        elif self.focused is sidebar:
            self.query_one("#table", DataTable).focus()
            return
        elif self.view != "all":
            await self.set_view("all")
            return
        await self.refresh_all()

    async def on_input_changed(self, event: Input.Changed) -> None:
        self.query = event.value
        await self.refresh_all()

    def on_input_submitted(self, event: Input.Submitted) -> None:
        self.query_one("#table", DataTable).focus()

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
        except SchemaMismatch:
            self.diff_error = "pkgs schema mismatch on diff"
        except (json.JSONDecodeError, KeyError):
            self.diff_error = "pkgs failed: unreadable diff output"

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
            f"clipboard: {self.clip.name}\n"
            "Nothing is ever executed; action keys only copy text."
        )

    def action_help(self) -> None:
        self.push_screen(HelpScreen(self.help_text()))

    def _copy(self, label: str, text: str | None) -> None:
        p = self.selected_package()
        if p is None:
            self.toast("nothing selected")
            return
        if not text:
            self.toast(f"no {label} for {p.name} ({p.source})")
            return
        try:
            self.clip.copy(text)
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

    def _table(self) -> DataTable:
        return self.query_one("#table", DataTable)

    def action_cursor_down(self) -> None:
        t = self._table()
        t.cursor_coordinate = Coordinate(t.cursor_coordinate.row + 1, t.cursor_coordinate.column)

    def action_cursor_up(self) -> None:
        self._table().action_cursor_up()

    def action_cursor_first(self) -> None:
        t = self._table()
        if t.row_count:
            t.move_cursor(row=0)

    def action_cursor_last(self) -> None:
        t = self._table()
        if t.row_count:
            t.move_cursor(row=t.row_count - 1)

    def action_toggle_details(self) -> None:
        self.details_visible = not self.details_visible
        self._apply_layout()

    def on_data_table_row_selected(self, event) -> None:
        self.action_toggle_details()

    def on_data_table_row_highlighted(self, event) -> None:
        # Any cursor movement by the user invalidates the post-refresh anchor;
        # future renders must follow the cursor, not try to restore it.
        if getattr(self, "_programmatic_cursor", False):
            return
        self._anchor_key = None
        # Refresh the pane that shows details about the highlighted row, plus
        # the status bar (which shows "row N of M · sort X · view Y"). Without
        # this the details pane is stale until the next data refresh.
        self._render_details()
        self._render_status()

    async def action_cycle_sort(self) -> None:
        self.state.sort[self.view] = next_sort(self.current_sort)
        self._save_state()
        anchor = self.selected_key()
        if anchor is not None:
            self._anchor_key = anchor
        await self.refresh_all()

# ───────────────────────── command line (SPEC-tui §9) ─────────────────────────


class _Parser(argparse.ArgumentParser):
    def error(self, message: str) -> None:
        self.print_usage(sys.stderr)
        sys.stderr.write(f"{self.prog}: error: {message}\n")
        sys.exit(1)


def parse_args(argv: list[str]) -> Options:
    p = _Parser(prog="pkgs-tui", formatter_class=argparse.RawDescriptionHelpFormatter,
                description="Browse the pkgs inventory. Action keys copy commands; nothing runs.",
                epilog="keys:\n"
                       "  press ? inside the app for the full key map\n\n"
                       "exit codes:\n"
                       "  0  normal quit\n"
                       "  1  bad command line\n"
                       "  4  pkgs not found (see --pkgs-bin)")
    p.add_argument("--pkgs-bin", metavar="PATH", help="pkgs executable (default: PKGS_BIN or `pkgs` on PATH)")
    p.add_argument("--clipboard", choices=["clip", "wl", "x", "osc52"], help="force a clipboard backend")
    p.add_argument("--no-cache", action="store_true",
                   help="do not show the cached inventory first; wait for the live run")
    p.add_argument("--source", metavar="S[,S…]", help="start with only these sources checked in the sidebar")
    p.add_argument("--view", choices=list(VIEWS), default="all",
                   help="view to open in: all (default), recent, or diff against the newest snapshot")
    p.add_argument("--since", choices=[w for w in RECENT_WINDOWS if w != "all"],
                   help="recent-view window (N key also reaches `all`)")
    p.add_argument("--ascii", action="store_true", help="ASCII glyphs instead of box/ellipsis characters")
    p.add_argument("--version", action="version", version=f"pkgs-tui {__version__}")
    p.add_argument("query", nargs="*", help="pre-fill the filter")
    ns = p.parse_args(argv)
    sources = tuple(s for s in (ns.source or "").split(",") if s) or None
    return Options(pkgs_bin=ns.pkgs_bin, clipboard=ns.clipboard, no_cache=ns.no_cache,
                   sources=sources, view=ns.view, since=ns.since, query=" ".join(ns.query),
                   ascii=ns.ascii)


def main(argv: list[str] | None = None) -> int:
    options = parse_args(sys.argv[1:] if argv is None else argv)
    env = dict(os.environ)
    hint: str | None = None
    runner: PkgsRunner | None
    try:
        runner = PkgsRunner(find_pkgs_bin(options.pkgs_bin, env))
    except PkgsNotFound as e:
        if not sys.stdin.isatty():
            sys.stderr.write(f"pkgs-tui: pkgs not found at {e}\n")
            return 4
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



