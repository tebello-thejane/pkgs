# pkgs-tui (Rust) rewrite: findings

The Rust terminal user interface (TUI) in `tui-rust/` was rewritten from scratch on 11 and
12 November 2026, in one unattended run, on the base commit `25a728a` (`main`). No file of the
previous implementation (commit `1d7f790`) was read. This document records what was observed
while building and testing it, what an independent review found, and every file the run
changed. **Nothing is committed.** Findings marked `FIXED uncommitted` are fixed in the working
tree; the rest are not fixed.

Environment, stated once: WSL2 on this box, `pkgs 0.1.0` at `~/.local/bin/pkgs`,
`cargo 1.98.0-nightly`, `ratatui 0.30.2`, `crossterm 0.29.0`, Windows Terminal (`WT_SESSION`
set, `TERM=xterm-256color`). The run's prompt, plan and decisions are in `PROMPT.md`,
`PLAN.md` and `NOTES.md` beside this file.

## Numbering and status

Findings are `F-NN`. IDs are stable: never renumbered, never reused. Statuses:
`CONFIRMED` reproduced with evidence; `DATA` an oddity in data, not code; `OPEN` not fixed,
needs a decision; `FIXED uncommitted` fixed in the working tree, with the test that pins it.

Areas: **P** the pkgs tool and the shared fixtures (outside this rewrite). **T** the TUI's
behaviour. **R** a defect in the new code that the independent review proved. **N** a
non-functional requirement of `SPEC-tui.md` §10. **Q** the tests themselves.

## Summary

| Id | Area | Status | One line |
|---|---|---|---|
| F-01 | P | CONFIRMED | pkgs 0.1.0 emits no `instance_id`, `run_id` or `duplicates` |
| F-02 | P | CONFIRMED | pkgs `diff` and `snapshot` reject `--cached` and `--run`; there is no `duplicates` subcommand |
| F-03 | P | CONFIRMED | The shared fixtures and the fake pkgs lag `SPEC-tui.md` §11 |
| F-04 | N | CONFIRMED | First frame with cache took 201–255 ms, not ≤ 100 ms; the cache read alone took 165–184 ms |
| F-05 | P | DATA | Every snap row has version `-` |
| F-06 | R | FIXED uncommitted | Selection looked up through row indices that had already moved |
| F-07 | R | FIXED uncommitted | A diff reply for a superseded observation was accepted |
| F-08 | R | FIXED uncommitted | One file name that is not UTF-8 failed the whole live run and the cache read |
| F-09 | R | FIXED uncommitted | `Ctrl-W` in the filter panicked on a multibyte separator |
| F-10 | R | FIXED uncommitted | Help dropped the clipboard backend at 80×24 |
| F-11 | R | FIXED uncommitted | The details pane cut off the duplicates block |
| F-12 | R | FIXED uncommitted | The diff view lost its selection on refresh |
| F-13 | R | FIXED uncommitted | Two real Flatpak rows shared one fallback key |
| F-14 | R | FIXED uncommitted | `Tab` or `←` focused a sources list that was not drawn |
| F-15 | R | FIXED uncommitted | `--ascii` leaked `·` and `…` through app-made text |
| F-16 | R | FIXED uncommitted | `Ctrl-X`, `Ctrl-Y` and other Ctrl chords acted as the plain key |
| F-17 | R | FIXED uncommitted | A variation selector shifted every column after it |
| F-18 | R | FIXED uncommitted | Error toasts lasted 6 s, the spec says 3 s |
| F-19 | R | FIXED uncommitted | `instance_id` was never shown in details |
| F-20 | R | FIXED uncommitted | A long name pushed `CHANGE` off a narrow diff |
| F-21 | Q | FIXED uncommitted | Five assertions that could not fail, or did not cover what they named |
| F-22 | T | OPEN | A pkgs child that hangs is never timed out, and outlives the TUI's quit |
| F-23 | Q | FIXED uncommitted | Process tests failed 4 runs in 30 with `Text file busy` |
| F-24 | T | CONFIRMED | The TUI works against the real pkgs in every view |
| F-25 | N | CONFIRMED | Filter redraw 2.8–5.8 ms with 2 000 rows; 9.3 MB resident with 527 rows |
| F-26 | T | CONFIRMED | The state file is shared with the Python TUI, which drops this TUI's two extra keys |
| F-27 | T | CONFIRMED | Testing put `sudo apt remove ripgrep` on the Windows clipboard |
| F-28 | Q | FIXED uncommitted | The tests left 1 780 directories in `/tmp`; those are still there |

