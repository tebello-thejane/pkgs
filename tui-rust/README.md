# pkgs-tui (Rust)

ratatui implementation of `../SPEC-tui.md` over `../SPEC-pkgs.md`.

    cargo build --release
    ln -sfn $PWD/target/release/pkgs-tui ~/.local/bin/pkgs-tui-rs
    pkgs-tui-rs [--pkgs-bin PATH] [--clipboard clip|wl|x|osc52] [--no-cache] [--source S,S] [--view all|recent|diff|dups] [--since 1h|24h|7d|30d] [--ascii] [QUERY]

Tests: `cargo test` (offline: `cargo test --offline`). Goldens under `tests/golden/`;
regenerate deliberately with `UPDATE_GOLDEN=1 cargo test --test render`.
Fake pkgs for tests: `../tui-fixtures/bin/pkgs`, driven by `PKGS_FAKE_FIXTURE` and
the other `PKGS_FAKE_*` knobs (SPEC-tui §11).

The TUI copies manager commands to the clipboard. It never runs them.

Views: `all`, `recent` (N cycles the window), `diff` (`d`, `w` writes a snapshot
after confirming), `dups` (`D`) — one row per copy of every duplicate command,
with the copy PATH selects marked `→`.

Requires Python 3.13+ era tooling only through pkgs itself; this crate is pure Rust.
Deps are fetched once by cargo; `cargo build --offline` works from the local registry.