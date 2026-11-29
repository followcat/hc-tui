// Derived from herdr src/client/shell/agent_sidebar.rs (Apache-2.0).

use std::collections::HashMap;

use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Modifier, Style},
    text::Line,
    widgets::{Paragraph, Widget},
};

use super::agent_worker_names::{WorkerNaming, worker_naming};
use super::agents::ordered_agent_pane_ids;
use super::render::put_text;
use super::snapshot::ClientShellSnapshot;
use super::spans::resolved_token_spans;
use super::status::{AgentStatus, status_color, status_icon, status_text};
use super::tokens::{self, ResolvedToken, ResolvedTokenKind};

pub(crate) struct AgentRow {
    pub pane_id: String,
    pub status: AgentStatus,
    pub focused: bool,
    pub rows: Vec<Vec<ResolvedToken>>,
    /// The tree lines to the row's left, outermost level first: one entry
    /// per nesting level under the row of the terminal this agent was
    /// started from, `true` when a later sibling follows at that level.
    /// Empty for an ordinary row. See `agent_nesting::levels_by_group`.
    pub levels: Vec<bool>,
}

#[cfg(test)]
impl AgentRow {
    /// The nesting depth: 0 for an ordinary row.
    pub(crate) fn depth(&self) -> usize {
        self.levels.len()
    }
}

/// One entry of the agents panel: an agent, or (grouped by space) the
/// name of the space whose agents follow, as the Herdr app's grouped
/// agents list heads each group.
pub(crate) enum PanelRow {
    /// A space header; `gap` puts a blank line above every group but the first.
    Space {
        label: String,
        workspace_id: String,
        gap: bool,
        /// The space's agents are folded away.
        collapsed: bool,
    },
    Agent(AgentRow),
}

impl PanelRow {
    pub(super) fn lines(&self) -> usize {
        match self {
            PanelRow::Space { gap, .. } => 1 + usize::from(*gap),
            PanelRow::Agent(row) => row.rows.len(),
        }
    }
}

/// The panel's entries. With `agent_panel_space_headers` on, sorted by
/// space and not filtered to a view, a header with the space's name opens
/// each run of that space's agents, and a space in `folded` keeps only
/// its header. Otherwise the list stays flat: the reference's space order
/// has no headers, and by priority one space's agents are spread.
///
/// With worker nesting on, a panel sorted by space and not filtered also
/// nests a worker's row under its parent's, headers or not
/// (`agent_panel_nests_workers`).
pub(crate) fn panel_rows(
    snapshot: &ClientShellSnapshot,
    config: &super::ClientShellConfig,
    folded: &std::collections::HashSet<String>,
) -> Vec<PanelRow> {
    let view_label = snapshot.agent_view_label.as_deref();
    let grouped = super::agent_folds::agent_panel_grouped(config, view_label);
    let mut rows = Vec::new();
    let mut current: Option<&str> = None;
    let ordered = ordered_agent_pane_ids(snapshot, config.agent_panel_sort);
    let levels = if super::agent_folds::agent_panel_nests_workers(config, view_label) {
        grouped_levels(snapshot, &ordered)
    } else {
        vec![Vec::new(); ordered.len()]
    };
    for (pane_id, levels) in ordered.into_iter().zip(levels) {
        let Some(mut row) = agent_row(snapshot, &pane_id, config, None) else {
            continue;
        };
        row.levels = levels;
        let mut hidden = false;
        if grouped {
            let workspace = snapshot
                .agents
                .iter()
                .find(|agent| agent.pane_id == pane_id)
                .and_then(|agent| {
                    snapshot
                        .workspaces
                        .iter()
                        .find(|workspace| workspace.workspace_id == agent.workspace_id)
                });
            if let Some(workspace) = workspace {
                let collapsed = folded.contains(&workspace.workspace_id);
                if current != Some(workspace.workspace_id.as_str()) {
                    rows.push(PanelRow::Space {
                        label: workspace.label.clone(),
                        workspace_id: workspace.workspace_id.clone(),
                        gap: current.is_some(),
                        collapsed,
                    });
                    current = Some(workspace.workspace_id.as_str());
                }
                hidden = collapsed;
            }
        }
        if !hidden {
            rows.push(PanelRow::Agent(row));
        }
    }
    rows
}

/// The tree lines of each of `ordered` (pane ids in display order) under
/// the space it belongs to. A pane without an agent row or space would be
/// skipped by the panel, so it also breaks any nesting around it.
fn grouped_levels(snapshot: &ClientShellSnapshot, ordered: &[String]) -> Vec<Vec<bool>> {
    let rows = ordered
        .iter()
        .map(|pane_id| {
            let agent = snapshot
                .agents
                .iter()
                .find(|agent| agent.pane_id == *pane_id);
            (
                agent.map(|agent| agent.workspace_id.as_str()),
                pane_id.as_str(),
                agent.and_then(|agent| agent.parent.as_deref()),
            )
        })
        .collect::<Vec<_>>();
    super::agent_nesting::levels_by_group(&rows)
}

/// A space header: a fold chevron and the space's name, dim, on the
/// panel's last line of the entry (the first line is the blank gap when
/// there is one). Returns the label line's rect, or `None` when the entry
/// was cut off before it.
pub(super) fn render_space_header(
    buffer: &mut Buffer,
    rect: Rect,
    (label, collapsed): (&str, bool),
    gap: bool,
    config: &super::ClientShellConfig,
) -> Option<Rect> {
    let y = rect.y + u16::from(gap);
    if y >= rect.bottom() {
        return None;
    }
    let style = Style::default()
        .fg(config.palette.overlay0)
        .add_modifier(Modifier::DIM);
    let chevron = if collapsed { '▸' } else { '▾' };
    put_text(
        buffer,
        rect.x,
        y,
        rect.width,
        &format!(" {chevron} {label}"),
        style,
    );
    Some(Rect::new(rect.x, y, rect.width, 1))
}

