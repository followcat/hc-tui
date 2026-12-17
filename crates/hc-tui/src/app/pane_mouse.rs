// Derived from herdr src/client/shell/mouse.rs (Apache-2.0).
//! Content gestures stay with their original attach generation through release.
use hc_vt::{Mods, MouseAction, MousePosition};
use ratatui::layout::Position;

use super::App;
use super::input::{MouseButton, MouseEventKind, MouseInput};
use crate::chrome::render::PaneHit;

/// Result of routing a host mouse event: whether chrome should ignore it,
/// whether it was forwarded without changing any visible client state, or
/// whether client state changed and needs a redraw.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MouseOutcome {
    Unhandled,
    Forwarded,
    Changed,
}

#[cfg(test)]
impl MouseOutcome {
    pub(crate) fn is_handled(self) -> bool {
        self != Self::Unhandled
    }
}

pub(super) struct Gesture {
    hit: PaneHit,
    generation: u64,
    button: MouseButton,
    stripped: Mods,
    last: MouseInput,
    pixels: Option<crate::mouse_geometry::HostPixels>,
}

impl App {
    pub(super) fn sync_pixel_mouse(&mut self) {
        let child_capture = self.pane.vt().is_some_and(|vt| vt.mouse_tracking());
        let enabled = self.shell.mouse_capture || child_capture;
        let desired = self.host_sgr_pixel_mouse == Some(true)
            && self.host_facts.cell_px.is_some()
            && enabled
            && self
                .pane
                .vt()
                .is_some_and(|vt| vt.mode(1016).unwrap_or(false));
        if (desired != self.host_pixel_mouse_active || enabled != self.host_mouse_capture_active)
            && let Ok(sequence) = crate::terminal_modes::mouse_capture_sequence(enabled, desired)
            && (self.host_control)(&sequence).is_ok()
        {
            self.host_pixel_mouse_active = desired;
            self.host_mouse_capture_active = enabled;
        }
    }

    pub(super) fn on_host_mouse(&mut self, mut mouse: MouseInput) -> MouseOutcome {
        self.host_mouse_pixels = None;
        if let Some((x, y)) = mouse.sgr_position {
            if self.host_pixel_mouse_active {
                let geometry = crate::mouse_geometry::HostGeometry::current().or_else(|| {
                    let (cw, ch) = self.host_facts.cell_px?;
                    crate::mouse_geometry::HostGeometry::new(
                        self.area.0,
                        self.area.1,
                        u32::from(self.area.0) * cw,
                        u32::from(self.area.1) * ch,
                    )
                });
                let Some(geometry) = geometry else {
                    return MouseOutcome::Unhandled;
                };
                let Some((column, row)) = geometry.cell(x, y) else {
                    return MouseOutcome::Unhandled;
                };
                mouse.col = column;
                mouse.row = row;
                self.host_mouse_pixels = Some(crate::mouse_geometry::HostPixels { x, y, geometry });
            } else if x > u32::from(u16::MAX) + 1 || y > u32::from(u16::MAX) + 1 {
                return MouseOutcome::Unhandled;
            }
        }
        let outcome = self.on_mouse(mouse);
        self.host_mouse_pixels = None;
        outcome
    }

