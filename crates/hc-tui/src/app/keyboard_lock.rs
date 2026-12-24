// Derived from herdr src/client/shell/input.rs (Apache-2.0).
//! The keyboard lock: every key goes to the program until the unlock key.
//! The reference toggles it with a fixed Ctrl+G; here `keys.toggle_lock`
//! names the key, by default behind the prefix so programs keep Ctrl+G.
use hc_vt::Action;

use super::input::TerminalKey;
use super::{App, Mode};

impl App {
    /// Handles the keys that act on the lock ahead of everything else: the
    /// unlock key while locked, else a direct `toggle_lock` binding. A
    /// prefix binding locks through the prefix machine like any action.
    /// While locked the prefix itself is never held back, so programs get
    /// it without delay. Returns whether the key was consumed.
    pub(super) fn keyboard_lock_key(&mut self, key: &TerminalKey) -> bool {
        let combo = crate::input::terminal_key_of(key);
        let binding = &self.live.keybinds.toggle_lock;
        let consumed = if self.keyboard_locked {
            binding.matches_unlock_key(&combo)
        } else {
            binding.matches_direct_key(&combo)
                && !self.prefix.armed()
                && !self.help
                && self.file_preview.is_none()
                && self.dialog.is_none()
                && self.worktree.is_none()
                && self.menu.is_none()
                && self.global_menu.is_none()
                && self.machines.is_none()
                && self.navigator.is_none()
                && self.settings.is_none()
        };
        // A held key toggles once.
        if consumed && key.input.action == Action::Press {
            self.toggle_keyboard_lock();
        }
        consumed
    }

    /// Copy mode exits without copying, selections clear, then the lock
    /// toggles.
    pub(super) fn toggle_keyboard_lock(&mut self) {
        self.exit_copy_mode(false);
        self.mode = Mode::Normal;
        self.navigate_target = None;
        self.selection = None;
        self.clear_popup_selection();
        self.stop_selection_autoscroll();
        self.keyboard_locked = !self.keyboard_locked;
        self.prefix.reset();
    }

    /// New key bindings may leave no key that unlocks; the lock ends then.
    pub(super) fn release_lock_without_key(&mut self) {
        if self.live.keybinds.toggle_lock.bindings.is_empty() {
            self.keyboard_locked = false;
        }
    }
}
