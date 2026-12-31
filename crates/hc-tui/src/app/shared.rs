//! Own-document writes and confirmed-version fencing, never foreign writes.
use super::*;
use crate::operations::{
    Action, ActionId, Change, Completion, Edit, Lane, Outcome, Request, Store, StoreEvent,
};
use hc_proto::watch::{DocKey, Document, Link, OpenRpc};

/// Ownership metadata for one accepted in-flight [`Store`] request.
#[derive(Debug, Clone)]
pub(super) struct OutstandingAction {
    pub(super) core: String,
    pub(super) store_gen: u64,
    pub(super) lane: Lane,
    pub(super) affects_layout: bool,
}

pub(super) fn key() -> DocKey {
    DocKey {
        machine: None,
        name: "hc-tui".into(),
    }
}

impl App {
    pub fn set_operations(&mut self, open: OpenRpc) {
        if self.sync_core_drift() {
            return;
        }
        self.retire_all_outstanding_actions();
        self.store_generation = self.store_generation.saturating_add(1);
        self.start_seen_worker(open.clone());
        self.start_reap_worker(open.clone());
        self.start_waiting_worker(open.clone());
        self.branch.start(open.clone());
        self.start_file_preview_worker(open.clone());
        self.operations = Some(Store::new(open));
    }

    pub(super) fn submit_action(&mut self, action: Action) {
        let _ = self.try_submit_action(action);
    }

    /// Pending actions that mutate the shared layout document (`hc-tui`).
    /// Non-layout background operations (worktrees, image uploads, popups,
    /// machine/agent RPCs) do not hold back focus or geometry reconciliation.
    pub(super) fn pending_layout_actions(&self) -> usize {
        self.outstanding_actions
            .values()
            .filter(|entry| entry.affects_layout)
            .count()
    }

    /// Retire per-action UI and sizing side state owned by a single `ActionId`.
    fn retire_action_state(&mut self, id: ActionId) {
        self.sizing.on_action_failed(id);
        self.pending_image_targets.remove(&id);
        self.cancelled_popup_actions.remove(&id);
        self.popup_pending
            .take_if(|pending| pending.action_id == id);
        self.machine_login
            .take_if(|login| !login.started() && login.action_id == Some(id));
        if self
            .worktree_pending
            .take_if(|step| step.id == id)
            .is_some()
        {
            match &mut self.worktree {
                Some(crate::chrome::worktree::WorktreeOverlay::Create(create)) => {
                    create.creating = false;
                }
                Some(crate::chrome::worktree::WorktreeOverlay::Open(open)) => {
                    open.opening = false;
                }
                Some(crate::chrome::worktree::WorktreeOverlay::Remove(remove)) => {
                    remove.removing = false;
                }
                None => {}
            }
        }
        if self
            .worktree_remove_wait
            .take_if(|wait| wait.close_id == id)
            .is_some()
            && let Some(crate::chrome::worktree::WorktreeOverlay::Remove(remove)) =
                &mut self.worktree
        {
            remove.removing = false;
        }
    }

    fn retire_all_outstanding_actions(&mut self) {
        let ids: Vec<ActionId> = self.outstanding_actions.keys().copied().collect();
        self.outstanding_actions.clear();
        self.pending_actions = 0;
        self.cancelled_popup_actions.clear();
        self.pending_cancelled_popup_kills.clear();
        for id in ids {
            self.retire_action_state(id);
        }
    }

    /// Retire every in-flight action whose submitting core no longer matches
    /// the active `view.core`, leaving any actions submitted on the current
    /// core intact.
    pub(super) fn retire_stale_core_actions(&mut self) {
        let current_core = self
            .view
            .core
            .as_ref()
            .map(|c| c.id.as_str())
            .unwrap_or_default();
        let stale: Vec<ActionId> = self
            .outstanding_actions
            .iter()
            .filter_map(|(&id, entry)| (entry.core != current_core).then_some(id))
            .collect();
        if stale.is_empty() {
            return;
        }
        for id in stale {
            self.outstanding_actions.remove(&id);
            self.retire_action_state(id);
        }
        self.pending_actions = self.outstanding_actions.len();
    }

