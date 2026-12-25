//! Visual indicator pill for terminal VT mouse tracking (`1000`/`1002`/`1003`).
//!
//! Shown only while the target terminal requests mouse reporting:
//! - `App`: prominent warm badge so users immediately notice mouse events go to the program.
//! - `Local`: calm muted badge showing mouse tracking is paused locally and one click resumes it.

use crossterm::event::{KeyCode, KeyModifiers};
use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Modifier, Style},
};

use super::palette::Palette;
use super::render::{display_width, put_text};
use super::status::panel_contrast_fg;
use crate::config::{BindingTrigger, LiveKeybindConfig, format_key_combo};

/// Visual state of a terminal's mouse-tracking indicator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MouseBadgeState {
    /// Program actively owns mouse events inside the terminal.
    App,
    /// Program requests mouse tracking, but hc-tui is bypassing it locally.
    Local,
}

/// Data needed to render the clickable tab-bar / mobile / fallback badge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct MouseBadgeSpec<'a> {
    pub state: MouseBadgeState,
    /// Compact shortcut label (e.g. `^B M` or `alt+m`), or `None` when unbound.
    pub shortcut: Option<&'a str>,
}

/// Format the first `toggle_mouse_tracking` binding into a tight pill hint
/// (`^B M` for the default `prefix+shift+m`, `alt+m` for a direct binding).
pub(crate) fn compact_shortcut_label(live: &LiveKeybindConfig) -> Option<String> {
    let binding = live.keybinds.toggle_mouse_tracking.bindings.first()?;
    match binding.trigger {
        BindingTrigger::Direct(combo) => Some(format_key_combo(combo)),
        BindingTrigger::Prefix(combo) => {
            let prefix = live
                .primary_prefix()
                .map(compact_prefix)
                .unwrap_or_else(|| "^B".to_owned());
            let rhs = compact_rhs(combo);
            Some(format!("{prefix} {rhs}"))
        }
    }
}

fn compact_prefix(combo: (KeyCode, KeyModifiers)) -> String {
    match combo {
        (KeyCode::Char(c), KeyModifiers::CONTROL) if c.is_ascii_alphabetic() => {
            format!("^{}", c.to_ascii_uppercase())
        }
        other => format_key_combo(other),
    }
}

fn compact_rhs(combo: (KeyCode, KeyModifiers)) -> String {
    match combo {
        (KeyCode::Char(c), KeyModifiers::SHIFT) if c.is_ascii_alphabetic() => {
            c.to_ascii_uppercase().to_string()
        }
        other => format_key_combo(other),
    }
}

/// Theme-aware style for the mouse-tracking badge.
pub(crate) fn badge_style(state: MouseBadgeState, palette: &Palette, emphasized: bool) -> Style {
    match (state, emphasized) {
        (MouseBadgeState::App, true) => Style::default()
            .fg(panel_contrast_fg(palette))
            .bg(palette.peach)
            .add_modifier(Modifier::BOLD),
        (MouseBadgeState::App, false) => Style::default().fg(palette.peach).bg(palette.panel_bg),
        (MouseBadgeState::Local, true) => Style::default()
            .fg(palette.teal)
            .bg(palette.surface0)
            .add_modifier(Modifier::BOLD),
        (MouseBadgeState::Local, false) => Style::default().fg(palette.teal).bg(palette.panel_bg),
    }
}

