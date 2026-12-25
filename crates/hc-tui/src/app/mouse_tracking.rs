//! Per-pane VT mouse-tracking inspection and local bypass toggling.
//!
//! When a child program enables terminal mouse tracking (`1000`/`1002`/`1003`),
//! users can pause/resume forwarding for that pane via the clickable badge,
//! `keys.toggle_mouse_tracking` (`prefix+shift+m` by default), or the pane
//! context menu — restoring plain left-drag selection, wheel scrollback, and
//! primary-screen PageUp/PageDown while keeping hc-tui chrome clickable.

use std::time::Instant;

use super::App;
use crate::chrome::mouse_badge::MouseBadgeState;

impl App {
    /// Whether the displayed terminal for `pane_id` (popup or tiled pane)
    /// currently has child VT mouse tracking enabled.
    pub(super) fn pane_requests_mouse_tracking(&self, pane_id: &str) -> bool {
        if let Some(popup) = self.popup.as_ref().filter(|p| p.terminal == pane_id) {
            return popup.pane.vt_ref().is_some_and(|vt| vt.mouse_tracking());
        }
        self.displayed_pane(pane_id)
            .and_then(|pane| pane.vt_ref())
            .is_some_and(|vt| vt.mouse_tracking())
    }

    /// Whether the user has paused/bypassed child mouse tracking on `pane_id`.
    pub(super) fn pane_mouse_tracking_bypassed(&self, pane_id: &str) -> bool {
        self.mouse_tracking_bypassed_panes.contains(pane_id)
    }

    /// Whether mouse events should currently be reported to the child program
    /// in `pane_id` (tracking requested AND not locally paused).
    pub(super) fn pane_mouse_tracking_effective(&self, pane_id: &str) -> bool {
        self.pane_requests_mouse_tracking(pane_id) && !self.pane_mouse_tracking_bypassed(pane_id)
    }

    /// Badge state for `pane_id`: `None` when the program is not requesting
    /// mouse tracking; `App` while forwarded; `Local` while paused locally.
    pub(super) fn pane_mouse_badge_state(&self, pane_id: &str) -> Option<MouseBadgeState> {
        if !self.pane_requests_mouse_tracking(pane_id) {
            return None;
        }
        Some(if self.pane_mouse_tracking_bypassed(pane_id) {
            MouseBadgeState::Local
        } else {
            MouseBadgeState::App
        })
    }

    /// Focused tiled pane id, falling back to the attached active pane target.
    pub(super) fn focused_tiled_pane_id(&self) -> Option<&str> {
        self.focused.as_deref().or_else(|| self.pane.target())
    }

    /// Mouse-tracking badge state for the focused tiled pane (used by the tab
    /// bar, mobile header, and hidden-tab-bar fallback).
    pub(super) fn focused_mouse_badge_state(&self) -> Option<MouseBadgeState> {
        self.focused_tiled_pane_id()
            .and_then(|id| self.pane_mouse_badge_state(id))
    }

    /// Toggle local mouse-tracking bypass on a specific pane or popup terminal.
    /// Avoids arming an invisible bypass on panes that are not tracking mouse.
    pub(super) fn toggle_mouse_tracking_for(&mut self, pane_id: &str) {
        if self.mouse_tracking_bypassed_panes.remove(pane_id) {
            self.sync_pixel_mouse();
            self.sched.mark_dirty(Instant::now());
            return;
        }
        if !self.pane_requests_mouse_tracking(pane_id) {
            return;
        }
        if self
            .pane_mouse_gesture
            .as_ref()
            .is_some_and(|gesture| gesture.pane_id() == pane_id)
        {
            self.release_pane_mouse();
        }
        if self
            .popup_gesture
            .as_ref()
            .is_some_and(|gesture| gesture.hit.pane_id == pane_id)
        {
            self.popup_gesture = None;
        }
        self.mouse_tracking_bypassed_panes
            .insert(pane_id.to_owned());
        self.sync_pixel_mouse();
        self.sched.mark_dirty(Instant::now());
    }

    /// Toggle local mouse-tracking bypass on the active target: the open popup
    /// when one is shown, otherwise the focused tiled pane.
    pub(super) fn toggle_focused_mouse_tracking(&mut self) {
        let target = self
            .popup
            .as_ref()
            .map(|popup| popup.terminal.clone())
            .or_else(|| self.focused_tiled_pane_id().map(str::to_owned));
        if let Some(pane_id) = target {
            self.toggle_mouse_tracking_for(&pane_id);
        }
    }
}