    /// Routes a mouse event to a pane before chrome routing.
    /// `Forwarded` means the event was handled without changing any visible
    /// client state (so no redraw is needed until child output arrives).
    pub(super) fn route_pane_mouse(&mut self, mouse: MouseInput) -> MouseOutcome {
        if let Some(mut gesture) = self.pane_mouse_gesture.take() {
            let matches = matches!(mouse.kind,
                MouseEventKind::Drag(button) | MouseEventKind::Up(button) if button == gesture.button);
            if matches {
                let hit = self
                    .hit_map
                    .panes
                    .iter()
                    .find(|hit| hit.pane_id == gesture.hit.pane_id)
                    .cloned()
                    .unwrap_or_else(|| gesture.hit.clone());
                let mut changed = false;
                if gesture.generation == self.pane.generation() {
                    let mut event = mouse;
                    event.mods = event.mods.difference(gesture.stripped);
                    changed = self.send_pane_mouse(&hit, event);
                }
                gesture.last = mouse;
                gesture.pixels = self.host_mouse_pixels;
                if !matches!(mouse.kind, MouseEventKind::Up(_)) {
                    self.pane_mouse_gesture = Some(gesture);
                }
                return if changed {
                    MouseOutcome::Changed
                } else {
                    MouseOutcome::Forwarded
                };
            }
            self.pane_mouse_gesture = Some(gesture);
            if matches!(
                mouse.kind,
                MouseEventKind::Down(_) | MouseEventKind::Up(_) | MouseEventKind::Drag(_)
            ) {
                return MouseOutcome::Forwarded;
            }
        }
        if self.help {
            return MouseOutcome::Unhandled;
        }
        let Some(hit) = self
            .hit_map
            .panes
            .iter()
            .find(|hit| hit.inner_rect.contains(Position::new(mouse.col, mouse.row)))
            .cloned()
        else {
            return MouseOutcome::Unhandled;
        };
        let reporting = self
            .displayed_pane(&hit.pane_id)
            .and_then(|p| p.vt_ref())
            .is_some_and(|vt| vt.mouse_tracking());
        // Right-click: the pane owns it only while reporting AND (the pane's
        // passthrough toggle is on with a bare click OR the click matches the
        // configured modifier set exactly). Otherwise the context menu opens.
        if matches!(mouse.kind, MouseEventKind::Down(MouseButton::Right)) {
            let pane_owns = self.right_click_panes.contains(&hit.pane_id) && mouse.mods.is_empty();
            let configured = self
                .shell
                .right_click_passthrough_modifiers
                .is_some_and(|mods| mods == mouse.mods);
            if !(reporting && (pane_owns || configured)) {
                return MouseOutcome::Unhandled;
            }
            let focus_changed = self.focused.as_deref() != Some(&hit.pane_id);
            if focus_changed {
                self.focus_pane(hit.pane_id.clone());
            }
            let stripped = if pane_owns {
                Mods::NONE
            } else {
                self.shell
                    .right_click_passthrough_modifiers
                    .unwrap_or(Mods::NONE)
            };
            let mut event = mouse;
            event.mods = event.mods.difference(stripped);
            let changed = self.send_pane_mouse(&hit, event);
            self.pane_mouse_gesture = Some(Gesture {
                hit,
                generation: self.pane.generation(),
                button: MouseButton::Right,
                stripped,
                last: mouse,
                pixels: self.host_mouse_pixels,
            });
            return if focus_changed || changed {
                MouseOutcome::Changed
            } else {
                MouseOutcome::Forwarded
            };
        }
        let mut focus_changed = false;
        if self.focused.as_deref() != Some(&hit.pane_id) {
            if matches!(
                mouse.kind,
                MouseEventKind::Down(MouseButton::Left)
                    | MouseEventKind::ScrollUp
                    | MouseEventKind::ScrollDown
                    | MouseEventKind::ScrollLeft
                    | MouseEventKind::ScrollRight
            ) {
                self.focus_pane(hit.pane_id.clone());
                focus_changed = true;
            } else {
                return MouseOutcome::Forwarded;
            }
        }
        if is_link_activation_press(mouse)
            && let Some(url) = self
                .displayed_pane(&hit.pane_id)
                .and_then(|p| p.vt_ref())
                .and_then(|vt| {
                    crate::hyperlinks::resolve_pane_url(
                        vt,
                        mouse.col.saturating_sub(hit.inner_rect.x),
                        mouse.row.saturating_sub(hit.inner_rect.y),
                    )
                })
        {
            self.open_resolved_url(&url);
            return MouseOutcome::Changed;
        }
        match mouse.kind {
            // `Down(Right)` never reaches here — handled above.
            // Exact `Mods::SHIFT` + left-press is the local-selection escape
            // hatch in tiled panes; preserve `Ctrl+Shift`/`Alt+Shift` app
            // shortcuts and other buttons for the reporting child.
            MouseEventKind::Down(button) if reporting && !is_local_selection_press(mouse) => {
                let changed = self.send_pane_mouse(&hit, mouse);
                self.pane_mouse_gesture = Some(Gesture {
                    hit,
                    generation: self.pane.generation(),
                    button,
                    stripped: Mods::NONE,
                    last: mouse,
                    pixels: self.host_mouse_pixels,
                });
                if focus_changed || changed {
                    MouseOutcome::Changed
                } else {
                    MouseOutcome::Forwarded
                }
            }
            MouseEventKind::Moved if reporting && self.active_selection_pane().is_none() => {
                let changed = self.send_pane_mouse(&hit, mouse);
                if changed {
                    MouseOutcome::Changed
                } else {
                    MouseOutcome::Forwarded
                }
            }
            MouseEventKind::ScrollUp
            | MouseEventKind::ScrollDown
            | MouseEventKind::ScrollLeft
            | MouseEventKind::ScrollRight => {
                let mut changed = focus_changed;
                if reporting {
                    changed |= self.send_pane_mouse(&hit, mouse);
                } else if self
                    .displayed_pane(&hit.pane_id)
                    .and_then(|p| p.vt_ref())
                    .is_some_and(|vt| {
                        vt.alt_screen().unwrap_or(false) && vt.mode(1007).unwrap_or(false)
                    })
                {
                    let key = match mouse.kind {
                        MouseEventKind::ScrollUp => Some(hc_vt::Key::ArrowUp),
                        MouseEventKind::ScrollDown => Some(hc_vt::Key::ArrowDown),
                        _ => None,
                    };
                    if let Some(key) = key {
                        let before_backlog = self.pane.input_backlog();
                        let before_notice = self.pane.notice().is_some();
                        let accepted =
                            self.pane
                                .key(&super::input::TerminalKey::new(hc_vt::KeyInput {
                                    key,
                                    mods: Mods::NONE,
                                    action: hc_vt::Action::Press,
                                }));
                        let after_backlog = self.pane.input_backlog();
                        let after_notice = self.pane.notice().is_some();
                        changed |= !accepted
                            || before_backlog != after_backlog
                            || before_notice != after_notice;
                    }
                } else {
                    let delta = match mouse.kind {
                        MouseEventKind::ScrollUp => -(self.shell.mouse_scroll_lines as isize),
                        MouseEventKind::ScrollDown => self.shell.mouse_scroll_lines as isize,
                        _ => 0,
                    };
                    if delta != 0
                        && let Some(vt) = self.displayed_pane_mut(&hit.pane_id).and_then(|p| p.vt())
                    {
                        let before = vt.scrollbar();
                        vt.scroll_delta(delta);
                        changed |= vt.scrollbar() != before;
                    }
                }
                if changed {
                    MouseOutcome::Changed
                } else {
                    MouseOutcome::Forwarded
                }
            }
            _ => MouseOutcome::Unhandled,
        }
    }

