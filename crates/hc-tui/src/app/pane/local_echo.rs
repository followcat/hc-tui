//! Local echo for slow links, after mosh's predictive echo: a typed
//! character is drawn at once, underlined, until the program's own echo
//! arrives.
//!
//! Intent: hide the round trip while typing into a far machine.
//! Constraints: a pure state machine — time, the cursor and the cells come
//! in as arguments. It never changes what is sent or what the VT holds.
//! Nothing shows before the program echoed a key since the last input that
//! was not plain text, so a password prompt never shows a guess, and nothing
//! shows while the measured echo is fast.
//! Boundary conditions: only blank cells before the last column are
//! guessed; one wrong guess or a missing echo drops them all.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// Guesses start to show at this echo time and stop below `HIDE_BELOW`; the
/// gap keeps a link near the limit from flickering between the two.
const SHOW_FROM: Duration = Duration::from_millis(80);
const HIDE_BELOW: Duration = Duration::from_millis(50);
/// How long an echo may take: three measured echoes, within these bounds.
const EXPIRE_MIN: Duration = Duration::from_secs(1);
const EXPIRE_MAX: Duration = Duration::from_secs(3);
/// How long the screen trails input nobody guessed, before the first
/// measurement and at most.
const SETTLE_UNKNOWN: Duration = Duration::from_millis(250);
const SETTLE_MAX: Duration = Duration::from_secs(1);
/// Guesses in flight; more than this is a stalled link, not typing.
const MAX_GUESSES: usize = 256;

/// One typed character whose echo has not arrived.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Guess {
    pub col: u16,
    pub row: u16,
    pub ch: char,
    at: Instant,
}

/// The guesses of one pane and the echo time measured from them.
///
/// Intent: decide which characters to draw ahead of the program.
/// Constraints: `guesses` sit side by side on one row, oldest first;
/// `confirmed` turns true only when the VT shows a guessed character.
/// Boundary conditions: the default value guesses and shows nothing.
#[derive(Debug, Default)]
pub(crate) struct LocalEcho {
    guesses: VecDeque<Guess>,
    /// Characters erased here whose echo or erasure is still under way:
    /// seeing one again is not a wrong guess.
    erased: Vec<(u16, char)>,
    /// Where the next character goes while input is in flight; `None`
    /// follows the program's cursor.
    caret: Option<(u16, u16)>,
    confirmed: bool,
    slow: bool,
    /// The smoothed echo time.
    echo: Option<Duration>,
    /// The program's cursor is stale until then.
    settles: Option<Instant>,
    /// The drawn guesses changed since the last `fire`.
    changed: Option<Instant>,
}

impl LocalEcho {
    /// Intent: guess the echo of one plain character.
    /// Constraints: `cursor` and `cell` are the VT's state when the key was
    /// pressed; `cols` is its width.
    /// Boundary conditions: wide or combining characters, a cell in use and
    /// the last column are not guessed and count as other input in flight.
    pub(crate) fn typed(
        &mut self,
        ch: char,
        cursor: (u16, u16),
        cols: u16,
        cell: impl Fn(u16, u16) -> Option<char>,
        now: Instant,
    ) {
        self.expire(now);
        self.forget_caret(now);
        let settling = self.settles.is_some_and(|until| now < until);
        if self.caret.is_none() && settling {
            return self.settle_later(now);
        }
        let (col, row) = self.caret.unwrap_or(cursor);
        let free = cell(col, row) == Some(' ') || self.erased.iter().any(|(at, _)| *at == col);
        if unicode_width::UnicodeWidthChar::width(ch) != Some(1)
            || col.saturating_add(1) >= cols
            || !free
            || self.guesses.len() >= MAX_GUESSES
        {
            self.drop_guesses(now);
            return;
        }
        self.guesses.push_back(Guess {
            col,
            row,
            ch,
            at: now,
        });
        self.caret = Some((col + 1, row));
        self.settle_later(now);
        self.mark_changed(now);
    }

    /// Intent: follow Backspace without waiting for its echo.
    /// Constraints: erasing is never drawn; only the place of the next
    /// character moves.
    /// Boundary conditions: before a blank or at column 0 there is nothing
    /// known to erase (a prompt's edge), so guessing pauses.
    pub(crate) fn erased(
        &mut self,
        cursor: (u16, u16),
        cell: impl Fn(u16, u16) -> Option<char>,
        now: Instant,
    ) {
        self.expire(now);
        self.forget_caret(now);
        if self.caret.is_none() && self.settles.is_some_and(|until| now < until) {
            return self.settle_later(now);
        }
        self.mark_changed(now);
        if let Some(guess) = self.guesses.pop_back() {
            self.erased.push((guess.col, guess.ch));
            self.caret = Some((guess.col, guess.row));
        } else {
            let (col, row) = self.caret.unwrap_or(cursor);
            let before = col.checked_sub(1);
            match before.and_then(|at| Some((at, cell(at, row)?))) {
                Some((at, ch)) if ch != ' ' => {
                    self.erased.push((at, ch));
                    self.caret = Some((at, row));
                }
                _ => return self.drop_guesses(now),
            }
        }
        self.settle_later(now);
    }

    /// Intent: any other input (Enter, arrows, a chord, paste, a click) may
    /// move the cursor or open a password prompt, so trust starts over.
    /// Constraints: the measured echo time stays; it belongs to the link.
    /// Boundary conditions: safe to call with nothing guessed.
    pub(crate) fn interrupted(&mut self, now: Instant) {
        self.drop_guesses(now);
        self.confirmed = false;
    }

