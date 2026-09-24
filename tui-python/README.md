# pkgs-tui (Python / Textual)

Browser over the `pkgs` inventory. Spec: `../SPEC-tui.md`. Plan: `PLAN.md`.

Run: `pkgs-tui-py [QUERY]` (symlink to `pkgs-tui.py`). Tests: `./tests/test_*.py`;
golden renders regenerate with `./tests/test_snapshots.py --snapshot-update`.

Action keys copy commands to the clipboard; nothing is executed.

## Install

```bash
chmod +x ~/dev/personal/pkgs/tui-python/pkgs-tui.py
ln -sfn ~/dev/personal/pkgs/tui-python/pkgs-tui.py ~/.local/bin/pkgs-tui-py
```

Do not create `~/.local/bin/pkgs-tui`; that slot is reserved for whichever
implementation wins the evaluation.