## Files changed

All under `tui-rust/`. Nothing outside it changed (`git status --short -- . ':!tui-rust'`:
0 lines). `git status` reports three groups, because new files reuse some old paths.

**Same path as the old implementation, entirely new content (17, shown as ` M`):**
`Cargo.lock`, `Cargo.toml`, `PLAN.md`, `README.md`, `src/app.rs`, `src/clipboard.rs`,
`src/lib.rs`, `src/main.rs`, `src/model.rs`, `src/pkgs.rs`, `src/sort.rs`, `src/state.rs`,
`src/timefmt.rs`, `src/ui.rs`, `tests/cli.rs`, `tests/common/mod.rs`, `tests/render.rs`.

**Old files with no successor (10, shown as ` D`; they were already deleted when the run
began):** `src/filter.rs`, `tests/e2e.rs`, `tests/pkgs_process.rs`,
`tests/golden/all_view.txt`, `tests/golden/all_view_unicode.txt`,
`tests/golden/dups_view.txt`, `tests/golden/dups_view_empty.txt`,
`tests/golden/help_view.txt`, `tests/golden/no_pkgs.txt`, `tests/golden/recent_view.txt`.

**New paths (30, untracked):** `FINDINGS.md`, `NOTES.md`, `PROMPT.md`, `src/cli.rs`,
`src/fuzzy.rs`, `src/text.rs`, `src/theme.rs`, `tests/app.rs`, `tests/perf.rs`,
`tests/process.rs`, `tests/review.rs`, `tests/fixtures/envelope-spec.json`,
`tests/fixtures/jsonl-spec.txt`, and 17 goldens in `tests/golden/`: `adapter_error.txt`,
`all.txt`, `all_cached.txt`, `all_end.txt`, `all_filter_rg.txt`, `all_spec_markers.txt`,
`ascii_all.txt`, `ascii_dups.txt`, `compact.txt`, `diff.txt`, `dups.txt`,
`dups_unowned.txt`, `empty.txt`, `help.txt`, `recent.txt`, `snapshot_prompt.txt`, `wide.txt`.

**Unchanged:** `.gitignore`. The new one-line file (`/target`) is byte-identical to the
tracked one, so git shows no change.

Outside the repository: `tui-rust/target/` (ignored build output; `~/.local/bin/pkgs-tui-rs`
already pointed at `target/release/pkgs-tui` and now resolves). `SPEC-tui.md`, `SPEC-pkgs.md`,
`pkgs/`, `tui-python/` and `tui-fixtures/` are untouched.

## F-01 (pkgs lacks the newer fields)

`SPEC-pkgs.md` §6.1, §6.2 and §6.6 describe `run_id`, `instance_id` and `duplicates`. The
installed pkgs emits none of them.

- `pkgs list --cached --json | jq -c keys`:
  `["generated_at","host","options","packages","pkgs_version","schema","sources"]`.
- Packages carrying `instance_id`: 0 of 529. `.duplicates`: `null`.
- `pkgs list --jsonl`: `start` has keys `event,generated_at,options,schema,sources`; `end` is
  `{"event": "end", "exit": 0}`.

Why it matters: `SPEC-tui.md` §4 item 8, §5 and §6 depend on all three. The TUI adapts
(`NOTES.md` D4–D6, D20) and takes the specified path by itself once the fields appear, which
`tests/app.rs` proves against `tests/fixtures/envelope-spec.json`. Not known: when pkgs will
emit them; `pkgs/pkgs.py` already has an `instance_id()` function (line 64) that the JSON
output does not use.

## F-02 (pkgs rejects the observation flags)

- `pkgs diff --json --cached`: `pkgs: error: unrecognized arguments: --cached`, exit 2.
- `pkgs duplicates --help`: `invalid choice: 'duplicates' (choose from 'list', 'which',
  'recent', 'sources', 'snapshot', 'diff', 'cmd')`.
