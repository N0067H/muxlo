# Configuration

Everything muxlo saves lives in `~/.config/muxlo/`, or under `$XDG_CONFIG_HOME/muxlo/` when that is set.
Four files, each answering one question.

| File | Answers | Who writes it |
|---|---|---|
| `projects.toml` | what a project is, and what it opens with | you, or `muxlo project add` and `:add` |
| `keys.toml` | which key does what | you only; muxlo never writes it |
| `hooks.toml` | what runs when you leave or enter Insert mode | you only; muxlo never writes it |
| `layout.toml` | which tab you were on in each project | muxlo, on exit |

A file that will not parse is reported with the problem named, and muxlo stops before touching the
terminal. It is never rewritten or repaired for you.

## projects.toml

```toml
[[project]]
name = "muxlo"
path = "/home/you/dev/muxlo"

[[project.tab]]
program = "zsh"

[[project.tab]]
program = "claude"
args = ["--continue"]
```

| Key | Meaning |
|---|---|
| `name` | what shows in the sidebar, and the label the daemon files sessions under. Must be unique |
| `path` | the directory. Must be unique too: one directory cannot be two projects |
| `[[project.tab]]` | optional. The tabs this project opens with, in order |
| `program` | the command to run. No shell, so no pipes, globbing or `&&` |
| `args` | optional arguments, each its own string |

A project with no `[[project.tab]]` opens one shell, taken from `$SHELL` or `/bin/sh`. The preset is read
only when the daemon has no sessions for that project, so it answers the cold start, not every visit.

Being listed here is what makes a project appear no matter where you started muxlo. A directory you only
opened with `muxlo <path>` or `:open` is there for that run alone.

## keys.toml

```toml
[normal]
tab = "next-tab"
z = "none"

[space]
w = "close-tab"
q = "quit"
```

This layers over the defaults rather than replacing them: anything you do not mention keeps working. The
action `none` removes a binding.

### Sections

| Section | When it applies |
|---|---|
| `global` | every mode, before anything else. `ctrl+g` lives here |
| `normal` | Normal mode, no prefix pending |
| `goto` | after the `goto` prefix, `g` by default |
| `space` | after the `space` prefix |
| `next` | after the `next` prefix, `]` by default |
| `previous` | after the `previous` prefix, `[` by default |

Insert, Command and Palette modes are not sections. Insert mode belongs to the program in the tab, and
the other two have fixed editing keys.

### Keys

A key is an optional run of `ctrl+`, `alt+` and `shift+`, then one key name.

Single characters are themselves: `a`, `:`, `?`, `1`. Named keys are `space`, `enter`, `esc`, `tab`,
`backtab`, `backspace`, `delete`, `insert`, `home`, `end`, `pageup`, `pagedown`, `left`, `right`, `up`,
`down`, and `f1` through `f12`.

`shift+` is dropped from single characters, because the character already says it: write `?`, not
`shift+/`.

### Actions

| Action | Does | Bound to by default |
|---|---|---|
| `toggle-mode` | Normal and Insert, back and forth | `ctrl+g` in `global` |
| `insert` | into Insert mode | `i` |
| `command` | open the command line | `:` |
| `palette` | open the command palette | `?` in `space` |
| `goto` `space` `next` `previous` | wait for a key from that section | `g` `space` `]` `[` |
| `next-tab` `previous-tab` | | `l` `h`, and `right` `left` |
| `first-tab` `last-tab` | | `h` `l` in `goto` |
| `last-used-tab` | the tab you came from | `a` in `goto` |
| `select-tab-1` to `select-tab-9` | that tab by number | `1` to `9` |
| `next-project` `previous-project` | | `j` `k`, and `down` `up` |
| `first-project` `last-project` | | `g` `e` in `goto` |
| `new-tab` | a shell, in this project | `n` in `space` |
| `close-tab` | | `q` in `space` |
| `toggle-chrome` | hide or show the sidebar and status line | `z` in `space` |
| `scroll-up` `scroll-down` | half a screen through the scrollback | `ctrl+u` `ctrl+d` |
| `scroll-bottom` | back to the live end | `b` in `goto` |
| `next-waiting` `previous-waiting` | the next agent wanting you, across projects | `a` in `next` and `previous` |
| `quit` | leave the interface; sessions keep running | nothing. `:q` does it |
| `none` | remove whatever was bound here | |

The status line hint and the palette are both built from what is actually bound, so neither can advertise
a key you rebound, and an action you unbind disappears from both.

A name muxlo does not know stops it with the offending word quoted: `teleport is not an action`,
`zz is not a key`, `mystery is not a key section`.

## hooks.toml

```toml
[normal]
program = "fcitx5-remote"
args = ["-c"]

[insert]
program = "fcitx5-remote"
args = ["-o"]
```

muxlo runs the matching command every time the mode changes and waits for it to finish, because the
point is that the keyboard has switched before the next key arrives. A command still running after a
second is stopped and reported, so a hook cannot take the interface with it. Both tables are
optional, and the shape is the one `projects.toml` uses for tabs: a `program`, run directly, and optional
`args`. A command that cannot be run, or that ends badly, is reported on the status line, and a table or
key muxlo does not know stops it at startup rather than being skipped.

Quitting from anywhere but Insert runs the `insert` hook once more, so the keyboard you leave with is the
one you arrived with.

`fcitx5-remote -o` turns the input method on whether or not it was on before, so a shell session you were
typing English into comes back composing. A script that reads `fcitx5-remote` into a file on the way into
Normal mode, and switches back to what it says on the way out, gives you English in Normal mode and
whatever you actually had in Insert.

The reason this exists is the input method. Normal mode reads the letters your keyboard sends, so with a
Korean, Japanese or Chinese input method switched on, `j` arrives as a syllable and no binding matches.
muxlo cannot reach the input method itself - the terminal hands it characters, not keys - but the input
method usually has a command that can. The pair above turns fcitx5 off for Normal mode and back on for
Insert. `ibus engine xkb:us::eng`, `im-select` on macOS and the like go in the same place.

It is the command on your machine, so it only reaches an input method running there. Over ssh, the one
doing the composing is on the other end, where muxlo is not.

## layout.toml

Written on exit, holding which tab was active in each project. There is nothing in it you would want to
set by hand. Which project you land on is not saved, because that is whichever directory you ran muxlo
in.

## Environment

| Variable | Used for |
|---|---|
| `XDG_CONFIG_HOME` | where the four files live. Defaults to `~/.config` |
| `XDG_RUNTIME_DIR` | where the daemon socket goes. **Required** - muxlo will not fall back to `/tmp`, because that is shared |
| `SHELL` | the program a tab opens when nothing says otherwise. Falls back to `/bin/sh` |
| `MUXLO_SESSION` | set by muxlo on every session it starts. Agent hooks read it to know which tab they are reporting about. Not for you to set |
