# pkgs — specification

**Status:** approved design, 23 September 2026.
**Implementation plan:** `pkgs/PLAN.md`.
**Consumers:** `SPEC-tui.md` (the Rust TUI). It speaks to pkgs only by running it
and reading its JSON (§6). They never read pkgs's files (`last.json`, the run store, snapshots)
directly (§13).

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

Nothing notices, either, when the same program has been installed twice by different routes.
PATH then runs one copy and hides the other, and an upgrade through the hidden route silently
changes nothing. On 24 September 2026 the box held three such commands, each with a standalone
binary in `~/.local/bin` (first on PATH, `.bashrc` line 152) hiding a manager's copy:

| command | copy that runs | copy it hides |
|---|---|---|
| `stack` | `~/.local/bin/stack` 2.15.1 | apt `haskell-stack` 2.9.3.1 at `/usr/bin/stack` |
| `fzf` | `~/.local/bin/fzf` 0.71.0 | brew `fzf` 0.74.4, installed as a dependency of `forgit`, which calls `fzf` by name and so runs the 0.71.0 copy |
| `zoxide` | `~/.local/bin/zoxide` 0.9.8 | cargo `zoxide` 0.9.9; `cargo install` upgraded a copy the shell never runs |

UniGetUI does this on Windows. pkgs does the inventory half on Linux; the TUI in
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
5. Machine-readable output (`--json`, `--jsonl`) stable enough for an independent TUI to
   build on.
6. New sources can be added by the user in a TOML file without touching code.
7. `pkgs duplicates` answers "what have I installed more than once, and which copy runs": every
   command that more than one installed copy puts on the box, with the copy PATH selects
   marked and every other copy marked shadowed or off PATH (§5.8, §6.6). pkgs reports; it never
   decides which copy should stay.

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

Single executable `pkgs`. One PEP 723 script, stdlib only, `requires-python = ">=3.14"`
(`tomllib` needs 3.11; coloured `--help` needs argparse's colour support, new in 3.14; uv
fetches 3.14 if the machine lacks it). Installed by symlinking `~/dev/personal/pkgs/pkgs/pkgs.py` to
`~/.local/bin/pkgs`; it then appears in its own `loose` listing pointing at the dev tree,
which is correct.

**Default entry is the TUI.** `pkgs` execs the pkgs-tui browser; pkgs's exit code is the
TUI's. The TUI owns the front slot: a first word that is not the name of an implemented
subcommand (`list`, `which`, `recent`, `sources`, `snapshot`, `diff`, `cmd`), not one of
`--json`/`--jsonl`/`--config`/`--smoke`/`-h`/`--version`, and not part of a leading
`--config`/`--smoke`, is forwarded to the TUI as its command line — `pkgs ekph` filters,
`pkgs --view recent` selects a view, `pkgs --source snap` starts with only snap checked
(the TUI's `--source`, not list's). A typo'd word therefore launches the TUI filtered by
itself; with no external consumers, the bare-word protection of review R18 is released
(30 November 2026, in place of the default `list` subcommand). The subcommands are the
plumbing: `--json` (one document) and `--jsonl` (streaming, `list` only) are its formats,
and the table survives as `pkgs list` with the format flags withheld, for scripts. list's
own flags need the word: bare `pkgs --cached` is a TUI usage error (exit 1), not
`pkgs list --cached`. A subcommand's arguments are argparse-validated as before.

```
pkgs [list] [QUERY…] [--source S[,S…]] [--all-apt] [--sort name|installed|source|version]
                     [--wide] [--json | --jsonl] [--cached] [--probe-versions]
pkgs which BIN…           [--json]
pkgs recent [--since DUR] [--source S] [--json]         DUR: 90m, 24h, 7d, 3w (default 7d)
pkgs sources              [--json]
pkgs snapshot [--label L] [--cached | --run ID] [--json]
pkgs diff [--since DUR|DATE|LABEL|ID] [--cached | --run ID] [--json]
pkgs cmd (remove|upgrade|info) NAME [--source S]
pkgs duplicates [QUERY…] [--source S[,S…]] [--wide] [--json] [--cached] [--probe-versions]
pkgs --version | --help
```

