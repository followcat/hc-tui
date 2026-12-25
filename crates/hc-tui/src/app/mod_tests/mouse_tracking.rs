//! Mouse-tracking indicator badges and per-pane local bypass toggling
//! (clickable badge, `keys.toggle_mouse_tracking` / `Ctrl+B M`, and pane context menu).
use super::*;
use hc_vt::{Action as KeyAction, Key, Mods};
use input::{MouseButton, MouseEventKind, MouseInput};
use std::sync::Mutex;

fn pending(app: &mut App) {
    app.open_attach = Arc::new(|_| Box::pin(std::future::pending()));
    app.pane = pane::Pane::new(app.pane_tx.clone(), app.open_attach.clone());
}

fn history_vt(lines: usize, tracking: bool) -> hc_vt::Vt {
    let mut vt = hc_vt::Vt::new(60, 8, 8192);
    for line in 1..=lines {
        vt.feed(format!("line{line:02} hello world").as_bytes());
        if line < lines {
            vt.feed(b"\r\n");
        }
    }
    if tracking {
        vt.feed(b"\x1b[?1000h");
        assert!(vt.mouse_tracking());
    }
    vt
}

fn mouse(kind: MouseEventKind, col: u16, row: u16) -> MouseInput {
    MouseInput {
        kind,
        col,
        row,
        mods: Mods::NONE,
        sgr_position: None,
    }
}

fn capture_host(app: &mut App) -> Arc<Mutex<Vec<u8>>> {
    let out = Arc::new(Mutex::new(Vec::new()));
    let sink = out.clone();
    app.host_control = Box::new(move |bytes| {
        sink.lock().unwrap().extend_from_slice(bytes);
        Ok(())
    });
    out
}

fn pane_hit(app: &App, id: &str) -> crate::chrome::render::PaneHit {
    app.hit_map
        .panes
        .iter()
        .find(|hit| hit.pane_id == id)
        .cloned()
        .expect("pane hit exists")
}

fn tracking_app(vt: hc_vt::Vt, w: u16, h: u16) -> App {
    let mut app = app_with(&["t1"]);
    pending(&mut app);
    app.reconcile_published_view();
    app.focus_pane("t1".into());
    app.pane.install_vt(vt);
    app.area = (w, h);
    draw_to(&mut app, w, h);
    app
}

#[tokio::test]
async fn normal_pane_shows_no_mouse_badge_and_toggle_does_not_arm_hidden_bypass() {
    let mut app = tracking_app(history_vt(6, false), 120, 24);
    let backend = draw_to(&mut app, 120, 24);
    let lines = screen_lines(&backend);
    assert!(app.hit_map.extra.mouse_badge.is_none());
    assert!(!lines[0].contains("MOUSE"));
    assert!(!lines[0].contains("LOCAL"));

    app.on_action(crate::input::KeybindAction::ToggleMouseTracking, 120);
    assert!(
        !app.pane_mouse_tracking_bypassed("t1"),
        "toggling a non-tracking pane must not secretly arm a hidden bypass"
    );
}

