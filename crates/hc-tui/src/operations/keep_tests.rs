//! `PeekKeep` on the wire: the calls a keep sends, in order, with and without
//! a promotion of the space the terminal joins.
use super::tests::*;
use super::*;
use crate::testcore;
use serde_json::{Value, json};

const METHODS: &[&str] = &[
    "terminal.get",
    "terminal.label",
    "doc.get",
    "doc.set",
    "terminal.keep",
];

/// The incarnation `testcore::minimal_terminal` reports.
const CREATED_MS: u64 = 1_700_000_000_000;

fn keep_of(promotion: Option<Promotion>, labels: &[(&str, &str)]) -> Action {
    Action::PeekKeep {
        edit: edit(Change::NewTab {
            terminal: String::new(),
            name: String::new(),
        }),
        terminal: "t2".into(),
        created_ms: CREATED_MS,
        labels: labels
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect(),
        order: vec![],
        promotion: promotion.map(Box::new),
    }
}

/// A promotion of the space `edit()` names, proposing `space` for it and
/// holding `t1` in its one tab.
fn promotion(space: &str) -> Promotion {
    let old = edit(Change::Name(String::new()));
    Promotion {
        key: old.space,
        proposal: crate::structure::Adoption {
            space: space.into(),
            tabs: BTreeMap::from([(old.tab.clone(), "proposed-tab".into())]),
            name: "work".into(),
            ..Default::default()
        },
        members: vec![Member {
            terminal: "t1".into(),
            tab: old.tab,
            labels: BTreeMap::new(),
        }],
    }
}

/// Answer `terminal.get` with a record of `created_ms` carrying `labels`.
async fn answer_get(core: &mut testcore::FakeCore, terminal: &str, created_ms: u64, labels: Value) {
    let get = next(core, "terminal.get").await;
    assert_eq!(get["params"]["terminal"], terminal);
    let mut term = testcore::minimal_terminal();
    term["created_ms"] = json!(created_ms);
    term["labels"] = labels;
    core.reply(&get["id"], term).await;
}

async fn result_of(store: &mut Store) -> Result<Outcome, String> {
    tokio::time::timeout(testcore::DEADLINE, store.results.recv())
        .await
        .unwrap()
        .unwrap()
}

#[tokio::test]
async fn a_keep_with_a_promotion_agrees_the_adoption_before_labelling_the_worker() {
    let (mut store, mut core) = store();
    let old = edit(Change::Name(String::new()));
    // Another client already promoted this space under a different id.
    let stored = json!({"schema":1,"adoptions":{old.space.clone(): crate::structure::Adoption {
        space: "agreed".into(),
        tabs: BTreeMap::from([(old.tab.clone(), "agreed-tab".into())]),
        name: "work".into(),
        ..Default::default()
    }}});
    let server = tokio::spawn(async move {
        hello(&mut core, METHODS).await;
        answer_get(&mut core, "t2", CREATED_MS, json!({})).await;
        let read = next(&mut core, "doc.get").await;
        core.reply(&read["id"], json!({"value":stored,"version":1}))
            .await;
        let write = next(&mut core, "doc.set").await;
        let adopted = write["params"]["value"].clone();
        core.reply(&write["id"], json!({"version":2})).await;
        answer_get(&mut core, "t1", CREATED_MS, json!({})).await;
        let label = next(&mut core, "terminal.label").await;
        assert_eq!(label["params"]["terminal"], "t1");
        assert_eq!(
            label["params"]["labels"],
            json!({"herdr.space":"agreed","herdr.tab":"agreed-tab"})
        );
        core.reply(&label["id"], json!({})).await;
        let keep = next(&mut core, "terminal.keep").await;
        assert_eq!(keep["params"]["terminal"], "t1");
        core.reply(&keep["id"], json!({})).await;
        // The worker is labelled with the agreed space, not the proposed one.
        let label = next(&mut core, "terminal.label").await;
        assert_eq!(label["params"]["terminal"], "t2");
        assert_eq!(
            label["params"]["labels"],
            json!({"herdr.space":"agreed","herdr.tab":"new-tab"})
        );
        core.reply(&label["id"], json!({})).await;
        let read = next(&mut core, "doc.get").await;
        core.reply(&read["id"], json!({"value":adopted,"version":2}))
            .await;
        let write = next(&mut core, "doc.set").await;
        let document = Document::decode(write["params"]["value"].clone()).unwrap();
        let new_tab = tab_key(None, "space:6:agreed/tab:7:new-tab");
        assert_eq!(
            document.tabs[&new_tab].root.as_ref().unwrap().terminals(),
            ["t2"]
        );
        assert_eq!(document.focus.as_deref(), Some("t2"), "focus follows");
        core.reply(&write["id"], json!({"version":3})).await;
        let keep = next(&mut core, "terminal.keep").await;
        assert_eq!(keep["params"]["terminal"], "t2");
        assert_eq!(keep["params"]["keep"], true);
        core.reply(&keep["id"], json!({})).await;
    });
    store
        .submit(request(keep_of(
            Some(promotion("proposed")),
            &[("herdr.space", "proposed"), ("herdr.tab", "new-tab")],
        )))
        .unwrap();
    let written = result_of(&mut store).await.unwrap().unwrap_written();
    assert_eq!(written.version, 3);
    server.await.unwrap();
}