**`--tui` hand-off.** `pkgs --tui [TUI-ARGS…]` is the default hand-off made explicit, and
the only spelling that takes arguments ahead of the TUI's own words (plain `pkgs WORD`
forwards WORD as the TUI's, so `pkgs --tui WORD` is a synonym). pkgs execs `pkgs-tui`
found on PATH, in place: the TUI's exit code is pkgs's. pkgs prepends itself as
`--pkgs-bin`, so the TUI drives the pkgs that launched it rather than whichever copy sits
on PATH; a later `--pkgs-bin` in TUI-ARGS still wins. `--tui` is a front-slot word only —
`pkgs list --tui` is a usage error — and pkgs globals before it (`--config`, `--smoke`)
are not read. The hand-off changes no contract: the TUI consumes the same plumbing as any
other consumer and behaves identically however it was started.

### 5.1 `list`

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
`list --cached --json` is the only supported way for a consumer to read the cache, and it
returns the stored envelope's own `generated_at`, `host`, `run_id`, `options`, `sources`
and `duplicates`, never values from the current process (review R13). A TUI's "cached 2h ago"
badge depends on it. Packages pass through the §6.2 `instance_id` fill-in, and `QUERY`,
`--source` and `--sort` filter only `packages`.

In table mode (not `--json`/`--jsonl`), when the data has one or more duplicate groups (§6.6),
pkgs prints one extra line to stderr after the table: `pkgs: N commands are installed more
than once; see pkgs duplicates`. It is a pointer, not an error, and does not change the exit
code.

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

When `BIN` is a duplicate command (§6.6), the text output lists every other copy after the
match, one line each: `also installed (<state>): <source> <name> <version>  <path>`. With
`--json` the result gains `"duplicates": <DuplicateGroup>` for that command (absent when `BIN`
is not a duplicate). `which` and `duplicates` share one resolution, so they can never disagree
on which copy runs.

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

**What they act on.** By default both run a fresh inventory. `--cached` uses `last.json`,
and `--run ID` uses the run store entry for that run (§6.1). Neither collects anything. This
is how a consumer diffs or snapshots the data it is showing instead of a newer observation
it has not seen: a TUI showing the stream of run `ID` passes `--run ID`, and one still
showing the cache passes `--cached`. A snapshot made this way is stamped with the envelope's
`generated_at`, not the time it was written, so its timestamp dates the observation it holds
and baseline selection by time stays correct. A snapshot never overwrites an existing file.
An unknown or pruned run id exits 3 (`pkgs: run ID is no longer in the run store`).

`diff` picks a baseline: the newest snapshot whose timestamp is `<= now - DUR` (or `<= DATE`),
or the snapshot with that `LABEL`/`ID`; with no `--since`, the newest snapshot. It then
obtains the current side (fresh, `--cached` or `--run ID`) and compares only the sources that were **successfully observed on both
sides** — a source that is disabled, unavailable, errored, or altogether missing from either
snapshot is excluded from `ADDED`/`REMOVED`/`CHANGED` and listed instead under `NOT COMPARED`
(`unobserved` in the JSON below). A source that cannot be observed must never be translated into
uninstallations, and a source that only just recovered must never be translated into mass
installations. A differing collection scope between the two snapshots (`--all-apt`,
`--probe-versions`) is reported separately (`scope_changed`) and excludes only the affected
source's comparison, rather than being read as a wave of removals. `CHANGED` means the version
string differs, keyed on `(source, instance_id)` (§6.2). Exit 3 when no snapshot qualifies,
with a message naming the oldest snapshot that does exist.

JSON shapes (consumed by the TUI):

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

`added`/`removed` are sorted by `(source, instance_id)` (§6.2); `changed` by the `after` key. `before` and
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
| 3 | no data: no cache for `--cached`, no snapshot for `diff`, an unknown or pruned `--run` id, a cache with no `duplicates` object for `duplicates --cached` |

A duplicate command is information, not a failure: finding duplicates never changes the exit
code.

### 5.8 `duplicates`

Runs a full inventory (or reads the cache with `--cached`) and prints every duplicate group
from §6.6, one row per copy, grouped by command:

```
COMMAND  STATE     SOURCE  VERSION    PATH
fzf      runs      loose   –          ~/.local/bin/fzf
         shadowed  brew    0.74.4     /home/linuxbrew/.linuxbrew/bin/fzf
stack    runs      loose   –          ~/.local/bin/stack
         shadowed  apt     2.9.3.1-1  /usr/bin/stack
zoxide   runs      loose   –          ~/.local/bin/zoxide
         shadowed  cargo   0.9.9      ~/.cargo/bin/zoxide
```