    /// Reaps a popup terminal that arrived after `Esc` cancelled its pending
    /// request, queueing it for retry on reconnect if the link is momentarily
    /// offline.
    pub(super) fn reap_cancelled_popup(&mut self, terminal: String, created_ms: u64) {
        let online = matches!(self.view.link, Link::Online)
            && matches!(self.view.rpc, Link::Online)
            && self.operations.is_some();
        if online
            && self
                .try_submit_action(Action::Kill {
                    terminal: terminal.clone(),
                    created_ms,
                    allow_gone: true,
                })
                .is_some()
        {
            return;
        }
        let core = self
            .view
            .core
            .as_ref()
            .map(|c| c.id.clone())
            .unwrap_or_default();
        if !core.is_empty() && self.pending_cancelled_popup_kills.len() < 16 {
            self.pending_cancelled_popup_kills
                .push((core, terminal, created_ms));
        }
    }

    /// Drains any cancelled-popup kills queued during a brief disconnect once
    /// the same core is back online, discarding entries from a different core.
    pub(super) fn drain_pending_cancelled_popup_kills(&mut self) {
        if self.pending_cancelled_popup_kills.is_empty() {
            return;
        }
        let current_core = self
            .view
            .core
            .as_ref()
            .map(|c| c.id.as_str())
            .unwrap_or_default();
        self.pending_cancelled_popup_kills
            .retain(|(core, _, _)| core == current_core);
        if !matches!(self.view.link, Link::Online)
            || !matches!(self.view.rpc, Link::Online)
            || self.operations.is_none()
        {
            return;
        }
        let pending = std::mem::take(&mut self.pending_cancelled_popup_kills);
        for (core, terminal, created_ms) in pending {
            if self
                .try_submit_action(Action::Kill {
                    terminal: terminal.clone(),
                    created_ms,
                    allow_gone: true,
                })
                .is_none()
            {
                self.pending_cancelled_popup_kills
                    .push((core, terminal, created_ms));
            }
        }
    }

    /// Whether the store took the action, returning its explicit [`ActionId`].
    /// A refusal (`None`) shows its notice and no completion ever arrives, so
    /// any caller holding busy state must disarm it immediately.
    pub(super) fn try_submit_action(&mut self, action: Action) -> Option<ActionId> {
        if self.sync_core_drift() {
            self.show_notice("Restart required", "Remote core changed; restart hc-tui.");
            return None;
        }
        if !matches!(self.view.link, Link::Online) || !matches!(self.view.rpc, Link::Online) {
            self.show_notice(
                "Layout unavailable",
                "A live inventory subscription is required",
            );
            return None;
        }
        let next_id = ActionId(self.actions_submitted.saturating_add(1));
        let lane = action.lane();
        let affects_layout = action.affects_layout();
        let core = self
            .view
            .core
            .as_ref()
            .map(|c| c.id.clone())
            .unwrap_or_default();
        let result = self
            .operations
            .as_ref()
            .ok_or_else(|| "Layout actions are unavailable".to_owned())
            .and_then(|store| {
                store.submit(Request {
                    id: next_id,
                    core: core.clone(),
                    action,
                })
            });
        match result {
            Ok(()) => {
                self.actions_submitted = next_id.0;
                self.outstanding_actions.insert(
                    next_id,
                    OutstandingAction {
                        core,
                        store_gen: self.store_generation,
                        lane,
                        affects_layout,
                    },
                );
                self.pending_actions = self.outstanding_actions.len();
                self.sizing.record_submit(next_id);
                Some(next_id)
            }
            Err(error) => {
                self.show_notice("Action unavailable", &error);
                None
            }
        }
    }

    pub(super) async fn operation_event(store: &mut Option<Store>) -> Option<StoreEvent> {
        match store {
            Some(store) => store.recv_event().await,
            None => std::future::pending().await,
        }
    }

    #[cfg(test)]
    pub(super) async fn operation_result(store: &mut Option<Store>) -> Option<Completion> {
        match store {
            Some(store) => store.results.recv().await,
            None => std::future::pending().await,
        }
    }