    /// Forwards a mouse event to the active pane. Returns `true` only if
    /// visible client state changed (scrolled-back viewport jumped to bottom,
    /// backlog badge changed, or input was rejected).
    fn send_pane_mouse(&mut self, hit: &PaneHit, mouse: MouseInput) -> bool {
        // The source gates pane input on hit.mouse_reporting alone — shell
        // modes (Navigate, Resize) only reroute keyboard input.
        // Source replays an unclaimed Ctrl-click after link activation without
        // its raw pixel metadata; the press therefore uses the cell center.
        let fallback_click = self.shell.mouse_capture
            && mouse.kind == MouseEventKind::Down(MouseButton::Left)
            && mouse.mods.contains(Mods::CTRL);
        let pixels = self.host_mouse_pixels.filter(|_| !fallback_click);
        let mut input = native_input(hit, mouse);
        if let Some(vt) = self.displayed_pane(&hit.pane_id).and_then(|p| p.vt_ref())
            && vt.mode(1016).unwrap_or(false)
        {
            let (cw, ch) = vt.cell_px();
            if let Some(crate::mouse_geometry::Position::Pixels { x, y }) = pixels.and_then(|p| {
                p.pane_position(
                    hit.inner_rect,
                    u32::from(hit.inner_rect.width) * cw,
                    u32::from(hit.inner_rect.height) * ch,
                )
            }) {
                input.position = MousePosition::Pixels { x, y };
            }
        }
        let mut changed = false;
        if self.pane.target() == Some(hit.pane_id.as_str()) {
            if mouse.kind != MouseEventKind::Moved {
                changed |= self.reset_displayed_scroll();
                if self
                    .focused
                    .as_deref()
                    .and_then(|id| self.displayed_pane(id))
                    .is_none_or(|pane| !std::ptr::eq(pane, &self.pane))
                {
                    changed |= self.pane.reset_scroll();
                }
            }
            let before_backlog = self.pane.input_backlog();
            let before_notice = self.pane.notice().is_some();
            let accepted = self.pane.mouse(input);
            let after_backlog = self.pane.input_backlog();
            let after_notice = self.pane.notice().is_some();
            changed |=
                !accepted || before_backlog != after_backlog || before_notice != after_notice;
        }
        changed
    }