- Groups are sorted by command; within a group the copy that runs comes first, then shadowed
  copies in PATH order, then off-PATH copies by path.
- `SOURCE` is `–` for a copy no adapter knows about (§6.6). `VERSION` is `–` when unknown,
  which is the normal case for a `loose` copy (§13).
- `QUERY` words are case-insensitive substrings matched against the command name; all must
  match. `--source S` keeps every group that has at least one copy from `S`, and keeps the
  whole group, so it still shows what hides or is hidden by that copy. `--wide` and width
  handling are as for `list`.
- The text output ends with one line naming the number of PATH entries the resolution used;
  `--json` prints the §6.6 `Duplicates` object itself, including the full `path` list.
- `--probe-versions` runs `<path> --version` (2 s timeout per file) only for `loose` copies that
  belong to a group, and fills their `version`; `list --probe-versions` keeps its broader
  meaning. It is opt-in for the same reason as §13's loose versions: it executes foreign code.
- `--cached` prints the `duplicates` object stored in `last.json`, computed against the PATH of
  the run that wrote it; its `path` list says which PATH that was. A cache written before this
  object existed has none: exit 3 with `pkgs: cache has no duplicate data; run pkgs duplicates
  without --cached`.
- No duplicates: prints `no command is installed more than once` and exits 0.
- Acting on a copy uses that copy's own package record: every inventoried copy carries its
  `source` and `instance_id` (§6.6), which identify exactly one row and so exactly one set of
  `commands` (§6.2). pkgs never suggests which copy to remove.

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
  "run_id": "20260923T154012-3f9a1c2e",
  "options": {"all_apt": false, "probe_versions": false},
  "sources": [ <Source>, ... ],
  "packages": [ <Package>, ... ],
  "duplicates": <Duplicates>
}
```

`run_id` names the collection run that produced the envelope: `<YYYYMMDDTHHMMSS>-<8 hex>`,
the local start time plus a random suffix, so two runs in the same second differ. It is
additive, absent in older envelopes, and carried unchanged into the cache and into any
snapshot made from the run.

**Run store.** Every collection run, complete or not, writes its envelope atomically to
`$XDG_CACHE_HOME/pkgs/runs/<run_id>.json`. pkgs keeps the ten most recent and prunes older
ones on write. This is separate from `last.json`, which is written only by complete runs. A
run store entry is the exact observation, source errors included, which is what a consumer
needs to diff or snapshot the data it is showing (§5.5). A consumer never reads either file
directly; it asks pkgs (§13).

`duplicates` (§6.6) is additive: absent in envelopes written before it existed. A consumer
treats absence as "not computed", never as "no duplicates". In `--json` output of `list` and
`recent`, `duplicates` always describes the whole run, not the filtered rows.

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
  "extra": {"rev": "1058", "publisher": "charmbracelet"},
  "instance_id": "glow"
}
```

| field | type | rule |
|---|---|---|
| `instance_id` | string | identity of this installed instance within its source; see below. Always present in anything pkgs emits. |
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

pkgs computes `instance_id` and emits it in every record. That computation happens only in
pkgs. A consumer reads the field and never derives it: the per-source rules above are adapter
knowledge, which `SPEC-tui.md` §2 keeps out of the TUI; a rule copied into a TUI drifts.
The field is appended at the end of the record, an additive change.

