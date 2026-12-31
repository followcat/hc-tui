//! Secondary actions `rpc::run` dispatches after its capability gate:
//! everything that is not a shared-layout read or the close group.
use super::rpc::{is_gone, rm_after_kill, update};
use super::*;
use hc_proto::{
    client::{CallError, Client},
    terminal::TerminalParams,
};
use serde_json::json;

pub(super) async fn run_action(
    client: &Client,
    action: Action,
    scrollback_expiry: &ScrollbackExpiry,
) -> Result<Outcome, String> {
    match action {
        Action::RenamePane {
            terminal,
            created_ms,
            name,
        } => {
            let current = client
                .terminal_get(TerminalParams {
                    terminal: terminal.clone(),
                    caller: None,
                })
                .await
                .map_err(|e| e.to_string())?;
            if current.created_ms != created_ms {
                return Err("Rename target was replaced; reopen the dialog".into());
            }
            client
                .call(
                    "terminal.label",
                    Some(json!({"terminal":terminal,"labels":{"herdr.title":name}})),
                )
                .await
                .map_err(|e| e.to_string())?;
            Ok(Outcome::Done)
        }
        Action::RenameSpace { key, proposal } => update(client, |document| {
            let chosen = document
                .adoptions
                .entry(key.clone())
                .or_insert_with(|| proposal.clone());
            chosen.name = proposal.name.clone();
            chosen.custom_label = proposal.custom_label;
            Ok(())
        })
        .await
        .map(|w| Outcome::Written(Box::new(w))),
        Action::MoveSpaces(moved) => update(client, |document| {
            moved.apply(document);
            Ok(())
        })
        .await
        .map(|w| Outcome::Written(Box::new(w))),
        Action::Machine(op) => {
            let refresh = matches!(op, MachineOp::Connect { .. } | MachineOp::Block { .. });
            let (method, params) = match op {
                MachineOp::Add { target } => ("machine.add", json!({"target": target})),
                MachineOp::Connect { machine } => ("machine.connect", json!({"machine": machine})),
                MachineOp::Rename { machine, new_name } => (
                    "machine.rename",
                    json!({"machine": machine, "new_name": new_name}),
                ),
                MachineOp::Remove { machine, ssh_only } => (
                    "machine.rm",
                    if ssh_only {
                        json!({"machine": machine, "ssh_only": true})
                    } else {
                        json!({"machine": machine})
                    },
                ),
                MachineOp::Block { machine, off } => (
                    "machine.block",
                    if off {
                        json!({"machine": machine, "off": true})
                    } else {
                        json!({"machine": machine})
                    },
                ),
            };
            client
                .call(method, Some(params))
                .await
                .map_err(|e| e.to_string())?;
            if refresh {
                Ok(Outcome::MachineConnected {
                    core: client.core().id.clone(),
                })
            } else {
                Ok(Outcome::Done)
            }
        }
        Action::NetworkStatus => {
            let value = client
                .call(hc_proto::method::NETWORK_STATUS, Some(json!({})))
                .await
                .map_err(|e| e.to_string())?;
            let status: hc_proto::machine::NetworkStatusResult =
                serde_json::from_value(value).map_err(|e| format!("network.status: {e}"))?;
            Ok(Outcome::NetworkStatus {
                core: client.core().id.clone(),
                status: Box::new(status),
            })
        }
        Action::SendLine {
            terminal,
            created_ms,
            text,
        } => {
            verify_incarnation(client, &terminal, created_ms, "Send")
                .await
                .map_err(VerifyError::into_message)?;
            client
                .call(
                    "terminal.send",
                    Some(json!({"terminal":terminal,"text":text})),
                )
                .await
                .map_err(send_failure)?;
            Ok(Outcome::Done)
        }
        Action::Interrupt {
            terminal,
            created_ms,
        } => {
            verify_incarnation(client, &terminal, created_ms, "Interrupt")
                .await
                .map_err(VerifyError::into_message)?;
            client
                .call("terminal.interrupt", Some(json!({"terminal":terminal})))
                .await
                .map_err(|e| e.to_string())?;
            Ok(Outcome::Done)
        }
        Action::Keep {
            terminal,
            created_ms,
        } => {
            verify_incarnation(client, &terminal, created_ms, "Keep")
                .await
                .map_err(VerifyError::into_message)?;
            client
                .call(
                    "terminal.keep",
                    Some(json!({"terminal":terminal,"keep":true})),
                )
                .await
                .map_err(|e| e.to_string())?;
            Ok(Outcome::Done)
        }
        Action::Park {
            terminal,
            created_ms,
        } => {
            verify_incarnation(client, &terminal, created_ms, "Park")
                .await
                .map_err(VerifyError::into_message)?;
            client
                .call(
                    "terminal.label",
                    Some(json!({"terminal":terminal,"labels":{"herdr.space":"","herdr.tab":""}})),
                )
                .await
                .map_err(|e| e.to_string())?;
            client
                .call(
                    "terminal.keep",
                    Some(json!({"terminal":terminal,"keep":false})),
                )
                .await
                .map_err(|e| e.to_string())?;
            Ok(Outcome::Done)
        }
        Action::Kill {
            terminal,
            created_ms,
            allow_gone,
        } => {
            match verify_incarnation(client, &terminal, created_ms, "Kill").await {
                Err(VerifyError::Call(ref error)) if allow_gone && is_gone(error) => {
                    return Ok(Outcome::Done);
                }
                result => result.map_err(VerifyError::into_message)?,
            }
            match client
                .terminal_kill(TerminalParams {
                    terminal: terminal.clone(),
                    caller: None,
                })
                .await
            {
                Ok(_) => {}
                Err(error) if allow_gone && is_gone(&error) => return Ok(Outcome::Done),
                Err(error) => return Err(error.to_string()),
            }
            rm_after_kill(client, &terminal).await?;
            Ok(Outcome::Done)
        }
        Action::Exec { line, machine } => {
            client
                .call("machine.exec", Some(json!({"line": line, "on": machine})))
                .await
                .map_err(|e| e.to_string())?;
            Ok(Outcome::Done)
        }
        Action::ReadClaudeReply(wanted) => super::claude_reply::read(client, &wanted).await,
        Action::WorktreePrepare {
            kind,
            workspace_id,
            machine,
            folder,
            directory,
            home,
        } => {
            super::worktree::prepare(
                client,
                &machine,
                &folder,
                &directory,
                home.as_deref(),
                kind,
                &workspace_id,
            )
            .await
        }
        Action::WorktreeAdd {
            machine,
            repo_root,
            path,
            branch,
        } => super::worktree::add(client, &machine, &repo_root, &path, &branch).await,
        Action::WorktreeRecheck {
            machine,
            repo_root,
            path,
            consent,
        } => super::worktree::check_remove(client, &machine, &repo_root, &path, &consent).await,
        Action::WorktreeRemove {
            machine,
            repo_root,
            path,
            force,
            consent,
        } => super::worktree::remove(client, &machine, &repo_root, &path, force, &consent).await,
        Action::RunPopup { params } => {
            // `terminal.run` outcome is never replayed: like Create, a
            // transport failure leaves an unknown number of children.
            let terminal = client
                .terminal_run(params)
                .await
                .map_err(|e| format!("Popup failed: {e}; the request was not replayed"))?
                .terminal;
            Ok(Outcome::Ran(terminal.address, terminal.created_ms))
        }
        Action::EditScrollback {
            content,
            line,
            cwd,
            machine,
            env,
            size,
            display,
        } => {
            edit_scrollback_popup(
                client,
                scrollback_expiry,
                &content,
                line,
                cwd,
                machine,
                env,
                size,
                display,
            )
            .await
        }
        Action::PeekKeep {
            edit,
            terminal,
            created_ms,
            labels,
            order,
            promotion,
        } => {
            verify_incarnation(client, &terminal, created_ms, "Keep")
                .await
                .map_err(VerifyError::into_message)?;
            super::keep::run(client, (edit, terminal), labels, order, promotion).await
        }
        Action::PutImage {
            terminal,
            created_ms,
            name,
            bytes,
            pieces,
        } => {
            let capabilities = client.capabilities();
            let pieces_ok = pieces
                && capabilities.has_feature(hc_proto::hello::feature::PUT_CHUNKS)
                && capabilities.has_method("terminal.put_begin")
                && capabilities.has_method("terminal.put_chunk")
                && capabilities.has_method("terminal.put_finish");
            // Refuse before any call when neither path can run: a core
            // that offers neither the pieces nor `terminal.put` gets no
            // probe, exactly like the old static gate.
            if !pieces_ok && let Some(reason) = capabilities.explain_unavailable("terminal.put") {
                return Err(reason);
            }
            verify_incarnation(client, &terminal, created_ms, "Image paste")
                .await
                .map_err(VerifyError::into_message)?;
            let path = if pieces_ok {
                put_pieces(client, &terminal, &name, &bytes).await?
            } else {
                put_whole(client, &terminal, &name, &bytes).await?
            };
            Ok(Outcome::Put {
                terminal,
                created_ms,
                path,
            })
        }
        Action::Edit(_) | Action::Create(_) | Action::Close { .. } | Action::Forget { .. } => {
            unreachable!("dispatched in rpc::run")
        }
    }
}

