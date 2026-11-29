//! Keeping and splitting in an unlabelled folder space, as before worker
//! keep: Peek's keep of an ordinary terminal still mints the space id it
//! always did, and a split in a remote folder space still promotes that
//! machine's space only.
use super::endpoint_nav::{app_multi, pending_attach};
use super::image_paste::{core_id, operations, settle};
use super::worker_popup::child;
use super::*;
use crate::sidebar::fixture::{agent, machine};
use serde_json::{Value, json};
use std::time::Duration;

const METHODS: &[&str] = &[
    "terminal.get",
    "terminal.label",
    "doc.get",
    "doc.set",
    "terminal.keep",
];

/// What the fake core saw: each call's method and params, in order.
pub(super) type Calls = Vec<(String, Value)>;

/// A fake core that serves a keep. `terminals` are the inventory's
/// `(address, created_ms, labels)` for `terminal.get`; `doc` is the stored
/// `hc-tui` document, which `doc.set` replaces. Returns every call, in order,
/// and the final document, once nothing has arrived for a moment.
pub(super) fn serve(
    mut rx: mpsc::Receiver<crate::testcore::FakeCore>,
    terminals: Vec<(String, u64, Value)>,
    doc: Value,
) -> tokio::task::JoinHandle<(Calls, Value)> {
    tokio::spawn(async move {
        let mut core = rx.recv().await.unwrap();
        core.read_hello().await;
        core.answer_hello(true, METHODS, &[]).await;
        let (mut doc, mut version) = (doc, 1u64);
        let mut calls = Calls::new();
        while let Ok(request) =
            tokio::time::timeout(Duration::from_millis(300), core.read_request()).await
        {
            let method = request["method"].as_str().unwrap().to_owned();
            let params = request["params"].clone();
            let result = match method.as_str() {
                "terminal.get" => {
                    let address = params["terminal"].as_str().unwrap();
                    let (_, created_ms, labels) = terminals
                        .iter()
                        .find(|(id, ..)| id == address)
                        .unwrap_or_else(|| panic!("no terminal {address}"));
                    let mut term = crate::testcore::minimal_terminal();
                    term["address"] = json!(address);
                    term["created_ms"] = json!(created_ms);
                    term["labels"] = labels.clone();
                    term
                }
                "doc.get" => json!({"value": doc, "version": version}),
                "doc.set" => {
                    doc = params["value"].clone();
                    version += 1;
                    json!({"version": version})
                }
                _ => json!({}),
            };
            core.reply(&request["id"], result).await;
            calls.push((method, params));
        }
        (calls, doc)
    })
}

/// The inventory's terminals as `serve` wants them.
pub(super) fn inventory_of(app: &App) -> Vec<(String, u64, Value)> {
    app.view
        .inventory
        .terminals()
        .values()
        .map(|t| (t.address.clone(), t.created_ms, json!(t.labels)))
        .collect()
}

/// The methods of `calls`, in order.
pub(super) fn methods(calls: &Calls) -> Vec<&str> {
    calls.iter().map(|(method, _)| method.as_str()).collect()
}

/// A minted identity: 32 lowercase hex digits.
pub(super) fn is_minted(id: &Value) -> bool {
    id.as_str()
        .is_some_and(|id| id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()))
}

#[tokio::test]
async fn peek_keep_of_an_ordinary_terminal_in_a_folder_space_sends_its_usual_calls() {
    let mut app = app_multi(vec![agent("t3", "working"), agent("t4", "idle")], vec![]);
    app.area = (120, 40);
    pending_attach(&mut app);
    let rx = operations(&mut app);
    core_id(&mut app, "core-fake-1");
    app.focused = Some("t3".into());
    app.refresh_projection();
    let server = serve(rx, inventory_of(&app), Value::Null);
    app.open_peek("t4".into());
    let enter = term_key(hc_vt::Key::Enter, hc_vt::Mods::NONE, hc_vt::Action::Press);
    assert!(app.peek_key(&enter));
    settle(&mut app).await;
    let (calls, doc) = server.await.unwrap();
    assert_eq!(
        methods(&calls),
        [
            "terminal.get",
            "terminal.label",
            "doc.get",
            "doc.set",
            "terminal.keep"
        ]
    );
    // The label shape: a minted space and tab, and no `herdr.seen`.
    let labels = &calls[1].1["labels"];
    assert_eq!(calls[1].1["terminal"], "t4");
    assert_eq!(labels.as_object().unwrap().len(), 2, "{labels}");
    assert!(is_minted(&labels["herdr.space"]) && is_minted(&labels["herdr.tab"]));
    assert_eq!(calls[4].1, json!({"terminal":"t4","keep":true}));
    assert!(
        doc.get("adoptions")
            .is_none_or(|a| a.as_object().unwrap().is_empty()),
        "no adoption is written: {doc}"
    );
}

