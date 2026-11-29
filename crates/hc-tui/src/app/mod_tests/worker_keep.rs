//! Keeping a hidden worker: it joins its parent's space with a new tab,
//! promoting a folder space on the way, whichever space has focus and
//! whichever dialog it is kept from.
use super::agent_fixtures::spaced;
use super::image_paste::{core_id, operations, settle};
use super::keep_folder::{inventory_of, is_minted, methods, serve};
use super::worker_popup::{child, press, row_app};
use super::*;
use crate::sidebar::fixture::{agent, machine};
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// The calls of a keep into a space that already has an id: the incarnation
/// check, the worker's label, the layout write and the keep.
const JOIN: [&str; 5] = [
    "terminal.get",
    "terminal.label",
    "doc.get",
    "doc.set",
    "terminal.keep",
];

/// A parent `t3` with no labels (a folder space) and its worker `t5`.
fn folder_app() -> App {
    let mut app = row_app(vec![agent("t3", "working"), child("t5", "t3", 1)], vec![]);
    app.focused = Some("t3".into());
    app.refresh_projection();
    app
}

/// Spaces `S` (parent `t3`, worker `t5`) and `U` (`t9`), with `U` focused.
fn other_space_app(parent: hc_proto::terminal::Terminal) -> App {
    let mut app = row_app(
        vec![parent, child("t5", "t3", 1), spaced("t9", "U", 2)],
        vec![],
    );
    app.focused = Some("t9".into());
    app.refresh_projection();
    app
}

/// Open the worker popup on `t5` and press `↗ keep`, with the core's calls
/// served from the app's own inventory and `doc`; returns what it saw and
/// the final document once the action settled.
async fn keep_through_popup(app: &mut App, doc: Value) -> (Vec<(String, Value)>, Value) {
    let rx = operations(app);
    core_id(app, "core-fake-1");
    let server = serve(rx, inventory_of(app), doc);
    app.open_worker_popup("t5".into());
    draw_to(app, 120, 40);
    assert_eq!(app.worker_popup_terminal(), Some("t5"), "the popup is open");
    let keep = app.hit_map.extra.popup_buttons.expect("buttons").keep;
    press(app, keep);
    assert!(app.popup.is_none(), "keeping closes the popup");
    assert!(
        app.notice.is_none(),
        "{:?}",
        app.notice.as_ref().map(|n| &n.body)
    );
    settle(app).await;
    server.await.unwrap()
}

fn adoption_of(app: &App, space: &str, tab: &str) -> Value {
    let snapshot = &app.projection.snapshot;
    let (workspace, tab_id) = (
        &snapshot.workspaces[0].workspace_id,
        &snapshot.tabs[0].tab_id,
    );
    json!({"schema":1,"adoptions":{ crate::project::layout_key(None, workspace): crate::structure::Adoption {
        space: space.into(),
        tabs: BTreeMap::from([(crate::project::layout_key(None, tab_id), tab.into())]),
        name: "proj".into(),
        ..Default::default()
    }}})
}

#[tokio::test]
async fn keep_from_a_folder_space_agrees_the_adoption_then_labels_the_worker_with_it() {
    let mut app = folder_app();
    // Another client promoted this folder first, under a different id.
    let stored = adoption_of(&app, "agreed", "agreed-tab");
    let (calls, doc) = keep_through_popup(&mut app, stored).await;
    assert_eq!(
        methods(&calls),
        [
            "terminal.get",
            "doc.get",
            "doc.set",
            "terminal.get",
            "terminal.label",
            "terminal.keep",
            "terminal.label",
            "doc.get",
            "doc.set",
            "terminal.keep",
        ]
    );
    assert_eq!(
        calls[0].1["terminal"], "t5",
        "the incarnation check is first"
    );
    // The parent's tab carries the agreed identity.
    assert_eq!(calls[4].1["terminal"], "t3");
    assert_eq!(
        calls[4].1["labels"],
        json!({"herdr.space":"agreed","herdr.tab":"agreed-tab"})
    );
    // The worker is labelled with the agreed space and a new tab.
    let worker = &calls[6].1;
    assert_eq!(worker["terminal"], "t5");
    assert_eq!(worker["labels"]["herdr.space"], "agreed");
    assert!(is_minted(&worker["labels"]["herdr.tab"]), "{worker}");
    assert!(worker["labels"].get("herdr.seen").is_none());
    assert_eq!(doc["focus"], "t5", "focus moves to the kept tab");
    assert_eq!(calls[9].1, json!({"terminal":"t5","keep":true}));
}

