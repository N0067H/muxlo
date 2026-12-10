# Progress

Last updated: 2026-12-10

## Where we are

M2 - Workspace TUI is done. `muxlo` now starts a real interface: a sidebar with the tab list, the active
session's screen in the main pane, and a status line. Tabs open, switch, and close with the keyboard alone.

M5 - Agent Integration is done. Claude Code and Codex both report their own state through their own
official interface, the sidebar marks which session wants you, and `]a` jumps to it.

M6 - Developer Experience is under way. Keys are data, the palette is that same action list with a filter
over it, a project says what it opens with, and the sidebar shows which repositories are dirty. Worktree
management is what remains.

## What is really in the repo

```text
crates/muxlo-protocol/      the wire: plain data, no terminal and no interface
  src/screen.rs             Screen, Cell, Color, Style, Cursor, TerminalSize
  src/message.rs            SessionId, Request, Response, Spawn, SessionInfo, Status
  src/frame.rs              length-prefixed frames, the size limit, the version
  src/socket.rs             where the socket lives and who may reach it

crates/muxlod/              the daemon: the only thing that touches a pty
  src/main.rs               calls server::serve
  src/server.rs             listener, one thread per client, Manager behind a lock
  src/session.rs            Manager, Session, SessionConfig, the reader thread
  src/session/screen.rs     turns a parser grid into a protocol Screen
  examples/screen_dump.rs   runs a real program and prints the screen it drew
  tests/session_cleanup.rs  runs alone so the descriptor count is not disturbed

crates/muxlo/               the client
  src/main.rs               calls cli::run
  src/cli.rs                clap commands and dispatch
  src/client.rs             connects to the daemon, starts one when none answers
  src/config.rs             read and write ~/.config/muxlo
  src/project.rs            Project, Registry - the project list
  src/agent.rs              reads each agent's own event shape into one state
  src/git.rs                branch and dirty state, read by running git
  src/app.rs                TUI state, input modes, key encoding, drawing
  src/app/feed.rs           the input and screen threads the event loop waits on
  src/app/keymap.rs         keys to named actions, and the user's overrides
  src/app/layout.rs         the tab layout written to ~/.config/muxlo/layout.toml

.github/workflows/ci.yml
```

`muxlo` does not depend on `muxlod`, so nothing in the client can reach a pty by accident. The protocol
crate pulls in neither `alacritty_terminal` nor `ratatui`, so both sides share types without sharing weight.

Dependencies: `alacritty_terminal` 0.26.0 and `portable-pty` 0.9.0 in the daemon, `ratatui` 0.30.2, `clap` 4
(derive), `toml` 1 and `serde_json` 1 in the client, `postcard` 1 and `serde` 1 in the protocol, `anyhow`
everywhere.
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
- Split the repo into three crates and moved pty ownership into `muxlod`, leaving the TUI a client
- Added `agent`: both agents' official event interfaces, the state on each tab, and the attention jump
- Turned the keymap into data: named actions, `keys.toml` overrides, and hints generated from the bindings
- Added the command palette on `space ?`, built from the same action list
- Gave projects a tab preset and took the tab list out of `layout.toml`
- Added the Git status display: branch in the status line, a mark in the sidebar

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

A project can also say what it opens with:

```toml
[[project]]
name = "muxlo"
path = "/home/noobth/dev/muxlo"

[[project.tab]]
program = "zsh"

[[project.tab]]
program = "vim"
args = ["-u", "NONE"]
```

A project with no `[[project.tab]]` still gets a single shell, and `project add` writes none, so the
simple case stays simple.

## The daemon

The ownership rule paid off. `app` only ever saw `Screen` and a handful of command methods, so moving the
pty into another process was a change of caller, not a rewrite. `Manager` and `Session` are untouched except
for a label, a stored config and a revision counter.

The socket lives at `$XDG_RUNTIME_DIR/muxlo/daemon.sock`. The directory is created `0700` and the socket set
to `0600`; if the directory is already there we refuse to use it unless it is a real directory with nothing
granted to group or other. There is no `/tmp` fallback: without `XDG_RUNTIME_DIR` there is nowhere private
to put a socket, and guessing a path in a world-writable directory is how this goes wrong. macOS will need
its own answer when someone can test it. A unix socket path cannot exceed 103 bytes, so we check that up
front and say so rather than failing to bind much later with nothing on screen.

Binding refuses to start when another daemon answers on the socket, and clears the file when nothing does.
Each client gets a thread, and they share one `Mutex<Manager>`. There is no async runtime: a multiplexer has
one interface and the odd command, not thousands of connections.

Frames are a little-endian `u32` length and a `postcard` payload, capped at 8 MiB, with the limit checked
before anything is allocated. The first message is a `Hello` carrying the protocol version, and a daemon
that speaks a different one says so instead of misreading the next frame. `postcard` because the screen is
the hot message: JSON would turn a grid into hundreds of kilobytes a frame.

