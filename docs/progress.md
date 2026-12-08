# Progress

Last updated: 2026-12-07

## Where we are

M2 - Workspace TUI is done. `muxlo` now starts a real interface: a sidebar with the tab list, the active
session's screen in the main pane, and a status line. Tabs open, switch, and close with the keyboard alone.

M3 - Projects is done. Many projects live side by side in one interface, each with its own tabs and its own
working directory, and both the project list and the tab layout survive a restart. M4 is next.

## What is really in the repo

```text
src/lib.rs               module declarations
src/main.rs              calls cli::run
src/cli.rs               clap commands and dispatch
src/config.rs            read and write ~/.config/muxlo
src/project.rs           Project, Registry - the project list
src/app.rs               TUI state, input modes, key encoding, drawing
src/app/layout.rs        the tab layout written to ~/.config/muxlo/layout.toml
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
- Gave `app` one workspace per project, with a split sidebar, project switching, and a saved tab layout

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

Three modes, named after Helix: Insert sends keys to the child, Normal takes muxlo's own keys, and Command
reads a line after `:`. `ctrl+g` moves between Insert and Normal, and is the only key Insert mode keeps for
itself. Helix leaves Insert with `Esc`, which we cannot use because the child needs it.

## The keymap

The user asked for a Helix-shaped keymap, so the bindings come from Helix's defaults wherever Helix has an
opinion. A muxlo tab is a Helix buffer: `gn`, `gp` and `ga` are the same keys Helix binds to
`goto_next_buffer`, `goto_previous_buffer` and `goto_last_accessed_file`. Projects have no Helix
counterpart, so they take the vertical axis while tabs take the horizontal one.

Normal mode:

| key | what it does |
|---|---|
| `i` | Insert mode |
| `:` | Command mode |
| `h` `l`, left, right | previous, next tab |
| `j` `k`, down, up | next, previous project |
| `1` to `9` | that tab |
| `g` | goto prefix |
| space | menu prefix |

After `g`:

| key | what it does | Helix |
|---|---|---|
| `n` `p` | next, previous tab | `goto_next_buffer`, `goto_previous_buffer` |
| `a` | the tab we were on before | `goto_last_accessed_file` |
| `h` `l` | first, last tab | `goto_line_start`, `goto_line_end` |
| `g` `e` | first, last project | `goto_file_start`, `goto_last_line` |

After space:

| key | what it does | Helix |
|---|---|---|
| `n` | new tab | - |
| `q` | close tab | `wclose`, which Helix puts on `ctrl-w q` |

A prefix waits for exactly one key and then clears, the way Helix's minor modes do. Any key it does not
know, `Esc` included, just drops it. The status line swaps its hint for the prefix menu while one is open,
which is the single-line version of Helix's popup.

Two deliberate departures. `1` to `9` select a tab directly, where Helix reads digits as a count; with the
tab numbers already drawn in the sidebar, the direct jump is worth the inconsistency. And quitting is
`:q` only, as in Helix, so the bare `q` that M2 and M3 had is gone.

Commands: `:new [program args...]`, `:close`, `:project <name>`, `:q` and `:quit`.

Key encoding lives in `app`, because `session` only takes bytes. Arrow and Home/End keys follow the
application cursor key mode reported in the snapshot, so programs that set `DECCKM` get `ESC O A` and the
rest get `ESC [ A`.

A tab closes itself when its program exits. Starting a program that does not exist leaves a message in the
status line instead of bringing the interface down.

Losing the last tab no longer quits, which it did in M2. With many projects on screen, quitting because one
of them ran out of tabs is the wrong guess, so an empty workspace shows a hint and drops into Navigation.
`q` is the only way out.

## Workspaces

`App` holds one `Workspace` per project and a single `session::Manager` that owns every session across all
of them. Switching projects only moves an index, so nothing is killed and nothing is restarted.

A workspace is opened the first time you visit it. `pending: Option<Vec<layout::Tab>>` carries what to
spawn: `Some` means it has never been opened, and `take()` on the first visit both drains the saved tabs and
marks it opened. An empty saved list means a fresh project, so it gets the default shell. Ten registered
projects therefore cost nothing at launch.

Tabs spawn in the project's directory. That is what "working directory per project" means here: the project
owns the directory, and a tab does not carry one of its own. We do not follow a shell that cds elsewhere,
because we would have to read the child's state to know.

`layout.toml` is keyed by project name:

```toml
active = "alpha"

[[workspace]]
project = "alpha"
active = 1

[[workspace.tab]]
program = "/bin/sh"
args = []
```

Saving walks every workspace, including ones nobody opened this run, and writes their pending list straight
back. A project you have not touched in weeks keeps its tabs. A project dropped from `projects.toml` falls
out on the next save, because workspaces are built from the registry.

The write happens once, on exit, so a crash loses the layout. Writing on every change would mean a file
write per tab switch. M4 moves the sessions into the daemon and the question goes away.

One tradeoff: with no projects registered, muxlo makes a workspace for the working directory and persists it
under the directory's name. Two different directories with the same name share an entry. That restores a
slightly wrong tab list and nothing worse, and it keeps the no-config path working the way M2 did.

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

The tab layout is not in this file. It has its own `layout.toml`, so writing a layout on exit can never
damage the list the user edits by hand.

## Next

M4 - Daemon and Persistence. Split out `muxlod`, put the socket under the runtime directory at `0600`, and
move `session` ownership into it. The ownership rule has held so far: `app` only ever sees `Screen` and the
command methods on `Manager`, and both are already plain serializable data.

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
Thirty-five tests: ten on `session`, fifteen on `app`, six on `project`, three on `app::layout`, plus the
descriptor and child-process check that runs in its own process.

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

With three registered projects, driving the built binary inside a real pty:

- the sidebar shows a `PROJECTS` section and a `TABS` section, with the active one marked in each
- the badge reads `INS` at startup and `NOR` after `ctrl+g`, and the hint lists the Normal mode keys
- a pending `g` or space swaps the hint for that prefix's menu
- `space n` opens a tab, `gp` steps back one, `ga` returns to the tab we left
- `gh` lands on the first tab and `ge` on the last project
- bare `q` does nothing now, and `:q` quits
- `j` opens `beta` for the first time and its shell reports `beta`'s own directory from `pwd`
- a shell left running in `alpha` still held `ALPHA-MARK` after a round trip through `beta`
- `:new vim -u NONE` in `alpha`, then two projects down to `gamma`, then `q`, wrote the expected
  `layout.toml`, including `beta`'s tabs from an earlier run that this run never visited
- restarting came back on `gamma`, and walking up to `alpha` brought back both tabs with `vim` selected
  and really running
- `:project beta` jumps by name, `:project nosuch` leaves `no project named nosuch` in the status line
- closing the last tab leaves `no tabs here - press n to open one` and Navigation mode, and does not quit
- `project remove gamma` drops `gamma` from `layout.toml` on the next save, and the start project falls
  back to the first one
- with nothing registered, muxlo still opens one workspace for the working directory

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
