# NOTES — append-only

## 11 November 2026, 23:20 — probes before the question round

- `git status --short`: 28 lines, every one ` D tui-rust/…`. The directory did not exist on disk.
- `~/.local/bin/pkgs-tui-rs -> <repo>/tui-rust/target/release/pkgs-tui` exists and dangles.
- `pkgs --version`: `pkgs 0.1.0`. `pkgs list --cached --json`: exit 0, 529 packages, 12 sources.
- Envelope keys from the real tool: `generated_at, host, options, packages, pkgs_version, schema, sources`.
  No `run_id`, no `duplicates`. Package records carrying `instance_id`: 0 of 529.
- Live `pkgs list --jsonl`: 2.27 s, `start` has no `run_id`, `end` is `{"event":"end","exit":0}`.
- `pkgs duplicates --help`: `invalid choice: 'duplicates'`. `pkgs diff --json --cached`: `unrecognized arguments: --cached`, exit 2.
- The shared fixtures in `tui-fixtures/` have the same older shape (no `run_id`, `instance_id`, `duplicates`).
- Toolchain: `cargo 1.98.0-nightly`, crates.io reachable, `ratatui 0.30.2`, `crossterm 0.29.0`.
- Terminal: `WT_SESSION` set, `COLORTERM` empty, `TERM=xterm-256color`.

## 11 November 2026, 23:40 — defaults applied (question round unanswered after 600 s)

- Q1 (pkgs behind the spec): **TUI adapts**, `pkgs.py` untouched.
- Q2 (spec document): **spec untouched**, deviations logged here and in `README.md`.

## 11 November 2026, 23:45 — design choices