Nobody polls. `Screen` carries a revision that the reader thread bumps on every parser advance and every
resize, and a screen request carries both the revision the client already has and how long it is willing
to wait. The daemon answers at once when the revision moved, and otherwise parks the asking thread on a
condition variable until the session changes or the wait runs out. Revisions start at 1 so `since: 0`
always gets a real screen, which is what a client does on a fresh tab.

The wait is a second a time, so an idle muxlo wakes once a second instead of sixty times. Retargeting does
not have to wait that out: `Wake` nudges the session a client is leaving, which releases the thread parked
on it so the watcher can move to the tab we switched to. `Kill` wakes the session it removes for the same
reason, and so does a reader thread that reaches the end of its pty.

A waiting request must not hold the registry, or input would queue behind it. The registry hands out
`Arc<Session>` and the lock is dropped before the session is touched, so a screen request parked for a
second costs nothing to the keystroke arriving beside it.

Reattach falls out of the labels. The client tags every session it spawns with its project name, and on
start it groups what the daemon already holds by that label. A project with live sessions gets them back in
id order, and only a project with none falls back to `layout.toml`. Without the tag, a second run would
spawn a fresh set and quietly leak the old one.

A tab closes with `Kill`, which drops the session from the registry rather than only signalling it. A
signalled but kept session would come back as a tab on the next run.

The client checks for exited sessions every 500 ms rather than every frame. A tab that closes half a second
late is invisible, and the alternative is a round trip per frame for something that rarely changes.

What is not done: `muxlod` is started with its own process group and its stdio on `/dev/null`, but it does
not call `setsid`, so closing the terminal that first started it may still take it down. That needs a real
test on a desktop, and it needs `libc`.

## Agent state

Each agent publishes its own interface and we read only that. Claude Code runs a command per hook event and
hands it the payload on **stdin**. Codex runs one command on turn completion and hands it the payload as an
**argument**. `muxlo agent claude` and `muxlo agent codex` each parse their own shape, and from there the
path is one: a `Report`, a `Request::Agent`, the daemon, and the state on `SessionInfo`.

```text
Claude Code hook ──stdin──►  muxlo agent claude ──┐
                                                  ├──► Request::Agent ──► muxlod ──► SessionInfo.agent
Codex notify ─────argv───►  muxlo agent codex  ──┘
```

Four states: working, waiting, done, failed. Waiting means the agent is blocked on you — Claude Code's
permission prompt. Done means it finished its turn and the next move is yours. Both want your attention;
waiting is the one that is actually stuck.

The two interfaces are not the same size. Claude Code reports all four. Codex publishes exactly one event,
`agent-turn-complete`, so a Codex session reaches done and never working or waiting. We report what each
one says and leave the rest blank.

A hook event we do not map reports **nothing** rather than clearing. An early version cleared, so an
unrelated `auth_success` notification wiped the mark a permission prompt had just set. Only `SessionEnd`
clears, which is also what stops a mark from outliving the agent that set it.

Sessions carry `MUXLO_SESSION`, which the daemon adds when it hands out the id, so a hook can name itself.
Run the same agent outside muxlo and the hook reports nothing and changes nothing. A hook that fails writes
to stderr and exits zero — a muxlo problem must never disturb the agent it is watching, and a non-zero exit
from a `Stop` hook can block Claude Code.

No event message was needed. The client already asks the daemon for its session list every 500 ms to notice
exits, so agent state rides along on a request that was already being made.

`muxlo agent setup` prints the exact configuration each agent needs. It prints rather than writes: editing
`~/.claude/settings.json` or `~/.codex/config.toml` is the user's call, not ours.

## Keys are data

Every key muxlo handles itself resolves to a named `Action` through a `Keymap`, looked up by
`(Section, Key)`. Sections are `global`, `normal`, and one per prefix: `goto`, `space`, `next`, `previous`.
`Key` is a code plus modifiers, with shift dropped on a character because the character already carries it,
so `A` and `shift+a` are the same key.

`~/.config/muxlo/keys.toml` layers over the defaults:

```toml
[global]
"ctrl+b" = "toggle-mode"

[normal]
"i" = "none"
"w" = "insert"

[space]
"t" = "new-tab"
```

Overrides are additive, the way Helix does it: binding `w` to insert leaves `i` inserting too. `none`
removes a binding, which is the only way to take a default away.

Action names are the same strings the code matches on, so the file reads like the thing it configures.
`select-tab-1` through `select-tab-9` are parsed rather than enumerated, and they count from one in the
file while the code counts from zero.

