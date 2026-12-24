use super::super::ratio_tests::{error, result};
use super::super::tests::{hello, next, request, store};
use super::super::{Action, edit};
use super::*;
use crate::structure::Adoption;
use serde_json::{Value, json};

fn ids(names: &[&str]) -> Vec<String> {
    names.iter().map(|name| (*name).to_owned()).collect()
}

/// `known` are workspaces on their own.
fn moving(moved: &[&str], before: &[&str], known: &[&str]) -> SpaceMove {
    SpaceMove {
        machine: None,
        moved: ids(moved),
        before: ids(before),
        known: known.iter().map(|id| ids(&[*id])).collect(),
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
    let known = vec![ids(&group), ids(&["x"]), ids(&["y"])];
    for (moved, before, expected) in [
        (&["y"][..], &group[..], ["y", "main", "wt-1", "wt-2", "x"]),
        (&group[..], &["y"][..], ["x", "main", "wt-1", "wt-2", "y"]),
    ] {
        let mut document = ordered(&stored);
        let known = known.clone();
        SpaceMove {
            known,
            ..moving(moved, before, &[])
        }
        .apply(&mut document);
        assert_eq!(document.spaces[""], expected, "{moved:?}");
    }
}

#[test]
fn a_worktree_opened_after_the_last_move_joins_its_repository() {
    let mut document = ordered(&["docs", "main", "wt-1", "tools"]);
    SpaceMove {
        known: vec![
            ids(&["docs"]),
            ids(&["main", "wt-1", "wt-2"]),
            ids(&["tools"]),
        ],
        ..moving(&["docs"], &[], &[])
    }
    .apply(&mut document);
    let expected = ["main", "wt-1", "wt-2", "tools", "docs"];
    assert_eq!(document.spaces[""], expected);
}

#[test]
fn workspaces_unknown_to_the_client_keep_their_places() {
    let mut document = ordered(&["first", "a", "between", "b"]);
    moving(&["b"], &["a"], &["a", "b", "new"]).apply(&mut document);
    let expected = ["first", "b", "a", "between", "new"];
    assert_eq!(document.spaces[""], expected);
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
    let (folder, stable) = (FOLDER, STABLE);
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
    assert_eq!(renamed.spaces[""], [folder, stable, "a", "b"]);

    edit::migrate(
        &mut document,
        &[(tab_key(None, folder), tab_key(None, stable))],
    );
    assert_eq!(document.spaces[""], ["a", folder, stable, "b"]);
    moving(&[folder], &[], &["a", folder, "b"]).apply(&mut document);
    assert_eq!(document.spaces[""], ["a", "b", folder, stable]);
}

#[test]
fn a_document_without_an_order_does_not_gain_the_field() {
    let value = serde_json::to_value(Document::default()).unwrap();
    assert!(value.get("spaces").is_none(), "{value}");
}

/// Submits `moved` to a core that refuses the first write with a conflict.
/// `attempts` hold what each read returns and the order it must ask to store.
async fn retried(moved: SpaceMove, attempts: [(Value, Value); 2]) {
    let (mut store, mut core) = store();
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
    store.submit(request(Action::MoveSpaces(moved))).unwrap();
    let written = result(&mut store).await.unwrap().unwrap_written();
    assert_eq!(written.version, 3);
    server.await.unwrap();
}

#[tokio::test]
async fn a_conflicting_reorder_is_kept_when_the_move_is_retried() {
    let newer = json!({"schema":1,"future":{"preserve":true},"spaces":{"":["b","a","c"]}});
    let attempts = [
        (json!(null), json!({"":["c","a","b"]})),
        (newer, json!({"":["b","c","a"]})),
    ];
    retried(moving(&["c"], &["a"], &["a", "b", "c"]), attempts).await;
}

#[tokio::test]
async fn a_retry_keeps_a_workspace_only_the_other_client_has_seen() {
    // `x` has no stored tab: many live workspaces never get one.
    let newer = json!({"schema":1,"future":{"preserve":true},"spaces":{"":["x","a","b"]}});
    let attempts = [
        (json!(null), json!({"":["b","a"]})),
        (newer, json!({"":["x","b","a"]})),
    ];
    retried(moving(&["b"], &["a"], &["a", "b"]), attempts).await;
}

const FOLDER: &str = "cwd:10:/home/user";
const STABLE: &str = "space:4:work";

/// What another client left behind: `FOLDER` became `STABLE`, and `spaces`.
fn promoted(spaces: Value) -> Value {
    let folder = tab_key(None, FOLDER);
    let adoption = Adoption {
        space: "work".into(),
        ..Default::default()
    };
    json!({
        "schema": 1,
        "future": {"preserve": true},
        "adoptions": {folder: adoption},
        "spaces": spaces,
    })
}

#[tokio::test]
async fn a_retry_moves_a_workspace_promoted_before_any_order_was_stored() {
    let attempts = [
        (json!(null), json!({"":[FOLDER, "a", "b"]})),
        (promoted(json!({})), json!({"":[FOLDER, STABLE, "a", "b"]})),
    ];
    retried(moving(&[FOLDER], &["a"], &["a", "b", FOLDER]), attempts).await;
}

#[tokio::test]
async fn a_retry_lands_in_front_of_a_target_that_was_promoted() {
    let newer = promoted(json!({"":["a", STABLE, "b", "c"]}));
    let attempts = [
        (json!(null), json!({"":["a", "c", FOLDER, "b"]})),
        (newer, json!({"":["a", "c", FOLDER, STABLE, "b"]})),
    ];
    let known = ["a", FOLDER, "b", "c"];
    retried(moving(&["c"], &[FOLDER], &known), attempts).await;
}
