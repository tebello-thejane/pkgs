# pkgs-tui — specification (shared by the Python and Rust implementations)

**Status:** approved design, 23 September 2026.
**Depends on:** `SPEC-pkgs.md` §6 (JSON contract, schema 1). The TUI never parses a package
manager itself, and never reads a pkgs file (`last.json`, the run store, snapshots). Everything
it shows comes from running pkgs: `pkgs list --cached --json`, `pkgs list --jsonl`, and
`pkgs diff`/`pkgs snapshot` with `--json` (§4). It always names the subcommand, never relying
on pkgs's default of `list`.
**Implementation plans:** `tui-python/PLAN.md` (Textual), `tui-rust/PLAN.md` (ratatui).

The two implementations must provide the same features, the same key bindings, the same
views and the same behaviour in every situation this document names. They need not look
pixel-identical. Where one framework makes a thing awkward, the plan for that framework
says how it satisfies the requirement, not whether.

## 1. Purpose

A full-screen browser over the pkgs inventory for one person on one WSL box: find a
program by name, see where it came from and when, see what is new, and get the right
removal or upgrade command onto the clipboard without retyping a manager's syntax. It is
the UniGetUI half of the pkgs project.

## 2. Non-goals

- **Runs no package-manager command, ever.** The action keys copy text to the clipboard.
  There is no confirm-and-run mode; that decision was taken on 23 September 2026 and is
  not a TUI option.
- Does not edit `~/.config/pkgs/config.toml`.
- Does not check for updates or show "outdated".
- Does not implement any adapter, heuristic or path attribution; if the TUI wants a fact
  that pkgs does not emit, the fix is in pkgs. That includes identity: the TUI reads each
  record's `instance_id` and never derives it from `source`, `path` or `extra`.
- Does not read pkgs's files. Where the cache lives, its format and its validation belong to
  pkgs (SPEC-pkgs §13).
- Not a general process/system monitor. One data source.

## 3. Naming and installation

Both implementations build a binary called `pkgs-tui`. Each plan installs its own under a
distinct name so both can coexist during evaluation:

| implementation | executable | installed as |
|---|---|---|
| Python / Textual | `tui-python/pkgs-tui.py` | `~/.local/bin/pkgs-tui-py` (symlink) |
| Rust / ratatui | `tui-rust/target/release/pkgs-tui` | `~/.local/bin/pkgs-tui-rs` (symlink) |

`~/.local/bin/pkgs-tui` is a third symlink the user points at whichever wins. Neither plan
creates it.

Both locate `pkgs` via PATH, overridable with `--pkgs-bin PATH` and `PKGS_BIN`.

## 4. Data flow

```
start ─► spawn `pkgs list --cached --json` ──► render immediately, badge "cached <age>"
      │   (exit 3: no cache yet)                 (age from the envelope's own generated_at)
      └► spawn `pkgs list --jsonl` ──► on "start": mark every source pending, note run_id
                                 on "source": replace that source's rows, mark done/error
                                 on "end":   drop badge, record exit code,
                                             replace duplicates (SPEC-pkgs §6.6)
```

1. **Cold start with cache**: first frame shows the cached inventory within 100 ms, with a
   status-bar badge `cached 2h ago`. Rows from the cache are visually dimmed until their
   source has reported in the live run. The cache child is the TUI's first action at process
   start, before the UI framework is imported, so the child's run (80 ms, SPEC-pkgs §9)
   overlaps framework start-up instead of adding to it (§10).
2. **Cold start without cache**: `pkgs list --cached --json` exits 3. The table is empty, the
   sources sidebar shows every source `pending`, and rows fill in as `source` events arrive.
3. **Refresh** (`r`): same as start, but the current selection is kept by its identity
   `(source, instance_id)` (SPEC-pkgs §6.2) if it still exists.
4. **pkgs missing**: full-screen message with the exact resolution: "pkgs not found on PATH.
   Install: `ln -s ~/dev/personal/pkgs/pkgs/pkgs.py ~/.local/bin/pkgs`", and the `--pkgs-bin`
   flag. Quit key works.
5. **pkgs exits non-zero**: exit 2 is normal (an adapter failed): the failed sources show a
   red badge and their error text in the details pane; the rest of the table is live. Any
   other exit or a malformed line: status bar shows `pkgs failed: <first line of stderr>`,
   the cached data stays, `r` retries.
