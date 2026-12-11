//! hc-tui only: **Reconnect** in the machine menu of a remote machine that is
//! not online does what `Enter` does on it in the machines popup, without
//! opening that popup.
use super::endpoint_nav::{app_multi, remote};
use super::floats::{core_id, run_reply, settle};
use super::m4s2::{operations, pending};
use super::machines_login::{end_login_terminal, one_request, publish_login_terminal};
use super::machines_popup::{fleet, press};
use super::*;
use crate::app::input::{MouseButton, MouseEventKind};
use crate::app::machines::{LOGIN_FAILED_TITLE, login_line};
use crate::chrome::render::MachineHit;
use crate::chrome::snapshot::ClientEndpointId;
use crate::sidebar::fixture::machine;
use hc_vt::{Key, Mods};
use ratatui::layout::Rect;
use serde_json::{Value, json};

/// Right-clicks the machine row of `id` and returns the menu's labels.
fn open_menu(app: &mut App, id: ClientEndpointId) -> Vec<&'static str> {
    app.hit_map.machines = vec![MachineHit {
        rect: Rect::new(0, 0, 12, 1),
        status_badge: Rect::default(),
        collapse_toggle: Rect::default(),
        endpoint_id: id,
    }];
    app.context_menu_press((1, 0));
    let menu = app.menu.as_ref().expect("machine menu");
    menu.items().iter().map(|item| item.label).collect()
}

/// Moves the menu highlight to Reconnect and presses Enter.
fn choose_by_key(app: &mut App, id: ClientEndpointId) {
    let labels = open_menu(app, id);
    let index = labels.iter().position(|label| *label == "Reconnect");
    for _ in 0..index.expect("Reconnect item") {
        press(app, Key::ArrowDown);
    }
    press(app, Key::Enter);
}

/// Left-clicks the drawn Reconnect row.
fn choose_by_click(app: &mut App, id: ClientEndpointId) {
    let labels = open_menu(app, id);
    let index = labels.iter().position(|label| *label == "Reconnect");
    let index = index.expect("Reconnect item");
    draw_to(app, 80, 24);
    let (rect, _) = app.hit_map.context_menu_rows[index];
    app.on_input(
        input::UiEvent::Mouse(input::MouseInput {
            kind: MouseEventKind::Down(MouseButton::Left),
            col: rect.x,
            row: rect.y,
            mods: Mods::NONE,
            sgr_position: None,
        }),
        80,
    );
}

#[tokio::test]
async fn only_a_remote_machine_that_is_not_online_offers_reconnect() {
    let mut app = fleet();
    for (name, offered) in [
        ("host-a", false),
        ("host-b", true),
        ("host-c", true),
        ("host-d", true),
    ] {
        let labels = open_menu(&mut app, remote(name));
        assert_eq!(labels.contains(&"Reconnect"), offered, "{name}: {labels:?}");
        app.menu = None;
    }
    let labels = open_menu(&mut app, ClientEndpointId::Local);
    assert!(!labels.contains(&"Reconnect"), "{labels:?}");
}

#[tokio::test]
async fn no_machine_offers_reconnect_while_hc_tuis_own_link_to_the_core_is_down() {
    let mut app = fleet();
    app.view.inventory_mut().set_offline(true);
    app.refresh_projection();
    for name in ["host-a", "host-b", "host-c", "host-d"] {
        let labels = open_menu(&mut app, remote(name));
        assert!(!labels.contains(&"Reconnect"), "{name}: {labels:?}");
        app.menu = None;
    }
}

/// Chooses Reconnect on `host-c` and returns the `terminal.run` params.
async fn start_login(app: &mut App, choose: fn(&mut App, ClientEndpointId)) -> Value {
    let rx = operations(app);
    core_id(app, "core-fake-1");
    let server = tokio::spawn(one_request(rx, "terminal.run", run_reply("t9", 9)));
    choose(app, remote("host-c"));
    assert!(app.menu.is_none());
    assert!(app.machines.is_none());
    settle(app).await;
    server.await.unwrap()
}

