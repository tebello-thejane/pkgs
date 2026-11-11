# PROMPT — tui-rust rewrite (unattended run, 11 November 2026)

## Task, verbatim

> I want you to rewrite the Rust TUI completely from scratch. do not use any code from the old, ugly one. Make smart decisions for TUI library, useability, look and feel, &c. If you can provide a better UI than the spec, then do so. Make it work and make it beatiful. Remember, ultimately the TUI HAS to get its info from the simple `pkgs` app.

## Question round (one round, asked once)

Both questions went unanswered after 600 s. Each took its recommended default.

| code | question | default applied |
|---|---|---|
| Q1 (pkgs behind the spec) | Real `pkgs` 0.1.0 emits no `instance_id`, `run_id` or `duplicates`, has no `duplicates` subcommand, and `diff`/`snapshot` reject `--cached` and `--run`. How should the TUI handle the gap? | **TUI adapts.** `pkgs.py` untouched. The TUI works with today's pkgs and switches the spec paths on by itself when pkgs starts emitting `run_id`/`duplicates`. |
| Q2 (spec document) | Where the new UI deviates from `SPEC-tui.md`, what happens to the spec? | **Leave the spec, log deviations** in `tui-rust/README.md` and `tui-rust/NOTES.md`. |
