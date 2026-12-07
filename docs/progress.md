# Progress

Last updated: 2026-12-07

## Where we are

M0 - Foundation. The parser choice is settled and CI is in place. Next is M1.

## What is really in the repo

- `Cargo.toml` with no dependencies yet, and a `Hello, world!` in `src/main.rs`.
- `.github/workflows/ci.yml`: nightly `cargo fmt --check`, then clippy and tests on Linux and macOS.
- No features built.

## Done

- Reviewed the first design brief and settled the four main decisions (`AGENTS.md`)
- Wrote `AGENTS.md` and `docs/roadmap.md`
- Picked the terminal emulation library with a working prototype
- Set up CI

## What the prototype showed

The prototype lives outside the repo, under the session scratch directory. It ran a real `sh` through a real PTY with `portable-pty`, captured 89 bytes of `ls --color=always` output, and fed the same bytes to both parsers.

- Text, colors, and cursor position: `alacritty_terminal` and `vt100` matched exactly. Both clear the M0 bar.
- Resize, shrink 40 to 20 columns: `vt100` cut each row at 20 and dropped the middle of a wrapped line. `alacritty_terminal` rewrapped it and moved the earlier part into scrollback with nothing lost.
- Resize, grow 20 to 40 columns: `vt100` left the line broken in two. `alacritty_terminal` joined it back.
- Wide characters (Korean): both correct, with different ways of marking the second cell.
- Screen snapshot: `alacritty_terminal` serializes its `Grid` with serde and reads it back unchanged. `vt100` has no serde, but it can dump the screen as escape bytes with `contents_formatted()` and replay them.
- Weight: `vt100` is 6 dependencies and a 0.8 s cold build. `alacritty_terminal` is 39 dependencies and 7.3 s.

Resize decided it. The reasoning is written up in `AGENTS.md`.

## Next

M1 - Terminal Core. Add `alacritty_terminal`, `portable-pty`, and `anyhow` along with the code that uses them, then build the `session` module: open a PTY, start a child process, read output on its own path with a bounded channel, and keep the screen state.

## Things to keep in mind

- `wezterm-term` is not on crates.io, so it was never a real option. Only a git dependency or an unofficial fork would work.
- `alacritty_terminal` breaks API between minor versions. Pin it and read the changelog before bumping.
- We only have Linux here (NixOS, x86_64). CI covers macOS, but nothing on macOS has been run by hand yet.
- Before M4, closing the TUI kills the child processes. That is on purpose, from the PTY ownership decision.
- No license picked yet.
- We have not checked what Codex CLI's official event interface looks like.

## Checks we ran

`cargo +nightly fmt`, `cargo clippy -- -D warnings`, `cargo test` all pass. There is no code to test yet, so the test run is 0 tests.

## Toolchain

- rustc 1.100.0 (stable, default), nightly installed (rustfmt 1.11.0-nightly)
- edition 2024
