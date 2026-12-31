# Keys

hc-tui uses Herdr's key model: press a prefix, then an action key. The default prefix is `Ctrl+B`. If you have a Herdr
config (`~/.config/herdr/config.toml`), hc-tui uses its prefix and bindings.

Press `Ctrl+B ?` for the full list, which you can search. It always matches your config.

![The key bindings overlay](images/keybinds.png)

The defaults you'll use most:

| Keys | Action |
|---|---|
| `Ctrl+B q` | Detach (`hc` keeps running) |
| `Ctrl+B w` | Navigate workspaces |
| `Alt+PageUp`, `Alt+PageDown` | Switch to previous / next workspace (hc-tui default; configurable via `keys.previous_workspace` / `keys.next_workspace`) |
| `Ctrl+B g` | Jump to a space, tab, or agent (`goto`) |
| `Ctrl+B m` | Machines popup: see each machine's state, log in or connect (hc-tui only) |
| `Ctrl+B M` | Pause or resume child VT mouse tracking on the focused pane or popup (hc-tui only) |
| `Ctrl+B b` | Show or hide the sidebar |
| `Ctrl+B ?` | Search the key bindings |
| `Ctrl+B s` | Settings |
| `Ctrl+B c` | New tab |
| `Ctrl+B v`, `Ctrl+B -` | Split right, split down |
| `Ctrl+B h/j/k/l` | Move focus |
| `Ctrl+B z` | Zoom the pane |
| `Ctrl+B r` | Resize mode |
| `Ctrl+B x` | Close the pane |
| `Ctrl+B Ctrl+G` | [Lock the keyboard](#keyboard-lock), so every key goes to the program. `Ctrl+G` unlocks. |

`Ctrl+B Ctrl+B` sends a literal `Ctrl+B` to the program. Custom commands bound in your Herdr config work here too.

## Keyboard lock

While the keyboard is locked, every key goes to the program, `Ctrl+B` included and without delay. Use it for Vim,
readline or a nested tmux. A `LOCKED` bar shows the key that unlocks.

By default `Ctrl+B Ctrl+G` locks and `Ctrl+G` alone unlocks. Outside the lock, `Ctrl+G` belongs to the program: Claude
Code, Pi and other agents open your prompt in an editor with it. Change the key with `toggle_lock` (hc-tui only):

```toml
[keys]
toggle_lock = "prefix+ctrl+g"   # default
# toggle_lock = "ctrl+g"        # herdr's key: locks and unlocks
# toggle_lock = "f12"           # any direct key locks and unlocks
# toggle_lock = []              # no keyboard lock
```

- A `prefix+` binding locks with the prefix and unlocks with its key alone. That key needs Ctrl, Alt or Super, or has to
  be a function key: `prefix+l` would unlock whenever you type `l`, so it is refused with a config notice.
- `ctrl+shift+g` needs a terminal with the kitty keyboard protocol. Others send it as `Ctrl+G`.
- If `ctrl+g` is your prefix, the default is not available. Set `toggle_lock` to another key.

## Worktrees

On a Git checkout, `Ctrl+B G` (`new_worktree`) opens the new-worktree overlay: type a branch name (a
`worktree/…` name is pre-filled), watch the checkout path preview under `[worktrees] directory`
(default `~/.herdr/worktrees`), and press `Enter` to create the checkout and open a workspace on it.
An existing branch is checked out; a new one starts from `HEAD`. `open_worktree` (unset by default,
like Herdr) lists the repo's worktrees — `/` focuses the filter, `Up`/`Down` choose, `Enter` opens —
and focuses the workspace already on that checkout when there is one. The workspace context menu's
`New worktree`, `Open worktree...` and `Delete worktree checkout...` rows do the same on the
right-clicked workspace. New/open start from the repo's main checkout, not a linked worktree. Git
runs on the workspace's machine through
`machine.exec`; a core that does not offer it reports `Unavailable`. `remove_worktree` (unset by
default, like Herdr) opens a confirmation on a linked worktree: it warns about uncommitted changes
and unpushed submodule commits, refuses a locked worktree, closes the workspace's terminals and
waits for them to exit, then removes the checkout folder. The branch is not deleted.

Settings changed with `Ctrl+B s` (theme, status indicators, sound, toast delivery) are saved to your Herdr config.
Nothing else in that file changes. [Runtime](runtime.md) covers the prefix, lock and navigation in more detail,
and `goto` under `[keys]` configures the jump shortcut shown by the [compact sidebar](sidebar.md#compact-sidebar) search bar.

## Turning a split

`toggle_split_direction` turns the split that holds the focused pane from side by side to stacked, or
back, without restarting anything (hc-tui only). It is unbound by default:

```toml
[keys]
toggle_split_direction = "prefix+f"
```

```
┌─────┬─────┐             ┌───────────┐
│  1  │ [2] │  Ctrl+B f   │     1     │
│     │     │ ◀─────────▶ ├───────────┤
└─────┴─────┘             │    [2]    │
                          └───────────┘
```

Only that split turns: its other side can be a group of panes, and the rest of the tab stays as it is.
The panes keep their order and the split keeps its ratio. Use `Ctrl+B H/J/K/L` to swap two panes.

## Scrolling a pane

`PageUp` and `PageDown` page the focused pane's scrollback by one pane height when the program does
not use them itself: a shell or a line editor on the normal screen, like a prompt that takes pasted
text. A program on the alternate screen, one reporting the mouse, or a pager in application cursor
mode gets the keys instead, so `less`, `vim` and similar apps keep their own paging. Modified page
keys such as `Ctrl+PageUp` reach the program (unless bound as a shortcut such as the default
`Alt+PageUp` / `Alt+PageDown` workspace switch), and any key the program does get jumps the view
back to the bottom. The mouse wheel scrolls the pane the same way.

Inside a persistent floating terminal (`type = "popup"`, `persistent = true`), the same rule pages the
float's own scrollback, the mouse wheel scrolls it when the program does not report mouse input, and the
pane behind it never moves. A mouse-reporting program still receives the wheel, like a pane.

## Copy mode

`Ctrl+B [` enters copy mode on the focused pane. The program gets none of these keys; the copy cursor
walks the visible screen and the scrollback above it, and `y` copies the selection through OSC 52.

| Keys | Action |
|---|---|
| `h` `j` `k` `l` or arrows | Move the copy cursor |
| `w` `b` `e` | Next word start, previous word start, word end |
| `W` `B` `E` | Same, on whitespace-delimited big words |
| `{` `}` | Previous or next paragraph (blank line) |
| `0` `Home` | Line start |
| `^` `$` `End` | First non-blank cell, line end |
| `g` `G` | Top of history, bottom of the screen |
| `Ctrl+U` `Ctrl+D` | Half page up, half page down |
| `PageUp` `PageDown` | Full page up, full page down |
| `/`, `?` | Search forward or backward; `Enter` runs it, `Esc` cancels |
| `n` `N` | Repeat the search forward or backward |
| `v` or `Space` | Start a selection; `V` selects whole lines |
| `y` or `Enter` | Copy the selection and leave copy mode |
| `Esc` | Clear the selection or search; press again to leave |
| `q` | Leave copy mode |

Rebind the entry key with `keys.copy_mode` in your Herdr config, for example `copy_mode = "prefix+escape"`.

The prefix still arms inside copy mode (unless a search prompt is open): press it, then a normal
binding key, or `Esc` to cancel the armed prefix. Because the prefix key is claimed first, the
copy-mode `Ctrl+B`/`Ctrl+F` page keys only fire when you have bound a different prefix.

Entering copy mode drops any mouse selection in progress.

Inside a popup terminal there is no copy mode: drag with the mouse to select over the popup's visible
frame and the selection copies on release, through the same OSC 52 path as pane selection.

## Mouse selection

Drag with the left button in a tiled pane to select text across visible cells and scrollback. With
`ui.copy_on_select` enabled (the default), release copies through OSC 52; when disabled, the
highlight stays visible until cleared and `Ctrl+C` copies it once.

When the program inside a tiled pane reports mouse events (`1000`, `1002`, `1003`, `1006`, or
`1016`), plain clicks and drags go to the program and a highlighted `MOUSE` badge appears on the
right side of the tab bar (as well as split pane top borders, floating/worker popup borders, the
mobile header, or the pane's top-right corner when the tab bar is hidden).

To pause or resume program mouse tracking for that pane or popup without affecting hc-tui's own
sidebar, tabs, or chrome clicks:

- Click the `MOUSE` / `LOCAL` badge directly;
- Press `Ctrl+B M` (`keys.toggle_mouse_tracking`, default `"prefix+shift+m"`); or
- Choose **Pause pane mouse tracking** / **Resume pane mouse tracking** in the pane right-click menu.

While paused (`LOCAL`), plain left-drag selects and copies text, the mouse wheel and primary-screen
`PageUp`/`PageDown` scroll local scrollback, hover motion stops forwarding, and right-click opens
the context menu. The toggle is per pane and clears nothing in the child terminal's own state, so
clicking the badge or pressing `Ctrl+B M` again restores program mouse tracking immediately.

For one-off escapes without toggling, hold exact `Shift` (`Mods::SHIFT`) with left-press
(`Shift+left-drag`) to focus the pane if unfocused and select locally without sending mouse packets
to the child program, even if `Shift` is lifted before the drag ends (`Shift+wheel` and
`Shift+PageUp`/`Shift+PageDown` also scroll local scrollback on the primary screen). The pane
context menu can also enable plain left-drag selection as a client-local preference. A plain click
still goes to the child and only a drag switches to local selection. This opt-in is useful for the
herdr 0.9.5-style drag-to-copy workflow. Modified clicks, other buttons, wheel events, and floating
or popup terminals keep their normal behavior.

## Copying from Claude Code

hc-tui only. Right-click a line in a Claude Code pane and choose `Copy code block` or `Copy Claude reply`. You get the
text as Claude wrote it, without the line breaks and indents the screen adds, and whole where the pane cuts a long line
with `…`. It works while Claude is busy and leaves your prompt alone. Claude Code's own `/copy` picks from its latest
replies instead.

- The text comes from Claude Code's transcript on the pane's machine, through one read-only `machine.exec`. hc-tui finds
  it by the pane's process (`~/.claude/sessions/<pid>.json`), so it never reads another session. A custom
  `CLAUDE_CONFIG_DIR` is not looked up, and neither are machines without `sh`.
- Only recent replies are searched (the newest 300 texts). When the line belongs to none, a notice says so and the
  clipboard stays as it was.

## Hyperlinks

OSC 8 hyperlinks emitted by pane and popup programs are forwarded to the host terminal so native
terminal hover and click handling works (including over SSH). Holding `Ctrl` (or `Super`) while
moving the pointer over a recognized link shows a one-line target hint at the bottom of the pane
area.

`Ctrl+Left-Click` (or `Super+Left-Click`) inside a pane or popup activates the target under the
cursor (checking OSC 8 links first and falling back to plain text across soft-wrapped lines).
Right-clicking a recognized link inside a pane also prepends link actions at the top of the pane
context menu (`Open link` / `Copy link` for web URLs, or `Preview file` / `Play audio` /
`Open in editor` / `Open file` and `Copy file path` for file links), which stays usable when an
outer terminal or `tmux` intercepts `Ctrl+Click`:

- **`http://` and `https://` URLs** open directly on the client host via `xdg-open` (Linux) or
  `open` (macOS).
- **File links (hc-tui only)** — OSC 8 `file://` URIs (empty authority or `localhost`), editor
  local-file URIs (`vscode://file/...`, `vscode-insiders://file/...`, `cursor://file/...`,
  `windsurf://file/...`), `sandbox:/...` paths, and plain-text paths (`~/...`, `./...`, `../...`,
  `$PWD/...`, `$HOME/...`, `/...`, or relative paths with `:line`, `:line:col`, `:start-end`, or
  `#Lstart[-Lend]` suffixes) — open in the built-in read-only **Quick Preview** modal by default.
  Non-HTML file links are never passed to `xdg-open` or `open`.

If there is no link under the cursor, the click keeps its normal pane behavior.

### File preview (hc-tui only)

The preview modal fetches text files asynchronously from the clicked pane's machine through the
core's `file.read` RPC (falling back to bounded `machine.exec`, or a local read only when
connected to a local core's own machine), so remote machines and `--remote` sessions preview the
remote file without copying it to the client host. Target lines and ranges (`:start-end`,
`#Lstart-Lend`) auto-scroll into view and highlight in the gutter and body.

Raster image links (`.png`, `.jpg`, `.jpeg`, `.gif`, `.webp`, `.bmp`, `.ico`, `.tif`, `.tiff`,
`.tga`, `.qoi`, `.pbm`, `.pgm`, `.ppm`, `.pam`, `.pnm`) also open in the preview
modal (read locally on a local core or streamed up to 7 MiB via `machine.exec` on remote
machines), showing image format, dimensions, and size. Unless `[terminal] kitty_graphics = false`,
when the host terminal's startup kitty-graphics probe resolves positive, images render at full
resolution via Kitty graphics centered inside the modal; otherwise they render with a 24-bit
TrueColor Unicode half-block fallback.

Audio links (`.mp3`, `.mp2`, `.mp1`, `.wav`, `.aif`, `.aiff`, `.caf`, `.ogg`, `.oga`, `.flac`,
`.m4a` AAC-LC/ALAC, `.aac`, and non-Opus `.mka`/`.webm`) decode in pure Rust (read locally up to
64 MiB or fetched in chunks up to 24 MiB via `machine.exec` on remote machines), displaying format,
sample rate, channel layout, duration, size, a live waveform, and a clickable progress bar. Playback
uses the client host's available audio backend (`pw-play`, `paplay`, `ffplay`, `play`, or `aplay` on
Linux; `afplay` on macOS) and stops immediately when the modal closes.

HTML links (`.html`, `.htm`, up to 64 MiB locally or fetched in chunks up to 48 MiB via
`machine.exec` on remote machines) open with zero configuration in a three-mode HTML preview:

- **Gallery** (default when the page contains embedded `data:image/*` figures — in DOM `<img>`
  tags or inline `<script>` data — or local relative images): renders each figure's section
  heading, context note, and `<figcaption>`/`alt` caption above a centered Kitty graphics image
  (or 24-bit half-block fallback), stepping across slides with
  `Left`/`Right`/`h`/`l`/`j`/`k`/`PageUp`/`PageDown`/`Space` or the mouse wheel.
- **Reader** (default when the page has no images, or toggled with `t`/`Tab`): renders an extracted
  readable outline (headings, paragraphs, lists, tables, decoded entities, skipping scripts/styles)
  with soft-wrap (`w`) and in-preview search (`/`).
- **Source** (`s`): displays the HTML source (with long inline `data:*;base64,...` blobs collapsed
  for readability) with line numbers, wrap, search, and `$EDITOR` jump (`e`).
- **Host browser (`o`)**: opens the HTML file in `[ui] file_link_opener` when configured and
  remote-compatible, otherwise falls back zero-config to the client host's system browser
  (`xdg-open` on Linux, `open` on macOS), materializing remote HTML into a private `0600` local
  temporary file cleaned up on exit.

| Keys | Action |
|---|---|
| `j`, `k`, `Up`, `Down`, wheel | Scroll vertically (text / HTML Reader & Source); previous / next figure (HTML Gallery) |
| `PageUp`, `PageDown`, `Ctrl+U`, `Ctrl+D` | Page / half-page scroll (text / HTML Reader & Source); previous / next figure (HTML Gallery) |
| `g`, `Home`, `G`, `End` | Top or bottom of loaded window (text / Reader & Source); first / last figure (HTML Gallery) |
| `h`, `l`, `Left`, `Right`, `0` | Pan horizontally / reset column (unwrapped text); seek ±5s / replay (audio); previous / next figure (HTML Gallery) |
| `w` | Toggle automatic soft line-wrapping (enabled by default in text / HTML Reader & Source) |
| `t`, `Tab` | Switch between HTML Gallery and Reader views |
| `s` | Toggle HTML raw Source view |
| `Space`, `p` | Play / pause audio preview (`Shift+Left`/`Right` or `H`/`L` seeks ±15s, `r` replays); `Space` advances HTML Gallery |
| `/` | Search inside the preview (`Enter` confirms, `n` / `N` repeat, `Esc` clears) |
| `e` | Open the file at the current/target line in an ephemeral `$EDITOR` popup on that machine |
| `c` | Copy the resolved path (with `:line` / `:start-end` if present) via OSC 52 |
| `o` | Run `[ui] file_link_opener` on the client host (for HTML, falls back zero-config to system browser) |
| `Esc`, `q`, outside click | Close the preview modal (stops active audio playback) |

Configure file-link behaviour in `~/.config/herdr/config.toml` (reloaded live with `Ctrl+B Shift+R`):

```toml
[ui]
file_link_action = "preview" # "preview" (default) | "editor" | "external"
file_link_opener = ["code", "--goto", "{path}:{line}"] # optional; placeholders: {path}, {line}, {end_line}, {col}, {machine}
```

For files on remote machines (or under `--remote`), `file_link_opener` runs only when the template
references `{machine}` (for example `["code", "--remote", "ssh-remote+{machine}", "--goto", "{path}:{line}"]`);
otherwise `file_link_action = "external"` falls back to the preview modal.

`{machine}` expands to the `--remote` target: an SSH target such as `alice@host-a`, `docker://[user@]<container>` under `--remote docker://`, or the canonical `ssh+docker://[ssh_user@]<host>[:port]/[container_user@]<container>` (with canonicalized bracketed IPv6) under `--remote ssh+docker://`. Panes on linked machines (`host-b/tN`) expand `{machine}` to that linked machine's name (`host-b`). The `ssh-remote+{machine}` example above is SSH-specific and does not work directly for `docker://` or `ssh+docker://` targets. If you use multiple target kinds, point `file_link_opener` at a small wrapper script that picks the right editor invocation from the `{machine}` value.

## Alt shortcuts

None of these are bound by default. Add the ones you want to `~/.config/herdr/config.toml`, then press `Ctrl+B Shift+R`
to reload it.

### Update

`prefix+u` opens the update card when a newer hc-tui is known, or the release notes of the running version right after
an upgrade. Rebind it with `keys.update` in your Herdr config, for example `update = "prefix+x"`; a binding you set wins
over the default.

### Machines

hc-tui only: `prefix+m` opens a popup that lists every machine, `Local` first, with its
[state](sidebar.md#machine-states). The states update while it is open. Rebind it with `keys.machines` in your Herdr
config, for example `machines = "prefix+f"`; a binding you set on `prefix+m` wins over the default.

| Keys | Action |
|---|---|
| `Up`, `Down`, `k`, `j` | Move the highlight |
| `n` | New workspace on the highlighted machine (`Local` or online machines) |
| `Enter`, or a click on a row | Log in to or connect the machine |
| `Esc` | Close |

What `Enter` does depends on the machine. The line under the list says it for the highlighted one.

| Machine | `Enter` |
|---|---|
| Remote and not online: needs a login, unreachable, connecting, reconnecting or any other state | Opens a popup terminal running `hc machine login <name>`. |
| Added with `hc machine add --via`, and not online | Connects it now, like **Connect** in the [machine menu](sidebar.md#machine-menu). `hc machine login` asks nothing for these. The list stays open. |
| Online | Nothing |
| `Local` | Nothing |

While hc-tui's own link to the core is down, every remote reads as reconnecting and `Enter` does nothing on any machine.

The login terminal spans the whole window, over the sidebar, so that a login URL fits on one line.

When the login succeeds, `hc machine login` connects the machine, the terminal closes, hc-tui reloads the machine list
and you are back in the list. When it fails,
or you press `Ctrl+C`, the terminal stays open so you can read why. Press `Enter` or `Ctrl+C` to close it and return to the list.
Keys typed while the login was still running are discarded, so they don't close it.

An unreachable machine gets the login too because `hc` can't always tell that ssh is waiting for you. With
Tailscale SSH check mode, ssh prints
`# To authenticate, visit: https://login.tailscale.com/a/...` and waits, while `hc` gives up after 20 seconds and
reports the machine as unreachable. The login terminal shows that URL. Open it in a browser, and the login finishes on
its own.

Dragging over text in the login terminal copies it. In a window too narrow for the URL, it wraps and is copied with a
line break at each wrap; widen the window before you open the login.

Switching tabs, or closing the tab underneath, does not close the login terminal.

The login terminal runs on the connected core's machine, in the same `hc` session, like a
[`machine = "local"`](#machine--local-run-on-the-connected-cores-machine) popup command. With `hc-tui --remote` that
is the SSH host, not the computer you are sitting at. If `HC_SOCKET` is not set there, the login uses the socket in
`HC_TERMINAL_SOCKET`, so it reaches a core on a custom socket. `hc` and a POSIX `sh` have to be on the core's `PATH`. Every key
you type goes to that terminal; hc-tui never asks for or stores a password.

### Switch tabs and agents

```toml
[keys]
previous_tab = "alt+left"
next_tab = "alt+right"
previous_agent = "alt+up"
next_agent = "alt+down"
```

| Keys | Action |
|---|---|
| `Alt+Left`, `Alt+Right` | Previous or next tab in the current workspace. Wraps around. |
| `Alt+Up`, `Alt+Down` | Previous or next entry in the sidebar's agents list. Wraps around. |

![Switching tabs and agents with Alt and the arrow keys](images/alt-arrows.gif)

`Alt+Up` and `Alt+Down` follow the agents list, so one press can land in another pane, tab, workspace or machine.
Machines that are offline are skipped. Plain shells aren't in the list: a program counts as an agent only while it has
a status.

### Which terminal was focused

A `[[keys.command]]` popup, pane or shell command, and a persistent float, learns which terminal had focus when you
pressed the key. hc-tui sets these environment variables:

| Variable | Local terminal `t7` | Terminal `t3` on machine `host-a` |
| --- | --- | --- |
| `HC_FOCUSED_TERMINAL` | `t7` | `t3` |
| `HC_FOCUSED_MACHINE` | empty | `host-a` |
| `HC_FOCUSED_SPACE` | space name | space name |
| `HC_FOCUSED_TAB` | tab name | tab name |

The terminal id is the one valid on its own machine, so `hc` calls on that machine accept it as is. `HC_FOCUSED_SPACE`
and `HC_FOCUSED_TAB` are set only when the terminal has them. With nothing focused none of the four exist. The command's
own `HC_TERMINAL_ID` and `HC_TERMINAL_SOCKET` are not changed.

How the command runs: a `popup` or `pane` command is run as a shell line by the machine of the focused terminal. A
remote popup starts in that machine's home directory, a `pane` in the space's folder. A `shell` command is sent to that
machine as a shell line. The variables are added to it, as `export NAME='value'; ` in front, only when the command
mentions `HC_FOCUSED_`, and that needs a POSIX shell (sh, bash, zsh) on the target machine; a `shell` command that
doesn't mention them runs unchanged. A persistent float gets the values from the moment it was first started, not from
later key presses.

#### `machine = "local"`: run on the connected core's machine

hc-tui only: a `shell` or non-persistent `popup` command runs on the machine of the focused terminal. Set
`machine = "local"` (default `"focused"`) to run it on the machine running the connected core even when the focused
pane is on another machine. When using `hc-tui --remote`, this is the SSH/core host, not the computer running the
hc-tui client. `HC_FOCUSED_TERMINAL` and `HC_FOCUSED_MACHINE` are unchanged, so the command still knows which remote
terminal was focused. `machine = "local"` on a `pane`, `plugin_action` or persistent popup command is ignored with
a diagnostic, as is any value other than `"focused"` or `"local"`. Explicit `machine = "focused"` is the default
and is accepted silently.

#### `zoom = false`: open a pane command beside the focused pane

A `pane` command opens in a new split of the focused pane, zoomed over the whole tab, and the split closes when the
command exits. hc-tui only: set `zoom = false` (default `true`) to skip the zoom, so a tool that should stay visible,
such as a log tail or a diff, opens as a normal split on the right:

```toml
[[keys.command]]
key = "alt+a"
type = "pane"
command = "my-tool"
zoom = false
```

Several of these panes can be open at once; each one closes with its own command. `zoom` on any other command type is
ignored with a diagnostic.

### Floating terminal

A `[[keys.command]]` entry binds a key to a command. With `type = "popup"`, the command runs in a floating terminal over
the current tab. This one opens your shell on `Alt+F`:

```toml
[[keys.command]]
key = "alt+f"
type = "popup"
command = "exec \"${SHELL:-sh}\""
description = "open floating terminal"
width = "80%"
height = "80%"
```

![A floating shell opened with Alt+F](images/alt-f.gif)

`width` and `height` take a percentage or a number of cells. While the popup is open, every key goes to it, including
`Esc`.

A popup that just runs an interactive shell — like the `Alt+F` example above — is a *persistent float* per tab: press the
key again to hide it, press it once more to bring it back. Leaving the tab hides it too, but the program keeps running
and coming back shows it again if it was open when you left. It starts in the project directory of the tab it belongs
to, and it ends only when its program exits or when you close that tab or workspace. Other popup commands stay
one-shot: they close and end when you leave the tab. Set `persistent = true` on a `[[keys.command]]` entry to give any
popup command the same per-tab behavior, or `persistent = false` to keep even a shell one-shot. While a float is
starting, its own chord is held back until the terminal is up.

While a float is shown, it takes every key except the `[[keys.command]]` popup chords: those still run their
command, so `Alt+F` hides the float instead of typing into it. Everything else reaches the program, including the
`Alt+arrow` tab and agent shortcuts, a direct lock key and `Esc`; hide the float first to switch tabs or lock the keyboard.
A locked keyboard sends its keys to the shown float, not to the pane behind it, and the popup chord still hides the
float. Plain `PageUp` and `PageDown` page the float's scrollback as described under
[Scrolling a pane](#scrolling-a-pane).

Dragging in a persistent float selects absolute scrollback rows just like a pane: the highlight stays on
the same text while output or scrolling moves the viewport, dragging beyond the top or bottom edge
auto-scrolls, and release copies the originally selected text. One-shot popups keep their visible-frame
selection.

A worker popup (click a worker's agent row) takes the float's rules for typing: every key
reaches the worker, a direct lock key and the popup chords such as `Alt+F` included, and plain `PageUp` and `PageDown` page
its scrollback. It differs from a float in three ways:

- The `previous_tab`/`next_tab`/`previous_agent`/`next_agent` chords still navigate: `next_agent` walks through the
  workers and on to the next agent, and a tab chord closes the popup with its tab.
- The prefix is a two-key chord of its own: prefix then `Esc` closes the popup (the worker keeps running), prefix then
  `Enter` keeps it as a tab, prefix then prefix sends one literal prefix to the worker, and any other key after the
  prefix is dropped. No prefix binding of hc-tui acts from inside the popup, and a prefix already armed in the pane
  underneath is dropped when the popup opens.
- With the keyboard locked, only the exit remains: prefix then `Esc` still closes the popup, and prefix then any other
  key sends the prefix and that key to the worker. Navigation chords and `Enter` no longer act.

A click outside the popup, or on `×`, closes it. `↗ keep` keeps the worker as a new tab in its parent's space,
whichever space has focus; an unlabelled folder space is promoted on the way, so the space keeps its folder name
instead of an id. The title bar reads `from` the parent's name, or its address when the parent has no name.

For a persistent float, `width` and `height` percentages are shares of the whole terminal window, so the
centered float may cover the sidebar and tab chrome. Explicit cell counts still size the frame exactly.
One-shot popups continue to resolve percentages against the pane surface.

Both persistent floats and one-shot popups draw a unified modal frame: the background dims, a 1-cell outer gutter and rounded `╭╮╰╯` border lift the popup onto an elevated surface, and a 1-cell drop shadow sits right and below (terminal-default VT cells keep their translucency, and 16-color `terminal` palettes omit drop shadows). Persistent floats add a rich title carrying the binding, owning tab, and program, with the hide chord hinted on the right — the hint drops when the frame is too narrow to show it clear of the title. The border is the theme accent while focused and turns muted while the [keyboard is locked](#keyboard-lock).

```text
╭ float alt+f — work — zsh          alt+f hide · esc sends to program ╮
│                                                                   │
│  ~/project                                                        │
│  $                                                                │
│                                                                   │
╰───────────────────────────────────────────────────────────────────╯
 ░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░
```

## Pasting text and images

`Ctrl+Shift+V` pastes text. That is your terminal's own shortcut, and the program receives it as a bracketed paste,
unchanged. While a popup is open the paste goes to the popup's program, wrapped only when that program asked for
bracketed paste, just like a pane.

On a remote endpoint `Ctrl+V` pastes a clipboard image instead. hc-tui reads your local clipboard, uploads the image
to the program's machine with `terminal.put`, and the program receives the path of the uploaded file. This applies to
`hc-tui --remote`, to hc-tui running inside an SSH session, and to a focused terminal on another machine
(`machine/tN`). On a plain local endpoint `Ctrl+V` goes to the program unchanged. Local programs read the clipboard
themselves, and Vim needs it for block-visual.

The trigger is `keys.remote_image_paste` in `~/.config/herdr/config.toml`, default `"ctrl+v"`. Set it to `""` to
disable the key. Two other gestures do the same thing wherever it applies: dropping an image file on the window, and
an empty bracketed paste. An empty paste is what a terminal sends for `Ctrl+Shift+V` when the clipboard holds only an
image. PNG, JPEG, GIF, WebP and BMP are recognized, up to the 8 MB `terminal.put` limit. On Linux the read needs
`wl-paste` under Wayland or `xclip` under X11.

A copied image file works too. A file manager puts `x-special/gnome-copied-files` or `text/uri-list` on the
clipboard, and some tools put one absolute image path in `text/plain`. hc-tui resolves the local file and uploads its
bytes, the same way as a drop.

A paste that cannot work never fails silently. When the clipboard holds no image and no readable image file, `Ctrl+V`
still reaches the program, and a notice says so. When nothing can read the clipboard at all (no display, no tool, or a
clipboard owner that stopped answering), the notice says why.

## Sidebar fold toggles

Four optional `[keys]` actions are unbound by default:

- **`toggle_worker_helpers`**: toggles helper expansion for the focused parent (or its enclosing parent when focused on a nested helper or while a worker popup is open) when sorted by `spaces` and no agent view filter is active.
- **`toggle_idle_agents`**: toggles the trailing `idle` group header when `[ui] fold_idle_agents` is enabled and no agent view filter is active.
- **`toggle_pin_agent`**: pins or unpins the focused agent (normalized to its depth-0 root in `spaces` sort, or the active worker popup target) when no agent view filter is active.
- **`toggle_pinned_agents`**: toggles the top `pinned` group header when no agent view filter is active.
