# pkgs-tui-hs (spike)

The `pkgs` browser again, in Haskell with [brick](https://hackage.haskell.org/package/brick)
3.1. A spike, to compare with `../tui-rust`, which stays the TUI that `pkgs` launches. Spec:
`../SPEC-tui.md`.

## Build and run

The toolchain comes from [GHCup](https://www.haskell.org/ghcup/): GHC 9.10.3 and cabal 3.16.
`cabal.project` pins the compiler and the Hackage index.

```bash
ghcup install ghc 9.10.3
ghcup install cabal 3.16.1.0
cabal update
cabal build all
cabal run pkgs-tui-hs            # or: cabal run pkgs-tui-hs -- --view recent ekph
cabal test --test-show-details=direct
```

The keys are those of `../tui-rust/README.md`; `?` lists them.

## Layout

| file | holds |
|---|---|
| `src/Pkgs/Model.hs` | the JSON contract as types |
| `src/Pkgs/Logic.hs` | fuzzy ranking, times, paths, sorting |
| `src/Pkgs/Process.hs` | running pkgs, clipboard backends |
| `src/Pkgs/App.hs` | the application: `onKey` and `onMsg` return a new state and a list of effects |
| `src/Pkgs/UI.hs` | drawing |
| `app/Main.hs` | arguments, threads, terminal |
| `test/Spec.hs` | tests, on the fixtures and fake `pkgs` shared with the Rust TUI |

## Compared with tui-rust

Measured on 29 December 2026 on one WSL2 machine, both driving the same `pkgs` with 531
packages. First frame is the time until rows show, polled through tmux, six interleaved runs.

| | Haskell | Rust |
|---|---|---|
| first frame with rows | 138–280 ms | 152–296 ms |
| resident memory, live | 32–34 MB | 9.4–9.5 MB |
| filter keystroke to frame, 2 000 rows | 5–8 ms | 4.8 ms (from its `NOTES.md`) |
| binary, stripped | 19.8 MB | 1.6 MB |

`pkgs list --cached --json` alone takes 150–180 ms, so it, not the language, sets the first frame.

## Left out

- The state file: sort, sidebar and window are not remembered.
- `--color` (only `NO_COLOR` and the 16 ANSI colours) and a scroll bar.
- Golden frames. The tests check frame widths and content instead.
- Snapshots are tested as an effect, never written with the real `pkgs`.