    #[cfg(test)]
    pub(super) fn register_test_action(
        &mut self,
        id: ActionId,
        core: impl Into<String>,
        affects_layout: bool,
    ) {
        self.outstanding_actions.insert(
            id,
            OutstandingAction {
                core: core.into(),
                store_gen: self.store_generation,
                lane: Lane::Interactive,
                affects_layout,
            },
        );
        self.pending_actions = self.outstanding_actions.len();
    }

    #[cfg(test)]
    pub(super) fn clear_test_actions(&mut self) {
        self.outstanding_actions.clear();
        self.pending_actions = 0;
    }

    pub(super) fn on_store_event(&mut self, event: Option<StoreEvent>) {
        match event {
            Some(StoreEvent::Completed(completion)) => self.on_operation(Some(completion)),
            Some(StoreEvent::LaneStopped { lane }) => self.on_lane_stopped(lane),
            None => self.on_operation(None),
        }
    }

    pub(super) fn on_lane_stopped(&mut self, lane: Lane) {
        if self.sync_core_drift() {
            return;
        }
        let affected: Vec<ActionId> = self
            .outstanding_actions
            .iter()
            .filter_map(|(&id, entry)| (entry.lane == lane).then_some(id))
            .collect();
        for id in affected {
            self.outstanding_actions.remove(&id);
            self.retire_action_state(id);
        }
        if lane == Lane::Worktree {
            self.release_worktree_busy();
        }
        if let Some(store) = self.operations.as_mut() {
            let _ = store.respawn_lane(lane);
        }
        self.pending_actions = self.outstanding_actions.len();
        self.show_notice("Action failed", "The action worker stopped");
        self.reconcile_published_view();
    }

