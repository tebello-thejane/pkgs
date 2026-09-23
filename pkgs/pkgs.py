#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.11"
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


# ── CLI ──────────────────────────────────────────────────────────────────────


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(prog="pkgs", description=__doc__.splitlines()[0])
    parser.add_argument("--version", action="version", version=f"pkgs {VERSION}")
    parser.parse_args(argv)
    return 0


if __name__ == "__main__":
    sys.exit(main())
