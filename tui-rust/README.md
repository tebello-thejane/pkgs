# pkgs-tui (Rust / ratatui)

A full-screen browser over the `pkgs` inventory: find a program by name or command, see
where it came from and when, see what is new, and put the right remove or upgrade command
on the clipboard. Spec: `../SPEC-tui.md`. Contract: `../SPEC-pkgs.md` §5–§6.

The action keys copy text. Nothing is ever run.

```
 pkgs   All 9   Recent 7d 2   Diff   Dups 4                                          ● live 15:40
 / filter by name or command                                                           9 packages
╭ Sources ─────────────╮╭ Packages ───────────────────────────────────────────────── sort name ▲ ╮
│ 1 ● apt         3    ││  NAME ▲           VERSION    SOURCE    INSTALLED    PATH               │
│ 2 ● snap        1    ││  ekphos           0.50.20    cargo     7h ago       ~/.cargo/bin/ekphos│
│ 3 ● brew        1    ││  fzf ◇            0.74.4     brew      53d ago      …linuxbrew/bin/fzf │
│ 4 ● cargo       2    ││  fzf ◆            –          loose     1y ago       ~/.local/bin/fzf   │
│ 5 ● pipx        –    ││▌ zoxide ◇         0.9.9      cargo     3mo ago      ~/.cargo/bin/zoxide│
│ 6 ● loose       2    │╰────────────────────────────────────────────────────────────────────────╯
│                      │╭ Details ───────────────────────────────────────────────────────────────╮
│                      ││ zoxide 0.9.9 · cargo · user · requested                                │
│                      ││ installed   10 Jun 2026 16:19 · 3mo ago  (mtime:~/.cargo/bin/zoxide)   │
│                      ││  x  remove  cargo uninstall zoxide                                     │
│                      ││  u  upgrade cargo install zoxide                                       │
│                      ││ ◇ zoxide runs ~/.local/bin/zoxide (loose)                              │
│                      ││   also cargo 0.9.9 ~/.cargo/bin/zoxide, shadowed                       │
╰──────────────────────╯╰────────────────────────────────────────────────────────────────────────╯
 5 of 9 · sort name · all        ?  help   /  filter   x  remove   u  upgrade   n  recent   d  diff
```

## Build, install, run

```bash
cargo build --release
ln -sfn "$PWD/target/release/pkgs-tui" ~/.local/bin/pkgs-tui
pkgs-tui [QUERY]
```

Bare `pkgs` launches this binary (SPEC-pkgs §5): pkgs execs it and passes itself as
`--pkgs-bin`. Every `pkgs` word that is not an implemented subcommand, `--json`/`--jsonl`,
or `--config`/`--smoke` is this TUI's command line: `pkgs ekph` = `pkgs --tui ekph`.

```
pkgs-tui [--pkgs-bin PATH] [--clipboard clip|wl|x|osc52] [--no-cache]
         [--source S[,S…]] [--view all|recent|diff|dups]
         [--since 1h|24h|7d|30d] [--ascii] [--color auto|rgb|ansi|none]
         [--no-mouse] [QUERY]
```

Exit codes: 0 quit, 1 usage error or no terminal, 4 pkgs not found.

## Keys

| key | does |
|---|---|
| `j` `k` `↓` `↑`, `g` `G`, `PgDn` `PgUp`, `Ctrl-d` `Ctrl-u` | move |
| `/` | filter by name or command (fuzzy); `Enter` keeps it, `Esc` clears it, `↑` `↓` move while typing |
| `s`, `o` | next sort key, reverse it |
| `n`, `N` | recent view, cycle its window `1h → 24h → 7d → 30d → all` |
| `d` | diff against the newest snapshot |
| `D` | duplicate commands |
| `Esc`, `[` `]` | back to all, previous and next view |
| `1`–`9`, `0` | toggle the nth source (`0` is the tenth) |
| `Tab` or `←` | focus the sources list: `Space` toggles, `Enter` shows only that one, `a` shows all |
| `S`, `Enter` | hide or show the sources list, the details pane |
| `x` `u` `i` | copy the remove, upgrade, info command |
| `y` `Y` | copy the path, the name |
| `w` | write a snapshot, after `Write snapshot? [y/N]` |
| `r` | refresh from pkgs |
| `?`, `q` | help, quit |

The mouse works too: click a row, a source or a view tab; the wheel scrolls.

## Where the data comes from

Only from running pkgs, always naming the subcommand, never reading a pkgs file:

| when | invocation |
|---|---|
| start | `pkgs list --cached --json`, shown at once, dimmed until confirmed |
| start, `r` | `pkgs list --jsonl`, each source replacing its rows as it reports |
| `d` | `pkgs diff --json` with `--run ID` or `--cached` |
| `w` | `pkgs snapshot --json` with `--run ID` or `--cached` |

Both children are started before the terminal is set up, so the cache read overlaps it.

## With today's pkgs

`SPEC-tui.md` is ahead of pkgs 0.1.0, which emits no `instance_id`, `run_id` or
`duplicates` and whose `diff` and `snapshot` reject `--cached` and `--run`. The TUI works
with that pkgs and switches to the specified behaviour by itself once pkgs emits the
fields:

