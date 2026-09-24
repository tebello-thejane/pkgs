# pkgs — specification

**Status:** approved design, 23 September 2026.
**Implementation plan:** `pkgs/PLAN.md`.
**Consumers:** `SPEC-tui.md` (the Python and Rust TUIs). They speak to pkgs only through the JSON contract in §6.

## 1. Problem

One WSL box, eleven ways to install a program. Nothing lists them together, nothing says
where a given binary came from, and nothing says what was installed an hour ago. On
23 September 2026 the box held, per source:

| source | count | example forgotten item |
|---|---|---|
| apt (manually requested) | 351 | |
| snap | 27 | glow |
| npm global | 17 | |
| cargo | 11 | ekphos (installed 10:44 that morning) |
| flatpak | 7 | |
| uv tool | 6 | |
| brew | 5 | |
| webi (`~/.local/opt`) | 14 versioned dirs | |
| loose files in `~/.local/bin` | 38 regular + 30 symlinks | |
| loose files in `/usr/local/bin` | 18 | |
| go bin | 0 | |

UniGetUI does this on Windows. pkgs does the inventory half on Linux; the TUIs in
`SPEC-tui.md` do the browsing half.

## 2. Goals

1. One command lists every installed package from every source on the box, in one table, with
   name, version, source, install time and path.
2. `pkgs which <bin>` answers "where did this executable come from" by resolving the PATH
   entry and its symlink chain to a source and a package.
3. `pkgs recent` answers "what did I install lately" from install-time evidence alone, with no
   prior setup.
4. `pkgs snapshot` / `pkgs diff` answer "what changed since <then>" exactly, once snapshots
   exist.
5. Machine-readable output (`--json`, `--jsonl`) stable enough for two independent TUIs to
   build on.
6. New sources can be added by the user in a TOML file without touching code.

## 3. Non-goals

- **Never mutates anything.** pkgs installs, removes and upgrades nothing. It *prints* the
  manager command a human would run (§6.3), so a TUI can put it on the clipboard.
- No update checking, no "outdated" view. That is each manager's job (`topgrade` covers the
  update side).
- No dependency graphs. apt dependencies are hidden by default; only requested packages show.
- No Windows-side inventory. WSL only. Windows `.exe`/`.dll` files that happen to live in
  scanned directories are listed as loose files, nothing more.
- No daemon, no watcher. Snapshots are taken when asked.
- Not a plugin system in code. Extra sources are declarative TOML (§7), not Python.

## 4. Environment facts the design depends on

Measured on the target box, 23 September 2026. Adapters are written against these.

| fact | value |
|---|---|
| OS | Ubuntu 24.04 under WSL2, kernel 6.18 |
| system python | 3.12.3 at `/usr/bin/python3`; uv also has 3.12.8, 3.13.9, 3.14.0 |
| uv | 0.9.4 at `~/.local/bin/uv` |
| `apt-mark showmanual` | 351 lines; `/var/lib/dpkg/info/` holds 1670 `.list` files, multi-arch ones named `libc6:amd64.list` |
| `snap list --color=never --unicode=never` | fixed-width columns `Name Version Rev Tracking Publisher Notes`; base snaps carry `base` in Notes; no JSON output exists |
| snap refresh time | `lstat` mtime of `/snap/<name>/current` symlink (matches `snap info` refresh-date) |
| `flatpak list --columns=application,version,origin,installation` | tab-separated; runtimes and apps mixed; `--app` restricts to apps; duplicates appear for multi-arch runtimes |
| flatpak install time | mtime of `/var/lib/flatpak/app/<id>/current` (system) or `~/.local/share/flatpak/app/<id>/current` (user) |
| `brew info --json=v2 --installed` | `formulae[].name`, `.installed[0].version`, `.installed[0].installed_on_request`, `.installed[0].time` (epoch seconds) |
| brew bin | `/home/linuxbrew/.linuxbrew/bin/<bin>` symlink to `Cellar/<name>/<ver>/bin/<bin>` |
| cargo registry | `~/.cargo/.crates2.json`, key format `"<name> <ver> (<source>)"`, value has `bins[]`; source is `registry+https://github.com/rust-lang/crates.io-index`, `path+file:///…` or `git+https://…` |
| cargo bin time | mtime of `~/.cargo/bin/<bin>` |
| `uv tool list` | pairs of lines `name vX.Y.Z` then `- entrypoint` lines |
| uv receipts | `~/.local/share/uv/tools/<name>/uv-receipt.toml` with `[tool] requirements`, `python`, `entrypoints[].install-path` |
| `npm ls -g --depth=0 --json` | `{"name":"lib","dependencies":{"<pkg>":{"version":"…"}}}`; `npm root -g` gives `~/.local/opt/node-v24.11.1/lib/node_modules` |
| npm pkg time | mtime of `<root>/<pkg>/package.json` |
| `pnpm ls -g --depth=0 --json` | list of `{path, private, dependencies?}`; on this box no `dependencies` key |
| bun | present at `~/.bun/bin/bun`, no global dir initialised; out of scope |
| go | `~/.local/opt/go/bin/go` (webi); `$(go env GOPATH)/bin` empty; `go version -m <bin>` reports `mod <path> <version>` |
| webi | installs to `~/.local/opt/<name>-v<ver>/`, plus bare `~/.local/opt/<name>` symlink for some; exposes via symlinks in `~/.local/bin` pointing under `~/.local/opt/` |
| self-updating tools | `~/.local/bin/claude -> ~/.local/share/claude/versions/2.1.280`, `~/.local/bin/agent -> ~/.local/share/cursor-agent/versions/<ver>/cursor-agent` |
| clipboard | `/mnt/c/Windows/System32/clip.exe`, `xclip`, `xsel` present; `WAYLAND_DISPLAY=wayland-0`, `DISPLAY=:0` |
| absent | pipx, mise, asdf, nix, flatpak user installation |