/// Pick the richest tab-bar / fallback label that fits within `max_width`.
pub(crate) fn pick_tab_bar_label(spec: MouseBadgeSpec<'_>, max_width: u16) -> Option<String> {
    let candidates: Vec<String> = match spec.state {
        MouseBadgeState::App => {
            let mut list = Vec::with_capacity(5);
            if let Some(shortcut) = spec.shortcut {
                list.push(format!(" ◉ MOUSE · app · {shortcut} "));
            }
            list.push(" ◉ MOUSE · app × ".to_owned());
            list.push(" ◉ MOUSE · app ".to_owned());
            list.push(" MOUSE × ".to_owned());
            list.push(" MOUSE ".to_owned());
            list
        }
        MouseBadgeState::Local => {
            let mut list = Vec::with_capacity(4);
            if let Some(shortcut) = spec.shortcut {
                list.push(format!(" ○ MOUSE · local · {shortcut} "));
            }
            list.push(" ○ MOUSE · local ".to_owned());
            list.push(" MOUSE · local ".to_owned());
            list.push(" LOCAL ".to_owned());
            list
        }
    };
    candidates
        .into_iter()
        .find(|label| display_width(label) <= max_width)
}

/// Pick a compact label for tight chrome (mobile header, split pane borders, popups).
pub(crate) fn pick_compact_label(state: MouseBadgeState, max_width: u16) -> Option<&'static str> {
    let candidates: &[&str] = match state {
        MouseBadgeState::App => &[" ◉ MOUSE × ", " MOUSE × ", " MOUSE "],
        MouseBadgeState::Local => &[" ○ LOCAL ", " LOCAL "],
    };
    candidates
        .iter()
        .copied()
        .find(|label| display_width(label) <= max_width)
}

/// Paint `label` at `(x, y)` using the badge palette style and return its hit rect.
pub(crate) fn render_badge(
    buffer: &mut Buffer,
    x: u16,
    y: u16,
    label: &str,
    state: MouseBadgeState,
    palette: &Palette,
    emphasized: bool,
) -> Rect {
    let width = display_width(label);
    if width == 0 || y >= buffer.area.bottom() || x >= buffer.area.right() {
        return Rect::default();
    }
    let clipped = width.min(buffer.area.right().saturating_sub(x));
    put_text(
        buffer,
        x,
        y,
        clipped,
        label,
        badge_style(state, palette, emphasized),
    );
    Rect::new(x, y, clipped, 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

    #[test]
    fn default_shortcut_formats_compactly() {
        let live = Config::default().live_keybinds();
        assert_eq!(compact_shortcut_label(&live).as_deref(), Some("^B M"));
    }

    #[test]
    fn direct_and_unbound_shortcuts_format_cleanly() {
        let dir = crate::test_support::TestDir::new("hctui-mouse-badge-key");
        let path = dir.join("config.toml");
        std::fs::write(&path, "[keys]\ntoggle_mouse_tracking = \"alt+m\"\n").unwrap();
        let live = crate::config::load(&path).config.live_keybinds();
        assert_eq!(compact_shortcut_label(&live).as_deref(), Some("alt+m"));

        std::fs::write(&path, "[keys]\ntoggle_mouse_tracking = []\n").unwrap();
        let live = crate::config::load(&path).config.live_keybinds();
        assert_eq!(compact_shortcut_label(&live), None);
    }

    #[test]
    fn tab_bar_label_steps_down_by_available_width() {
        let spec = MouseBadgeSpec {
            state: MouseBadgeState::App,
            shortcut: Some("^B M"),
        };
        assert_eq!(
            pick_tab_bar_label(spec, 30).as_deref(),
            Some(" ◉ MOUSE · app · ^B M ")
        );
        assert_eq!(
            pick_tab_bar_label(spec, 18).as_deref(),
            Some(" ◉ MOUSE · app × ")
        );
        assert_eq!(pick_tab_bar_label(spec, 10).as_deref(), Some(" MOUSE × "));
        assert_eq!(pick_tab_bar_label(spec, 7).as_deref(), Some(" MOUSE "));
        assert_eq!(pick_tab_bar_label(spec, 6), None);

        let local = MouseBadgeSpec {
            state: MouseBadgeState::Local,
            shortcut: Some("^B M"),
        };
        assert_eq!(
            pick_tab_bar_label(local, 30).as_deref(),
            Some(" ○ MOUSE · local · ^B M ")
        );
        assert_eq!(pick_tab_bar_label(local, 8).as_deref(), Some(" LOCAL "));
    }
}
