//! Keeping and splitting in an unlabelled folder space: Peek's keep promotes
//! the folder through the adoption agreement, and a remote split promotes
//! only that machine's space.
use super::endpoint_nav::{app_multi, pending_attach};
use super::image_paste::{core_id, operations, settle};
use super::worker_popup::{child, row_app};
use super::*;
use crate::sidebar::fixture::{agent, machine};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::time::Duration;

#[rustfmt::skip]
const METHODS: &[&str] = &["terminal.get", "terminal.label", "doc.get", "doc.set", "terminal.keep", "terminal.run",];
pub(super) type Calls = Vec<(String, Value)>;

/// A fake core that serves a keep. Returns every call and the final document
/// once nothing has arrived for a moment.
#[rustfmt::skip]
pub(super) fn serve(mut rx: mpsc::Receiver<crate::testcore::FakeCore>, terminals: Vec<(String, u64, Value)>, doc: Value,
) -> tokio::task::JoinHandle<(Calls, Value)> {
    tokio::spawn(async move { let mut core = rx.recv().await.unwrap(); core.read_hello().await;
        core.answer_hello(true, METHODS, &[]).await;
        let (mut doc, mut version, mut calls) = (doc, 1u64, Calls::new());
        while let Ok(request) = tokio::time::timeout(Duration::from_millis(300), core.read_request()).await
        {
            let method = request["method"].as_str().unwrap().to_owned();
            let params = request["params"].clone();
            let result = match method.as_str() {
                "terminal.get" => {
                    let address = params["terminal"].as_str().unwrap();
                    let (_, created_ms, labels) = terminals.iter().find(|(id, ..)| id == address)
                        .unwrap_or_else(|| panic!("no terminal {address}"));
                    let mut term = crate::testcore::minimal_terminal();
                    term["address"] = json!(address);
                    term["created_ms"] = json!(created_ms);
                    term["labels"] = labels.clone();
                    term
                }
                "doc.get" => json!({"value": doc, "version": version}), "doc.set" => {
                    doc = params["value"].clone();
                    version += 1;
                    json!({"version": version})
                }
                "terminal.run" => {
                    let mut term = crate::testcore::minimal_terminal();
                    term["address"] = json!("t9");
                    term["labels"] = params["labels"].clone();
                    term
                }
                _ => json!({}), };
            core.reply(&request["id"], result).await;
            calls.push((method, params));
        }
        (calls, doc)
    })
}

