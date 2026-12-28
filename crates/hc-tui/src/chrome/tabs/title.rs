// Derived from herdr src/client/shell/tabs.rs (Apache-2.0).

use std::collections::BTreeMap;

use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Color, Modifier, Style},
};

use crate::{
    chrome::{
        ClientShellConfig,
        render::{MIN_TAB_WIDTH, display_width, put_text},
        snapshot::{ClientShellSnapshot, ClientShellTab},
        status::{AgentStatus, panel_contrast_fg, status_color, status_icon},
        terminal_id::{fit_single_pane_tab_label, tab_display_label},
    },
    config::StatusIndicatorStyle,
    structure::TabLayout,
};

pub(super) struct TabTitle {
    label: String,
    label_width: u16,
    short_id: Option<String>,
    badge: Option<(&'static str, Color)>,
}

impl TabTitle {
    pub(super) fn new(
        tab: &ClientShellTab,
        snapshot: &ClientShellSnapshot,
        layouts: Option<&BTreeMap<String, TabLayout>>,
        config: &ClientShellConfig,
    ) -> Self {
        let (label, short_id) = tab_display_label(tab, snapshot, layouts, config.show_terminal_id);
        let badge = (config.tab_status_indicators && tab.agent_status != AgentStatus::Unknown)
            .then(|| {
                (
                    status_icon(tab.agent_status, config.status_indicators),
                    status_color(tab.agent_status, &config.palette),
                )
            });
        Self {
            label_width: display_width(&label),
            label,
            short_id,
            badge,
        }
    }

    pub(super) fn desired_width(&self) -> u16 {
        self.label_width
            .saturating_add(self.badge.map_or(0, |(icon, _)| display_width(icon) + 1))
            .saturating_add(4)
            .max(MIN_TAB_WIDTH)
    }

    pub(super) fn render(
        &self,
        buffer: &mut Buffer,
        rect: Rect,
        tab: &ClientShellTab,
        config: &ClientShellConfig,
        (mut left, mut right): (u16, u16),
    ) {
        let palette = &config.palette;
        let style = if tab.focused {
            let base = Style::default()
                .fg(panel_contrast_fg(palette))
                .bg(palette.accent);
            if tab.custom_label {
                base.add_modifier(Modifier::BOLD)
            } else {
                base
            }
        } else if tab.custom_label {
            Style::default().fg(palette.overlay1).bg(palette.surface0)
        } else {
            Style::default().fg(palette.overlay0).bg(palette.surface0)
        };
        let title_width = rect.width.saturating_sub(left + right);
        // Leave room for at least the first title cell, or the ID and zoom
        // suffix if enabled, before displaying the badge in a clipped tab.
        let min_label_width = self
            .short_id
            .as_deref()
            .map_or(1, |id| display_width(id) + if tab.zoomed { 5 } else { 3 });
        let badge = self
            .badge
            .filter(|(icon, _)| title_width >= display_width(icon) + 1 + min_label_width);
        if self.short_id.is_none() && badge.is_none() {
            (left, right) = (0, 0);
        }
        let badge_width = badge.map_or(0, |(icon, _)| display_width(icon) + 1);
        let available = rect.width.saturating_sub(left + right + badge_width);
        let label = if let Some(id) = self.short_id.as_deref() {
            fit_single_pane_tab_label(tab, &self.label, id, available)
        } else {
            self.label.as_str().into()
        };
        let padding = available.saturating_sub(display_width(&label));
        let x = rect.x + left + padding / 2;

        put_text(
            buffer,
            rect.x,
            rect.y,
            rect.width,
            &" ".repeat(rect.width.into()),
            style,
        );
        if let Some((icon, color)) = badge {
            // Symbols distinguish statuses by shape; Dots need their status
            // color, which can blend into the focused tab's accent background.
            let badge_style =
                if tab.focused && config.status_indicators == StatusIndicatorStyle::Symbols {
                    style
                } else {
                    style.fg(color).bg(palette.surface0)
                };
            put_text(buffer, x, rect.y, badge_width - 1, icon, badge_style);
        }
        put_text(buffer, x + badge_width, rect.y, available, &label, style);
    }
}
