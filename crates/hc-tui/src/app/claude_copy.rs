//! "Copy code block" and "Copy Claude reply" in the pane menu (hc-tui only).
//!
//! Intent: turn a right-click in a Claude Code pane into an exact copy.
//! Constraints: reads the painted rows; the transcript read runs in the
//! action store, off the event loop.
//! Boundary conditions: other programs' panes never get these items.

use std::time::Instant;

use super::App;
use crate::claude_reply::{Part, Spot};
use crate::operations::{Action, ClaudeReply};

impl App {
    /// Intent: what a right-click at `row` of the pane could copy.
    /// Constraints: Claude Code only, told by its status report or its
    /// process name; `row` counts from the pane's first visible row.
    /// Boundary conditions: `None` without a process id or painted rows.
    pub(super) fn claude_spot(&self, pane_id: &str, row: u16) -> Option<(i32, Spot)> {
        let term = self.view.inventory.get(pane_id)?;
        let process = term.foreground.as_ref()?;
        let reported = term.status.as_ref().is_some_and(|s| s.app == "claude-code");
        if !reported && process.name != "claude" {
            return None;
        }
        let rows = self.displayed_pane(pane_id)?.painted_rows();
        let row = usize::from(row);
        (row < rows.len()).then_some((process.pid, Spot { rows, row }))
    }

    /// Intent: fetch and copy the chosen part.
    /// Constraints: the screen rows are those of the click, so output that
    /// arrives meanwhile does not move the target.
    /// Boundary conditions: a refused action shows the store's own notice.
    pub(super) fn copy_claude(&mut self, pane_id: &str, (pid, spot): (i32, Spot), part: Part) {
        self.submit_action(Action::ReadClaudeReply(Box::new(ClaudeReply {
            machine: crate::project::machine_of(pane_id).map(str::to_owned),
            pid,
            spot,
            part,
        })));
    }

    /// Intent: put the fetched text on the clipboard, like a selection.
    /// Constraints: OSC 52 through the host terminal.
    /// Boundary conditions: no match leaves the clipboard alone and says so.
    pub(super) fn on_claude_reply(&mut self, text: Option<String>) {
        let Some(text) = text else {
            self.show_notice(
                "Nothing copied",
                "This line is not in a recent Claude reply or code block",
            );
            return;
        };
        let sequence = crate::selection::osc52_sequence(text.as_bytes());
        if (self.host_control)(sequence.as_bytes()).is_ok()
            && self.show_copy_feedback(Instant::now())
        {
            self.sched.mark_dirty(Instant::now());
        }
    }
}
