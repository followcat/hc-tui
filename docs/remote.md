# Remote use

You can run `hc` and your agents on a server or inside a Docker container and connect to it with `--remote`. For a reproducible, isolated toolchain, you can keep a devcontainer-style image on a remote host and attach `hc-tui` from your laptop directly into it with `ssh+docker://` — without an `sshd` inside the container. It stacks on the local `docker://` transport from #165, but the workflow is terminal-native: no editor server or socket bind-mount, just `ssh` + `docker exec` into the `hc` session.

## `hc-tui --remote` (SSH)

```sh
hc-tui --remote host-a              # the default session on host-a
hc-tui --remote host-a --session work
```

`--remote` reserves the `docker://` and `ssh+docker://` prefixes for container targets; any other value is passed straight to `ssh`, such as a host alias from `~/.ssh/config`, `user@host`, or `ssh://…`. hc-tui runs
`ssh <target> hc connect --session <s>`, so `hc` has to be on the remote machine's non-interactive `PATH`. Check with
`ssh host-a hc -V`.

Logins use your normal SSH setup, including keys, your agent and `ProxyJump`. hc-tui never asks for or stores a
password. It runs ssh with prompts turned off, so a login that needs one fails right away.

All connections to a target share one SSH login, through a control socket in `$XDG_RUNTIME_DIR/hc-tui-ssh`, or
`/tmp/hc-tui-ssh-<uid>` if that variable isn't set. The login stays open for 10 minutes after the last connection
closes. To leave room for OpenSSH's 17-byte temporary mux bind suffix and avoid option-parsing issues, `hc-tui` omits
its `ControlMaster`/`ControlPath`/`ControlPersist` options (leaving any sharing to your own `~/.ssh/config`) whenever
the expanded `ControlPath` would exceed `MAX_SOCKET_PATH - 17` (90 bytes on Linux, 86 on macOS) or the control
directory is non-absolute, non-UTF-8, or contains whitespace, quotes, `%`, `$`, or control characters.

## `hc-tui --remote docker://` (Docker containers, hc-tui only)

```sh
hc-tui --remote docker://dev-box
hc-tui --remote docker://alice@dev-box --session work
hc-tui --remote docker://1000:1000@dev-box
```

A target prefixed with `docker://` (`docker://[user@]<container>`) spawns the local `docker` CLI directly as a
non-TTY pipe without a shell wrapper:

```sh
docker [--context=<context>] exec -i [-u <user>] <container> hc connect --session=<session>
```

The active Docker context (`DOCKER_CONTEXT`, else `currentContext` in `$DOCKER_CONFIG/config.json` or
`~/.docker/config.json`, else `default`) is resolved once at startup and passed as `--context=<context>` on every
connection, so `docker context use` in another terminal cannot redirect a reconnect. When `DOCKER_HOST` is set and
non-empty, no context is pinned. Saved preferences are keyed by container, session and, for a context other than
`default`, that context; the `default` context and `DOCKER_HOST` keep the plain key.

Askpass is disabled for `docker` (`SSH_ASKPASS` removed, `SSH_ASKPASS_REQUIRE=never`), so a Docker context using
`ssh://` must authenticate without prompts, for example with an agent or a key.

Requirements and behavior:

- **Docker CLI and daemon/context:** `docker` must be on your local `PATH` and able to reach the daemon configured in
  your active Docker CLI context (`hc-tui` itself never connects directly to a Docker Engine socket or TCP API).
- **Container `PATH`:** `hc` is invoked directly without a login shell, so `hc` must be on the container's default
  `PATH` (for example `/usr/local/bin/hc`). Check with `docker exec -i dev-box hc -V`.
- **Manual core startup:** `hc-tui` skips its own local core auto-start over `--remote` (SSH, Docker, or `ssh+docker://`). Start
  `hc server start` inside the container before or after launching `hc-tui`. On Linux, the container-side `hc connect`
  may still start a core itself.
- **`HC_SOCKET`:** a container-side `HC_SOCKET` still applies inside the container, because `hc connect` runs there.
  `hc-tui` does not read or forward it.
- **Host-socket nesting limitation:** if you run `hc-tui --remote docker://...` from inside a host `hc` terminal and
  the container bind-mounts that same host core's Unix socket, `hc-tui` cannot detect the loop from
  `HC_TERMINAL_SOCKET` alone. Detach from the outer client first (`Ctrl+B q`), or use a separate `--session` / socket
  inside the container.

## `hc-tui --remote ssh+docker://` (Docker containers over SSH, hc-tui only)

```sh
hc-tui --remote ssh+docker://host-a/dev-box
hc-tui --remote ssh+docker://alice@host-a:2222/1000:1000@dev-box --session work
hc-tui --remote 'ssh+docker://alice@[::1]:2222/dev-box'
```

