use super::m4s2::{notification_count, visible_title};
use super::worker_fixture::{click_agent, draw, edit_inventory, opened, press, row_app, spaced};
use super::*;
use crate::chrome::settings::SettingsSection;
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
async fn the_settings_section_saves_the_choice_and_moves_the_running_agent() {
    let mut app = app(false);
    let dir = TestDir::new("hctui-settings-agents");
    let path = dir.join("config.toml");
    std::fs::write(&path, "# mine\n[ui]\nsidebar_width = 30\n").unwrap();
    app.shell.local_config_path = path.clone();
    app.focused = Some("t5".into());
    app.refresh_projection();

    app.open_settings_overlay();
    app.select_settings_section(SettingsSection::Agents);
    assert_eq!(app.settings.as_ref().unwrap().selected, 0);
    let screen = screen_lines(&draw_to(&mut app, 120, 40)).join("\n");
    assert!(screen.contains("agents with no parent"), "{screen}");

    let choice = |app: &App, index| {
        let choices = &app.settings_hits.choices;
        choices.iter().find(|(_, at)| *at == index).unwrap().0
    };
    let popup = choice(&app, 1);
    press(&mut app, popup);
    let saved = std::fs::read_to_string(&path).unwrap();
    assert!(saved.contains("open_no_parent_workers_as_popup = true"));
    assert!(saved.contains("# mine") && saved.contains("sidebar_width = 30"));
    assert!(app.shell.open_no_parent_workers_as_popup);
    assert!(!is_pane(&app, "t5"));
    assert_eq!(app.focused.as_deref(), Some("t3"));

    let tab = choice(&app, 0);
    press(&mut app, tab);
    let saved = std::fs::read_to_string(&path).unwrap();
    assert!(saved.contains("open_no_parent_workers_as_popup = false"));
    assert_eq!(saved.matches("open_no_parent_workers_as_popup").count(), 1);
    assert!(is_pane(&app, "t5"));
}
