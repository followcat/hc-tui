//! SSH-tunneled Docker exec endpoint resolution and validation
//! (`ssh+docker://[ssh_user@]ssh_host[:port]/[container_user@]<container>`).

use super::control_tag;
use super::docker::{is_valid_container, is_valid_user, is_valid_user_seg};
use super::{shell_quote, ssh_base_argv};
use crate::jsonrpc::RpcError;
use std::ffi::OsString;
use std::fmt::Write as _;
use std::net::{Ipv4Addr, Ipv6Addr};
use std::path::Path;
use std::sync::{Arc, Mutex};
use tokio::sync::watch;

/// Observed core-identity mismatch after an `ssh+docker://` endpoint pinned
/// its first valid `hello.core.id`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoreDrift {
    /// The pinned `hello.core.id` from the first valid handshake.
    pub expected: String,
    /// The differing `hello.core.id` observed on a later handshake.
    pub actual: String,
}

/// Failure returned by [`CorePin::verify`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CorePinError {
    /// The peer returned an empty or whitespace-only `hello.core.id`.
    EmptyId,
    /// The peer returned a `hello.core.id` differing from the pinned value.
    Mismatch { expected: String, actual: String },
}

#[derive(Debug, Default)]
struct CorePinState {
    pinned: Option<String>,
    drifted: Option<CoreDrift>,
}

struct CorePinInner {
    state: Mutex<CorePinState>,
    drift_tx: watch::Sender<Option<CoreDrift>>,
}

/// Shared in-negotiation `hello.core.id` pin for an `ssh+docker://` endpoint.
///
/// The first valid non-empty `core.id` wins atomically under a single mutex.
/// Any later handshake presenting a differing `core.id` latches the first
/// [`CoreDrift`] terminally — every subsequent [`verify`](Self::verify) or
/// [`check_drifted`](Self::check_drifted) call (including for the original
/// pinned ID) fails closed with that first latched drift — and notifies
/// subscribers on a watch channel strictly *after* releasing the internal
/// mutex.
#[derive(Clone)]
pub struct CorePin(Arc<CorePinInner>);

impl std::fmt::Debug for CorePin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let state = self.lock_state();
        f.debug_struct("CorePin")
            .field("pinned", &state.pinned)
            .field("drifted", &state.drifted)
            .finish()
    }
}

impl Default for CorePin {
    fn default() -> Self {
        Self::new()
    }
}

impl CorePin {
    /// Creates a fresh unpinned [`CorePin`].
    pub fn new() -> Self {
        let (drift_tx, _) = watch::channel(None);
        Self(Arc::new(CorePinInner {
            state: Mutex::new(CorePinState::default()),
            drift_tx,
        }))
    }

    fn lock_state(&self) -> std::sync::MutexGuard<'_, CorePinState> {
        self.0.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Fails closed with the first latched [`CoreDrift`] if drift has occurred.
    pub fn check_drifted(&self) -> Result<(), CorePinError> {
        if let Some(drift) = self.drifted() {
            return Err(CorePinError::Mismatch {
                expected: drift.expected,
                actual: drift.actual,
            });
        }
        Ok(())
    }

    /// Validates `core_id` against the pinned identity, atomically pinning on
    /// the first valid non-empty ID and terminally latching [`CoreDrift`] on
    /// mismatch. Once drift is latched, every subsequent call (including with
    /// the originally pinned `core_id`) fails closed with the first latched
    /// drift.
    ///
    /// Callers MUST NOT hold a `watch::Ref` borrowed from
    /// [`subscribe_drift`](Self::subscribe_drift) across a drift-triggering
    /// `verify` call on the same thread (clone and drop the borrow first, or
    /// inspect [`drifted`](Self::drifted), which reads the pin mutex directly).
    pub fn verify(&self, core_id: &str) -> Result<(), CorePinError> {
        let newly_latched = {
            let mut state = self.lock_state();
            if let Some(drift) = &state.drifted {
                return Err(CorePinError::Mismatch {
                    expected: drift.expected.clone(),
                    actual: drift.actual.clone(),
                });
            }
            if core_id.trim().is_empty() {
                return Err(CorePinError::EmptyId);
            }
            match &state.pinned {
                None => {
                    state.pinned = Some(core_id.to_owned());
                    return Ok(());
                }
                Some(expected) if expected == core_id => return Ok(()),
                Some(expected) => {
                    let drift = CoreDrift {
                        expected: expected.clone(),
                        actual: core_id.to_owned(),
                    };
                    state.drifted = Some(drift.clone());
                    drift
                }
            }
        };
        // Publish strictly after releasing `state` so holding a `watch::Ref`
        // on another thread can never AB-BA deadlock against `drifted()` /
        // `check_drifted()` / `verify()`.
        self.0.drift_tx.send_replace(Some(newly_latched.clone()));
        Err(CorePinError::Mismatch {
            expected: newly_latched.expected,
            actual: newly_latched.actual,
        })
    }

    /// The pinned `hello.core.id`, once a valid handshake has completed.
    pub fn pinned(&self) -> Option<String> {
        self.lock_state().pinned.clone()
    }