6. **Schema mismatch**: `schema != 1` in the `start` event or the cache: status message
   `pkgs schema N, this TUI speaks 1`, no rows loaded from that source of data.
7. **Duplicates**: the cache's `duplicates` object is shown from the first frame, like the
   rows; the live run's replaces it only when `end` arrives, because pkgs computes it after
   every source has reported. If the live run fails before `end` (item 5), the cached object
   stays. A cache without the object means "not computed": the TUI shows no duplicate markers
   until a live `end` supplies one, and never infers duplicates itself (§2).
8. **Diff and snapshot act on what is on screen.** `d` and `w` never make pkgs collect a new
   inventory. They name the observation the rows came from. After a live run's `end`, that is
   `--run <run_id>` from its `start` event. While the rows are still the cache's (before
   `end`, or after a failed run left the cache showing, item 5), it is `--cached`. The diff
   view and the table can therefore never disagree about the current state, and a written
   snapshot is exactly what the user reviewed.

The TUI holds the full `Package` object per row so the details pane and the copy actions
never need a second call to pkgs.

## 5. Layout

```
┌ pkgs-tui ─────────────────────────────────────────────── cached 2h ago · 461 pkgs ┐
│ / ekph▌                                                                            │
├─ SOURCES ──────┬─ NAME ─────────── VERSION ──── SOURCE ─── INSTALLED ── PATH ──────┤
│ [x] apt    351 │ ekphos           0.50.20      cargo      5h ago       ~/.cargo/… │
│ [x] snap    27 │                                                                  │
│ [x] npm     17 │                                                                  │
│ [x] cargo   11 │                                                                  │
│ [x] flatpak  7 │                                                                  │
│ [x] uv       6 │                                                                  │
│ [x] brew     5 │                                                                  │
│ [x] webi    14 │                                                                  │
│ [x] loose   56 │                                                                  │
│ [ ] go       0 │                                                                  │
│ [ ] pipx     – │                                                                  │
│                ├─ DETAILS ────────────────────────────────────────────────────────┤
│                │ ekphos 0.50.20 · cargo · user · requested                        │
│                │ installed 23 Sep 2026 10:44 (mtime:~/.cargo/bin/ekphos)          │
│                │ path   ~/.cargo/bin/ekphos      bins  ekphos                     │
│                │ origin crates.io                                                 │
│                │ remove  cargo uninstall ekphos                          [x]      │
│                │ upgrade cargo install ekphos                            [u]      │
│                │ info    cargo info ekphos                               [i]      │
├────────────────┴──────────────────────────────────────────────────────────────────┤
│ 1 of 1 · sort name · ?:help  x:copy remove  u:copy upgrade  n:recent  d:diff  q  │
└───────────────────────────────────────────────────────────────────────────────────┘
```

Regions, all of which both implementations provide:

- **Header**: app name, data-freshness badge, total row count after filtering.
- **Filter bar**: always visible, single line, receives keystrokes when focused.
- **Sources sidebar**: one row per source from the `start` event, with checkbox (enabled
  for filtering), id, count, and a state glyph: pending, done, error, unavailable
  (shown as `–` count). Toggleable with `S` to give the table the full width.
- **Table**: columns `NAME`, `VERSION`, `SOURCE`, `INSTALLED`, `PATH`. `PATH` is
  `~`-abbreviated and left-truncated with a leading `…`. `INSTALLED` is relative
  (`5h ago`, `6d ago`, `2y ago`, `–` for null). Rows whose `requested` is false are dimmed.
  Selected row highlighted. Rows from the cache not yet confirmed by the live run are
  dimmed and italic where the terminal supports it.
  A row that owns a copy in a duplicate group (SPEC-pkgs §6.6) carries a marker after its
  name: `◆` when its copy runs, `◇` when its copy is shadowed or off PATH (`--ascii`: `*` and
  `~`). A package with copies in several groups shows `◇` if any of them is hidden, since the
  hidden copy is the one that needs attention. The marker is a glyph, not dimming or colour:
  dimming already means "not requested" and "not yet confirmed".
