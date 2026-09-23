# pkgs-tui — specification (shared by the Python and Rust implementations)

**Status:** approved design, 23 September 2026.
**Owner:** Tebello Thejane.
**Depends on:** `SPEC-pkgs.md` §6 (JSON contract, schema 1). The TUI never parses a package
manager itself; everything it shows came out of `pkgs --jsonl` or `pkgs --cached --json`.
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
  that pkgs does not emit, the fix is in pkgs.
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
start ─► read $XDG_CACHE_HOME/pkgs/last.json ──► render immediately, badge "cached <age>"
      └► spawn `pkgs --jsonl` ──► on "start": mark every source pending
                                 on "source": replace that source's rows, mark done/error
                                 on "end":   drop badge, record exit code
```

1. **Cold start with cache**: first frame shows the cached inventory within 100 ms, with a
   status-bar badge `cached 2h ago`. Rows from the cache are visually dimmed until their
   source has reported in the live run.
2. **Cold start without cache**: table empty, sources sidebar shows every source `pending`,
   rows fill in as `source` events arrive.
3. **Refresh** (`r`): same as start, but the current selection is kept by `(source, name)`
   if it still exists.
4. **pkgs missing**: full-screen message with the exact resolution: "pkgs not found on PATH.
   Install: `ln -s ~/dev/personal/pkgs/pkgs/pkgs.py ~/.local/bin/pkgs`", and the `--pkgs-bin`
   flag. Quit key works.
5. **pkgs exits non-zero**: exit 2 is normal (an adapter failed): the failed sources show a
   red badge and their error text in the details pane; the rest of the table is live. Any
   other exit or a malformed line: status bar shows `pkgs failed: <first line of stderr>`,
   the cached data stays, `r` retries.
6. **Schema mismatch**: `schema != 1` in the `start` event or the cache: status message
   `pkgs schema N, this TUI speaks 1`, no rows loaded from that source of data.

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
- **Details pane**: for the selected row, every `Package` field in a labelled two-column
  layout, `commands` listed with their key hints, `extra` flattened as `key: value`. In
  the `diff` view, also the baseline version and the change kind.
- **Status bar**: `N of M`, active sort, active view, condensed key hints, transient toast
  messages (copy confirmations, errors) that fade after 3 s.

Minimum terminal 80×24. Below that, the sidebar and details pane collapse automatically and
the status bar shows only the toast.

## 6. Views

| view | key | content |
|---|---|---|
| **all** | `Esc` from any other view | every row, current filter and sort |
| **recent** | `n` | rows with non-null `installed_at`, sorted newest first, limited to a window; `N` cycles the window `1h → 24h → 7d → 30d → all`; header shows `recent · 24h` |
| **diff** | `d` | rows added, removed or changed versus the newest snapshot: runs `pkgs diff --json`, shows a `CHANGE` column (`added`/`removed`/`changed 1.2→1.3`) in place of `INSTALLED`. If pkgs exits 3 (no snapshots) the view shows one line: "No snapshot yet. Press `w` to write one." |
| **help** | `?` | full key map, closes on any key |

The filter and the source checkboxes apply in every data view.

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
  window; the file is optional and a missing or corrupt one is ignored.
- **Selection**: `j`/`k`/arrows move; `g`/`G` first/last; `PgUp`/`PgDn`; `Enter` toggles the
  details pane; selection identity is `(source, name)` and survives refresh and re-sort.

## 8. Actions (clipboard only)

| key | copies | requires |
|---|---|---|
| `x` | `commands.remove` | present on the row |
| `u` | `commands.upgrade` | present |
| `i` | `commands.info` | present |
| `y` | `path` | non-null |
| `Y` | `name` | |
| `w` | nothing; runs `pkgs snapshot --json`, then reloads the diff view if open | confirmation prompt `Write snapshot? [y/N]` because it creates a file |

Every copy shows a toast with the full copied text, e.g. `copied: sudo snap remove glow`.
A missing command shows `no remove command for <name> (<source>)`. The TUI never runs the
copied string.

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
         [--view all|recent|diff] [--since 1h|24h|7d|30d] [QUERY]
pkgs-tui --version
```

`QUERY` pre-fills the filter; an empty filter shows every row. `--no-cache` skips
`last.json`. `--source` pre-unchecks every other source. `--since` accepts only the four
listed windows (the `N` key additionally cycles through `all`). Exit code 0 on quit, 1 on
usage error, 4 when pkgs was not found.

## 10. Non-functional requirements

| requirement | value |
|---|---|
| first frame with cache | ≤ 100 ms after process start |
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
  selects the fixture; `--jsonl` replays it and exits with the code in its `end` event;
  `--cached --json` prints the envelope fixture; `diff --json` prints `diff-full.json`, or
  exits 3 with `no snapshot yet` on stderr when `PKGS_FAKE_NO_SNAPSHOT=1`; `snapshot --json`
  prints `{"schema":1,"id":"…","path":"…","packages":N}`; `--version` prints `pkgs 0.1.0`.
  The `diff --json` shape is SPEC-pkgs §5.5: `added`/`removed` are `Package` lists,
  `changed` is a list of `{"before": Package, "after": Package}`.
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
- **`(source, name)` is identity**, not `name`: `httpx` exists as a uv entrypoint and as a
  loose file on this box.
- **Cache first, then live.** Waiting two seconds on every launch to look up one package
  is what makes tools go unused.
