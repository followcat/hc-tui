//! hc-tui only: `[ui] show_terminal_id` formatting and authoritative tab-pane
//! membership helpers shared across the desktop tab bar, pane top borders, and
//! pane mouse-tracking badge width calculations.

use std::collections::BTreeMap;

use super::snapshot::ClientShellSnapshot;
use super::text::{display_width, take_prefix_width, truncate_end};

/// Strip any `<machine>/` prefix from a terminal address (`host-b/t3p` -> `t3p`).
pub(crate) fn short_terminal_id(address: &str) -> &str {
    let trimmed = address.trim();
    trimmed.split_once('/').map_or(trimmed, |(_, id)| id)
}

/// Authoritative pane membership classification for one tab, shared by both
/// the desktop tab bar and pane border rendering.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TabPaneMembership {
    Empty,
    Single(String),
    Multi,
}

/// Classify a tab's pane membership from its layout tree when available,
/// falling back to resolved `snapshot.panes` when no layout tree is present.
pub(crate) fn tab_pane_membership(
    snapshot: &ClientShellSnapshot,
    layouts: Option<&BTreeMap<String, crate::structure::TabLayout>>,
    workspace_id: &str,
    tab_id: &str,
) -> TabPaneMembership {
    if let Some(root) = layouts
        .and_then(|map| map.get(tab_id))
        .and_then(|tab| tab.root.as_ref())
    {
        let mut terminals = root.terminals().into_iter();
        return match (terminals.next(), terminals.next()) {
            (None, _) => TabPaneMembership::Empty,
            (Some(only), None) => TabPaneMembership::Single(only),
            (Some(_), Some(_)) => TabPaneMembership::Multi,
        };
    }

    let mut panes = snapshot
        .panes
        .iter()
        .filter(|pane| pane.workspace_id == workspace_id && pane.tab_id == tab_id);
    match (panes.next(), panes.next()) {
        (None, _) => TabPaneMembership::Empty,
        (Some(only), None) => TabPaneMembership::Single(only.pane_id.clone()),
        (Some(_), Some(_)) => TabPaneMembership::Multi,
    }
}

/// Format an optional label with an appended `·(<id>)` suffix (plus an
/// optional `trailing` marker such as `" Z"` for zoomed single-pane tabs)
/// inside `max_width` display columns.
///
/// When `label` plus `·(<id>)<trailing>` exceeds `max_width`, the leading
/// label is truncated with `…` whenever at least one character of `label`
/// fits before `…` alongside the intact suffix; otherwise this falls back to
/// `<id><trailing>` (truncated from the end only if the fallback itself
/// exceeds `max_width`).
pub(crate) fn format_with_terminal_id(
    label: Option<&str>,
    id: &str,
    trailing: &str,
    max_width: usize,
) -> String {
    if max_width == 0 {
        return String::new();
    }
    let id = id.trim();
    let label = label.map(str::trim).filter(|s| !s.is_empty());
    if id.is_empty() {
        return match label {
            Some(l) if trailing.is_empty() => truncate_end(l, max_width),
            Some(l) => truncate_end(&format!("{l}{trailing}"), max_width),
            None => truncate_end(trailing.trim_start(), max_width),
        };
    }

    let fallback = if trailing.is_empty() {
        id.to_owned()
    } else {
        format!("{id}{trailing}")
    };
    let Some(l) = label else {
        return truncate_end(&fallback, max_width);
    };

    let suffix = format!("·({id}){trailing}");
    let suffix_width = display_width(&suffix);
    if display_width(l) + suffix_width <= max_width {
        return format!("{l}{suffix}");
    }

    let prefix_budget = max_width.saturating_sub(suffix_width);
    if prefix_budget >= 2 {
        let prefix = take_prefix_width(l, prefix_budget - 1);
        if !prefix.is_empty() {
            return format!("{prefix}…{suffix}");
        }
    }

    truncate_end(&fallback, max_width)
}

/// Render the full unclipped desktop tab label for `tab`, appending
/// `·(<short_id>)` (before `" Z"` when zoomed) when `show_terminal_id` is
/// enabled and the tab is classified as single-pane.
///
/// Returns `(full_label, single_pane_short_id)`.
pub(crate) fn tab_display_label(
    tab: &super::snapshot::ClientShellTab,
    snapshot: &ClientShellSnapshot,
    layouts: Option<&BTreeMap<String, crate::structure::TabLayout>>,
    show_terminal_id: bool,
) -> (String, Option<String>) {
    let trailing = if tab.zoomed { " Z" } else { "" };
    if show_terminal_id
        && let TabPaneMembership::Single(pane_id) =
            tab_pane_membership(snapshot, layouts, &tab.workspace_id, &tab.tab_id)
    {
        let short = short_terminal_id(&pane_id);
        if !short.is_empty() {
            return (
                format!("{}·({short}){trailing}", tab.label),
                Some(short.to_owned()),
            );
        }
    }
    (format!("{}{trailing}", tab.label), None)
}