/// Peek's keep of an ordinary terminal must not touch the focused tab's saved
/// layout: `creation(None, false)` starts from the focused tab's keys and
/// replaces them with the minted space and tab's, and the new tab's layout is
/// saved under those. Three terminals share the folder's one tab; its saved
/// layout has a topology and a name of its own, which must survive.
#[tokio::test]
async fn peek_keep_saves_the_new_tab_under_its_minted_ids_and_leaves_the_focused_tab_alone() {
    use crate::structure::Tree;
    let mut app = app_multi(
        vec![
            agent("t3", "working"),
            agent("t4", "idle"),
            agent("t6", "idle"),
        ],
        vec![],
    );
    app.area = (120, 40);
    pending_attach(&mut app);
    let rx = operations(&mut app);
    core_id(&mut app, "core-fake-1");
    app.focused = Some("t3".into());
    app.refresh_projection();
    let focused_tab = app.projection.snapshot.focused_tab_id.clone().unwrap();
    let old_key = crate::project::layout_key(None, &focused_tab);
    let saved_root = serde_json::to_value(Tree::split(
        Tree::pane("t3"),
        Tree::split(Tree::pane("t4"), Tree::pane("t6"), false, 0.5),
        true,
        0.25,
    ))
    .unwrap();
    let stored = json!({"schema": 1, "tabs": {old_key.clone(): {
        "root": saved_root, "focused": "t4", "name": "saved name"}}});
    let server = serve(rx, inventory_of(&app), stored);
    app.open_peek("t6".into());
    let enter = term_key(hc_vt::Key::Enter, hc_vt::Mods::NONE, hc_vt::Action::Press);
    assert!(app.peek_key(&enter));
    settle(&mut app).await;
    let (calls, doc) = server.await.unwrap();
    assert_eq!(calls[0].0, "terminal.get");
    assert_eq!(calls[0].1["terminal"], "t6", "the kept terminal is checked");
    // The focused tab's saved layout is untouched.
    assert_eq!(doc["tabs"][&old_key]["root"], saved_root);
    assert_eq!(doc["tabs"][&old_key]["name"], "saved name");
    assert_eq!(doc["tabs"][&old_key]["focused"], "t4");
    // The new tab is saved under the ids its labels name.
    let labels = &calls[1].1["labels"];
    let (space, tab) = (
        labels["herdr.space"].as_str().unwrap(),
        labels["herdr.tab"].as_str().unwrap(),
    );
    let own_space = format!("space:{}:{space}", space.len());
    let own_tab = format!("{own_space}/tab:{}:{tab}", tab.len());
    let (space_key, tab_key) = (
        crate::project::layout_key(None, &own_space),
        crate::project::layout_key(None, &own_tab),
    );
    assert_eq!(
        doc["tabs"][&tab_key]["root"],
        serde_json::to_value(Tree::pane("t6")).unwrap(),
        "the new tab holds only the kept terminal"
    );
    assert_eq!(doc["tabs"].as_object().unwrap().len(), 2, "{doc}");
    assert_eq!(doc["active"][&space_key], json!(tab_key));
    assert_eq!(
        doc["order"][&space_key].as_array().unwrap().last(),
        Some(&json!(own_tab))
    );
    assert!(
        doc["order"]
            .as_object()
            .unwrap()
            .keys()
            .all(|k| *k == space_key),
        "no order entry under the focused space: {doc}"
    );
}

#[tokio::test]
async fn a_split_in_a_remote_folder_space_promotes_that_machines_space_only() {
    // The same folder on this machine and on `host-a`: one workspace id.
    let mut app = app_multi(
        vec![
            agent("t1", "working"),
            agent("host-a/t3", "working"),
            child("host-a/t5", "host-a/t3", 1),
        ],
        vec![machine("host-a", "connected")],
    );
    app.area = (120, 40);
    app.shell.nest_worker_terminals = true;
    pending_attach(&mut app);
    app.focused = Some("host-a/t3".into());
    app.refresh_projection();
    let creation = app
        .creation(Some(true), false)
        .expect("a split is possible");
    let promotion = creation.promotion.expect("the folder space is promoted");
    assert!(promotion.key.starts_with("6:host-a/"), "{}", promotion.key);
    assert_eq!(promotion.proposal.machine.as_deref(), Some("host-a"));
    assert!(
        promotion
            .proposal
            .tabs
            .keys()
            .all(|k| k.starts_with("6:host-a/"))
    );
    let members = promotion
        .members
        .iter()
        .map(|m| m.terminal.as_str())
        .collect::<Vec<_>>();
    assert_eq!(members, ["host-a/t3"], "the hidden worker is no member");
    assert!(creation.edit.space.starts_with("6:host-a/"));
    assert!(creation.edit.tab.starts_with("6:host-a/"));
    assert_eq!(creation.params.on.as_deref(), Some("host-a"));
}
