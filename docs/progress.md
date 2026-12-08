# Progress

Last updated: 2026-12-07

## Where we are

M2 - Workspace TUI is done. `muxlo` now starts a real interface: a sidebar with the tab list, the active
session's screen in the main pane, and a status line. Tabs open, switch, and close with the keyboard alone.

M3 - Projects is half done. The project list is on disk and `muxlo project add|list|remove` works.
The sidebar and project switching are next, and they are what the M3 done conditions ask for.

## What is really in the repo

```text
src/lib.rs               module declarations
src/main.rs              calls cli::run
src/cli.rs               clap commands and dispatch
src/config.rs            read and write ~/.config/muxlo
src/project.rs           Project, Registry - the project list
src/app.rs               TUI state, input modes, key encoding, drawing
src/session.rs           Manager, Session, SessionConfig, TerminalSize, the reader thread
src/session/screen.rs    Screen, Cell, Color, Style, Cursor - the snapshot `app` reads
examples/screen_dump.rs  runs a real program and prints the screen it drew
tests/session_cleanup.rs runs alone so the descriptor count is not disturbed
.github/workflows/ci.yml
```

Dependencies: `alacritty_terminal` 0.26.0, `portable-pty` 0.9.0, `ratatui` 0.30.2, `clap` 4 (derive),
`toml` 1, `serde` 1, `anyhow`.
Crossterm comes in through `ratatui::crossterm`, so there is only one crossterm version to keep straight.

## Done

- Reviewed the first design brief and settled the four main decisions (`AGENTS.md`)
- Wrote `AGENTS.md` and `docs/roadmap.md`
- Picked the terminal emulation library with a working prototype
- Set up CI
- Built `session`: open a pty, start a child, read it on its own thread, parse into screen state, resize,
  report the exit status, and clean up
- Added `session::Manager`, which hands out ids and owns the sessions
- Defined `session::screen::Screen` and made it the only way out of the parser
- Built `app`: the Ratatui interface, three input modes, tabs, and key encoding
- Built `config` and `project`: the project list on disk, plus `muxlo project add|list|remove`

## How a session is put together

One thread per session reads the pty and feeds the parser directly, so there is no queue to grow.
A session's memory is its grid plus its scrollback and nothing else. Backpressure comes from the pty:
a child that prints faster than we read fills the kernel buffer and blocks, which is what a terminal should do.

That thread also reaps the child. It drops the reader and the child handle before publishing the exit status,
so once `Session::wait` returns the descriptors are already closed. `Session::drop` hangs up the pty and
leaves the thread to finish on its own, so dropping a session can never block.

The reader thread and `Session::kill` share one lock around the child killer. The thread marks the child as
reaped under that lock before it calls `wait`, and `kill` returns early when the mark is set. Without that,
closing a tab whose program had already exited would send `SIGHUP` to a pid the kernel may have handed to
someone else. M2 hits that path every time a tab closes on its own, so the guard is not theoretical.

## The screen snapshot

`Session::screen` returns a `Screen`: the size, one `Cell` per visible grid position in row-major order,
the cursor position when it is visible, and whether the child asked for application cursor keys.
It is built from `alacritty_terminal`'s own `renderable_content`, so wide characters, the display offset,
and the cursor already come out adjusted.

Everything in it derives `Serialize` and `Deserialize`. At M4 the same type goes over the socket unchanged.
`app` never names an `alacritty_terminal` type, and `Session` no longer hands one out.

Named colors collapse to their palette index, so the outer terminal keeps using the user's own theme.
Dim named colors map to the plain index and carry the dim attribute instead.

What the snapshot leaves out on purpose: scrollback (only the visible screen is in it), zero-width combining
marks, and the cursor shape. Nothing in M2 needs them.

## How the interface is put together

`app::run` uses `ratatui::try_init` and `ratatui::try_restore`. `try_init` installs a panic hook that puts
the terminal back before the normal hook runs, which is what covers the crash path.

The loop is: read the terminal size, resize every session to the main pane, take a snapshot of the active
session, draw, then wait up to 16 ms for a key. Every session is resized, not just the visible one, so a
background program is already correct when you switch to it.

Three modes. Terminal sends keys to the child. Navigation takes single letters for tabs and modes. Command
reads a line after `:`. `ctrl+g` moves between Terminal and Navigation, and is the only key Terminal mode
keeps for itself.

Key encoding lives in `app`, because `session` only takes bytes. Arrow and Home/End keys follow the
application cursor key mode reported in the snapshot, so programs that set `DECCKM` get `ESC O A` and the
rest get `ESC [ A`.