The status line is generated from the keymap rather than written out. A hint that named a key by hand would
start lying the first time somebody rebound it; now rebinding `new-tab` to `t` changes the space menu to
read `t new tab`, and unbinding something drops it from the line. Normal mode shows a curated summary,
with opposite pairs collapsed to `h/l tab`, and the prefix menus show everything they hold. When an action
has several keys, the shortest name wins, so the hint says `j` rather than `down`.

## Two files, two questions

`projects.toml` says what a project **is**. `layout.toml` says where you **were**.

```toml
# layout.toml, all of it
active = "beta"

[[workspace]]
project = "alpha"
active = 0

[[workspace]]
project = "beta"
active = 1
```

It used to carry every tab's program and arguments too. Once the daemon owned the sessions that list was
read in exactly one situation — the daemon had nothing — and replaying a snapshot there is a guess dressed
up as a memory. Presets answer that question better, because the user wrote them down on purpose.

So tabs come from the live sessions when the daemon has them, and from the preset when it does not. Editing
a preset changes what opens next time; a saved snapshot would have shadowed the edit forever.

The price is that tabs you opened by hand do not survive a daemon restart. They did not survive it as
processes either.

Taking the tab list out paid for itself immediately: `app::Tab` had been carrying `program` and `args`
purely to write them back, and the compiler pointed that out the moment nothing read them.

An older `layout.toml` with `[[workspace.tab]]` entries still parses — serde ignores what it does not
know — so upgrading costs nothing and the stale tabs simply stop being read.

## Git state

A thread runs `git --no-optional-locks status --porcelain=v2 --branch` in each project directory every two
seconds and drops the result in a map the interface reads while drawing. The sidebar marks a dirty project
with a `*`, and the status line names the branch of the one you are in.

We run `git` rather than linking a library. The question is small, the answer is one command, and `git`
already knows about the user's config, their ignore rules, and their submodules in a way we would otherwise
have to reimplement. `--no-optional-locks` matters: `git status` normally refreshes the index, and a
background watcher doing that every two seconds would fight the command the user is running in a tab.

The parse is deliberately crude. Any line that is not a `#` header means dirty, so a staged change, an
unstaged one and an untracked file all count the same. A project that is not a repository, or a machine
with no `git`, shows nothing rather than an error. A detached head shows the short commit instead of a
branch name.

It reads and never writes. Nothing here can touch the user's repository.

## The command palette

`space ?` opens a list of every action that takes no argument, each with the key sequence that reaches it.
Typing filters on the label, up and down or `ctrl+p` and `ctrl+n` move, enter runs, escape cancels.

It is the same `ORDER` list the hints come from, so there is one place that knows what muxlo can do. The
key column is built by walking back to the prefix: an action bound under `goto` shows `g a`, one under the
space menu shows `space n`. Rebind the prefix and the palette says the new sequence, because it asks the
keymap rather than carrying its own copy.

An action nobody has bound is left out — the palette lists ways to do things, not a catalogue of things
that cannot currently be done. `quit` is the one that falls out today, since quitting is `:q`.

Commands that take an argument stay on the command line. `:new vim -u NONE` and `:project notes` have no
place in a list of fixed choices, and inventing an argument prompt for them is a different feature.

`App::new` now runs before the terminal is touched. Loading the project list, the layout and the keymap can
all fail on something the user wrote, and those errors are worth reading on a normal screen rather than
after a flash of the alternate one.

## The interface

The sidebar marks a tab with a letter and a colour: `~` working in blue, `!` waiting in yellow, `+` done in
green, `x` failed in red. The status line spells out the active tab's state. `]a` and `[a` walk every
session that wants attention, across projects, in the order the sidebar shows them — Helix puts next and
previous of a category on `]` and `[`, and an agent that needs you is exactly that.

## Next

M6, rest of it. The command palette comes next and is mostly already paid for: the action list, their
names and the key each one sits on are all in `keymap`. Then per-project settings and tab presets, then
the Git work.

## Things to keep in mind

- `wezterm-term` is not on crates.io. Only a git dependency or an unofficial fork would work.
- `alacritty_terminal` breaks API between minor versions. Pin it and read the changelog before bumping.
- Ratatui 0.30 splits into `ratatui-core`, `ratatui-widgets` and a backend crate. The public API we use is
  re-exported from `ratatui`, so we never name the subcrates.
- Ratatui writes a style reset and a cursor move on every frame even when nothing changed, so a redraw is
  never free. The loop only draws when something marked itself dirty, which is what keeps that off the
  idle path.
- We only have Linux here (NixOS, x86_64). CI covers macOS, but nothing on macOS has been run by hand.
- The descriptor and child-process test reads `/proc`, so it only runs on Linux.
- Before M4, closing the TUI kills the child processes. That is on purpose, from the PTY ownership decision.
- No license picked yet.
- We have not checked what Codex CLI's official event interface looks like.

