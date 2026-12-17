//! A screen replay from the core lands in a VT that may still hold the
//! program's images: a warm attach, and the repaint after a resize. The
//! replay erases the display with `ED2` and enters the alternate screen with
//! `?1049h`; both make libghostty delete the screen's images, and the replay
//! carries no pixels to bring them back. The program is still showing those
//! images, so the replay is rewritten to erase without touching them. Only
//! the core's own replay passes through here; an `ED2` the program sends
//! later still clears its images.
//!
//! Primary and alternate screen keep separate images. A VT on the primary
//! screen can enter the alternate one as usual: nothing shows there yet. A
//! VT already on the alternate screen must not enter it again, which would
//! erase it; the cursor save stays, and mode `1049` stays set.

/// Home, then erase the display: what the core sends before every screen.
const HOME_ERASE_DISPLAY: &[u8] = b"\x1b[H\x1b[2J";
/// The same erase from the home position, which images survive.
const HOME_ERASE_BELOW: &[u8] = b"\x1b[H\x1b[0J";
/// Enter the alternate screen, clearing it and saving the cursor.
const ENTER_ALT_CLEARING: &[u8] = b"\x1b[?1049h";
/// The cursor save alone: all of `?1049h` a VT on the alternate screen needs.
const SAVE_CURSOR: &[u8] = b"\x1b7";
const PATTERNS: [&[u8]; 2] = [HOME_ERASE_DISPLAY, ENTER_ALT_CLEARING];

/// Rewrites a replay that may arrive in pieces. The end of a piece that
/// could start a pattern waits for the next piece.
pub(super) struct ReplayRewriter {
    on_alt: bool,
    carry: Vec<u8>,
}

impl ReplayRewriter {
    /// The rewriter for a replay into `vt`, or `None` when the VT stores no
    /// images and the replay can pass unchanged.
    pub(super) fn for_vt(vt: &hc_vt::Vt) -> Option<Self> {
        vt.kitty_graphics_enabled().then(|| Self {
            on_alt: vt.alt_screen().unwrap_or(false),
            carry: Vec::new(),
        })
    }

    /// The rewritten form of `bytes`, less a held-back tail.
    pub(super) fn push(&mut self, bytes: &[u8]) -> Vec<u8> {
        let mut data = std::mem::take(&mut self.carry);
        data.extend_from_slice(bytes);
        let held = PATTERNS
            .iter()
            .flat_map(|pattern| {
                (1..pattern.len())
                    .rev()
                    .find(|&n| data.ends_with(&pattern[..n]))
            })
            .max()
            .unwrap_or(0);
        self.carry = data.split_off(data.len() - held);
        self.rewrite(&data)
    }

    /// The held-back tail, unchanged: no more of the replay follows.
    pub(super) fn finish(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.carry)
    }

    fn rewrite(&self, bytes: &[u8]) -> Vec<u8> {
        let enter = if self.on_alt {
            SAVE_CURSOR
        } else {
            ENTER_ALT_CLEARING
        };
        let entered = replace_all(bytes, ENTER_ALT_CLEARING, enter);
        replace_all(&entered, HOME_ERASE_DISPLAY, HOME_ERASE_BELOW)
    }
}

/// A whole replay in a form that keeps the screen's images.
pub(super) fn keep_images(vt: &hc_vt::Vt, replay: &[u8]) -> Vec<u8> {
    let Some(mut rewriter) = ReplayRewriter::for_vt(vt) else {
        return replay.to_vec();
    };
    let mut out = rewriter.push(replay);
    out.extend(rewriter.finish());
    out
}

fn replace_all(bytes: &[u8], from: &[u8], to: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len());
    let mut rest = bytes;
    while let Some(at) = rest.windows(from.len()).position(|window| window == from) {
        out.extend_from_slice(&rest[..at]);
        out.extend_from_slice(to);
        rest = &rest[at + from.len()..];
    }
    out.extend_from_slice(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use hc_vt::Vt;

    fn graphics_vt() -> Vt {
        let mut vt = Vt::new(80, 24, 0);
        vt.enable_kitty_graphics().unwrap();
        vt
    }

    #[test]
    fn erase_stops_deleting_images_and_entering_the_alt_screen_is_kept() {
        let vt = graphics_vt();
        let replay = b"\x18\x1b[!p\x1b[?1049h\x1b[H\x1b[2Jtext\x1b[H\x1b[2J";
        assert_eq!(
            keep_images(&vt, replay),
            b"\x18\x1b[!p\x1b[?1049h\x1b[H\x1b[0Jtext\x1b[H\x1b[0J"
        );
    }

    #[test]
    fn a_vt_already_on_the_alt_screen_only_saves_the_cursor() {
        let mut vt = graphics_vt();
        vt.feed(b"\x1b[?1049h");
        assert_eq!(
            keep_images(&vt, b"\x1b[?1049h\x1b[H\x1b[2J"),
            b"\x1b7\x1b[H\x1b[0J"
        );
    }

    #[test]
    fn a_replay_without_either_sequence_is_unchanged() {
        let vt = graphics_vt();
        let replay = b"\x18\x1b[!p\x1b[1;1Hrow";
        assert_eq!(keep_images(&vt, replay), replay);
    }

    #[test]
    fn a_vt_without_images_gets_the_replay_as_sent() {
        let vt = Vt::new(80, 24, 0);
        let replay = b"\x1b[H\x1b[2J";
        assert_eq!(keep_images(&vt, replay), replay);
    }

    #[test]
    fn a_pattern_split_across_pieces_is_still_rewritten() {
        let vt = graphics_vt();
        let replay = b"ab\x1b[?1049h\x1b[H\x1b[2Jcd\x1b[H\x1b[2J";
        let whole = keep_images(&vt, replay);
        for split in 0..=replay.len() {
            let mut rewriter = ReplayRewriter::for_vt(&vt).unwrap();
            let mut out = rewriter.push(&replay[..split]);
            out.extend(rewriter.push(&replay[split..]));
            out.extend(rewriter.finish());
            assert_eq!(out, whole, "split at {split}");
        }
    }
}
