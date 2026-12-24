//! `ProjectCache` structural invalidation for worker parent links: a changed
//! parent re-reads the structure.

use super::tests::{assert_same_projection, set_doc};
use super::*;
use crate::sidebar::fixture::{term, view};

#[rustfmt::skip]
fn worker_view(parent: Option<&str>) -> View {
    let mut worker = term("t5");
    worker.parent = parent.map(str::to_owned);
    worker.created_ms = 1;
    let mut view = view(vec![term("t3"), worker], vec![]);
    set_doc(&mut view, None, "herdr-app",
        serde_json::json!({"spaces": [{"id": "S", "name": "S", "folder": "/home/user/proj",
            "tabs": [{"id": "tab", "root": {"type": "block", "content": {"terminal": "t3"}}}]}]}));
    view
}

#[rustfmt::skip]
#[test]
fn a_changed_parent_re_reads_the_structure() {
    let mut cache = ProjectCache::default();
    let nested = worker_view(Some("t3"));
    assert_eq!(cache.project(&nested, Some("t3")).snapshot.workspaces.len(), 1,
        "the worker is hidden in its parent's space"
    );
    let orphaned = worker_view(None);
    let cached = cache.project(&orphaned, Some("t3"));
    assert_eq!(cached.snapshot.workspaces.len(), 2, "the orphan is placed on its own");
    assert_same_projection(&cached, &crate::project::project(&orphaned, Some("t3")));
}
