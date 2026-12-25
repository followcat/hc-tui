---
name: hc-tui
description: "Use when working in hc-tui and the user asks to open another agent with a specific CLI or model in a new tab in the same workspace, start a discussion or development session, arrange agents as panes or worker popups, place worktrees, locate an hc terminal, or change hc-tui config or keys."
---

# hc-tui: how the person sees your terminals

hc-tui is a terminal client for `hc`. It renders what `hc` runs and has no
control CLI for agents. Read `hc --skill` before running any `hc` command:
the installed `hc` binary is the authority for commands, flags, templates,
messaging, waits, and recovery; this manual covers only how hc-tui arranges,
names, and displays terminals. The desktop window has its own manual
(`herdr-app --skill`). Your address is `$HC_TERMINAL_ID`. `hc-tui --skill`
prints the copy that matches the installed binary.

A *space* (workspace) groups terminals under one workspace identity. A *tab*
is one `herdr.tab` identity inside that space. Multiple terminals sharing the
same space and tab appear as *panes* side by side.

## Safe commands

Inspect with `hc ls` and `hc get <t>`. From `hc-tui`, run only `--version`,
`--help`, and `--skill`. Bare `hc-tui` takes over the terminal and waits for a
person; inside an hc terminal it stops with `nesting is blocked`. Never stop,
restart, or upgrade the person's `hc` core or `hc-tui` unless asked.

## Choose where the agent appears

Match the layout to what the person asked for:

| Person's intent | Placement |
|---|---|
| Background helper or quick review ("check this for me") | Default child worker: no `herdr.space` label; appears nested under your agent row and opens in a popup, keeping the tab bar clean. |
| New tab in the same workspace ("open a new tab with CLI X / model Y to discuss or develop") | Same workspace identity + a new readable `herdr.tab=<name>` (see below). |
| Side by side in the current tab ("put it beside me") | Same workspace identity + the caller's existing `herdr.tab` value (auto-split; exact split direction and ratio are layout-managed). |

## Open an agent in the same workspace

First inspect your own terminal to learn its exact workspace identity and
working directory:

```sh
hc get --json "$HC_TERMINAL_ID"
```

hc-tui resolves workspace membership in this order:

1. The read-only `herdr-app` document, if the person also runs `herdr-app`.
2. Worker hiding: a live child with a `parent` and no `herdr.space` label gets
   no tab and attaches to its parent's space as a popup worker.
