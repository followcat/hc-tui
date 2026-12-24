//! Shared membership predicate that every structure re-read uses so worker
//! parent chains agree with the projection.
use super::*;

/// Whether the projection lists `term` at all: not hidden by a matching
/// `closed` entry, and not a popup-owned terminal — client chrome, not a
/// layout terminal, like the reference's client-local popup runtime. Every
/// re-read that must agree with the projection about which terminals exist
/// (a worker's parent chain) uses the same test.
pub(crate) fn projected(term: &Terminal, closed: &BTreeMap<String, u64>) -> bool {
    closed.get(&term.address) != Some(&term.created_ms)
        && !term.labels.contains_key(crate::app::popup::POPUP_LABEL)
}