- **Details pane**: for the selected row, every `Package` field in a labelled two-column
  layout, `commands` listed with their key hints, `extra` flattened as `key: value`. In
  the `diff` view, also the baseline version and the change kind. For a row that owns a copy
  in a duplicate group, also a `duplicates` block per command: which copy runs, then every
  other copy with its state, source, version and path, e.g. `zoxide runs ~/.local/bin/zoxide
  (loose) · also: cargo 0.9.9 ~/.cargo/bin/zoxide, shadowed`.
- **Status bar**: `N of M`, active sort, active view, condensed key hints, transient toast
  messages (copy confirmations, errors) that fade after 3 s. When the data has one or more
  duplicate groups, the hints include `D:dups N`, where N is the number of groups.

Minimum terminal 80×24. Below that, the sidebar and details pane collapse automatically and
the status bar shows only the toast.

## 6. Views

| view | key | content |
|---|---|---|
| **all** | `Esc` from any other view | every row, current filter and sort |
| **recent** | `n` | rows with non-null `installed_at`, sorted newest first, limited to a window; `N` cycles the window `1h → 24h → 7d → 30d → all`; header shows `recent · 24h` |
| **diff** | `d` | rows added, removed or changed versus the newest snapshot: runs `pkgs diff --json --run <run_id>` or `pkgs diff --json --cached` (§4 item 8), shows a `CHANGE` column (`added`/`removed`/`changed 1.2→1.3`) in place of `INSTALLED`. If pkgs exits 3 (no snapshots) the view shows one line: "No snapshot yet. Press `w` to write one." |
| **dups** | `D` | one row per copy in every duplicate group (SPEC-pkgs §6.6), grouped by command, columns `COMMAND`, `STATE` (`runs`/`shadowed`/`off-path`), `SOURCE`, `VERSION`, `PATH`; `COMMAND` is printed on a group's first row only. Header shows `dups · N commands`, plus `incomplete` when `duplicates.complete` is false. Empty states, one line each: "No command is installed more than once." when the object has no groups; "Duplicate data arrives when the live run finishes." when there is no object yet (§4 item 7). |
| **help** | `?` | full key map, closes on any key |

The filter and the source checkboxes apply in every data view. In **dups** they select
groups, not copies. A group is shown when its command, or any copy's package name or `bins`
entry, matches the filter, and when at least one copy's source is checked. A shown group
always shows all its copies, because each copy only makes sense next to the copy that hides
it or that it hides. Copies no adapter owns have no source and never hide a group.

## 7. Filtering, sorting, selection

- **Filter**: `/` focuses the filter bar; typing filters immediately on every keystroke.
  Matching is case-insensitive subsequence ("fuzzy", `ekp` matches `ekphos`, `cmn` matches
  `claude-monitor`) against `name` and each `bins[]` entry; a row matches if any field
  matches. Rows are ranked: exact name match, then prefix, then contiguous substring, then
  subsequence; ties by the active sort. `Esc` in the filter bar clears it and returns focus
  to the table; `Enter` moves focus to the table keeping the filter.
- **Source checkboxes**: unchecked sources are hidden from every view. `1`–`9` toggle the
  n‑th source in the sidebar; `Tab` or `Left` moves focus to the sidebar and `Tab`, `Right`
  or `Esc` moves it back to the table; `Space` on a focused sidebar row toggles it; `a`
  re-enables all.
- **Sort** (`s` cycles, `S`-sidebar unaffected): `name` → `installed` (newest first, nulls
  last) → `source` (then name) → `version` → back. Defaults with no state file: `all` sorts
  by `name`, `recent` by `installed`, `diff` by `source`. Persisted per view in
  `$XDG_STATE_HOME/pkgs-tui/state.toml` along with the last sidebar visibility and recent
  window; the file is optional and a missing or corrupt one is ignored. The **dups** view has
  one fixed order, SPEC-pkgs §6.6's (groups by command; within a group the copy that runs,
  then shadowed in PATH order, then off-path). `s` does nothing there, the status bar shows
  `sort command`, and nothing is persisted for it.
- **Selection**: `j`/`k`/arrows move; `g`/`G` first/last; `PgUp`/`PgDn`; `Enter` toggles the
  details pane; selection identity is `(source, instance_id)`, read from the record's
  `instance_id` field (SPEC-pkgs §6.2), and survives
  refresh and re-sort. In **dups**, a row is a copy, and its identity is the copy's `path`: one
  package can own copies in several groups, and a copy no adapter owns has no
  `instance_id`.

