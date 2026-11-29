//! Adopting a terminal into a tab of a space.
use super::creation::raw_id;
use super::*;
use crate::operations::{Action, Change, Creation, Edit, Promotion};

impl App {
    /// Adopt `terminal` into a fresh tab: the layout CAS plus
    /// `terminal.keep`. Refused for a terminal of another machine than the
    /// focused one, since the labels creation writes name the focused
    /// machine's space and tab.
    ///
    /// A hidden worker (a terminal whose agent row has no tab of its own) is
    /// kept into its parent's space, whichever space has focus, from the
    /// worker popup and from Peek alike. Any other terminal is kept into the
    /// focused space, as always.
    pub(super) fn keep_terminal(
        &mut self,
        terminal: String,
        created_ms: u64,
    ) -> Result<(), String> {
        let focused = self.focused.as_deref().and_then(crate::project::machine_of);
        if crate::project::machine_of(&terminal) != focused {
            return Err("Keep it from a tab on that terminal's machine".into());
        }
        if self.worker_popup_agent(&terminal) {
            return self.keep_worker(terminal, created_ms);
        }
        let creation = self.creation(None, false)?;
        let promotion = None;
        self.submit_keep(creation, (terminal, created_ms), promotion);
        Ok(())
    }

    /// Keep a hidden worker into a new tab of its parent's space: the
    /// workspace and tab on the worker's own row. A folder or checkout space
    /// (no raw `space:` id) is promoted in the same request, so the new
    /// space keeps its readable label and holds both the parent's tab and the
    /// new one. A space that already has an id is joined as it is: only the
    /// worker is labelled, and no other member or adoption is touched.
    fn keep_worker(&mut self, terminal: String, created_ms: u64) -> Result<(), String> {
        let (workspace, tab) = self
            .agent_record_of(&terminal)
            .map(|agent| (agent.workspace_id.clone(), agent.tab_id.clone()))
            .ok_or("The worker's row is gone")?;
        let mut creation = self.creation_in(Some((&workspace, &tab)), None, false)?;
        let promotion = creation
            .promotion
            .take()
            .filter(|_| raw_id(&workspace, "space").is_none())
            .map(Box::new);
        self.submit_keep(creation, (terminal, created_ms), promotion);
        Ok(())
    }

    /// An edit that opens a new tab, built from nothing but the terminals'
    /// incarnations: the placeholder fallback is replaced by the new tab's
    /// layout when the edit applies, and the caller sets the tab and space.
    pub(super) fn new_tab_edit(&self, change: Change) -> Edit {
        Edit {
            tab: String::new(),
            space: String::new(),
            fallback: crate::structure::Tree::pane("pending-created-terminal"),
            incarnations: self.incarnations(),
            change,
        }
    }

    /// Submit the keep `creation` describes for `terminal`: the creation's
    /// labels without `herdr.seen`, since the terminal is not new.
    fn submit_keep(
        &mut self,
        creation: Creation,
        (terminal, created_ms): (String, u64),
        promotion: Option<Box<Promotion>>,
    ) {
        let labels = creation
            .params
            .labels
            .iter()
            .filter(|(k, _)| k.as_str() != "herdr.seen")
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        self.submit_action(Action::PeekKeep {
            edit: creation.edit,
            terminal,
            created_ms,
            labels,
            order: creation.order,
            promotion,
        });
    }
}
