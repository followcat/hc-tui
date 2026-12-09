//! Client-observed monotonic elapsed-age tracking for compact agent rows.
//!
//! Reads the presented `AgentStatus` across projected endpoints so cold-attach
//! agents carry no fabricated age (`None`), status changes stamp the client's
//! monotonic `Instant`, unrelated metadata refreshes preserve that stamp, and
//! reconnects to a new core reset tracking cleanly.

use std::collections::{HashMap, HashSet};
use std::time::Instant;

use hc_proto::watch::View;

use crate::app::App;
use crate::chrome::snapshot::{ClientEndpointId, ClientShellEndpoint};
use crate::chrome::status::AgentStatus;

/// Key into `AgentStatusClock`: `(endpoint_id, pane_id)`.
pub(crate) type AgentClockKey = (ClientEndpointId, String);

/// Client-observed status-transition tracker stored on `ShellState`.
#[derive(Default)]
pub(crate) struct AgentStatusClock {
    core_id: Option<String>,
    entries: HashMap<AgentClockKey, (AgentStatus, Option<Instant>)>,
    since_by_pane: HashMap<AgentClockKey, Instant>,
}

impl AgentStatusClock {
    /// Sync tracked statuses against `endpoints` at monotonic `now`.
    pub(crate) fn sync(&mut self, view: &View, endpoints: &[ClientShellEndpoint], now: Instant) {
        if view.generation == 0 && view.inventory.seq() == 0 {
            return;
        }
        let next_core = view.core.as_ref().map(|core| core.id.clone());
        if self.core_id != next_core {
            self.core_id = next_core;
            self.entries.clear();
            self.since_by_pane.clear();
        }

        let mut present = HashSet::new();
        for endpoint in endpoints {
            let Some(snapshot) = endpoint.snapshot.as_deref() else {
                continue;
            };
            for agent in &snapshot.agents {
                let key = (endpoint.endpoint_id.clone(), agent.pane_id.clone());
                present.insert(key.clone());
                match self.entries.get_mut(&key) {
                    Some((prev_status, since)) => {
                        if *prev_status != agent.agent_status {
                            *prev_status = agent.agent_status;
                            *since = Some(now);
                            self.since_by_pane.insert(key, now);
                        }
                    }
                    None => {
                        self.entries.insert(key, (agent.agent_status, None));
                    }
                }
            }
        }
        self.entries.retain(|key, _| present.contains(key));
        self.since_by_pane.retain(|key, _| present.contains(key));
    }

    /// Borrow the map of agents with an observed transition instant.
    pub(crate) fn since_map(&self) -> &HashMap<AgentClockKey, Instant> {
        &self.since_by_pane
    }

    /// Build a render context borrowing only the clock and current instant.
    pub(crate) fn compact_context(
        &self,
        compact_sidebar: bool,
        now: Instant,
    ) -> crate::chrome::sidebar_compact::CompactRenderContext<'_> {
        if !compact_sidebar {
            return crate::chrome::sidebar_compact::CompactRenderContext::empty();
        }
        crate::chrome::sidebar_compact::CompactRenderContext {
            status_since: Some(self.since_map()),
            now: Some(now),
        }
    }

    #[cfg(test)]
    pub(crate) fn status_since(
        &self,
        endpoint_id: &ClientEndpointId,
        pane_id: &str,
    ) -> Option<(AgentStatus, Option<Instant>)> {
        self.entries
            .get(&(endpoint_id.clone(), pane_id.to_owned()))
            .copied()
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }
}

impl App {
    /// Update `agent_status_clock` from the currently projected endpoints.
    pub(crate) fn sync_agent_status_clock(&mut self, now: Instant) {
        self.shell_state
            .agent_status_clock
            .sync(&self.view, &self.projection.endpoints, now);
    }
}