## 8. Actions (clipboard only)

| key | copies | requires |
|---|---|---|
| `x` | `commands.remove` | present on the row |
| `u` | `commands.upgrade` | present |
| `i` | `commands.info` | present |
| `y` | `path` | non-null |
| `Y` | `name` | |
| `w` | nothing; runs `pkgs snapshot --json --run <run_id>` or `--cached` (§4 item 8), so the snapshot holds exactly the rows on screen, then reloads the diff view if open | confirmation prompt `Write snapshot? [y/N]` because it creates a file |

Every copy shows a toast with the full copied text, e.g. `copied: sudo snap remove glow`.
A missing command shows `no remove command for <name> (<source>)`. The TUI never runs the
copied string.

In **dups**, `x`/`u`/`i`/`Y` act on the selected copy's own package, found by its `source`
and `instance_id`. Pressing `x` on the shadowed cargo `zoxide` row copies `cargo uninstall
zoxide`, never the loose copy's `rm`. For a copy no adapter owns, those keys show `not in
inventory: <path>`, and `y` still copies the path. The TUI does not suggest which copy to
remove (SPEC-pkgs §13).

**Clipboard backend**, chosen once at start, in this order, first that is usable:

1. `clip.exe` at `/mnt/c/Windows/System32/clip.exe`, when `/proc/sys/fs/binfmt_misc/WSLInterop`
   exists or `WSL_INTEROP` is set. Text is written as UTF-8 to its stdin, with a trailing
   newline stripped.
2. `wl-copy` when `WAYLAND_DISPLAY` is set and the binary exists.
3. `xclip -selection clipboard` or `xsel --clipboard --input` when `DISPLAY` is set.
4. OSC 52 escape sequence written to the terminal.

The chosen backend name is shown in the help view. `--clipboard BACKEND` forces one.

## 9. Command line

```
pkgs-tui [--pkgs-bin PATH] [--clipboard clip|wl|x|osc52] [--no-cache] [--source S[,S…]]
         [--view all|recent|diff|dups] [--since 1h|24h|7d|30d] [--ascii] [QUERY]