3. The `herdr.space` label.
4. Repository checkout identity (on cores with `repository_facts`), else
   machine plus launch `cwd` (displayed as the folder's basename).

### When the caller has a `herdr.space` label (primary path)

Copy the caller's `herdr.space` value **verbatim** — whether it is a readable
name (`team`), a 32-hex opaque id, or a `herdr-app` `sp…` id — and pick a new,
unused readable `herdr.tab=<tab>` name:

```sh
hc run --bg --json --name "$name" --cwd "$cwd" \
  --label "herdr.space=$space" \
  --label "herdr.tab=$tab" \
  --outlive-parent <template-or-cli> "<task>"
```

- Never replace a 32-hex or `sp…` `herdr.space` id with a folder basename, or
  hc-tui will create a second space with the same display name.
- Even when a space comes from `herdr-app`, a live terminal carrying the same
  `herdr.space` id joins that space in hc-tui (though `hc run` does not write
  to `herdr-app`'s desktop document, and an explicit `herdr-app` placement
  overrides a conflicting label).
- Leaving `herdr.tab` unset is a distinct identity from `herdr.tab=default`.
  Readable `herdr.tab` values become the tab title unless the person renamed
  the tab; 32-hex and `tb`+32-hex values are opaque identities.

### When the caller has no `herdr.space` label (fallback space)

Do **not** assume an unlabeled caller is a plain folder space: it may be placed
by `herdr-app` or be a hidden worker itself. For a true fallback space:

- Setting only `herdr.tab` does **not** bypass worker hiding (`herdr.space` is
  what opts out of worker hiding).
- Setting `herdr.space` only on the child splits it into a second space.
- Do **not** relabel the caller with `hc label`: native space promotion
  migrates all members and saved layout atomically via CAS, which manual
  labels cannot reproduce.

To open a separate tab in the same fallback space safely, start it with
`--no-parent` and the exact same launch `cwd` (or checkout) reported in
`hc get --json`:

```sh
hc run --bg --json --no-parent --name "$name" \
  --cwd "$cwd" --label "herdr.tab=$tab" \
  <template-or-cli> "<task>"
```

Prefer the caller's JSON `cwd` (or repository root) over an arbitrary shell
`$PWD`, then wait and communicate by the returned terminal address instead of
`hc wait --children`. If you need parent-child tracking instead, start a
default hidden worker and let the person click `↗ keep` in its popup.

### Across machines

Workspace identity is scoped per machine: identical labels or paths on two
machines never merge. When running from another core against a remote machine,
pass `--on "$machine"` with an absolute path on that machine, copy labels from
a terminal on that machine, and keep the returned `machine/tN` address for all
later commands.

## Lifetime and handoff

| Launch flags | Survives caller exit | `hc wait --children` | hc-tui display |
|---|---|---|---|
| Default (`--parent` implicit, no `herdr.space`) | No | Yes | Nested worker row + popup |
| Default + `herdr.space` | No | Yes | Normal tab or pane |
| Default + `herdr.space` + `--outlive-parent` | Yes | Yes | Normal tab or pane |
| `--no-parent` | Yes | No | Normal fallback tab or pane |

hc-tui nests agent rows only for hidden popup workers; a child with
`herdr.space` stays a normal top-level tab while still participating in core
`hc wait --children`. Use `--outlive-parent` when opening a tab the person may
keep using after you finish; omit it for disposable helpers you clean up
yourself. (`--keep` recovers a dead program into a shell and is independent of
parent lifetime.)

## Discuss or develop with another agent

Follow `hc --skill` for exact command flags and recovery; keep this contract
for multi-turn work in hc-tui:

1. **Choose the agent:** check `hc templates` first and use a template only if
   its CLI and model match what the person asked for; otherwise launch the
   requested CLI directly in interactive mode (never one-shot print modes).
2. **Launch cleanly:** always pass `--bg`, a unique `--name`, exact `--cwd`,
   clear scope (read-only for discussion/review; explicit file boundaries for
   development), and your own `$HC_TERMINAL_ID` if it should report back.
3. **Verify readiness:** check `first_message.sent` on template launches, or
   wait until ready (`hc wait <t>`, `hc get <t>`, `hc read <t>`) before sending
   a prompt so startup sign-in checks or trust dialogs do not drop it.
4. **Drive turns:** reuse the same terminal with `hc send --wait <t>` followed
   by `hc read --lines <n> <t>`. On timeout or uncertain delivery, read before
   retrying; for long reports, ask the peer to write a file and reply with its
   path.
5. **Hand off `blocked` to the person:** if the peer enters `blocked` (approval
   or question) or `error`, inspect `hc read <t>` and report it to the person.
   Sidebar visibility does not replace telling the person; never bypass
   approvals with `--force` unless explicitly instructed.
6. **Finish cleanly:** kill and remove temporary helpers after acceptance;
   leave user-requested tabs alive and report their machine, address, tab name,
   and current status.

`hc get` confirms terminal labels and state, not final UI layout (which also
depends on `herdr-app` and saved layout documents).

## Focus and layout ownership

Layout belongs to the person: never edit the `hc-tui` or `herdr-app` documents
directly, and change placement only through labels (`herdr.title=<text>` sets
the pane title; `herdr.seen=<n>` is written by hc-tui only).

Do **not** move the person's focus unless they explicitly asked to switch to a
terminal. External focus requests use the connected core's `hc-tui-focus`
document (`docs/layout.md`): each request needs a fresh `id`, applies to every
connected hc-tui viewer, and is dropped while locked or covered by an overlay.
Prefer targeting an exact terminal address.

## Give each agent a worktree

`hc` has no worktree commands. `hc exec` runs git, and `hc run --cwd` starts
the agent in the checkout. Use one space per task, named after it, and each
worktree nests under its repository with its branch:

```sh
hc exec git -C /path/to/app worktree add -b task-a /home/user/.herdr/worktrees/app/task-a
hc run --bg --name task-a --cwd /home/user/.herdr/worktrees/app/task-a \
  --label herdr.space=task-a --label herdr.tab=main <agent> "<task>"
```

Put the checkout where `Ctrl+B G` puts it: `<root>/<repo>/<slug>`.
- `<root>` is `[worktrees] directory` in the Herdr config, default
  `~/.herdr/worktrees`.
- `<repo>` is the repository's folder name.
- `<slug>` is the branch lowercased, each run of other characters becoming one
  `-` (`worktree/Fix Bug` is `worktree-fix-bug`).

`herdr-app` keeps case, `.` and `_` in that name. Name branches with lowercase
letters, digits, `-` and `/`, and both clients pick the same path.

Pass an absolute path inside the home of the machine that holds the checkout.
`hc exec` runs no shell, so a `~` from the config stays literal and git
creates a folder named `~`. Keep the checkout outside the repository.
Confirm with `git worktree list` and `hc get task-a`.

After the person accepts the work, stop and remove the agents' terminals as
`hc --skill` describes. Then run `git worktree remove <path>` and
`git branch -d <branch>`. Git refuses a dirty checkout and an unmerged branch;
ask the person before forcing either. A done agent stays in the sidebar until
you kill and remove it.

## Change the config

hc-tui reads the Herdr config: `~/.config/herdr/config.toml`, or the file in
`$HERDR_CONFIG_PATH`. Edit only the asked setting, then tell the person to
press `Ctrl+B Shift+R`. A broken section keeps its old value and the client
reports it. `hc-tui --help` lists the default keys; `Ctrl+B ?` shows the
person's own.

A custom command bound in that config runs with `HERDR_ENV=1` and describes
the focused terminal in `HC_FOCUSED_TERMINAL`, `HC_FOCUSED_MACHINE`,
`HC_FOCUSED_SPACE`, and `HC_FOCUSED_TAB`. Pass them to `hc` as addresses.