> **Dev container on a remote host:** the same container image you use locally for a reproducible toolchain can run on a remote host and be reached with `hc-tui --remote ssh+docker://host-a/dev-box`. The image defines the toolchain for every teammate and CI; `hc-tui` becomes the terminal UI for the agent running in that environment, stacking `docker://` on top of `ssh://` with no extra wrappers or socket bind-mounts. Unlike editor-attached devcontainers, this is a plain terminal session — no editor server, just `hc` inside the container.

Quote bracketed IPv6 targets in `zsh`/`bash` so `[...]` is not expanded as a shell glob. Equivalent IPv6 spellings (such as `[0:0::1]` and `[::1]`) canonicalize to the same target and share one saved-preferences identity; explicit vs omitted SSH user, port, or container user keep distinct preference identities. Percent-encoding (`%xx`) and scoped IPv6 zone IDs (`[fe80::1%eth0]`) are rejected.

An `ssh+docker://[ssh_user@]ssh_host[:port]/[container_user@]<container>` target spawns `ssh` with non-interactive hardening (`-T`, `BatchMode=yes`, askpass disabled) and optional `-p <port>`, running a single-layer remote `docker exec` command on the SSH host without wrapping the container command in `sh -c`:

```sh
ssh [options] [-p <port>] [ssh_user@]<ssh_host> "docker exec -i [-u <container_user>] <container> hc connect '--session=<session>'"
```

Requirements and behavior:

