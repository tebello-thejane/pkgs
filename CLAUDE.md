# CLAUDE.md

`pkgs` (Python CLI, `pkgs/pkgs.py`) inventories every package manager on the box. `pkgs-tui`
(Rust, `tui-rust/`) browses that inventory. They meet only at the JSON contract in
`SPEC-pkgs.md` §6. `tui-haskell/` is a spike of the same browser, not the one `pkgs` launches.

## Commands

```bash
# Python: each test file is its own executable and takes no arguments
for t in pkgs/tests/test_*.py; do ./"$t" || break; done
uv run --no-project --python 3.14 --with pytest pytest pkgs/tests -k prefers_path   # select tests
./pkgs/pkgs.py --smoke                        # real sources, one line each

# Rust, from tui-rust/
cargo test
cargo test --release --test perf              # the 16 ms redraw bound
cargo test -- --ignored                       # against the real pkgs on PATH
cargo clippy --all-targets && cargo fmt --check
UPDATE_GOLDEN=1 cargo test --test render      # only for an intended visual change

# Haskell spike, from tui-haskell/ (GHC and cabal from GHCup)
cabal build all && cabal test --test-show-details=direct
```

`pkgs` with no arguments, or with an unknown first word, execs the full-screen TUI. From a
script or agent, always name a subcommand and give it a flag: `./pkgs/pkgs.py list --json`.

The installed `pkgs` and `pkgs-tui` are usually symlinks into this checkout: an edit to
`pkgs.py` is live at once; a TUI change is live after `cargo build --release`.

## Rules that hold the design together

- **Nothing here mutates packages.** `commands.*` values are strings to show or copy. No code
  path runs them. Adapters call only read-only manager commands.
- **Facts come from pkgs.** The TUI has no adapter knowledge, derives no identity, computes no
  duplicates and reads no pkgs file (cache, snapshots). If it needs a fact, add it to pkgs.
- **The JSON contract is schema 1.** Adding a field is free; renaming or removing one bumps
  `schema`.
- **`pkgs.py` stays one file, standard library only.**
- **Identity is `(source, instance_id)`**, never `(source, name)`, which is not unique.
- **A failed source is unobserved, not empty.** `diff` never reports its packages as removed,
  and an incomplete run never overwrites `last.json`.

## Adapters

`collect()` does the I/O through `self.run()`, which applies the timeout. `parse()` is pure and
takes only what `collect()` returned. Tests feed fixtures to `parse()`; no test runs a package
manager. `loose` runs last, because it lists only files that no other adapter claimed through
`exposed_paths()`.

## Specs versus code

The specs describe the target. `pkgs` 0.1.0 has no `duplicates` subcommand, emits no
`instance_id`, `run_id` or `duplicates`, and rejects `--cached` / `--run` on `diff` and
`snapshot`. Check the code before relying on a spec section.

- `tui-rust/README.md` lists where the TUI departs from `SPEC-tui.md` (V-codes). Add to that
  table when a change departs further.
- `tui-rust/NOTES.md` is append-only. `tui-rust/FINDINGS.md` IDs are never renumbered.
- `pkgs/PLAN.md`, `tui-rust/PLAN.md` and `tui-rust/PROMPT.md` are records of finished work, not
  current instructions.

## Conventions

- Every `.py` file is an executable PEP 723 uv script requiring Python 3.14, run as
  `./file.py`.
- Commit subjects: `<gitmoji> <scope>: <Sentence-case subject>`, for example
  `🐛 pkgs: Route a value-less --config to argparse`. Scopes in use: `pkgs`, `tui-rust`,
  `spec`, `docs`, `root`.
- The repository is public. Fixtures are captures from a real machine: strip user names, host
  names and home paths before adding one.
- `*.local` and `*.local.*` paths are ignored by git; private notes go there.
