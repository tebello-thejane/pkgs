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

    def ik(self) -> tuple[str, str]:
        """Identity key of the installed instance (§6.2), not the display name."""
        return (self.source, instance_id(self.source, self.name, self.extra, self.path))

    def to_dict(self) -> dict[str, Any]:
        return asdict(self)


def instance_id(source: str, name: str, extra: dict[str, Any] | None, path: str | None) -> str:
    """Within-source identity of one installed instance (§6.2), mirrored by the TUIs.

    `(source, name)` alone cannot distinguish user+system installs of one app,
    two loose files sharing a basename, Flatpak branches, or apt architectures
    (review R03). The identity is derived from fields every record already
    carries, so old envelopes and snapshots need no migration.
    """
    extra = extra or {}
    if source == "flatpak":
        return f"{extra.get('installation', '?')}/{extra.get('ref', name)}"
    if source == "loose":
        return path or name
    if source == "apt":
        return f"{name}:{extra['arch']}" if extra.get("arch") else name
    return name


def dict_ik(p: dict[str, Any]) -> tuple[str, str]:
    """instance key of a serialised Package dict."""
    return (p["source"], instance_id(p["source"], p["name"], p.get("extra"), p.get("path")))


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

    def exposed_paths(self, p: Package) -> list[str]:
        """Exact paths this package actually installs; claim evidence for `loose` (§8.11).

        The default assumes secondary entrypoints sit beside the primary one.
        Adapters whose bins live elsewhere override this. A basename in a loose
        dir is a search hint, not ownership (review R02).
        """
        if p.path is None:
            return []
        base = os.path.dirname(p.path)
        return [p.path, *(os.path.join(base, b) for b in p.bins)]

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
    for a in adapters:
        if a.id == "loose":
            continue
        for p in results[a.id][1]:
            for cp in a.exposed_paths(p):
                if os.path.exists(cp):
                    ctx.claimed.add(cp)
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
            # key by (name, arch): with multiarch, <name>.list and <name>:<arch>.list
            # describe different installed instances (review R03)
            for fn in (f"{name}.list", f"{name}:{arch}.list"):
                p = os.path.join(DPKG_INFO, fn)
                try:
                    st = os.stat(p)
                    with open(p, encoding="utf-8", errors="replace") as fh:
                        lists[f"{name}:{arch}"] = [st.st_mtime, fh.read(), p]
                    break
                except OSError:
                    continue
            else:
                lists[f"{name}:{arch}"] = None
        return {"manual": manual, "status": status, "lists": lists}

    def exposed_paths(self, p: Package) -> list[str]:
        # the .list file knows every installed file exactly (§8.1)
        return list(p.extra.get("bin_paths") or []) or super().exposed_paths(p)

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
            entry = raw["lists"].get(f"{name}:{arch}")
            bins: list[str] = []
            bin_paths: list[str] = []
            path: str | None = None
            installed_at, basis = None, "unknown"
            if entry:
                mtime, text, lpath = entry
                for f in text.splitlines():
                    if os.path.dirname(f) in BIN_DIRS:
                        bins.append(os.path.basename(f))
                        bin_paths.append(f)
                        path = path or f
                installed_at, basis = iso_from_epoch(mtime), f"mtime:{lpath}"
            out.append(Package(
                name=name, version=version, source=self.id, scope=self.scope, path=path, bins=bins,
                installed_at=installed_at, installed_at_basis=basis, requested=requested, origin=None,
                commands=self.cmds(remove=f"sudo apt remove {name}",
                                   upgrade=f"sudo apt install --only-upgrade {name}",
                                   info=f"apt show {name}"),
                extra={"arch": arch, "bin_paths": bin_paths},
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
        exports: dict[str, list[str]] = {}
        for inst, root in FLATPAK_ROOTS.items():
            try:
                exports[inst] = os.listdir(f"{root}/exports/bin")
            except OSError:
                exports[inst] = []
        return {"list": listing, "apps": apps, "current_mtimes": mtimes, "exports": exports,
                "system_writable": os.access(FLATPAK_ROOTS["system"], os.W_OK)}

    def parse(self, raw: dict[str, Any]) -> list[Package]:
        apps = set(raw["apps"])
        exports: dict[str, list[str]] = raw["exports"]
        seen: set[tuple[str, str, str]] = set()
        out: list[Package] = []
        for ln in raw["list"].splitlines():
            if not ln.strip():
                continue
            parts = ln.split("\t")
            if len(parts) != 5:
                raise AdapterError(f"flatpak list: expected 5 columns, got {len(parts)}: {ln!r}")
            app, version, origin, inst, ref = parts
            if (app, inst, ref) in seen:
                continue
            seen.add((app, inst, ref))
            scope = "system" if inst == "system" else "user"
            sudo = "sudo " if scope == "system" and not raw["system_writable"] else ""
            root = FLATPAK_ROOTS.get(inst, FLATPAK_ROOTS["system"])
            # an export in one installation must not be inferred from a file
            # in another (review R15)
            bins = [app] if app in exports.get(inst, []) and app in apps else []
            mtime = raw["current_mtimes"].get(f"{inst}/{app}")
            kind = "app" if app in apps else "runtime"
            installed_at, basis = (iso_from_epoch(mtime), f"mtime:{root}/{kind}/{app}/current") if mtime else (None, "unknown")
            # commands target this exact installed instance, not any installation (review R15)
            inst_flag = "--user" if inst == "user" else "--system" if inst == "system" else f"--installation={inst}"
            out.append(Package(
                name=app, version=version or None, source=self.id, scope=scope,
                path=f"{root}/exports/bin/{app}" if bins else f"{root}/{kind}/{app}/current", bins=bins,
                installed_at=installed_at, installed_at_basis=basis, requested=app in apps, origin=origin or None,
                commands=self.cmds(remove=f"{sudo}flatpak uninstall {inst_flag} {ref}", upgrade=f"{sudo}flatpak update {inst_flag} {ref}",
                                   info=f"flatpak info {inst_flag} {ref}"),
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
                if kind == "casks":
                    # Casks serialise `installed` as a version string and carry
                    # the install time in a separate `installed_time` field.
                    name = f.get("token", f.get("name"))
                    version = f.get("installed")
                    t = f.get("installed_time")
                    requested = True
                    linked = None
                else:
                    name = f["name"]
                    inst = (f.get("installed") or [{}])[0]
                    version = inst.get("version")
                    t = inst.get("time")
                    requested = bool(inst.get("installed_on_request", True))
                    linked = f.get("linked_keg")
                cellar = f"{prefix}/Cellar/{name}/"
                bins = sorted(os.path.basename(p) for p, real in raw["bin_links"].items() if real.startswith(cellar))
                out.append(Package(
                    name=name, version=version if isinstance(version, str) else None, source=self.id, scope=self.scope,
                    path=f"{prefix}/bin/{bins[0]}" if bins else f"{prefix}/Cellar/{name}", bins=bins,
                    installed_at=iso_from_epoch(t) if t else None, installed_at_basis="manager" if t else "unknown",
                    requested=requested, origin=f.get("tap"),
                    commands=self.cmds(remove=f"brew uninstall --cask {name}" if kind == "casks" else f"brew uninstall {name}",
                                       upgrade=f"brew upgrade --cask {name}" if kind == "casks" else f"brew upgrade {name}",
                                       info=f"brew info --cask {name}" if kind == "casks" else f"brew info {name}"),
                    extra={"tap": f.get("tap"), "linked": linked is not None, "kind": kind},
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

    def exposed_paths(self, p: Package) -> list[str]:
        # bins are linked into <prefix>/bin, not beside the package dir under
        # <prefix>/lib/node_modules
        root = p.extra.get("root")
        for suffix in ("/lib/node_modules", "/node_modules"):
            if isinstance(root, str) and root.endswith(suffix):
                prefix = root[: -len(suffix)]
                return [os.path.join(prefix, "bin", b) for b in p.bins]
        return super().exposed_paths(p)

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
    # Tagged tokens keep the comparison a total order: bare ints and text never meet.
    return tuple((0, int(p)) if p.isdigit() else (1, p.lower())
                 for p in re.split(r"[^0-9A-Za-z]+", v) if p)


def symlinks_in(dirs: Iterable[str]) -> tuple[dict[str, str], dict[str, str], dict[str, float]]:
    """(raw target, fully resolved target, mtime) for every symlink under `dirs`.

    The full chain is resolved (review R16): a launcher through an unversioned
    alias such as `opt/tool -> tool-v1.0` must attribute to its versioned root,
    and a one-hop `readlink` cannot see past the alias. `realpath` also
    resolves directory symlinks the hop chain would miss.
    """
    links: dict[str, str] = {}
    resolved: dict[str, str] = {}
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
                    resolved[e.path] = os.path.realpath(e.path)
                except OSError:
                    continue
    return links, resolved, mtimes


@register
class WebiAdapter(Adapter):
    id, label, scope = "webi", "webi", "user"

    def opt(self) -> str:
        return os.path.join(self.ctx.home, ".local/opt")

    def available(self) -> bool:
        return os.path.isdir(self.opt())

    def collect(self) -> dict[str, Any]:
        entries = {e.name: e.stat(follow_symlinks=False).st_mtime for e in os.scandir(self.opt())}
        links, resolved, mtimes = symlinks_in(self.ctx.config.loose_dirs)
        return {"opt": self.opt(), "entries": entries, "symlinks": links,
                "resolved": resolved, "link_mtimes": mtimes}

    def parse(self, raw: dict[str, Any]) -> list[Package]:
        opt = raw["opt"]
        versions: dict[str, dict[str, str]] = {}  # name -> version -> dirname
        for entry in raw["entries"]:
            m = WEBI_DIR_RE.match(entry)
            if m:
                versions.setdefault(m["name"], {})[m["version"]] = entry
        # which link points into which versioned dir — through the full chain
        # (review R16), so an alias hop does not hide the versioned root
        linked: dict[str, list[str]] = {}  # dirname -> [link paths]
        for link in raw["symlinks"]:
            absolute = raw["resolved"][link]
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
                rec: dict[str, Any] = {"path": e.path, "is_symlink": e.is_symlink(), "target": None, "resolved": None,
                                       "mtime": e.stat(follow_symlinks=False).st_mtime, "head": "", "version": None}
                if e.is_symlink():
                    try:
                        rec["target"] = os.readlink(e.path)
                        rec["resolved"] = os.path.realpath(e.path)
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
                # the resolved chain is what makes a multi-hop launcher legible
                origin=rec.get("resolved") or target,
                commands=self.cmds(remove=f"rm -- {shq(path)}", info=f"file {shq(path)}"),
                extra={"kind": kind, "target": target, "resolved": rec.get("resolved")},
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


# ── Envelope, cache, output ──────────────────────────────────────────────────

SORT_KEYS = ("name", "installed", "source", "version")
COLUMNS = {"name": "NAME", "version": "VERSION", "source": "SOURCE", "installed": "INSTALLED", "path": "PATH",
           "change": "CHANGE"}


class SchemaError(Exception):
    """A cache or snapshot file is not schema 1."""


def envelope(sources: list[Source], packages: list[Package],
             options: dict[str, Any] | None = None) -> dict[str, Any]:
    return {
        "schema": SCHEMA,
        "generated_at": datetime.now(LOCAL_TZ).isoformat(timespec="seconds"),
        "host": os.uname().nodename,
        "pkgs_version": VERSION,
        # collection options, so a diff can tell a scope change from an
        # uninstallation (review R01); missing in pre-options envelopes
        "options": dict(options or {}),
        "sources": [s.to_dict() for s in sources],
        "packages": [p.to_dict() for p in sorted(packages, key=Package.key)],
    }


def ctx_options(ctx: Context) -> dict[str, Any]:
    return {"all_apt": ctx.all_apt, "probe_versions": ctx.probe_versions}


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
        tmp = p.with_name(f"{p.name}.{os.getpid()}.tmp")
        tmp.write_text(json.dumps(env, indent=1), encoding="utf-8")
        os.replace(tmp, p)
    except OSError:
        pass  # a cache is a convenience; never fail the run over it


def write_cache_when_complete(sources: list[Source], packages: list[Package], ctx: Context) -> None:
    """The cache is last-known-good: a run with failed sources must not replace
    a complete inventory with partial data (review R01)."""
    if exit_code_for(sources) != 0:
        return
    write_cache(envelope(sources, packages, ctx_options(ctx)))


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
             "options": ctx_options(ctx),
             "sources": [{"id": a.id, "label": a.label, "available": a.available() if ctx.enabled(a.id) else False,
                          "enabled": ctx.enabled(a.id)} for a in adapters]}
    print(json.dumps(start), flush=True)

    def on_source(src: Source, packages: list[Package]) -> None:
        print(json.dumps({"event": "source", "source": src.to_dict(), "packages": [p.to_dict() for p in packages]}), flush=True)

    sources, packages = run_adapters(adapters, ctx, on_source)
    write_cache_when_complete(sources, packages, ctx)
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
    write_cache_when_complete(sources, packages, ctx)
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
    packages = sort_packages(filter_packages(packages, args.query, args.source), args.sort or "name")
    if args.json:
        opts = {} if getattr(args, "cached", False) else ctx_options(ctx)
        print(json.dumps(envelope(sources, packages, opts), indent=1))
    else:
        print(render_table(packages, ["name", "version", "source", "installed", "path"], table_width(args),
                           lambda p: relative_time(p.installed_at)), end="")
        print_errors(sources)
    return rc


def cmd_sources(args: argparse.Namespace, ctx: Context) -> int:
    sources, _, rc = load_inventory(args, ctx)
    if rc == 3:
        return rc
    if args.source:
        sources = [s for s in sources if s.id in args.source]
    if args.json:
        print(json.dumps([s.to_dict() for s in sources], indent=1))
        return rc
    header = ["ID", "LABEL", "AVAILABLE", "ENABLED", "COUNT", "TIME", "ERROR"]
    rows = [[s.id, s.label, "yes" if s.available else "no", "yes" if s.enabled else "no", str(s.count),
             f"{s.duration_ms}ms", s.error or ""] for s in sources]
    widths = [max([len(h), *(len(r[i]) for r in rows)]) for i, h in enumerate(header)]
    for r in [header, *rows]:
        print("  ".join(v.ljust(w) for v, w in zip(r, widths)).rstrip())
    return rc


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


def source_state(s: dict[str, Any]) -> str:
    """Observation state of a source report: ok/error/unavailable/disabled."""
    if not s.get("enabled", True):
        return "disabled"
    if not s.get("available", True):
        return "unavailable"
    if s.get("error"):
        return "error"
    return "ok"


def _envelope_options(env: dict[str, Any]) -> dict[str, Any]:
    # pre-options envelopes were collected with the CLI defaults
    o = env.get("options") or {}
    return {"all_apt": o.get("all_apt", False), "probe_versions": o.get("probe_versions", False)}


def diff_envelopes(old: dict[str, Any], new: dict[str, Any]) -> dict[str, Any]:
    """Compare only sources successfully observed on both sides (review R01).

    A failed, disabled, unavailable, or missing source is reported per side in
    `unobserved`; its packages never become removals or additions. A differing
    collection scope is reported in `scope_changed` and excludes the affected
    source from the comparison rather than fabricating changes.
    """
    old_states = {s["id"]: source_state(s) for s in old.get("sources", [])}
    new_states = {s["id"]: source_state(s) for s in new.get("sources", [])}
    comparable = {sid for sid in old_states.keys() & new_states.keys()
                  if old_states[sid] == "ok" and new_states[sid] == "ok"}
    scope_changed: dict[str, Any] = {}
    changed_excluded: set[str] = set()
    o_opts, n_opts = _envelope_options(old), _envelope_options(new)
    if o_opts["all_apt"] != n_opts["all_apt"]:
        scope_changed["all_apt"] = {"baseline": o_opts["all_apt"], "current": n_opts["all_apt"]}
        comparable.discard("apt")
    if o_opts["probe_versions"] != n_opts["probe_versions"]:
        scope_changed["probe_versions"] = {"baseline": o_opts["probe_versions"],
                                           "current": n_opts["probe_versions"]}
        changed_excluded.add("loose")  # scope affects version strings only
    key = dict_ik
    o = {key(p): p for p in old["packages"] if p["source"] in comparable}
    n = {key(p): p for p in new["packages"] if p["source"] in comparable}
    added = [n[k] for k in sorted(n.keys() - o.keys())]
    removed = [o[k] for k in sorted(o.keys() - n.keys())]
    changed = [{"before": o[k], "after": n[k]}
               for k in sorted(n.keys() & o.keys())
               if o[k]["version"] != n[k]["version"] and o[k]["source"] not in changed_excluded]
    unobserved = [{"source": sid, "baseline": old_states.get(sid, "missing"),
                   "current": new_states.get(sid, "missing")}
                  for sid in sorted((set(old_states) | set(new_states)) - comparable)]
    d: dict[str, Any] = {"schema": SCHEMA, "baseline": None, "added": added, "removed": removed,
                         "changed": changed, "unobserved": unobserved}
    if scope_changed:
        d["scope_changed"] = scope_changed
    return d


def cmd_snapshot(args: argparse.Namespace, ctx: Context) -> int:
    sources, packages = inventory(ctx)
    env = envelope(sources, packages, ctx_options(ctx))
    write_cache_when_complete(sources, packages, ctx)
    try:
        p = write_snapshot(env, args.label)
    except ValueError as e:
        print(f"pkgs: {e}", file=sys.stderr)
        return 1
    if args.json:
        # summary carries completeness: an incomplete snapshot is written but
        # marked, never silently passed off as a full observation (review R01)
        errors = {s.id: s.error for s in sources if s.error}
        print(json.dumps({"schema": SCHEMA, "id": p.stem, "path": str(p), "packages": len(packages),
                          "complete": not errors, "errors": errors}))
    else:
        print(p.stem)
        print_errors(sources)
    return exit_code_for(sources)


def _now() -> datetime:
    """The wall clock, as a separate function: tests pin it here instead of
    monkeypatching the C-level datetime type (review follow-up to the diff
    baseline tests, 30 November 2026)."""
    return datetime.now(LOCAL_TZ)


def cmd_diff(args: argparse.Namespace, ctx: Context) -> int:
    snaps = list_snapshots()
    now = _now()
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
    new = envelope(sources, packages, ctx_options(ctx))
    write_cache_when_complete(sources, packages, ctx)
    d = diff_envelopes(old, new)
    d["baseline"] = sid
    if args.source:
        for k in ("added", "removed"):
            d[k] = [p for p in d[k] if p["source"] in args.source]
        d["changed"] = [c for c in d["changed"] if c["after"]["source"] in args.source]
        d["unobserved"] = [u for u in d["unobserved"] if u["source"] in args.source]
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
    if d["unobserved"]:
        print(f"\nNOT COMPARED ({len(d['unobserved'])})")
        for u in d["unobserved"]:
            print(f"  {u['source']}: baseline {u['baseline']}, current {u['current']}")
    if d.get("scope_changed"):
        for k, v in d["scope_changed"].items():
            print(f"  scope {k} changed: baseline {v['baseline']}, current {v['current']}")
    print_errors(sources)
    return exit_code_for(sources)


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
        opts = {} if getattr(args, "cached", False) else ctx_options(ctx)
        print(json.dumps(envelope(sources, packages, opts), indent=1))
    else:
        print(render_table(packages, ["name", "version", "source", "installed", "path"], table_width(args),
                           lambda p: absolute_time(p.installed_at)), end="")
        print_errors(sources)
    return rc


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
    # Rank ownership evidence (review R02): the exact selected path first, then
    # deeper chain members — a shared dispatcher (e.g. /usr/bin/snap) earlier
    # in the chain must not beat the launcher the user actually selected.
    ranked: list[tuple[int, Package]] = []
    for p in packages:
        if p.path == found:
            ranked.append((0, p))
        elif p.path in links:
            ranked.append((1 + links.index(p.path), p))
    if ranked:
        ranked.sort(key=lambda t: t[0])
        top = [p for r, p in ranked if r == ranked[0][0]]
        if len(top) == 1:
            return {"bin": bin_name, "found": True, "chain": links, "package": top[0].to_dict(),
                    "attribution": top[0].source}
        return {"bin": bin_name, "found": True, "chain": links, "package": None, "attribution": "ambiguous",
                "candidates": [{"source": p.source, "name": p.name, "path": p.path} for p in top]}
    by_bin = [p for p in packages if bin_name in p.bins]
    if len({p.key() for p in by_bin}) == 1:
        return {"bin": bin_name, "found": True, "chain": links, "package": by_bin[0].to_dict(),
                "attribution": by_bin[0].source}
    if by_bin:
        # several packages expose this name and none owns the selected path:
        # the evidence does not resolve it, so say so instead of guessing
        return {"bin": bin_name, "found": True, "chain": links, "package": None, "attribution": "ambiguous",
                "candidates": [{"source": p.source, "name": p.name, "path": p.path} for p in by_bin]}
    return {"bin": bin_name, "found": True, "chain": links, "package": None,
            "attribution": attribute_path(links[-1], ctx, dpkg_lookup)}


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
                if r.get("candidates"):
                    print("  ambiguous; candidates:")
                    for c in r["candidates"]:
                        print(f"    {c['source']}: {c['name']}  {abbrev_home(c['path'])}")
                else:
                    print(f"  {r['attribution']} (not in inventory)")
    return 1 if any(not r["found"] for r in results) else rc


# ── CLI ──────────────────────────────────────────────────────────────────────


def build_parser() -> argparse.ArgumentParser:
    ids = ", ".join(cls.id for cls in ADAPTERS)
    raw = argparse.RawDescriptionHelpFormatter
    p = argparse.ArgumentParser(
        prog="pkgs", formatter_class=raw,
        description="One inventory over every package manager on this box: where each installed\n"
                    "program came from, when, and the command that removes or upgrades it.\n\n"
                    "`pkgs` launches the pkgs-tui browser, and so does `pkgs list` on its own. The\n"
                    "subcommands are the plumbing: run one and it prints text, or one JSON document\n"
                    "with --json (--jsonl streams `list`). A word that is not a subcommand is the\n"
                    "TUI's: `pkgs ekph` filters, `pkgs --view recent` selects a view. Except\n"
                    "--json, --jsonl, --config, --smoke, -h and --version, which stay with pkgs and\n"
                    "only count in the front slot. `pkgs list --wide` and `pkgs list QUERY` print\n"
                    "the table.\n\n"
                    "`pkgs --tui [TUI-ARGS…]` is that hand-off made explicit: everything after\n"
                    "--tui is the TUI's command line, and pkgs itself is passed as --pkgs-bin, so\n"
                    "the TUI drives the pkgs that launched it; a later --pkgs-bin still wins. The\n"
                    "--tui and its arguments only work at the front: `pkgs list --tui` errors.")
    p.add_argument("--version", action="version", version=f"pkgs {VERSION}")
    p.add_argument("--config", type=Path, default=None, metavar="FILE",
                   help="config file instead of $XDG_CONFIG_HOME/pkgs/config.toml; goes before the subcommand")
    p.add_argument("--smoke", action="store_true",
                   help="run every available source once, print one line each, exit 2 if any failed")
    sub = p.add_subparsers(dest="command", metavar="COMMAND")
    # Reference sections are description-only argument groups, not epilog text,
    # so argparse styles their titles like `options:` (colour on Python 3.14+).
    # argparse indents each description line by two spaces.
    for title, body in (
        ("output", "default     aligned table on stdout; per-source errors on stderr\n"
                   "--json      one JSON document (each subcommand's --help says what it holds)\n"
                   "--jsonl     `list` only: one JSON event per line as sources finish"),
        ("sources (ids for --source)", f"{ids}\n"
                                       "plus any [sources.<id>] declared in the config file"),
        ("exit codes", "0  success\n"
                       "1  unknown package, `which` miss, bad `recent --since` or `snapshot --label`,\n"
                       "   config error\n"
                       "2  bad command line, or the run completed but at least one source failed\n"
                       "3  no data: no cache for --cached, no snapshot for diff"),
        ("files", "config     $XDG_CONFIG_HOME/pkgs/config.toml: [general] disabled, loose_dirs,\n"
                  "           adapter_timeout_s; [sources.<id>] for your own sources\n"
                  "cache      $XDG_CACHE_HOME/pkgs/last.json: the last run in which every source\n"
                  "           succeeded\n"
                  "snapshots  $XDG_STATE_HOME/pkgs/snapshots/"),
        ("notes", "pkgs never installs, removes or upgrades anything. The commands it prints\n"
                  "are for you to run.\n"
                  "apt and snap install times are last install-or-refresh times, so recent and\n"
                  "INSTALLED also show upgrades.\n"
                  "Loose-file versions are unknown unless --probe-versions runs the files."),
    ):
        p.add_argument_group(title, body)

    source_help = "show only these source ids, comma-separated (ids: see `pkgs --help`); every source still runs"

    def common(sp: argparse.ArgumentParser, json_help: str | None, cached: bool = True, source: bool = True) -> None:
        # json_help None: the caller adds --json itself (list puts it in a group with --jsonl)
        if source:
            sp.add_argument("--source", type=lambda s: s.split(","), default=None, metavar="S[,S…]", help=source_help)
        sp.add_argument("--all-apt", action="store_true",
                        help="include apt packages installed as dependencies, not only those you asked for")
        sp.add_argument("--probe-versions", action="store_true",
                        help="run each loose file with --version (2 s each) to learn its version; this executes them")
        if json_help is not None:
            sp.add_argument("--json", action="store_true", help=json_help)
        if cached:
            sp.add_argument("--cached", action="store_true",
                            help="use the last complete run from $XDG_CACHE_HOME/pkgs/last.json instead of running "
                                 "the sources; exit 3 if there is none")

    ls = sub.add_parser(
        "list", formatter_class=raw, help="table of every installed package; add a QUERY or flag",
        description="Every installed package from every source, merged into one table.\n"
                    "Add a QUERY or a flag to print this table;\n"
                    "bare `pkgs list` is the TUI hand-off.")
    ls.add_argument("query", nargs="*", metavar="QUERY",
                    help="case-insensitive substrings matched against name, bins and source; all must match")
    ls.add_argument("--sort", choices=SORT_KEYS, default=None,
                    help="row order: name (default), installed (newest first), source, version")
    ls.add_argument("--wide", action="store_true", help="never truncate the PATH column to fit the terminal")
    fmt = ls.add_mutually_exclusive_group()
    fmt.add_argument("--json", action="store_true", help="print one JSON envelope: sources[] and the matching packages[]")
    fmt.add_argument("--jsonl", action="store_true",
                     help="stream the whole run as JSON lines: a start event, one event per source as it finishes, "
                          "an end event; cannot be combined with QUERY, --source, --sort or --cached")
    common(ls, None)

    wh = sub.add_parser(
        "which", formatter_class=raw, help="where did this executable come from",
        description="Look each BIN up on PATH, follow its symlink chain, and name the package\n"
                    "that owns the file that actually runs. When the evidence does not decide\n"
                    "between packages the answer is `ambiguous`, with the candidates, never a\n"
                    "guess. Exit 1 if any BIN is not on PATH.")
    wh.add_argument("bin", nargs="+", metavar="BIN", help="command name, as you would type it")
    common(wh, "print, per BIN, an object with bin, found, chain, package and attribution "
               "(a list when there are several)", source=False)

    rc = sub.add_parser(
        "recent", formatter_class=raw, help="packages installed or updated lately, newest first",
        description="Packages installed or updated within --since, newest first. Packages with\n"
                    "no known install time are left out. apt and snap times are last\n"
                    "install-or-refresh times, so upgrades show here too.")
    rc.add_argument("--since", default="7d", metavar="DUR", help="window such as 90m, 24h, 7d or 3w (default 7d)")
    common(rc, "print one JSON envelope with the matching packages")

    so = sub.add_parser(
        "sources", formatter_class=raw, help="which sources ran, their counts, timings and errors",
        description="One row per source: available, enabled, package count, time taken and error.")
    common(so, "print a JSON list of source reports")

    sn = sub.add_parser(
        "snapshot", formatter_class=raw, help="save the inventory for later `pkgs diff`",
        description="Collect the inventory and save it as\n"
                    "$XDG_STATE_HOME/pkgs/snapshots/<YYYYMMDDTHHMMSS>[-<label>].json. A snapshot\n"
                    "is written even when a source failed; the failure is recorded in it, and\n"
                    "diff never reads that source's absence as removals. Also refreshes the\n"
                    "cache when every source succeeded.")
    sn.add_argument("--label", default=None, metavar="LABEL",
                    help="name for the snapshot, 1-32 of [A-Za-z0-9_-]; later usable as `diff --since LABEL`")
    common(sn, "print id, path, package count, complete (false if a source failed) and per-source errors",
           cached=False, source=False)

    df = sub.add_parser(
        "diff", formatter_class=raw, help="what was added, removed or changed since a snapshot",
        description="Collect the inventory and compare it with a snapshot: ADDED, REMOVED and\n"
                    "CHANGED (the version string differs). Only sources observed successfully on\n"
                    "both sides are compared; the rest are listed under NOT COMPARED, never as\n"
                    "removals. Exit 3 if no snapshot qualifies.")
    df.add_argument("--since", default=None, metavar="WHEN",
                    help="baseline: the newest snapshot at or before a duration ago (7d) or a date "
                         "(2026-09-01), or the snapshot with that label or id; default the newest")
    common(df, "print added, removed, changed, unobserved and scope_changed", cached=False)

    cm = sub.add_parser(
        "cmd", formatter_class=raw, help="print the remove, upgrade or info command for a package",
        description="Print the manager command for one package, exactly as you would type it.\n"
                    "pkgs never runs it.")
    cm.add_argument("action", choices=("remove", "upgrade", "info"), help="which command to print")
    cm.add_argument("name", metavar="NAME", help="the package name as its manager knows it")
    cm.add_argument("--source", default=None, metavar="S",
                    help="the source id; required when NAME exists in more than one source")
    cm.add_argument("--cached", action="store_true",
                    help="look NAME up in the cache instead of running the sources")
    cm.add_argument("--json", action="store_true", help="print {name, source, action, command}")
    return p


def _handoff_argv(tui_args: list[str]) -> list[str]:
    """The TUI command line built for `pkgs --tui TUI-ARGS…`.

    pkgs puts itself first as --pkgs-bin, so the TUI drives the pkgs that
    launched it rather than whichever copy happens to sit on PATH. Later
    occurrences win in the TUI's parser, so a --pkgs-bin in TUI-ARGS still wins.
    """
    self_bin = str(Path(__file__).resolve())
    return ["--pkgs-bin", self_bin, *tui_args]


def _tui_exec(tui_args: list[str]) -> None:
    """`pkgs --tui`: exec the TUI in place of pkgs. Never returns."""
    tui = shutil.which("pkgs-tui")
    if tui is None:
        print("pkgs: pkgs-tui not found on PATH (build it under tui-rust/ and "
              "symlink the release binary as pkgs-tui)", file=sys.stderr)
        raise SystemExit(1)
    os.execvp(tui, [tui, *tui_args])


def _route_default(argv: list[str]) -> list[str]:
    """Insert `list` when the command line is empty or holds only pkgs globals.

    Global options (`--config FILE`, `--smoke`) may come first; the subcommand
    slot is the first token after them. This runs after `main`'s front-slot
    walk, so no QUERY reaches it: the only first word it can see is a subcommand
    or a flag, and an empty or globals-only line becomes `list` (review R18:
    reaching `list` without its arguments used to crash).
    """
    i = 0
    while i < len(argv):
        a = argv[i]
        if a == "--config":
            if i + 1 >= len(argv):
                return argv  # missing value: let argparse report it
            i += 2
        elif a.startswith("--config=") or a == "--smoke":
            i += 1
        else:
            break
    rest = argv[i:]
    if not rest or (rest[0].startswith("-") and rest[0] not in ("--version", "-h", "--help")):
        return [*argv[:i], "list", *rest]
    return argv


def main(argv: list[str] | None = None) -> int:
    argv = list(sys.argv[1:] if argv is None else argv)
    # The front slot is the TUI's (30 November 2026): any word here that is not
    # a subcommand, one of the plumbing formats (--json/--jsonl) or a pkgs
    # global (--config, --smoke) is the TUI's command line, so `pkgs ekph`
    # filters and `pkgs --view recent` selects a view. A --tui before the first
    # pkgs word is that hand-off made explicit; after one, `pkgs list --tui`
    # reaches list's own parser, which rejects it.
    i = 0
    while i < len(argv):
        a = argv[i]
        if a == "--tui":
            _tui_exec(_handoff_argv(argv[i + 1:]))  # execs in place; never returns
            return 0  # reached only if a test stub replaced _tui_exec
        if a in ("--json", "--jsonl", "-h", "--help", "--version", "list", "which",
                 "recent", "sources", "snapshot", "diff", "cmd"):
            break  # pkgs's: routed by argparse below
        if a == "--config":
            if i + 1 >= len(argv):
                break  # missing value: _route_default returns it, argparse reports it
            i += 2
        elif a.startswith("--config=") or a == "--smoke":
            i += 1
        else:
            _tui_exec(_handoff_argv(argv[i:]))  # execs in place; never returns
            return 0  # reached only if a test stub replaced _tui_exec
    argv = _route_default(argv)
    # The default entry is the TUI (30 November 2026): `_route_default` turns an
    # empty command line into ["list"], and that is the hand-off. A named
    # subcommand, a QUERY, a list flag or --json keeps pkgs. A line holding only
    # globals keeps pkgs too: `--config FILE` prints the table, because the TUI
    # cannot be handed a config, and `--smoke` runs smoke.
    if argv == ["list"]:
        _tui_exec(_handoff_argv([]))  # execs in place; never returns
        return 0  # reached only if a test stub replaced _tui_exec
    parser = build_parser()
    args = parser.parse_args(argv)
    if args.command == "list" and args.jsonl and (args.query or args.source or args.sort or args.cached):
        parser.error("--jsonl streams the whole run; it cannot be combined with QUERY, --source, --sort or --cached")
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
