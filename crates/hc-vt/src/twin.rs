//! A second terminal in the state of a first one, for a caller that needs
//! the program's modes but not its screen history or pictures.
use std::ptr;

use crate::ffi;
use crate::vt::{Error, Vt};

/// Frees the encoded snapshot on every exit path.
struct Encoded(*mut u8, usize);

impl Drop for Encoded {
    fn drop(&mut self) {
        unsafe { ffi::ghostty_free(ptr::null(), self.0, self.1) };
    }
}

/// Frees the decoder on every exit path. A terminal it returned is ours.
struct Decoder(ffi::SnapshotDecoder);

impl Drop for Decoder {
    fn drop(&mut self) {
        unsafe { ffi::ghostty_snapshot_decoder_free(self.0) };
    }
}

fn check(rc: i32) -> Result<(), Error> {
    (rc == ffi::SUCCESS).then_some(()).ok_or(Error::Ghostty(rc))
}

impl Vt {
    /// A new terminal with this one's screen, cursor, modes and keyboard
    /// state, but without scrollback and without images. Host facts (default
    /// colors, cell pitch) start at the defaults of [`Vt::new`].
    ///
    /// Fails while an escape sequence is only half received: libghostty
    /// cannot encode that state here.
    pub fn twin(&self) -> Result<Vt, Error> {
        let mut encoded = Encoded(ptr::null_mut(), 0);
        let mut decoder = Decoder(ptr::null_mut());
        let mut raw = ptr::null_mut();
        unsafe {
            check(ffi::ghostty_snapshot_encode_alloc(
                self.raw,
                ptr::null(),
                &mut encoded.0,
                &mut encoded.1,
            ))?;
            check(ffi::ghostty_snapshot_decoder_new_buf(
                ptr::null(),
                &mut decoder.0,
                encoded.0,
                encoded.1,
            ))?;
            // READY comes before the scrollback, which stays undecoded.
            check(ffi::ghostty_snapshot_decoder_ready(decoder.0, &mut raw))?;
        }
        drop(decoder);
        let mut twin = Vt::wrap(raw, 0);
        // `wrap` turns grapheme clusters on, also when the program had
        // turned them off.
        if !self.mode(2027)? {
            twin.feed(b"\x1b[?2027l");
        }
        if self.kitty_graphics_enabled() {
            twin.enable_kitty_graphics()?;
        }
        // Reports caused by setting the twin up answer no question.
        twin.take_replies()?;
        Ok(twin)
    }
}
