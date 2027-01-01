# Changelog

All notable changes to hc-tui are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and the project uses
[Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## Unreleased

### Fixed

- A workspace with terminals in both a repository's main checkout and a linked worktree no longer jumps in and out of the repository's group in the sidebar when the focus moves. Its first terminal decides where it is listed, like the Herdr app, and the worktree actions act on that same checkout: `Delete worktree checkout...`, which closes the whole workspace, is no longer offered on a main checkout's workspace because a worktree terminal has the focus.

## 0.1.68 — 2026-12-31

### Added

- hc-tui only: recognize editor local-file URIs (`vscode://file/...`, `vscode-insiders://file/...`, `cursor://file/...`, `windsurf://file/...`) in OSC 8 hyperlinks and wrapped plain text (matching Codex CLI's default `file_opener = "vscode"`), rejecting non-`file/` extension and remote-authority URIs.
- hc-tui only: right-clicking a recognized web or file link inside a pane prepends link actions (`Open link` / `Copy link` or `Preview file` / `Play audio` / `Open in editor` / `Open file` and `Copy file path` via OSC 52) at the top of the pane context menu as a zero-config fallback when outer terminals or `tmux` intercept `Ctrl+Click`.

## 0.1.67 — 2026-12-30

### Changed

- Expanded the built-in `hc-tui` agent skill (`hc-tui --skill` / `skills/hc-tui/SKILL.md`) with guidance for discovering and coordinating existing agents across tabs, workspaces, remote machines (`--on`, `<machine>/<tN>`, remote report-back and filesystem/env isolation), separate `HC_SESSION` cores, and multi-agent parallel handoffs.

## 0.1.66 — 2026-12-30

### Added

- hc-tui only: `keys.toggle_split_direction` (unbound by default) turns the split that holds the focused pane between side by side and stacked, keeping the pane order and the split ratio (#193).

### Fixed

- Move deferred cleanup of unclaimed `edit_scrollback` temporary snapshots onto a client-owned `Store` expiry scheduler (removing the background subshell that `herdr-core`'s `machine.exec` process-group sweep terminated on exit) and narrow eager pre-spawn refusal classification to explicit pre-spawn JSON-RPC refusal kinds/codes so routed relay errors (`unavailable`, `"lost the line"`, timeouts, and unknown runtime errors) never race an opening editor.
- Project pre-resize `?2026h` synchronized-output bytes through an isolated 1×1 scratch VT when capturing observer appearance on `Output::Resize` and honor `on_event_applied` in `visible_pane_event`, keeping cursor-shape and palette overrides across `DECSTR` without flashing cleared or half-painted frames onto the visible VT.
- Restore column-edge mid-token URL stitching (e.g. `.../pu` + `ll/193`, commit hashes, and slug continuations) and truncated file-extension stitching (`foo.c` + `pp:42`, `app.ts` + `x:5`, `ex.js` + `on:7`) while preserving non-stitching guards for standalone URLs followed by prose and adjacent independent file paths.
- Skip redundant per-target `herdr-app` document fetches during multi-target `Close` when `herdr-app` is absent on that machine (while keeping per-target `terminal.get` incarnation/label revalidation and live `herdr-app` rechecks when present), scale `Close` deadlines with target count up to 60 s, preserve a minimum execution window after brief queue stalls, and auto-respawn crashed operation lanes up to a bounded crash-loop limit.
- Preserve `AttachConn` single-retry and SSH stderr diagnostics if a newly negotiated connection closes before its publication lease; detach the host audio worker thread handle on bounded-shutdown timeout so `Drop` never blocks a second time; continue installer post-reap `SIGKILL` escalation while surviving process-group children remain alive; record the replacement incarnation on `warm_mismatch` so input typed during cold recovery is not discarded twice; and queue `Esc`-cancelled late popup kills across transient offline windows until the same core reconnects.

## 0.1.65 — 2026-12-29

### Fixed

- Revalidate terminal incarnation (`created_ms`) and fresh `herdr-app` workspace membership immediately before every `terminal.kill` in multi-target closes (including the first target), discard queued human input unconditionally on warm-attach incarnation mismatch before cold reopen, and capture image-paste core/incarnation/target-kind at gesture start so terminal restarts during async clipboard reads cannot deliver paths to replacement programs.
- Replace scalar pending-action counters with an explicit `ActionId`-keyed outstanding-action table scoped by core id, store generation, and lane; supervise every execution lane independently so a single stopped lane immediately retires only its affected pending actions/UI state and surfaces an error notice without stranding other lanes, and retire stale actions cleanly on core switch or store replacement.
- Hold lifecycle locks across non-blocking `SIGKILL`/`SIGTERM` delivery in the host audio worker and a dedicated installer process supervisor so signals never race with child reaping or PID/PGID reuse; propagate audio worker thread-creation failures without caching a dead worker, perform bounded audio teardown on clean CLI exit, and publish actual backend start timestamps via `PlaybackPoll::Starting` so audio progress never drifts during startup preparation.
- Bind `SingleFlight` attach publication to a temporary claim lease over a weak live cache so cancelling all waiting attaches after publication and before claiming tears down the unclaimed transport immediately while preserving `shared_rpc` idle caching.
- Restrict eager `edit_scrollback` temporary-snapshot deletion to positive definitive `terminal.run` refusals (treating undecodable `CallError::Shape` replies and transport errors as ambiguous), add remote-side `.unclaimed` ownership handoff and bounded expiry for orphaned snapshots, route `EditScrollback` on its own dedicated execution lane with end-to-end submission deadlines so slow image uploads never head-of-line block editor launches, and allow `Esc` to cancel pending popups and reap late-spawning terminals.
- Preserve pre-resize appearance updates (cursor shape and palette overrides) held inside an open `?2026h` synchronized frame ahead of observer replacement paints without presenting an intermediate frame, and gate direct `toggle_lock` bindings through `OverlayPlan` so `UpdateModal`, `Peek`, and `PopupPending` can no longer be bypassed into keyboard lock.
- Scope workspace rename, worktree context-menu actions, and `layout_edit_on` strictly to their target endpoint when local and remote workspace ids collide; propagate live-reloaded `[advanced]` scrollback budgets to existing panes for future cold attaches without rebuilding live VTs; tighten hard-wrapped link stitching so complete standalone URLs and independent paths on adjacent lines are not merged; and recognize incomplete URI scheme boundaries (`sandbox:`, `file:`, `http:`, `https:`) before trimming trailing punctuation.

## 0.1.64 — 2026-12-29

### Added

- hc-tui only: opt in to agent status icons in desktop tab titles with `[ui] tab_status_indicators = true`.

- hc-tui only: opt-in `[ui] open_no_parent_workers_as_popup = true` (default `false`, live-reloaded): an agent with no parent (`hc run --no-parent`) and no placement of its own gets no tab. Its row opens it in the popup that workers open in. An interactive shell keeps its tab, and an agent keeps its own when its machine has no other tab.

### Fixed

- Hardened `hc-vt` FFI callback ownership (`Box::into_raw`/`from_raw`), zero-width/zero-height pixel-size guards, atomic `0700` SSH control-socket directory verification, and endpoint-scoped workspace closing so remote close confirmations cannot delete unrelated machines' terminals.
- Hardened `hc-proto` connection lifecycle and fan-out: fixed `Client` closed-state propagation, bounded/cancellable single-flight `shared_rpc` fan-out so failing or cancelled openers do not deadlock waiters, replaced `CorePin` `RwLock` with lock-free/poison-safe semantics and `Arc<AtomicBool>` drift signalling, and ensured warm attach mismatches tear down cleanly.
- Isolated observer VT repaint error boundaries, bounded scrollback export reads with hard per-chunk deadlines and guaranteed temporary-file cleanup, and tightened `screen_text` slice bounds.
- Replaced the single-lane FIFO operations store with an explicit `ActionId`-attributed 3-lane store (layout, transfer, and popup/worktree/machine ops) so slow transfers or worktree commands never block layout/focus operations, typed `is_gone` matching avoids false positives, refused popup/float submissions disarm cleanly, and image-paste uploads revalidate terminal incarnation (`created_ms`).
- Unified overlay Z-order, input/mouse/paste routing, cursor suppression, and key-repeat identity under `OverlayPlan`; invalidated all cached hit maps on `Resize`; removed per-click `ShellHitMap` cloning; brought live config reload into parity with startup validation (including `[advanced]`, `[worktrees]`, and `keys.remote_image_paste`); moved host audio preview slicing/spawning/reaping onto a non-blocking coalescing background worker; hardened installer/curl teardown and background worker restarts; fixed same-buffer `?1003h`/`?1003l` mouse-capture tracking; and reserved an event slot in `HostOut` so terminal failure notifications are never crowded out by unread `FrameDone` bursts.
- Reconstruct file paths, `sandbox:/` / `file:/` URIs, and `http(s)://` URLs split across TUI hard-wrapped lines (explicit newlines with continuation indentation, such as Codex CLI paragraph wraps) when `Ctrl+Click`ing or hovering on any wrapped segment, and reject standalone directory URIs ending with `/`.

## 0.1.63 — 2026-12-28

### Added

- Implement `edit_scrollback` (`prefix+e`): exports a bounded 1 MiB UTF-8 tail snapshot of the focused pane (unwrapping soft-wrapped lines, trimming trailing blank viewport rows, and reading the alternate screen safely without switching) via `machine.exec` stdin into a private `0700`/`0600` temporary file on the pane's machine, opens `$VISUAL`/`$EDITOR` in an ephemeral 90% popup positioned near the last populated line, and removes the temporary directory via a shell `trap` wrapper on exit or early dismissal.
- Sidebar machine diagnostics: narrow sidebars fall back from `! needs login` to `! auth` for confirmed auth-required remotes, hovering over non-Online machine status badges emphasizes them, and clicking a non-Online remote's status badge opens a 15-second diagnostic toast with sanitized state/reason (`MachineView.why`) and an actionable hint (without collapsing the section or giving SSH login advice to Herdr Network / `--via` peers).

### Fixed

- Prevent rapid unbracketed character-by-character pastes from tripping `Pending terminal input exceeded the bounded queue` by bounding consecutive keyboard-input drain turns, adding bounded 50 ms admission control when the active pane's input queue is near full, and honoring `try_send` overflow when completing image-paste suppression.
- Safely re-assert host terminal input modes (bracketed paste, focus reporting, mouse tracking, and Kitty keyboard protocol using non-stacking `CSI =<flags>;1u` instead of repeated pushes) on host `Resize` and `Focus(true)` without re-entering the alternate screen.
- Move host terminal writes onto a single-owner asynchronous OS writer thread (`HostOut`) with single-frame backpressure in the draw scheduler, bounded control queues, decoupled tiled-geometry syncing, accurate OSC 52 copy-feedback reporting, and a bounded shutdown teardown budget so raw mode is always restored even if the host terminal stops reading stdout.

## 0.1.62 — 2026-12-28

### Added

- Support `herdr-core` `0.1.23` Herdr Network management in the Machines popup (`Ctrl+B m`) when the connected core advertises the `network` feature: displays `network.status` summary and selected peer details (`net`, admin, inbound/outbound permissions, expiration, and `ssh shadows net:…`), adds `b` to block/unblock peers (`machine.block`), and exposes `L` (`hc network login`), `I` (`hc network invite`), and `S` (`hc network status`) actions in the Machines popup and Local context menu (hidden on older cores).
- Support `machine.rm --ssh` (`ssh_only: true`) when removing a shadowed SSH machine entry that still has an underlying Herdr Network peer, keeping network access intact.
- Display `ended_by` attribution on finished/lost pane banners (`finished (<ended_by>)` / `lost (<ended_by>)`) and keep `ended_by` synchronized from live `finished`/`lost` terminal events.

### Changed

- Synced `hc-proto` feature/method constants (`ended_by`, `network`, `network_stream_v1`, `machine.block`, `machine.access`, `network.status`), compatibility docs, and the OpenRPC test schema fixture with `herdr-core` `0.1.23`.

### Fixed

- Backported Ghostty's Kitty graphics upload size-limit guard (`kitty-upload.patch`) to `hc-vt` (applied directly in `build.rs` without requiring `git` on `PATH`), dropping unfinished chunked image uploads and overflowing animation frames as soon as they exceed the image storage limit.
- Created Unix SSH control-socket directories atomically with mode `0700` (`DirBuilderExt::mode`), avoiding a race where concurrent remote streams under permissive umasks could briefly observe a group-writable directory and skip `ControlPath` multiplexing.

## 0.1.61 — 2026-12-28

### Added

- hc-tui only: expanded pure-Rust Quick Preview media support with zero C dependencies — audio now decodes `.m4a` (AAC-LC/ALAC), `.aac` (ADTS), `.aif`/`.aiff`, `.caf`, `.mp2`/`.mp1`, `.oga`, ADPCM WAV, and non-Opus `.mka`/`.webm` (with smart decodable-track selection and an explicit Opus diagnostic), and images now decode `.ico`, `.tif`/`.tiff`, `.tga`, `.qoi`, and `.pnm` (`.pbm`/`.pgm`/`.ppm`/`.pam`).

## 0.1.60 — 2026-12-27

### Added

- hc-tui only: `zoom = false` on a `[[keys.command]]` entry with `type = "pane"` opens the command as a normal right-hand split instead of zooming it over the tab (default `true`). Several command panes can be open at once, and each closes when its own command exits (#186, #188).

### Fixed

- Plain-text file and image links wrapped in tool-call prefixes (`Read(~/path/image.png)`, `Edit(src/main.rs:10-20)`, `Read(~/a.png, limit=50)`, `Bash(./scripts/build.sh --flag)`), Markdown links/images (`[label](path)`, `![alt](path)`), or CLI flags (`--config=~/.config/...`, `file=src/lib.rs:42`) now unwrap cleanly before path resolution and preview type detection while keeping balanced brackets inside real path segments intact.
- Pictures no longer disappear when you leave a pane after typing in it. When a press was still waiting for its release, the whole screen stayed with the old connection and the pane was rebuilt from the core, which keeps no pictures. Text committed by an input method never gets a release, so typing Chinese, Japanese or Korean once was enough. A picture still being sent at the moment you leave such a pane is lost as before (#189).
- Text from an input method, such as Chinese, Japanese or Korean, no longer counts as a key held down. Each time you left a pane after typing some, its old connection stayed open and answered the program's queries a second time (#190).

## 0.1.59 — 2026-12-26

### Added

- hc-tui only: opt-in `[ui] show_terminal_id = true` (default `false`, live-reloaded) displays each pane's machine-local `hc` terminal ID (`t1`, `t3p`, stripping any `<machine>/` prefix) purely in client chrome without writing `herdr.title`: single-pane tabs append `·(<id>)` in the desktop tab bar (keeping `rename tab` clean), and multi-pane tabs show `<id>` or `<title>·(<id>)` at the top-left of every visible top pane border wider than 4 cells (including zoomed, mobile, and hidden-tab-bar layouts), with suffix-preserving truncation, overflow-ellipsis reservation, and mouse badge clearance (#185).

### Fixed

- Active OSC 8 hyperlinks left open before a soft reset (`DECSTR`, `CSI ! p`), warm tab-switch replay, observer resize repaint, or image-preserving alternate-screen re-entry are now closed immediately so replayed screens and subsequent live output can no longer be stamped with a stale hyperlink across every painted cell.
- Host ANSI rendering now closes an active OSC 8 sequence before non-contiguous cursor jumps (`CUP`), preventing host terminals such as Kitty from merging disjoint cells and rows sharing the same URI into one hover-highlight group.

## 0.1.58 — 2026-12-25

### Added

- hc-tui only: clear clickable mouse-tracking indicator (`◉ MOUSE · app` / `○ MOUSE · local`) on the tab bar right edge — with matching badges on split pane top borders, floating/worker popup borders, the mobile header, and a top-right pane fallback when the tab bar is hidden — whenever the focused terminal enables VT mouse tracking (`1000`/`1002`/`1003`). Click the badge, press `Ctrl+B M` (`keys.toggle_mouse_tracking`, default `"prefix+shift+m"`), or use **Pause/Resume pane mouse tracking** in the pane right-click menu to toggle per-pane local mode (plain left-drag selection, wheel scrollback, primary-screen `PageUp`/`PageDown`, and context menu) while keeping hc-tui chrome clickable.
- hc-tui only: a Nix flake that builds hc-tui from source on Linux: `nix run github:followcat/hc-tui` (#183, #184).

### Changed

- Expanded the built-in `hc-tui` agent skill (`hc-tui --skill` / `skills/hc-tui/SKILL.md`) with clear workspace placement, topology, lifetime, and handoff rules for opening another agent in a new tab in the same workspace.

### Fixed

- Tests that pin a child's `PATH` now discover host tools on `PATH` when `/usr/bin` omits them (such as on NixOS) (#182).

## 0.1.57 — 2026-12-25

### Added

- Workspaces can be reordered by dragging their rows in the expanded sidebar (default, compact and multi-machine), like herdr 0.9.5. A repository's checkout moves together with its linked worktrees, and a row stays on its own machine. The order is kept in the shared `hc-tui` layout document, so every client shows it; the `herdr-app` document is not written (#173, #180).
- hc-tui only: `--remote ssh+docker://[user@]host[:port]/[user@]container` connects to an `hc` session inside a remote Docker container through `ssh` and the host's `docker` CLI, using authority-namespaced `ControlPath=<dir>/sd<tag>-%C` sockets (isolating `ssh+docker://` from plain SSH and across SSH config aliases with distinct `SetEnv DOCKER_CONTEXT` stanzas) and terminal fail-closed core-identity pinning (`hello.core.id`) with compact narrow-terminal restart notices (#175).

### Changed

- Retired seven always-on hc-tui `[ui]` toggles (`agent_panel_space_headers`, `agent_row_status_message`, `fold_worker_helpers`, `nest_worker_terminals`, `pinned_agents`, `popup_backdrop`, and `popup_shadow`) so these sidebar and modal improvements are built-in behavior. Existing `config.toml` files containing these keys are silently accepted without unknown-key diagnostics.
- The keyboard lock moved from `Ctrl+G` to `Ctrl+B Ctrl+G`, so programs receive `Ctrl+G`: Claude Code, Pi, Codex CLI and Gemini CLI open your prompt in an editor with it. While locked, `Ctrl+G` alone unlocks and the prefix still goes straight to the program. The new `[keys] toggle_lock` changes the key; `toggle_lock = "ctrl+g"` restores the old behaviour and `[]` turns the lock off (#178, #179).

### Fixed

- Inline images drawn with Kitty Unicode placeholders, such as Claude Code's thumbnails, now show instead of staying blank. They also work on host terminals without placeholder support, such as WezTerm (#147, #177).
- Starting an agent that checks its saved sign-in first, such as Antigravity CLI, no longer rings or shows "needs attention" each time. A sign-in the agent asks for later, and any other question or permission prompt, still alerts (#181).
- Hardened Unix SSH `ControlPath` handling across plain SSH and `ssh+docker://`: reserve OpenSSH's 17-byte temporary mux bind suffix (`MAX_SOCKET_PATH - 17`: 90 bytes on Linux, 86 on macOS) and omit `hc-tui`'s control options without creating a control directory whenever the resolved directory is non-absolute, non-UTF-8, or contains whitespace, quotes, `%`, `$`, or control characters (#175).

## 0.1.56 — 2026-12-24

### Fixed

- Navigating down past the bottom of the sidebar `agents` (and single-machine `spaces`) list with keyboard shortcuts now scrolls smoothly row by row instead of jumping a full page to the top of the viewport, matching upward scrolling across standard, compact, folded rail, multi-machine, and worker-popup views.

## 0.1.55 — 2026-12-23

### Fixed

- Update modal `OUTPUT` box and fenced code rows now paint `surface1` across every cell from the leading space through the text, wrapped continuation indents, and right-edge padding instead of leaving text cells on the modal `overlay` background (#172).

## 0.1.54 — 2026-12-23

### Added

- External focus requests via the `hc-tui-focus` document now accept an optional top-level `"from"` terminal address (such as `$HC_TERMINAL_ID`). When `"from"` matches the currently open popup and its target resolves, `hc-tui` closes an ephemeral popup (or hides a persistent float without auto-restoring on return) and jumps focus immediately, letting popup-hosted switchers and hubs jump without polling for exit or sleeping; unrelated requests while a popup is open remain blocked.

### Fixed

- OSC 7501 `error` status records now map to a first-class urgent `Error` status (red `●` / `!`, ranked right behind `Blocked` and above `Done`/`Working`/`Idle`) instead of `Unknown`, preventing auxiliary named records (such as `idle` or `working`) from overriding and hiding agent failures in the sidebar, tab/workspace dots, pane borders, navigator, and mobile summary.
- Locally owned panes no longer show a spurious `"Terminal uses a different size"` banner when toggling alternate screen with `ui.pane_scrollbars = true`, when closing a split pane via `Ctrl+D` / shell exit, or when inventory publishes a newly created terminal while its attach is still opening (#171).

## 0.1.53 — 2026-12-23

### Changed

- A session without workspaces no longer stays blank: like herdr 0.9.5, `hc-tui` creates a default workspace when it starts on an empty core, when the last workspace is closed and when its last shell exits. Several clients on one core create one between them (#170).

## 0.1.52 — 2026-12-22

### Added

- hc-tui only: Enable **Select text with plain left drag** in the pane context menu to select text in mouse-reporting tiled panes while keeping clicks available to the program. The choice is saved per endpoint and defaults to off (#167).
- hc-tui only: `[experimental] register_herdr_app_terminals = true` (default `false`) opts in to registering newly created workspaces and single-terminal tabs in the target machine's `herdr-app` document via CAS `doc.set` while preserving all unknown fields, so headless `hc-tui` + Herdr mobile setups stay in sync without `herdr-app` desktop running (#168, #169).
- `Shift+Wheel` and `Shift+PageUp`/`Shift+PageDown` now always scroll local scrollback on the primary screen (in both tiled panes and persistent floats), providing a consistent escape hatch alongside `Shift+Drag` when a program leaves mouse tracking or application-cursor mode enabled outside the alternate screen.

### Fixed

- Fast tab switches (`A -> B -> A` before the background observer's attach opens) now preserve the in-flight warm incarnation ticket instead of falling back to a cold history replay.
- Raised the off-tab cached observer limit (`RECENT_PANES`) from 32 to 64 and widened the inter-chunk idle tolerance for confirmed `herdr-core` cold history replays (`\x18\x1b[!p`) from 200 ms to 1500 ms (within the 5 s ceiling) so remote SSH/Wi-Fi jitter does not spill partial history onto the visible screen.

## 0.1.51 — 2026-12-21

### Added

- hc-tui only: Quick Preview now supports `.html` / `.htm` files (including `sandbox:/...` report links) across local and remote machines with zero configuration:
  - Built-in three-mode preview: **Gallery** (default when embedded `data:image/*` figures in DOM `<img>` tags or inline `<script>` data, or local relative images, are present — displaying each figure's section heading, context note, and `<figcaption>`/`alt` caption above centered Kitty graphics or 24-bit half-block rendering with slide navigation), **Reader** (`t`/`Tab`, extracted headings/paragraphs/lists/tables with soft-wrap and `/` search), and **Source** (`s`, raw HTML with long inline `data:*;base64,...` blobs collapsed for readability, line numbers, and `e` `$EDITOR` jump).
  - Zero-config host browser launch (`o`): honors a compatible `[ui] file_link_opener` when configured and otherwise opens local files directly or materializes remote HTML into a private `0600` temporary file (cleaned up automatically on exit) for `xdg-open` / `open`.

## 0.1.50 — 2026-12-21

### Added

- Default direct bindings `Alt+PageUp` and `Alt+PageDown` switch to the previous and next workspace (`keys.previous_workspace` / `keys.next_workspace`), and keybinding parsing now recognizes `pageup`/`pgup`, `pagedown`/`pgdn`, `home`, `end`, `insert`, and `delete`.
- Full support for upstream `herdr-core` ordered `size_control` (`SIZE_CONTROL` kind-7 core-to-viewer notices, `FACTS.size` passive preferred-grid updates without claiming control, in-place resize without replacement paint, authoritative `leads` tracking including same-size handoffs, and suppression of locally generated mode 2048 `CSI 48;...t` replies), while staying fully backward-compatible with older official cores and preserving fork `quiet_human_release` (kind 7 viewer-to-core).
- Support for newer upstream `herdr-core` `MachineView` fields (`network`, `shadows_network`, `admin`, `key`, `inbound`, `outbound`, `expires_at`, `keeps_running_after_logout`, `logout_linger_user`), peer-to-peer network states (`blocked`, `inbound_only`, `needs_update`), `--hidden` (`temporary: true`) machine hiding from sidebars and pickers unless focused, and `status_ms` forwarding for rootless `blocked` child status records.

### Fixed

- Down peer-to-peer `network` machines now trigger `machine.connect` instead of opening an SSH `hc machine login` popup, and machines in `blocked`, `inbound_only`, or `needs_update` states no longer offer SSH login or connect actions on Enter or in the machine context menu.

## 0.1.49 — 2026-12-21

### Added

- hc-tui only: text files opened in the `Ctrl+Click` Quick Preview modal now soft-wrap automatically to the modal width (handling CJK wide glyphs, tabs, wrapped target-line highlights, search matches across wrap boundaries, and responsive resizing), with `w` toggling between wrapped and horizontal-pan mode while keeping the top visible line anchored.

### Changed

- Improved out-of-the-box zero-config defaults (explicit `config.toml` overrides remain honored):
  - `[terminal] kitty_graphics` now auto-enables when unset on terminals that pass the startup kitty graphics probe, silently degrading to text on unsupported hosts (explicit `= true` still notifies once on unsupported hosts; explicit `= false` disables images).
  - `[ui] pinned_agents`, `fold_worker_helpers`, `agent_panel_space_headers`, and `agent_row_status_message` now default to `true`.
- Multi-client sessions now work out of the box with zero configuration: each client restores the last shared focus once at startup and then keeps its own independent focus (while continuing to share workspaces, tabs, splits, and zoom structure), and tracks per-terminal PTY size ownership automatically so viewing, switching tabs, focusing windows, or resizing around another client's terminal stays passive (`resumed: true` with warm VT reuse and deferred `FOCUS(true)`) until you type or click to take control, while locally created or claimed terminals still resize seamlessly.

### Fixed

- Remotely induced shared splits, ratios, zooms, and close fallbacks no longer steal PTY size ownership or trigger cold reload churn: passive active panes and size leases attach with `resumed: true` while preserving warm VT reuse (`history: 0`), and existing live active panes and size leases update their local allocations passively until local ownership or human input claims size.

## 0.1.48 — 2026-12-21

### Added

- hc-tui only: `--remote docker://[user@]<container>` connects to an `hc` session inside a Docker container through the local `docker` CLI and its active context.

### Fixed

- With `[terminal] kitty_graphics = true`, a warm repaint that leaves the alternate screen before repainting it no longer paints a full-screen app onto the primary screen. The app's paint returns to the alternate screen with its images kept, so pictures a full-screen app shows (for example Neovim with snacks.nvim) survive a tab switch, and quitting the app restores the shell screen instead of leaving the app's last frame behind (#161).
- The workspace branch probe and the worktree actions now tell a main checkout from a linked worktree by comparing `git rev-parse --git-dir` with `--git-common-dir` instead of the folder's `.git` suffix. A submodule or `--separate-git-dir` main checkout is no longer read as a linked worktree, so its workspace context menu offers `New worktree` / `Open worktree...` again and `Delete worktree checkout...` stays off it.

## 0.1.47 — 2026-12-18

### Added

- Inline kitty images now crop around everything composited over the pane surface instead of painting through it, matching the herdr TUI: popups, peeks and persistent floating panes including their drop shadow, menus, dialogs, help, settings, the update modal, the machines popup, the mobile switcher, notices and notification toasts, the copy feedback card, the mode bar, the link-hover bar, selections, copy-mode search highlights and the copy cursor. Each placement splits at cell boundaries into the rectangles the overlay does not touch and keeps showing there; cropping and restoring never re-upload pixels. When cropping one frame would add more than 32 extra pieces, every image the overlays touch is hidden whole for that frame instead of splitting further. The file preview's own image is not cropped by its own modal, while overlays painted above it crop it like any other image. Images inside popup, peek and floating pane terminals remain unrendered, a documented limitation unchanged by this feature (#147).
- hc-tui probes the host terminal for kitty graphics support at startup: an APC
  `ESC_Gi=31,s=1,v=1,a=q,t=d,f=24;AAAA ESC\` probe goes out right before the
  primary-DA canary of the capability query, and inline images reach the host
  only after its `ESC_Gi=31;OK ESC\` answer. Without support (or before the
  reply) no image bytes are ever emitted, and with `[terminal] kitty_graphics = true`
  a one-time `Images unavailable` notice explains why images stay hidden. Pane
  programs see the same verdict: a positive probe starts advertising image
  support on panes already open, and a negative or unanswered probe leaves
  them answering as terminals without image support.
- hc-tui only: external programs can focus a terminal, space/tab, or 1-based sidebar agent by writing a `schema: 1` request with a unique `id` to the connected core's `hc-tui-focus` document (`doc.set`, e.g. `{"schema": 1, "id": "req-1", "target": {"terminal": "t7"}}`, `{"space": "acme-shop", "tab": "tests"}`, or `{"index": 3}`) (#157):
  - `hc-tui` watches `hc-tui-focus` on the connected core only (`machine: None`), stays strictly read-only on it, and moves all connected viewers silently.
  - Startup documents and core changes are recorded as baselines without moving focus, `last_applied_id` survives reconnects, and requests are dropped while `keyboard_locked`, outside Normal mode, during an armed prefix chord, or while an overlay/modal is open.
- hc-tui only: a `status_message` token for `[ui.sidebar.agents]` rows shows the agent's reported status message, for example `2 shells still running`, or the task title while Claude Code works. It is placed and styled like `agent` and `terminal_title`, drops out when there is no message, and shows one line of plain text: the first line with a visible character, with escape sequences (7-bit and 8-bit) and control characters removed. Only the first 4 KiB of a message is read.
- hc-tui only: `[ui] agent_row_status_message = true` adds that token after the app name on the default agent rows. Custom `[ui.sidebar.agents]` rows are not changed and show the message through the token. With `compact_sidebar` it ends the single-line row.

### Fixed

- A graphics probe reply with extra control keys (for example
  `ESC_Gi=31,s=1,v=1;OK`) now parses as the answer instead of being dropped.
- Quick Preview's raster image rendering is gated on the host graphics probe
  like pane images, and a probe that resolves negative releases image memory
  the pane VTs held for it.

## 0.1.46 — 2026-12-18

### Fixed

- Quick Preview remote image, audio, text-fallback, and `$EDITOR` popup shell scripts no longer double-expand `~/...` paths into `$HOME/~/...` under POSIX `sh`/`bash` (where unquoted `~` inside `${p#~/}` is tilde-expanded by the shell before prefix removal).

## 0.1.45 — 2026-12-18

### Added

- hc-tui only: `[ui] workspace_tab_rows = true` lists each workspace's tabs under it in the expanded sidebar, each with its own status icon, and under a tab with two or more agents one row per agent. Clicking a row focuses that tab or agent, on local and remote machines. In the workspace you are in, the grey focus background marks the focused tab or agent row instead of the workspace row (#143, #152).

### Fixed

- A Claude Code agent on a remote machine now shows `◌ waiting` even when hc-tui started while that machine was unreachable. A failed home lookup was remembered until restart, so the agent stayed `working`. It is now retried every 30 seconds (#160).

## 0.1.44 — 2026-12-17

### Added

- hc-tui only: Quick Preview now supports clicking audio file links (`.mp3`, `.wav`, `.ogg`, `.flac`) across local and remote machines, decoding in pure Rust (`symphonia`) to display format, sample rate, channel layout, duration, file size, a live waveform, and a scrubbable progress bar, with host playback (`pw-play`, `paplay`, `ffplay`, `play`, `aplay` on Linux; `afplay` on macOS), `Space`/`p` play-pause, `Left`/`Right`/`h`/`l` seek (±5s, `Shift`/`H`/`L` ±15s), click-to-seek, `r`/`0` replay, and deterministic stop/temp-file cleanup on close.

## 0.1.43 — 2026-12-17

### Added

- hc-tui only: Quick Preview now renders clicked raster image links (`.png`, `.jpg`, `.jpeg`, `.gif`, `.webp`, `.bmp`) across local and remote machines, displaying format, dimensions, and file size with full-resolution Kitty graphics when `[terminal] kitty_graphics = true` (and a 24-bit TrueColor half-block fallback otherwise).

### Fixed

- Plain-text and OSC 8 file-link resolution now handles single-slash `file:/...` and `sandbox:/...` paths without prepending the pane's working directory, recognizes bare image filenames, and rejects unrelated URI schemes (`data:`, `vscode:`, etc.) from matching as relative paths.

## 0.1.42 — 2026-12-17

### Added

- hc-tui only: `Ctrl+Left-Click` (or `Super+Left-Click`) on OSC 8 `file://` URIs and plain-text file paths (with optional `:line`, `:line:col`, `:start-end`, or `#Lstart[-Lend]` suffixes, including soft-wrapped lines) opens a built-in read-only **Quick Preview** modal instead of ignoring file links or passing them to `xdg-open`/`open`. Files are read asynchronously from the clicked pane's machine via `file.read` (with bounded `machine.exec` fallback), auto-scroll and highlight target lines/ranges, support in-preview search (`/` / `n` / `N`), horizontal pan (`h`/`l`), copying the resolved path (`c`), launching `$EDITOR` at line in an ephemeral popup on the target machine (`e`), and running an optional parameterized `[ui] file_link_opener` (`o`). Holding `Ctrl`/`Super` over a link displays a zero-overhead bottom-row target hint, and `[ui] file_link_action` (`"preview"` default, `"editor"`, or `"external"`) configures the click default.
- hc-tui only: `n` on a machine row in the machines popup (`prefix+m`) creates a new workspace — a terminal — on that machine, like the machine menu's `New workspace`. It works on Local and online machines; on a machine that is not online, `Enter` (log in) remains the way in. The hint line of the popup names it (`n workspace`) (#146).
- Show the workspace's ahead/behind counts (`↑N ↓M`) in the spaces sidebar on official `hc`, read through `machine.exec` with `git rev-list --left-right --count HEAD...@{upstream}` next to the branch probe, as the Herdr app does. A detached HEAD, no upstream or a failed command leaves the counts blank and keeps the branch (#141).

## 0.1.41 — 2026-12-17

### Added

- `hc-tui --skill` prints an Agent Skill manual for coding agents that run in an hc terminal: what hc-tui is, which commands are safe, where a terminal is placed, how to run a team of agents in one space with a worktree each, and how to change the config. It never connects to a core. The same file, `skills/hc-tui/SKILL.md`, is the installable skill (#154, #155).

### Fixed

- Scrolling and two-finger trackpad input in panes showing inline Kitty graphics no longer stall or lag:
  - Large RGB/RGBA host image uploads (>= 16 KiB) now compress with zlib (`o=z`) when smaller than raw, write APC chunks directly without per-chunk allocations, read borrowed libghostty pixels without extra copies, and release oversized frame buffers after flush.
  - Up to 16 off-screen images (64 MiB decoded) stay cached in a bounded host LRU so scrolling an image out and back reuses its upload without retransmitting pixels, while identical pixel re-uploads are deduplicated by a 256-bit SHA-256 content digest.
  - Synchronized output (`?2026h`…`?2026l`) scans incrementally in linear time, raises its hold cap to 16 MiB on graphics-enabled panes so image redraws land atomically, and avoids marking the redraw scheduler dirty while DATA chunks are still held.
  - Pass-through mouse moves and wheel ticks over tracking panes (`?1003`/`?1006`) no longer trigger redundant client redraws; consecutive moves/wheels batch within 1 ms while preserving every report verbatim, and coalesced `WriterProgress` wakes plus bounded pane-event fairness slices keep child output responsive during continuous swipes.

## 0.1.40 — 2026-12-16

### Added

- Inline images from pane programs (issue #147), matching the herdr TUI's kitty graphics. Set `[terminal] kitty_graphics = true` (the old `[experimental] kitty_graphics` still works) in a host terminal that supports kitty graphics, such as Ghostty or kitty, and `kitten icat` or an agent that draws pictures shows them in its pane. PNG, RGB and RGBA uploads are decoded by the pane's VT, cropped to the pane and re-sent to the host only when they change. The setting is off by default, unlike herdr 0.9.5: images do not yet hide behind popups or floating panes, and a program that asks the terminal to read a file gets an error reply. See [runtime](docs/runtime.md#inline-images-kitty-graphics) (#149).

### Fixed

- A pane no longer claims to support images. Its VT answered a kitty graphics query with `OK` and kept the picture, so programs sent images that never appeared. It now stores none and answers as a terminal without image support, so programs fall back to text (#151).
- The navigator's `w` (`working`) filter now lists agents shown as `◌ waiting`. They matched no filter before (#150).
- A Claude Code agent whose turn is over but whose background shells, monitors or sub agents still run now shows `◌ waiting` instead of `working`, also when a background task record is the most urgent one. Claude keeps reporting `working` in that case; hc-tui reads its session file, which says `shell`, on local and remote machines. A new turn shows `working` again within a few seconds, about a second after its message changes, and a changing shell count never blinks `working`. Blocked still wins, a working agent in the same tab still sets the tab and workspace dot, and no notification fires (#150).

## 0.1.39 — 2026-12-16

### Added

- Pane and popup OSC 8 hyperlinks are now forwarded to the host terminal (`\x1b]8;;<uri>\x1b\\`), and `Ctrl+Click` (or `Super+Click`) opens `http://` and `https://` links under the cursor directly via `xdg-open` / `open` (checking OSC 8 links first, including wide CJK glyphs, and falling back to plain-text wrapped URLs).

## 0.1.38 — 2026-12-16

### Added

- Collapsed machine sections in the sidebar now persist per endpoint under `$XDG_STATE_HOME/hc-tui/client-shell/`, matching the official Herdr app.

### Fixed

- Multi-machine sidebar scrolling now keeps a machine's heading visible when revealing its first workspace (so `Local` stays reachable by keyboard navigation) and brings trailing empty machines into view when revealing the last workspace.

## 0.1.37 — 2026-12-16

### Added

- Worktree actions (issue #129): `new_worktree` (default `Ctrl+B G`) opens the reference's create overlay — a generated branch name, a live `<worktrees.directory>/<repo>/<branch-slug>` checkout preview, `git worktree add` of an existing branch or a new one from `HEAD`, then a new workspace on the checkout. `open_worktree` lists the repo's checkouts (`git worktree list --porcelain`, `/` to filter) and focuses the workspace already on a checkout or opens a new one. `remove_worktree` opens the reference's confirmation on a linked worktree with herdr-app's safety checks — upfront dirty/unpushed-submodule warnings, a locked worktree refuses, the space's terminals close and exit before `git worktree remove`, and the branch stays. All three run git through `machine.exec` on the workspace's machine, work on official `hc` from the branch probe's checkout facts, and report `Unavailable` when the core does not offer or denies exec. The context-menu rows `New worktree` / `Open worktree...` / `Delete worktree checkout...` dispatch the same actions (#137).

### Fixed

- The terminal size ownership warning no longer flashes during split drags, including on remote panes. It waits until core has reported every size hc-tui requested (#148).

## 0.1.36 — 2026-12-15

### Fixed

- Refuse to start `hc-tui` inside a terminal of the core it would connect to. The inner client rendered the pane it ran in and fought the outer client for its size, and the chain never ended. `--remote`, another `--session` and `HC_TUI_ALLOW_NESTED=1` still start (#140).
- Split-border drags recover from stale panes in the saved layout once core confirms their terminals are gone. A live split added by another client is preserved (#128, #138).

## 0.1.35 — 2026-12-15

### Added

- hc-tui only: a machines popup on `prefix+m` (`keys.machines`) lists every machine with its live state. `Enter` or a click on a remote machine that is not online runs `hc machine login`, which also connects it, in a popup terminal on the core's machine; a failed login stays on screen until `Enter`. The terminal spans the window so a login URL stays on one line and can be copied. This covers machines that `hc` reports as unreachable while ssh waits for you, as with Tailscale SSH check mode. Machines added with `--via` are connected directly (#130).
- hc-tui only: the right-click menu of a remote machine that is not online and was not added with `--via` has a `Log in` item, which does what `Enter` does on it in the machines popup without opening the popup. Neither offers a login while hc-tui's own link to the core is down (#130).

### Changed

- hc-tui only: a remote machine that is down now shows its state in the sidebar, for example `! needs login` or `· unreachable` in grey, instead of `! error` (#130).

### Fixed

- Route host-committed input-method text (`host_text_commit` under Kitty report-all) to any open popup terminal (ephemeral one-shot popups and persistent floats, not only worker and machine-login popups), and stop committed text or paste from leaking through non-text modal overlays (`popup_pending`, `peek`, context/global menus, update modal) to the pane behind (#135).

## 0.1.34 — 2026-12-14

### Added

- Dynamically group linked Git worktree workspaces under their main checkout in the spaces sidebar (following `herdr-app`), using `repository_facts` checkout metadata on fork `hc` and `git rev-parse --path-format=absolute --show-toplevel --git-common-dir` via `branch_probe` on official `hc`, and wire `Collapse` / `Expand` (`ToggleGroup`) in the workspace context menu (#133).

## 0.1.33 — 2026-12-14

### Fixed

- Stage initial `Terminal::paint` payloads atomically offscreen until `?9001h/l` (or bounded fallback) and scale the cold-history paint gate budget (`4 MiB–32 MiB`, refreshing the 200 ms idle clock up to a 5 s ceiling while chunks arrive) for `herdr-core` history replays (`history > 0`, leading `\x18\x1b[!p`), stopping multi-chunk scrollback replays and split warm screen repaints from flushing or flashing across the terminal while keeping retained screens and stale observers undisturbed until the final frame lands (#131).

## 0.1.32 — 2026-12-10

### Added

- Hydrate opt-in `[ui] compact_sidebar` elapsed status ages directly from root terminal `status_ms` timestamps reported by `hc` `0.1.23+` on initial attach, core reconnect, and server timestamp updates (`<= 60 s` forward clock skew clamped to `<1m`; skew above `60 s`, monotonic underflow, and `Unknown` omitted cleanly), without passing root timestamps to named sub-agent rows or changing `state_change_seq`, agent ordering, idle redraw cadence, or the default `compact_sidebar = false` layout (#126).

### Changed

- Align official `hc` compatibility and the pinned integration test core build to `v0.1.23` (`d2148434`), hardening nested autostart by clearing inherited `OSC7577_TOKEN`, creating scratch test state directories with mode `0700` on Unix, adding an `hc-vt` relay reconnect-notice overwrite regression test, and updating the README, compatibility/integration docs, and tested-version page badge (#122).

### Fixed

- Apply terminal `status_ms` updates on incremental status events in `hc-proto` inventory tracking (`null` clears to `None`, omitted keys from older cores preserve the prior timestamp) (#121).
- Keep a workspace's automatic label instead of marking it user-renamed when confirming the workspace rename dialog without changing its text (#123).
- Tighten opaque generated space-id display fallback and workspace promotion seeding while preserving raw fallback names for truly folderless unadopted spaces without repository facts and keeping existing explicit custom labels untouched (#124).
- Queue an immediate machine-list-only watcher refresh when `machine.connect` succeeds on the currently viewed core, clearing the sidebar delay without waiting for the next heartbeat, re-fetching watched documents, or altering other `machine.*` outcomes (#125).

## 0.1.31 — 2026-12-09

### Fixed

- A remote machine's workspace that is tagged only with an opaque 128-bit hex id now shows its terminal's folder name in the sidebar instead of the id, and is not marked as user-renamed.
- Target the outermost folded ancestor when toggling worker helpers from a deeply nested peeking `Blocked` descendant, and cover folded `agent_entry_index` offsets with unit tests.

## 0.1.30 — 2026-12-09

### Added
- Opt-in `[ui] fold_worker_helpers` and `[ui] fold_idle_agents` sidebar folding (default off) with `Blocked` helper peek-through, clickable `▸ +N helper(s)` / parent chevron / `idle N` toggles, per-endpoint preference persistence, and `[keys] toggle_worker_helpers` / `[keys] toggle_idle_agents` actions.
- Opt-in `[ui] pinned_agents` collapsible `pinned` section (default off) at the top of expanded single- and multi-endpoint agent panels with per-endpoint persistence (`pinned_agents`, `remote_pinned_agents`, `agent_pinned_group_expanded`), subtree pinning with `fold_worker_helpers` and `fold_idle_agents` composability, header click / agent context menu / global menu controls, and default-unbound `[keys] toggle_pin_agent` / `[keys] toggle_pinned_agents` actions.
- Opt-in `[ui] compact_sidebar` and `[ui] sidebar_search_bar` high-density desktop sidebar mode (default off) with single-line space and agent rows, optional `/ Search` jump bar wired to `[keys] goto`, dedicated bottom footer (`menu` and update dot), `agents N` / `M blocked` header counts, and client-observed monotonic elapsed status ages (`<1m`, `{m}m`, `{h}h`, `{d}d`).
- Opt-in `[ui] space_identity_marks` (`"none"`, `"color"`, or `"letter"`, default `"none"`, active only when `compact_sidebar = true`) adding matching color squares or uppercase letter chips to compact top-level space rows and top-level or flat agent rows across `spaces`, `pinned`, `idle`, and multi-endpoint panels while keeping child rows and headers clean and preserving status dots, chevrons, highlights, stale dimming, and elapsed age clearance.
- Opt-in `[ui] sidebar_collapsed_mode` (`"compact"` default, `"hidden"`, or `"rail"`) switching collapsed single- and multi-endpoint desktop sidebars (regardless of `compact_sidebar`) to a 5-column folded icon rail with centered `»` / `/` / `+` / `≡` chrome, space identity marks and tree connectors, blocked/pinned/idle/helper-fold affordances, multi-machine collapse/status badges, update-dot fallback on narrow heights, and worker-popup click-through.

## 0.1.29 — 2026-12-08

### Added

- A banner at the top right of the pane area shows the active remote machine's state
  (`◐ host-a · reconnecting`, in the state colour) while it is not Online, in the desktop and mobile
  layouts, matching herdr 0.9.5. It disappears when the machine is Online again.
- When the active remote machine is not Online and has nothing cached, the pane area shows the grey
  placeholder `host-a: reconnecting. Select a connected machine.` instead of a blank pane. The
  local machine never shows either.
- On official `hc`, which has no `repository_facts`, the sidebar shows each workspace's Git branch, like the
  Herdr app: hc-tui runs a read-only `git rev-parse` in the terminal's folder through the core's `machine.exec`, on
  the terminal's own machine. It asks again when the folder changes, when a command or an agent's turn ends, and
  once a minute. Detached HEAD, a folder that is not a repo and any failure, exec denied included, leave the branch
  blank. Like the Herdr app, a terminal on the core's own machine in your home folder shows no branch (not with
  `--remote`). Where the core reports `repository_facts`, nothing changes.

## 0.1.28 — 2026-12-08

### Added

- `Shift+left-drag` inside a tiled mouse-reporting pane now bypasses child
  mouse tracking to focus and perform local text selection without emitting
  child mouse packets, while keeping `Ctrl+Shift`/`Alt+Shift`, other mouse
  buttons, and floating/popup terminals unchanged.

## 0.1.27 — 2026-12-04

### Added

- The sidebar footer's `menu` launcher opens the reference's global command
  menu — settings, keybinds, reload config, update/what's new and detach —
  with the pointer or Up/Down and Enter. Its click was inert before.

## 0.1.26 — 2026-12-04

### Added

- `machine = "local"` now also works on a non-persistent `popup` command: it runs on the machine running the
  connected core. With `hc-tui --remote`, this is the SSH/core host, not the computer running the hc-tui client.
  The `HC_FOCUSED_*` variables still describe the focused pane (hc-tui only).

## 0.1.25 — 2026-12-02

### Fixed

- The floating terminal is wider: a percentage size is now a share of the whole window, so `80%` covers
  80 % of it and may cover the sidebars. A size in cells still means exactly that many cells.
- The mouse wheel scrolls the floating terminal's history, unless the program in it reads the mouse itself.
- Selecting text in the floating terminal is fast. Dragging past its top or bottom edge scrolls, and the selection
  stays on the same text when new output arrives.

## 0.1.24 — 2026-11-30

### Fixed

- A folder space that forms again in the same folder no longer joins the tab of an
  earlier, still-running generation. When the stored adoption points at a tab that
  a live terminal outside the new batch still carries, the new agent gets a fresh tab
  in the same space. A mapping another client wrote in the meantime still wins (#87).

## 0.1.23 — 2026-11-29

### Added

- With `agent_panel_space_headers`, the grouped agents panel's space headers
  fold and unfold their agents on a click, shown by a `▾` or `▸` chevron. Folds
  are remembered per machine across restarts, and moving to an agent of a
  folded space unfolds it.
- `[ui] nest_worker_terminals` (default `true`): a worker — a terminal started
  from another terminal — that has no placement of its own gets no tab,
  following the Herdr app. Only terminals with a `parent` are affected;
  `nest_worker_terminals = false` keeps them as tabs. Its agent row nests under its parent's row in the grouped
  agents panel, with or without space headers, with `├`, `└` and `│`
  connectors, and reads as the worker's own name in every panel mode. A
  finished worker reads as idle and an `error` as blocked, and a parent takes
  the urgency of its most urgent worker. Clicking the row opens the worker in
  an interactive popup titled `from <parent>`, with `↗ keep` and `×` in its
  title bar; `↗ keep` adds a tab in the parent's space, promoting a folder
  space so it keeps its folder name. Prefix then `Esc` or `Enter` close or
  keep it from the keyboard. A click on an agent row or space header acts
  through any open popup, dismissing it first.

### Changed

- The README and the project page show 0.1.22, with new screenshots and animations.
- Public install and status docs match the v0.1.22 release: official `hc`
  0.1.22 is the tested build, mise `github:followcat/hc-tui` is listed as an
  install path, and Homebrew upgrade commands are no longer shown as if core
  or cask shipped hc-tui.

### Fixed

- Peek's keep refuses a terminal on another machine than the focused one,
  instead of labelling it with the focused machine's space.
- A machine's menu offers New workspace, so a workspace can be made on any
  connected machine, including an empty one (#82).
- The keybinds overlay keeps each key and its description on one row when one
  action has many keys.

## 0.1.22 — 2026-11-27

### Changed

- **Layered modal popups with dimmed backdrops, breathing padding, rounded borders, and drop shadows.** Modals, navigator, settings, update cards, dialogs, peek, floating popups, and context menus now separate visually from the background using theme-derived surface elevation and shadows, fix wide CJK characters straddling popup, overlay, and shadow edges, and add `[ui] popup_backdrop = "dim" | "none"` and `[ui] popup_shadow = true | false` toggles (`docs/keys.md`, `docs/parity.md`).

## 0.1.21 — 2026-11-26

### Added

- Custom commands (`[[keys.command]]`: Popup, pane and shell commands, and
  persistent floats) get `HC_FOCUSED_TERMINAL`, `HC_FOCUSED_MACHINE`,
  `HC_FOCUSED_SPACE` and `HC_FOCUSED_TAB`: the terminal that had focus when
  the key was pressed. Unset when nothing is focused. A `shell` command gets
  them only if it mentions them, and then needs a POSIX shell on its machine.
  See docs/keys.md.
- `[[keys.command]]` `machine = "local"` (default `"focused"`): a `shell`
  command runs on this computer instead of the focused pane's machine.
  `HC_FOCUSED_TERMINAL` and `HC_FOCUSED_MACHINE` still name the focused pane.
  Other types ignore it with a diagnostic.

### Fixed

- **Persistent floats keep their configured size across restarts and config reloads.** Adopted floats look up `hc-tui.command` in `[[keys.command]]` on adoption, show, hide, and host resize (falling back to the stored or default size only when no binding matches), so an `80%` float stays `80%` instead of collapsing to half the pane.

## 0.1.20 — 2026-11-25

### Changed

- A shown float (`Alt+F` popup) takes every key except its popup chords: the
  `Alt+arrow` tab and agent shortcuts, `Ctrl+G` and keys typed while the
  keyboard is locked now reach the float's program instead of switching tabs,
  locking, or landing on the pane behind it. `Alt+F` still hides the float,
  even while locked. (#68)
- A workspace whose name nobody chose follows the folder its first terminal
  works in now, as the herdr app does; a name you typed still wins. A new tab
  and a new workspace open where the focused terminal works now, instead of
  the folder the space was created in. (#65)

### Fixed

- `PageUp` and `PageDown` inside a float page the float's own scrollback, under
  the same rule as a pane (normal screen, no mouse reporting); before, they
  reached the program, which usually ignored them. (#68)
- When a pane's program exits, focus moves to a sibling pane in the same tab
  instead of jumping to the first space. (#67)
- Finished terminals of a space the herdr app closed stay hidden, instead of
  coming back as a space named by its raw id, whatever order they were
  created in. (#66, #69)

## 0.1.19 — 2026-11-24

### Added

- `[ui] agent_panel_space_headers` (default `false`): head each space's run of
  agents with a dim space name and blank separator line when
  `agent_panel_sort = "spaces"`, across single-machine and multi-machine views
  with header-aware scroll reveal. (#59)

### Fixed

- Creating the first workspace (`+ new` / `new_workspace`) on an empty local or
  `--remote` core (or an empty remote machine) no longer fails with
  `No focused terminal`; `cwd` is omitted so the target core starts in its own
  default directory and the workspace takes its folder name from the spawned
  terminal. (#57)
- Unnamed `herdr-app` spaces and tabs now follow the live working folder and
  lead agent's stripped terminal title (and unnamed tabs fall back to the
  running foreground job's name when no agent title names them); finished
  terminals of closed `herdr-app` tabs stay hidden with immediate
  structure-cache invalidation on finish, and `tb`+32-hex app tab IDs are
  suppressed as opaque identities. (#58)

## 0.1.18 — 2026-11-24

### Changed

- The pinned official test core is official `hc` 0.1.22 plus `hc ls --table`
  (`7cb4de47164f1d65db84dfab294166994f143a15`). Verified alignment across the
  0.1.22 changes: chunked remote image paste (`put_chunks`) keeps two-hop
  `machine/tN` uploads on `terminal.put`, aborts on chunk errors, and surfaces
  documented storage/timeout errors without retrying; failed registry saves
  (`unavailable`) surface cleanly and are never retried blindly; remote viewer
  reattach fixes require no client workarounds.

### Fixed

- Child terminals ended because their parent closed (`reason = "killed"` with
  `ended_by.by = "die_with_parent"`) are now auto-reaped alongside normal exited
  terminals, while manual `terminal.kill` records stay untouched. (#56)
- `hc-proto` now treats document-only `events.subscribe` streams (non-empty
  `docs` without a terminal filter, which receive empty terminal snapshots and
  omit terminal events in `hc` 0.1.22) as filtered so sequence gaps and
  heartbeats do not trigger false resyncs.

## 0.1.17 — 2026-11-20

### Changed

- The test suites now create their temporary directories through a `TestDir`
  guard that removes the directory when the test ends, including while a
  panicking test unwinds; 30 sites in hc-tui and 4 in hc-proto use it. CI runs
  the workspace tests through `scripts/check-test-tmp.sh`, which points
  `TMPDIR` at a fresh directory and fails the run when the tests leave files
  behind. There is no behaviour change for users.

## 0.1.16 — 2026-11-19

### Fixed

- The agents list now scrolls to the focused agent row whenever the focused
  pane changes — a tab or workspace switch, a sidebar click, a focus key or a
  focus that arrives from the core — instead of leaving the highlighted row
  out of view. A manual scroll stays until the next focus change, and
  focusing a plain shell touches nothing.

## 0.1.15 — 2026-11-18

### Fixed

- A program that uses synchronized output (`CSI ? 2026 h` … `l`, as both
  Antigravity CLI and Claude Code do) no longer flickers: a frame's bytes are
  held until it closes, so the pane never paints a half-written line or a
  cursor sitting in the middle of the old text. The hold is bounded at one
  second and 256 KiB, a frame boundary inside one DATA chunk paints the frame
  before it, and markers split across chunks are bridged.

## 0.1.14 — 2026-11-18

### Added

- `[advanced] attach_history_lines` — scrollback a cold attach asks the core to
  replay on its first paint: 5000 by default, `0` for the screen only, clamped
  at 50000. A cold open of a 6000-line terminal now carries 5000 lines instead
  of the hard-coded 200.

### Changed

- Tab switches reuse the screen they already have. Leaving a tab hands the
  focused pane's VT to the observer that inherits the terminal, and switching
  back adopts that VT at the new wire's first paint while the observer's live
  wire keeps feeding it — a warm switch costs about one screen on the wire
  (5,958 bytes against 282,496 for a cold open of 5000 lines) and the cached
  scrollback, cursor style and palette survive. A resumed attach, a changed
  terminal incarnation, an evicted observer or a screen that never arrives
  each fall back to a cold attach with full history.
- `[advanced] scrollback_limit_bytes` (Herdr's own key, default 10000000) now
  sizes the client VT for the focused pane and every cached observer alike;
  the former 256 KiB / 64 KiB role split is gone, so a cached tab keeps the
  history it left.

### Fixed

- Leaving a tab now hands its screen to the cached observer. `sync_target`
  read the target after the outgoing wire had idled the pane, so the handover
  never ran and every switch dropped the screen it had.

## 0.1.13 — 2026-11-18

### Added

- Ctrl+V image paste over SSH sends the image in acknowledged pieces
  (`terminal.put_begin` / `put_chunk` / `put_finish`, `put_abort` on failure,
  64 KiB per piece) when the core advertises `put_chunks`; a core without it —
  and any terminal on another machine — keeps one `terminal.put`.
- `hc-proto` models `events.subscribe`'s `docs` (named documents, a trailing
  `*` is a prefix) and keeps the watcher's document subscription list in one
  place (`WatchParams::doc_patterns`) for forks such as backlot.

### Changed

- The pinned official test core is official `hc` 0.1.21
  (`c7517808d64f06609e4ecf0db1757005373cc3a3`), and the OpenRPC schema fixture
  is copied from the same commit. Older official cores keep working.
- `terminal.send`'s `cancelled` error kind reads as a refusal: the notice says
  nothing was typed and that the line can be sent again, never as success.
- `terminal.list`'s `machines` is read as an answer even when empty (`[]` means
  no machines on 0.1.21 and later); older cores that omit it read the same.
- Documentation links the fork's client contract,
  [docs/fork-features.md](https://github.com/followcat/herdr-core/blob/v0.1.21-followcat.1/docs/fork-features.md),
  from the compatibility and status pages.

### Fixed

- `tools/build-test-core.sh` stops git discovery at `target/`: ghostty's
  `build.zig` runs `git describe`, and from the fetched sources git walked up
  into this repository, where a release tag on `HEAD` made zig reject the
  checkout (`tagged releases must be in vX.Y.Z format matching build.zig`).
- The parity gate is meaningful again: the parity config copy selects herdr's
  own agent-panel sort (`spaces`, header label `grouped`) and pins the audited
  popup binding to a one-shot popup, so the default scenario reaches
  `popup-open`'s successors; both clients stand in one fixture directory so the
  navigator's path row compares; the harness excuses exactly the documented
  cells it cannot unify (the version badge, the navigator's pane id, and the
  cursor shape right after the pane command) and nothing else.