    /// The first latched [`CoreDrift`], if a mismatch has occurred.
    pub fn drifted(&self) -> Option<CoreDrift> {
        self.lock_state().drifted.clone()
    }

    /// Subscribes to drift notifications. If drift was already latched before
    /// subscribing, the returned receiver immediately observes `Some(CoreDrift)`.
    ///
    /// Callers MUST NOT hold a `watch::Ref` from `borrow()` across a
    /// drift-triggering [`verify`](Self::verify) on the same thread; clone and
    /// immediately drop the borrow, or call [`drifted`](Self::drifted).
    pub fn subscribe_drift(&self) -> watch::Receiver<Option<CoreDrift>> {
        self.0.drift_tx.subscribe()
    }
}

/// A remote core reached by running `docker exec -i` over `ssh`:
/// `ssh+docker://[ssh_user@]ssh_host[:port]/[container_user@]<container>`.
#[derive(Debug, Clone)]
pub struct SshDocker {
    /// Optional SSH login user (`[A-Za-z0-9_][A-Za-z0-9_.-]*`).
    pub ssh_user: Option<String>,
    /// Validated SSH host alias, hostname, IPv4, or canonical IPv6 literal
    /// (stored without enclosing brackets).
    pub ssh_host: String,
    /// Optional SSH port (`1..=65535`).
    pub ssh_port: Option<u16>,
    /// Docker container name or ID (`[a-zA-Z0-9][a-zA-Z0-9_.-]*`).
    pub container: String,
    /// Optional container `-u <user>` (`<name-or-uid>[:<group-or-gid>]`).
    pub container_user: Option<String>,
    /// The session to reach inside the container.
    pub session: String,
    /// Shared core identity pin across all streams for this endpoint.
    core_pin: CorePin,
}

impl PartialEq for SshDocker {
    fn eq(&self, other: &Self) -> bool {
        self.ssh_user == other.ssh_user
            && self.ssh_host == other.ssh_host
            && self.ssh_port == other.ssh_port
            && self.container == other.container
            && self.container_user == other.container_user
            && self.session == other.session
    }
}

fn bad_ssh_docker_target(target: &str) -> RpcError {
    RpcError::new(
        -32000,
        "usage",
        format!("bad ssh+docker target {target:?}"),
        "ssh+docker://[ssh_user@]ssh_host[:port]/[container_user@]<container>",
    )
}

fn is_valid_ssh_host(s: &str) -> bool {
    let mut bytes = s.bytes();
    let Some(first) = bytes.next() else {
        return false;
    };
    if !first.is_ascii_alphanumeric()
        || !bytes.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    {
        return false;
    }
    if s.contains('.') && s.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
        return s.parse::<Ipv4Addr>().is_ok();
    }
    true
}

fn parse_port(s: &str) -> Option<u16> {
    let bytes = s.as_bytes();
    if bytes.is_empty() || bytes[0] == b'0' || !bytes.iter().all(u8::is_ascii_digit) {
        return None;
    }
    let port = s.parse::<u16>().ok()?;
    (port >= 1).then_some(port)
}

fn parse_ssh_authority(
    ssh_part: &str,
    full_target: &str,
) -> Result<(Option<String>, String, Option<u16>), RpcError> {
    let (ssh_user, host_port) = match ssh_part.split_once('@') {
        Some((user, rest)) => {
            if rest.contains('@') || !is_valid_user_seg(user) {
                return Err(bad_ssh_docker_target(full_target));
            }
            (Some(user.to_owned()), rest)
        }
        None => (None, ssh_part),
    };

    if let Some(after_open) = host_port.strip_prefix('[') {
        let Some((addr_str, after_close)) = after_open.split_once(']') else {
            return Err(bad_ssh_docker_target(full_target));
        };
        if addr_str.is_empty()
            || addr_str.contains('[')
            || addr_str.contains(']')
            || addr_str.contains('%')
        {
            return Err(bad_ssh_docker_target(full_target));
        }
        let ip: Ipv6Addr = addr_str
            .parse()
            .map_err(|_| bad_ssh_docker_target(full_target))?;
        let ssh_port = if after_close.is_empty() {
            None
        } else if let Some(port_str) = after_close.strip_prefix(':') {
            Some(parse_port(port_str).ok_or_else(|| bad_ssh_docker_target(full_target))?)
        } else {
            return Err(bad_ssh_docker_target(full_target));
        };
        return Ok((ssh_user, ip.to_string(), ssh_port));
    }

    if host_port.contains('[') || host_port.contains(']') {
        return Err(bad_ssh_docker_target(full_target));
    }

    let (ssh_host, ssh_port) = match host_port.split_once(':') {
        Some((host, port_str)) => {
            if port_str.contains(':') || !is_valid_ssh_host(host) {
                return Err(bad_ssh_docker_target(full_target));
            }
            let port = parse_port(port_str).ok_or_else(|| bad_ssh_docker_target(full_target))?;
            (host.to_owned(), Some(port))
        }
        None => {
            if !is_valid_ssh_host(host_port) {
                return Err(bad_ssh_docker_target(full_target));
            }
            (host_port.to_owned(), None)
        }
    };

    Ok((ssh_user, ssh_host, ssh_port))
}