## 5. Command-line interface

Single executable `pkgs`. One PEP 723 script, stdlib only, `requires-python = ">=3.11"`
(needs `tomllib`). Installed by symlinking `~/dev/personal/pkgs/pkgs/pkgs.py` to
`~/.local/bin/pkgs`; it then appears in its own `loose` listing pointing at the dev tree,
which is correct.

**Default subcommand.** `pkgs` with no subcommand and `pkgs --flag` (no subcommand) both
run `pkgs list`. `pkgs QUERY…` does NOT: any first argument that is not a registered
subcommand (`list`, `which`, `recent`, `sources`, `snapshot`, `diff`, `cmd`) is an argparse
usage error (exit 2). Filter the `list` view with `pkgs list QUERY…`.

```
pkgs [list] [QUERY…] [--source S[,S…]] [--all-apt] [--sort name|installed|source|version]
                     [--wide] [--json | --jsonl] [--cached] [--probe-versions]
pkgs which BIN…           [--json]
pkgs recent [--since DUR] [--source S] [--json]         DUR: 90m, 24h, 7d, 3w (default 7d)
pkgs sources              [--json]
pkgs snapshot [--label L] [--json]
pkgs diff [--since DUR|DATE|LABEL|ID] [--json]
pkgs cmd (remove|upgrade|info) NAME [--source S]
pkgs --version | --help
```

### 5.1 `list` (default)

Runs every enabled adapter concurrently, merges, prints a table sorted by `--sort`
(default `name`). `QUERY` words are case-insensitive substrings matched against `name`,
`bins[]` and `source`; all words must match (AND). Columns in default mode:

```
NAME          VERSION     SOURCE   INSTALLED     PATH
ekphos        0.50.20     cargo    5h ago        ~/.cargo/bin/ekphos
glow          2.1.0       snap     6d ago        /snap/bin/glow
```

`INSTALLED` is relative in the table and ISO 8601 in JSON. PATH is `~`-abbreviated and
truncated from the left to fit the terminal width unless `--wide`. `--source` restricts to
the given adapter ids. `--all-apt` includes apt packages that are not in
`apt-mark showmanual` (dependencies). `--probe-versions` lets the `loose` adapter run
`<bin> --version` with a 2 s timeout per file (off by default: slow, and runs foreign code).

`--cached` prints the last completed run from `$XDG_CACHE_HOME/pkgs/last.json` without
running adapters; exit 3 if none. Every successful full run overwrites `last.json`.

### 5.2 `which`

