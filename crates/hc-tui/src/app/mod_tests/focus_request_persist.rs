//! An external focus request is stored in the shared layout like a local focus
//! change, so leaving the tab and coming back reopens the requested pane.

use super::floats::{core_id, operations, settle};
use super::focus_request::{pending, publish_focus_doc};
use super::*;
use serde_json::{Value, json};

/// `t1` and `t2` share the focused tab; `t3` is alone in the next one.
fn two_tabs() -> App {
    let mut app = app_with_tabs(&[
        ("t1", "acme-shop", "code"),
        ("t2", "acme-shop", "code"),
        ("t3", "acme-shop", "logs"),
    ]);
    pending(&mut app);
    core_id(&mut app, "core-fake-1");
    app.focused = Some("t1".into());
    app.refresh_projection();
    publish_focus_doc(&mut app, Value::Null, 1);
    app
}

/// Serves one layout write and returns the document it stored.
fn serve_write(app: &mut App) -> tokio::task::JoinHandle<Value> {
    let mut rx = operations(app);
    tokio::spawn(async move {
        let mut core = rx.recv().await.unwrap();
        core.read_hello().await;
        core.answer_hello(true, &["doc.get", "doc.set"], &[]).await;
        let read = core.read_request().await;
        core.reply(&read["id"], json!({"value": null, "version": 0}))
            .await;
        let write = core.read_request().await;
        assert_eq!(write["method"], "doc.set");
        assert_eq!(write["params"]["name"], "hc-tui");
        core.reply(&write["id"], json!({"version": 1})).await;
        write["params"]["value"].clone()
    })
}

#[tokio::test]
async fn a_requested_pane_is_reopened_after_leaving_its_tab() {
    let mut app = two_tabs();
    let server = serve_write(&mut app);
    publish_focus_doc(
        &mut app,
        json!({"schema": 1, "id": "req-1", "target": {"terminal": "t2"}}),
        2,
    );
    assert_eq!(app.focused.as_deref(), Some("t2"));
    assert_eq!(
        app.pending_layout_actions(),
        1,
        "the request must store the pane its tab is left on"
    );
    settle(&mut app).await;
    assert!(app.notice.is_none());
    assert_eq!(app.focused.as_deref(), Some("t2"));

    let stored = server.await.unwrap();
    assert_eq!(stored["focus"], "t2");
    let code = app.projection.snapshot.focused_tab_id.clone().unwrap();

    app.focus_pane("t3".into());
    assert_ne!(
        app.projection.snapshot.focused_tab_id.as_deref(),
        Some(code.as_str())
    );
    app.focus_tab(&code);
    assert_eq!(app.focused.as_deref(), Some("t2"));
}

#[tokio::test]
async fn a_request_for_the_focused_pane_writes_nothing() {
    let mut app = two_tabs();
    app.set_operations(Arc::new(|| Box::pin(std::future::pending())));
    publish_focus_doc(
        &mut app,
        json!({"schema": 1, "id": "req-1", "target": {"terminal": "t1"}}),
        2,
    );
    assert_eq!(app.focused.as_deref(), Some("t1"));
    assert_eq!(app.pending_layout_actions(), 0);
}
