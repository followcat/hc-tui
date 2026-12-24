//! Isolated opt-in (`#[ignore]`) integration tests for `ssh+docker://` against
//! ephemeral scratch `sshd` servers on `127.0.0.1` with temporary keys and a
//! stub `docker` invoking a scratch fake core. Never touches real user SSH
//! config, real `$XDG_RUNTIME_DIR`, or real `hc` sessions.
//!
//! Run with:
//! `cargo test -p hc-proto --test sshd_ssh_docker -- --ignored --nocapture`
#![cfg(unix)]

#[path = "../common/tmp.rs"]
pub(crate) mod tmp;

mod aliases_and_bounds;
mod end_to_end;
mod env;
