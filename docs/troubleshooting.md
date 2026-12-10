# When something is wrong

Every failure below is one we have actually hit, with the message muxlo prints for it.

## `XDG_RUNTIME_DIR is not set, so there is nowhere private to put the socket`

The daemon socket has to go somewhere only you can read. muxlo will not fall back to `/tmp`, because
`/tmp` is shared and a socket there is a socket anyone on the machine can talk to.

Most desktop Linux sets this to `/run/user/<uid>` for you. Over a bare `ssh`, in a container, or under a
service manager, it may not be set at all. Point it at a directory you own:

```sh
export XDG_RUNTIME_DIR=/run/user/$(id -u)      # if that exists
```

## `the socket path ... is N bytes, over the 103 byte limit a unix socket allows`

Not muxlo's limit - the kernel's. A unix socket path is a fixed-size field.

It happens when `XDG_RUNTIME_DIR` is somewhere deep, which is easy to do with a scratch directory. Point
it somewhere shorter.

## `no daemon is listening on ...`

Nothing is running yet. `muxlo` starts one by itself, so this only shows up from `muxlo session list` or
`muxlo agent ...` run on their own. `muxlo daemon start` fixes it.

`muxlo daemon status` tells the two apart: a configuration problem is an error, a missing daemon is
`not running`.

## `could not decode a message` / `this daemon speaks protocol N and the client speaks M`

A daemon from an older build is still running, and the message shapes have changed under it. The
handshake catches this and names both versions; the decode error is the same thing on a build from before
the handshake had a reason to fire.

```sh
muxlo daemon stop
muxlo
```

`daemon stop` works even here, because it sends the shutdown without greeting first, and the shutdown
message is one of the few whose bytes never move. Sessions that daemon was holding do not survive, since
nothing can talk to them. Take anything you need out of them first.

## My tabs are gone after a reboot

They are supposed to be. The daemon holds running processes, and nothing about a PTY survives the machine
going down. What survives a reboot is `projects.toml`: the project list, and the tabs each project opens
with. If you want a project to come back with the same tabs, give it `[[project.tab]]` entries - see
[configuration](configuration.md).

Within one boot, sessions survive the interface: `:q`, close the terminal, come back, and the tabs are
still running.

## The daemon is running but I cannot reach it

If `XDG_RUNTIME_DIR` was deleted while a daemon was up, the daemon keeps running with no socket anyone
can find. `muxlo daemon stop` cannot reach it either. Find it and end it:

```sh
pgrep -af muxlod
kill <pid>
```

## My agent never shows a badge

Three things have to line up.

The hook has to be configured. `muxlo agent setup` prints exactly what to paste, for Claude Code and for
Codex.

The agent has to be running **inside a muxlo tab**. The hook reads `MUXLO_SESSION`, which muxlo sets on
every session it starts; the same agent run in a plain terminal reports nothing, on purpose.

The event has to be one muxlo maps. A prompt going out is `working`, a permission prompt is `waiting`, a
finished turn is `done`, a failed one is `failed`, and the session ending clears the mark. Anything else
is ignored rather than guessed at.

One surprise worth knowing: `claude -p` ends with `Stop` and `SessionEnd` back to back, so the badge is
set and cleared within the same second. That is right - the session really did end. Run the agent
interactively to watch the badge sit at `done`.

## Scrolling up does nothing

`ctrl+u` and `ctrl+d` scroll in Normal mode only. In Insert mode they belong to whatever is running in
the tab, where `ctrl+u` usually means kill-line. Press `ctrl+g` first.

If you are in Normal mode and the view still will not move, there is nothing above the top yet.

## The wheel moves the prompt history instead of the screen

An old muxlo never asked the terminal for the mouse, so the terminal did its own thing with the wheel:
in the alternate screen it turns each tick into an up or down arrow and sends that as a keystroke. muxlo
passed the arrow to the session, where a line editor reads it as the previous command. Over the sidebar
the same arrow switched projects.

muxlo now holds the mouse, so the ticks arrive as mouse events and none of that happens. If you still
see it, you are on a build from before that - check `muxlo --version` against the one you installed.

## Dragging no longer selects text

Holding the mouse is what makes the wheel work, and a terminal gives the drag to whoever holds it.
Hold `shift` and drag: terminals keep that for themselves, so the selection and the copy are the
terminal's again. `space z` first if you want the session without the sidebar in the selection.

## The wheel does nothing in this program

It went to the program, which is the point - it asked the terminal for the mouse and then ignored the
wheel. muxlo's own scrollback is still there behind `ctrl+g` and `ctrl+u` / `ctrl+d`.

## A key I bound does nothing

`muxlo` refuses to start on a `keys.toml` it cannot read, naming the word it choked on, so a silent
no-op means the file parsed and the binding simply is not where you think. `space ?` lists every action
with the keys that actually reach it - if your key is not there, check which section you put it in.

## Normal mode ignores my keys with a Korean or Japanese input method

The terminal hands muxlo characters, not keys. With an input method switched on, `j` arrives as `ㅓ`
and matches no binding, so Normal mode looks dead while `ctrl+g` and the arrows keep working - those
never go through the input method. A composed key nothing is bound to says `an input method sent that
key - see hooks.toml` on the status line, and the next key clears it.

muxlo cannot reach the input method, but your input method has a command that can. Put it in
`hooks.toml` and the mode switch carries the keyboard with it:

```toml
[normal]
program = "fcitx5-remote"
args = ["-c"]

[insert]
program = "fcitx5-remote"
args = ["-o"]
```

Configuration has the details. Over ssh this does nothing, because the composing happens on your machine
and muxlo is on the other one; there, switch to English yourself before `ctrl+g`.

## `a project named X is already registered` / `X is already registered as Y`

Project names are unique, and so are paths: one directory cannot be two projects, because the daemon
files sessions under the project name and two projects sharing a path would fight over them.

## Selecting text also grabs the sidebar

Your terminal sees one grid of characters. muxlo draws the sidebar and the pane into that same grid, so a
selection dragged across lines takes the sidebar and the `|` with it. Every multiplexer that draws its own
chrome has this.

`space z` hides the sidebar and the status line, so the session has every column and an ordinary drag
copies it alone. Press it again to bring them back.

Failing that, your terminal's rectangular selection takes the pane columns only. In kitty that is
`ctrl+alt` and drag; most others have an equivalent, often on `alt`.

## Something looks wrong on screen

muxlo parses terminal output itself rather than handing it to another multiplexer, so a drawing bug is
ours. Please report it with the program you were running, your terminal, and the size of the window.
