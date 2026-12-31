//! Paints a pane's local echo over its finished frame.
//!
//! Intent: show typed characters before the program echoes them.
//! Constraints: writes only `buf`; the render cache keeps the program's own
//! cells, so a dropped guess disappears with the next frame.
//! Boundary conditions: nothing to show leaves the frame untouched.

use std::time::Instant;

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Modifier;

use super::super::pane::Pane;

/// Intent: settle the guesses against this frame, then underline the rest.
/// Constraints: `cursor` is the frame's cursor inside `inner`.
/// Boundary conditions: returns the cursor after the last guess, or `None`
/// when none is shown; cells outside `inner` are skipped.
pub(super) fn draw(
    pane: &mut Pane,
    inner: Rect,
    buf: &mut Buffer,
    cursor: Option<(u16, u16)>,
    now: Instant,
) -> Option<(u16, u16)> {
    pane.settle_echo(cursor, now);
    let mut caret = None;
    for guess in pane.echo_guesses() {
        if guess.col >= inner.width || guess.row >= inner.height {
            break;
        }
        if let Some(cell) = buf.cell_mut((inner.x + guess.col, inner.y + guess.row)) {
            cell.set_char(guess.ch);
            cell.modifier.insert(Modifier::UNDERLINED);
            caret = Some((guess.col + 1, guess.row));
        }
    }
    caret
}