/// Raw bytes per acknowledged piece. The core caps one piece at 1 MB; a
/// 64 KiB piece keeps each base64 line well inside that and lets typing
/// and credit cross between pieces on a slow SSH link.
pub(super) const PUT_CHUNK_BYTES: usize = 64 * 1024;

/// One `terminal.put`: the whole file in a single base64 parameter. Every
/// core that offers `terminal.put` takes it — older cores keep this path.
async fn put_whole(
    client: &Client,
    terminal: &str,
    name: &str,
    bytes: &[u8],
) -> Result<String, String> {
    let result = client
        .call(
            "terminal.put",
            Some(json!({
                "terminal": terminal,
                "name": name,
                "data": crate::selection::base64_encode(bytes),
            })),
        )
        .await
        .map_err(|e| e.to_string())?;
    result["path"]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| "terminal.put replied without a path".into())
}

/// `terminal.put_begin` → `terminal.put_chunk` (repeated, each acknowledged)
/// → `terminal.put_finish`; `terminal.put_abort` when a piece fails. Only
/// for a core advertising `put_chunks`, and only for a terminal on that
/// core (its `put_begin` rejects `machine/tN` addresses).
async fn put_pieces(
    client: &Client,
    terminal: &str,
    name: &str,
    bytes: &[u8],
) -> Result<String, String> {
    let transfer = transfer_handle();
    client
        .call(
            "terminal.put_begin",
            Some(json!({
                "terminal": terminal,
                "name": name,
                "bytes": bytes.len(),
                "transfer": transfer,
            })),
        )
        .await
        .map_err(|e| e.to_string())?;
    let mut sent = 0;
    while sent < bytes.len() {
        let end = (sent + PUT_CHUNK_BYTES).min(bytes.len());
        let reply = client
            .call(
                "terminal.put_chunk",
                Some(json!({
                    "transfer": transfer,
                    "offset": sent,
                    "data": crate::selection::base64_encode(&bytes[sent..end]),
                })),
            )
            .await;
        match reply {
            // Each piece is answered with the bytes the core holds now:
            // a different count means the transfer cannot continue.
            Ok(value) if value["bytes"].as_u64() == Some(end as u64) => sent = end,
            Ok(_) => {
                return Err(
                    put_abort(client, &transfer, "the core did not acknowledge the chunk").await,
                );
            }
            Err(e) => return Err(put_abort(client, &transfer, &e.to_string()).await),
        }
    }
    // A finish that fails is not retried: the core may already have the
    // file, so it carries the same warning the core's own client gives.
    match client
        .call("terminal.put_finish", Some(json!({ "transfer": transfer })))
        .await
    {
        Ok(result) => result["path"]
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| "terminal.put_finish replied without a path".into()),
        Err(e) => Err(format!("{e}; the upload may have landed")),
    }
}

