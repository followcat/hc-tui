//! `[[keys.command]]` with `type = "pane"` and `zoom = false`: a plain
//! split beside the focused pane, several of which can be open at once.
use super::floats::{core_id, run_reply, settle};
use super::m4s2::{operations, pending};
use super::*;
use crate::config::{CustomCommandAction, CustomCommandKeybind};
use crate::testcore;
use serde_json::{Value, json};

fn side_pane() -> CustomCommandKeybind {
    CustomCommandKeybind {
        bindings: Default::default(),
        label: "alt+a".into(),
        command: "my-tool".into(),
        action: CustomCommandAction::Pane,
        description: None,
        width: None,
        height: None,
        persistent: false,
        local: false,
        zoom: false,
    }
}

fn term(address: &str, created_ms: u64) -> hc_proto::terminal::Terminal {
    let mut term = crate::sidebar::fixture::term(address);
    term.created_ms = created_ms;
    term.labels.insert("herdr.space".into(), "work".into());
    term.labels.insert("herdr.tab".into(), "tab".into());
    term
}

/// Answers `terminal.run` with `t9`, then `t10`, and returns the layout
/// document after each of the first `writes` writes.
fn serve(
    mut rx: mpsc::Receiver<testcore::FakeCore>,
    writes: usize,
) -> tokio::task::JoinHandle<Vec<Value>> {
    tokio::spawn(async move {
        let mut core = rx.recv().await.unwrap();
        core.read_hello().await;
        core.answer_hello(true, &["doc.get", "doc.set", "terminal.run"], &[])
            .await;
        let mut runs = [("t9", 9), ("t10", 10)].into_iter();
        let mut written = vec![json!({"schema": 1})];
        while written.len() <= writes {
            let req = core.read_request().await;
            let version = written.len() as u64 + 2;
            let reply = match req["method"].as_str().unwrap() {
                "doc.get" => json!({"value": written.last(), "version": version}),
                "terminal.run" => {
                    let (address, created_ms) = runs.next().expect("two runs at most");
                    run_reply(address, created_ms)
                }
                "doc.set" => {
                    written.push(req["params"]["value"].clone());
                    json!({"version": version + 1})
                }
                other => panic!("unexpected request {other}"),
            };
            core.reply(&req["id"], reply).await;
        }
        written.split_off(1)
    })
}

/// The only tab of a layout document.
fn tab(document: &Value) -> &Value {
    let tabs = document["tabs"].as_object().unwrap();
    assert_eq!(tabs.len(), 1, "{document}");
    tabs.values().next().unwrap()
}

fn show(app: &mut App, seq: u64, terms: &[(&str, u64)]) {
    let terms = terms.iter().map(|(a, ms)| term(a, *ms)).collect();
    app.view.inventory_mut().replace(seq, terms);
    app.reconcile_published_view();
}

#[tokio::test]
async fn an_unzoomed_pane_command_is_a_plain_split_that_closes_on_exit() {
    let mut app = app_with_spaces(&[("t1", "work")]);
    pending(&mut app);
    app.reconcile_published_view();
    let rx = operations(&mut app);
    core_id(&mut app, "core-fake-1");
    let server = serve(rx, 2);

    app.run_custom_command(&side_pane());
    settle(&mut app).await;
    show(&mut app, 2, &[("t1", 1), ("t9", 9)]);
    show(&mut app, 3, &[("t1", 1)]);
    settle(&mut app).await;

    let documents = server.await.unwrap();
    let opened = tab(&documents[0]);
    assert!(opened.get("zoomed").is_none(), "{opened}");
    assert_eq!(opened["focused"], "t9");
    let root = opened["root"].to_string();
    assert!(root.contains("\"t1\"") && root.contains("\"t9\""), "{root}");
    let closed = tab(&documents[1]);
    assert_eq!(closed["root"], json!({"type": "pane", "terminal": "t1"}));
    assert_eq!(closed["focused"], "t1");
}

#[tokio::test]
async fn two_pane_commands_each_close_when_their_own_command_exits() {
    let mut app = app_with_spaces(&[("t1", "work")]);
    pending(&mut app);
    app.reconcile_published_view();
    let rx = operations(&mut app);
    core_id(&mut app, "core-fake-1");
    let server = serve(rx, 4);

    app.run_custom_command(&side_pane());
    settle(&mut app).await;
    show(&mut app, 2, &[("t1", 1), ("t9", 9)]);
    app.run_custom_command(&side_pane());
    settle(&mut app).await;
    show(&mut app, 3, &[("t1", 1), ("t9", 9), ("t10", 10)]);

    // The first command ends while the second one runs on.
    show(&mut app, 4, &[("t1", 1), ("t10", 10)]);
    settle(&mut app).await;
    show(&mut app, 5, &[("t1", 1)]);
    settle(&mut app).await;

    let documents = server.await.unwrap();
    let first_closed = &documents[2];
    assert_eq!(first_closed["closed"]["t9"], 9);
    assert!(first_closed["closed"].get("t10").is_none());
    let root = tab(first_closed)["root"].to_string();
    assert!(
        root.contains("\"t10\"") && !root.contains("\"t9\""),
        "{root}"
    );
    let both_closed = &documents[3];
    assert_eq!(both_closed["closed"]["t10"], 10);
    assert_eq!(
        tab(both_closed)["root"],
        json!({"type": "pane", "terminal": "t1"})
    );
}
