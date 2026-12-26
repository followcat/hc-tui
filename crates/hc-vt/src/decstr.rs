//! Tracks VT parser state closely enough to spot `DECSTR` (`CSI ! p`) in raw
//! terminal streams without false positives inside OSC/DCS/APC strings.
//!
//! `libghostty-vt`'s `Terminal.softReset` (`CSI ! p`) resets modes, SGR pen,
//! protection, charsets, saved cursor, and palette, but omits closing an active
//! OSC 8 hyperlink. Spotting `DECSTR` as bytes flow into `Vt::feed` lets the
//! adapter inject `OSC 8;; ST` right after `CSI ! p` so soft resets and core
//! screen replays never inherit a dangling hyperlink.

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum State {
    #[default]
    Ground,
    Escape,
    EscapeIntermediate,
    CsiEntry,
    /// Saw `ESC [` followed by a single `!` intermediate and no parameters.
    CsiDecstr,
    /// Any other CSI sequence (parameters, other intermediates, or ignored CSI).
    CsiOther,
    /// Inside `ESC P ...` before a final byte enters `DcsString`.
    DcsHeader,
    /// Inside a DCS passthrough or ignored payload (high bytes are payload).
    DcsString,
    /// Inside an OSC payload (BEL/CAN/SUB/ESC exit; high bytes are payload).
    OscString,
    /// Inside a SOS, PM, or APC string (ESC/CAN/SUB/C1 exit).
    SosPmApc,
}

#[derive(Debug, Default)]
pub(crate) struct DecstrTracker {
    state: State,
}

impl DecstrTracker {
    /// Advances parser state over `bytes`, stopping immediately after the first
    /// `DECSTR` (`CSI ! p`) final byte and returning its exclusive byte offset.
    /// Returns `None` after consuming all of `bytes` when no `DECSTR` occurs.
    pub(crate) fn next_decstr_end(&mut self, bytes: &[u8]) -> Option<usize> {
        let mut idx = 0usize;
        while idx < bytes.len() {
            match self.state {
                State::Ground => {
                    // Ghostty decodes UTF-8 in ground state and ignores C1
                    // controls there; only 0x1B (ESC) leaves ground.
                    let rel = bytes[idx..].iter().position(|&b| b == 0x1b)?;
                    idx += rel + 1;
                    self.state = State::Escape;
                }
                State::OscString => {
                    let rel = bytes[idx..]
                        .iter()
                        .position(|&b| matches!(b, 0x07 | 0x18 | 0x1a | 0x1b))?;
                    let byte = bytes[idx + rel];
                    idx += rel + 1;
                    self.state = if byte == 0x1b {
                        State::Escape
                    } else {
                        State::Ground
                    };
                }
                State::DcsString => {
                    let rel = bytes[idx..]
                        .iter()
                        .position(|&b| matches!(b, 0x18 | 0x1a | 0x1b))?;
                    let byte = bytes[idx + rel];
                    idx += rel + 1;
                    self.state = if byte == 0x1b {
                        State::Escape
                    } else {
                        State::Ground
                    };
                }
                State::SosPmApc => {
                    let rel = bytes[idx..]
                        .iter()
                        .position(|&b| matches!(b, 0x18 | 0x1a | 0x1b | 0x80..=0x9f))?;
                    let byte = bytes[idx + rel];
                    idx += rel + 1;
                    self.state = anywhere_transition(byte);
                }
                _ => {
                    let byte = bytes[idx];
                    idx += 1;
                    if self.step_control(byte) {
                        return Some(idx);
                    }
                }
            }
        }
        None
    }

