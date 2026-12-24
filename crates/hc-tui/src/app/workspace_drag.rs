// Derived from herdr src/client/shell/mouse.rs (Apache-2.0).
//! Reordering workspaces by dragging their rows in the expanded sidebar.
use super::App;
use super::mouse::{ChromeDrag, WorkspacePress};
use crate::chrome::sidebar_render::{workspace_blocks, workspace_entries};
use crate::chrome::snapshot::ClientEndpointId;
use crate::chrome::workspace::WorkspaceEntry;
use crate::operations::{Action, SpaceMove};
use ratatui::layout::Rect;
use std::collections::HashSet;
use std::ops::Range;

/// Where a dragged workspace lands: in front of block `index` of
/// `workspace_blocks`, or at the end when there is no such block. `row` is
/// the line that shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct WorkspaceDrop {
    pub index: usize,
    pub row: u16,
}

impl App {
    /// Follow the pointer. The first cell of movement over a place the pressed
    /// workspace can go to turns the press into a drag.
    pub(super) fn drag_workspace(&mut self, point: (u16, u16)) {
        let Some(press) = &self.workspace_press else {
            return;
        };
        let dragging = matches!(self.chrome_drag, Some(ChromeDrag::Workspace { .. }));
        if !dragging && point == (press.start_column, press.start_row) {
            return;
        }
        let drop = self.workspace_drop_at(press, point);
        if dragging || drop.is_some() {
            self.chrome_drag = Some(ChromeDrag::Workspace { drop });
        }
    }

    /// Finish a drag at `point`; whether that asked for a new order.
    pub(super) fn drop_workspace(&mut self, press: &WorkspacePress, point: (u16, u16)) -> bool {
        let Some(drop) = self.workspace_drop_at(press, point) else {
            return false;
        };
        let Some(snapshot) = self.endpoint_snapshot(&press.endpoint_id) else {
            return false;
        };
        let blocks = workspace_blocks(snapshot);
        let Some(from) = blocks
            .iter()
            .position(|block| block.contains(&press.workspace_id))
        else {
            return false;
        };
        if drop.index == from || drop.index == from + 1 {
            return false;
        }
        let action = Action::MoveSpaces(SpaceMove {
            machine: self.workspace_machine_in(Some(&press.endpoint_id), &press.workspace_id),
            moved: blocks[from].clone(),
            before: blocks.get(drop.index).cloned().unwrap_or_default(),
            known: blocks,
        });
        self.submit_action(action);
        true
    }

    /// The slot nearest to the pointer's row, in the section of the pressed
    /// workspace's own machine. `None` outside that section, beside the
    /// sidebar, and for a worktree row, which only moves with its checkout.
    fn workspace_drop_at(
        &self,
        press: &WorkspacePress,
        (column, pointer): (u16, u16),
    ) -> Option<WorkspaceDrop> {
        let body = self.hit_map.workspace_body;
        if self.shell_state.sidebar_collapsed
            || body.is_empty()
            || !(body.x..body.right()).contains(&column)
            || !self.machine_section(&press.endpoint_id).contains(&pointer)
        {
            return None;
        }
        let snapshot = self.endpoint_snapshot(&press.endpoint_id)?;
        let unfolded = HashSet::new();
        let folded = match &press.endpoint_id {
            ClientEndpointId::Local => Some(&self.shell_state.collapsed_groups),
            remote => self.shell_state.remote_collapsed_groups.get(remote),
        };
        let entries = workspace_entries(snapshot, folded.unwrap_or(&unfolded));
        let id = |entry: &WorkspaceEntry| &snapshot.workspaces[entry.index].workspace_id;
        if !entries
            .iter()
            .any(|entry| id(entry) == &press.workspace_id && !entry.indented)
        {
            return None;
        }

        let blocks = workspace_blocks(snapshot);
        let own = self
            .hit_map
            .workspaces
            .iter()
            .filter(|hit| hit.endpoint_id == press.endpoint_id);
        let in_front = own.clone().filter_map(|hit| {
            let index = blocks
                .iter()
                .position(|block| block.first() == Some(&hit.workspace_id))?;
            let row = hit.rect.y.saturating_sub(1);
            Some((row, WorkspaceDrop { index, row }))
        });
        // The list may be cut inside a repository; nothing lands there.
        let last = own.clone().next_back()?;
        let behind = blocks
            .iter()
            .position(|block| block.contains(&last.workspace_id))
            .filter(|index| {
                let mut shown = entries.iter().map(id);
                shown.rfind(|id| blocks[*index].contains(id)) == Some(&last.workspace_id)
            })
            .and_then(|index| self.slot_under(&press.endpoint_id, index + 1));
        in_front
            .chain(behind)
            .min_by_key(|(row, _)| row.abs_diff(pointer))
            .map(|(_, drop)| drop)
    }

    /// The rows that belong to `endpoint`: from its heading down to the next
    /// one or the end of the list area. Without a heading in view, scrolled
    /// off or never drawn, they start at the row over the list.
    fn machine_section(&self, endpoint: &ClientEndpointId) -> Range<u16> {
        let body = self.hit_map.workspace_body;
        let machines = &self.hit_map.machines;
        let heading = machines
            .iter()
            .find(|hit| &hit.endpoint_id == endpoint)
            .map(|hit| hit.rect.y);
        let end = machines
            .iter()
            .map(|hit| hit.rect.y)
            .filter(|y| heading.is_none_or(|own| *y > own))
            .fold(body.bottom(), u16::min);
        heading.unwrap_or(body.y.saturating_sub(1))..end
    }

    /// The slot under the last visible row of `endpoint`, with the row its
    /// distance to the pointer is measured from: where the slot in front of a
    /// next workspace would be, or the section's last row if that is nearer.
    /// It is drawn in the blank line below if the section has one.
    fn slot_under(
        &self,
        endpoint: &ClientEndpointId,
        index: usize,
    ) -> Option<(u16, WorkspaceDrop)> {
        let bottom = self
            .sidebar_rows()
            .filter(|(_, id)| *id == endpoint)
            .map(|(rect, _)| rect.bottom())
            .max()?;
        let last = self.machine_section(endpoint).end.saturating_sub(1);
        let gap = if self.shell.compact_sidebar {
            0
        } else {
            self.shell.spaces.row_gap
        };
        let next = bottom.saturating_add(gap).saturating_sub(1).min(last);
        let row = next.max(bottom).min(last);
        Some((next, WorkspaceDrop { index, row }))
    }

    /// Every row of the workspace list with the machine it belongs to.
    fn sidebar_rows(&self) -> impl Iterator<Item = (Rect, &ClientEndpointId)> {
        let hits = &self.hit_map;
        let machines = hits.machines.iter().map(|hit| (hit.rect, &hit.endpoint_id));
        let workspaces = hits.workspaces.iter();
        let children = hits.extra.workspace_children.iter();
        machines
            .chain(workspaces.map(|hit| (hit.rect, &hit.endpoint_id)))
            .chain(children.map(|(rect, endpoint, _)| (*rect, endpoint)))
    }
}
