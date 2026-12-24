//! Worker placement in the structure read: hidden on the parent's space,
//! in creation order, with finished workers and orphans kept visible as the
//! rules require.
use super::super::{HiddenWorker, Space, read};
use crate::test_workers::{WorkerTree, app_doc};
use serde_json::{Value, json};

#[rustfmt::skip]
fn read_tree(tree: WorkerTree, doc: &Value, machine: Option<&str>) -> Vec<Space> {
    let terms = tree.terminals();
    let refs = terms.iter().collect::<Vec<_>>();
    read(&refs, doc, machine)
}
#[rustfmt::skip]
fn leaders(space: &Space) -> Vec<String> {
    space.tabs.iter().map(|tab| tab.root.terminals()[0].clone()).collect()
}
#[rustfmt::skip]
fn hidden(space: &Space) -> Vec<(&str, &str)> {
    space.workers.iter().map(|w| (w.address.as_str(), w.parent.as_str())).collect()
}
#[rustfmt::skip]
fn tree() -> WorkerTree {
    WorkerTree::new()
}

#[rustfmt::skip]
#[test]
fn workers_join_their_parents_space_in_creation_order() {
    let remote = read_tree(tree().terminal("host-a/t3", 0).plain_worker("host-a/t5", "host-a/t3", "worker-1", 1),
        &app_doc(&[("tab", "t3")]), Some("host-a"));
    assert_eq!(remote.len(), 1);
    assert_eq!(leaders(&remote[0]), ["host-a/t3"]);
    assert_eq!(remote[0].workers, [HiddenWorker { address: "host-a/t5".into(), parent: "host-a/t3".into() }]);

    let spaces = read_tree(tree().terminal("t3", 0).terminal("t4", 0).plain_worker("t5", "t3", "a", 1)
            .plain_worker("t6", "t3", "b", 2).plain_worker("t7", "t5", "c", 3), &app_doc(&[("tab", "t3"), ("x", "t4")]),
        None);
    assert_eq!(spaces.len(), 1);
    assert_eq!(leaders(&spaces[0]), ["t3", "t4"]);
    assert_eq!(hidden(&spaces[0]), [("t5", "t3"), ("t6", "t3"), ("t7", "t5")]);

    let fallback = read_tree(tree().terminal("t1", 0).plain_worker("t2", "t1", "w", 1), &Value::Null, None);
    assert_eq!(fallback.len(), 1);
    assert_eq!(fallback[0].name, "proj");
    assert_eq!(hidden(&fallback[0]), [("t2", "t1")]);

    let split_doc = json!({"spaces":[{"id":"S","name":"S","tabs":[{"id":"tab","root":{"type":"row","children":[
        {"type":"block","content":{"terminal":"t1"}},{"type":"block","content":{"terminal":"t2"}}]}}]}]});
    let split = read_tree(tree().terminal("t1", 0).terminal("t2", 0).plain_worker("t5", "t2", "w", 1), &split_doc, None);
    assert_eq!(split[0].tabs[0].root.terminals(), ["t1", "t2"]);
    assert_eq!(hidden(&split[0]), [("t5", "t2")]);
}

#[rustfmt::skip]
#[test]
fn finished_workers_are_hidden_and_live_orphans_and_labelled_workers_keep_tabs() {
    let mut done_a = crate::test_workers::plain_worker("t8", "t16", "a", 1);
    let mut done_b = crate::test_workers::plain_worker("t9", "t16", "b", 2);
    let mut done_orphan = crate::test_workers::plain_worker("t11", "t99", "c", 4);
    for terminal in [&mut done_a, &mut done_b, &mut done_orphan] {
        terminal.state = "finished".into();
    }
    let terms = tree().terminal("t16", 0).push(done_a).push(done_b).plain_worker("t10", "t99", "o", 3).push(done_orphan)
        .terminals();
    let refs = terms.iter().collect::<Vec<_>>();
    let doc = app_doc(&[("tab", "t16")]);
    let spaces = read(&refs, &doc, None);
    assert_eq!(spaces.len(), 2);
    assert_eq!(leaders(&spaces[0]), ["t16"]);
    assert!(spaces[0].workers.is_empty(), "finished workers have no rows");
    assert_eq!(spaces[1].name, "proj");
    assert_eq!(leaders(&spaces[1]), ["t10"]);

    let mut labelled = crate::test_workers::plain_worker("t5", "t3", "w", 1);
    labelled.labels.insert("herdr.space".into(), "other".into());
    let spaces = read_tree(tree().terminal("t3", 0).push(labelled), &app_doc(&[("tab", "t3")]), None);
    assert_eq!(spaces.len(), 2);
    assert!(spaces.iter().all(|space| space.workers.is_empty()));
    assert_eq!(spaces[1].tabs[0].root.terminals(), ["t5"]);
}

#[rustfmt::skip]
#[test]
fn a_worker_created_before_its_hidden_parent_falls_back_to_its_own_tab() {
    let spaces = read_tree(tree().terminal("t3", 0).plain_worker("t5", "t3", "parent", 2)
            .plain_worker("t4", "t5", "early", 1), &app_doc(&[("tab", "t3")]), None);
    assert_eq!(spaces.len(), 2);
    assert_eq!(leaders(&spaces[0]), ["t3"]);
    assert_eq!(hidden(&spaces[0]), [("t5", "t3")]);
    assert_eq!(spaces[1].name, "proj");
    assert_eq!(leaders(&spaces[1]), ["t4"]);
    assert!(spaces[1].workers.is_empty());
}