- **Row identity.** `instance_id` when the record has it, otherwise an opaque key made of
  `name`, `path` and the whole `extra` object as text. No per-source rule is derived
  (SPEC-tui §2). `extra` is in the key because two Flatpak refs on this box share a name
  and a path.
- **Diff and snapshot.** `--run ID` after a live run whose `start` carried a `run_id`,
  `--cached` while showing a cache that carried one, otherwise no flag: pkgs collects
  again. The diff view then says `pkgs collected again for this diff`, and the snapshot
  prompt says that pkgs cannot snapshot the rows on screen.
- **Duplicates.** Shown exactly as pkgs reports them and never computed here. With no
  `duplicates` object the dups view says `This pkgs reports no duplicate data.`

## Where this differs from SPEC-tui

SPEC-tui is untouched; these are the points where this implementation does something the
spec does not say, or says otherwise.

| code | difference |
|---|---|
| V1 (diff columns) | The diff view has no `VERSION` column. `CHANGE` carries the versions: `+ added 0.50.20`, `− removed 12.1.2`, `~ 1.34.74 → 1.34.75`. |
| V2 (failed source) | A source that reports an error keeps the rows already known for it, still dimmed as unconfirmed, instead of losing them. Its error shows in the details pane when the source is focused. |
| V3 (malformed line) | The status bar names the malformed line, not the first line of stderr: stderr then holds only the broken pipe the TUI itself caused by stopping pkgs. |
| V4 (selection at start) | The selection follows a row's identity only once the user has moved it. Before that it stays on the first row, whatever order the data arrives in. |
| V5 (removed source) | A source that the live run's `start` no longer lists disappears, with its rows, at `end`. |
| V6 (source count) | The sidebar count is the number of rows on screen for that source, not `Source.count`. |
| V7 (details fields) | `instance_id` is shown only when it differs from both the name and the path. Everything else in the record is always shown. |
| V8 (extra keys) | `o`, `[`, `]`, `0`, `h`, `l`, `Ctrl-d`, `Ctrl-u`, `Enter` in the sources list, arrows while typing, `Esc` clearing the filter in the all view, and the mouse. |
| V9 (extra options) | `--color`, `--no-mouse`, `--help`. |
| V10 (layout) | View tabs with counts in the header; the filter line carries `N of M`; the freshness badge reads `refreshing 7/12 · cached 2h ago`, then `● live HH:MM`; the details pane docks right from 150 columns; the recent view also shows the absolute time. |
| V11 (state file) | Adds `details` and `[reverse]` to the state-file keys the spec names. |
| V13 (bytes that are not UTF-8) | pkgs writes such a file-name byte as a lone surrogate escape, which no JSON string can hold. The TUI shows it as U+FFFD instead of failing the run, and refuses to copy text that holds one: `not copied: the text holds bytes that are not UTF-8`. |
| V14 (Ctrl chords) | A Ctrl chord never acts as the plain key. `Ctrl-d`, `Ctrl-u`, `Ctrl-n`, `Ctrl-p` move; `Ctrl-c` quits; the rest do nothing. |
| V15 (duplicates block) | One line for the copy that runs and one per other copy, instead of the spec's single line, so a copy's state is never cut off at the pane edge. |
| V12 (first frame) | SPEC-tui §10 asks for a first frame with cache within 100 ms. Not met on this box: `pkgs list --cached --json` alone took 165–184 ms (three runs, 12 November 2026). The first frame holding rows was on screen 201–255 ms after launch, measured through tmux, which itself took 26 ms to show a bare `echo`. |

## Tests

```bash
cargo test                       # unit, behaviour, process, render, pty
cargo test --release --test perf # the 16 ms bound, asserted as written
cargo test -- --ignored          # the real pkgs on PATH
UPDATE_GOLDEN=1 cargo test --test render   # regenerate goldens, deliberately
```

- `src/*.rs` unit tables: fuzzy ranking, relative time, path abbreviation, sort
  comparators, clipboard backend selection, state round-trip, colour depth, arguments.
- `tests/app.rs` drives the app with keys and pkgs messages and asserts what it holds,
  what it copied, and which pkgs invocation it asked for.
- `tests/process.rs` runs the process layer against `../tui-fixtures/bin/pkgs` and asserts
  the argv of every invocation.
- `tests/render.rs` compares frames with `tests/golden/*.txt`.
- `tests/cli.rs` runs the built binary, including inside a pseudo-terminal.
- `tests/review.rs` pins each defect the independent review proved (`FINDINGS.md`).
- `tests/perf.rs` times a filter keystroke and redraw over 2 000 rows.
- `tests/fixtures/` holds the spec's newer shapes (`run_id`, `instance_id`, `duplicates`
  with an off-PATH copy and copies no source owns), which the shared fixtures lack.

## Layout of the code

| file | holds |
|---|---|
| `src/model.rs` | the JSON contract as types |
| `src/pkgs.rs` | the four pkgs invocations |
| `src/app.rs` | state, key map, selection, filtering; no terminal, no process |
| `src/ui.rs`, `src/theme.rs` | drawing, colours, glyphs |
| `src/fuzzy.rs`, `src/sort.rs`, `src/timefmt.rs`, `src/text.rs` | pure helpers |
| `src/clipboard.rs`, `src/state.rs`, `src/cli.rs` | clipboard backends, state file, arguments |
| `src/main.rs` | threads, terminal, event loop |
