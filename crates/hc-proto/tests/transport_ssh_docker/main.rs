//! SSH-tunneled Docker exec transport tests using scripted fake-ssh helpers.
#![cfg(unix)]

#[path = "../common/tmp.rs"]
pub(crate) mod tmp;

mod argv_and_env;
mod fixtures;
mod lifecycle;