#[tokio::test]
async fn keep_from_a_never_promoted_folder_gives_one_readable_space_of_two_tabs() {
    let mut app = folder_app();
    let (calls, doc) = keep_through_popup(&mut app, Value::Null).await;
    let adoptions = doc["adoptions"].as_object().expect("an adoption");
    assert_eq!(adoptions.len(), 1);
    let adoption = adoptions.values().next().unwrap();
    assert_eq!(adoption["name"], "proj", "the folder's name is the label");
    let tabs = adoption["tabs"].as_object().unwrap();
    assert_eq!(tabs.len(), 1, "the parent's tab is in the adoption");
    // Both the parent's tab and the worker's carry the same minted space.
    let parent = calls
        .iter()
        .find(|(m, p)| m == "terminal.label" && p["terminal"] == "t3")
        .expect("the parent is labelled");
    let worker = calls
        .iter()
        .find(|(m, p)| m == "terminal.label" && p["terminal"] == "t5")
        .expect("the worker is labelled");
    assert_eq!(parent.1["labels"]["herdr.space"], adoption["space"]);
    assert_eq!(worker.1["labels"]["herdr.space"], adoption["space"]);
    assert_ne!(
        parent.1["labels"]["herdr.tab"],
        worker.1["labels"]["herdr.tab"]
    );
}

#[tokio::test]
async fn keep_with_focus_in_another_space_targets_the_parents_space() {
    let mut app = other_space_app(spaced("t3", "S", 0));
    let (calls, doc) = keep_through_popup(&mut app, Value::Null).await;
    assert_eq!(methods(&calls), JOIN);
    let labels = &calls[1].1["labels"];
    assert_eq!(labels["herdr.space"], "S", "not the focused space, U");
    assert!(is_minted(&labels["herdr.tab"]));
    assert_eq!(doc["focus"], "t5");
    let space_key = crate::project::layout_key(None, "space:1:S");
    assert!(
        doc["active"].get(&space_key).is_some(),
        "the kept tab is active in the parent's space: {doc}"
    );
}

/// An app space `S` holding `t3` in a tab `tab` of the app document.
fn app_space_doc() -> Arc<hc_proto::watch::Document> {
    Arc::new(hc_proto::watch::Document {
        value: json!({"spaces": [{"id": "S", "name": "S", "folder": "/home/user/proj",
            "tabs": [{"id": "tab", "root": {"type": "block", "content": {"terminal": "t3"}}}]}]}),
        version: 1,
        ..Default::default()
    })
}

#[tokio::test]
async fn keep_into_a_space_that_has_an_id_labels_only_the_worker() {
    // A labelled space whose parent sits in its default tab (no tab label),
    // and an app space whose member has no label at all: both would be
    // promoted by a split, and neither is by a keep.
    let mut default_tab = agent("t3", "working");
    default_tab.labels.insert("herdr.space".into(), "S".into());
    let mut app = other_space_app(default_tab);
    let (calls, doc) = keep_through_popup(&mut app, Value::Null).await;
    assert_eq!(methods(&calls), JOIN, "labelled space");
    assert_eq!(calls[1].1["terminal"], "t5");
    assert_eq!(calls[1].1["labels"]["herdr.space"], "S");
    assert!(
        doc.get("adoptions")
            .is_none_or(|a| a.as_object().unwrap().is_empty())
    );

    let mut app = other_space_app(agent("t3", "working"));
    app.view.documents_mut().insert(
        hc_proto::watch::DocKey {
            machine: None,
            name: "herdr-app".into(),
        },
        app_space_doc(),
    );
    app.refresh_projection();
    let (calls, doc) = keep_through_popup(&mut app, Value::Null).await;
    assert_eq!(methods(&calls), JOIN, "app space");
    assert_eq!(calls[1].1["terminal"], "t5");
    assert_eq!(calls[1].1["labels"]["herdr.space"], "S");
    assert!(
        doc.get("adoptions")
            .is_none_or(|a| a.as_object().unwrap().is_empty())
    );
}

#[tokio::test]
async fn peek_keep_of_a_hidden_worker_takes_the_same_path() {
    let mut app = other_space_app(spaced("t3", "S", 0));
    let rx = operations(&mut app);
    core_id(&mut app, "core-fake-1");
    let server = serve(rx, inventory_of(&app), Value::Null);
    app.open_peek("t5".into());
    let enter = term_key(hc_vt::Key::Enter, hc_vt::Mods::NONE, hc_vt::Action::Press);
    assert!(app.peek_key(&enter));
    assert!(app.notice.is_none());
    settle(&mut app).await;
    let (calls, _) = server.await.unwrap();
    assert_eq!(methods(&calls), JOIN);
    assert_eq!(
        calls[1].1["labels"]["herdr.space"], "S",
        "the parent's space"
    );
}

