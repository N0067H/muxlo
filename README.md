# muxlo

A terminal multiplexer built around projects and the agents you run in them.

You open muxlo, not a session. The left pane is your project list; each project holds its own tabs, shows
its branch, and marks itself when its working tree is dirty. A coding agent running in a tab reports what
it is doing, so a project waiting on you says so without being opened.

muxlo does not sit on top of tmux or Zellij. It opens its own PTYs and keeps its own terminal state. It is
not tied to any LLM API either - an agent is an ordinary terminal session with state tracking on top.

> Early, and built in the open. It runs, it is used daily on Linux, and the roadmap in `docs/roadmap.md`
> says what is done and what is not. It has not been published to crates.io, has no license yet, and macOS
> is unverified.

## Build

Rust stable, edition 2024.

```sh
git clone <this repository> muxlo
cd muxlo
cargo build --release
```

Two binaries land in `target/release`: `muxlo`, the interface, and `muxlod`, the daemon that holds the
sessions. Put both on your `PATH`; `muxlo` starts the daemon itself when none is listening.

## Start

```sh
cd ~/dev/some-project
muxlo
```

That is the whole setup. muxlo opens the directory you are in, whether or not it knows about it, and
`muxlo ~/dev/other` opens somewhere else. Your sessions outlive the interface: quit, open it again, and
the daemon hands back the tabs still running.

