// Derived from herdr src/client/shell/tabs.rs (Apache-2.0).

//! Right-aligned tab bar layout: optional custom status segments and the
//! focused pane's VT mouse-tracking badge.

use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Modifier, Style},
};

use super::render::{display_width, put_text};
use super::snapshot::ClientShellSnapshot;
use super::status::panel_contrast_fg;
use super::tabs::MIN_TAB_STRIP_WIDTH;

pub(super) struct TabBarRightLayout {
    pub(super) reserved: u16,
    pub(super) status: Option<Rect>,
    pub(super) badge: Option<(u16, String, super::mouse_badge::MouseBadgeState)>,
}

pub(super) fn tab_bar_right_layout(
    snapshot: &ClientShellSnapshot,
    area: Rect,
    mouse_badge: Option<super::mouse_badge::MouseBadgeSpec<'_>>,
) -> TabBarRightLayout {
    let right_budget = area.width.saturating_sub(MIN_TAB_STRIP_WIDTH);
    let mut reserved = 0u16;
    let badge = mouse_badge.and_then(|spec| {
        let max_badge = right_budget.saturating_sub(1);
        let label = super::mouse_badge::pick_tab_bar_label(spec, max_badge)?;
        let width = display_width(&label);
        let x = area.right().saturating_sub(width);
        reserved = width.saturating_add(1);
        Some((x, label, spec.state))
    });
    let status_width = tab_bar_status_width(snapshot);
    let status = if status_width > 0
        && area
            .width
            .saturating_sub(reserved)
            .saturating_sub(status_width.saturating_add(1))
            >= MIN_TAB_STRIP_WIDTH
    {
        let x = area
            .right()
            .saturating_sub(reserved)
            .saturating_sub(status_width);
        reserved = reserved.saturating_add(status_width.saturating_add(1));
        Some(Rect::new(x, area.y, status_width, 1))
    } else {
        None
    };
    TabBarRightLayout {
        reserved,
        status,
        badge,
    }
}

fn tab_bar_status_width(snapshot: &ClientShellSnapshot) -> u16 {
    let content = snapshot.tab_bar_right.iter().fold(0u16, |width, segment| {
        width.saturating_add(display_width(&segment.text))
    });
    let separators = snapshot.tab_bar_right.len().saturating_sub(1);
    content.saturating_add(
        display_width(&snapshot.tab_bar_right_separator)
            .saturating_mul(separators.min(u16::MAX as usize) as u16),
    )
}

pub(super) fn render_tab_bar_status_in(
    buffer: &mut Buffer,
    status: Rect,
    snapshot: &ClientShellSnapshot,
    palette: &super::palette::Palette,
) {
    let separator_width = display_width(&snapshot.tab_bar_right_separator);
    let mut x = status.x;
    for (index, segment) in snapshot.tab_bar_right.iter().enumerate() {
        if index > 0 && separator_width > 0 {
            put_text(
                buffer,
                x,
                status.y,
                separator_width,
                &snapshot.tab_bar_right_separator,
                Style::default().fg(palette.overlay0).bg(palette.panel_bg),
            );
            x = x.saturating_add(separator_width);
        }
        let width = display_width(&segment.text);
        let style = if segment.accent {
            Style::default()
                .fg(panel_contrast_fg(palette))
                .bg(palette.accent)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(palette.overlay1).bg(palette.panel_bg)
        };
        put_text(buffer, x, status.y, width, &segment.text, style);
        x = x.saturating_add(width);
    }
}