## Checks we ran

`cargo +nightly fmt`, `cargo clippy -- -D warnings`, and `cargo test` all pass.
Sixty-six tests: sixteen on `app`, thirteen on `app::keymap`, ten on `session`, eight on `project`, five on
`agent`, five on `git`, four on `frame`, four on `app::layout`, plus the descriptor and child-process check
that runs in its own process.

The `app` tests no longer spawn shells. Tab bookkeeping moved onto `Workspace`, so selecting, stepping and
closing are tested against plain values with no daemon in the way. What they used to cover through real
sessions is covered by hand below.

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

With three projects - a clean repository, a dirty one, and a plain directory:

- the sidebar reads `clean`, `dirty *`, `plain`
- the status line reads `clean trunk` and `dirty trunk`, and shows no branch at all for `plain`
- writing a new file into the clean one while muxlo was running flipped it to `clean *` on its own

With a tab preset in `projects.toml`, through the real binary:

- a project with `[[project.tab]] program = "vim"` opened with vim running, not a shell
- adding a second preset entry gave that project two tabs on the next cold start
- `layout.toml` came out holding only `active` and a per-project tab index, with no tab list
- restarting the interface while the daemon still held the sessions reattached to them and did not re-run
  the preset: three sessions before, three after
- stopping the daemon, changing the preset from `vim` to `less`, and starting again opened `less`

With the palette open, through the real binary:

- `space ?` lists every bound action with its full sequence: `i insert`, `g a last used tab`,
  `space n new tab`, `] a next waiting`, `ctrl+g normal`
- typing `project` narrows it to the four project actions, and `zzz` leaves `nothing matches`
- the selected row is drawn in reverse video
- filtering to `new` and pressing enter opened a second tab
- three downs and enter ran `last project` and the sidebar moved to `beta`; `ctrl+n` moves the same way
  and escape leaves without running anything

With a `keys.toml` on disk, through the real binary:

- the default status line reads `i insert  h/l tab  j/k project  g goto  space menu  ] waiting  : command`
- rebinding `ctrl+b` to `toggle-mode`, `w` to `insert` and `t` to `new-tab`, with `i` and `n` set to
  `none`, makes the line read `w insert` and the space menu read `t new tab  q close tab`
- `ctrl+b` then `w` then `echo W` ran the command, so the rebound keys do the work and not just the hint
- an unknown key, action or section stops muxlo before it touches the terminal and names the offender:
  `zz is not a key`, `teleport is not an action`, `mystery is not a key section`,
  `tabs are numbered from one`

With the real agents, each running inside a muxlo session:

- Claude Code 2.1.223 with its hooks pointed at `muxlo agent claude` through `--settings`: the session went
  from no state to `working` when the prompt went in, then to `done` when the answer came back
- Codex 0.174.0 with `notify` pointed at `muxlo agent codex` through `-c notify=[...]`: reached `done` on
  turn completion
- Neither needed the user's own `~/.claude/settings.json` or `~/.codex/config.toml` touched
- Codex's payload carries a `client` field the documentation does not list; we read only `type`, so it is
  ignored rather than fatal

With the documented payload shapes, through the real binaries:

- every Claude Code hook we map lands on its state, and `PreToolUse` and `SessionStart` change nothing
- a `Notification` that is not a `permission_prompt` leaves an existing mark alone
- `SessionEnd` clears the mark
- the waiting tab shows `!` in the sidebar and `[waiting]` in the status line
- `]a` from another project jumps straight to the waiting session, and says `no agent is waiting` when
  nothing does
- a hook run with no `MUXLO_SESSION` writes to stderr and exits `0`

Against the real binaries, with `XDG_RUNTIME_DIR` and `XDG_CONFIG_HOME` on short scratch paths:

- `daemon status` says `not running`, `daemon start` starts one, and a second `start` reports its pid
- the socket directory comes out `700` and the socket `600`
- a shell that printed `SURVIVOR` was still in `session list` after the TUI quit with `:q`
- the next run reattached to it, drew `SURVIVOR` from the daemon's own scrollback, and left one session
  in the list rather than two
- `SIGKILL` on the daemon under a running TUI dropped the TUI out with a non-zero exit, and `stty` reported
  canonical mode with the alternate screen left
- a second project spawned its own session on first visit, `session kill` dropped one, `daemon stop` ended
  the rest, removed the socket, and left no orphan shells
- a socket path over 103 bytes is reported as such instead of timing out with nothing on screen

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

## Terminal emulators

kitty 0.48.2 renders it correctly, confirmed by the user rather than by us: the pane, the sidebar, the
status line and the colours all came out right.