- `pkgs diff --help` and `pkgs snapshot --help` list neither `--cached` nor `--run`.

Consequence on screen: `d` and `w` make pkgs collect again. The diff view says
`pkgs collected again for this diff` and the snapshot prompt says
`This pkgs cannot snapshot the rows on screen.` (`src/ui.rs`, `table_title` and `confirm`).
`SPEC-tui.md` §4 item 8 ("the diff view and the table can therefore never disagree") cannot
hold until pkgs accepts the flags.

## F-03 (shared fixtures and fake lag the spec)

Against `SPEC-tui.md` §11:

- `tui-fixtures/envelope-full.json` and `tui-fixtures/jsonl-full.txt` carry no `run_id`, no
  `instance_id` and no `duplicates` (`jq` key listings, same as F-01).
- `tui-fixtures/envelope-duplicates.json` does not exist (`ls tui-fixtures`).
- `tui-fixtures/bin/pkgs` reads `PKGS_FAKE_LOG`, where the spec names `PKGS_FAKE_ARGV_LOG`; it
  has no `PKGS_FAKE_NO_CACHE`; its `snapshot --json` prints no `complete` or `errors`.

The rewrite did not change the shared directory, because the Python TUI's tests use it. It
added `tests/fixtures/envelope-spec.json` and `tests/fixtures/jsonl-spec.txt` with the newer
shapes, and reaches "no cache" through `PKGS_FAKE_FAIL=3`.

## F-04 (first frame is over budget)

`SPEC-tui.md` §10 asks for a first frame with cache within 100 ms and assumes the cache read
takes 80 ms.

- `pkgs list --cached --json > /dev/null`, three runs: 184, 172, 165 ms.
- Release binary launched in tmux, polled until a row (`adduser`) was on screen, three runs:
  255, 201, 244 ms. tmux showing a bare `echo`: 26 ms.

The cache read alone exceeds the budget, so the TUI cannot meet it while it must ask pkgs
(§2). The TUI starts the cache child before it touches the terminal (`src/main.rs`, `run`).
Not measured: how much of the 165–184 ms is `uv run --script` start-up and how much is pkgs.

## F-05 (snap versions are `-`)

Every snap row shows version `-`. `pkgs list --cached --json | jq -c '[.packages[] |
select(.source=="snap") | .version] | unique'` returns `["-"]`, and `snap list` itself prints
`-` in the Version column with `broken` under Notes. The TUI shows what pkgs reports.

## F-06 (selection resolved through moved indices)

Review R-01. `visible` holds indices into `rows`. `on_source` and `on_end` changed `rows` and
then looked up the selected identity through the old indices. Proven by the reviewer's probes:
with `cron` selected, a refresh walked the selection through `distro-info`, `eject`, `flatpak`
and others before settling; with a source that disappears at `end`, the selection finished on
`passwd` instead of `parted`. Pressing `x` mid-refresh would have copied another package's
command (`SPEC-tui.md` §4 item 3, §7).

Fix: the identity is captured before the mutation and handed to the rebuild (`src/app.rs`,
`held` and `rebuild_at`). Pinned by `r01_the_selection_holds_its_row_at_every_step_of_a_refresh`
and `r01_the_selection_holds_its_row_when_a_source_disappears`.

## F-07 (stale diff reply accepted)

Review R-02. `end` and a written snapshot reset the diff without retiring the request number,
so the reply to the earlier request, about the earlier observation, was shown
(`SPEC-tui.md` §4 item 8). Fix: `invalidate_diff` in `src/app.rs` bumps the number. Pinned by
`r02_a_diff_reply_for_a_superseded_observation_is_dropped` and
`r02_a_diff_reply_from_before_a_snapshot_is_dropped`.

## F-08 (a non-UTF-8 file name failed the run)

Review R-03. pkgs is Python, which writes a file-name byte that is not UTF-8 as a lone
surrogate escape (`caf\udce9`). `serde_json` rejects it, so one such file made the stream
"malformed", killed the run, and made the cache unreadable.