    pub(super) fn on_operation(&mut self, completion: Option<Completion>) {
        if self.sync_core_drift() {
            if let Some(completion) = completion
                && self.outstanding_actions.remove(&completion.id).is_some()
            {
                self.pending_actions = self.outstanding_actions.len();
                self.retire_action_state(completion.id);
            }
            return;
        }
        let Some(Completion { id, core, result }) = completion else {
            self.operations = None;
            self.retire_all_outstanding_actions();
            self.pending_image_targets.clear();
            self.popup_pending = None;
            self.machine_login.take_if(|login| !login.started());
            self.sizing.on_worker_stopped();
            // No outcome will come for a worktree step in flight.
            self.release_worktree_busy();
            self.show_notice("Action failed", "The action worker stopped");
            self.reconcile_published_view();
            return;
        };
        let Some(entry) = self.outstanding_actions.remove(&id) else {
            return;
        };
        self.pending_actions = self.outstanding_actions.len();
        let current_core = self
            .view
            .core
            .as_ref()
            .map(|c| c.id.as_str())
            .unwrap_or_default();
        if entry.store_gen != self.store_generation
            || entry.core != core
            || current_core != entry.core
        {
            self.retire_action_state(id);
            self.reconcile_published_view();
            return;
        }
        let pending_image_target = self.pending_image_targets.remove(&id);
        // The remove wait needs the close to succeed as well as the
        // terminals to leave the inventory.
        if result.is_ok() {
            self.on_worktree_close_done(id);
        }
        if !matches!(result, Ok(Outcome::Written(_)) | Err(_)) {
            self.sizing.complete_non_written(id);
        }
        match result {
            Ok(Outcome::Ran(terminal, created_ms)) => {
                self.on_popup_spawned(id, terminal, created_ms);
            }
            Ok(Outcome::Put {
                terminal,
                created_ms,
                path,
            }) => self.on_image_put(pending_image_target, &terminal, created_ms, &path),
            Ok(Outcome::Done) => {}
            Ok(Outcome::ClaudeReply(text)) => self.on_claude_reply(text),
            Ok(Outcome::MachineConnected { core })
                if self.view.core.as_ref().is_some_and(|c| c.id == core) =>
            {
                self.watcher.refresh_machines();
                if self.machines.is_some() && self.supports_network() {
                    self.request_network_status();
                }
            }
            Ok(Outcome::NetworkStatus { core, status })
                if self.view.core.as_ref().is_some_and(|c| c.id == core) =>
            {
                self.network_status = Some((core, *status));
                self.sched.mark_dirty(Instant::now());
            }
            Ok(Outcome::WorktreePrepared {
                core,
                workspace_id,
                prep,
            }) if self.take_worktree_step(id) => {
                self.on_worktree_prepared(&core, &workspace_id, *prep);
            }
            Ok(Outcome::WorktreeAdded {
                core,
                path,
                machine,
            }) if self.take_worktree_step(id) => {
                self.on_worktree_added(&core, &path, machine);
            }
            Ok(Outcome::WorktreeRemoveChecked { core }) if self.take_worktree_step(id) => {
                self.on_worktree_remove_checked(&core);
            }
            Ok(Outcome::WorktreeRemoved { core }) if self.take_worktree_step(id) => {
                self.on_worktree_removed(&core);
            }
            Ok(Outcome::WorktreeRemoveChanged {
                core,
                dirty,
                unpushed,
                submodules,
            }) if self.take_worktree_step(id) => {
                self.on_worktree_remove_changed(&core, dirty, unpushed, submodules);
            }
            Ok(Outcome::Written(written))
                if self
                    .view
                    .core
                    .as_ref()
                    .is_some_and(|c| c.id == written.core) =>
            {
                // Read before the document moves into the view below.
                let zoomed = written.created.is_some()
                    && written
                        .document
                        .tabs
                        .values()
                        .any(|tab| tab.zoomed.is_some() && tab.zoomed == written.created);
                let current = self
                    .view
                    .documents
                    .get(&key())
                    .map(|d| d.version)
                    .unwrap_or(0);
                if written.version >= current {
                    let stored = Arc::new(Document {
                        value: serde_json::to_value(written.document).expect("finite layout"),
                        version: written.version,
                        ..Default::default()
                    });
                    self.layout_confirmed = Some((written.core.clone(), Arc::clone(&stored)));
                    self.view.documents_mut().insert(key(), stored);
                }
                self.sizing
                    .record_written(id, written.core, written.local_effect);
                if let Some(terminal) = written.created {
                    let observed = self.view.inventory.get(&terminal);
                    self.command_overlays.push(popup::CommandOverlay {
                        terminal,
                        created_ms: observed.map(|t| t.created_ms),
                        seen: observed.is_some(),
                        zoomed,
                    });
                }
                if let Some(warning) = written.herdr_app_warning {
                    self.show_notice("herdr-app registration skipped", &warning);
                }
            }
            Err(error) => {
                self.sizing.on_action_failed(id);
                self.cancelled_popup_actions.remove(&id);
                // Clear pending popup/login state ONLY when THIS exact action
                // failed so an unrelated error on another lane never drops an
                // in-flight popup or login terminal.
                self.popup_pending
                    .take_if(|pending| pending.action_id == id);
                self.machine_login
                    .take_if(|login| !login.started() && login.action_id == Some(id));
                if let Some(kind) = self
                    .worktree_pending
                    .take_if(|step| step.id == id)
                    .map(|step| step.kind)
                {
                    // This error answers the worktree step in flight: it
                    // lands in its overlay, or in an Unavailable notice
                    // while no overlay is open.
                    self.on_worktree_error(kind, &error);
                } else {
                    // The close during the remove wait failed; the
                    // confirmation would stay stuck otherwise. Any other
                    // action's error leaves the worktree flow alone.
                    if self
                        .worktree_remove_wait
                        .take_if(|wait| wait.close_id == id)
                        .is_some()
                        && let Some(crate::chrome::worktree::WorktreeOverlay::Remove(remove)) =
                            &mut self.worktree
                    {
                        remove.removing = false;
                        remove.error = Some(error.clone());
                    }
                    self.show_notice("Action failed", &error);
                }
            }
            _ => {}
        }
        self.reconcile_published_view();
    }

    pub(super) fn retain_confirmed_layout(&mut self) {
        self.retire_stale_core_actions();
        if let Some((core, stored)) = &self.layout_confirmed {
            if self.view.core.as_ref().is_none_or(|c| &c.id != core) {
                self.layout_confirmed = None;
            } else if self
                .view
                .documents
                .get(&key())
                .is_none_or(|d| d.version < stored.version)
            {
                self.view.documents_mut().insert(key(), Arc::clone(stored));
            } else {
                self.layout_confirmed = None;
            }
        }
    }