One thing came out of that, and it is not a bug we can fix from here. Selecting text with the mouse takes
the sidebar and the separator along with it, because the terminal sees one grid of characters and has no
idea muxlo drew two regions into it. Rectangular selection is a way out - `ctrl+alt` and drag in kitty, per
its own documentation - but the real answer is a view with the chrome hidden, which is the same thing
`muxlo session attach` was reaching for and the reason that note says it belongs inside the interface
rather than as a second program. So `space z` now takes the sidebar and the status line away and hands
the session every column; a drag there copies the session and nothing else. It has to be a `shift` drag
since muxlo took the mouse - see Mouse below, which supersedes the plain drag this paragraph described.

It is a `chrome` flag that `panes` reads, nothing more: with it off the grid is the whole area and the
other two regions are `Rect::ZERO`. Checked in a 90 column pty, where the shell reported `COLUMNS=70` with
the sidebar and `COLUMNS=90` without, so the resize reaches the child rather than just the drawing. The
palette still renders over the top, which is what gets you back if you forget the key. Making the toggle
a no-op fails `hiding_the_sidebar_leaves_only_the_session`.

The same boundary showed up again from the other side. With a Korean input method on, Normal mode reads
nothing: the terminal hands us the composed syllable, so `j` arrives as a jamo and matches no binding,
while `ctrl+g` and the arrows keep working because they never reach the input method. Mapping jamo back
to the key positions they came from was the obvious fix and the wrong one - a jamo is only committed
once the next key is pressed, so every action would land a keystroke late. The Kitty protocol does carry
the base layout key, but crossterm 0.29 parses it and keeps only the shifted codepoint, and an input
method swallows the key before the terminal sees it anyway.

So `hooks.toml` runs a command of your choosing when the mode changes - `fcitx5-remote -c` leaving
Insert, `-o` returning - and muxlo waits for it, since the point is that the keyboard has switched before
the next key arrives. Same `program` and `args` shape as a tab preset, no shell. It only reaches an input
method on the machine muxlo runs on, which rules out ssh.
`leaving_insert_mode_runs_the_hook_we_configured` drives the real binary with a `hooks.toml` and looks
for what the command left behind.

The hook alone still left the experience half finished. Normal mode dropped a key nothing was bound to
without a word, which is exactly the symptom an input method produces, so a composed key with no binding
now names itself on the status line - the diagnosis, where `hooks.toml` is the cure. Quitting from
anywhere but Insert runs the `insert` hook once more, so `ctrl+g` then `:q` no longer drops you back in
the shell with the keyboard muxlo switched. And the status line never cleared: `message` was set in a
dozen places and emptied in none, so one failed hook hid the key hints for the rest of the session.
Every key starts by clearing it now. `deny_unknown_fields` closes the last gap, where `[norml]` was
silently nothing at all.

Waiting for the hook is the whole point - the keyboard has to have switched before the next key arrives -
but waiting forever is not. `fcitx5-remote` answers in milliseconds; with fcitx5 dead it sits on a dbus
timeout for twenty five seconds, and a hook that never returns froze every key including `ctrl+g`. The
wait is now a second, polled every five milliseconds, and what is still running past that is killed,
reaped and reported. `a_hook_that_hangs_is_stopped_instead_of_taking_the_interface_with_it` sets a hook
to `sleep 30` and presses `ctrl+g` twice: the first draws the complaint, the second still reaches Insert.

## Protocol versions

Adding `offset` to `Screen` and `Scroll` to `Request` changed the wire format without `frame::VERSION`
moving off 1. postcard is not self-describing, so a daemon left running from before the change passed the
handshake and then sent a reply the new client could not read: `could not decode a message - Hit the end
of buffer, expected more data`. The check in `greet` was right all along; nothing ever gave it a reason to
fire.

VERSION is 4 now, and `the_wire_format_is_pinned_to_the_protocol_version` holds the encoded length and
variant byte of seven representative messages, so the next change to the format fails a test that names
the bump as the fix. The numbers in it were measured, not predicted - the first guess was wrong on two of
the seven. It earned its keep twice: adding `Mouse` to `Screen` grew the pinned screen response from 38
bytes to 41, and giving the screen request its `wait` grew that request from 7 bytes to 12. Both times
the test failed before anything else did.

Reproduced end to end by building the daemon from the commit before the change in a worktree and pointing
the current client at it. It now stops with `this daemon speaks protocol 1 and the client speaks 2`, and
the client adds `run muxlo daemon stop to end the one that is running, then start again`, which is the
part the daemon cannot know to say.

That advice then turned out not to work. `daemon stop` greeted like everything else, so the handshake it
was supposed to rescue you from blocked it too, and the only way out was finding the process and killing
it. It now connects and sends `Shutdown` without greeting. The daemon never required a greeting first, and
`Shutdown` and `Done` sit at wire positions nothing has moved, so this reaches a daemon of any version -
checked against the same pre-change build, which stopped cleanly. Those two are pinned in the wire format
test now, with the reason written into the assertion, because a reordering that moved them would take the
only escape hatch with it.

