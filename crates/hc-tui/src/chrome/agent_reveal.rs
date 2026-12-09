//! Explicit navigation unfold planning and active parent lookup for
//! worker-helper folding and the collapsible `idle` group.

use super::agent_folds::agent_panel_nests_workers;
use super::snapshot::ClientShellSnapshot;
use super::status::AgentStatus;

/// What needs unfolding to make a target agent visible during explicit
/// navigation.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct RevealPlan {
    pub ancestors_to_expand: Vec<String>,
    pub in_idle_group: bool,
}

/// Determine whether explicit navigation onto `pane_id` requires expanding
/// the `idle` group and/or folded ancestor parent rows in `snapshot`.
pub(crate) fn reveal_plan_for_agent(
    snapshot: &ClientShellSnapshot,
    view_label: Option<&str>,
    config: &super::ClientShellConfig,
    ordered_pane_ids: &[String],
    pane_id: &str,
) -> RevealPlan {
    let nest = agent_panel_nests_workers(config, view_label);
    let fold_helpers = config.fold_worker_helpers && nest;
    let fold_idle = config.fold_idle_agents && view_label.is_none();
    if !fold_helpers && !fold_idle {
        return RevealPlan::default();
    }

    let ordered_agents = ordered_pane_ids
        .iter()
        .filter_map(|id| snapshot.agents.iter().find(|agent| agent.pane_id == *id))
        .collect::<Vec<_>>();
    let Some(pos) = ordered_agents
        .iter()
        .position(|agent| agent.pane_id == pane_id)
    else {
        return RevealPlan::default();
    };

    let keyed = ordered_agents
        .iter()
        .map(|agent| {
            (
                agent.workspace_id.as_str(),
                agent.pane_id.as_str(),
                agent.parent.as_deref(),
            )
        })
        .collect::<Vec<_>>();
    let raw_depths = if nest {
        super::agent_nesting::depths_by_group(&keyed)
    } else {
        vec![0; ordered_agents.len()]
    };

    let target_ws = ordered_agents[pos].workspace_id.as_str();
    let in_idle_group = if fold_idle {
        let mut sub_start = pos;
        if nest {
            while sub_start > 0
                && ordered_agents[sub_start].workspace_id == target_ws
                && raw_depths[sub_start] > 0
            {
                sub_start -= 1;
            }
        }
        let mut sub_end = pos + 1;
        if nest {
            while sub_end < ordered_agents.len()
                && ordered_agents[sub_end].workspace_id == target_ws
                && raw_depths[sub_end] > 0
            {
                sub_end += 1;
            }
        }
        ordered_agents[sub_start..sub_end]
            .iter()
            .all(|agent| agent.agent_status == AgentStatus::Idle)
    } else {
        false
    };

    let mut ancestors_to_expand = Vec::new();
    if fold_helpers
        && raw_depths[pos] > 0
        && ordered_agents[pos].agent_status != AgentStatus::Blocked
    {
        let mut want_depth = raw_depths[pos];
        let mut cursor = pos;
        while want_depth > 0 && cursor > 0 {
            cursor -= 1;
            if ordered_agents[cursor].workspace_id != target_ws {
                break;
            }
            if raw_depths[cursor] < want_depth {
                ancestors_to_expand.push(ordered_agents[cursor].pane_id.clone());
                want_depth = raw_depths[cursor];
            }
        }
        ancestors_to_expand.reverse();
    }

    RevealPlan {
        ancestors_to_expand,
        in_idle_group,
    }
}

/// Resolve the parent pane id whose nested helpers should be toggled for the
/// active/focused `target_pane_id` on `snapshot`: `target_pane_id` itself if it
/// currently has >= 1 nested child in the rendered space order, else its
/// nearest enclosing parent in `snapshot`.
pub(crate) fn toggleable_parent_for_pane(
    snapshot: &ClientShellSnapshot,
    view_label: Option<&str>,
    config: &super::ClientShellConfig,
    ordered_pane_ids: &[String],
    target_pane_id: &str,
) -> Option<String> {
    if !config.fold_worker_helpers || !agent_panel_nests_workers(config, view_label) {
        return None;
    }
    let ordered_agents = ordered_pane_ids
        .iter()
        .filter_map(|id| snapshot.agents.iter().find(|agent| agent.pane_id == *id))
        .collect::<Vec<_>>();
    let pos = ordered_agents
        .iter()
        .position(|agent| agent.pane_id == target_pane_id)?;
    let keyed = ordered_agents
        .iter()
        .map(|agent| {
            (
                agent.workspace_id.as_str(),
                agent.pane_id.as_str(),
                agent.parent.as_deref(),
            )
        })
        .collect::<Vec<_>>();
    let depths = super::agent_nesting::depths_by_group(&keyed);
    let target_ws = ordered_agents[pos].workspace_id.as_str();
    let has_child = ordered_agents
        .get(pos + 1)
        .is_some_and(|next| next.workspace_id == target_ws && depths[pos + 1] > depths[pos]);
    if has_child {
        return Some(ordered_agents[pos].pane_id.clone());
    }
    let mut cursor = pos;
    while cursor > 0 && depths[pos] > 0 {
        cursor -= 1;
        if ordered_agents[cursor].workspace_id != target_ws {
            break;
        }
        if depths[cursor] < depths[pos] {
            return Some(ordered_agents[cursor].pane_id.clone());
        }
    }
    None
}
