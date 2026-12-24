//! SSH-tunneled Docker exec endpoint parsing, allowlist validation, argv,
//! CorePin, and real POSIX shell unquoting tests.

#[cfg(unix)]
#[path = "../common/tmp.rs"]
pub(crate) mod tmp;

mod argv_control;
mod parse;
mod pin_and_shell;