/// Removes a transfer the core still holds and reports `reason`. The
/// abort's own failure never replaces the real error.
async fn put_abort(client: &Client, transfer: &str, reason: &str) -> String {
    let _ = client
        .call("terminal.put_abort", Some(json!({ "transfer": transfer })))
        .await;
    reason.to_owned()
}

/// A transfer handle: 32 hex digits, inside the core's 16–64 range.
/// `/dev/urandom` when it opens; the clock and process id otherwise, so
/// two transfers never share a handle even then.
fn transfer_handle() -> String {
    use std::io::Read;
    let mut bytes = [0u8; 16];
    if std::fs::File::open("/dev/urandom")
        .and_then(|mut file| file.read_exact(&mut bytes))
        .is_err()
    {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        bytes.copy_from_slice(&(nanos ^ (u128::from(std::process::id()) << 96)).to_be_bytes());
    }
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// A failed `terminal.send`. The core's `cancelled` kind (hc 0.1.21 and
/// later) means the caller went away or the core stopped before anything
/// was typed: a refusal, shown like any other failed action and never as a
/// success. hc-tui offers no automatic retry for a send — the message says
/// so, and the line can be sent again from the agent menu. A client-side
/// deadline is its own case: the request may still be held behind a
/// person's unsent draft, so the core can type it later.
pub(super) fn send_failure(error: hc_proto::client::CallError) -> String {
    use hc_proto::client::CallError;
    match error {
        error if error.is_kind(hc_proto::jsonrpc::error_kind::CANCELLED) => {
            "Send cancelled; nothing was typed. Send it again.".into()
        }
        CallError::Timeout => "Send timed out; the core may still type it.".into(),
        error => error.to_string(),
    }
}

pub(super) enum VerifyError {
    Call(CallError),
    Replaced(String),
}

impl VerifyError {
    fn into_message(self) -> String {
        match self {
            VerifyError::Call(e) => e.to_string(),
            VerifyError::Replaced(msg) => msg,
        }
    }
}

/// The incarnation check the reference performs for rename/close:
/// `terminal.get` must return the same `created_ms` the menu saw, so a
/// stale menu never acts on a replacement terminal.
pub(super) async fn verify_incarnation(
    client: &Client,
    terminal: &str,
    created_ms: u64,
    what: &str,
) -> Result<(), VerifyError> {
    let current = client
        .terminal_get(TerminalParams {
            terminal: terminal.into(),
            caller: None,
        })
        .await
        .map_err(VerifyError::Call)?;
    if current.created_ms != created_ms {
        return Err(VerifyError::Replaced(format!(
            "{what} target was replaced; reopen the menu"
        )));
    }
    Ok(())
}

/// Creates a private (`0700` dir, `0600` file) scrollback snapshot from stdin
/// (`machine.exec` `input`), sweeps stale unclaimed directories, creates the
/// `.unclaimed` ownership marker, and prints the file path.
///
/// Expiry of unclaimed snapshots is scheduled by the client (`ScrollbackExpiry`)
/// rather than a background subshell here because `herdr-core`'s `machine.exec`
/// kills its entire process group as soon as the script exits.
const SCROLLBACK_WRITE_SCRIPT: &str = r#"umask 077
tmp="${TMPDIR:-/tmp}"
find "${tmp%/}" -maxdepth 1 -type d -name 'hc-scrollback.*' -mmin +5 2>/dev/null | while IFS= read -r stale; do
  [ -f "$stale/.unclaimed" ] && rm -rf "$stale"
done
dir=$(mktemp -d "${tmp%/}/hc-scrollback.XXXXXX") || exit 1
: > "$dir/.unclaimed" || { rm -rf "$dir"; exit 1; }
file="$dir/scrollback.txt"
if ! cat > "$file"; then
  rm -rf "$dir"
  exit 1
fi
printf '%s\n' "$file""#;

/// Opens `$1` in `$VISUAL` / `$EDITOR` (or a terminal fallback) at optional
/// 1-based line `$2` while keeping the outer shell alive so `trap` always
/// removes the private temp directory on exit or early popup dismissal.
/// Immediately removes `$dir/.unclaimed` to claim remote-side ownership.
pub(super) const SCROLLBACK_EDITOR_SCRIPT: &str = r#"file="$1"; line="$2"; dir="${file%/*}"
cleanup() {
  case "$dir" in
    */hc-scrollback.*) rm -rf "$dir" ;;
  esac
}
trap cleanup EXIT HUP INT TERM
rm -f "$dir/.unclaimed"
ed="${VISUAL:-${EDITOR:-}}"
if [ -n "$ed" ]; then
  if [ -x "$ed" ] && [ ! -d "$ed" ]; then
    set -- "$ed"
  else
    set -f
    set -- $ed
    set +f
  fi