#[tokio::test]
async fn keep_of_a_remote_worker_writes_only_that_machines_keys() {
    // The same folder here and on `host-a`: one workspace id for both.
    let mut app = row_app(
        vec![
            agent("t1", "working"),
            agent("host-a/t3", "working"),
            child("host-a/t5", "host-a/t3", 1),
        ],
        vec![machine("host-a", "connected")],
    );
    app.focused = Some("host-a/t3".into());
    app.refresh_projection();
    let rx = operations(&mut app);
    core_id(&mut app, "core-fake-1");
    let server = serve(rx, inventory_of(&app), Value::Null);
    app.open_worker_popup("host-a/t5".into());
    draw_to(&mut app, 120, 40);
    let keep = app.hit_map.extra.popup_buttons.expect("buttons").keep;
    press(&mut app, keep);
    assert!(app.notice.is_none());
    settle(&mut app).await;
    let (calls, doc) = server.await.unwrap();
    assert_eq!(calls[0].1["terminal"], "host-a/t5");
    let labelled = calls
        .iter()
        .filter(|(m, _)| m == "terminal.label")
        .map(|(_, p)| p["terminal"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(labelled, ["host-a/t3", "host-a/t5"], "no local terminal");
    for section in ["adoptions", "tabs", "order", "active"] {
        let keys = doc[section].as_object().expect(section);
        assert!(!keys.is_empty(), "{section}");
        assert!(
            keys.keys().all(|key| key.starts_with("6:host-a/")),
            "{section}: {:?}",
            keys.keys().collect::<Vec<_>>()
        );
    }
}

/// Open the popup on `t5` from `U`'s tab, then change the world under it
/// with `change`, and press `↗ keep`: a notice, the popup still open and
/// nothing submitted.
async fn keep_after(change: impl FnOnce(&mut App)) {
    let mut app = other_space_app(spaced("t3", "S", 0));
    operations(&mut app);
    core_id(&mut app, "core-fake-1");
    app.open_worker_popup("t5".into());
    draw_to(&mut app, 120, 40);
    assert_eq!(app.worker_popup_terminal(), Some("t5"), "the popup is open");
    change(&mut app);
    app.refresh_projection();
    draw_to(&mut app, 120, 40);
    assert_eq!(
        app.worker_popup_terminal(),
        Some("t5"),
        "the popup stays open: it is U's, whose tab keeps focus"
    );
    let keep = app.hit_map.extra.popup_buttons.expect("buttons").keep;
    press(&mut app, keep);
    let notice = app.notice.as_ref().expect("a notice");
    assert_eq!(notice.title, "Keep unavailable");
    assert_eq!(app.pending_actions, 0, "nothing was submitted");
    assert_eq!(app.worker_popup_terminal(), Some("t5"), "still open");
}

fn publish(app: &mut App, edit: impl FnOnce(&mut Vec<hc_proto::terminal::Terminal>)) {
    let mut terms: Vec<_> = app.view.inventory.terminals().values().cloned().collect();
    edit(&mut terms);
    let seq = app.view.inventory.seq() + 1;
    app.view.inventory_mut().replace(seq, terms);
}

#[tokio::test]
async fn keep_after_the_parent_left_is_refused_and_leaves_the_popup_open() {
    keep_after(|app| publish(app, |terms| terms.retain(|t| t.address != "t3"))).await;
}

#[tokio::test]
async fn keep_after_another_client_kept_the_worker_is_refused_and_leaves_the_popup_open() {
    keep_after(|app| {
        publish(app, |terms| {
            let worker = terms.iter_mut().find(|t| t.address == "t5").unwrap();
            worker.labels.insert("herdr.space".into(), "S".into());
            worker.labels.insert("herdr.tab".into(), "kept".into());
        })
    })
    .await;
}

#[tokio::test]
async fn peek_keep_of_a_worker_that_stopped_being_hidden_takes_todays_path() {
    let mut app = other_space_app(spaced("t3", "S", 0));
    let rx = operations(&mut app);
    core_id(&mut app, "core-fake-1");
    app.open_peek("t5".into());
    // Another client kept it into `S` meanwhile: it has a tab of its own.
    publish(&mut app, |terms| {
        let worker = terms.iter_mut().find(|t| t.address == "t5").unwrap();
        worker.labels.insert("herdr.space".into(), "S".into());
        worker.labels.insert("herdr.tab".into(), "kept".into());
    });
    app.refresh_projection();
    let server = serve(rx, inventory_of(&app), Value::Null);
    let enter = term_key(hc_vt::Key::Enter, hc_vt::Mods::NONE, hc_vt::Action::Press);
    assert!(app.peek_key(&enter));
    settle(&mut app).await;
    let (calls, _) = server.await.unwrap();
    assert_eq!(methods(&calls), JOIN);
    assert_eq!(
        calls[1].1["labels"]["herdr.space"], "U",
        "the focused space, as for any terminal"
    );
}