#[tokio::test]
async fn a_keep_with_no_promotion_labels_only_the_worker_and_writes_no_adoption() {
    let (mut store, mut core) = store();
    let server = tokio::spawn(async move {
        hello(&mut core, METHODS).await;
        answer_get(&mut core, "t2", CREATED_MS, json!({})).await;
        let label = next(&mut core, "terminal.label").await;
        assert_eq!(label["params"]["terminal"], "t2");
        assert_eq!(
            label["params"]["labels"],
            json!({"herdr.space":"work","herdr.tab":"new-tab"})
        );
        core.reply(&label["id"], json!({})).await;
        let read = next(&mut core, "doc.get").await;
        core.reply(&read["id"], json!({"value":null,"version":0}))
            .await;
        let write = next(&mut core, "doc.set").await;
        let document = Document::decode(write["params"]["value"].clone()).unwrap();
        assert!(document.adoptions.is_empty(), "no adoption is written");
        core.reply(&write["id"], json!({"version":1})).await;
        let keep = next(&mut core, "terminal.keep").await;
        assert_eq!(keep["params"]["terminal"], "t2");
        core.reply(&keep["id"], json!({})).await;
        assert!(core.try_read_frame().await.is_none(), "no other member");
    });
    store
        .submit(request(keep_of(
            None,
            &[("herdr.space", "work"), ("herdr.tab", "new-tab")],
        )))
        .unwrap();
    result_of(&mut store).await.unwrap().unwrap_written();
    // The worker is the only terminal touched: hang up and nothing follows.
    drop(store);
    server.await.unwrap();
}

#[tokio::test]
async fn a_promotion_that_fails_leaves_the_worker_unlabelled() {
    let (mut store, mut core) = store();
    let server = tokio::spawn(async move {
        hello(&mut core, METHODS).await;
        answer_get(&mut core, "t2", CREATED_MS, json!({})).await;
        let read = next(&mut core, "doc.get").await;
        core.reply(&read["id"], json!({"value":null,"version":0}))
            .await;
        let write = next(&mut core, "doc.set").await;
        core.reply(&write["id"], json!({"version":1})).await;
        // A member whose labels changed under the proposal: the agreement
        // fails before anything labels the worker.
        answer_get(
            &mut core,
            "t1",
            CREATED_MS,
            json!({"herdr.space":"someone-else"}),
        )
        .await;
        assert!(core.try_read_frame().await.is_none());
    });
    store
        .submit(request(keep_of(
            Some(promotion("proposed")),
            &[("herdr.space", "proposed"), ("herdr.tab", "new-tab")],
        )))
        .unwrap();
    let error = result_of(&mut store).await.err().unwrap();
    assert!(error.contains("Space labels changed"), "{error}");
    server.await.unwrap();
}

#[tokio::test]
async fn a_replaced_worker_is_refused_before_any_write() {
    let (mut store, mut core) = store();
    let server = tokio::spawn(async move {
        hello(&mut core, METHODS).await;
        answer_get(&mut core, "t2", CREATED_MS + 1, json!({})).await;
        assert!(core.try_read_frame().await.is_none());
    });
    store
        .submit(request(keep_of(
            Some(promotion("proposed")),
            &[("herdr.space", "proposed"), ("herdr.tab", "new-tab")],
        )))
        .unwrap();
    let error = result_of(&mut store).await.err().unwrap();
    assert!(error.contains("replaced"), "{error}");
    server.await.unwrap();
}