else
  set --
fi
if [ "$#" -eq 0 ]; then
  for cand in nvim vim vi nano less; do
    if command -v "$cand" >/dev/null 2>&1; then set -- "$cand"; break; fi
  done
fi
[ "$#" -gt 0 ] || { printf 'No editor found ($VISUAL/$EDITOR/nvim/vim/vi/nano/less)\n'; read -r _; exit 1; }
prog="$1"; shift
base="${prog##*/}"
if [ -n "$line" ]; then
  case "$base" in
    vi|vim|nvim|nano|emacs|emacsclient|kak|micro|joe) "$prog" "$@" "+$line" -- "$file" ;;
    hx|helix) "$prog" "$@" "$file:$line" ;;
    less) "$prog" "$@" "+${line}G" -- "$file" ;;
    code|code-insiders|codium|cursor|zed|subl) "$prog" "$@" --goto "$file:$line" ;;
    *) "$prog" "$@" "$file" ;;
  esac
else
  "$prog" "$@" "$file"
fi"#;

const SCROLLBACK_CLEANUP_SCRIPT: &str = r#"dir="${1%/*}"
case "$dir" in
  */hc-scrollback.*) if [ -f "$dir/.unclaimed" ]; then rm -rf "$dir"; fi ;;
esac"#;

/// Positively identifies `terminal.run` errors that guarantee the core did NOT
/// start an editor terminal (either rejected locally before transmission or
/// explicitly refused pre-spawn with a known refusal JSON-RPC error). Routed
/// relay errors (`unavailable`, `"lost the line"`, `timeout`, `internal`,
/// `cancelled`, unknown `-32000` replies) and `Shape`/`Timeout`/`Closed`/
/// `Protocol` are treated as ambiguous so eager cleanup never deletes a
/// snapshot whose editor may already be opening; client-side deferred expiry
/// cleans up unclaimed directories after the TTL instead.
fn is_definitive_run_refusal(err: &hc_proto::client::CallError) -> bool {
    match err {
        hc_proto::client::CallError::Unsupported { .. }
        | hc_proto::client::CallError::TooLarge { .. }
        | hc_proto::client::CallError::Full => true,
        hc_proto::client::CallError::Rpc(rpc) => {
            if rpc.message.starts_with("lost the line") {
                return false;
            }
            if matches!(rpc.code, -32602..=-32600) {
                return true;
            }
            matches!(
                rpc.kind(),
                Some(
                    "invalid_params"
                        | "method_not_found"
                        | "denied"
                        | "permission_denied"
                        | "not_found"
                        | "conflict"
                        | "unsupported"
                        | "too_large"
                        | "limit"
                        | "bad_request"
                        | "failed_precondition"
                        | "needs_login"
                        | "needs_update"
                        | "spawn_failed"
                )
            )
        }
        _ => false,
    }
}