Fix: `repair_surrogates` in `src/model.rs` replaces each unpaired escape with U+FFFD before
parsing. Because the text is then no longer the real name, `copy` in `src/app.rs` refuses any
text holding U+FFFD: `not copied: the text holds bytes that are not UTF-8`. Pinned by three
unit tests in `src/model.rs`, `r03_a_file_name_that_is_not_utf8_does_not_fail_the_run_and_is_not_copied`,
and `a_file_name_that_is_not_utf8_does_not_fail_the_live_run_or_the_cache` in
`tests/process.rs`. Not known: whether any such file exists on this box today.

## F-09 (`Ctrl-W` panic)

Review R-04. The cut point was "separator index + 1", which is inside the character when the
separator is multibyte: `end byte index 2 is not a char boundary; it is inside '\u{a0}'`.
Fix: cut at the separator's end. Pinned by `r04_ctrl_w_survives_a_multibyte_separator`.

## F-10 (help without the clipboard backend at 80×24)

Review R-05. The overlay needed 25 lines; at 24 the line naming the backend was cut
(`SPEC-tui.md` §8). Fix: the overlay is 23 lines and the facts keep their two lines when the
terminal is shorter still. Pinned by `r05_help_names_the_clipboard_backend_at_80_by_24`.

## F-11 (duplicates block cut off)

Review R-06. The bottom dock had 8 inner lines at 80×24 and did not wrap, so the block was
either below the pane or cut at its right edge. Fix: the dock is 12 lines, the block comes
before `extra`, and it uses one line per copy with the path cut on the left (`README.md`
V15). Pinned by `r06_the_duplicates_block_fits_the_details_pane` at 80×24, 100×30, 120×30 and
170×40.

## F-12 (diff selection lost on refresh)

Review R-07. While a diff reloads there are no rows to hold the selection. Fix: the selected
identity is remembered when the diff is invalidated and restored when the reply arrives.
Pinned by `r07_the_diff_view_keeps_its_selection_across_a_refresh`.

## F-13 (fallback key collision)

Review R-08. With no `instance_id` (F-01) the row key was `name` + `path`. The reviewer found
two groups of real Flatpak rows sharing both (`org.freedesktop.Platform.GL.default` refs that
differ only in `extra.ref`), so the selection jumped to the first twin. Fix: the key also
holds the whole `extra` object as text (`src/model.rs`, `Package::key`; `NOTES.md` D20). It
derives no per-source rule. Pinned by `r08_rows_sharing_a_name_and_a_path_are_still_told_apart`.
Two byte-identical records would still share a key; only `instance_id` from pkgs settles that.

## F-14 (focus on a hidden list)

Review R-09. Below 80×24 the sources list is not drawn, yet `Tab` focused it and every key
then looked dead. Fix: the key is refused with `no room for the sources list at this size`,
and a list that loses its room to a resize gives the focus back. Pinned by
`r09_the_hidden_sources_list_cannot_take_the_focus`.

## F-15 (`--ascii` leaks)

Review R-10. The snapshot toast used `·` and the malformed-line message used `…`. Fix: a comma
and three dots. Pinned by `r10_ascii_mode_stays_ascii_in_toasts_and_alerts`.

## F-16 (Ctrl chords acted as plain keys)

Review R-11. `Ctrl-X` copied a remove command. Fix: Ctrl chords are handled first and only
`Ctrl-d`, `Ctrl-u`, `Ctrl-n`, `Ctrl-p` and `Ctrl-c` do anything. Pinned by
`r11_a_ctrl_chord_is_not_the_plain_key`.

## F-17 (variation selector misaligned columns)

Review R-12. Widths were summed per character, which cannot see that U+FE0F widens the
character before it. Fix: `Cell::width` in `src/ui.rs` measures the whole string. Pinned by
`r12_a_variation_selector_does_not_shift_the_columns_after_it`.

## F-18 (error toast duration)

Review R-13. `SPEC-tui.md` §5 gives one duration, 3 s. Fix: `TOAST_MS` in `src/app.rs`. Pinned
by `r13_an_error_toast_also_fades_after_three_seconds`.

## F-19 (`instance_id` not shown)