- **Opportunistic SSH connection sharing:** on Unix, `hc-tui` passes `ControlMaster=auto`, `ControlPath=<dir>/sd<tag>-%C`, and `ControlPersist=600` (using `$XDG_RUNTIME_DIR/hc-tui-ssh` or `/tmp/hc-tui-ssh-<uid>`), where `<tag>` is a 13-character lowercase base32 encoding of the first 64 bits of SHA-256 over the transport and canonical SSH authority (`[ssh_user@]<ssh_host>[:port]`). This keeps `ssh+docker://` sockets separate from plain SSH (`<dir>/%C`) and isolates distinct SSH config aliases targeting the same `(host, port, user)` with different `SetEnv DOCKER_CONTEXT` stanzas, while steady-state streams to the same authority (including different containers on the same host) share one SSH login. Concurrent initial opens can race while creating the master and fall back cleanly to independent connections; subsequent streams reuse the established master. *Caveat:* editing `SetEnv` in `~/.ssh/config` on the *same* alias without changing resolved `(host, port, user)` while a `ControlPersist=600` master is still alive can reuse that master until it exits. Off Unix, or when the control directory is unusable, non-absolute, non-UTF-8, contains whitespace, quotes, `%`, `$`, or control characters, or `<dir>/sd<tag>-%C` exceeds `MAX_SOCKET_PATH - 17` (90 bytes on Linux, 86 on macOS, reserving OpenSSH's 17-byte temporary mux bind suffix), `hc-tui` omits its control options and falls back to independent SSH connections (or your own `~/.ssh/config`).
- **POSIX remote login shell & container `PATH`:** OpenSSH runs the remote command through the remote account's login shell once; `docker` must be on the remote host's non-interactive `PATH`, the remote login shell must be POSIX-compatible (`sh`, `dash`, `bash`, `zsh`, `ksh`) for session names containing single quotes or shell metacharacters, and `hc` must be on the container's default `PATH`. Preflight check:
  `ssh [-p <port>] [ssh_user@]<ssh_host> docker exec -i [-u <container_user>] <container> hc -V`.
- **Local Docker env isolation vs SSH `SetEnv`:** `hc-tui` never reads local `DOCKER_CONTEXT`, `DOCKER_HOST`, or `~/.docker/config.json` for `ssh+docker://`, and scrubs inherited local `DOCKER_HOST`, `DOCKER_CONTEXT`, `DOCKER_CONFIG`, `DOCKER_TLS_VERIFY`, and `DOCKER_CERT_PATH` from the spawned `ssh` child so an OpenSSH `SendEnv` rule cannot leak local Docker settings to the server. Explicit OpenSSH `SetEnv` directives, remote login environment variables, and an existing `ControlMaster`'s environment remain under your control; the remote host's default active Docker context is used.
- **Core identity pinning & drift detection:** `hc-tui` atomically pins the first valid non-empty `hello.core.id` across all `ssh+docker://` streams (subscription, shared RPC, and attach) and reconnects. Reconnects to the same `core.id` (such as after network drops or `hc server restart` / `docker restart` preserving core state) succeed while no drift has latched. If a later stream answers with a differing `core.id` (for example after a remote Docker context switch or recreated container with fresh state), `hc-tui` fails closed before issuing `rpc.discover`, `events.subscribe`, or `terminal.attach` and treats the drift as terminal for the rest of the session: every subsequent verification, stream admission, or cached-handle lookup fails closed (even if the original core returns), the watcher and panes park permanently with zero automatic reconnects, background RPC workers are cancelled, buffered pending human input is discarded, newly dispatched input and remote actions are refused, the persistent **"Core changed — restart hc-tui"** notice stays visible (compact on narrow mobile banners so restart guidance never truncates, yielding briefly to 3-second transient error/action notices before returning automatically, and never masked by unbounded pane notices or passive update toasts), and the primary endpoint degrades to `! attention`. Displayed VT scrollback inspection (scrolling, text selection, Copy mode across split panes) and `Ctrl+B q` detach remain available until you restart `hc-tui`. *Caveat:* pinning is scoped to differing `core.id` values; two distinct containers or daemons sharing cloned/restored `herdr-core` state with the exact same permanent `core.id` are not distinguished.
- **Manual core startup:** like SSH and `docker://`, `hc-tui` skips its own local core auto-start over `--remote` (SSH, Docker, or `ssh+docker://`). Start `hc server start` inside the container before or after launching `hc-tui`. On Linux, the container-side `hc connect` may still start a core itself.
- **`HC_SOCKET`:** a container-side `HC_SOCKET` still applies inside the container, because `hc connect` runs there. `hc-tui` does not read or forward it.
- **Host-socket nesting limitation:** like `docker://`, if you run `hc-tui --remote ssh+docker://...` from inside a host `hc` terminal and the container bind-mounts that same host core's Unix socket, `hc-tui` cannot detect the loop from `HC_TERMINAL_SOCKET` alone. Detach from the outer client first (`Ctrl+B q`), or use a separate `--session` / socket inside the container.

Terminals and agents stay on the server. If you detach (`Ctrl+B q`) or lose the connection, they keep running and you
can attach again later, from any client. Clients on the same core share workspaces, tabs, splits, and zoom structure
stored on the core, while each client keeps its own independent focused pane after initial startup and tracks PTY size
ownership automatically — viewing or resizing a window around a terminal another client is using stays passive until
you type or click to take control, with no multi-client configuration required. [Runtime](runtime.md) has the details.

## Pasting text and images

`Ctrl+Shift+V` pastes text. The program receives it as a bracketed paste, unchanged.

`Ctrl+V` pastes a clipboard image. hc-tui reads your local clipboard, uploads the image to the remote core with
`terminal.put` — or, when the core advertises `put_chunks` (official `hc` 0.1.21 and later, and the followcat fork),
in acknowledged pieces (`terminal.put_begin`/`put_chunk`/`put_finish`) so a slow link cannot time out mid-file —
and the program receives the path of the uploaded file. A terminal on another machine (`machine/tN`), and hc-tui
itself running inside an SSH session, take the same route: the core moves the file to that machine. A core without
`put_chunks` keeps one `terminal.put`. On a plain local endpoint `Ctrl+V` is left alone. Local programs read the
clipboard themselves.

On Linux the clipboard read needs `wl-paste` under Wayland or `xclip` under X11. PNG, JPEG, GIF, WebP and BMP are
recognized, up to the 8 MB `terminal.put` limit. A copied image file counts as well: file managers offer
`x-special/gnome-copied-files` or `text/uri-list`, and a `text/plain` holding one absolute image path resolves the
same way a drop does.

The gesture never fails silently. No image and no image file means the key still reaches the program, with a notice
saying so. No display, no tool or a hung clipboard owner means the notice tells you why nothing could be read. The key is
`keys.remote_image_paste` (default `"ctrl+v"`). Set it to `""` to disable the trigger.
[Keys](keys.md#pasting-text-and-images) covers the trigger config and the other gestures.

## More machines with `hc machine add`

`hc machine add` connects a core to other machines over SSH. Their terminals appear in the same sidebar, grouped by
machine. Manage them on the core with `hc machine add|ls|login|rename|rm`. hc-tui doesn't add machines for you on
the command line, but its [machines popup](keys.md#machines) (`Ctrl+B m`, hc-tui only) runs `hc machine login` for a
machine that isn't online, and connects one added with `--via`.

A machine behind Tailscale SSH check mode shows as unreachable, not as needing a login, because ssh waits for you to
open a URL and `hc` gives up first. Open the popup and press `Enter` on it to see the URL.

`--remote` chooses which core your client connects to. `hc machine add` chooses which machines that core can reach.

A sidebar can mix fork and official cores. The [compatibility table](compatibility.md) applies to each machine
separately.