A directory you opened is there for that run. `:add` puts it in the project list, which is what makes it
show up from anywhere else - see [Projects](#projects).

## Keys

Normal mode moves around; Insert mode types into the terminal. `ctrl+g` switches between them.

| Key | Does |
|---|---|
| `h` `l` | previous / next tab |
| `j` `k` | next / previous project |
| `1`-`9` | tab by number |
| `g a` | last used tab |
| `g h` `g l` | first / last tab |
| `g g` `g e` | first / last project |
| `ctrl+u` `ctrl+d` | scroll back / forward half a screen |
| `g b` | jump to the bottom |
| `]a` `[a` | next / previous agent waiting on you, across projects |
| `space n` | new tab |
| `space q` | close tab |
| `space z` | hide the sidebar, giving the session the whole terminal |
| `space ?` | command palette |
| `i` | insert mode |
| `:` | command line |

The command line:

| | |
|---|---|
| `:open <path>` | open a directory as a project and jump to it, `~` included |
| `:add` | put the project you are in into the project list |
| `:project <name>` | jump to a project by name |
| `:new [program [args...]]` | new tab, your shell by default |
| `:close` | close the tab |
| `:q` | quit |

Any command can be shortened as far as it stays unambiguous, so `:o`, `:a`, `:p`, `:n`, `:c` and `:q` all
reach their commands. A word that reaches none of them says so and nothing happens.

The wheel belongs to the session, not to muxlo. Over the sidebar and the status line it does nothing.
Over the session it goes to the program running there whenever that program asked the terminal for the
mouse - Claude Code, vim, less - and only when nothing asked does muxlo scroll its own view instead,
three lines a tick. Clicks work the same way, so a program that reads the mouse keeps reading it.

Because muxlo now holds the mouse, a plain drag no longer selects text; hold `shift` and drag, which is
how terminals hand a selection back over an application that grabbed the pointer.

`space z` takes the sidebar and the status line away and gives the session every column, so a `shift`
drag there copies the session and nothing else, which is the one thing a terminal cannot do for you
while muxlo is drawing two regions into its grid.

Scrolling back is a mode thing: `ctrl+u` and `ctrl+d` only move the view in Normal mode, so `ctrl+u` still
reaches the shell as kill-line when you are typing. The status line shows how far back you are, and going
into Insert mode drops you at the bottom so you never type at something you cannot see.

`tab` completes: command names, then project names after `:project`, directories after `:open`, and
programs on your `PATH` after `:new`. It fills in as far as every candidate agrees, and once there is
nothing left to share each `tab` steps to the next one. The candidates sit beside what you typed.
`up`/`down` walk back through the commands you ran, and coming back down returns the line you were
part-way through.

Every one of those is a named action, and `~/.config/muxlo/keys.toml` rebinds them:

```toml
[normal]
tab = "next-tab"
z = "none"

[space]
w = "close-tab"
q = "quit"
```

Sections are `global`, `normal`, `goto`, `space`, `next`, and `previous`. `none` removes a binding, and
`quit` is an action with no default key. Every section, key name and action is listed in
[docs/configuration.md](docs/configuration.md). The status line hint and the palette are generated from whatever is bound, so
neither can advertise a key you rebound. `space ?` lists them all.

## Projects

`~/.config/muxlo/projects.toml` is the project list: the directories muxlo shows you no matter where you
started it. `:add` from inside, or `muxlo project add|list|remove` from outside, edits it. A project can
say what it opens with:

```toml
[[project]]
name = "muxlo"
path = "/home/you/dev/muxlo"

[[project.tab]]
program = "zsh"

[[project.tab]]
program = "claude"
```

A project with no preset opens one shell. The preset is only consulted when the daemon has nothing for
that project, so it answers the cold start, not every visit.

`layout.toml` beside it remembers which tab you were on in each project. Which project you land on is not
saved - that is whichever directory you ran muxlo in.

## Agents

muxlo marks a tab with what the agent in it is doing: working, waiting on you, done, or failed. The badge
also rolls up to the project, and `]a` jumps to the next session waiting, wherever it is.

Agents report this themselves through the hooks they already have. `muxlo agent setup` prints the
configuration to paste:

Claude Code, in `~/.claude/settings.json`, over the five events muxlo maps:

```json
{"hooks": {"Stop": [{"hooks": [{"type": "command", "command": "muxlo agent claude"}]}]}}
```

Codex, in `~/.codex/config.toml`:

```toml
notify = ["muxlo", "agent", "codex"]
```

Both read `MUXLO_SESSION`, which muxlo sets on every session it starts, so the same agent run outside
muxlo reports nothing. muxlo never answers an agent's approval prompt - it only tells you one was asked.

## Worktrees

Putting an agent on a branch without disturbing the checkout you are in:

```sh
muxlo worktree add muxlo fix/resize   # beside the project, branch created if new
muxlo worktree list muxlo
muxlo worktree remove muxlo-fix-resize
```

`add` registers the worktree as a project in its own right, so it gets its own tabs and its own branch in
the sidebar. `remove` runs `git worktree remove` without `--force`: git refuses to delete a worktree
holding changes, and the project stays registered. A worktree is not a sandbox - an agent in one can still
reach the rest of your machine.

## How it fits together

```
muxlo (TUI)                    muxlod (daemon)
  projects, tabs, keys   <-->    PTYs, VT parsing, agent state
  reads git                      outlives the interface
        |                              |
        +------- unix socket ----------+
          $XDG_RUNTIME_DIR/muxlo/ , 0600
```

The daemon owns every PTY and parses the terminal output into a screen. The interface does not poll it: it
asks for the next screen and waits, so nothing wakes either process while nothing is happening, and a line
a program prints reaches the screen as soon as the daemon has parsed it. The socket is owner-only in your
runtime directory, and nothing from a session is ever written to disk.

`muxlo daemon status|start|stop` and `muxlo session list|kill` reach the daemon directly.

## License

MIT or Apache-2.0, whichever you prefer - see [LICENSE-MIT](LICENSE-MIT) and
[LICENSE-APACHE](LICENSE-APACHE). This is what the Rust ecosystem does: Apache-2.0 carries an explicit
patent grant, MIT stays compatible with GPLv2, and taking either one means nobody has to pick between
those.

## When something is wrong

[docs/troubleshooting.md](docs/troubleshooting.md) covers the failures we have actually hit, with the
message muxlo prints for each.

## Contributing

`AGENTS.md` is the working agreement: what the project is, the decisions behind it and what each cost, and
the rules for changing it. `docs/roadmap.md` tracks the milestones and `docs/progress.md` records what was
actually verified by hand.

Before sending anything: `cargo +nightly fmt`, `cargo clippy -- -D warnings`, `cargo test`.

Contributions are taken under the same dual license, with no further conditions.