#[tokio::test]
async fn clicking_tab_bar_mouse_badge_toggles_drag_wheel_page_keys_and_right_click() {
    let mut app = tracking_app(history_vt(25, true), 120, 24);
    let out = capture_host(&mut app);

    // Active mouse tracking: prominent peach badge on tab bar right.
    let backend = draw_to(&mut app, 120, 24);
    let badge = app
        .hit_map
        .extra
        .mouse_badge
        .expect("tab bar mouse badge hit");
    assert_eq!(badge.y, 0);
    let tab_row = &screen_lines(&backend)[0];
    assert!(
        tab_row.contains("MOUSE · app · ^B M"),
        "expected full app badge on tab bar: {tab_row:?}"
    );
    assert_eq!(
        backend.buffer()[(badge.x, badge.y)].bg,
        app.shell.palette.peach
    );

    // While App mode is active, wheel and plain PageUp go to the program.
    let hit = pane_hit(&app, "t1");
    let before_offset = app.pane.vt_ref().unwrap().scrollbar().unwrap().offset;
    let backlog_before = app.pane.input_backlog().0;
    app.on_mouse(mouse(
        MouseEventKind::ScrollUp,
        hit.inner_rect.x + 1,
        hit.inner_rect.y + 1,
    ));
    assert_eq!(
        app.pane.vt_ref().unwrap().scrollbar().unwrap().offset,
        before_offset
    );
    assert_eq!(app.pane.input_backlog().0, backlog_before + 1);

    let pgup = term_key(Key::PageUp, Mods::NONE, KeyAction::Press);
    assert!(!app.pane_page_scroll(&pgup));

    // Also arm per-pane right-click passthrough so we prove Local mode overrides it.
    app.right_click_panes.insert("t1".into());

    // Click the tab bar badge -> switches to Local mode.
    let outcome = app.on_mouse(mouse(
        MouseEventKind::Down(MouseButton::Left),
        badge.x + 1,
        badge.y,
    ));
    assert_eq!(outcome, pane_mouse::MouseOutcome::Changed);
    assert!(app.pane_mouse_tracking_bypassed("t1"));

    let backend = draw_to(&mut app, 120, 24);
    let local_badge = app
        .hit_map
        .extra
        .mouse_badge
        .expect("local badge remains clickable");
    let tab_row = &screen_lines(&backend)[0];
    assert!(
        tab_row.contains("MOUSE · local · ^B M"),
        "expected local badge on tab bar: {tab_row:?}"
    );
    assert_eq!(
        backend.buffer()[(local_badge.x, local_badge.y)].fg,
        app.shell.palette.teal
    );

    // Plain wheel up scrolls local scrollback instead of forwarding to the program.
    let backlog_local = app.pane.input_backlog().0;
    app.on_mouse(mouse(
        MouseEventKind::ScrollUp,
        hit.inner_rect.x + 1,
        hit.inner_rect.y + 1,
    ));
    let after_wheel = app.pane.vt_ref().unwrap().scrollbar().unwrap().offset;
    assert!(
        after_wheel < before_offset,
        "wheel scrolls locally when paused"
    );
    assert_eq!(app.pane.input_backlog().0, backlog_local);

    // Plain PageUp scrolls local scrollback too.
    assert!(app.pane_page_scroll(&pgup));
    assert!(app.pane.vt_ref().unwrap().scrollbar().unwrap().offset < after_wheel);

    // Plain left-drag selects text and copies via OSC 52.
    app.pane.vt().unwrap().scroll_to_bottom();
    draw_to(&mut app, 120, 24);
    let hit = pane_hit(&app, "t1");
    out.lock().unwrap().clear();
    app.on_mouse(mouse(
        MouseEventKind::Down(MouseButton::Left),
        hit.inner_rect.x,
        hit.inner_rect.y,
    ));
    app.on_mouse(mouse(
        MouseEventKind::Drag(MouseButton::Left),
        hit.inner_rect.x + 5,
        hit.inner_rect.y,
    ));
    app.on_mouse(mouse(
        MouseEventKind::Up(MouseButton::Left),
        hit.inner_rect.x + 5,
        hit.inner_rect.y,
    ));
    assert!(
        !out.lock().unwrap().is_empty(),
        "plain left-drag copies via OSC 52 while mouse tracking is paused"
    );

    // Right-click opens Herdr context menu even though right_click_panes was armed.
    app.on_mouse(mouse(
        MouseEventKind::Down(MouseButton::Right),
        hit.inner_rect.x + 2,
        hit.inner_rect.y + 2,
    ));
    assert!(
        app.menu.is_some(),
        "right-click opens context menu in local mode"
    );
    app.menu = None;

    // Clicking the badge again immediately resumes App mouse tracking.
    app.on_mouse(mouse(
        MouseEventKind::Down(MouseButton::Left),
        local_badge.x + 1,
        local_badge.y,
    ));
    assert!(!app.pane_mouse_tracking_bypassed("t1"));
    let backend = draw_to(&mut app, 120, 24);
    assert!(screen_lines(&backend)[0].contains("MOUSE · app · ^B M"));

    // Program turns off mouse tracking -> badge disappears completely.
    app.pane.vt().unwrap().feed(b"\x1b[?1000l");
    let backend = draw_to(&mut app, 120, 24);
    assert!(app.hit_map.extra.mouse_badge.is_none());
    assert!(!screen_lines(&backend)[0].contains("MOUSE"));
}

