//! Subtree-aware `idle` group partitioning and section emission for the
//! sidebar agents panel.

use super::agent_folds::AgentFolds;
use super::agent_helper_folds::{FoldInput, FoldedEntry, emit_group};
use super::status::AgentStatus;

/// Split ordered panel items into main-section indices and trailing `idle`
/// group indices, preserving depth-0 subtree boundaries when `nest` is true.
pub(super) fn partition_idle_subtrees(
    items: &[FoldInput<'_>],
    raw_depths: &[usize],
    nest: bool,
) -> (Vec<usize>, Vec<usize>) {
    let mut main_indices = Vec::new();
    let mut idle_indices = Vec::new();
    let mut cursor = 0;
    while cursor < items.len() {
        let start = cursor;
        let ep = &items[start].endpoint_id;
        let ws = items[start].workspace_id;
        cursor += 1;
        if nest {
            while cursor < items.len()
                && items[cursor].endpoint_id == *ep
                && items[cursor].workspace_id == ws
                && raw_depths[cursor] > 0
            {
                cursor += 1;
            }
        }
        if items[start..cursor]
            .iter()
            .all(|item| item.status == AgentStatus::Idle)
        {
            idle_indices.extend(start..cursor);
        } else {
            main_indices.extend(start..cursor);
        }
    }
    (main_indices, idle_indices)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn emit_main_section(
    items: &[FoldInput<'_>],
    indices: &[usize],
    raw_depths: &[usize],
    grouped: bool,
    nest: bool,
    fold_helpers: bool,
    folds: &AgentFolds<'_>,
    out: &mut Vec<FoldedEntry>,
) {
    let mut seen_space = false;
    let mut cursor = 0;
    while cursor < indices.len() {
        let first = &items[indices[cursor]];
        let run_end = next_group_end(items, indices, cursor);
        let run = &indices[cursor..run_end];
        let mut collapsed = false;
        if grouped && let Some(label) = first.space_label {
            collapsed = folds.is_folded(&first.endpoint_id, first.workspace_id);
            let contains_focused = collapsed && run.iter().any(|&idx| items[idx].focused);
            out.push(FoldedEntry::Space {
                endpoint_id: first.endpoint_id.clone(),
                workspace_id: first.workspace_id.to_owned(),
                label: label.to_owned(),
                gap: seen_space,
                collapsed,
                contains_focused,
            });
            seen_space = true;
        }
        if !collapsed {
            emit_group(items, run, raw_depths, nest, fold_helpers, folds, out);
        }
        cursor = run_end;
    }
}

pub(super) fn emit_runs(
    items: &[FoldInput<'_>],
    indices: &[usize],
    raw_depths: &[usize],
    nest: bool,
    fold_helpers: bool,
    folds: &AgentFolds<'_>,
    out: &mut Vec<FoldedEntry>,
) {
    let mut cursor = 0;
    while cursor < indices.len() {
        let run_end = next_group_end(items, indices, cursor);
        emit_group(
            items,
            &indices[cursor..run_end],
            raw_depths,
            nest,
            fold_helpers,
            folds,
            out,
        );
        cursor = run_end;
    }
}

fn next_group_end(items: &[FoldInput<'_>], indices: &[usize], start: usize) -> usize {
    let ep = &items[indices[start]].endpoint_id;
    let ws = items[indices[start]].workspace_id;
    let mut end = start + 1;
    while end < indices.len() {
        let candidate = &items[indices[end]];
        if candidate.endpoint_id != *ep || candidate.workspace_id != ws {
            break;
        }
        end += 1;
    }
    end
}