struct UnclaimedSnapshotGuard {
    expiry: ScrollbackExpiry,
    pending: Option<(String, Option<String>)>,
}

impl UnclaimedSnapshotGuard {
    fn arm(expiry: &ScrollbackExpiry, path: String, machine: Option<String>) -> Self {
        Self {
            expiry: expiry.clone(),
            pending: Some((path, machine)),
        }
    }

    fn disarm(&mut self) {
        self.pending = None;
    }
}

impl Drop for UnclaimedSnapshotGuard {
    fn drop(&mut self) {
        if let Some((path, machine)) = self.pending.take() {
            self.expiry.schedule(path, machine);
        }
    }
}

const SCROLLBACK_EXEC_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(15);
const SCROLLBACK_RUN_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(15);
const SCROLLBACK_CLEANUP_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

#[allow(clippy::too_many_arguments)]
async fn edit_scrollback_popup(
    client: &Client,
    scrollback_expiry: &ScrollbackExpiry,
    content: &[u8],
    line: Option<u32>,
    cwd: Option<String>,
    machine: Option<String>,
    env: BTreeMap<String, String>,
    size: Option<hc_proto::terminal::InitialSize>,
    display: Option<hc_proto::terminal::Display>,
) -> Result<Outcome, String> {
    let write_params = json!({
        "argv": ["sh", "-c", SCROLLBACK_WRITE_SCRIPT],
        "on": machine,
        "input": crate::selection::base64_encode(content),
        "timeout": SCROLLBACK_EXEC_TIMEOUT.as_secs_f64(),
    });
    let exec_result = client
        .call_timeout("machine.exec", Some(write_params), SCROLLBACK_EXEC_TIMEOUT)
        .await
        .map_err(|e| format!("Scrollback snapshot failed: {e}"))?;
    if exec_result["timed_out"].as_bool().unwrap_or(false) {
        return Err("Scrollback snapshot timed out".into());
    }
    let code = exec_result["code"].as_i64().unwrap_or(-1);
    let stdout = exec_result["stdout"]
        .as_str()
        .and_then(crate::selection::base64_decode)
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned());
    let stderr = exec_result["stderr"]
        .as_str()
        .and_then(crate::selection::base64_decode)
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
        .unwrap_or_default();
    if code != 0 {
        let detail = stderr.trim();
        return Err(if detail.is_empty() {
            format!("Scrollback snapshot failed (exit {code})")
        } else {
            format!("Scrollback snapshot failed: {detail}")
        });
    }
    let path = stdout
        .as_deref()
        .and_then(|s| s.lines().next())
        .map(str::trim)
        .filter(|p| p.contains("/hc-scrollback.") && p.ends_with("/scrollback.txt"))
        .map(str::to_owned)
        .ok_or_else(|| "Scrollback snapshot returned an invalid temporary path".to_owned())?;

    // Arm deferred client-side expiry immediately so even an outer timeout or
    // cancellation during `terminal.run` schedules bounded cleanup of an
    // unclaimed snapshot.
    let mut snapshot_guard =
        UnclaimedSnapshotGuard::arm(scrollback_expiry, path.clone(), machine.clone());

    let params = hc_proto::terminal::RunParams {
        argv: vec![
            "sh".into(),
            "-c".into(),
            SCROLLBACK_EDITOR_SCRIPT.into(),
            "sh".into(),
            path.clone(),
            line.map(|n| n.to_string()).unwrap_or_default(),
        ],
        cwd,
        on: machine.clone(),
        rm: true,
        keep: false,
        no_notify: true,
        no_parent: true,
        env,
        labels: BTreeMap::from([(crate::app::popup::POPUP_LABEL.into(), "1".into())]),
        size,
        display,
        ..Default::default()
    };

    match tokio::time::timeout(SCROLLBACK_RUN_TIMEOUT, client.terminal_run(params)).await {
        Ok(Ok(ran)) => {
            snapshot_guard.disarm();
            Ok(Outcome::Ran(ran.terminal.address, ran.terminal.created_ms))
        }
        Ok(Err(err)) => {
            // Only remove immediately when `terminal.run` failed definitively
            // before spawning an editor popup. Ambiguous failures keep
            // `snapshot_guard` armed so client-side deferred expiry cleans up
            // the directory after TTL if no editor claimed `.unclaimed`.
            if is_definitive_run_refusal(&err) {
                snapshot_guard.disarm();
                let _ = cleanup_scrollback_file(client, path, machine).await;
            }
            Err(format!(
                "Scrollback editor popup failed: {err}; the request was not replayed"
            ))
        }
        Err(_) => Err(
            "Scrollback editor popup timed out; the editor may still open. The request was not replayed."
                .into(),
        ),
    }
}

