use super::super::ratio_tests::{error, result};
use super::super::tests::{hello, next, request, store};
use super::super::{Action, edit};
use super::*;
use crate::structure::{Adoption, TabLayout, Tree};
use serde_json::json;

fn ids(names: &[&str]) -> Vec<String> {
    names.iter().map(|name| (*name).to_owned()).collect()
}

fn moving(moved: &[&str], before: &[&str], known: &[&str]) -> SpaceMove {
    SpaceMove {
        machine: None,
        moved: ids(moved),
        before: ids(before),
        known: ids(known),
    }
}

fn ordered(stored: &[&str]) -> Document {
    let mut document = Document::default();
    document.spaces.insert(String::new(), ids(stored));
    document
}

#[test]
fn a_move_goes_in_front_of_its_target_or_to_the_end() {
    let known = ["a", "b", "c", "d"];
    for (moved, before, expected) in [
        ("d", &["a"][..], ["d", "a", "b", "c"]),
        ("a", &["d"][..], ["b", "c", "a", "d"]),
        ("b", &[][..], ["a", "c", "d", "b"]),
    ] {
        let mut document = Document::default();
        moving(&[moved], before, &known).apply(&mut document);
        assert_eq!(document.spaces[""], expected, "{moved} before {before:?}");
    }
}

#[test]
fn a_repository_moves_whole_and_is_landed_in_front_of_whole() {
    // The stored list may hold a repository's checkouts apart; the sidebar
    // shows them where the first one stands.
    let stored = ["wt-1", "x", "main", "wt-2", "y"];
    let group = ["main", "wt-1", "wt-2"];
    let mut document = ordered(&stored);
    moving(&["y"], &group, &stored).apply(&mut document);
    assert_eq!(document.spaces[""], ["y", "wt-1", "x", "main", "wt-2"]);
    let mut document = ordered(&stored);
    moving(&group, &["y"], &stored).apply(&mut document);
    assert_eq!(document.spaces[""], ["x", "main", "wt-1", "wt-2", "y"]);
}

#[test]
fn closed_workspaces_leave_the_list_and_ones_still_unseen_stay() {
    let mut document = ordered(&["closed", "a", "unseen", "b"]);
    for (space, root) in [("closed", None), ("unseen", Some(Tree::pane("t9")))] {
        document.tabs.insert(
            format!("0:/{space}/tab:1:x"),
            TabLayout {
                root,
                ..Default::default()
            },
        );
    }
    moving(&["b"], &["a"], &["a", "b", "new"]).apply(&mut document);
    assert_eq!(document.spaces[""], ["b", "a", "unseen", "new"]);
}

#[test]
fn each_machine_has_its_own_list() {
    let mut document = ordered(&["b", "a"]);
    let mut remote = moving(&["b"], &["a"], &["a", "b"]);
    remote.machine = Some("host-a".into());
    remote.apply(&mut document);
    assert_eq!(document.spaces[""], ["b", "a"]);
    assert_eq!(document.spaces["host-a"], ["b", "a"]);
}

#[test]
fn a_promoted_folder_workspace_keeps_its_place_and_a_stale_drag_still_moves_it() {
    let (folder, stable) = ("cwd:10:/home/user", "space:4:work");
    let mut document = ordered(&["a", folder, "b"]);
    document.adoptions.insert(
        tab_key(None, folder),
        Adoption {
            space: "work".into(),
            ..Default::default()
        },
    );
    // Renamed only: the terminals still project under the folder id.
    let mut renamed = document.clone();
    moving(&[folder], &["a"], &["a", folder, "b"]).apply(&mut renamed);
    assert_eq!(renamed.spaces[""], [folder, "a", "b"]);

    edit::migrate(
        &mut document,
        &[(tab_key(None, folder), tab_key(None, stable))],
    );
    assert_eq!(document.spaces[""], ["a", folder, stable, "b"]);
    document.tabs.insert(
        tab_key(None, &format!("{stable}/tab:1:x")),
        TabLayout {
            root: Some(Tree::pane("t1")),
            ..Default::default()
        },
    );
    moving(&[folder], &[], &["a", folder, "b"]).apply(&mut document);
    assert_eq!(document.spaces[""], ["a", "b", folder, stable]);
}

#[test]
fn a_document_without_an_order_does_not_gain_the_field() {
    let value = serde_json::to_value(Document::default()).unwrap();
    assert!(value.get("spaces").is_none(), "{value}");
}

#[tokio::test]
async fn a_conflicting_reorder_is_kept_when_the_move_is_retried() {
    let (mut store, mut core) = store();
    // What each attempt reads, and the order it then asks to store.
    let attempts = [
        (json!(null), json!({"":["c","a","b"]})),
        (
            json!({"schema":1,"future":{"preserve":true},"spaces":{"":["b","a","c"]}}),
            json!({"":["b","c","a"]}),
        ),
    ];
    let server = tokio::spawn(async move {
        hello(&mut core, &["doc.get", "doc.set"]).await;
        let mut writes = Vec::new();
        for (version, (value, spaces)) in (1..).zip(attempts) {
            if let Some(refused) = writes.last() {
                error(&mut core, refused, "conflict").await;
            }
            let read = next(&mut core, "doc.get").await;
            let reply = json!({"version":version,"value":value});
            core.reply(&read["id"], reply).await;
            let write = next(&mut core, "doc.set").await;
            assert_eq!(write["params"]["version"], version);
            assert_eq!(write["params"]["value"]["spaces"], spaces);
            writes.push(write);
        }
        let last = writes.last().unwrap();
        assert_eq!(last["params"]["value"]["future"]["preserve"], true);
        core.reply(&last["id"], json!({"version":3})).await;
    });
    let action = Action::MoveSpaces(moving(&["c"], &["a"], &["a", "b", "c"]));
    store.submit(request(action)).unwrap();
    let written = result(&mut store).await.unwrap().unwrap_written();
    assert_eq!(written.version, 3);
    server.await.unwrap();
}