#[rustfmt::skip]
pub(super) fn inventory_of(app: &App) -> Vec<(String, u64, Value)> {
    app.view.inventory.terminals().values().map(|t| (t.address.clone(), t.created_ms, json!(t.labels))).collect()
}
#[rustfmt::skip]
pub(super) fn methods(calls: &Calls) -> Vec<&str> {
    calls.iter().map(|(method, _)| method.as_str()).collect()
}
#[rustfmt::skip]
pub(super) fn is_minted(id: &Value) -> bool {
    id.as_str().is_some_and(|id| id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// Put `value` in the view as the connected core's owned layout document,
/// the same fact an already running client has before it constructs an action.
#[rustfmt::skip]
pub(super) fn seed_layout(app: &mut App, value: Value) {
    app.view.documents_mut().insert(
        hc_proto::watch::DocKey { machine: None, name: "hc-tui".into() },
        Arc::new(hc_proto::watch::Document { value, version: 1, ..Default::default() }),
    );
    app.refresh_projection();
}

#[rustfmt::skip]
fn adoption_value(workspace_id: &str, tab_id: &str, space: &str, tab: &str) -> Value {
    json!({"schema":1,"adoptions":{crate::project::layout_key(None,workspace_id):crate::structure::Adoption{
        space:space.into(),name:"proj".into(),
        tabs:BTreeMap::from([(crate::project::layout_key(None,tab_id),tab.into())]),
        ..Default::default()}}})
}

/// The adoption the first generation of the default fixture folder wrote:
/// the deterministic cwd keys now point at `agreed`/`stored-tab`.
#[rustfmt::skip]
pub(super) fn stored_folder_adoption() -> Value {
    let cwd = "/home/user/proj";
    let workspace_id = format!("cwd:{}:{cwd}", cwd.len());
    let tab_id = format!("{workspace_id}/tab:!default");
    adoption_value(&workspace_id, &tab_id, "agreed", "stored-tab")
}

/// A live old-generation parent (`t1`, already labelled) plus the new
/// unlabelled parent (`t3`) in the same folder. `extra` can add its worker.
#[rustfmt::skip]
pub(super) fn reformed_folder_app(extra: Vec<hc_proto::terminal::Terminal>) -> App {
    let mut old = agent("t1", "working");
    old.labels.insert("herdr.space".into(), "agreed".into());
    old.labels.insert("herdr.tab".into(), "stored-tab".into());
    let parent = agent("t3", "working");
    let mut terms = vec![old, parent];
    terms.extend(extra);
    let mut app = row_app(terms, vec![]);
    app.focused = Some("t3".into());
    app.refresh_projection();
    app
}

#[rustfmt::skip]
pub(super) fn seed_stored_folder_adoption(app: &mut App) -> Value {
    let stored = stored_folder_adoption();
    seed_layout(app, stored.clone());
    stored
}

#[rustfmt::skip]
async fn peek_keep(app: &mut App, terminal: &str, doc: Value) -> (Calls, Value) {
    app.area = (120, 40);
    pending_attach(app);
    let rx = operations(app);
    core_id(app, "core-fake-1");
    app.refresh_projection();
    let server = serve(rx, inventory_of(app), doc);
    app.open_peek(terminal.into());
    let enter = term_key(hc_vt::Key::Enter, hc_vt::Mods::NONE, hc_vt::Action::Press);
    assert!(app.peek_key(&enter));
    settle(app).await;
    server.await.unwrap()
}
#[rustfmt::skip]
fn label_at<'a>(calls: &'a Calls, terminal: &str) -> (usize, &'a Value) {
    let at = calls.iter().rposition(|(method, params)| method == "terminal.label" && params["terminal"] == terminal)
        .expect("the kept terminal is labelled");
    (at, &calls[at].1["labels"])
}

#[rustfmt::skip]
#[tokio::test]
async fn peek_keep_of_an_ordinary_terminal_in_a_folder_space_agrees_the_adoption_first() {
    let mut app = app_multi(vec![agent("t3", "working"), agent("t4", "idle")], vec![]);
    app.focused = Some("t3".into());
    let (calls, doc) = peek_keep(&mut app, "t4", Value::Null).await;
    assert_eq!(calls[0].0, "terminal.get");
    assert_eq!(calls[0].1["terminal"], "t4");
    let (labels_at, labels) = label_at(&calls, "t4");
    let adoption_at = calls.iter().position(|(method, _)| method == "doc.set").unwrap();
    assert!(adoption_at < labels_at, "the adoption is agreed first: {calls:?}");
    assert_eq!(labels.as_object().unwrap().len(), 2);
    assert!(is_minted(&labels["herdr.space"]) && is_minted(&labels["herdr.tab"]));
    assert_eq!(calls.last().unwrap().1, json!({"terminal":"t4","keep":true}));
    let adoption = doc["adoptions"].as_object().unwrap().values().next().unwrap();
    assert_eq!(adoption["name"], "proj", "the readable folder label survives");
    assert_eq!(labels["herdr.space"], adoption["space"]);
}

/// Peek's keep must save the new tab under its minted ids and leave the
/// focused tab's saved layout, name and focus untouched.
#[rustfmt::skip]
#[tokio::test]
async fn peek_keep_saves_the_new_tab_under_its_minted_ids_and_leaves_the_focused_tab_alone() {
    use crate::structure::Tree;
    let mut app = app_multi(vec![agent("t3", "working"), agent("t4", "idle"), agent("t6", "idle"),], vec![]);
    app.focused = Some("t3".into());
    app.refresh_projection();
    let focused_tab = app.projection.snapshot.focused_tab_id.clone().unwrap();
    let old_key = crate::project::layout_key(None, &focused_tab);
    let saved_root = serde_json::to_value(Tree::split(Tree::pane("t3"),
        Tree::split(Tree::pane("t4"), Tree::pane("t6"), false, 0.5), true, 0.25)).unwrap();
    let stored = json!({"schema":1,"tabs":{old_key.clone():{ "root":saved_root,"focused":"t4","name":"saved name"}}});
    let (calls, doc) = peek_keep(&mut app, "t6", stored).await;
    assert_eq!(doc["tabs"][&old_key]["root"], saved_root);
    assert_eq!(doc["tabs"][&old_key]["name"], "saved name");
    assert_eq!(doc["tabs"][&old_key]["focused"], "t4");

    let (_, labels) = label_at(&calls, "t6");
    let (space, tab) = (labels["herdr.space"].as_str().unwrap(), labels["herdr.tab"].as_str().unwrap());
    let own_space = format!("space:{}:{space}", space.len());
    let own_tab = format!("{own_space}/tab:{}:{tab}", tab.len());
    let (space_key, tab_key) = (crate::project::layout_key(None, &own_space),
        crate::project::layout_key(None, &own_tab));
    assert_eq!(doc["tabs"][&tab_key]["root"], serde_json::to_value(Tree::pane("t6")).unwrap());
    assert_eq!(doc["tabs"].as_object().unwrap().len(), 3);
    assert_eq!(doc["active"][&space_key], json!(tab_key));
    assert_eq!(doc["order"][&space_key].as_array().unwrap().last(), Some(&json!(own_tab)));
    assert!(doc["order"].as_object().unwrap().keys().all(|k| *k == space_key));
}

/// The stored tab of a still-live previous generation is stale: a split of
/// the re-formed folder space mints a fresh tab in the same stored space.
#[rustfmt::skip]
#[tokio::test]
async fn a_split_in_a_reformed_folder_space_avoids_the_live_previous_generations_tab() {
    let mut app = reformed_folder_app(vec![]);
    let stored = seed_stored_folder_adoption(&mut app);
    let rx = operations(&mut app);
    core_id(&mut app, "core-fake-1");
    let server = serve(rx, inventory_of(&app), stored);
    let creation = app.creation(Some(true), false).expect("a split is possible");
    assert!(creation.promotion.is_some(), "the folder space is promoted");
    app.submit_action(crate::operations::Action::Create(Box::new(creation)));
    settle(&mut app).await;
    let (calls, doc) = server.await.unwrap();

    let run = &calls.iter().find(|(method, _)| method == "terminal.run").expect("a terminal.run").1;
    let parent = label_at(&calls, "t3").1;
    assert_eq!(parent["herdr.space"], "agreed");
    assert_ne!(parent["herdr.tab"], "stored-tab");
    assert!(is_minted(&parent["herdr.tab"]));
    assert_eq!(run["labels"]["herdr.space"], "agreed");
    assert_eq!(run["labels"]["herdr.tab"], parent["herdr.tab"]);
    let adoption = doc["adoptions"].as_object().unwrap().values().next().unwrap();
    assert_eq!(adoption["space"], "agreed");
    assert!(adoption["tabs"].as_object().unwrap().values().any(|tab| tab == &parent["herdr.tab"]));
}

#[rustfmt::skip]
#[tokio::test]
async fn a_split_in_a_remote_folder_space_promotes_that_machines_space_only() {
    let mut app = app_multi(vec![agent("t1", "working"), agent("host-a/t3", "working"),
            child("host-a/t5", "host-a/t3", 1),], vec![machine("host-a", "connected")]);
    app.area = (120, 40);
    pending_attach(&mut app);
    app.focused = Some("host-a/t3".into());
    app.refresh_projection();
    let creation = app.creation(Some(true), false).expect("a split is possible");
    let promotion = creation.promotion.expect("the folder space is promoted");
    assert!(promotion.key.starts_with("6:host-a/"));
    assert_eq!(promotion.proposal.machine.as_deref(), Some("host-a"));
    assert!(promotion.proposal.tabs.keys().all(|k| k.starts_with("6:host-a/")));
    assert_eq!(promotion.members.iter().map(|m| m.terminal.as_str()).collect::<Vec<_>>(), ["host-a/t3"],
        "the hidden worker is no member"
    );
    assert!(creation.edit.space.starts_with("6:host-a/"));
    assert!(creation.edit.tab.starts_with("6:host-a/"));
    assert_eq!(creation.params.on.as_deref(), Some("host-a"));
}
