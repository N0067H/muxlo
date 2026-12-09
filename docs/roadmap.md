# Roadmap

Milestones run in order. We mark one done only after we actually run its done conditions and see them pass.
Anything we could not test gets written down as unverified, not done.

**M2 is the first point where we can use muxlo for real.** Once we can open and switch tabs inside one project, we use it every day while we build the rest.

---

## M0 - Foundation

This milestone is here to prove our terminal emulation guesses in code. If they are wrong, all of M1 sits on sand.

- [x] Write a prototype that compares the real APIs of the candidate parsers
- [x] Prove the whole path: start a shell with `portable-pty`, push its output through the parser, get a screen grid
- [x] Write the choice into the decisions section of `AGENTS.md`
- [x] Set up CI (fmt, clippy, test)
- [x] Add `alacritty_terminal` and `portable-pty` in M1, together with the code that uses them

Done when: the prototype starts a real shell and draws `ls --color` with the right colors and the right cursor spot.
Both candidates passed that bar, so the pick came down to resize behavior. Details are in `AGENTS.md`.

---

## M1 - Terminal Core

Handle one PTY well. No TUI yet.

- [x] Create a PTY and start a child process (command and arguments kept apart)
- [x] Read the pty on its own thread, one thread per session
- [x] Bound the memory one session can use
- [x] Handle ANSI/VT sequences and keep the screen state
- [x] Pass resizes through (`SIGWINCH`, PTY winsize)
- [x] Scrollback buffer with a size cap
- [x] Unicode and wide character widths
- [x] Notice when a process exits, clean up after it, leave no zombies
- [x] Session registry (`session::Manager`) that owns many sessions

There is no output channel. The reader thread writes straight into the fixed-size screen state, so a
session's memory is capped by its grid plus its scrollback no matter how much the child prints.
Backpressure comes from the pty itself: a child that outruns the reader fills the kernel buffer and blocks.

Done when:
- [x] `zsh`, `vim`, and a pager all run without broken output
- [x] Full-screen programs redraw correctly after a resize
- [x] Starting and stopping 100 sessions leaks no file descriptors and no child processes

Checked by hand with `zsh -f -i`, `vim -u NONE`, `top -b -n 1`, and `less`. `htop` is not installed here, so
`top` and `less` stood in for it. The resize check is real: shrinking vim from 80 to 30 columns moved its `~`
markers down three rows, which only happens if vim itself got `SIGWINCH` and redrew.

---

## M2 - Workspace TUI (first real use)

- [x] TUI skeleton on Ratatui + Crossterm
- [x] Turn raw mode and the alternate screen on and off safely, panic path included
- [x] Define the serializable screen snapshot that `app` reads, so it never sees parser types
- [x] Draw the terminal grid as a Ratatui widget
- [x] Send keyboard input to the active session
- [x] Three input modes: Navigation, Terminal, Command
- [x] Open, switch, and close tabs inside one project
- [x] Show the tab list in the sidebar

Done when:
- [x] Two tabs run different programs and both stay alive when we switch
- [x] Everything can be done with the keyboard alone
- [x] The outer terminal goes back to normal even after a crash

Checked by driving the built binary inside a real pty. `sh` in tab 1 kept running commands while `vim -u NONE`
ran in tab 2, and switching either way left both alive. Resizing the outer terminal from 20x90 to 30x60 moved
vim's `~` markers down ten rows, so the resize reached the child. Raw mode and the alternate screen came back
on a clean quit and on a panic, checked with `stty` before and after.

Scrollback has no view yet. The snapshot carries the visible screen only, so the buffer `session` keeps is
not reachable from the TUI. That waits for a later milestone.

---

## M3 - Projects

- [x] Read and write `~/.config/muxlo/` (TOML)
- [x] `muxlo project add|list|remove`
- [x] Project sidebar and project switching
- [x] Tab layout and working directory per project
- [x] Save and restore the tab layout (the layout, not the processes)