A tab closes itself when its program exits. When the last tab goes, muxlo exits. Starting a program that
does not exist leaves a message in the status line instead of bringing the interface down.

## Where the config lives

`config::dir` takes `$XDG_CONFIG_HOME/muxlo` when that is set and not empty, and falls back to
`$HOME/.config/muxlo`. No crate for five lines of path building.

`config::write` serializes, writes `<name>.pending`, then renames it over the real file. A crash in the
middle leaves the old file whole. `config::read` treats a missing file as the default value, so a fresh
install needs no setup, but a file it cannot parse is an error that names the file. We never overwrite
something the user hand-edited just because we could not read it.

`project::Registry` is the list itself. `add` canonicalizes the path, refuses anything that is not a
directory, takes the directory name when no `--name` is given, and refuses a name already in the list.
`remove` hands the project back so the caller can report what went.

```toml
[[project]]
name = "muxlo"
path = "/home/noobth/dev/muxlo"
```

The tab layout is not in this file. It gets its own file when the sidebar lands, so writing a layout on
exit can never damage the list the user edits by hand.

## Next

M3 - Projects, second half. The sidebar splits into a project list and a tab list, project switching keeps
each project's sessions alive, and the tab layout goes to its own file under `~/.config/muxlo/`.
That is what the M3 done conditions actually measure.

## Things to keep in mind

- `wezterm-term` is not on crates.io. Only a git dependency or an unofficial fork would work.
- `alacritty_terminal` breaks API between minor versions. Pin it and read the changelog before bumping.
- Ratatui 0.30 splits into `ratatui-core`, `ratatui-widgets` and a backend crate. The public API we use is
  re-exported from `ratatui`, so we never name the subcrates.
- Ratatui writes a style reset and a cursor move on every frame even when nothing changed, so muxlo never
  idles at zero output. Worth measuring when M7 looks at idle CPU.
- We only have Linux here (NixOS, x86_64). CI covers macOS, but nothing on macOS has been run by hand.
- The descriptor and child-process test reads `/proc`, so it only runs on Linux.
- Before M4, closing the TUI kills the child processes. That is on purpose, from the PTY ownership decision.
- No license picked yet.
- We have not checked what Codex CLI's official event interface looks like.

## Checks we ran

`cargo +nightly fmt`, `cargo clippy -- -D warnings`, and `cargo test` all pass.
Twenty-three tests: ten on `session`, six on `app`, six on `project`, plus the descriptor and child-process
check that runs in its own process.

By hand, through `examples/screen_dump.rs` driving the built `muxlo` binary inside a real pty:

- the interface comes up with the sidebar, the shell's prompt in the main pane, and the status line
- `:new vim -u NONE` opens a second tab, and switching back and forth leaves both programs running
- resizing the outer terminal from 20x90 to 30x60 moved vim's `~` markers down ten rows, so vim got
  `SIGWINCH` through muxlo and redrew
- `x` closes a tab, and a tab whose shell runs `exit` closes itself
- `:new nosuchprog` reports the failure in the status line and keeps running
- a wide character still takes two cells after going through the snapshot and Ratatui

Through a pty harness that reads the bytes muxlo writes:

- colored and bold output reaches the outer terminal as `SGR` (`1`, `38;5;1`, `48;5;2`)
- on `q` the alternate screen is left and `stty` reports `icanon echo` again
- a build that panics right after `ratatui::try_init` also leaves the alternate screen and raw mode off

Through the real binary with `XDG_CONFIG_HOME` pointed at a scratch directory:

- `project list` on a fresh install prints nothing and exits 0
- `project add` with no path registers the working directory under its directory name
- `project add <path>` and `--name` both work, and the file on disk is the `[[project]]` list above
- a duplicate name, a missing directory, a file instead of a directory, and removing a name that is not
  there all fail with a message and a non-zero exit, and none of them change the file
- a `projects.toml` full of garbage is reported with the parse error and left exactly as it was
- with `XDG_CONFIG_HOME` unset the list lands in `$HOME/.config/muxlo/projects.toml`
- no `.pending` file is left behind
- `muxlo` with no command still opens the workspace

Earlier, through `examples/screen_dump.rs` on `session` alone:

- `zsh -f -i` drew its prompt, echoed typed input, and ran the command
- `vim -u NONE` took input and drew a full screen
- `top -b -n 1` and `less` both drew correctly, including the pager's alternate screen and paging input
- `htop` is not installed here, so it is still unchecked

## Toolchain

- rustc 1.100.0 (stable, default), nightly installed (rustfmt 1.11.0-nightly)
- edition 2024