For each `BIN`: `shutil.which`, then the symlink chain (`os.readlink` step by step, then
`realpath`). Ownership is ranked, not guessed from the first match (review R02): a package
whose `path` is exactly the selected executable wins outright; failing that, a package whose
`path` occurs earlier in the chain wins over one occurring later — a shared dispatcher (e.g.
apt `snapd` at `/usr/bin/snap`) must never outrank the exact launcher the chain resolved from
(e.g. `/snap/bin/glow`). If no `path` in the chain matches, fall back to `bins[]`; if exactly
one distinct package exposes that name, it is the match; if more than one does and none can be
ranked by path, the result is `"attribution": "ambiguous"` with a `candidates` list rather than
an arbitrary pick. Only when nothing in the inventory can be implicated does a path-prefix
attribution (§8.11) apply. Prints the chain and the matched record, or the ambiguous candidates;
with `--json`, `{"bin", "found", "chain": [...], "package": <Package>|null, "attribution": "…",
"candidates": [...]}` (`candidates` present only when ambiguous). Exit 1 if any `BIN` is not on
PATH.

### 5.3 `recent`

`list` sorted by `installed_at` descending, filtered to `installed_at >= now - DUR`, packages
with unknown `installed_at` excluded. Column `INSTALLED` shows absolute local time
(`23 Sep 10:44`) because relative time is what the user is uncertain about.

### 5.4 `sources`

One row per adapter: `ID  LABEL  AVAILABLE  ENABLED  COUNT  TIME  ERROR`. Runs the adapters
(it is `list` with a different projection).

### 5.5 `snapshot` and `diff`

`snapshot` runs a full inventory and writes `$XDG_STATE_HOME/pkgs/snapshots/<ts>[-<label>].json`
where `<ts>` is `YYYYMMDDTHHMMSS` local time and `<label>` is `[A-Za-z0-9_-]{1,32}`. The
file is the §6.1 envelope verbatim, written even when a source failed (§10) — a snapshot is
never withheld, but its per-source `error` fields say what was not observed, and `--json` also
reports `"complete": false` with an `errors` map so a consumer never treats an incomplete
snapshot as a full one implicitly.