The project list lives in `projects.toml`, written through a temporary file and a rename so a crash never
truncates it. A file we cannot parse is reported and left alone, never replaced.
The tab layout sits in `layout.toml`, so saving on exit never touches the list the user edits by hand.

A workspace opens the first time you visit it, not at startup. Ten registered projects do not mean ten
shells at launch. The layout is written once, on exit, so a crash loses it. That is a convenience, and M4
takes the problem away by keeping the sessions in the daemon.

M6 narrowed what `layout.toml` holds. It recorded the program and arguments of every tab so a cold start
could replay them; tab presets in `projects.toml` now answer that question, so the file keeps only the
project and tab we were last on. What a cold start opens is what the project says it opens, which is a
sentence the user wrote rather than a snapshot of whatever happened to be running. The reason is in the
tab preset decision in `AGENTS.md`.

Done when:
- [x] Three projects are registered and each one keeps its tab processes alive across switches
- [x] Projects and tab layout come back after a restart

Checked with three registered projects driving the built binary inside a real pty. Each project's shell
starts in that project's directory, a shell left running in `alpha` still held its output after a round
trip through `beta`, and a restart came back on the project we left from. Visiting a project we had not
touched since the restart brought back both its tabs with the right one selected and `vim` really running.
A project dropped with `project remove` disappears from `layout.toml` on the next save.

---

## M4 - Daemon and Persistence

Move the `session` module into the `muxlod` process. If we kept the ownership rule in `AGENTS.md`, this is a move, not a rewrite.

- [x] Split out the `muxlod` binary
- [x] Unix domain socket with `0600` permissions
- [x] Length-prefixed framing, a max message size, a protocol version
- [x] Request and response messages built from the command types we already have
- [x] Hand `session` ownership to the daemon; the TUI becomes a client
- [x] Reattach to a session and replay its screen state
- [x] Daemon autostart, `muxlo daemon start|stop|status`
- [x] `muxlo session list|kill`

Event messages are not in yet. Nothing pushes: the client asks for a screen and the daemon answers, so a
request and a response cover everything M4 needs. Events arrive at M5, when agent state gives them a
producer.

`muxlo session attach` was on this list and is not being built. It would put one session full screen with
no sidebar, which sounds small until you write it: raw mode, resize forwarding, input forwarding and exit
handling are a second interface next to the one we already have. The need it was meant to answer -
getting back to a session the TUI did not own - the TUI answers on its own, by reattaching to every
session the daemon holds for a project. Nothing in the tree ever referenced the command. If someone later
wants one session with the chrome out of the way, that is a view inside the TUI, not a second program.

Done when:
- [x] Child processes keep running after the TUI exits
- [x] Reattaching brings back the screen
- [x] A daemon that dies never leaves the outer terminal stuck in raw mode
- [x] The socket is owner-only

Checked by hand against the real binaries. `muxlo daemon start` left the directory at `700` and the socket
at `600`, and a second start reported the running pid instead of fighting over the socket. A shell that ran
`echo SURVIVOR` was still there after `:q`, and the next run came back to the same session with that output
still on screen and one session in the list, not two. Killing the daemon with `SIGKILL` under a running TUI
dropped it out with a non-zero exit and left the terminal in canonical mode with the alternate screen gone.
`daemon stop` ended every session and left no orphan shells behind.

---

## M5 - Agent Integration

Output parsing stays out of the main path. The reason is in the agent state decision in `AGENTS.md`.

- [x] Check how Claude Code hooks are set up and what they send, then build the receiving side
- [x] Check Codex CLI's official event interface, then build the receiving side
- [x] Track agent state per session (working, waiting for input, done, error)
- [x] Show that state in the sidebar and on the tabs
- [x] Attention queue, plus a jump to the session that is waiting
- [x] Agents with no official interface stay normal sessions

Claude Code runs a command per hook event and hands it the payload on stdin. Codex runs one command on
turn completion and hands it the payload as an argument. Both end up in `muxlo agent`, which turns its own
wire shape into the same state and reports it to the daemon. A session we were never told about has no
state and draws no mark.