    /// Steps one byte in a non-ground, non-string state. Returns `true` when
    /// `byte` completes a valid `DECSTR` (`CSI ! p`).
    fn step_control(&mut self, byte: u8) -> bool {
        if matches!(byte, 0x18 | 0x1a | 0x1b | 0x80..=0x9f) {
            self.state = anywhere_transition(byte);
            return false;
        }
        match self.state {
            State::Escape => {
                self.state = match byte {
                    0x20..=0x2f => State::EscapeIntermediate,
                    b'[' => State::CsiEntry,
                    b']' => State::OscString,
                    b'P' => State::DcsHeader,
                    b'X' | b'^' | b'_' => State::SosPmApc,
                    0x30..=0x7e => State::Ground,
                    _ => State::Escape,
                };
            }
            State::EscapeIntermediate => {
                if (0x30..=0x7e).contains(&byte) {
                    self.state = State::Ground;
                }
            }
            State::CsiEntry => {
                self.state = match byte {
                    b'!' => State::CsiDecstr,
                    0x20..=0x3f => State::CsiOther,
                    0x40..=0x7e => State::Ground,
                    _ => State::CsiEntry,
                };
            }
            State::CsiDecstr => match byte {
                b'p' => {
                    self.state = State::Ground;
                    return true;
                }
                0x40..=0x7e => self.state = State::Ground,
                0x20..=0x3f => self.state = State::CsiOther,
                _ => {}
            },
            State::CsiOther => {
                if (0x40..=0x7e).contains(&byte) {
                    self.state = State::Ground;
                }
            }
            State::DcsHeader => {
                if byte == b':' || (0x40..=0x7e).contains(&byte) {
                    self.state = State::DcsString;
                }
            }
            State::Ground | State::OscString | State::DcsString | State::SosPmApc => {
                unreachable!("handled in fast path")
            }
        }
        false
    }
}

fn anywhere_transition(byte: u8) -> State {
    match byte {
        0x1b => State::Escape,
        0x90 => State::DcsHeader,
        0x98 | 0x9e | 0x9f => State::SosPmApc,
        0x9b => State::CsiEntry,
        0x9d => State::OscString,
        _ => State::Ground,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decstr_positions(chunks: &[&[u8]]) -> Vec<(usize, usize)> {
        let mut tracker = DecstrTracker::default();
        let mut hits = Vec::new();
        for (chunk_idx, &chunk) in chunks.iter().enumerate() {
            let mut offset = 0usize;
            while offset < chunk.len() {
                let Some(rel) = tracker.next_decstr_end(&chunk[offset..]) else {
                    break;
                };
                offset += rel;
                hits.push((chunk_idx, offset));
            }
        }
        hits
    }

    #[test]
    fn matches_decstr_inline_and_across_chunk_splits() {
        let input = b"pre\x18\x1b[!ppost";
        assert_eq!(decstr_positions(&[input]), vec![(0, 8)]);
        for split in 1..input.len() {
            let hits = decstr_positions(&[&input[..split], &input[split..]]);
            assert_eq!(hits.len(), 1, "split at {split}: {hits:?}");
        }
    }

    #[test]
    fn ignores_invalid_decstr_and_literal_bytes_inside_strings() {
        // Parameters or extra intermediates disqualify DECSTR.
        assert!(decstr_positions(&[b"\x1b[0!p\x1b[?!p\x1b[!!p\x1b[!0p\x1b[?25$p"]).is_empty());
        // Literal "[!p" inside OSC, DCS, and APC payloads is not DECSTR.
        assert!(
            decstr_positions(&[
                b"\x1b]0;[!p\x07",
                b"\x1bP1$r[!p\x1b\\",
                b"\x1b_Ga=T;[!p\x1b\\",
            ])
            .is_empty()
        );
        // UTF-8 multibyte text containing C1-range continuation bytes (0x9B = 0xC2 0x9B)
        // in ground state must not trigger CSI.
        assert!(decstr_positions(&[b"\xc2\x9b!p"]).is_empty());
    }

    #[test]
    fn matches_decstr_aborting_an_open_osc_or_apc_string() {
        assert_eq!(
            decstr_positions(&[b"\x1b]8;;https://example.com\x1b[!pnext"]),
            vec![(0, 28)]
        );
        assert_eq!(
            decstr_positions(&[b"\x1b_Ga=T;abc\x1b[!pnext"]),
            vec![(0, 14)]
        );
    }
}