`diff` picks a baseline: the newest snapshot whose timestamp is `<= now - DUR` (or `<= DATE`),
or the snapshot with that `LABEL`/`ID`; with no `--since`, the newest snapshot. It then runs a
fresh inventory and compares only the sources that were **successfully observed on both
sides** — a source that is disabled, unavailable, errored, or altogether missing from either
snapshot is excluded from `ADDED`/`REMOVED`/`CHANGED` and listed instead under `NOT COMPARED`
(§6.1's `unobserved`). A source that cannot be observed must never be translated into
uninstallations, and a source that only just recovered must never be translated into mass
installations. A differing collection scope between the two snapshots (`--all-apt`,
`--probe-versions`) is reported separately (`scope_changed`) and excludes only the affected
source's comparison, rather than being read as a wave of removals. `CHANGED` means the version
string differs, keyed on `(source, instance_id)` (§6.2). Exit 3 when no snapshot qualifies,
with a message naming the oldest snapshot that does exist.

JSON shapes (consumed by the TUIs):

```json
// pkgs snapshot --json
{"schema": 1, "id": "20260923T150000-baseline", "path": "/home/wsl/.local/state/pkgs/snapshots/20260923T150000-baseline.json", "packages": 461, "complete": true, "errors": {}}

// pkgs diff --json
{"schema": 1, "baseline": "20260923T150000-baseline",
 "added":   [ <Package>, ... ],
 "removed": [ <Package>, ... ],
 "unobserved": [ {"source": "flatpak", "baseline": "ok", "current": "error"}, ... ],
 "scope_changed": {"all_apt": {"baseline": true, "current": false}},
 "changed": [ {"before": <Package>, "after": <Package>}, ... ]}
```

`added`/`removed` are sorted by `(source, name)`; `changed` by the `after` key. `before` and
`after` are the full §6.2 records from the baseline and the fresh run respectively.

### 5.6 `cmd`

Prints one line: the manager command for that action and package (from `commands` in §6.2).
Ambiguous `NAME` (same name in two sources) requires `--source`; exit 1 otherwise.

### 5.7 Exit codes

| code | meaning |
|---|---|
| 0 | success |
| 1 | usage error, unknown package, `which` miss |
| 2 | completed, but at least one adapter failed (its error is in `sources[]`; table still prints) |
| 3 | no data: no cache for `--cached`, no snapshot for `diff` |

## 6. JSON contract (schema 1)

Consumers depend on this section. Additive changes bump nothing; renames or removals bump
`schema`.

### 6.1 Envelope (`--json`, snapshot files, `last.json`)

```json
{
  "schema": 1,
  "generated_at": "2026-09-23T15:40:12+02:00",
  "host": "wsl-box",
  "pkgs_version": "0.1.0",
  "options": {"all_apt": false, "probe_versions": false},
  "sources": [ <Source>, ... ],
  "packages": [ <Package>, ... ]
}
```

`options` records the collection scope used for this run (additive field; absent in envelopes
written before this field existed, which `diff` treats as the CLI defaults). It exists so `diff`
can tell a scope change (`--all-apt`, `--probe-versions`) from an actual uninstallation (§5.5),
and so a consumer never has to guess what a cached inventory was collected with.

`$XDG_CACHE_HOME/pkgs/last.json` is **last-known-good**, not merely the latest run: a write
only happens when every source reported successfully (`error` null on every `Source`, §6.4). A
run with a failed adapter never replaces a complete cache with partial data; the failed run's
result is still returned to the caller and still an exit-2 table/JSON, it is simply not
persisted as the new "cached" baseline.

### 6.2 `Package`

```json
{
  "name": "glow",
  "version": "2.1.0",
  "source": "snap",
  "scope": "system",
  "path": "/snap/bin/glow",
  "bins": ["glow"],
  "installed_at": "2026-09-17T01:29:47+02:00",
  "installed_at_basis": "mtime:/snap/btop/current",
  "requested": true,
  "origin": "latest/stable",
  "commands": {
    "remove":  "sudo snap remove glow",
    "upgrade": "sudo snap refresh glow",
    "info":    "snap info glow"
  },
  "extra": {"rev": "1058", "publisher": "charmbracelet"}
}
```

| field | type | rule |
|---|---|---|
| `name` | string | manager's own package name |
| `version` | string or null | manager's version string, untouched; null when unknown |
| `source` | string | adapter id (§8) |
| `scope` | `"system"` or `"user"` | needs root to change, or not |
| `path` | string or null | primary executable if the adapter knows one, else install root |
| `bins` | string[] | executable names this package puts on PATH; may be empty |
| `installed_at` | ISO 8601 with offset, or null | |
| `installed_at_basis` | string | how it was derived: `mtime:<path>`, `manager` (the manager reported it), `unknown` |
| `requested` | bool | true when a human asked for it; false for dependencies, bases, runtimes, bundled tools |
| `origin` | string or null | channel, registry, remote or local path, adapter-specific |
| `commands` | object | keys `remove`, `upgrade`, `info`; each a shell string or absent |
| `extra` | object | adapter-specific, documented per adapter in §8 |

Ordering in the envelope is `(source, name)`, the *display* key. `(source, name)` is not
always unique: a Flatpak app can be installed twice (user and system, or two branches of the
same ref), two `loose` files can share a basename, and an apt package can be installed for two
architectures at once. Every row is a distinct **installed instance**, and identity for diff,
selection, and ownership everywhere is `(source, instance_id)`:

| source | `instance_id` |
|---|---|
| `flatpak` | `"<installation>/<ref>"` (`extra.installation` + `extra.ref`) |
| `loose` | `path` (the absolute file path) |
| `apt` | `"<name>:<arch>"` when `extra.arch` is set, else `name` |
| every other adapter | `name` |

`instance_id` is derived from fields every record already carries (§8), so old envelopes and
snapshots need no migration and no schema bump. Both TUIs and `pkgs.py` itself compute it the
same way (`instance_id()` / `Package.key` in the TUI) rather than storing it as a field.

### 6.3 Commands are strings, never executed

Every `commands.*` value is the exact line a human would type in an interactive shell on this
box. `sudo` is included where the manager needs it. Removal of loose files is
`rm -- '<path>'` with the path single-quoted. pkgs never runs these strings.

### 6.4 `Source`

```json
{
  "id": "snap",
  "label": "Snap",
  "available": true,
  "enabled": true,
  "count": 27,
  "duration_ms": 412,
  "error": null
}
```

`available` is false when the adapter's `requires` binary or directory is missing.
`error` is a one-line string when the adapter raised or timed out; `count` is then 0 and the
run exits 2.

### 6.5 `--jsonl` streaming

One JSON object per line, in completion order:

```
{"event":"start","schema":1,"generated_at":"…","sources":[{"id":"apt","label":"APT","available":true,"enabled":true}, …]}
{"event":"source","source":<Source>,"packages":[<Package>, …]}
{"event":"source","source":<Source>,"packages":[…]}
…
{"event":"end","exit":0}
```

The `start` event lets a consumer draw every source row immediately in a pending state.

## 7. Configuration

`$XDG_CONFIG_HOME/pkgs/config.toml` (default `~/.config/pkgs/config.toml`), optional.

```toml
[general]
disabled = ["flatpak"]                       # adapter ids to skip
loose_dirs = ["~/.local/bin", "/usr/local/bin", "~/bin"]   # default shown
adapter_timeout_s = 15

[sources.mise]                               # a user-defined declarative adapter
label   = "mise"
requires = "mise"                            # binary that must be on PATH
scope   = "user"
list    = "mise ls --json"
format  = "json"                             # "json" | "lines"
items   = "."                                # dotted path to the list/dict of items; "." = root
name    = "$key"                             # "$key" when items is a dict keyed by name, else a dotted path
version = "0.version"                        # dotted path inside each item; list index allowed
remove  = "mise uninstall {name}"
upgrade = "mise upgrade {name}"
info    = "mise ls {name}"

[sources.pipx-alt]
label   = "pipx"
requires = "pipx"
scope   = "user"
list    = "pipx list --short"
format  = "lines"
regex   = '^(?P<name>\S+)\s+(?P<version>\S+)$'   # named groups name, version; optional path
remove  = "pipx uninstall {name}"
upgrade = "pipx upgrade {name}"
```

Declarative sources get `installed_at = null`, `installed_at_basis = "unknown"`,
`requested = true`, `bins = []`, `path` from the regex `path` group if present. A
`[sources.<id>]` whose `id` matches a built-in replaces the built-in. Config errors print
the offending key and exit 1 before any adapter runs.

## 8. Built-in adapters

Every adapter is a class with:

```python
class Adapter(Protocol):
    id: str            # "snap"
    label: str         # "Snap"
    scope: str         # "system" | "user"
    def available(self) -> bool: ...
    def collect(self) -> Collected: ...        # does the I/O, returns raw text/paths
    def parse(self, raw: Collected) -> list[Package]: ...   # pure
```

`collect` does subprocess calls and filesystem reads. `parse` is pure and takes only what
`collect` returned, so tests feed it fixture text captured from the real box. Adapters run in
a `ThreadPoolExecutor`, each bounded by `adapter_timeout_s`.

### 8.1 `apt` (system)

- available: `/var/lib/dpkg/status` exists.
- collect: `apt-mark showmanual` (set M); `dpkg-query -W -f='${Package}\t${Version}\t${Architecture}\t${db:Status-Status}\n'`; for each `(package, arch)`, the `.list` file under `/var/lib/dpkg/info/` (`<pkg>.list`, falling back to `<pkg>:<arch>.list`), keyed by `<name>:<arch>` so simultaneous architectures of one package do not collide: its mtime and its lines.
- parse: status must be `installed`. `requested = name in M`. Without `--all-apt`, only requested packages are emitted. `bins` = basenames of `.list` lines whose parent directory is one of `/usr/bin`, `/bin`, `/usr/sbin`, `/sbin`, `/usr/local/bin`, `/usr/games`. `path` = first such line. `installed_at` = `.list` mtime (this is last install/upgrade time; documented in `installed_at_basis`). `origin` = null (apt policy lookups are too slow for 351 packages). `extra = {"arch": …, "bin_paths": […]}` — `bin_paths` is the exact list of files this package installs into a bin dir, used as ownership evidence by `loose` (§8.11) instead of a basename search.
- commands: `sudo apt remove NAME`, `sudo apt install --only-upgrade NAME`, `apt show NAME`.
- instance identity: `"<name>:<arch>"` when two architectures of a package are installed at once (§6.2).

### 8.2 `snap` (system)

- available: `snap` on PATH and `/snap/bin` exists.
- collect: `snap list --color=never --unicode=never`; `os.lstat` of `/snap/<name>/current` for each; listing of `/snap/bin`.
- parse: header-driven fixed-width parsing (column starts taken from the header line, so publisher names with spaces do not break it). `requested = "base" not in notes and name not in {"core", "core18", "core20", "core22", "core24", "snapd", "bare"}` and `name` does not match `^gtk-common-themes|^gnome-\d+-\d+$|^kf\d-`. `bins` = entries of `/snap/bin` equal to `name` or starting `name.`. `origin` = Tracking column. `extra = {"rev", "publisher", "notes"}`. `installed_at` = `current` symlink mtime, basis `mtime:/snap/<name>/current` (refresh time, not first install; say so in `--help`).
- commands: `sudo snap remove NAME`, `sudo snap refresh NAME`, `snap info NAME`.

### 8.3 `flatpak` (system or user per row)

- available: `flatpak` on PATH.
- collect: `flatpak list --columns=application,version,origin,installation,ref`; `flatpak list --app --columns=application` (set A); mtime of `<root>/app/<id>/current` or `<root>/runtime/<id>/current` where root is `/var/lib/flatpak` or `~/.local/share/flatpak`; exports listed **per installation** (`<root>/exports/bin` for each of `user` and `system` separately, never merged).
- parse: dedupe on `(application, installation, ref)` — every branch is its own row (§6.2); a `23.08` and a `23.08-extra` branch of the same runtime are two distinct installed instances, not one. `requested = application in A`. `scope` = `"system"` if installation is `system` else `"user"`. `bins = [application]` only when a launcher `<root>/exports/bin/<application>` exists **in that row's own installation** — an export recorded under `user` must never grant `bins` to a `system` row for the same app. `origin` = origin column. `extra = {"ref", "installation"}`.
- commands: target this row's exact installed instance, never the bare application name, so a user+system pair or a branch choice cannot collide: `flatpak uninstall <inst-flag> REF`, `flatpak update <inst-flag> REF`, `flatpak info <inst-flag> REF`, where `<inst-flag>` is `--user`, `--system`, or `--installation=<name>` for a named additional installation, and `REF` is the full `extra.ref` (e.g. `com.vscodium.codium/x86_64/stable`). Prefix `sudo` when scope is system and `flatpak` reports the system installation is not user-writable (check: `os.access("/var/lib/flatpak", os.W_OK)`).
- instance identity: `"<installation>/<ref>"` (§6.2).

### 8.4 `brew` (user)

- available: `brew` on PATH.
- collect: `brew info --json=v2 --installed`; `brew --prefix` (once).
- parse: formulae and casks. `version = installed[0].version`, `requested = installed[0].installed_on_request`, `installed_at = installed[0].time` (epoch, basis `manager`). `bins` = names under `<prefix>/bin` whose realpath is under `<prefix>/Cellar/<name>/`. `path` = first bin. `origin = tap`. `extra = {"tap", "linked": bool}`.
- commands: `brew uninstall NAME`, `brew upgrade NAME`, `brew info NAME`.

### 8.5 `cargo` (user)

- available: `$CARGO_HOME/.crates2.json` exists (`CARGO_HOME` default `~/.cargo`).
- collect: the JSON file; `os.stat` of `$CARGO_HOME/bin/<bin>` for each listed bin.
- parse: key `"<name> <ver> (<source>)"` split with a regex `^(\S+) (\S+) \((.+)\)$`. `origin`: `crates.io` for the crates.io index URL, otherwise the source string with its `path+`/`git+` prefix kept. `bins` from value. `path` = `$CARGO_HOME/bin/<bins[0]>`. `installed_at` = newest bin mtime. `extra = {"profile", "target", "features"}`.
- commands: `cargo uninstall NAME`; upgrade `cargo install NAME` for crates.io, `cargo install --path <p>` for path sources, `cargo install --git <url> NAME` for git; `cargo info NAME` only for crates.io.

### 8.6 `uv` (user)

- available: `uv` on PATH.
- collect: `uv tool list`; `uv tool dir`; every `<dir>/<name>/uv-receipt.toml` text and mtime.
- parse: version from the `name vX` line; entrypoints from the receipt (`install-path` values), `bins` = their basenames, `path` = first. `installed_at` = receipt mtime. `origin` = the `python` value from the receipt (e.g. `python3.12`), because that is what a user needs to know when a tool breaks on a new interpreter. `extra = {"python", "requirements": [names]}`.
- commands: `uv tool uninstall NAME`, `uv tool upgrade NAME`, `uv tool list` (info).

### 8.7 `npm` (user) and 8.8 `pnpm` (user)

- available: `npm` / `pnpm` on PATH.
- collect: `npm ls -g --depth=0 --json` and `npm root -g`; for pnpm `pnpm ls -g --depth=0 --json` and `pnpm root -g`. Then `<root>/<pkg>/package.json` mtime and its `bin` field.
- parse: `requested = name not in {"npm", "corepack"}` (bundled with node). `bins` = keys of `package.json` `bin` (or `[name]` when `bin` is a string). `path = <root>/<pkg>`. `origin = "npm"`. `extra = {"root"}`. pnpm output is a list of `{path, dependencies}` objects; missing `dependencies` means zero packages, not an error.
- commands: `npm rm -g NAME`, `npm i -g NAME@latest`, `npm view NAME`; pnpm: `pnpm rm -g NAME`, `pnpm add -g NAME@latest`, `pnpm view NAME`.

### 8.9 `go` (user)

- available: `go` on PATH.
- collect: `go env GOPATH`; for each regular file in `<GOPATH>/bin`, `go version -m <file>` output and mtime.
- parse: `mod <module> <version>` line gives `origin = module`, `version`; `path` line gives the package path. `bins = [basename]`. `extra = {"module", "package"}`.
- commands: remove `rm -- '<path>'`; upgrade `go install <package>@latest`; info `go version -m '<path>'`.

### 8.10 `webi` (user)

- available: `~/.local/opt` exists.
- collect: directory entries of `~/.local/opt`; for every symlink in `loose_dirs`, its raw target (`readlink`) and its fully resolved target (`os.path.realpath`, which also resolves an intermediate directory symlink such as an unversioned `opt/tool` alias, not just a chain of file symlinks).
- parse: entries matching `^(?P<name>.+)-v(?P<version>\d[^/]*)$` are versioned installs. Group by `name`; the *active* version is the one some `loose_dirs` symlink *resolves into via its full chain*, not merely its first hop — a launcher through `opt/tool/bin/tool` where `opt/tool -> tool-v1.0` must attribute to `tool-v1.0`; if none does, the highest version string wins and `extra.active = false`. One `Package` per name; `extra = {"versions": [all], "active": bool, "dir": "<name>-v<ver>"}`. `bins` = the symlink basenames resolving into that dir. `installed_at` = mtime of the bin symlink (`lstat`), else the dir. `origin = "webi"`.
- commands: remove `rm -- '<bin symlink>' && rm -rf -- '~/.local/opt/<name>-v<ver>'`; upgrade `webi <name>`; info `ls -la '~/.local/opt/<name>-v<ver>'`. Bare toolchain dirs (`node`, `go`, `bun` without `-v`) are ignored; their versioned siblings cover them.

### 8.11 `loose` (user or system by directory)

Runs last, after every other adapter has reported, and receives the set of paths already
claimed. Each adapter contributes its own **exact exposed paths** via `exposed_paths(pkg)`
(default: the primary `path` plus each `bins[]` entry resolved beside it in the same install
prefix; `apt` overrides this with its `.list`-derived `bin_paths`; a node-global adapter
overrides it with `<prefix>/bin/<bin>`). A basename found in one `loose_dirs` directory is
never treated as evidence that a same-named binary in a *different* directory belongs to the
same package — an apt `/usr/bin/tool` must not suppress an unrelated `~/.local/bin/tool`.

- collect: entries of each `loose_dirs` directory (`os.scandir`, `lstat`, `readlink`, and the
  fully resolved target via `os.path.realpath`).
- parse: skip directories, skip claimed paths. One `Package` per remaining entry. `name = basename`, `version = null` unless `--probe-versions` succeeded, `bins = [basename]`, `path` = the entry. `installed_at` = `lstat` mtime. `scope` = `"system"` for `/usr/local/bin`, else `"user"`. `origin` = the fully resolved target when the entry is a symlink (this is what makes a multi-hop launcher such as `~/.local/bin/claude -> ~/.local/share/claude/versions/2.1.280` legible even through an intermediate alias), else null. `extra = {"kind": "elf"|"script"|"windows-pe"|"symlink"|"other", "target": <raw readlink>, "resolved": <realpath or null>}` where kind is decided from the first bytes (`\x7fELF`, `#!`, `MZ`).
- instance identity: `path`, the absolute file path (§6.2) — two loose files that happen to
  share a basename are distinct installed instances.
- commands: remove `rm -- '<path>'`; info `file '<path>'`; no upgrade.

Path-prefix attribution used by `which` when nothing claims a binary: `/snap/bin` → snap;
`/usr/bin`, `/bin`, `/usr/sbin`, `/sbin` → apt via `dpkg -S <realpath>` (one call, only in
`which`); `/home/linuxbrew/.linuxbrew` → brew; `$CARGO_HOME/bin` → cargo; `~/.local/share/uv/tools`
→ uv; `~/.local/opt` → webi; `<npm root -g>` → npm; `<GOPATH>/bin` → go; `/var/lib/flatpak/exports/bin`
→ flatpak; otherwise `loose`.

### 8.12 `pipx` (user)

Present for completeness; unavailable on this box. `pipx list --json`: `venvs.<name>.metadata.main_package.package_version`, `.apps`. Commands `pipx uninstall`, `pipx upgrade`, `pipx list --include-injected`.

## 9. Performance

- Full run, warm cache, on this box: under 2 s wall. Adapters run concurrently; apt reads
  1670 small files and must stay under 400 ms (no subprocess per package).
- `--cached` and `--jsonl start` event: under 100 ms.
- Per-adapter timeout `adapter_timeout_s` (default 15); a timed-out adapter is reported as an
  error, the rest of the run completes.

## 10. Failure behaviour

- Missing manager: `available = false`, zero rows, no error, exit 0.
- Manager present but its command fails (non-zero exit, unparseable output): `error` set to
  the first line of stderr or the parse exception, other adapters unaffected, exit 2.
- Unreadable `.list` or `package.json`: that package still appears, with `installed_at = null`,
  `installed_at_basis = "unknown"`.
- `last.json` or a snapshot with a `schema` other than 1: refused with a message, exit 3.
- Config parse error: exit 1 before any adapter runs.
- Not a terminal (`stdout` is a pipe) and no `--json`: same table, no colour, no width
  truncation.

## 11. Testing strategy

- `tests/` are PEP 723 scripts with `dependencies = ["pytest"]`, run as `./tests/test_x.py`
  or `uv run --script tests/test_x.py`.
- Fixtures under `tests/fixtures/<adapter>/` are verbatim captures from this box (redact
  nothing; it is a personal tool). Each adapter's `parse` gets: the real capture, an empty
  capture, and one malformed capture.
- `which`, `recent`, `diff` are tested on synthetic envelopes.
- One `--smoke` flag on `pkgs.py` itself runs every available adapter and asserts each
  returns without error, for use after installing a new manager.
- No test executes a package manager. `collect` is exercised only by `--smoke`.

## 12. Repository layout

```
~/dev/personal/pkgs/
  SPEC-pkgs.md            this file
  SPEC-tui.md             shared TUI spec
  pkgs/
    PLAN.md               implementation plan
    pkgs.py               the tool (PEP 723, stdlib only)
    tests/
      test_adapters.py
      test_cli.py
      test_snapshots.py
      fixtures/<adapter>/…
  tui-python/             see SPEC-tui.md
  tui-rust/               see SPEC-tui.md
```

## 13. Open decisions, settled here

- **Single file, not a package.** Both TUIs consume JSON over a pipe, so importability does
  not matter; a single PEP 723 file is what the standing Python rule asks for, and it matches
  the sibling project `cc-picker`.
- **apt shows requested packages only by default.** 351 rows is already the dominant source;
  1670 would bury everything else.
- **Snap and apt times are refresh times.** Neither manager records first-install time in a
  place cheaper than parsing `/var/log/dpkg.log*` or `snap changes`. The field says which
  basis it used; `recent` therefore also surfaces upgrades, which is acceptable and stated in
  `--help`.
- **Loose versions are opt-in.** Executing 56 unknown binaries by default is wrong.
- **No colour in pkgs.** The TUIs own presentation. pkgs prints plain aligned text.
