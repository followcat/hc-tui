use super::image_paste::{operations, settle};
use super::workspace_drag::{drag_app, plain};
use super::*;
use crate::raw_events::parse_terminal_key_sequence as parse;
use crate::testcore::{DEADLINE, FakeCore};
use ratatui::layout::Rect;
use serde_json::{Value, json};

fn type_keys(app: &mut App, sequences: &[&str]) {
    for sequence in sequences {
        app.on_input(UiEvent::Key(parse(sequence).unwrap()), 100);
    }
}

fn rect(app: &App, terminal: &str) -> Rect {
    let area = Rect::new(0, 0, 80, 24);
    super::super::pane_geometry::pane_infos(app, area)
        .into_iter()
        .find(|info| info.id == terminal)
        .unwrap()
        .rect
}

fn bind_toggle(app: &mut App) {
    let config: crate::config::Config =
        toml::from_str("[keys]\ntoggle_split_direction = \"prefix+f\"\n").unwrap();
    app.live = config.live_keybinds();
}

async fn serve(mut rx: mpsc::Receiver<FakeCore>, writes: usize) {
    let mut core = rx.recv().await.unwrap();
    core.read_hello().await;
    core.answer_hello(true, &["doc.get", "doc.set"], &[]).await;
    let (mut value, mut version) = (Value::Null, 1);
    while version <= writes {
        let request = core.read_request().await;
        if request["method"] == "doc.set" {
            value = request["params"]["value"].clone();
            version += 1;
            core.reply(&request["id"], json!({"version": version}))
                .await;
        } else {
            core.reply(&request["id"], json!({"version": version, "value": value}))
                .await;
        }
    }
}

#[tokio::test]
async fn the_focused_split_turns_and_turns_back_in_the_same_order() {
    let mut app = drag_app(vec![plain("t2", "one"), plain("t1", "one")], vec![]);
    bind_toggle(&mut app);
    let server = tokio::spawn(serve(operations(&mut app), 2));
    let columns = (Rect::new(0, 0, 40, 24), Rect::new(40, 0, 40, 24));
    let rows = (Rect::new(0, 0, 80, 12), Rect::new(0, 12, 80, 12));
    assert_eq!((rect(&app, "t1"), rect(&app, "t2")), columns);

    for expected in [rows, columns] {
        type_keys(&mut app, &["\x02", "f"]);
        settle(&mut app).await;
        assert_eq!((rect(&app, "t1"), rect(&app, "t2")), expected);
        assert_eq!(app.focused.as_deref(), Some("t2"));
    }
    tokio::time::timeout(DEADLINE, server)
        .await
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn a_pane_alone_in_its_tab_has_no_split_to_turn() {
    let mut app = drag_app(vec![plain("t1", "one")], vec![]);
    bind_toggle(&mut app);
    let _core = operations(&mut app);
    type_keys(&mut app, &["\x02", "f"]);
    assert_eq!(app.pending_actions, 0);
}