    /// Source releases the captured button before changing the target/focus.
    pub(super) fn release_pane_mouse(&mut self) {
        if let Some(gesture) = self.pane_mouse_gesture.take()
            && gesture.generation == self.pane.generation()
        {
            let mut mouse = gesture.last;
            mouse.kind = MouseEventKind::Up(gesture.button);
            mouse.mods = mouse.mods.difference(gesture.stripped);
            self.host_mouse_pixels = gesture.pixels;
            self.send_pane_mouse(&gesture.hit, mouse);
            self.host_mouse_pixels = None;
        }
    }

    pub(super) fn open_resolved_url(&mut self, url: &str) {
        if let Err(error) = (self.open_url)(url) {
            self.show_notice("Open link failed", &error);
        }
    }
}

pub(super) fn is_link_activation_press(mouse: MouseInput) -> bool {
    mouse.kind == MouseEventKind::Down(MouseButton::Left)
        && (mouse.mods == Mods::CTRL || mouse.mods == Mods::SUPER)
}

fn is_local_selection_press(mouse: MouseInput) -> bool {
    mouse.kind == MouseEventKind::Down(MouseButton::Left) && mouse.mods == Mods::SHIFT
}

pub(super) fn native_input(hit: &PaneHit, mouse: MouseInput) -> hc_vt::MouseInput {
    use hc_vt::MouseButton as B;
    let button = |b| match b {
        MouseButton::Left => B::Left,
        MouseButton::Middle => B::Middle,
        MouseButton::Right => B::Right,
    };
    let (action, button) = match mouse.kind {
        MouseEventKind::Down(b) => (MouseAction::Press, Some(button(b))),
        MouseEventKind::Up(b) => (MouseAction::Release, Some(button(b))),
        MouseEventKind::Drag(b) => (MouseAction::Motion, Some(button(b))),
        MouseEventKind::Moved => (MouseAction::Motion, None),
        MouseEventKind::ScrollUp => (MouseAction::Press, Some(B::WheelUp)),
        MouseEventKind::ScrollDown => (MouseAction::Press, Some(B::WheelDown)),
        MouseEventKind::ScrollLeft => (MouseAction::Press, Some(B::WheelLeft)),
        MouseEventKind::ScrollRight => (MouseAction::Press, Some(B::WheelRight)),
    };
    hc_vt::MouseInput {
        action,
        button,
        mods: mouse.mods,
        position: MousePosition::Cell {
            column: mouse.col.saturating_sub(hit.inner_rect.x),
            row: mouse.row.saturating_sub(hit.inner_rect.y),
        },
    }
}

#[cfg(test)]
#[path = "pane_mouse_tests.rs"]
mod tests;
