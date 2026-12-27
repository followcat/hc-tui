//! Terminal snapshot ABI at the pinned Ghostty submodule revision, from
//! `vendor/ghostty/include/ghostty/vt/snapshot.h`.
use std::ffi::c_void;

use super::Terminal;

pub type SnapshotDecoder = *mut c_void;

unsafe extern "C" {
    pub fn ghostty_snapshot_encode_alloc(
        terminal: Terminal,
        allocator: *const c_void,
        out: *mut *mut u8,
        out_len: *mut usize,
    ) -> i32;
    pub fn ghostty_snapshot_decoder_new_buf(
        allocator: *const c_void,
        out: *mut SnapshotDecoder,
        bytes: *const u8,
        len: usize,
    ) -> i32;
    pub fn ghostty_snapshot_decoder_free(decoder: SnapshotDecoder);
    pub fn ghostty_snapshot_decoder_ready(decoder: SnapshotDecoder, out: *mut Terminal) -> i32;
}
