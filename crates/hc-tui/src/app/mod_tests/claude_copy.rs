//! Intent: a right-click in a Claude Code pane copies its exact code block.
//! Constraints: a scripted core answers the one `machine.exec`; no Claude and
//! no real transcript. Boundary conditions: no match and a missing session.

use super::image_paste::{operations, settle};
use super::waiting::waiting_agent;
use super::workspace_drag::drag_app;
use super::*;
use crate::chrome::menu::{ContextMenu, ContextMenuTarget};
use crate::testcore::FakeCore;
use serde_json::{Value, json};
use std::sync::Mutex;

/// Intent: the app with one pane running `program` that shows `screen`.
/// Constraints: returns what reaches the host terminal.
/// Boundary conditions: none.
fn app_showing(program: &str, screen: &[u8]) -> (App, Arc<Mutex<Vec<u8>>>) {
    let mut app = drag_app(vec![waiting_agent("t1", "idle", program, 4242)], vec![]);
    let host = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&host);
    app.host_control = Box::new(move |bytes| {
        sink.lock().unwrap().extend_from_slice(bytes);
        Ok(())
    });
    let mut vt = hc_vt::Vt::new(40, 10, 0);
    vt.feed(screen);
    app.pane.install_vt(vt);
    let backend = ratatui::backend::TestBackend::new(80, 24);
    let mut terminal = ratatui::Terminal::new(backend).unwrap();
    let mut draw = |app: &mut App| {
        terminal
            .draw(|frame| draw::draw(app, frame, Instant::now()))
            .unwrap();
    };
    draw(&mut app);
    (app, host)
}

/// Intent: right-click the pane's row and return the menu's labels.
/// Constraints: `row` counts inside the pane. Boundary conditions: panics
/// without a pane menu.
fn right_click(app: &mut App, row: u16) -> Vec<&'static str> {
    let inner = app.hit_map.panes[0].inner_rect;
    app.context_menu_press((inner.x + 3, inner.y + row));
    let menu = app.menu.as_ref().expect("a pane menu");
    assert!(matches!(menu.target, ContextMenuTarget::Pane { .. }));
    ContextMenu::items(menu).iter().map(|i| i.label).collect()
}

/// Intent: choose `label` in the open menu with the keyboard.
/// Constraints: goes through the real key path. Boundary conditions: panics
/// when the menu does not offer it.
fn choose(app: &mut App, labels: &[&str], label: &str) {
    let index = labels.iter().position(|l| *l == label).expect("offered");
    app.menu.as_mut().unwrap().highlighted = index;
    app.menu_key(&crate::raw_events::parse_terminal_key_sequence("\r").unwrap());
}

/// Intent: answer one exec with `code` and `stdout`; returns its params.
/// Constraints: any other call fails the test. Boundary conditions: none.
async fn answer(mut cores: mpsc::Receiver<FakeCore>, code: i64, stdout: String) -> Value {
    let mut core = cores.recv().await.unwrap();
    core.read_hello().await;
    core.answer_hello(true, &["machine.exec"], &[]).await;
    let request = core.read_request().await;
    assert_eq!(request["method"], "machine.exec");
    let encoded = crate::selection::base64_encode(stdout.as_bytes());
    let result = json!({"code": code, "stdout": encoded, "stderr": "",
        "timed_out": false, "truncated": false, "ms": 1});
    core.reply(&request["id"], result).await;
    request["params"].clone()
}

const SCREEN: &[u8] =
    b"* Try this:\r\n\r\n  cargo test --all-targets --wor\r\n  kspace\r\n\r\n> thanks";

/// Intent: the transcript behind `SCREEN`. Constraints: one reply.
/// Boundary conditions: none.
fn transcript() -> String {
    let text = "Try this:\n\n```sh\ncargo test --all-targets --workspace\n```";
    json!({"type":"assistant","message":{"content":[{"type":"text","text":text}]}}).to_string()
}

#[tokio::test]
async fn a_right_click_copies_the_block_without_its_line_wrap() {
    let (mut app, host) = app_showing("claude-code", SCREEN);
    let core = tokio::spawn(answer(operations(&mut app), 0, transcript()));
    let labels = right_click(&mut app, 3);
    choose(&mut app, &labels, "Copy code block");
    settle(&mut app).await;
    let argv = core.await.unwrap()["argv"].clone();
    assert_eq!(argv[0], "sh");
    assert_eq!(argv[4], "4242");
    let copied = crate::selection::osc52_sequence(b"cargo test --all-targets --workspace");
    assert_eq!(*host.lock().unwrap(), copied.as_bytes());
}

#[tokio::test]
async fn a_line_in_no_block_leaves_the_clipboard_alone_and_says_so() {
    let (mut app, host) = app_showing("claude-code", SCREEN);
    let core = tokio::spawn(answer(operations(&mut app), 0, transcript()));
    let labels = right_click(&mut app, 5);
    choose(&mut app, &labels, "Copy code block");
    settle(&mut app).await;
    core.await.unwrap();
    assert!(host.lock().unwrap().is_empty());
    assert_eq!(app.notice.as_ref().unwrap().title, "Nothing copied");
}

#[tokio::test]
async fn a_pane_without_a_session_file_shows_why() {
    let (mut app, host) = app_showing("claude-code", SCREEN);
    let core = tokio::spawn(answer(operations(&mut app), 3, String::new()));
    let labels = right_click(&mut app, 3);
    choose(&mut app, &labels, "Copy Claude reply");
    settle(&mut app).await;
    core.await.unwrap();
    assert!(host.lock().unwrap().is_empty());
    let notice = app.notice.as_ref().unwrap();
    assert!(notice.body.contains("no Claude session"), "{}", notice.body);
}

#[tokio::test]
async fn other_programs_do_not_get_the_items() {
    let (mut app, _host) = app_showing("codex", SCREEN);
    let labels = right_click(&mut app, 3);
    assert!(
        !labels
            .iter()
            .any(|label| label.contains("Claude") || label.contains("code block"))
    );
}