async fn cleanup_scrollback_file(client: &Client, path: String, machine: Option<String>) -> bool {
    let cleanup_params = json!({
        "argv": ["sh", "-c", SCROLLBACK_CLEANUP_SCRIPT, "sh", path],
        "on": machine,
        "timeout": SCROLLBACK_CLEANUP_TIMEOUT.as_secs_f64(),
    });
    matches!(
        client
            .call_timeout(
                "machine.exec",
                Some(cleanup_params),
                SCROLLBACK_CLEANUP_TIMEOUT,
            )
            .await,
        Ok(ref res) if !res["timed_out"].as_bool().unwrap_or(false) && res["code"].as_i64() == Some(0)
    )
}

/// Executes client-owned deferred cleanup for an unclaimed scrollback snapshot,
/// retrying briefly if the RPC link is transiently offline.
pub(super) async fn cleanup_unclaimed_scrollback_with_retry(
    open: &hc_proto::watch::OpenRpc,
    path: String,
    machine: Option<String>,
) {
    let retry_delays = [
        std::time::Duration::from_secs(2),
        std::time::Duration::from_secs(5),
    ];
    for attempt in 0..=retry_delays.len() {
        if let Ok(client) = open().await
            && cleanup_scrollback_file(&client, path.clone(), machine.clone()).await
        {
            return;
        }
        if let Some(delay) = retry_delays.get(attempt) {
            tokio::time::sleep(*delay).await;
        }
    }
}