- **D1 (TUI library).** Options: ratatui + crossterm; cursive; tui-realm; hand-rolled crossterm.
  Chosen: **ratatui 0.30 + crossterm 0.29** (ratatui's re-export). Immediate-mode suits a single
  table screen, `TestBackend` gives golden renders, and it is what the spec's §10 names.
- **D2 (no async runtime).** One `mpsc` channel fed by an input thread and one short-lived thread
  per pkgs child. Four kinds of child process do not justify tokio.
- **D3 (table drawn by hand, not the `Table` widget).** Needed for per-character match
  highlighting, left-truncated paths, a full-width selection bar and mouse hit-testing.
- **D4 (row identity when `instance_id` is absent).** Options: derive per-source ids as pkgs does
  (forbidden, SPEC-tui §2); refuse to run; generic fallback. Chosen: use `instance_id` when the
  record has it, otherwise the opaque pair `name` + `path`. It encodes no adapter rule. It is only
  a selection key; nothing is sent back to pkgs from it.
- **D5 (which observation `d` and `w` name).** `--run ID` after a live `end` whose `start` carried
  `run_id`; `--cached` while showing a cache whose envelope carried `run_id`; otherwise no flag,
  because today's pkgs rejects both. The no-flag case makes pkgs collect again, so the diff view
  and the snapshot prompt say so on screen.
- **D6 (duplicates with today's pkgs).** The dups view states that this pkgs reported no duplicate
  data. The TUI never computes duplicates itself (SPEC-tui §2).
- **D7 (colour).** Truecolour when `COLORTERM` says so or `WT_SESSION` is set, else the 16 ANSI
  colours, none under `NO_COLOR`; `--color` overrides. Body text keeps the terminal's own
  foreground, so the palette works on light and dark backgrounds. Every state has its own glyph.
- **D8 (details pane docking).** Bottom below 150 columns, right at 150 and above (SPEC-tui §12
  allows either).
- **D9 (state file).** Same path and keys as the Python TUI (`sidebar`, `recent_window`, `[sort]`),
  plus `details` and `[reverse]`, which the Python reader ignores.

## 12 November 2026, 00:10 — built, run against the real pkgs, measured

- First compile passed; `cargo test`: 133 passed (49 unit, 47 app, 5 cli, 14 process, 17 render,
  1 perf), 1 ignored. The ignored test runs the real pkgs and passes: `1 passed … 14 filtered out`.
  `cargo clippy --all-targets`: 0 warnings.
- Driven in tmux against the real pkgs at 120×30, 170×26, 72×18 and 100×26 (`--ascii`,
  `--no-cache`, `--source cargo,uv`), and with `PATH=/usr/bin` (missing pkgs: exit 4).
- Truecolour confirmed in the captured escapes (`38;2;122;162;247`), detected through `WT_SESSION`.
- `pkgs list --cached --json`: 184, 172, 165 ms. First frame holding rows, polled through tmux:
  255, 201, 244 ms; tmux showing a bare `echo`: 26 ms. RSS with 527 rows: 9 240–9 296 kB.
- Keystroke to redraw with 2 000 rows (`tests/perf.rs`): 4.8 ms release, 38.7 ms debug.

## 12 November 2026, 00:10 — choices made while building

- **D10 (a failed source keeps its known rows).** Options: drop them as the stream's empty
  `packages` says; keep them marked unconfirmed. Chosen: keep. The source was not observed, so
  nothing says the packages are gone; pkgs keeps `last.json` on the same reasoning (SPEC-pkgs §6.1).
- **D11 (malformed line message).** The fake pkgs wrote a Python traceback to stderr after the TUI
  killed it for a malformed line, and the status bar showed `Traceback (most recent call last):`.
  The message is now the malformed line; stderr is used only when the stream itself gave no cause.
- **D12 (selection before the user moves).** A live source reporting before the cache dragged
  the selection to its first row (seen on the real pkgs: `agentwatch-tui`, row 11). The
  selection now follows identity only after the user has moved it.
- **D13 (diff columns).** With real data the 30-column `CHANGE` cell truncated every Ubuntu
  version pair. The diff view drops `VERSION` and lets `CHANGE` take the width it needs.
- **D14 (no jiff).** Timestamps are parsed by hand (civil date arithmetic plus the written
  offset) and shown in the civil time pkgs wrote. One dependency fewer, and renders do not
  depend on the machine's time zone.
- **D15 (install hint).** The "not found" screen names `pkgs/pkgs.py` beside the directory the
  binary was built from (`CARGO_MANIFEST_DIR`), so the source carries no machine path.
- **D16 (pty tests).** `tests/cli.rs` runs the binary under `/usr/bin/script`, after `stty cols
  120 rows 30`: a pty made by `script` has size 0×0 until told otherwise.

## 12 November 2026, 00:35 — independent review, and what was done about it

A separate agent reviewed the crate against SPEC-tui without seeing this record's reasoning.
It reported 16 entries, 14 proven by a failing probe in a scratch copy. All were acted on;
each has a test in `tests/review.rs` (and one in `tests/process.rs`). They are listed in
`FINDINGS.md` as F-06 to F-21.

- **D17 (selection identity is taken before rows move).** `visible` holds indices into `rows`.
  `on_source` and `on_end` changed `rows` and then looked the selection up through the old
  indices, so it drifted during a refresh and ended on the wrong row when a source disappeared.
  The key is now captured first and handed to the rebuild. This supersedes the mechanism behind
  D12, not its rule.
- **D18 (an invalidated diff retires its request number).** A reply still in flight for the old
  observation was accepted after `end` or a snapshot. It is now dropped, and the diff view keeps
  its selection across the reload.
- **D19 (lone surrogates).** Options: fail the run (as before); drop the record; show U+FFFD.
  Chosen: U+FFFD, plus a refusal to copy any text that holds one, so the loss is on screen and
  never reaches the clipboard as a command that looks right.
- **D20 (fallback key includes `extra`).** Supersedes D4's "name + path": the real cache has two
  Flatpak rows with the same name and path. Still opaque, still no adapter rule.
- **D21 (bottom dock is twelve lines).** Eleven cut the duplicates block at 80×24. The block
  now also comes before `extra` and uses one line per copy with the path cut on the left.
- **D22 (toasts all last 3 s).** Error toasts lasted 6 s; SPEC-tui §5 says 3 s for both.
- **D23 (test wrapper scripts are written by a child).** `tests/process.rs` failed 4 runs in 30
  with `Text file busy`: a thread forked while another still held a script open for writing.
  After the change: 0 failures in 40 runs.

## 12 November 2026, 00:40 — closing probes

- `cargo test`: 157 passed, 1 ignored (unit 52, app 49, cli 5, perf 1, process 15, render 17,
  review 18); the ignored real-pkgs test passes; clippy 0 lines; `cargo fmt --check` clean.
- **D24 (tests clean up after themselves).** The run's test loops left 1 780 directories in the
  system temp directory. Each test now removes its own; a full run leaves the count unchanged.
  The existing ones were left in place, with a clean-up script handed over (`FINDINGS.md` F-28).
- Not done: a timeout for a hung pkgs child (`FINDINGS.md` F-22). Nothing in SPEC-tui asks for
  one, and choosing its length and whether quitting kills the child is a design decision.
- Not exercised against the real pkgs: writing a snapshot, because it creates a file.
