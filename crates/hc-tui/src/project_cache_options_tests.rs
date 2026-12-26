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

#[test]
fn a_first_status_report_re_reads_the_structure_only_for_popup_orphans() {
    let mut silent = crate::test_workers::orphan("t5", 1);
    silent.status = None;
    let before = view(vec![term("t3"), silent], vec![]);
    let after = view(
        vec![term("t3"), crate::test_workers::orphan("t5", 1)],
        vec![],
    );
    for popup_orphans in [false, true] {
        let mut cache = ProjectCache::with_popup_orphans(popup_orphans);
        cache.project(&before, Some("t3"));
        let spaces = Arc::clone(&cache.endpoints[&None].spaces);
        let cached = cache.project(&after, Some("t3"));
        assert_eq!(
            !Arc::ptr_eq(&spaces, &cache.endpoints[&None].spaces),
            popup_orphans
        );
        let fresh = ProjectCache::with_popup_orphans(popup_orphans).project(&after, Some("t3"));
        assert_same_projection(&cached, &fresh);
    }
}

#[test]
fn switching_popup_orphans_is_never_an_unchanged_publish() {
    let view = view(vec![term("t3")], vec![]);
    let mut cache = ProjectCache::default();
    cache.project(&view, Some("t3"));
    cache.set_popup_orphans(false);
    assert!(cache.is_unchanged(&view, Some("t3")));
    cache.set_popup_orphans(true);
    assert!(!cache.is_unchanged(&view, Some("t3")));
}
