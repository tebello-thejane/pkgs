# PLAN — pkgs-tui (Rust), written from scratch

Spec: `../SPEC-tui.md`. Contract: `../SPEC-pkgs.md` §5–§6. Record of choices: `NOTES.md`.
No file of the previous implementation (commit `1d7f790`) was read or reused.
Nothing is committed; the base is `25a728a` on `main`.

## Steps

- [x] 1. Crate scaffold: `Cargo.toml`, `src/lib.rs`, `src/main.rs`
- [x] 2. Contract types: `src/model.rs` (Package, Source, Envelope, stream events, Duplicates, Diff)
- [x] 3. Pure logic: `src/fuzzy.rs`, `src/timefmt.rs`, `src/text.rs`, `src/sort.rs`
- [x] 4. Edges: `src/clipboard.rs`, `src/state.rs`, `src/cli.rs`
- [x] 5. Process layer: `src/pkgs.rs` (cache read, live stream, diff, snapshot)
- [x] 6. Application state and key map: `src/app.rs`
- [x] 7. Look: `src/theme.rs`, `src/ui.rs`
- [x] 8. Tests: unit tables in `src/*.rs`, `tests/app.rs`, `tests/process.rs` against
      `../tui-fixtures/bin/pkgs`, `tests/render.rs` with `tests/golden/*.txt`, `tests/cli.rs`
      in a pseudo-terminal, `tests/perf.rs`; own fixtures in `tests/fixtures/`
- [x] 9. Run against the real `pkgs` in a pty (tmux) and fix what the screen shows
- [x] 10. Independent review (16 entries): 15 fixed and pinned in `tests/review.rs`, the
      test-coverage entry closed except a hung-child case (`FINDINGS.md` F-22)
- [x] 11. `README.md`; release build at `target/release/pkgs-tui`, which
      `~/.local/bin/pkgs-tui-rs` already points to
- [x] 12. `FINDINGS.md`, ground-truth report
