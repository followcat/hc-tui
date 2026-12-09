//! Fold state for the agents panel: collapsed space groups, explicitly
//! expanded nested-helper parent rows, and the collapsible `idle` group.
use std::collections::{HashMap, HashSet};
#[cfg(test)]
use std::sync::LazyLock;

use super::snapshot::ClientEndpointId;

#[cfg(test)]
static EMPTY_STRINGS: LazyLock<HashSet<String>> = LazyLock::new(HashSet::new);
#[cfg(test)]
static EMPTY_REMOTE_STRINGS: LazyLock<HashMap<ClientEndpointId, HashSet<String>>> =
    LazyLock::new(HashMap::new);

/// Fold and expansion overrides for the agents panel on the local endpoint and
/// remote machines.
#[derive(Clone, Copy)]
pub(crate) struct AgentFolds<'a> {
    pub local: &'a HashSet<String>,
    pub remote: &'a HashMap<ClientEndpointId, HashSet<String>>,
    pub expanded_helpers_local: &'a HashSet<String>,
    pub expanded_helpers_remote: &'a HashMap<ClientEndpointId, HashSet<String>>,
    pub idle_expanded: bool,
    pub pinned_local: &'a HashSet<String>,
    pub pinned_remote: &'a HashMap<ClientEndpointId, HashSet<String>>,
    pub pinned_expanded: bool,
}

impl<'a> AgentFolds<'a> {
    #[cfg(test)]
    pub(crate) fn empty() -> AgentFolds<'static> {
        AgentFolds {
            local: &EMPTY_STRINGS,
            remote: &EMPTY_REMOTE_STRINGS,
            expanded_helpers_local: &EMPTY_STRINGS,
            expanded_helpers_remote: &EMPTY_REMOTE_STRINGS,
            idle_expanded: false,
            pinned_local: &EMPTY_STRINGS,
            pinned_remote: &EMPTY_REMOTE_STRINGS,
            pinned_expanded: true,
        }
    }

    #[cfg(test)]
    pub(crate) fn from_local(local: &'a HashSet<String>) -> Self {
        Self {
            local,
            ..Self::empty()
        }
    }

    /// Whether `workspace_id` of `endpoint` is folded.
    pub(crate) fn is_folded(&self, endpoint: &ClientEndpointId, workspace_id: &str) -> bool {
        has_entry(self.local, self.remote, endpoint, workspace_id)
    }

    /// Whether nested helpers under `parent_pane_id` on `endpoint` are explicitly expanded.
    pub(crate) fn is_helper_expanded(
        &self,
        endpoint: &ClientEndpointId,
        parent_pane_id: &str,
    ) -> bool {
        has_entry(
            self.expanded_helpers_local,
            self.expanded_helpers_remote,
            endpoint,
            parent_pane_id,
        )
    }

    /// Whether `pane_id` on `endpoint` is pinned.
    pub(crate) fn is_pinned(&self, endpoint: &ClientEndpointId, pane_id: &str) -> bool {
        has_entry(self.pinned_local, self.pinned_remote, endpoint, pane_id)
    }
}

fn has_entry(
    local: &HashSet<String>,
    remote: &HashMap<ClientEndpointId, HashSet<String>>,
    endpoint: &ClientEndpointId,
    key: &str,
) -> bool {
    if endpoint.is_local() {
        local.contains(key)
    } else {
        remote.get(endpoint).is_some_and(|set| set.contains(key))
    }
}

/// Whether the agents panel heads its spaces: the option is on and the
/// panel is sorted by space. Only then do folds mean anything.
pub(crate) fn space_headers_shown(config: &super::ClientShellConfig) -> bool {
    config.agent_panel_space_headers
        && config.agent_panel_sort == crate::config::AgentPanelSortConfig::Spaces
}

/// Whether the panel draws space headers right now: headers shown and no
/// agent view filtering the list.
pub(crate) fn agent_panel_grouped(
    config: &super::ClientShellConfig,
    agent_view_label: Option<&str>,
) -> bool {
    space_headers_shown(config) && agent_view_label.is_none()
}

/// Whether the panel nests a worker's row under its parent's right now:
/// worker nesting is on, the panel is sorted by space and no agent view
/// filters it. Space headers (and so folds) do not decide it: a worker
/// nests with or without them.
pub(crate) fn agent_panel_nests_workers(
    config: &super::ClientShellConfig,
    agent_view_label: Option<&str>,
) -> bool {
    config.nest_worker_terminals
        && config.agent_panel_sort == crate::config::AgentPanelSortConfig::Spaces
        && agent_view_label.is_none()
}