Review R-14. `SPEC-tui.md` §5 asks for every Package field. Fix: shown when it differs from
both the name and the path (`README.md` V7). Pinned by
`r14_the_details_pane_shows_instance_id_when_it_adds_something`.

## F-20 (narrow diff)

Review R-15. Fix: the name gives way before the change does (`src/ui.rs`, `columns`). Pinned
by `r15_a_long_name_does_not_push_the_change_off_a_narrow_diff` at 80, 90 and 100 columns.

## F-21 (weak tests)

Review R-16, five points. Four are closed: `tests/cli.rs` asserted `contains("ack")`, which
the title `Packages` satisfies, and now asserts `adduser`; the size sweep now loads a diff and
uses wide, combining and over-long names (`r16_…` in `tests/review.rs`); the ASCII test now
covers toasts (F-15); the refresh test now checks the selection after every message (F-06);
`tests/process.rs` now has the non-UTF-8 case (F-08). Not closed: no test runs a pkgs child
that hangs (F-22).

## F-22 (a hung pkgs child)

Not fixed. `stream_live` in `src/pkgs.rs` reads until the child closes its output and has no
timeout. Observed with the fake pkgs slowed by `PKGS_FAKE_DELAY`:

- With a 600 s delay per line: after 3 s the header read `refreshing 0/11 · cached 49d ago`;
  `r` answered `already refreshing`; `q` quit with exit 0.
- With an 8 s delay, in a terminal that stayed open: 1.5 s after `q`, `pgrep` still listed
  the `uv run --script …/bin/pkgs list --jsonl` child and its Python process (count 2); 10.5 s
  after `q` the count was 0. The child ends at its next write, when the pipe is closed.

Why it matters: a pkgs that never writes again would leave the header on `refreshing` for
good, block `r`, and stay alive after the TUI quits. The real pkgs finishes in about 2 s
(2.27 s measured), so this needs a stuck adapter with no timeout inside pkgs. To settle:
decide a timeout and whether quitting should kill the child; neither is in `SPEC-tui.md`.

## F-23 (intermittent `Text file busy` in the tests)

`tests/process.rs` wrote a wrapper script per test and executed it. Under threads, a fork on
one thread inherited another thread's descriptor still open for writing, and the exec failed:
`/tmp/pkgs-tui-fake-…/pkgs: Text file busy (os error 26)`, 4 failing runs in 30. Fix: the
script is written by a child `sh`, never by the test process. After the fix: 0 failing runs
in 40. The product is not affected: the TUI writes no executable.

## F-24 (works against the real pkgs)

The release binary was driven in tmux against `~/.local/bin/pkgs` at 120×30, 170×26, 100×26,
80×24 and 72×18. Observed: cached rows at once, then `● live HH:MM`; filter `rg` ranks
`ripgrep` first through its bin; `x` toasts `copied: sudo apt remove ripgrep`; recent view
with absolute times; diff view with 109 real changes since snapshot
`20260923T182143-tui-fixture-baseline` and the bottom note `not compared: pipx · pkgs
collected again for this diff`; dups view saying `This pkgs reports no duplicate data.`; help;
sources focus with per-source details; the snapshot prompt, cancelled with `n`. Truecolour
escapes (`38;2;122;162;247`) were present. With `PATH=/usr/bin` the "not found" screen showed
and `q` gave exit 4. The ignored test `the_real_pkgs_speaks_the_contract` passes.

Not exercised against the real pkgs: writing a snapshot (`w` then `y`). It would have created
a file in `~/.local/state/pkgs/snapshots/`, which still holds its 2 files. It is covered
against the fake only.

## F-25 (redraw time and memory)

- `cargo test --release --test perf -- --nocapture`, three runs across the session:
  `worst keystroke-to-redraw with 2000 rows:` 4.836108ms, 2.771668ms, 5.794336ms
  `(bound 16ms)`. Debug build: 38.7 ms.
- `VmRSS` of the release binary after loading 527 real rows: 9 240, 9 256, 9 296 kB
  (`SPEC-tui.md` §10 allows 50 MB at 2 000 rows; 2 000 rows were not measured for memory).

## F-26 (shared state file)