Envelopes written before the field existed (an old `last.json`, an old snapshot) lack it.
Every value it depends on is already in the record, so pkgs fills `instance_id` in when it
reads such an envelope, before using it (`diff`) or re-emitting it (`--cached`). No stored
file needs migrating, and no consumer ever sees a record without the field.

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
{"event":"start","schema":1,"generated_at":"…","run_id":"20260923T154012-3f9a1c2e","options":{…},"sources":[{"id":"apt","label":"APT","available":true,"enabled":true}, …]}
{"event":"source","source":<Source>,"packages":[<Package>, …]}
{"event":"source","source":<Source>,"packages":[…]}
…
{"event":"end","exit":0,"duplicates":<Duplicates>}
```

The `start` event lets a consumer draw every source row immediately in a pending state. Its
`run_id` names the run store entry (§6.1) the run writes before emitting `end`. From `end`
onward, `pkgs diff --run ID` and `pkgs snapshot --run ID` act on exactly the data the stream
delivered.

`duplicates` rides on `end` because it can only be computed once every source, `loose`
included, has reported. It is an added key on an existing event, not a new event kind, so a
consumer that predates it ignores it and is unaffected.

### 6.6 `Duplicates`

A **duplicate command** is a command name that two or more distinct installed copies put on
the box. The object records, for each such command, which copy PATH selects and what happens
to every other copy.

```json
{
  "path": ["/home/wsl/.local/bin", "/home/wsl/.opencode/bin", "/home/wsl/.cargo/bin", "…"],
  "complete": true,
  "groups": [
    {
      "command": "zoxide",
      "runs": "/home/wsl/.local/bin/zoxide",
      "copies": [
        {"path": "/home/wsl/.local/bin/zoxide", "also_via": [], "state": "runs", "path_index": 0,
         "source": "loose", "instance_id": "/home/wsl/.local/bin/zoxide", "name": "zoxide", "version": null},
        {"path": "/home/wsl/.cargo/bin/zoxide", "also_via": [], "state": "shadowed", "path_index": 2,
         "source": "cargo", "instance_id": "zoxide", "name": "zoxide", "version": "0.9.9"}
      ]
    }
  ]
}
```

| field | rule |
|---|---|
| `path` | the PATH this pkgs process resolved against: its own `PATH` environment variable at run start, split on `:`, empty entries dropped, each entry normalised (`os.path.normpath`, so `~/.local/bin/` and `~/.local/bin` are one entry), later repeats of an entry dropped. Order kept. |
| `complete` | false when any enabled, available source reported an `error` (§6.4). Its copies are missing, so a duplicate may be undetected, or a copy it owns may appear with `source: null`. |
| `groups[].command` | the command name, i.e. the basename a shell looks up |
| `groups[].runs` | the path PATH selects for `command`, or null when no copy is in a PATH directory |
| `copies[].path` | the copy's path; for a merged copy (below), the member path with the lowest `path_index`, i.e. the one PATH reaches |
| `copies[].also_via` | other paths that reach the same program (same `realpath`), e.g. a `/bin` twin of a `/usr/bin` file, or a hand-made symlink to a manager's binary |
| `copies[].state` | `runs`: the copy PATH selects (at most one per group). `shadowed`: in a PATH directory that comes after the one holding the copy that runs. `off-path`: in no PATH directory at all. |
| `copies[].path_index` | index into `path` of the first entry holding this copy, or null for `off-path` |
| `copies[].source`, `instance_id`, `name`, `version` | the owning package (§6.2), identifying exactly one row; all four null when no adapter owns the copy |

Computation (in pkgs, after every adapter has reported; the TUI never computes it,
`SPEC-tui.md` §2):

1. **Candidates.** For every command name, the candidates are the exposed paths
   (`exposed_paths`, §8.11) of every observed package whose basename is that name and which
   exist and are executable, plus the file PATH lookup selects for that name if no candidate
   already is that file. The second rule catches a copy no adapter knows about, for example a
   binary in a PATH directory that is not in `loose_dirs`.
2. **Same program, one copy.** Candidates with the same `realpath` are one copy, not a
   duplicate: `/bin/x` and `/usr/bin/x` under a merged `/usr`, or `~/.local/bin/x ->
   ~/.cargo/bin/x`. When one member belongs to a non-`loose` package and another is a `loose`
   row, the copy is attributed to the non-`loose` package; the `loose` symlink is only a launcher
   for it and is listed in `also_via`.
3. **Grouping.** A command is a duplicate when it has two or more distinct copies after step 2.
   Commands with one copy produce no group.
4. **Resolution.** PATH lookup is done once for all names by scanning each `path` directory
   once, in order, and recording the first executable file (or symlink to one) for each name.
   Measured on 24 September 2026 with 51 PATH entries: the inventory exposes 1 037 names
   (2 535 with `--all-apt`); per-name `shutil.which` took 89 ms (202 ms), one scan of the PATH
   directories 23 ms warm and 90 ms cold, whatever the name count. The copy whose `realpath`
   equals the looked-up file's `realpath` is `runs`; the rest are `shadowed` or `off-path` by
   `path_index`.
5. **Ordering.** `groups` sorted by `command`. `copies`: `runs` first, then `shadowed` by
   `path_index`, then `off-path` by `path`.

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
- `--cached` and `--jsonl start` event: under 100 ms. Measured 24 September 2026:
  `list --cached --json` over a 506-package cache, 80 ms wall including interpreter start.
- Duplicate detection (§6.6) adds under 100 ms to a full run: one scan of the PATH directories
  plus one `realpath` per candidate.
- Per-adapter timeout `adapter_timeout_s` (default 15); a timed-out adapter is reported as an
  error, the rest of the run completes.

## 10. Failure behaviour

- Missing manager: `available = false`, zero rows, no error, exit 0.
- Manager present but its command fails (non-zero exit, unparseable output): `error` set to
  the first line of stderr or the parse exception, other adapters unaffected, exit 2.
- Unreadable `.list` or `package.json`: that package still appears, with `installed_at = null`,
  `installed_at_basis = "unknown"`.
- `last.json` or a snapshot with a `schema` other than 1: refused with a message, exit 3.
- Duplicate detection with a failed source: computed over the sources that did report, with
  `duplicates.complete = false` (§6.6). An unreadable PATH directory is skipped; it stays in
  `path` so indices keep matching the PATH the process saw.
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
- Duplicate detection is tested on synthetic inventories in temporary directories, with an
  injected PATH: a standalone binary hiding a manager's copy, an off-PATH copy, a copy no
  adapter owns, a `/bin`–`/usr/bin` twin and a hand-made symlink both merging into one copy,
  a PATH with repeated and trailing-slash entries, a failed source (`complete: false`), and
  `which` and `duplicates` agreeing on the same input.
- One `--smoke` flag on `pkgs.py` itself runs every available adapter and asserts each
  returns without error, for use after installing a new manager.
- No test executes a package manager. `collect` is exercised only by `--smoke`.

## 12. Repository layout

```
~/dev/personal/pkgs/
  SPEC-pkgs.md            this file
  SPEC-tui.md             the TUI spec
  pkgs/
    PLAN.md               implementation plan
    pkgs.py               the tool (PEP 723, stdlib only)
    tests/
      test_adapters.py
      test_cli.py
      test_snapshots.py
      fixtures/<adapter>/…
  tui-fixtures/           fake pkgs + captures, shared by pkgs's and the TUI's plans
  tui-rust/               see SPEC-tui.md
