# Shared structure and layout

Structure is resolved per machine from the read-only `herdr-app` document,
then `herdr.space`/`herdr.tab` terminal labels, then cwd. Foreign versions and
unknown fields are tolerated; unsupported mod content is ignored individually.
Floating terminals retain their space/tab membership and are tiled in the TUI.
Raw length-prefixed identities keep display truncation and punctuation out of
identity. Remote addresses and document keys retain their machine qualification.

Only the connected core's `hc-tui` document is written. Schema 1 stores terminal
address trees, focus/previous focus, zoom, tab names/order, active tabs, closed
incarnations, adoption agreements and the workspace order of each machine
(`spaces`: machine name, empty for the local one, to a list of workspace ids).
Unknown document/tab fields survive writes; unsupported schemas and unknown tree
fields block mutations. Inventory and foreign structure remain authoritative for
membership. Missing members join saved trees, stale/cross-tab members are pruned
for display, and closed records suppress the matching inventory incarnation.

Each edit reads the latest document and uses versioned `doc.set`. Explicit CAS
conflicts reread and reapply the intention, up to eight attempts. Concurrent
splits and unrelated opaque fields survive. Split drags carry the original
topology so a collapsed tree cannot redirect a positional path. On a mismatch,
the drag checks extra leaves in the saved tree with `terminal.get` on each CAS
attempt. Only terminals core confirms are gone or finished can be pruned, and
the remaining topology must still match before the drag writes. Live terminals
and failed lookups that do not confirm absence are kept. A confirmed write is
retained over older watcher publications and fenced to the core ID.
Shared focus follows subsequent document publications without echo writes.

A workspace move is reapplied the same way. Its workspaces, its target and the
ones the client knows are first resolved through the adoption agreements of the
document just read, and a promoted folder workspace stays listed under both
ids. Ids the client does not know keep their places: no stored fact tells a
closed workspace from one another client has just placed. Ids are therefore
never removed from `spaces`. A list grows by one id for each workspace that was
open during some move on its machine and one for each promotion, with no upper
bound; ids without a workspace are ignored for display.

**External focus requests (hc-tui only).** A program in the session can move
focus by writing a `schema: 1` request with a new, non-empty string `id` to the
connected core's `hc-tui-focus` document (`doc.set`). `hc-tui` watches that
document on the connected core only (`machine: None`), never writes it, and
does nothing until a request with a new `id` arrives:

```json
{
  "schema": 1,
  "id": "req-1",
  "from": "t42",
  "target": { "machine": "host-a", "terminal": "t7" }
}
```

- **Targets**, exactly one kind per request:
  - `{"terminal": "t7"}`, `{"terminal": "host-a/t7"}`, or
    `{"machine": "host-a", "terminal": "t7"}`.
  - `{"space": "acme-shop", "tab": "tests"}`: `tab` is optional, needs a
    `space`, and `machine` may pick the machine.
  - `{"index": 3}`: 1-based, in rendered sidebar agent order. An `index` with a
    `machine` is rejected.
  - A top-level `machine` is also read for `terminal` and `space`; the one
    inside `target` wins. A `machine` that contradicts a full address
    (`"machine": "host-b"` with `"host-a/t7"`) rejects the request.
- **Popup-originated requests (`from`, optional):** top-level `"from"` names
  the terminal sending the request (`$HC_TERMINAL_ID` on the local core, or
  `"host-a/t42"` when running on a remote machine). When `"from"` matches the
  currently open popup's terminal address — and no other blocker is active —
  `hc-tui` allows the request once its target resolves, closes an ephemeral
  popup (or hides a persistent float without auto-restoring it on tab return),
  and moves focus immediately without waiting for the popup process to exit.
  Requests without a matching `"from"` are still dropped while any popup is
  open.
- **Viewers:** every `hc-tui` connected to that core follows, silently.
- **Remembered:** the requested pane is stored in the shared layout like a local
  focus change, so its tab reopens on that pane.
- **Dropped, never deferred:** a request whose target is not in the view when it
  arrives, and any request that arrives while the keyboard is locked, outside
  Normal mode, during an armed prefix chord, or while a dialog, overlay,
  unmatched popup, peek, zoomed command pane or menu is open. Its `id` still
  counts as seen, so it never replays.
- **Startup and reconnects:** a request already stored when `hc-tui` starts, or
  when it switches to a different core, becomes the baseline and is not applied.
  The last applied `id` survives reconnects to the same core.

