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

    @property
    def enabled(self) -> bool:
        return self.ctx.enabled(self.id)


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


# ── CLI ──────────────────────────────────────────────────────────────────────


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(prog="pkgs", description=__doc__.splitlines()[0])
    parser.add_argument("--version", action="version", version=f"pkgs {VERSION}")
    parser.parse_args(argv)
    return 0


if __name__ == "__main__":
    sys.exit(main())