pub(crate) fn agent_row(
    snapshot: &ClientShellSnapshot,
    pane_id: &str,
    config: &super::ClientShellConfig,
    machine: Option<&str>,
) -> Option<AgentRow> {
    let agent = snapshot
        .agents
        .iter()
        .find(|agent| agent.pane_id == pane_id)?;
    let workspace = snapshot
        .workspaces
        .iter()
        .find(|workspace| workspace.workspace_id == agent.workspace_id)?;
    let tab = snapshot.tabs.iter().find(|tab| tab.tab_id == agent.tab_id);
    let pane = snapshot
        .panes
        .iter()
        .find(|pane| pane.pane_id == agent.pane_id);
    let tab_count = snapshot
        .tabs
        .iter()
        .filter(|candidate| candidate.workspace_id == agent.workspace_id)
        .count();
    let tab_label = tab
        .filter(|tab| tab_count > 1 || tab.custom_label)
        .map(|tab| tab.label.as_str());
    let labels = agent
        .state_labels
        .iter()
        .cloned()
        .collect::<HashMap<_, _>>();
    let tokens = agent.tokens.iter().cloned().collect::<HashMap<_, _>>();
    let state_text = labels
        .get(status_text(agent.agent_status))
        .map(String::as_str)
        .unwrap_or_else(|| sidebar_status_text(agent.agent_status));
    let canonical_agent = agent
        .agent
        .as_deref()
        .and_then(super::detect::parse_agent_label);
    // A hidden worker's row reads as the worker's own name, as the Herdr app
    // shows it, whether the row is nested or flat: its workspace and tab are
    // its parent's, so the name takes the slot that would show them.
    let naming = if agent.worker_popup {
        let own_name = agent.name.as_deref().filter(|name| !name.trim().is_empty());
        worker_naming(
            config.agents.rows_for_agent(canonical_agent),
            own_name,
            &agent.pane_id,
        )
    } else {
        WorkerNaming::default()
    };
    // A worker's name never reaches the agent token except through its own
    // slot: shown in another slot already, it is not repeated here.
    let agent_label = naming.agent.or_else(|| {
        let name = agent.name.as_deref().filter(|_| !agent.worker_popup);
        agent
            .display_agent
            .as_deref()
            .or(name)
            .or(agent.agent.as_deref())
            .or(agent.title.as_deref())
    });
    let rows = tokens::agent_rows(
        &config.agents,
        tokens::AgentTokenContext {
            machine,
            workspace: naming.workspace.unwrap_or(&workspace.label),
            tab: tab_label.filter(|_| !naming.hide_tab),
            pane: naming.pane_and_titles.or_else(|| {
                agent
                    .title
                    .as_deref()
                    .or_else(|| pane.and_then(|pane| pane.label.as_deref()))
            }),
            agent_label,
            terminal_title: naming.pane_and_titles.or(agent.terminal_title.as_deref()),
            terminal_title_stripped: naming
                .pane_and_titles
                .or(agent.terminal_title_stripped.as_deref()),
            canonical_agent,
            tokens: &tokens,
        },
        state_text,
    );
    Some(AgentRow {
        pane_id: agent.pane_id.clone(),
        status: agent.agent_status,
        focused: agent.focused,
        rows,
        levels: Vec::new(),
    })
}

pub(crate) fn render_agent_row(
    buffer: &mut Buffer,
    rect: Rect,
    row: &AgentRow,
    config: &super::ClientShellConfig,
) {
    let palette = &config.palette;
    let row_style = if row.focused {
        Style::default().bg(palette.active_row_bg)
    } else {
        Style::default()
    };
    let name_style = if row.focused {
        Style::default()
            .fg(palette.text)
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default()
            .fg(palette.subtext0)
            .add_modifier(Modifier::BOLD)
    };
    let status_style = Style::default().fg(status_color(row.status, palette));
    let secondary = Style::default().fg(palette.overlay0);
    let icon = (
        status_icon(row.status, config.status_indicators),
        Style::default().fg(status_color(row.status, palette)),
    );
    let rows = if row.rows.is_empty() {
        vec![vec![ResolvedToken {
            kind: ResolvedTokenKind::StateIcon,
            style: Default::default(),
        }]]
    } else {
        row.rows.clone()
    };
    for (index, tokens) in rows.iter().take(rect.height as usize).enumerate() {
        // A nested row hangs under its parent's: the tree lines of its
        // levels come first, and the text starts where it would without them.
        let lines = super::agent_nesting::tree_lines(&row.levels, index == 0);
        let indent = 1 + lines.chars().count();
        let mut spans = vec![ratatui::text::Span::raw(" ")];
        if row.levels.is_empty() {
            // An ordinary row's indent stays unstyled, as before nesting.
            spans.push(ratatui::text::Span::raw(lines));
        } else {
            spans.push(ratatui::text::Span::styled(lines, secondary));
        }
        spans.extend(resolved_token_spans(
            tokens,
            icon,
            status_style,
            name_style,
            secondary,
            secondary,
            palette,
            rect.width.saturating_sub(indent as u16) as usize,
        ));
        Paragraph::new(Line::from(spans)).style(row_style).render(
            Rect::new(rect.x, rect.y + index as u16, rect.width, 1),
            buffer,
        );
    }
}

fn sidebar_status_text(status: AgentStatus) -> &'static str {
    match status {
        AgentStatus::Blocked => "blocked",
        AgentStatus::Done => "done",
        AgentStatus::Working => "working",
        AgentStatus::Waiting => "waiting",
        AgentStatus::Idle | AgentStatus::Unknown => "idle",
    }
}