Both TUIs use `$XDG_STATE_HOME/pkgs-tui/state.toml`. This TUI reads the Python TUI's file
(`reads_the_python_tui_file` in `src/state.rs`) and adds `details` and `[reverse]`.
`save_state` in `tui-python/pkgs-tui.py` (line 598) writes only `sidebar`, `recent_window`
and `[sort]`, so a Python session that changes state drops the two additions. The file on
this box was last written on 24 September 2026 and was not changed by this run.

## F-27 (clipboard overwritten during testing)

Driving the real binary in tmux, `x` was pressed on `ripgrep` once. The backend was
`clip.exe`, so the Windows clipboard then held `sudo apt remove ripgrep`. Nothing was run.
Whatever the clipboard held before is gone. At the end of the run the clipboard was set
again, to the invocation of the clean-up script in F-28.

## F-28 (temporary directories left by the tests)

`tests/process.rs`, `tests/cli.rs` and one unit test in `src/state.rs` created a directory
per test under the system temp directory and never removed it. After the run's test and
stress loops, `find /tmp -maxdepth 1 -name 'pkgs-tui-*' | wc -l` gave 1 780 (22 MB):
1 755 `pkgs-tui-fake-*`, 16 `pkgs-tui-cli-*`, 9 `pkgs-tui-state-*`. None predates the run
(`! -newermt '2026-11-11 23:15:00'`: 0).

Fix: each test now removes its own directory (`Drop for Fake`, and `remove_dir_all` at the
end of the two pty tests and the state test). A full `cargo test` after the fix left the
count at 1 780, unchanged. The 1 780 existing directories were not deleted by the run; a
script that removes exactly them was handed over in the run's closing report.

## Probe log

All on 12 November 2026 unless dated otherwise, from `tui-rust/` unless a path is given.

| Command | Result |
|---|---|
| `git status --short \| cut -c1-2 \| sort \| uniq -c` (repo root, before this file existed) | `10  D`, `17  M`, `28 ??` |
| `git status --short -- . ':!tui-rust' \| wc -l` | `0` |
| `git rev-parse --short HEAD`; `--abbrev-ref HEAD` | `25a728a`; `main` |
| `cargo test` | 157 passed, 1 ignored: unit 52, `app` 49, `cli` 5, `perf` 1, `process` 15, `render` 17, `review` 18 |
| `cargo test --test process -- --ignored` | `1 passed` (the real pkgs) |
| `cargo clippy --all-targets`, count of `warning`/`error` lines | `0` |
| `cargo fmt --check` | clean |
| `cargo test --release --test perf -- --nocapture`, last run | `5.794336ms (bound 16ms)` |
| `find /tmp -maxdepth 1 -name 'pkgs-tui-*' \| wc -l`, before and after a full `cargo test` with F-28's fix | 1 780, 1 780 |
| `stat` of `target/release/pkgs-tui` against the newest `src/*.rs` | binary 00:38:18, `src/state.rs` 00:37:46 |
| `cargo test --test process`, 30 runs, before F-23's fix | 4 failing runs |
| `cargo test --test process`, 40 runs, after | 0 failing runs |
| `pkgs --version` (11 November 2026) | `pkgs 0.1.0` |
| `pkgs list --cached --json`, three timings | 184, 172, 165 ms |
| `pkgs list --jsonl` timing (11 November 2026) | 2.266 s, exit 0 |
| `pkgs diff --json --cached` (11 November 2026) | `unrecognized arguments: --cached`, exit 2 |
| first frame with rows through tmux, three runs | 255, 201, 244 ms; bare `echo` 26 ms |
| `grep VmRSS /proc/<pid>/status`, three runs | 9 240, 9 256, 9 296 kB |
| `~/.local/bin/pkgs-tui-rs --version` | `pkgs-tui 0.2.0` |
| `PATH=/usr/bin pkgs-tui`, then `q` | "not found" screen, `EXIT=4` |
| fake pkgs with `PKGS_FAKE_DELAY=8`, `pgrep` 1.5 s and 10.5 s after `q` | 2 processes, then 0 |
| `ls ~/.local/state/pkgs/snapshots/ \| wc -l` after all runs | `2` |