#[tokio::test]
async fn reconnect_opens_the_login_of_that_machine_by_key_and_by_click() {
    for choose in [choose_by_key, choose_by_click] {
        let mut app = fleet();
        let params = start_login(&mut app, choose).await;
        assert_eq!(params["line"], login_line("host-c"));
        assert_eq!(params["size"]["cols"], 77, "{params}");
        assert!(app.machines.is_none());
        // Drawing refits the popup; it stays full width, also once failed.
        for title in ["ssh", LOGIN_FAILED_TITLE] {
            publish_login_terminal(&mut app, 2, title);
            draw_to(&mut app, 80, 24);
            let popup = app.popup.as_ref().expect("login terminal");
            assert_eq!(popup.pane.allocated_size().0, 77, "{title}");
        }
    }
}

#[tokio::test]
async fn after_a_successful_login_it_connects_and_returns_to_the_terminal() {
    let mut app = fleet();
    start_login(&mut app, choose_by_key).await;
    publish_login_terminal(&mut app, 2, "ssh");

    let methods = end_login_terminal(&mut app).await;
    assert!(
        methods.contains(&"machine.connect".to_owned()),
        "{methods:?}"
    );
    assert!(app.popup.is_none());
    assert!(app.machines.is_none());
}

#[tokio::test]
async fn a_failed_login_stays_open_and_does_not_connect() {
    let mut app = fleet();
    start_login(&mut app, choose_by_key).await;
    publish_login_terminal(&mut app, 2, LOGIN_FAILED_TITLE);
    assert!(app.popup.is_some(), "the output stays readable");

    let methods = end_login_terminal(&mut app).await;
    assert!(
        !methods.contains(&"machine.connect".to_owned()),
        "{methods:?}"
    );
    assert!(app.popup.is_none());
    assert!(app.machines.is_none());
}

#[tokio::test]
async fn a_login_terminal_that_never_started_is_forgotten() {
    let mut app = fleet();
    let _rx = operations(&mut app);
    choose_by_key(&mut app, remote("host-c"));
    app.on_operation(Some(Err("no terminal".into())));
    assert!(app.machine_login.is_none());
}

#[tokio::test]
async fn a_login_that_found_a_float_run_in_flight_is_not_kept() {
    let mut app = fleet();
    let _rx = operations(&mut app);
    core_id(&mut app, "core-fake-1");
    app.reconcile_published_view();
    app.run_custom_command(&super::floats::command("exec \"${SHELL:-sh}\""));
    assert!(app.popup_pending.as_ref().is_some_and(|p| p.persistent));

    app.reconnect_machine("host-c".into());
    assert!(app.machine_login.is_none());
    assert!(!app.shows_machine_login());
    app.machine_login_started("t-other");
    assert!(app.machine_login.is_none());
}

#[tokio::test]
async fn a_login_whose_request_could_not_be_submitted_is_not_kept() {
    let mut app = fleet();
    let _rx = operations(&mut app);
    app.view.rpc = hc_proto::watch::Link::Connecting { attempt: 1 };

    app.reconnect_machine("host-c".into());
    assert!(app.machine_login.is_none());
    assert!(!app.shows_machine_login());
}

#[tokio::test]
async fn reconnect_on_a_via_machine_only_connects_it() {
    for choose in [choose_by_key, choose_by_click] {
        let mut via = machine("host-b", "unreachable");
        via.via = true;
        let mut app = app_multi(vec![], vec![via]);
        pending(&mut app);
        app.area = (80, 24);
        let rx = operations(&mut app);
        let server = tokio::spawn(one_request(rx, "machine.connect", json!({})));
        choose(&mut app, remote("host-b"));
        assert!(app.popup_pending.is_none());
        assert!(app.machines.is_none());
        settle(&mut app).await;
        assert_eq!(server.await.unwrap(), json!({"machine": "host-b"}));
        assert!(app.machines.is_none());
    }
}
