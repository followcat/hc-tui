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

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::chrome::snapshot::{ClientEndpointStatus, ClientShellAgent, ClientShellSnapshot};

    fn endpoint_with(agents: &[(&str, AgentStatus)]) -> Vec<ClientShellEndpoint> {
        let snap = ClientShellSnapshot {
            boot_id: "boot-1".into(),
            revision: 1,
            focused_workspace_id: None,
            focused_tab_id: None,
            focused_pane_id: None,
            tab_bar_right: Vec::new(),
            tab_bar_right_separator: String::new(),
            agent_order: Vec::new(),
            agent_view_label: None,
            workspaces: Vec::new(),
            tabs: Vec::new(),
            panes: Vec::new(),
            agents: agents
                .iter()
                .map(|(pane_id, status)| ClientShellAgent {
                    pane_id: (*pane_id).into(),
                    workspace_id: "w1".into(),
                    tab_id: "tab-1".into(),
                    name: None,
                    parent: None,
                    display_agent: None,
                    agent: None,
                    title: None,
                    terminal_title: None,
                    terminal_title_stripped: None,
                    agent_status: *status,
                    state_change_seq: 0,
                    state_labels: Vec::new(),
                    tokens: Vec::new(),
                    focused: false,
                    worker_popup: false,
                })
                .collect(),
            commands: Vec::new(),
        };
        vec![ClientShellEndpoint {
            endpoint_id: ClientEndpointId::Local,
            label: "Local".into(),
            status: ClientEndpointStatus::Online,
            snapshot: Some(Box::new(snap)),
            snapshot_generation: Some(1),
            agent_recency: HashMap::new(),
        }]
    }

    #[test]
    fn agent_status_clock_prunes_entries_removed_from_snapshot() {
        let view = View {
            generation: 1,
            core: Some(hc_proto::hello::CoreInfo {
                id: "id-local".into(),
                name: "local".into(),
                hostname: None,
            }),
            ..Default::default()
        };
        let mut clock = AgentStatusClock::default();
        let t0 = Instant::now();
        let t1 = t0 + Duration::from_secs(10);
        let t2 = t1 + Duration::from_secs(10);

        clock.sync(
            &view,
            &endpoint_with(&[("p1", AgentStatus::Working), ("p2", AgentStatus::Working)]),
            t0,
        );
        clock.sync(
            &view,
            &endpoint_with(&[("p1", AgentStatus::Blocked), ("p2", AgentStatus::Idle)]),
            t1,
        );
        assert_eq!(clock.len(), 2);
        assert_eq!(clock.since_map().len(), 2);

        clock.sync(&view, &endpoint_with(&[("p1", AgentStatus::Blocked)]), t2);
        assert_eq!(clock.len(), 1);
        assert_eq!(clock.since_map().len(), 1);
        assert_eq!(clock.status_since(&ClientEndpointId::Local, "p2"), None);
        assert!(
            !clock
                .since_map()
                .contains_key(&(ClientEndpointId::Local, "p2".into()))
        );
        assert_eq!(
            clock.status_since(&ClientEndpointId::Local, "p1"),
            Some((AgentStatus::Blocked, Some(t1)))
        );
    }
}
