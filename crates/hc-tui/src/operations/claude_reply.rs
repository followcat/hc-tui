//! Reads Claude Code's own transcript for one running Claude.
//!
//! Intent: fetch Claude's recent replies from the machine it runs on.
//! Constraints: one read-only `machine.exec`. `~/.claude/sessions/<pid>.json`
//! names the session, as for the Waiting status, and the session names its
//! transcript, so another session is never read.
//! Boundary conditions: a machine without `sh`, an older Claude without
//! session files or a cut answer is an error to show, never a wrong text.

use std::time::Duration;

use hc_proto::client::Client;
use serde_json::json;

use super::Outcome;
use crate::claude_reply::{Part, Spot, pick};
use crate::selection::base64_decode;

/// The transcript is on the machine's disk; a slow link needs the rest.
const READ: Duration = Duration::from_secs(12);

/// `$1` is the pid. Only lines with Claude's own text cross the link: the
/// newest 300 of the last 5000 lines.
const SCRIPT: &str = r#"file="$HOME/.claude/sessions/$1.json"
id=$(sed -n 's/.*"sessionId" *: *"\([0-9A-Za-z-]*\)".*/\1/p' "$file" 2>/dev/null | head -n 1)
[ -n "$id" ] || exit 3
for log in "$HOME"/.claude/projects/*/"$id".jsonl; do
  [ -f "$log" ] || continue
  tail -n 5000 "$log" | grep '"type":"assistant"' | grep '"type":"text"' | tail -n 300
  exit 0
done
exit 4"#;

/// Which Claude, and what of it to copy.
///
/// Intent: everything the read needs, fixed at the click.
/// Constraints: `pid` belongs to `machine`, `None` being the core's own.
/// Boundary conditions: a pid that ended since reads as "no session".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClaudeReply {
    pub(crate) machine: Option<String>,
    pub(crate) pid: i32,
    pub(crate) spot: Spot,
    pub(crate) part: Part,
}

/// Intent: run the read and pick the text under the pointer.
/// Constraints: never logs or shows the transcript.
/// Boundary conditions: no match is `Outcome::ClaudeReply(None)`.
pub(super) async fn read(client: &Client, wanted: &ClaudeReply) -> Result<Outcome, String> {
    let pid = wanted.pid.to_string();
    let argv = ["sh", "-c", SCRIPT, "sh", pid.as_str()];
    let params = json!({"argv": argv, "on": wanted.machine, "timeout": READ.as_secs_f64()});
    let ran = client
        .call_timeout("machine.exec", Some(params), READ)
        .await
        .map_err(|error| error.to_string())?;
    if ran["timed_out"] == true || ran["truncated"] == true {
        return Err("Claude's transcript took too long to read".into());
    }
    match ran["code"].as_i64() {
        Some(0) => {}
        Some(3) => return Err("Found no Claude session for this pane".into()),
        Some(4) => return Err("Found no transcript for this Claude session".into()),
        _ => return Err("Could not read Claude's transcript on this machine".into()),
    }
    let transcript = ran["stdout"]
        .as_str()
        .and_then(base64_decode)
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .ok_or("Claude's transcript was unreadable")?;
    let text = pick(&transcript, &wanted.spot, wanted.part);
    Ok(Outcome::ClaudeReply(text))
}