    /// Every terminal's incarnation (`created_ms`), for an edit to tell a
    /// replacement from the terminal a closed marker names.
    pub(super) fn incarnations(&self) -> std::collections::BTreeMap<String, u64> {
        self.view
            .inventory
            .terminals()
            .iter()
            .map(|(id, t)| (id.clone(), t.created_ms))
            .collect()
    }

    pub(super) fn layout_edit(&self, change: Change) -> Option<Edit> {
        let snapshot = &self.projection.snapshot;
        let tab = snapshot.focused_tab_id.as_ref()?;
        let space = snapshot.focused_workspace_id.as_ref()?;
        let machine = self
            .focused
            .as_deref()
            .and_then(|s| s.split_once('/').map(|(m, _)| m));
        Some(Edit {
            tab: crate::project::layout_key(machine, tab),
            space: crate::project::layout_key(machine, space),
            fallback: self.projection.layouts.get(tab)?.root.clone()?,
            incarnations: self.incarnations(),
            change,
        })
    }

    pub(super) fn edit_layout(&mut self, change: Change) {
        if let Some(edit) = self.layout_edit(change) {
            self.submit_action(Action::Edit(edit));
        }
    }

    /// Resolves the machine that owns a workspace's panes within one endpoint:
    /// workspace ids are only unique within their endpoint, so callers must
    /// pass the endpoint explicitly rather than scanning all endpoints.
    pub(super) fn workspace_machine_in(
        &self,
        endpoint: Option<&crate::chrome::snapshot::ClientEndpointId>,
        workspace_id: &str,
    ) -> Option<String> {
        let endpoints = || {
            self.projection
                .endpoints
                .iter()
                .filter(move |e| endpoint.is_none_or(|want| &e.endpoint_id == want))
        };
        let by_pane = endpoints()
            .filter_map(|e| e.snapshot.as_deref())
            .flat_map(|s| &s.panes)
            .find(|p| p.workspace_id == workspace_id)
            .and_then(|p| p.pane_id.split_once('/').map(|(m, _)| m.to_owned()));
        by_pane.or_else(|| {
            endpoints()
                .filter_map(|e| e.snapshot.as_deref().map(|s| (&e.endpoint_id, s)))
                .find(|(_, s)| s.workspaces.iter().any(|w| w.workspace_id == workspace_id))
                .and_then(|(id, _)| match id {
                    crate::chrome::snapshot::ClientEndpointId::Remote(name) => Some(name.clone()),
                    crate::chrome::snapshot::ClientEndpointId::Local => None,
                })
        })
    }

    /// A layout edit on an explicit tab of an explicit workspace — the
    /// context-menu path, which may act without focusing the target first.
    /// Only the active endpoint publishes layout roots, so edits on remote
    /// workspaces degrade to a no-op rather than guessing machine keys.
    pub(super) fn layout_edit_on(
        &self,
        workspace_id: &str,
        tab_id: &str,
        change: Change,
    ) -> Option<Edit> {
        let machine =
            self.workspace_machine_in(Some(&self.projection.active_endpoint_id), workspace_id);
        Some(Edit {
            tab: crate::project::layout_key(machine.as_deref(), tab_id),
            space: crate::project::layout_key(machine.as_deref(), workspace_id),
            fallback: self.projection.layouts.get(tab_id)?.root.clone()?,
            incarnations: self.incarnations(),
            change,
        })
    }

    pub(super) fn edit_layout_on(&mut self, workspace_id: &str, tab_id: &str, change: Change) {
        if let Some(edit) = self.layout_edit_on(workspace_id, tab_id, change) {
            self.submit_action(Action::Edit(edit));
        }
    }

    pub(super) fn persist_focus(&mut self) {
        if self.operations.is_some()
            && let Some(focus) = self.focused.clone()
        {
            self.edit_layout(Change::Focus(focus));
        }
    }
}

#[cfg(test)]
#[path = "machine_connect_refresh_tests.rs"]
mod machine_connect_refresh_tests;
