//! Multi-machine agent panel entry construction and fold projection.
use super::*;

pub(in crate::chrome) fn panel_entries(
    endpoints: &[ClientShellEndpoint],
    active_endpoint_id: &ClientEndpointId,
    agent_view_label: Option<&str>,
    config: &super::super::ClientShellConfig,
    folds: AgentFolds<'_>,
) -> Vec<PanelEntry> {
    let rows = flat_agent_rows(endpoints, active_endpoint_id, config);
    let folded = {
        let inputs = rows
            .iter()
            .map(|row| super::super::agent_helper_folds::FoldInput {
                endpoint_id: row.endpoint_id.clone(),
                workspace_id: row.workspace_id.as_str(),
                space_label: row.space_label.as_deref(),
                pane_id: row.agent.pane_id.as_str(),
                parent: row.parent.as_deref(),
                status: row.agent.status,
                focused: row.agent.focused,
            })
            .collect::<Vec<_>>();
        super::super::agent_helper_folds::fold_panel_entries(
            &inputs,
            agent_view_label,
            config,
            &folds,
        )
    };
    let stale_eps = rows
        .iter()
        .filter(|row| row.stale)
        .map(|row| row.endpoint_id.clone())
        .collect::<std::collections::HashSet<_>>();
    let mut slots = rows.into_iter().map(Some).collect::<Vec<_>>();
    folded
        .into_iter()
        .filter_map(|entry| match entry {
            super::super::agent_helper_folds::FoldedEntry::Space {
                endpoint_id,
                workspace_id,
                label,
                gap,
                collapsed,
                contains_focused,
            } => Some(PanelEntry::Space {
                label,
                endpoint_id,
                workspace_id,
                gap,
                collapsed,
                contains_focused,
            }),
            super::super::agent_helper_folds::FoldedEntry::Agent {
                input_index,
                levels,
                parent_toggle,
                hides_focused,
            } => {
                let mut row = slots[input_index].take()?;
                row.agent.levels = levels;
                row.agent.parent_toggle = parent_toggle;
                row.agent.hides_focused = hides_focused;
                Some(PanelEntry::Agent(row))
            }
            super::super::agent_helper_folds::FoldedEntry::HelperSummary {
                endpoint_id,
                parent_pane_id,
                hidden_count,
                levels,
            } => Some(PanelEntry::HelperSummary {
                stale: stale_eps.contains(&endpoint_id),
                endpoint_id,
                parent_pane_id,
                hidden_count,
                levels,
            }),
            super::super::agent_helper_folds::FoldedEntry::PinnedHeader {
                count,
                expanded,
                gap,
                contains_focused,
            } => Some(PanelEntry::PinnedHeader {
                count,
                expanded,
                gap,
                contains_focused,
            }),
            super::super::agent_helper_folds::FoldedEntry::IdleHeader {
                count,
                expanded,
                gap,
                contains_focused,
            } => Some(PanelEntry::IdleHeader {
                count,
                expanded,
                gap,
                contains_focused,
            }),
        })
        .collect()
}

pub(in crate::chrome) struct EndpointAgentRow {
    pub(in crate::chrome) endpoint_id: ClientEndpointId,
    pub(in crate::chrome) machine_label: String,
    pub(in crate::chrome) stale: bool,
    pub(in crate::chrome) workspace_id: String,
    pub(in crate::chrome) parent: Option<String>,
    /// The label of the agent's space on its machine, when the machine's
    /// snapshot lists that space.
    pub(in crate::chrome) space_label: Option<String>,
    pub(in crate::chrome) agent: super::super::agents::AgentRow,
}

/// Every agent row across machines in panel order, without nesting levels.
pub(super) fn flat_agent_rows(
    endpoints: &[ClientShellEndpoint],
    active_endpoint_id: &ClientEndpointId,
    config: &super::super::ClientShellConfig,
) -> Vec<EndpointAgentRow> {
    aggregate_agent_rows(endpoints, active_endpoint_id, config.agent_panel_sort)
        .into_iter()
        .filter_map(|row| {
            let mut agent = super::super::agents::agent_row(
                row.endpoint.snapshot,
                &row.agent.pane_id,
                config,
                Some(row.endpoint.label),
            )?;
            agent.focused &= row.endpoint.endpoint_id == active_endpoint_id;
            Some(EndpointAgentRow {
                endpoint_id: row.endpoint.endpoint_id.clone(),
                machine_label: row.endpoint.label.to_owned(),
                stale: row.endpoint.stale(),
                workspace_id: row.agent.workspace_id.clone(),
                parent: row.agent.parent.clone(),
                space_label: row
                    .endpoint
                    .snapshot
                    .workspaces
                    .iter()
                    .find(|workspace| workspace.workspace_id == row.agent.workspace_id)
                    .map(|workspace| workspace.label.clone()),
                agent,
            })
        })
        .collect()
}