#[tokio::test]
async fn prefix_shift_m_toggles_per_pane_without_affecting_other_panes() {
    let mut app = app_with(&["t1", "t2"]);
    pending(&mut app);
    app.reconcile_published_view();
    app.focus_pane("t1".into());
    // Reset `app.pane` to Idle so no test-only "Reconnecting" notice overlays
    // the top-right split pane border; both split panes render via observers.
    pending(&mut app);
    for id in ["t1", "t2"] {
        let mut obs = pane::Pane::new(app.pane_tx.clone(), app.open_attach.clone());
        obs.install_vt(history_vt(12, true));
        app.observers.insert(id.into(), obs);
    }
    app.area = (120, 24);
    draw_to(&mut app, 120, 24);

    // Send Ctrl+B then Shift+M (default `prefix+shift+m`).
    let prefix = term_key(Key::Char('b'), Mods::CTRL, KeyAction::Press);
    let shift_m = term_key(Key::Char('M'), Mods::SHIFT, KeyAction::Press);
    app.on_input(UiEvent::Key(prefix), 120);
    app.on_input(UiEvent::Key(shift_m), 120);

    assert!(app.pane_mouse_tracking_bypassed("t1"));
    assert!(
        !app.pane_mouse_tracking_bypassed("t2"),
        "bypass is scoped per pane"
    );
}

#[tokio::test]
async fn hidden_tab_bar_fallback_badge_is_clickable_and_never_leaks_to_child() {
    let mut app = tracking_app(history_vt(12, true), 100, 24);
    app.shell.hide_tab_bar_when_single_tab = true;
    let backend = draw_to(&mut app, 100, 24);

    let badge = app
        .hit_map
        .extra
        .mouse_badge
        .expect("fallback badge renders when tab bar is hidden");
    assert_eq!(badge.y, 0);
    assert!(screen_lines(&backend)[0].contains("MOUSE · app"));

    let backlog_before = app.pane.input_backlog().0;
    app.on_mouse(mouse(
        MouseEventKind::Down(MouseButton::Left),
        badge.x + 1,
        badge.y,
    ));
    assert!(app.pane_mouse_tracking_bypassed("t1"));
    assert_eq!(
        app.pane.input_backlog().0,
        backlog_before,
        "clicking fallback badge inside pane_surface must not leak to child"
    );
}

#[tokio::test]
async fn mobile_header_renders_clickable_mouse_badge() {
    let mut app = tracking_app(history_vt(12, true), 56, 24);
    let backend = draw_to(&mut app, 56, 24);
    let badge = app
        .hit_map
        .extra
        .mouse_badge
        .expect("mobile header renders clickable mouse badge");
    assert_eq!(badge.y, 1, "mobile badge sits on row 1 of the 2-row header");
    assert!(screen_lines(&backend)[1].contains("MOUSE"));

    app.on_mouse(mouse(
        MouseEventKind::Down(MouseButton::Left),
        badge.x + 1,
        badge.y,
    ));
    assert!(app.pane_mouse_tracking_bypassed("t1"));
    let backend = draw_to(&mut app, 56, 24);
    assert!(screen_lines(&backend)[1].contains("LOCAL"));
}

