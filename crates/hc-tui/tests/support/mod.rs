//! Test-only helpers shared by the binary-level tests.
#![allow(dead_code)]

#[path = "../../src/test_support.rs"]
mod test_dir;

// Each test binary uses only some of these.
#[allow(unused_imports)]
pub use test_dir::TestDir;
#[cfg(unix)]
#[allow(unused_imports)]
pub use test_dir::system_path;