/// Parses and validates an
/// `ssh+docker://[ssh_user@]ssh_host[:port]/[container_user@]<container>`
/// target for `session`.
pub fn ssh_docker(target: &str, session: &str) -> Result<SshDocker, RpcError> {
    let Some(rest) = target.strip_prefix("ssh+docker://") else {
        return Err(bad_ssh_docker_target(target));
    };
    if rest.is_empty()
        || rest
            .chars()
            .any(|c| matches!(c, '%' | '?' | '#') || c.is_whitespace() || c.is_control())
    {
        return Err(bad_ssh_docker_target(target));
    }
    let Some((ssh_part, docker_part)) = rest.split_once('/') else {
        return Err(bad_ssh_docker_target(target));
    };
    if ssh_part.is_empty() || docker_part.is_empty() || docker_part.contains('/') {
        return Err(bad_ssh_docker_target(target));
    }

    let (ssh_user, ssh_host, ssh_port) = parse_ssh_authority(ssh_part, target)?;
    let (container_user, container) = match docker_part.split_once('@') {
        Some((user, container)) => {
            if !is_valid_user(user) || !is_valid_container(container) {
                return Err(bad_ssh_docker_target(target));
            }
            (Some(user.to_owned()), container.to_owned())
        }
        None => {
            if !is_valid_container(docker_part) {
                return Err(bad_ssh_docker_target(target));
            }
            (None, docker_part.to_owned())
        }
    };

    Ok(SshDocker {
        ssh_user,
        ssh_host,
        ssh_port,
        container,
        container_user,
        session: session.into(),
        core_pin: CorePin::new(),
    })
}

impl SshDocker {
    /// Returns the shared [`CorePin`] attached to this endpoint.
    pub fn core_pin(&self) -> &CorePin {
        &self.core_pin
    }

    fn write_authority(&self, out: &mut String) {
        if let Some(user) = &self.ssh_user {
            out.push_str(user);
            out.push('@');
        }
        if self.ssh_host.contains(':') {
            out.push('[');
            out.push_str(&self.ssh_host);
            out.push(']');
        } else {
            out.push_str(&self.ssh_host);
        }
        if let Some(port) = self.ssh_port {
            let _ = write!(out, ":{port}");
        }
    }

    /// Canonical target string
    /// `"ssh+docker://[ssh_user@]<host_display>[:port]/[container_user@]<container>"`,
    /// used for client preference isolation and `{machine}` expansion.
    pub fn display_target(&self) -> String {
        let mut out = String::from("ssh+docker://");
        self.write_authority(&mut out);
        out.push('/');
        if let Some(user) = &self.container_user {
            out.push_str(user);
            out.push('@');
        }
        out.push_str(&self.container);
        out
    }

    /// Short target label for transport exit diagnostics:
    /// `[ssh_user@]<host_display>[:port]/<container>`.
    pub fn exit_target(&self) -> String {
        let mut out = String::new();
        self.write_authority(&mut out);
        out.push('/');
        out.push_str(&self.container);
        out
    }

    /// The single-layer remote command string ssh passes to the remote
    /// POSIX-compatible login shell:
    /// `docker exec -i [-u <container_user>] <container> hc connect '--session=<session>'`.
    pub fn line(&self) -> String {
        let session_flag = shell_quote(&format!("--session={}", self.session));
        match &self.container_user {
            Some(user) => format!(
                "docker exec -i -u {user} {} hc connect {session_flag}",
                self.container
            ),
            None => format!(
                "docker exec -i {} hc connect {session_flag}",
                self.container
            ),
        }
    }

    /// The 16-byte `ControlPath` filename prefix `sd<13-base32>-` derived from
    /// the canonical SSH authority (`[ssh_user@]<ssh_host>[:port]`).
    fn control_path_prefix(&self) -> String {
        let mut authority = String::new();
        self.write_authority(&mut authority);
        control_tag::ssh_docker_prefix(&authority)
    }

    /// The `ssh` argument vector after the program name. Shares non-interactive
    /// hardening and opportunistic Unix `ControlMaster=auto` options with
    /// [`super::Remote::argv`] (using an authority-namespaced `ControlPath`
    /// prefix), appends `-p <port>` when set, passes the unbracketed SSH
    /// destination (`[ssh_user@]<ssh_host>`), and finishes with [`Self::line`].
    pub fn argv(&self, control_dir: Option<&Path>) -> Vec<OsString> {
        let prefix = self.control_path_prefix();
        let mut argv = ssh_base_argv(control_dir, Some(&prefix));
        if let Some(port) = self.ssh_port {
            argv.push("-p".into());
            argv.push(port.to_string().into());
        }
        let dest = match &self.ssh_user {
            Some(user) => format!("{user}@{}", self.ssh_host),
            None => self.ssh_host.clone(),
        };
        argv.push(dest.into());
        argv.push(self.line().into());
        argv
    }
}
