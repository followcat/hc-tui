//! Feeds a pane's own input and screen to its local echo.
//!
//! Intent: translate pane keys and the painted surface for `LocalEcho`.
//! Constraints: reads the VT and the render cache, writes neither.
//! Boundary conditions: a pane without a finished paint guesses nothing.

use std::time::Instant;

use hc_vt::{Action, Key, Mods};
use ratatui::buffer::CellDiffOption;

use super::local_echo::Guess;
use super::{Pane, PaneRenderCache};
use crate::app::input::TerminalKey;

/// Intent: the character a painted cell shows.
/// Constraints: single characters only; a cell the program reversed (its own
/// drawn cursor) still counts by its character.
/// Boundary conditions: outside the surface, a wide tail or a cluster is
/// `None`.
fn painted(cache: Option<&PaneRenderCache>, col: u16, row: u16) -> Option<char> {
    let cell = cache?.buf.cell((col, row))?;
    if matches!(cell.diff_option, CellDiffOption::Skip) {
        return None;
    }
    let mut chars = cell.symbol().chars();
    chars.next().filter(|_| chars.next().is_none())
}

/// Intent: the plain character a key types.
/// Constraints: the layout's own text, as the encoder sends it.
/// Boundary conditions: chords, named keys and longer text are `None`.
fn plain_char(key: &TerminalKey) -> Option<char> {
    let chord = Mods::CTRL
        .union(Mods::ALT)
        .union(Mods::SUPER)
        .union(Mods::HYPER)
        .union(Mods::META);
    if key.input.mods.intersects(chord) {
        return None;
    }
    if key.input.key == Key::Space {
        return Some(' ');
    }
    let text = super::input::key_event_from_terminal_key(key, false)?.utf8?;
    let mut chars = text.chars();
    chars.next().filter(|_| chars.next().is_none())
}

impl Pane {
    /// Intent: tell the local echo about one accepted key.
    /// Constraints: call it after the key was queued; it never changes it.
    /// Boundary conditions: releases are ignored; without a painted screen
    /// the key only interrupts.
    pub(super) fn echo_key(&mut self, key: &TerminalKey, now: Instant) {
        if key.input.action == Action::Release {
            return;
        }
        if !self.has_fresh_paint() {
            return self.interrupt_echo(now);
        }
        match plain_char(key) {
            Some(ch) => self.guess(Some(ch), now),
            None if key.input.key == Key::Backspace && key.input.mods == Mods::NONE => {
                self.guess(None, now);
            }
            None => self.interrupt_echo(now),
        }
    }

    /// Intent: guess one typed character, or an erased one for `None`.
    /// Constraints: reads the cursor from the VT, which may be ahead of the
    /// painted cells by one frame.
    /// Boundary conditions: a replaced VT starts a new local echo; without a
    /// cursor the input only interrupts.
    fn guess(&mut self, typed: Option<char>, now: Instant) {
        let vt = self.vt.as_ref();
        let Some((vt, cursor)) = vt.and_then(|vt| Some((vt.id(), vt.cursor_position()?))) else {
            return self.interrupt_echo(now);
        };
        if self.local_echo.0 != vt {
            self.local_echo = (vt, Default::default());
        }
        let cache = self.render_cache.as_ref().filter(|cache| cache.vt_id == vt);
        let cell = |col, row| painted(cache, col, row);
        let echo = &mut self.local_echo.1;
        match typed {
            Some(ch) => echo.typed(ch, cursor, self.vt_grid.0, cell, now),
            None => echo.erased(cursor, cell, now),
        }
    }

    /// Intent: type into a pane that has no wire.
    /// Constraints: tests only.
    /// Boundary conditions: as `guess`.
    #[cfg(test)]
    pub(crate) fn guess_for_tests(&mut self, ch: char, now: Instant) {
        self.guess(Some(ch), now);
    }

    /// Intent: input the local echo cannot follow (paste, click, sent text).
    /// Constraints: none beyond `LocalEcho::interrupted`.
    /// Boundary conditions: fine before the first paint.
    pub(super) fn interrupt_echo(&mut self, now: Instant) {
        self.local_echo.1.interrupted(now);
    }

    /// Intent: settle the guesses against the surface just painted.
    /// Constraints: `cursor` is that frame's viewport cursor.
    /// Boundary conditions: guesses of a replaced VT are dropped.
    pub(crate) fn settle_echo(&mut self, cursor: Option<(u16, u16)>, now: Instant) {
        let vt = self.vt.as_ref().map(hc_vt::Vt::id);
        if vt != Some(self.local_echo.0) {
            self.local_echo = Default::default();
            return;
        }
        let cache = self.render_cache.as_ref();
        self.local_echo
            .1
            .settle(cursor, |col, row| painted(cache, col, row), now);
    }

    /// Intent: the characters to draw ahead of the program.
    /// Constraints: call `settle_echo` for the same frame first.
    /// Boundary conditions: empty on a fast link or without an echo yet.
    pub(crate) fn echo_guesses(&self) -> impl Iterator<Item = &Guess> {
        self.local_echo.1.visible()
    }

    /// Intent: the next moment the local echo needs a redraw.
    /// Constraints: `None` unless guesses are shown or just changed.
    /// Boundary conditions: none, forwarded as is.
    pub(super) fn echo_wake(&self) -> Option<Instant> {
        self.local_echo.1.wake()
    }

    /// Intent: serve `echo_wake`; `true` asks for a redraw.
    /// Constraints: none beyond `LocalEcho::fire`.
    /// Boundary conditions: early calls are harmless.
    pub(super) fn fire_echo(&mut self, now: Instant) -> bool {
        self.local_echo.1.fire(now)
    }
}