pkgs-tui --version
```

`QUERY` pre-fills the filter; an empty filter shows every row. `--no-cache` skips the cache
read (`pkgs list --cached --json`) and waits for the live run. `--source` pre-unchecks every other source. `--since` accepts only the four
listed windows (the `N` key additionally cycles through `all`). Exit code 0 on quit, 1 on
usage error, 4 when pkgs was not found.

## 10. Non-functional requirements

| requirement | value |
|---|---|
| first frame with cache | ≤ 100 ms after process start. Measured parts, 24 September 2026: `pkgs list --cached --json` 80 ms; importing Textual (Python TUI) 128 ms warm and about 430 ms when its bytecode was never cached. The budget is reachable only with the cache child overlapping framework start-up (§4 item 1), and is not demonstrated for the Python TUI; the target-machine measurement is outstanding (review R21). |
| filter keystroke to redraw | ≤ 16 ms with 2 000 rows |
| memory | ≤ 50 MB RSS with 2 000 rows |
| terminal | anything crossterm/Textual support; tested in Windows Terminal over WSL |
| colour | works in 16-colour terminals; must not depend on truecolour for meaning (state glyphs carry the meaning, colour reinforces) |
| unicode | box glyphs and `…` are used; `--ascii` swaps them for ASCII |

## 11. Testing (both implementations)

- A fixture directory `tui-fixtures/` at the project root, shared by both plans, holding:
  `envelope-full.json` (a real `pkgs --json` capture from this box), `jsonl-full.txt` (a real
  `--jsonl` capture), `envelope-empty.json`, `jsonl-adapter-error.txt` (one source with
  `error` set, exit 2), `diff-full.json`, `start-schema-2.txt`. The pkgs plan produces these
  captures as its final task; until then the TUI plans use hand-written files with the same
  names and shapes.
- A fake `pkgs` executable under `tui-fixtures/bin/pkgs` (owned by `tui-python/PLAN.md`
  Task 1, consumed by both plans) that replays fixtures so both TUIs test their process
  handling without the real tool. Contract: `PKGS_FAKE_FIXTURE=<name or absolute path>`
  selects the fixture; `list --jsonl` replays it and exits with the code in its `end` event;
  `list --cached --json` prints the envelope fixture, or exits 3 when
  `PKGS_FAKE_NO_CACHE=1`; `diff --json` (with `--cached` or `--run ID`) prints
  `diff-full.json`, or exits 3 with `no snapshot yet` on stderr when `PKGS_FAKE_NO_SNAPSHOT=1`;
  `snapshot --json` (with `--cached` or `--run ID`) prints
  `{"schema":1,"id":"…","path":"…","packages":N,"complete":true,"errors":{}}`; `--version`
  prints `pkgs 0.1.0`. When `PKGS_FAKE_ARGV_LOG=<file>` is set, every invocation appends
  its argv as one line, so tests can assert that `d` and `w` passed `--run <run_id>` or
  `--cached` (§4 item 8) and that no invocation relied on the default subcommand. Fixture
  `start` events carry a `run_id`, and every fixture package carries `instance_id`.
  The `diff --json` shape is SPEC-pkgs §5.5: `added`/`removed` are `Package` lists,
  `changed` is a list of `{"before": Package, "after": Package}`.
- Duplicate fixtures: `envelope-full.json` and the `end` event of `jsonl-full.txt` carry a
  `duplicates` object (SPEC-pkgs §6.6). Recaptured from this box, they contain the
  `stack`/`fzf`/`zoxide` groups. A hand-written `envelope-duplicates.json` covers what the
  box lacks: an `off-path` copy, a copy with null `source`, a merged copy with `also_via`, and
  `complete: false`. `envelope-full.json` also keeps a variant without the object, so the
  "not computed" path is tested. The fake `pkgs` replays the files unchanged and needs no new
  contract.
- Pure logic (fuzzy ranking, relative time, path abbreviation, sort comparators, clipboard
  backend selection, state file round-trip) is unit-tested with table-driven cases.
- Rendering is snapshot-tested: Textual's `App.run_test()` + `Pilot` with `snap_compare`
  style golden text; ratatui's `TestBackend` buffer compared to golden text. Goldens live
  next to the tests and are regenerated deliberately, never silently.
- Key bindings are tested by driving the app: press `n`, assert the header says `recent`;
  press `x` on a row with a remove command, assert the fake clipboard received it.
- Clipboard tests use an injected backend that records text; no test touches `clip.exe`.

## 12. Deliberate asymmetries allowed

The plans may differ in: widget structure, colour palette, how the details pane is docked
(right or bottom), animation of the pending state, whether the help view is a modal or a
full screen, and internal module layout. They may not differ in anything §4–§9 names.

## 13. Open decisions, settled here

- **Copy, do not run.** Running `sudo snap remove` from a TUI on a box where the user is
  routinely mid-experiment is the wrong default; the clipboard step is the confirmation.
- **Fuzzy subsequence, not regex.** It is the fzf muscle memory the user already has.
- **`(source, instance_id)` is identity**, not `name` and not `(source, name)`: `httpx`
  exists as a uv entrypoint and as a loose file on this box, and one app can be installed as
  a Flatpak for both the user and the system (SPEC-pkgs §6.2). pkgs emits `instance_id` in
  every record and the TUI uses it as given. Deriving it in the TUI, as the Python TUI briefly
  did, would copy per-adapter rules into both implementations.
- **The TUI asks pkgs; it never reads pkgs's files.** Reading `last.json` directly made the
  Python TUI depend on pkgs's cache path rules, format and validation, and let a malformed
  cache crash it at start-up (review R10). Having `d` and `w` make pkgs collect afresh made the
  diff and the table disagree and ran up to three collections per session. Both are replaced
  by asking pkgs for a named observation: `list --cached --json`, `--cached` and `--run ID`
  (SPEC-pkgs §5.1, §5.5, §13).
- **pkgs finds duplicates; the TUI shows them.** Deciding which copy runs needs PATH
  resolution, symlink handling and ownership evidence. By §2 all of that is pkgs's job, so
  both TUIs show SPEC-pkgs §6.6 as given and agree with `pkgs which` by construction.
- **Cache first, then live.** Waiting two seconds on every launch to look up one package
  is what makes tools go unused.
