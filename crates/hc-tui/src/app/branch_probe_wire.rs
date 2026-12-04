//! The workspace branch probe's one wire call: `machine.exec` of the
//! read-only `git rev-parse`, on the terminal's machine (`on` unset for
//! the connected core's own). The result is classified, never kept: an
//! answer, a refusal that turns this machine's probe off, or a failure
//! that may pass. Nothing from it is logged or shown.

use super::waiting_wire::{OP, base64_decode};
use crate::workspace_branch::{self, Answer};
use hc_proto::client::{CallError, Client};
use hc_proto::jsonrpc::error_kind;
use serde_json::json;

/// How one exec ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Ran {
    /// Git ran and answered (a branch, detached, not a repo, failed).
    Answered(Answer),
    /// The core refused exec on this machine, or does not offer it: stop
    /// asking this machine for the connection's life.
    Refused,
    /// A timeout, a dropped connection or a machine that is down now:
    /// blank, asked again later.
    Failed,
}

/// The text of a base64 `ExecResult` stream, lossy: only line shape and
/// git's "not a git repository" are read from it.
fn text(value: &serde_json::Value) -> String {
    value
        .as_str()
        .and_then(base64_decode)
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
        .unwrap_or_default()
}

/// Runs the probe for `cwd` on `machine` and classifies the outcome.
pub(super) async fn rev_parse(conn: &Client, machine: &Option<String>, cwd: &str) -> Ran {
    let params = json!({
        "argv": workspace_branch::argv(cwd),
        "on": machine,
        "timeout": OP.as_secs_f64(),
    });
    match conn.call_timeout("machine.exec", Some(params), OP).await {
        Ok(result) => Ran::Answered(workspace_branch::parse(
            result["code"].as_i64().unwrap_or(-1),
            result["timed_out"].as_bool().unwrap_or(false),
            &text(&result["stdout"]),
            &text(&result["stderr"]),
        )),
        Err(CallError::Unsupported { .. }) => Ran::Refused,
        Err(CallError::Rpc(error))
            if !error.is_kind(error_kind::UNAVAILABLE) && !error.is_kind(error_kind::CANCELLED) =>
        {
            Ran::Refused
        }
        Err(_) => Ran::Failed,
    }
}
