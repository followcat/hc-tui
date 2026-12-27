use super::m4s2::{notification_count, visible_title};
use super::worker_fixture::{click_agent, draw, edit_inventory, opened, row_app, spaced};
use super::worker_keep::{keep_through_popup, label};
use super::*;
use crate::chrome::status::AgentStatus;
use crate::test_support::TestDir;
use crate::test_workers::orphan;

fn app(on: bool) -> App {
    let mut app = row_app(vec![spaced("t3", "S", 0), orphan("t5", 1)], vec![]);
    app.shell.open_no_parent_workers_as_popup = on;
    app.project_cache.set_popup_orphans(on);
    app.shell.toast_delivery = crate::config::ToastDelivery::Herdr;
    app.shell.toast_delay_seconds = 0;
    app.focused = Some("t3".into());
    app.refresh_projection();
    app
}

fn is_pane(app: &App, id: &str) -> bool {
    let panes = &app.projection.snapshot.panes;
    panes.iter().any(|pane| pane.pane_id == id)
}

fn say(app: &mut App, word: &str, turn: u64) {
    edit_inventory(app, |terms| {
        let term = terms.iter_mut().find(|t| t.address == "t5").unwrap();
        term.status.as_mut().unwrap().state = word.into();
        term.turn = turn;
    });
}

#[tokio::test]
async fn a_click_opens_the_popup_only_with_the_setting_on() {
    let mut on = app(true);
    assert!(!is_pane(&on, "t5"));
    assert_eq!(on.agent_record_of("t5").unwrap().parent, None);
    draw(&mut on);
    click_agent(&mut on, "t5");
    assert_eq!(opened(&on), Some("t5"));
    assert_eq!(on.focused.as_deref(), Some("t3"));
    draw(&mut on);
    assert!(on.hit_map.extra.popup_buttons.is_some());

    let mut off = app(false);
    assert!(is_pane(&off, "t5"));
    draw(&mut off);
    click_agent(&mut off, "t5");
    assert_eq!(opened(&off), None);
    assert_eq!(off.focused.as_deref(), Some("t5"));
}

#[tokio::test]
async fn a_first_status_report_moves_the_agent_out_of_its_tab_and_focus_off_it() {
    let mut app = app(true);
    let status = app.view.inventory.get("t5").unwrap().status.clone();
    edit_inventory(&mut app, |terms| terms[1].status = None);
    assert!(is_pane(&app, "t5"), "not an agent yet");
    app.focused = Some("t5".into());
    app.refresh_projection();
    edit_inventory(&mut app, |terms| terms[1].status = status);
    assert!(!is_pane(&app, "t5"));
    assert_eq!(app.focused.as_deref(), Some("t3"));
}

#[tokio::test]
async fn it_alerts_while_its_popup_is_closed_and_shows_done() {
    let mut closed = app(true);
    closed.reconcile_published_view();
    say(&mut closed, "done", 1);
    assert_eq!(
        notification_count(&closed),
        1,
        "{:?}",
        visible_title(&closed)
    );
    let status = closed.agent_record_of("t5").unwrap().agent_status;
    assert_eq!(status, AgentStatus::Done);

    let mut open = app(true);
    open.reconcile_published_view();
    open.open_worker_popup("t5".into());
    say(&mut open, "done", 1);
    assert_eq!(notification_count(&open), 0);
}

#[tokio::test]
async fn reloading_the_config_moves_the_running_agent_between_tab_and_popup() {
    let mut app = app(false);
    let dir = TestDir::new("hctui-orphan-reload");
    app.shell.local_config_path = dir.join("config.toml");
    app.focused = Some("t5".into());
    app.refresh_projection();
    let reload = |app: &mut App, on: bool| {
        let text = format!("[ui]\nopen_no_parent_workers_as_popup = {on}\n");
        std::fs::write(&app.shell.local_config_path, text).unwrap();
        app.on_action(crate::input::KeybindAction::ReloadConfig, 120);
    };

    reload(&mut app, true);
    assert!(app.shell.open_no_parent_workers_as_popup);
    assert!(!is_pane(&app, "t5"));
    assert_eq!(app.focused.as_deref(), Some("t3"));

    reload(&mut app, false);
    assert!(is_pane(&app, "t5"));
}

#[tokio::test]
async fn keep_turns_the_agent_into_a_tab_of_its_rows_space() {
    let mut app = app(true);
    let row = app.agent_record_of("t5").unwrap();
    assert!(row.worker_popup);
    let (space, followed_tab) = (row.workspace_id.clone(), row.tab_id.clone());

    let (calls, _) = keep_through_popup(&mut app, serde_json::Value::Null).await;
    let labels = label(&calls, "t5").as_object().unwrap().clone();
    assert_eq!(labels["herdr.space"], "S");
    edit_inventory(&mut app, |terms| {
        let term = terms.iter_mut().find(|t| t.address == "t5").unwrap();
        for (key, value) in &labels {
            term.labels
                .insert(key.clone(), value.as_str().unwrap().into());
        }
    });

    let panes = &app.projection.snapshot.panes;
    let pane = panes.iter().find(|pane| pane.pane_id == "t5").unwrap();
    assert_eq!(pane.workspace_id, space);
    assert_ne!(pane.tab_id, followed_tab);
    assert!(!app.agent_record_of("t5").unwrap().worker_popup);
}
