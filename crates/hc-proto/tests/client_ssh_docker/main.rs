//! End-to-end `hc-proto` client, shared RPC, `Subscription`, `Watcher`,
//! dedicated `Attach`, and shared `AttachConn` tests over `Endpoint::SshDocker`,
//! verifying in-negotiation `hello.core.id` pinning and fail-closed behavior.
#![cfg(unix)]

#[path = "../common/mod.rs"]
pub(crate) mod common;

mod fixtures;
mod pin_handshake;
mod pin_races;
mod watcher_drift;