    /// Intent: compare the guesses with what the program has drawn.
    /// Constraints: `cursor` and `cell` belong to the same frame.
    /// Boundary conditions: no cursor in view, another row, or a cursor left
    /// of the first guess means the guess was wrong; a cursor that has not
    /// passed it yet means the echo is still on its way. A character erased
    /// and typed again looks echoed at once, so it proves and measures
    /// nothing.
    pub(crate) fn settle(
        &mut self,
        cursor: Option<(u16, u16)>,
        cell: impl Fn(u16, u16) -> Option<char>,
        now: Instant,
    ) {
        while let Some(guess) = self.guesses.front().copied() {
            let col = match cursor {
                Some((col, row)) if row == guess.row && col >= guess.col => col,
                _ => {
                    self.wrong(now);
                    break;
                }
            };
            if col == guess.col {
                break;
            }
            let shown = cell(guess.col, guess.row);
            let stale = self
                .erased
                .iter()
                .any(|(at, ch)| *at == guess.col && Some(*ch) == shown);
            if shown == Some(guess.ch) {
                self.guesses.pop_front();
                self.erased.retain(|(at, _)| *at != guess.col);
                if !stale {
                    self.confirmed = true;
                    self.measured(now.saturating_duration_since(guess.at));
                }
            } else {
                if !stale {
                    self.wrong(now);
                }
                break;
            }
        }
        self.expire(now);
        self.forget_caret(now);
        // The frame being drawn already carries every change so far.
        self.changed = None;
    }

    /// Intent: the characters to draw over the program's screen.
    /// Constraints: empty unless the link is slow and the program echoes.
    /// Boundary conditions: none, an empty queue yields nothing.
    pub(crate) fn visible(&self) -> impl Iterator<Item = &Guess> {
        let shown = self.slow && self.confirmed;
        self.guesses.iter().filter(move |_| shown)
    }

    /// Intent: when the pane has to be redrawn or a shown guess expires.
    /// Constraints: hidden guesses never wake the client.
    /// Boundary conditions: `None` while nothing is shown or changed.
    pub(crate) fn wake(&self) -> Option<Instant> {
        let expiry = self.visible().next().map(|guess| guess.at + self.expiry());
        self.changed.into_iter().chain(expiry).min()
    }

    /// Intent: serve `wake`; `true` when the pane must be redrawn.
    /// Constraints: clears the change it reports.
    /// Boundary conditions: early calls report only a pending change.
    pub(crate) fn fire(&mut self, now: Instant) -> bool {
        self.expire(now);
        self.changed.take().is_some()
    }

    /// Intent: drop every guess when the oldest was never echoed.
    /// Constraints: also ends trust: the program may not echo any more.
    /// Boundary conditions: nothing guessed, nothing to do.
    fn expire(&mut self, now: Instant) {
        if self
            .guesses
            .front()
            .is_some_and(|guess| now >= guess.at + self.expiry())
        {
            self.wrong(now);
        }
    }

    /// Intent: a guess did not come true.
    /// Constraints: nothing shows again until the program echoes a key.
    /// Boundary conditions: none, the state may already be empty.
    fn wrong(&mut self, now: Instant) {
        self.drop_guesses(now);
        self.confirmed = false;
    }

    /// Intent: forget what is in flight and wait for the screen to catch up.
    /// Constraints: keeps trust and the measured echo time.
    /// Boundary conditions: reports a change only when one was shown.
    fn drop_guesses(&mut self, now: Instant) {
        self.mark_changed(now);
        self.guesses.clear();
        self.erased.clear();
        self.caret = None;
        self.settle_later(now);
    }

    /// Intent: go back to the program's cursor once all input has settled.
    /// Constraints: never while a guess is in flight.
    /// Boundary conditions: without a pending wait it applies at once.
    fn forget_caret(&mut self, now: Instant) {
        if self.guesses.is_empty() && self.settles.is_none_or(|until| now >= until) {
            self.caret = None;
            self.erased.clear();
        }
    }

    /// Intent: remember that input is on its way to the program.
    /// Constraints: one and a half echoes, at most `SETTLE_MAX`.
    /// Boundary conditions: an unmeasured link uses `SETTLE_UNKNOWN`.
    fn settle_later(&mut self, now: Instant) {
        let wait = self.echo.map_or(SETTLE_UNKNOWN, |echo| echo * 3 / 2);
        self.settles = Some(now + wait.min(SETTLE_MAX));
    }

    /// Intent: smooth one measured echo and decide whether the link is slow.
    /// Constraints: TCP's 1/8 gain, so one slow redraw does not switch it on.
    /// Boundary conditions: the first sample counts in full.
    fn measured(&mut self, sample: Duration) {
        let echo = self.echo.map_or(sample, |echo| (echo * 7 + sample) / 8);
        self.echo = Some(echo);
        self.slow = echo >= if self.slow { HIDE_BELOW } else { SHOW_FROM };
    }

    /// Intent: how long a guess waits for its echo.
    /// Constraints: always within `EXPIRE_MIN..=EXPIRE_MAX`.
    /// Boundary conditions: an unmeasured link waits `EXPIRE_MIN`.
    fn expiry(&self) -> Duration {
        self.echo
            .map_or(EXPIRE_MIN, |echo| (echo * 3).clamp(EXPIRE_MIN, EXPIRE_MAX))
    }

    /// Intent: ask for a redraw when shown guesses change.
    /// Constraints: call it while the affected guess is queued: after adding
    /// one, before removing any.
    /// Boundary conditions: hidden or no guesses never ask.
    fn mark_changed(&mut self, now: Instant) {
        if self.visible().next().is_some() {
            self.changed.get_or_insert(now);
        }
    }
}

#[cfg(test)]
#[path = "local_echo_tests.rs"]
mod tests;
