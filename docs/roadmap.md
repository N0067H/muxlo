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

- [ ] Split out the `muxlod` binary
- [ ] Unix domain socket with `0600` permissions
- [ ] Length-prefixed framing, a max message size, a protocol version
- [ ] Request, response, and event messages built from the command and event types we already have
- [ ] Hand `session` ownership to the daemon; the TUI becomes a client
- [ ] Reattach to a session and replay its screen state
- [ ] Daemon autostart, `muxlo daemon start|stop|status`
- [ ] `muxlo session list|attach|kill`

Done when:
- [ ] Child processes keep running after the TUI exits
- [ ] Reattaching brings back the screen and the scrollback
- [ ] A daemon that dies never leaves the outer terminal stuck in raw mode
- [ ] The socket is owner-only

---

## M5 - Agent Integration

Output parsing stays out of the main path. The reason is in the agent state decision in `AGENTS.md`.

- [ ] Check how Claude Code hooks are set up and what they send, then build the receiving side
- [ ] Check Codex CLI's official event interface, then build the receiving side
- [ ] Track agent state per session (working, waiting for input, done, error)
- [ ] Show that state in the sidebar and on the tabs
- [ ] Attention queue, plus a jump to the session that is waiting
- [ ] Agents with no official interface stay normal sessions

Done when:
- [ ] Running Claude Code and Codex each shows a real waiting-for-input state
- [ ] Both agents go through the same code path

---

## M6 - Developer Experience

- [ ] Command palette
- [ ] Per-project settings and tab presets
- [ ] Custom key bindings
- [ ] Git status display
- [ ] Git worktree management

---

## M7 - Release

- [ ] Integration tests
- [ ] Check it works in real terminal emulators
- [ ] Measure performance (output throughput, memory, idle CPU)
- [ ] User docs and README
- [ ] GitHub Actions release pipeline
- [ ] Test on macOS (once we have a machine)
- [ ] Pick a license (needs user approval)
- [ ] Publish and register packages (needs user approval)

---

## MVP checklist

All of this is only true once M4 is done.

- [ ] We can register many projects
- [ ] We can run many terminals per project
- [ ] We can start Claude Code and Codex
- [ ] Processes stay alive when we switch projects and tabs
- [ ] Sessions stay alive after the TUI exits
- [ ] We can reattach to sessions we already had
- [ ] The main features work with the keyboard alone
- [ ] The check sequence passes

Showing agent state belongs to M5, so it is left out of the MVP on purpose.