/// Format a single-pane tab's padded cell string inside `width` while
/// reserving `left_reserved` / `right_reserved` edge cells for tab-bar
/// overflow ellipses and preserving `·(<id>)` (plus `" Z"` when zoomed)
/// under narrow-width clipping.
pub(crate) fn format_single_pane_tab_cell(
    tab: &super::snapshot::ClientShellTab,
    full_label: &str,
    short_id: &str,
    width: u16,
    left_reserved: u16,
    right_reserved: u16,
) -> String {
    let safe_width = width.saturating_sub(left_reserved.saturating_add(right_reserved));
    let trailing = if tab.zoomed { " Z" } else { "" };
    let fitted = if display_width(full_label) <= usize::from(safe_width) {
        full_label.to_owned()
    } else {
        format_with_terminal_id(
            Some(&tab.label),
            short_id,
            trailing,
            usize::from(safe_width),
        )
    };
    let fitted_width = display_width(&fitted).min(usize::from(safe_width)) as u16;
    let padding = safe_width.saturating_sub(fitted_width);
    let left_pad = left_reserved.saturating_add(padding / 2);
    let right_pad = right_reserved.saturating_add(padding.saturating_sub(padding / 2));
    format!(
        "{empty:left$}{fitted}{empty:right$}",
        empty = "",
        left = usize::from(left_pad),
        right = usize::from(right_pad),
    )
}

/// Structured pane top-border title shared by border drawing and right-aligned
/// mouse-tracking badge width reservation.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct PaneBorderTitle {
    pub label: Option<String>,
    pub terminal_id: Option<String>,
}

impl PaneBorderTitle {
    #[cfg(test)]
    pub(crate) fn from_label(label: Option<String>) -> Self {
        Self {
            label,
            terminal_id: None,
        }
    }