#[tokio::test]
async fn floating_popup_mouse_badge_clicks_toggle_local_scroll_page_and_selection() {
    let mut app = app_with(&["t1"]);
    pending(&mut app);
    app.reconcile_published_view();
    let key = super::floats::spawn_shown(&mut app, "t9", 9);
    let mut terms: Vec<_> = app.view.inventory.terminals().values().cloned().collect();
    terms.push(super::floats::float_term("t9", &key.owner, 9));
    super::floats::publish(&mut app, terms);
    app.area = (100, 30);
    app.notice = None;
    app.popup
        .as_mut()
        .expect("float shown")
        .pane
        .install_vt(history_vt(25, true));
    let out = capture_host(&mut app);

    let backend = draw_to(&mut app, 100, 30);
    let badge = app
        .hit_map
        .extra
        .popup_mouse_badge
        .expect("popup top border shows mouse badge");
    let lines = screen_lines(&backend);
    assert!(
        lines[usize::from(badge.y)].contains("MOUSE"),
        "badge={badge:?}, row={:?}, lines=\n{}",
        lines[usize::from(badge.y)],
        lines.join("\n")
    );

    // Click popup badge -> stays open and switches popup to Local mode.
    app.on_mouse(mouse(
        MouseEventKind::Down(MouseButton::Left),
        badge.x + 1,
        badge.y,
    ));
    assert!(app.popup.is_some());
    assert!(app.pane_mouse_tracking_bypassed("t9"));
    let backend = draw_to(&mut app, 100, 30);
    assert!(screen_lines(&backend)[usize::from(badge.y)].contains("LOCAL"));

    // Wheel up scrolls popup scrollback locally.
    let hit = app.hit_map.popup.clone().expect("popup hit");
    let before_offset = app
        .popup
        .as_ref()
        .unwrap()
        .pane
        .vt_ref()
        .unwrap()
        .scrollbar()
        .unwrap()
        .offset;
    app.on_mouse(mouse(
        MouseEventKind::ScrollUp,
        hit.inner_rect.x + 1,
        hit.inner_rect.y + 1,
    ));
    let after_wheel = app
        .popup
        .as_ref()
        .unwrap()
        .pane
        .vt_ref()
        .unwrap()
        .scrollbar()
        .unwrap()
        .offset;
    assert!(after_wheel < before_offset);

    // Plain PageUp scrolls popup scrollback locally too.
    let pgup = term_key(Key::PageUp, Mods::NONE, KeyAction::Press);
    app.on_input(UiEvent::Key(pgup), 100);
    assert!(
        app.popup
            .as_ref()
            .unwrap()
            .pane
            .vt_ref()
            .unwrap()
            .scrollbar()
            .unwrap()
            .offset
            < after_wheel
    );

    // Plain left-drag selects text inside the popup and copies via OSC 52.
    app.popup
        .as_mut()
        .unwrap()
        .pane
        .vt()
        .unwrap()
        .scroll_to_bottom();
    draw_to(&mut app, 100, 30);
    let hit = app.hit_map.popup.clone().expect("popup hit");
    out.lock().unwrap().clear();
    app.on_mouse(mouse(
        MouseEventKind::Down(MouseButton::Left),
        hit.inner_rect.x,
        hit.inner_rect.y,
    ));
    app.on_mouse(mouse(
        MouseEventKind::Drag(MouseButton::Left),
        hit.inner_rect.x + 5,
        hit.inner_rect.y,
    ));
    app.on_mouse(mouse(
        MouseEventKind::Up(MouseButton::Left),
        hit.inner_rect.x + 5,
        hit.inner_rect.y,
    ));
    assert!(!out.lock().unwrap().is_empty());
}

#[tokio::test]
async fn pane_context_menu_pauses_and_resumes_mouse_tracking() {
    let mut app = tracking_app(history_vt(12, true), 120, 24);
    let hit = pane_hit(&app, "t1");

    // Open right-click menu on tracking pane.
    app.on_mouse(mouse(
        MouseEventKind::Down(MouseButton::Right),
        hit.inner_rect.x + 1,
        hit.inner_rect.y + 1,
    ));
    let menu = app.menu.as_ref().expect("context menu opened");
    let pause_idx = menu
        .items()
        .iter()
        .position(|item| item.label == "Pause pane mouse tracking")
        .expect("pause item present");
    draw_to(&mut app, 120, 24);
    let row_rect = app
        .hit_map
        .context_menu_rows
        .iter()
        .find(|(_, idx)| *idx == pause_idx)
        .expect("pause row hit")
        .0;
    app.on_mouse(mouse(
        MouseEventKind::Down(MouseButton::Left),
        row_rect.x + 1,
        row_rect.y,
    ));
    assert!(app.pane_mouse_tracking_bypassed("t1"));

    // Re-open menu -> label now reads "Resume pane mouse tracking".
    app.on_mouse(mouse(
        MouseEventKind::Down(MouseButton::Right),
        hit.inner_rect.x + 1,
        hit.inner_rect.y + 1,
    ));
    let menu = app.menu.as_ref().expect("context menu reopened");
    assert!(
        menu.items()
            .iter()
            .any(|item| item.label == "Resume pane mouse tracking")
    );
}

