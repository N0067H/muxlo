# Progress

Last updated: 2026-12-07

## Where we are

M1 - Terminal Core is done. The `session` module runs programs on ptys, keeps their screens, and owns them
through a registry. M2 is next.

## What is really in the repo

```text
src/lib.rs             pub mod session
src/session.rs         Manager, Session, SessionConfig, TerminalSize, the reader thread
src/main.rs            placeholder until the CLI exists
examples/screen_dump.rs  runs a real program and prints the screen it drew
tests/session_cleanup.rs runs alone so the descriptor count is not disturbed
.github/workflows/ci.yml
```

Dependencies: `alacritty_terminal` 0.26.0, `portable-pty` 0.9.0, `anyhow`.

## Done

- Reviewed the first design brief and settled the four main decisions (`AGENTS.md`)
- Wrote `AGENTS.md` and `docs/roadmap.md`
- Picked the terminal emulation library with a working prototype
- Set up CI
- Built `session`: open a pty, start a child, read it on its own thread, parse into screen state, resize,
  report the exit status, and clean up
- Added `session::Manager`, which hands out ids and owns the sessions

## How a session is put together

One thread per session reads the pty and feeds the parser directly, so there is no queue to grow.
A session's memory is its grid plus its scrollback and nothing else. Backpressure comes from the pty:
a child that prints faster than we read fills the kernel buffer and blocks, which is what a terminal should do.

That thread also reaps the child. It drops the reader and the child handle before publishing the exit status,
so once `Session::wait` returns the descriptors are already closed. `Session::drop` hangs up the pty and
leaves the thread to finish on its own, so dropping a session can never block.

## Next

M2 - Workspace TUI. Start with the serializable screen snapshot, so the TUI never touches parser types,
then put Ratatui and Crossterm on top of it.

## Things to keep in mind

- `Session::with_screen` still hands out `alacritty_terminal` types. That is fine while there is no `app`,
  but M2 has to define a serializable screen snapshot before the TUI reads anything.
- `wezterm-term` is not on crates.io. Only a git dependency or an unofficial fork would work.
- `alacritty_terminal` breaks API between minor versions. Pin it and read the changelog before bumping.
- We only have Linux here (NixOS, x86_64). CI covers macOS, but nothing on macOS has been run by hand.
- The descriptor and child-process test reads `/proc`, so it only runs on Linux.
- Before M4, closing the TUI kills the child processes. That is on purpose, from the PTY ownership decision.
- No license picked yet.
- We have not checked what Codex CLI's official event interface looks like.

## Checks we ran

`cargo +nightly fmt`, `cargo clippy -- -D warnings`, and `cargo test` all pass.
Eight tests: seven unit tests on `session`, plus the descriptor and child-process check that runs in its own process.

By hand, through `examples/screen_dump.rs`:

- `zsh -f -i` drew its prompt, echoed typed input, and ran the command
- `vim -u NONE` took input and drew a full screen; shrinking it from 80 to 30 columns moved its `~` markers
  down three rows, so vim got `SIGWINCH` and redrew
- `top -b -n 1` and `less` both drew correctly, including the pager's alternate screen and paging input
- `htop` is not installed here, so it is still unchecked

## Toolchain

- rustc 1.100.0 (stable, default), nightly installed (rustfmt 1.11.0-nightly)
- edition 2024