The two interfaces are not the same size. Claude Code reports four states; Codex publishes one event,
`agent-turn-complete`, so a Codex session can reach done and never working or waiting. That is the
interface, not a gap in our reading of it.

Done when:
- [x] Running Claude Code and Codex each shows a real waiting-for-input state
- [x] Both agents go through the same code path

Checked against the real programs, not only the documented payloads. Claude Code 2.1.223 ran inside a muxlo
session with its hooks pointed at `muxlo agent claude`, and the session went from nothing to working when
the prompt went in and to done when the answer came back. Codex 0.174.0 ran the same way with `notify`
pointed at `muxlo agent codex`, and reached done on turn completion. Neither needed the user's own config
touched: Claude Code took `--settings` and Codex took `-c notify=...`.

---

## M6 - Developer Experience

- [x] Command palette
- [x] Per-project settings and tab presets
- [x] Custom key bindings
- [x] Git status display
- [x] Git worktree management
- [x] Command line completion and history

Keys are data now. Every key in Normal mode and its prefixes resolves to a named `Action`, and
`~/.config/muxlo/keys.toml` adds to or removes from the defaults. Binding an action under a different key
also changes what the status line advertises and what the palette lists, so neither can describe a key that
is not bound.

The palette is the same action list with a filter over it. `space ?` opens it, typing narrows it, and it
shows the whole key sequence for each action, so it doubles as the reference the one-line hint cannot be.
It only covers actions that take no argument; `:new vim` and `:project notes` still want the command line.

A project can say what it opens with. `[[project.tab]]` entries in `projects.toml` are the tab preset, and
a project without one still gets a single shell. Presets answer the cold-start question that `layout.toml`
used to answer, so that file lost its tab list and now records only which tab you were on.

Done when:
- [x] A rebound key works and the interface tells you about it rather than the default
- [x] A keys file we cannot read is reported with the offending key or action named
- [x] The palette runs an action and lists the keys that actually reach it
- [x] A project with a preset opens with it, and editing the preset changes what opens next time
- [x] A project in a repository shows its branch, and a dirty one is marked without being opened
- [x] A worktree added for a branch shows up as its own project, and removing it never discards work

Git state is read by running `git`, on its own thread, every two seconds. A project that is not a
repository shows nothing rather than an error. We pass `--no-optional-locks` so watching the repository
never takes the index lock out from under a command the user is running in a tab.

Worktrees exist here for one reason: putting an agent on a branch without disturbing the checkout you are
in. So `muxlo worktree add <project> <branch>` makes the worktree beside the project, creating the branch
when it does not exist, and registers it as a project in its own right - after that it is an ordinary
project with its own tabs and its own branch in the sidebar. `remove` runs `git worktree remove` without
`--force`, so git refuses to delete a worktree holding changes and the project stays registered. The main
checkout is safe for the same reason: git will not remove it either.

An unknown key, action or section names itself and muxlo stops before it touches the terminal, so a typo
costs an error line rather than a mangled screen.

---

## M7 - Release

- [x] Integration tests
- [ ] Check it works in real terminal emulators
- [x] Measure performance (output throughput, memory, idle CPU)
- [x] README
- [x] User docs
- [x] GitHub Actions release pipeline
- [x] Test on macOS (the CI runner is the machine)
- [x] Pick a license
- [ ] Publish and register packages (needs user approval)

---

## MVP checklist

All of this is only true once M4 is done.

- [x] We can register many projects
- [x] We can run many terminals per project
- [x] We can start Claude Code and Codex
- [x] Processes stay alive when we switch projects and tabs
- [x] Sessions stay alive after the TUI exits
- [x] We can reattach to sessions we already had
- [x] The main features work with the keyboard alone
- [x] The check sequence passes

Showing agent state belongs to M5, so it is left out of the MVP on purpose.