    /// Format the padded border title (`" <text> "`) for a pane of `pane_width`
    /// cells, returning `None` when `pane_width <= 4` or nothing is present.
    pub(crate) fn format(&self, pane_width: u16) -> Option<String> {
        if pane_width <= 4 {
            return None;
        }
        let budget = pane_width.saturating_sub(4) as usize;
        match self
            .terminal_id
            .as_deref()
            .map(str::trim)
            .filter(|id| !id.is_empty())
        {
            None => {
                let label = self.label.as_deref()?.trim();
                if label.is_empty() {
                    return None;
                }
                Some(format!(" {} ", truncate_end(label, budget)))
            }
            Some(id) => {
                let text = format_with_terminal_id(self.label.as_deref(), id, "", budget);
                (!text.is_empty()).then(|| format!(" {text} "))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chrome::snapshot::ClientShellPane;
    use crate::structure::{TabLayout, Tree};

    fn empty_snapshot(panes: Vec<ClientShellPane>) -> ClientShellSnapshot {
        ClientShellSnapshot {
            boot_id: "1".into(),
            revision: 1,
            focused_workspace_id: Some("ws1".into()),
            focused_tab_id: Some("tab1".into()),
            focused_pane_id: panes.first().map(|p| p.pane_id.clone()),
            tab_bar_right: Vec::new(),
            tab_bar_right_separator: String::new(),
            agent_order: Vec::new(),
            agent_view_label: None,
            workspaces: Vec::new(),
            tabs: Vec::new(),
            panes,
            agents: Vec::new(),
            commands: Vec::new(),
        }
    }

    fn pane(id: &str) -> ClientShellPane {
        ClientShellPane {
            pane_id: id.into(),
            workspace_id: "ws1".into(),
            tab_id: "tab1".into(),
            label: None,
            cwd: None,
            foreground_cwd: None,
            focused: false,
            right_click_passthrough: false,
        }
    }

    #[test]
    fn short_terminal_id_strips_remote_machine_prefix() {
        assert_eq!(short_terminal_id("t1"), "t1");
        assert_eq!(short_terminal_id("t3p"), "t3p");
        assert_eq!(short_terminal_id("host-b/t3p"), "t3p");
        assert_eq!(short_terminal_id("  host-a/t7  "), "t7");
    }

    #[test]
    fn format_with_terminal_id_handles_empty_titles_and_zoom_suffix() {
        assert_eq!(format_with_terminal_id(None, "t3p", "", 20), "t3p");
        assert_eq!(format_with_terminal_id(Some("   "), "t3p", "", 20), "t3p");
        assert_eq!(
            format_with_terminal_id(Some("fix login"), "t3p", "", 20),
            "fix login·(t3p)"
        );
        assert_eq!(
            format_with_terminal_id(Some("zsh"), "t1", " Z", 20),
            "zsh·(t1) Z"
        );
        assert_eq!(
            format_with_terminal_id(Some("long-tab-name"), "t1", " Z", 10),
            "lo…·(t1) Z"
        );
        assert_eq!(
            format_with_terminal_id(Some("long-tab-name"), "t1", " Z", 9),
            "l…·(t1) Z"
        );
        assert_eq!(
            format_with_terminal_id(Some("long-tab-name"), "t1", " Z", 8),
            "t1 Z"
        );
        assert_eq!(format_with_terminal_id(Some("zsh"), "t1", " Z", 0), "");
    }

    #[test]
    fn pane_border_title_exact_ascii_and_cjk_thresholds_and_narrow_widths() {
        let ascii = PaneBorderTitle {
            label: Some("fix login".into()),
            terminal_id: Some("t3p".into()),
        };
        for width in 0..=4 {
            assert_eq!(ascii.format(width), None, "width {width} must omit title");
        }
        assert_eq!(ascii.format(5).as_deref(), Some(" … "));
        assert_eq!(ascii.format(6).as_deref(), Some(" t… "));
        assert_eq!(ascii.format(7).as_deref(), Some(" t3p "));
        // budget = 7 => prefix_budget = 1 => fallback to bare id
        assert_eq!(ascii.format(11).as_deref(), Some(" t3p "));
        // budget = 8 => prefix_budget = 2 => "f…·(t3p)"
        assert_eq!(ascii.format(12).as_deref(), Some(" f…·(t3p) "));
        assert_eq!(ascii.format(24).as_deref(), Some(" fix login·(t3p) "));

        let cjk = PaneBorderTitle {
            label: Some("模块组织".into()),
            terminal_id: Some("t3p".into()),
        };
        // budget = 8 => prefix_budget = 2 => leading 2-col '模' cannot fit in 1 col => bare id
        assert_eq!(cjk.format(12).as_deref(), Some(" t3p "));
        // budget = 9 => prefix_budget = 3 => '模' (2 cols) + '…' (1 col) + '·(t3p)' (6 cols)
        assert_eq!(cjk.format(13).as_deref(), Some(" 模…·(t3p) "));
        assert_eq!(cjk.format(20).as_deref(), Some(" 模块组织·(t3p) "));
    }

    #[test]
    fn pane_border_title_without_terminal_id_matches_reference_behavior() {
        assert_eq!(
            PaneBorderTitle::from_label(Some(" pane-b ".into()))
                .format(20)
                .as_deref(),
            Some(" pane-b ")
        );
        assert_eq!(
            PaneBorderTitle::from_label(Some("abcdef".into()))
                .format(8)
                .as_deref(),
            Some(" abc… ")
        );
        assert_eq!(
            PaneBorderTitle::from_label(Some("模块组织".into()))
                .format(8)
                .as_deref(),
            Some(" 模… ")
        );
        assert_eq!(
            PaneBorderTitle::from_label(Some("x".into())).format(4),
            None
        );
    }

    #[test]
    fn tab_pane_membership_prefers_layout_root_including_partially_missing_inventory() {
        // Only t1 is resolved in snapshot.panes, while the layout root holds t1 + t2.
        let snap = empty_snapshot(vec![pane("t1")]);
        assert_eq!(
            tab_pane_membership(&snap, None, "ws1", "tab1"),
            TabPaneMembership::Single("t1".into())
        );

        let mut layouts = BTreeMap::new();
        layouts.insert(
            "tab1".into(),
            TabLayout {
                root: Some(Tree::split(Tree::pane("t1"), Tree::pane("t2"), false, 0.5)),
                ..Default::default()
            },
        );
        assert_eq!(
            tab_pane_membership(&snap, Some(&layouts), "ws1", "tab1"),
            TabPaneMembership::Multi
        );

        layouts.insert(
            "tab1".into(),
            TabLayout {
                root: Some(Tree::pane("host-b/t3p")),
                ..Default::default()
            },
        );
        assert_eq!(
            tab_pane_membership(&snap, Some(&layouts), "ws1", "tab1"),
            TabPaneMembership::Single("host-b/t3p".into())
        );
    }
}
