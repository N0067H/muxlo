# Progress

Last updated: 2026-12-07

## Where we are

M0 - Foundation. The docs are done. No code work has started.

## What is really in the repo

- Just what `cargo new` gives you: `Cargo.toml` and a `Hello, world!` in `src/main.rs`.
- No dependencies. One commit (`init`).
- No features built.

## Done

- Reviewed the first design brief and settled the four main decisions (`AGENTS.md`)
- Wrote `AGENTS.md`
- Wrote `docs/roadmap.md` (M0 through M7, with done conditions)

## Next

M0 terminal emulation check. Write a prototype that starts a shell with `portable-pty` and pushes its output through both `alacritty_terminal` and `wezterm-term` to get a screen grid. Write the result into the decisions section of `AGENTS.md`.

## Things to keep in mind

- We only have Linux here (NixOS, x86_64). We cannot test macOS, so every macOS item stays marked unverified.
- Before M4, closing the TUI kills the child processes. That is on purpose, from the PTY ownership decision.
- No license picked yet.
- We have not checked what Codex CLI's official event interface looks like.

## Checks we ran

None. There is no code yet.

## Toolchain

- rustc 1.100.0 (stable, default), nightly installed (rustfmt 1.11.0-nightly)
- edition 2024