## Documentation

`docs/configuration.md` and `docs/troubleshooting.md` exist because the README cannot hold them: the full
action list, the key grammar and the error messages are things a user otherwise has to read source to
find.

Nothing in either was written from memory. Every action name, key name and section in the configuration
reference was fed to the real binary through a `keys.toml` and none were rejected; the three error
messages it quotes were produced rather than recalled. The troubleshooting page quotes `XDG_RUNTIME_DIR
is not set`, `no daemon is listening on`, and the socket length complaint, all three triggered on purpose
to copy the wording.

Writing it turned up a small lie in `muxlo daemon status`. It reported `not running` for any connection
failure at all, including `XDG_RUNTIME_DIR` being unset, which sends you looking for a dead daemon
instead of a missing variable. It now resolves the socket path first, so a configuration problem is an
error and only a genuinely absent daemon is `not running`.

## Scrolling

Measuring memory turned up that `DEFAULT_SCROLLBACK` kept 10,000 lines per session that nobody could
look at. No action scrolled, and `capture` sends `display_iter`, which is whatever the display offset
points at - and nothing ever moved it. The 48 MB was being paid for nothing, and M4's "reattaching brings
back the screen and the scrollback" was only half true, since the scrollback never crossed the socket.

So the view moves instead of the buffer: `Request::Scroll { id, how }` with `Up`, `Down` and `Bottom`,
which the daemon turns into `Term::scroll_display` and a revision bump so the next poll sees it. `Screen`
carries the offset back, which is what the status line reads. `ctrl+u` and `ctrl+d` move half a screen,
`g b` returns to the bottom, and entering Insert mode returns to the bottom on its own - typing at
something you cannot see is never what you meant.

Driven through a pty over 300 lines of output: each `ctrl+u` moved exactly 11 lines on a 23 row pane and
the status read -11, -22, -33, -44 with the visible line numbers matching every time; `ctrl+d` walked back;
`g b` and pressing `i` both returned to the bottom.

That check also caught the harness lying. `cargo test -p muxlo` does not rebuild `muxlod`, because `muxlo`
must not depend on it, so the integration tests were driving whatever daemon happened to be sitting in
`target/debug`. A planted bug passed. With the workspace actually rebuilt, the same planted bug fails the
test the way it should.

The first attempt to guard against that was wrong twice over, and is worth writing down. It compared the
two binaries' timestamps and refused to run against a daemon older than the client. But a daemon that did
not need rebuilding is not stale, so editing `cli.rs` alone made every test refuse to run. Worse, the
check sat in `muxlo_binary()`, which `Yard::drop` calls during teardown, so the refusal panicked while
unwinding and aborted the whole test binary with a core dump. The harness now only asserts the daemon
exists, and teardown does not go anywhere that can panic. Running the workspace rather than one package
is a rule for the person at the keyboard, which is what `AGENTS.md` and CI already say.

## Mouse

Reported from the other side of the screen: running Claude Code in a tab, the wheel moved the prompt
history instead of the conversation. Nothing in muxlo read the wheel, and nothing in muxlo was wrong
about the wheel either - `ratatui::try_init` takes raw mode and the alternate screen and no mouse, so
kitty saw the alternate screen with no application holding the pointer and did what terminals do there:
it turned each tick into an up or down arrow and sent it as a keystroke. muxlo forwarded the arrow to
the session, and a line editor reads an arrow as the previous command. Over the sidebar the same arrow
hit `previous-project`. The agent's own full-screen setting changes none of that, because the alternate
screen kitty is looking at is muxlo's either way.

So muxlo holds the mouse now, and the session gets first claim on it. `Screen` carries a `Mouse` beside
`app_cursor_keys` - `Off`, or `On` with the tracking the program asked for and the encoding it wants -
read off `TermMode` the same way, so the client knows what the program inside wants without guessing.
Over the sidebar or the status line a mouse event is dropped. Over the session it is encoded and written
to the pty when the program asked for the mouse, and otherwise the wheel moves muxlo's own view three
lines a tick. A `Drag` needs 1002, a bare `Moved` needs 1003, so a program that asked only for clicks is
not buried in motion it never wanted.

The encoding is `Mouse::On`'s own business rather than a flag: SGR writes `CSI < b ; x ; y M`, and the
legacy form writes the three offset bytes and gives up past column 223, which is that protocol's limit
and not something to work around. Coordinates are translated into the pane, so the sidebar's twenty
columns never reach the program.