#[cfg(test)]
mod scrollback_script_tests {
    use super::{
        SCROLLBACK_CLEANUP_SCRIPT, SCROLLBACK_EDITOR_SCRIPT, SCROLLBACK_WRITE_SCRIPT,
        is_definitive_run_refusal,
    };
    use std::io::Write;
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    #[test]
    fn scrollback_editor_script_disables_globbing_and_supports_spaced_editor_paths() {
        let dir = crate::test_support::TestDir::new("hctui-sb-ed");
        let work = dir.join("work");
        let sb_dir = dir.join("hc-scrollback.abc123");
        std::fs::create_dir_all(&work).unwrap();
        std::fs::create_dir_all(&sb_dir).unwrap();
        // Matching filename that unquoted `$ed` would expand if `set -f` were missing.
        std::fs::write(work.join("match.o"), b"glob-trap").unwrap();
        let sb_file = sb_dir.join("scrollback.txt");
        std::fs::write(&sb_file, b"hello scrollback\n").unwrap();

        let out = Command::new("sh")
            .args([
                "-c",
                SCROLLBACK_EDITOR_SCRIPT,
                "sh",
                sb_file.to_str().unwrap(),
                "",
            ])
            .current_dir(&work)
            .env("VISUAL", "")
            .env("EDITOR", "printf [%s] *.o")
            .output()
            .expect("run SCROLLBACK_EDITOR_SCRIPT");
        assert!(out.status.success(), "{out:?}");
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert_eq!(
            stdout,
            format!("[*.o][{}]", sb_file.to_str().unwrap()),
            "glob metacharacters in $EDITOR must not expand"
        );
        assert!(
            !sb_dir.exists(),
            "trap cleanup must remove the hc-scrollback temp directory on exit"
        );

        // Executable path containing spaces must run intact.
        let spaced_dir = dir.join("my editor");
        let sb_dir2 = dir.join("hc-scrollback.def456");
        std::fs::create_dir_all(&spaced_dir).unwrap();
        std::fs::create_dir_all(&sb_dir2).unwrap();
        let sb_file2 = sb_dir2.join("scrollback.txt");
        std::fs::write(&sb_file2, b"second\n").unwrap();
        let ed_bin = spaced_dir.join("fake-ed");
        std::fs::write(&ed_bin, "#!/bin/sh\nprintf 'SPACED:%s' \"$1\"\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&ed_bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let out2 = Command::new("sh")
            .args([
                "-c",
                SCROLLBACK_EDITOR_SCRIPT,
                "sh",
                sb_file2.to_str().unwrap(),
                "",
            ])
            .env("VISUAL", ed_bin.to_str().unwrap())
            .env("EDITOR", "")
            .output()
            .expect("run SCROLLBACK_EDITOR_SCRIPT with spaced path");
        assert!(out2.status.success(), "{out2:?}");
        assert_eq!(
            String::from_utf8_lossy(&out2.stdout),
            format!("SPACED:{}", sb_file2.to_str().unwrap())
        );
        assert!(!sb_dir2.exists());
    }

    #[test]
    fn scrollback_cleanup_script_removes_unclaimed_and_spares_claimed_dir() {
        let dir = crate::test_support::TestDir::new("hctui-sb-ttl");

        // 1. Write script creates `scrollback.txt` + `.unclaimed` cleanly without
        //    spawning any background reaper subshell.
        let started = Instant::now();
        let mut child = Command::new("sh")
            .args(["-c", SCROLLBACK_WRITE_SCRIPT])
            .env("TMPDIR", dir.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn write script");
        child
            .stdin
            .take()
            .unwrap()
            .write_all(b"unclaimed scrollback\n")
            .unwrap();
        let out = child.wait_with_output().expect("wait write script");
        assert!(out.status.success(), "{out:?}");
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "write script must return promptly"
        );
        let unclaimed_file = std::path::PathBuf::from(String::from_utf8_lossy(&out.stdout).trim());
        let unclaimed_dir = unclaimed_file.parent().unwrap().to_path_buf();
        assert!(unclaimed_file.exists());
        assert!(unclaimed_dir.join(".unclaimed").exists());

        // Cleanup script removes an unclaimed snapshot directory.
        let cleanup_unclaimed = Command::new("sh")
            .args([
                "-c",
                SCROLLBACK_CLEANUP_SCRIPT,
                "sh",
                unclaimed_file.to_str().unwrap(),
            ])
            .output()
            .expect("run cleanup script on unclaimed dir");
        assert!(cleanup_unclaimed.status.success());
        assert!(
            !unclaimed_dir.exists(),
            "cleanup script must remove an unclaimed snapshot directory"
        );

        // 2. Claimed snapshot (`.unclaimed` removed by editor handoff) survives
        //    a raced cleanup script invocation.
        let mut child2 = Command::new("sh")
            .args(["-c", SCROLLBACK_WRITE_SCRIPT])
            .env("TMPDIR", dir.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn second write script");
        child2
            .stdin
            .take()
            .unwrap()
            .write_all(b"claimed scrollback\n")
            .unwrap();
        let out2 = child2.wait_with_output().expect("wait second write script");
        assert!(out2.status.success(), "{out2:?}");
        let claimed_file = std::path::PathBuf::from(String::from_utf8_lossy(&out2.stdout).trim());
        let claimed_dir = claimed_file.parent().unwrap().to_path_buf();
        std::fs::remove_file(claimed_dir.join(".unclaimed")).unwrap();

        let cleanup_out = Command::new("sh")
            .args([
                "-c",
                SCROLLBACK_CLEANUP_SCRIPT,
                "sh",
                claimed_file.to_str().unwrap(),
            ])
            .output()
            .expect("run cleanup script");
        assert!(cleanup_out.status.success());
        assert!(
            claimed_file.exists(),
            "cleanup script must not delete a snapshot already claimed by the editor"
        );
    }

    #[test]
    fn definitive_run_refusal_treats_shape_relay_and_transport_errors_as_ambiguous() {
        use hc_proto::client::CallError;
        use hc_proto::jsonrpc::RpcError;

        assert!(is_definitive_run_refusal(&CallError::Rpc(RpcError::new(
            -32000,
            "permission_denied",
            "refused",
            "",
        ))));
        assert!(is_definitive_run_refusal(&CallError::Rpc(RpcError::new(
            -32000,
            "invalid_params",
            "bad argv",
            "",
        ))));
        assert!(is_definitive_run_refusal(&CallError::Rpc(RpcError {
            code: -32602,
            message: "invalid params".into(),
            data: None,
        })));
        assert!(is_definitive_run_refusal(&CallError::Unsupported {
            method: "terminal.run".into(),
            reason: "missing".into(),
        }));
        assert!(is_definitive_run_refusal(&CallError::TooLarge { size: 10 }));
        assert!(is_definitive_run_refusal(&CallError::Full));

        // Routed relay failures, timeouts, internal errors, and unknown -32000
        // RPC errors are ambiguous: the remote may still have spawned the editor.
        assert!(!is_definitive_run_refusal(&CallError::Rpc(RpcError::new(
            -32000,
            "unavailable",
            "lost the line to host-a",
            "",
        ))));
        assert!(!is_definitive_run_refusal(&CallError::Rpc(RpcError::new(
            -32000,
            "internal",
            "forward timed out",
            "",
        ))));
        assert!(!is_definitive_run_refusal(&CallError::Rpc(RpcError {
            code: -32000,
            message: "unknown runtime error".into(),
            data: None,
        })));

        let shape_err = serde_json::from_str::<u32>("not-a-number").unwrap_err();
        assert!(
            !is_definitive_run_refusal(&CallError::Shape(shape_err)),
            "CallError::Shape may occur after a successful remote terminal.run"
        );
        assert!(!is_definitive_run_refusal(&CallError::Timeout));
        assert!(!is_definitive_run_refusal(&CallError::Closed));
        assert!(!is_definitive_run_refusal(&CallError::Protocol(
            "bad frame".into()
        )));
    }
}