Creating a tab or split uses `terminal.run`, with `herdr.space`, `herdr.tab`
and `herdr.seen=0` labels. Opaque label identities for cwd-only groups are
agreed by CAS before promotion. Concurrent clients reuse that agreement;
old layout keys redirect to the adopted identities. Names and existing label
fields are preserved. The foreign `herdr-app` document is never rewritten by
default; when `[experimental] register_herdr_app_terminals = true` (hc-tui only,
default `false`), newly created workspaces and single-terminal tabs are also
surgically registered in the target machine's `herdr-app` document via CAS
`doc.set`, preserving all unknown fields and leaving splits, renames, and
temporary panes untouched.
Placement and method/schema compatibility are checked before spawning.

**Terminal ID display (hc-tui only).** With `[ui] show_terminal_id = true`
(opt-in, default `false`, live-reloaded), `hc-tui` renders each pane's
machine-local `hc` terminal ID (`$HC_TERMINAL_ID`, stripping any `<machine>/`
prefix such as `host-b/t3p` to `t3p`) purely in client chrome without writing
`herdr.title` or issuing extra RPC calls:
- **Single-pane tabs:** the desktop tab bar appends `·(<id>)` to the rendered
  tab label (for example `zsh·(t1)`, or `zsh·(t1) Z` when zoomed) while keeping
  the stored tab name clean for `rename tab` and without duplicating the ID on
  pane borders even when `ui.pane_borders = "always"`. No single-pane ID is
  drawn when the desktop tab bar is not rendered (mobile layout
  `cols <= ui.mobile_width_threshold`, `ui.hide_tab_bar_when_single_tab = true`
  on a single-tab workspace, or `rows <= 1`).
- **Multi-pane tabs:** the desktop tab bar stays clean, and every pane with a
  visible top border wider than 4 cells—across desktop, mobile, and
  hidden-tab-bar layouts, including zoomed multi-pane tabs—shows `<id>` when it
  has no border label or `<title>·(<id>)` (for example `fix login·(t3p)`) when a
  manual `herdr.title`, OSC 7501 status title, or agent border label is present.
  Panes without a top border (`ui.pane_borders = "off"`, or top-row panes under
  `ui.pane_outer_borders = false`) and panes with `width <= 4` omit border IDs
  rather than overwriting terminal viewport cells.
- **Narrow truncation and remote targeting:** narrow borders and clipped desktop
  tabs (reserving edge cells painted by tab-bar overflow `…` markers) truncate
  the leading title while keeping `·(<id>)` (and `" Z"` when zoomed) intact as
  long as at least one title character fits before `…`, falling back to `<id>`
  (or `<id> Z`) otherwise. Right-aligned pane mouse-tracking badges reserve space
  for the full formatted border title. Because remote workspaces show the
  machine-local ID (`t3p`), commands issued from the local core against a remote
  terminal combine the workspace's machine name from the sidebar heading as
  `<machine>/<id>` (for example `host-b/t3p`; full addresses are also available
  from `hc ls` and, when popup size and label lengths permit, the configurable
  `[keys] goto` jump navigator, default `prefix+g`).

The [default workspace](parity.md) of an empty core is created by one client.
It first writes a `default_workspace` claim to the document by CAS, then lists
the terminals again, and only then spawns; the layout write that follows drops
the claim. A client that finds a claim, or a terminal it did not know, creates
nothing. A creation that fails drops its claim at once. The claim stays when the
client died, or when the spawn timed out or lost its connection and the shell
may still appear; it then expires after 20 seconds. It carries wall-clock time,
so clients whose clocks differ by more than that can still create one workspace
each when they act at the same moment.

Closing records a tombstone and prunes the tree in the same CAS write. Focus
stays in a surviving pane, then moves to the adjacent tab. Close confirmation
captures membership and core identity; submission checks the current view,
and the worker reads the terminal and foreign membership again before kill.
These are separate protocol calls, not an atomic core transaction. Partial
close or an ambiguous transport failure is reported; mutation requests are
never automatically replayed on a replacement connection.

Current-tab VTs stay attached; 32 off-tab VTs form an LRU. Every geometrically
visible pane also holds a silent size lease, and covered zoom panes plus
cached off-tab LRU panes retain their existing size lease so returning does
not resize the program. Observers and silent size holders never send human
input or focus. Each client restores the last shared `document.focus` once at
startup when unfocused, then keeps its own independent focus while sharing
workspace, tab, split, order, and zoom structure. Size ownership is tracked
per terminal automatically: locally created or claimed terminals resize
seamlessly, while unowned terminals, transport recoveries, and remote layout
updates stay passive (`resumed: true`, suppressing standalone `FOCUS(true)`)
until the user types or clicks to take control. Already forwarded held-key
releases can still drain on their original parked input wire. See
[parity](parity.md) for appearance limitations and the client-local
acknowledgement/older-stream stall race.