Two tests drive it through a real pty. The wheel over the sidebar leaves a 300 line session where it was
while the wheel over the session walks it back; and a session that ran `printf '\033[?1000h\033[?1006h'`
before `cat -v` gets `^[[<64;30;10M` for a tick sent at column 50 of a 100 column terminal, which is the
same event with the sidebar subtracted.

Writing the second one took three wrong runs, all the same mistake: `wait_for("READY")` matched the shell
echoing the command line that contains `echo READY`, so the test sent the wheel before zsh had run
anything. `echo RE''ADY` is the fix - the typed line and the output no longer read the same. Worth
remembering for any test that waits on a word it also types.

The price, and the user chose it knowing: a terminal gives drags to whoever holds the mouse, so a plain
drag no longer selects text. `shift` and drag is the way back, and it is in the README and in
troubleshooting. `DisableMouseCapture` runs on the way out and from a panic hook installed before
ratatui's, so ratatui restores the screen and ours releases the mouse after it - a leaked capture would
leave the user's shell eating escape sequences.

## Performance

Measured on this machine with `crates/muxlod/examples/throughput.rs` and `examples/footprint.rs`, both
release builds, at a 50x200 grid.

Output throughput: 34.5 MiB of 180 column lines parsed in 0.62s, or **56 MiB/s**. The same bytes with
nobody parsing them run at about 885 MiB/s, so the VT parsing and grid writes cost roughly 16x. That is
far above anything a build log or a `cat` produces, so it is not worth chasing.

Memory: **2.4 MB** for a daemon holding nothing, **550 KB per idle session**, and **+48 MB** for one
session whose 10,000 line scrollback is full of 200 column lines. The last number is the one to know:
10,000 lines times 200 columns is 2M cells, and alacritty's grid is dense, so it is arithmetic rather
than waste. Ten heavily scrolled sessions would be most of half a gigabyte. `DEFAULT_SCROLLBACK` is where
that is decided, and nothing lets a user change it yet.

Idle CPU, one session open and nothing happening: **0.07%** of a core for the interface and **0.00%** for
the daemon, with 17 context switches a second between them. It was 0.60% and 303 switches a second while
the interface asked for a screen every 16ms whether or not anything had changed, and 3.7% before the draw
itself learned to skip. Waiting on the daemon rather than asking it took the last of it: nothing wakes
either process until a key is pressed, a session prints, or the half-second session check comes around.

Output arrives sooner for the same reason. A line printed by a child was on screen **19-25ms** later,
where the poll made it **33-38ms**, both measured by printing a marker from a backgrounded `sleep` and
watching the drawn bytes for it, with nobody touching the keyboard.

Both were measured at 50x200 in a real pty, with the interface and the daemon sampled from `/proc`.

What costs now is the frame itself. One 50x200 screen is 10,000 cells and **101 KB** on the wire, 10.1
bytes a cell, and capture, encode and decode together take 503us of it. A session printing steadily costs
about 1.5% of a core across both processes, almost all of it that round trip, because every change sends
the whole grid even when one line moved.

CI was written at M0 and had never run: it triggered on `main` while the branch here is `master`. It also
linted only the default targets, so `tests/workspace.rs` was outside it. Both fixed, and `release.yml`
added beside it.

Every command in both workflows was run locally first. `cargo +nightly fmt --check`, the widened
`cargo clippy --workspace --all-targets -- -D warnings` and `cargo test --workspace` all pass, and the
release packing step produced `muxlo-v0.1.0-x86_64-unknown-linux-gnu.tar.gz` holding `muxlo`, `muxlod` and
the README, with a `shasum -a 256` beside it. The integration tests were also run under `env -i` with no
`SHELL` and no `XDG_RUNTIME_DIR`, which is what a runner looks like, and all seven passed.

The first push proved the point of widening the lint. `crates/muxlod/tests/session_cleanup.rs` reads
`/proc`, so its test was already `#[cfg(target_os = "linux")]` - but its import, its `SIZE` constant and
its `start` helper were not, which made all three dead code on macOS and failed the build there. The file
is one `#![cfg(target_os = "linux")]` at the top now, and the three inner attributes are gone. Checked
both ways on Linux: with the gate as written the test runs and passes, and with the gate flipped to
`macos` the crate still lints clean under `--all-targets` and the test binary reports zero tests, which is
what the macOS runner sees.

CI then went green on both legs. macOS ran 89 tests to Linux's 90, the one difference being the `/proc`
test it is meant to skip, and the seven pty integration tests passed there in 1.46s. The socket path length
we were unsure about was fine: macOS puts its temporary directories under `/var/folders/...`, which stays
inside the 103 byte limit `socket::path()` enforces.