```

## 13. Open decisions, settled here

- **Single file, not a package.** The TUI consumes JSON over a pipe, so importability does
  not matter; a single PEP 723 file is what the standing Python rule asks for.
- **apt shows requested packages only by default.** 351 rows is already the dominant source;
  1670 would bury everything else.
- **Snap and apt times are refresh times.** Neither manager records first-install time in a
  place cheaper than parsing `/var/log/dpkg.log*` or `snap changes`. The field says which
  basis it used; `recent` therefore also surfaces upgrades, which is acceptable and stated in
  `--help`.
- **Loose versions are opt-in.** Executing 56 unknown binaries by default is wrong.
  `duplicates --probe-versions` narrows the opt-in to the handful of loose copies in duplicate
  groups, where comparing versions matters most (0.9.8 running, 0.9.9 hidden).
- **No colour in pkgs.** The TUI owns presentation. pkgs prints plain aligned text.
- **Duplicates are reported, never resolved.** pkgs does not say which copy should stay. The
  newer copy is not necessarily the wanted one; the older one may be deliberate. pkgs states
  which copy runs and which are hidden, and each copy keeps its own removal command.
- **PATH is pkgs's own, and recorded.** Which copy runs depends on the PATH of the process
  asking. A shell that skipped `.bashrc`, a desktop launcher, or `sudo` may resolve
  differently. pkgs resolves against its own environment and records that PATH in
  `duplicates.path`, so the answer can be checked rather than trusted. A TUI launches pkgs as
  a child process, so it gets the terminal's PATH.
- **pkgs owns its files; consumers ask.** `last.json`, the run store and snapshots are pkgs's
  private storage. A consumer that parses them directly takes on pkgs's path rules, format and
  validation, and breaks when any of them change. The Python TUI once read `last.json` itself
  and could crash on a malformed cache (review R10). Consumers therefore read the cache with
  `list --cached --json` and act on a specific observation with `--run ID`, and pkgs remains
  the only code that knows where anything lives. Deriving `instance_id` is kept in pkgs for the
  same reason (§6.2).
- **One program reached by two paths is not a duplicate.** Copies are distinguished by
  `realpath`. A merged-`/usr` twin or a hand-made symlink to a manager's binary is one install
  reached two ways; flagging it would bury the real cases.