#[tokio::test]
async fn split_pane_top_border_badges_toggle_each_pane_independently() {
    use hc_proto::watch::{DocKey, Document};
    use serde_json::json;

    let mut app = app_with_spaces(&[("t1", "work"), ("t2", "work")]);
    pending(&mut app);
    app.focused = Some("t1".into());
    app.refresh_projection();
    let key = crate::project::layout_key(
        None,
        app.projection.snapshot.focused_tab_id.as_ref().unwrap(),
    );
    let value = json!({
        "schema": 1,
        "focus": "t1",
        "tabs": {
            key: {
                "root": {
                    "type": "split",
                    "vertical": false,
                    "ratio": 0.5,
                    "first": { "type": "pane", "terminal": "t1" },
                    "second": { "type": "pane", "terminal": "t2" }
                }
            }
        }
    });
    app.view.documents_mut().insert(
        DocKey {
            machine: None,
            name: "hc-tui".into(),
        },
        Arc::new(Document {
            value,
            version: 2,
            ..Default::default()
        }),
    );
    app.reconcile_published_view();
    app.focus_pane("t1".into());
    // Reset `app.pane` to Idle so no test-only "Reconnecting" notice overlays
    // the top-right split pane border; both split panes render via observers.
    pending(&mut app);
    for id in ["t1", "t2"] {
        let mut obs = pane::Pane::new(app.pane_tx.clone(), app.open_attach.clone());
        obs.install_vt(history_vt(12, true));
        app.observers.insert(id.into(), obs);
    }
    app.area = (120, 24);

    let backend = draw_to(&mut app, 120, 24);
    let t1_badge = app
        .hit_map
        .extra
        .pane_mouse_badges
        .iter()
        .find(|(_, id)| id == "t1")
        .expect("focused split pane renders its own border mouse badge")
        .0;
    let t2_badge = app
        .hit_map
        .extra
        .pane_mouse_badges
        .iter()
        .find(|(_, id)| id == "t2")
        .expect("unfocused split pane renders its own border mouse badge")
        .0;
    let slice = |b: &TestBackend, r: ratatui::layout::Rect| -> String {
        (r.x..r.right())
            .map(|x| b.buffer()[(x, r.y)].symbol())
            .collect()
    };
    assert!(
        slice(&backend, t1_badge).contains("MOUSE"),
        "t1 border shows MOUSE: {:?}",
        slice(&backend, t1_badge)
    );
    assert!(
        slice(&backend, t2_badge).contains("MOUSE"),
        "t2 border shows MOUSE: {:?}",
        slice(&backend, t2_badge)
    );

    // Clicking t2's border badge pauses t2 without changing t1.
    app.on_mouse(mouse(
        MouseEventKind::Down(MouseButton::Left),
        t2_badge.x + 1,
        t2_badge.y,
    ));
    assert!(app.pane_mouse_tracking_bypassed("t2"));
    assert!(!app.pane_mouse_tracking_bypassed("t1"));
    let backend = draw_to(&mut app, 120, 24);
    let t2_local = app
        .hit_map
        .extra
        .pane_mouse_badges
        .iter()
        .find(|(_, id)| id == "t2")
        .expect("t2 border badge stays rendered in local mode")
        .0;
    assert!(
        slice(&backend, t2_local).contains("LOCAL"),
        "t2 border shows LOCAL: {:?}",
        slice(&backend, t2_local)
    );
    assert!(
        slice(&backend, t1_badge).contains("MOUSE"),
        "t1 border stays in MOUSE mode: {:?}",
        slice(&backend, t1_badge)
    );
}