The daemon outliving the terminal that started it was an open worry, because `muxlod` never calls
`setsid`. Started from a pty which was then closed, it stayed up and answered `daemon status`, with `ps`
showing no controlling terminal and its own process group. The `.process_group(0)` in `client::start` is
doing the job on its own.

Still unproven: the release job. `gh release create` has never run, because no `v*` tag has been pushed.

`tests/workspace.rs` turns the pty driving that every milestone was checked by hand into seven tests.
Each one opens a throwaway `XDG_CONFIG_HOME` and `XDG_RUNTIME_DIR`, runs the real `muxlo` binary on a real
pty, and feeds the output through the same `alacritty_terminal` parser the daemon uses, so assertions are
written against the characters on screen rather than the escape sequences. A `Yard` guard stops the daemon
and removes the directory even when a test fails, and `wait_for` pumps the pty until the text shows up
instead of sleeping for a fixed time.

They cover: the working directory opening unregistered, a registered project sitting beside it, a
shortened command completing its argument, the arrows recalling a command, a word that is not a command
being reported, an agent report marking its tab, and a session outliving the interface that started it.

Two of them were checked by planting the bug they exist to catch. Making `:open` complete nothing left the
line at `:o /tmp/.../note` and the test failed with the screen attached. Making Codex's turn completion
report nothing left the tab unmarked and the test said so. Both passed again once reverted.

Real agents, run inside a muxlo tab against a throwaway project. The hooks went into that project's own
`.claude/settings.json`, never the user's `~/.claude/settings.json`, and Codex took its `notify` from a
`-c` override rather than `~/.codex/config.toml`:

- Claude Code drew its whole interface inside a tab, and typing a prompt moved the badge
  `none -> ~ working -> + done`, with `+` staying put because the session was still alive
- `claude -p` instead ended at no badge, which is right: print mode fires `UserPromptSubmit`, `Stop`,
  `SessionEnd` back to back, and `SessionEnd` is the one event that clears the mark
- `codex exec` with `notify` pointed at muxlo set `+` on `agent-turn-complete`
- killing the interface outright left the session running with Claude Code still in it; `session list`
  showed it, and reopening replayed the screen reflowed to a different width

The command line, driven through a real pty at 100x24:

- `:o`, `:p`, `:n`, `:a` and `:q` reached open, project, new, add and quit
- `:teleport` answered `teleport is not a command` and changed nothing
- `:pro` + tab became `:project ` outright, since nothing else starts that way
- `:` + tab offered `open  add  project  new  close  quit` and took the first
- `:project ` + tab stepped through `repo`, `repo-review`, `plain2` and wrapped
- `:open ~/dev/mu` + tab became `~/dev/muxlo/`, tilde kept as typed, and a second tab went on to
  complete inside it
- `:new cla` + tab offered the `clang*` programs on PATH
- the shortened forms complete the same way: `:o <path>` + tab, `:p ` + tab and `:n cla` + tab matched
  what `:open`, `:project` and `:new` gave
- after running two commands, up walked back through both and stopped at the oldest
- a recalled line ran on enter
- up then down gave back the half-typed line that was there before

Opening directories, driven through a real pty at 100x24:

- `muxlo` in an unregistered directory opened it, named it after the directory, and spawned a shell there
- the registered projects were still listed, and the directory we started in was the one selected
- `:open <path>` added the worktree, jumped to it, and the git watcher picked up its branch and dirty mark
  without a restart
- `:open ~/dev/muxlo` expanded the tilde
- `:open /nope/nowhere` reported `could not resolve ... No such file or directory` and changed nothing
- `:add` wrote the project into `projects.toml`, and a second `:add` said it was already registered
- a directory whose name collides with a registered project gets `-2` appended, so no two workspaces share
  a session label

Worktrees, against a throwaway repository on branch `trunk` with a second branch `review`:

- `worktree add demo review` checked out the existing branch beside the project as `demo-review`
- `worktree add demo feature/resize` created the branch, and the `/` became a `-` in both the directory
  name and the project name
- `worktree list demo` printed all three heads with their paths, and `project list` showed the new ones
- `worktree add demo spike --path <elsewhere>` put it where it was told
- removing a worktree holding an untracked file failed with git's own message, left the file, and left the
  project registered
- removing the main checkout failed the same way, so the project list was untouched
- removing a clean worktree took both the directory and the project entry
- a project that is not a repository, and a project name that is not registered, both failed with a message

Earlier, through `examples/screen_dump.rs` on `session` alone:

- `zsh -f -i` drew its prompt, echoed typed input, and ran the command
- `vim -u NONE` took input and drew a full screen
- `top -b -n 1` and `less` both drew correctly, including the pager's alternate screen and paging input
- `htop` is not installed here, so it is still unchecked

## Toolchain

- rustc 1.100.0 (stable, default), nightly installed (rustfmt 1.11.0-nightly)
- edition 2024
