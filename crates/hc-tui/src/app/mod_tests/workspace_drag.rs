//! Reordering workspaces by dragging their sidebar rows (herdr 0.9.5).
use super::endpoint_nav::{app_multi, pending_attach, remote};
use super::focus_request_gates::{file_preview, popup};
use super::image_paste::{core_id, operations, settle};
use super::sidebar_tab_rows::tabbed;
use super::sidebar_tab_rows_worktree::in_checkout;
use super::*;
use crate::app::input::{MouseButton, MouseEventKind};
use crate::app::mouse::ChromeDrag;
use crate::app::popup::PopupPending;
use crate::app::wake::WakeKind;
use crate::config::SidebarCollapsedModeConfig;
use crate::input::KeybindAction as A;
use crate::sidebar::fixture::machine;
use crate::testcore::DEADLINE;
use hc_proto::terminal::Terminal as Term;
use ratatui::layout::Rect;
use serde_json::{Value, json};

pub(super) const H: u16 = 40;

/// Puts an overlay up and takes it down again.
type Overlay = (fn(&mut App), fn(&mut App));

pub(super) fn drag_app(terms: Vec<Term>, machines: Vec<hc_proto::machine::MachineView>) -> App {
    let focused = terms[0].address.clone();
    let mut app = app_multi(terms, machines);
    pending_attach(&mut app);
    core_id(&mut app, "core-fake-1");
    app.focused = Some(focused);
    app.reconcile_published_view();
    draw_to(&mut app, 100, H);
    app
}

pub(super) fn plain(address: &str, space: &str) -> Term {
    tabbed(address, space, "tab", None)
}

/// Local workspaces `one`, `two` and `three`; `one` is focused.
fn three() -> App {
    let spaces = [("t1", "one"), ("t2", "two"), ("t3", "three")];
    drag_app(spaces.map(|(t, s)| plain(t, s)).to_vec(), vec![])
}

pub(super) fn row(app: &App, endpoint: &ClientEndpointId, label: &str) -> Rect {
    let snapshot = app.endpoint_snapshot(endpoint).unwrap();
    let mut spaces = snapshot.workspaces.iter();
    let space = spaces.find(|w| w.label == label).unwrap();
    app.hit_map
        .workspaces
        .iter()
        .find(|hit| &hit.endpoint_id == endpoint && hit.workspace_id == space.workspace_id)
        .unwrap_or_else(|| panic!("no row for {label}"))
        .rect
}

pub(super) fn local(app: &App, label: &str) -> Rect {
    row(app, &ClientEndpointId::Local, label)
}

pub(super) fn mouse(app: &mut App, kind: MouseEventKind, (col, row): (u16, u16)) {
    app.on_mouse(input::MouseInput {
        kind,
        col,
        row,
        mods: hc_vt::Mods::NONE,
        sgr_position: None,
    });
}

pub(super) fn grab(app: &mut App, rect: Rect, to: (u16, u16)) {
    mouse(app, MouseEventKind::Down(MouseButton::Left), (3, rect.y));
    mouse(app, MouseEventKind::Drag(MouseButton::Left), to);
}

pub(super) fn release(app: &mut App, at: (u16, u16)) {
    mouse(app, MouseEventKind::Up(MouseButton::Left), at);
}

/// `three()` with its layout writes observed, and the rows of `one` and `three`.
fn watched() -> (App, mpsc::Receiver<crate::testcore::FakeCore>, Rect, Rect) {
    let mut app = three();
    let rx = operations(&mut app);
    let (one, three) = (local(&app, "one"), local(&app, "three"));
    (app, rx, one, three)
}

/// The row of the drop line, `None` when nothing would move.
fn drop_row(app: &App) -> Option<u16> {
    match &app.chrome_drag {
        Some(ChromeDrag::Workspace { drop }) => drop.map(|drop| drop.row),
        _ => None,
    }
}

fn sidebar(app: &mut App) -> Vec<String> {
    let lines = screen_lines(&draw_to(app, 100, H)).into_iter();
    lines.map(|line| line.chars().take(26).collect()).collect()
}

/// Answer the layout write a release asked for on an empty document, take the
/// result over like the client does, and return the stored order.
pub(super) async fn commit(
    app: &mut App,
    rx: &mut mpsc::Receiver<crate::testcore::FakeCore>,
) -> Value {
    let core = tokio::time::timeout(DEADLINE, rx.recv()).await;
    let mut core = core.expect("a layout write").unwrap();
    let server = tokio::spawn(async move {
        core.read_hello().await;
        core.answer_hello(true, &["doc.get", "doc.set"], &[]).await;
        let mut stored = Value::Null;
        for (method, reply) in [
            ("doc.get", json!({"version":1,"value":null})),
            ("doc.set", json!({"version":2})),
        ] {
            let request = core.read_request().await;
            assert_eq!(request["method"], method);
            core.reply(&request["id"], reply).await;
            stored = request["params"]["value"]["spaces"].clone();
        }
        stored
    });
    settle(app).await;
    server.await.unwrap()
}

#[tokio::test]
async fn a_drag_shows_its_landing_line_and_the_release_reorders() {
    let (mut app, mut rx, one, three) = watched();
    let top = (3, one.y - 1);
    grab(&mut app, three, top);
    assert_eq!(drop_row(&app), Some(top.1));
    let lines = sidebar(&mut app);
    assert!(lines[usize::from(top.1)].starts_with(&"─".repeat(25)));
    let screen = draw_to(&mut app, 100, H);
    let dragged = &screen.buffer()[(1, three.y)];
    assert_eq!(dragged.bg, app.shell.palette.surface1);

    release(&mut app, top);
    assert!(app.chrome_drag.is_none() && app.workspace_press.is_none());
    let stored = commit(&mut app, &mut rx).await;
    assert_eq!(
        stored,
        json!({"":["space:5:three","space:3:one","space:3:two"]})
    );
    let labels: Vec<_> = app
        .projection
        .snapshot
        .workspaces
        .iter()
        .map(|w| (w.number, w.label.as_str()))
        .collect();
    assert_eq!(labels, [(1, "three"), (2, "one"), (3, "two")]);
    let whole = sidebar(&mut app).join("\n");
    let at = |label: &str| whole.find(label).unwrap();
    assert!(at("three") < at("one") && at("one") < at("two"), "{whole}");
    assert_eq!(app.focused.as_deref(), Some("t1"), "a drag never focuses");
}

#[tokio::test]
async fn the_blank_space_under_the_list_is_its_end() {
    let (mut app, mut rx, one, three) = watched();
    grab(&mut app, one, (3, three.bottom() + 3));
    assert_eq!(drop_row(&app), Some(three.bottom()));
    release(&mut app, (3, three.bottom() + 3));
    let stored = commit(&mut app, &mut rx).await;
    assert_eq!(
        stored,
        json!({"":["space:3:two","space:5:three","space:3:one"]})
    );
}

#[tokio::test]
async fn a_release_that_moves_nothing_is_a_click_only_near_the_press() {
    let mut app = three();
    let mut rx = operations(&mut app);
    let two = local(&app, "two");
    grab(&mut app, two, (4, two.y));
    release(&mut app, (4, two.y));
    assert_eq!(app.focused.as_deref(), Some("t2"));

    let mut far = three();
    let mut far_rx = operations(&mut far);
    grab(&mut far, two, (20, two.y));
    assert!(drop_row(&far).is_some());
    release(&mut far, (20, two.y));
    assert_eq!(far.focused.as_deref(), Some("t1"));

    // Below the list area nothing can land, and the release cancels.
    let below = far.hit_map.workspace_body.bottom();
    grab(&mut far, two, (3, two.y + 1));
    mouse(
        &mut far,
        MouseEventKind::Drag(MouseButton::Left),
        (3, below),
    );
    assert!(matches!(
        far.chrome_drag,
        Some(ChromeDrag::Workspace { drop: None })
    ));
    release(&mut far, (3, below));
    assert_eq!(far.focused.as_deref(), Some("t1"));
    tokio::task::yield_now().await;
    assert!(far_rx.try_recv().is_err(), "no layout write");
    // Only the click's own focus write reaches the core.
    drop(app);
    while let Ok(mut core) = rx.try_recv() {
        core.read_hello().await;
    }
}

/// `acme-shop` with worktrees `wt-a` and `wt-b`, between `docs` and `tools`.
fn repository() -> App {
    let member = |address: &str, name: &str, linked: bool| {
        in_checkout(plain(address, name), "core-fake-1", name, linked)
    };
    drag_app(
        vec![
            plain("t1", "docs"),
            member("t2", "wt-a", true),
            member("t3", "main", false),
            plain("t4", "tools"),
            member("t5", "wt-b", true),
        ],
        vec![],
    )
}

#[tokio::test]
async fn a_checkout_drags_its_worktrees_along() {
    let mut app = repository();
    let mut rx = operations(&mut app);
    let (main, tools) = (local(&app, "main"), local(&app, "tools"));
    let end = (3, tools.bottom());
    grab(&mut app, main, end);
    release(&mut app, end);
    let stored = commit(&mut app, &mut rx).await;
    assert_eq!(
        stored,
        json!({"":["space:4:docs","space:5:tools","space:4:main","space:4:wt-a","space:4:wt-b"]})
    );
}

#[tokio::test]
async fn nothing_lands_between_worktrees_and_a_worktree_row_stays() {
    let mut app = repository();
    let docs = local(&app, "docs");
    let (main, wt_a, wt_b) = (
        local(&app, "main"),
        local(&app, "wt-a"),
        local(&app, "wt-b"),
    );
    let tools = local(&app, "tools");
    let lines = [main.y - 1, tools.y - 1];
    for pointer in [main.y, wt_a.y, wt_b.y] {
        grab(&mut app, docs, (3, pointer));
        let row = drop_row(&app).unwrap();
        assert!(lines.contains(&row), "{pointer}: {row} not in {lines:?}");
    }
    grab(&mut app, wt_a, (3, docs.y));
    assert!(app.chrome_drag.is_none());

    // A worktree whose checkout is not open stands alone and moves alone.
    let lone = in_checkout(plain("t2", "wt-a"), "core-fake-1", "wt-a", true);
    let mut app = drag_app(vec![plain("t1", "docs"), lone], vec![]);
    let (docs, lone) = (local(&app, "docs"), local(&app, "wt-a"));
    grab(&mut app, lone, (3, docs.y - 1));
    assert_eq!(drop_row(&app), Some(docs.y - 1));
}

#[tokio::test]
async fn a_workspace_moves_among_its_own_machines_rows_only() {
    let mut terms = vec![plain("t1", "one"), plain("t2", "two")];
    // The same workspace id on both machines names two workspaces.
    terms.extend([plain("host-a/t1", "one"), plain("host-a/t2", "two")]);
    for compact in [false, true] {
        let mut app = drag_app(terms.clone(), vec![machine("host-a", "connected")]);
        app.shell.compact_sidebar = compact;
        draw_to(&mut app, 100, H);
        let mut rx = operations(&mut app);
        let host = remote("host-a");
        let (one, two) = (row(&app, &host, "one"), row(&app, &host, "two"));
        let foreign = local(&app, "two");
        grab(&mut app, two, (3, foreign.y));
        assert!(app.chrome_drag.is_none(), "compact {compact}");

        mouse(
            &mut app,
            MouseEventKind::Drag(MouseButton::Left),
            (3, one.y - 1),
        );
        assert_eq!(drop_row(&app), Some(one.y - 1));
        let screen = draw_to(&mut app, 100, H);
        assert!(screen_lines(&screen)[usize::from(one.y - 1)].starts_with(&"─".repeat(25)));
        let tint = app.shell.palette.surface1;
        assert_eq!(screen.buffer()[(4, two.y)].bg, tint);
        assert_ne!(screen.buffer()[(4, foreign.y)].bg, tint);

        release(&mut app, (3, one.y - 1));
        let stored = commit(&mut app, &mut rx).await;
        assert_eq!(stored, json!({"host-a":["space:3:two","space:3:one"]}));

        // The end of the local list stops above the next machine's heading.
        let (one, two) = (local(&app, "one"), local(&app, "two"));
        grab(&mut app, one, (3, two.bottom() - 1));
        assert_eq!(drop_row(&app), Some(two.bottom() - 1));
    }
}

#[tokio::test]
async fn one_line_rows_reach_both_ends_of_a_full_compact_list() {
    let names: Vec<_> = (1..=30)
        .map(|n| (format!("t{n}"), format!("s{n}")))
        .collect();
    let terms = names.iter().map(|(t, s)| plain(t, s)).collect();
    let mut app = drag_app(terms, vec![]);
    app.shell.compact_sidebar = true;
    draw_to(&mut app, 100, H);
    let (first, second) = (local(&app, "s1"), local(&app, "s2"));
    grab(&mut app, second, (3, first.y - 1));
    assert_eq!(drop_row(&app), Some(first.y - 1));
    let heading = usize::from(first.y - 1);
    assert!(sidebar(&mut app)[heading].starts_with(&"─".repeat(24)));

    app.shell_state.workspace_scroll = usize::MAX;
    draw_to(&mut app, 100, H);
    let last = local(&app, "s30");
    assert_eq!(last.bottom(), app.hit_map.workspace_body.bottom());
    let dragged = local(&app, "s28");
    grab(&mut app, dragged, (3, last.y));
    let Some(ChromeDrag::Workspace { drop: Some(drop) }) = &app.chrome_drag else {
        panic!("no landing at the last row")
    };
    assert_eq!((drop.index, drop.row), (30, last.y));
}

#[tokio::test]
async fn the_end_is_under_a_workspaces_tab_rows_and_a_folded_rail_never_drags() {
    let mut app = drag_app(
        vec![
            plain("t1", "docs"),
            tabbed("t2", "shop", "api", Some("working")),
            tabbed("t3", "shop", "web", Some("idle")),
        ],
        vec![],
    );
    app.shell.workspace_tab_rows = true;
    draw_to(&mut app, 100, H);
    let (shop, docs) = (local(&app, "shop"), local(&app, "docs"));
    let children = app.hit_map.extra.workspace_children.iter();
    let under = children
        .filter(|(_, endpoint, _)| endpoint.is_local())
        .map(|(rect, _, _)| rect.bottom())
        .max()
        .unwrap();
    assert!(under > shop.bottom());
    grab(&mut app, docs, (3, under - 1));
    assert_eq!(drop_row(&app), Some(under));

    for mode in [
        SidebarCollapsedModeConfig::Compact,
        SidebarCollapsedModeConfig::Rail,
    ] {
        let mut app = three();
        app.shell.sidebar_collapsed_mode = mode;
        app.shell_state.sidebar_collapsed = true;
        draw_to(&mut app, 100, H);
        // Of the two, only the rail has a scrollable list.
        let rail = !app.hit_map.workspace_body.is_empty();
        assert_eq!(rail, mode == SidebarCollapsedModeConfig::Rail);
        let (one, three) = (local(&app, "one"), local(&app, "three"));
        mouse(
            &mut app,
            MouseEventKind::Down(MouseButton::Left),
            (0, three.y),
        );
        mouse(
            &mut app,
            MouseEventKind::Drag(MouseButton::Left),
            (0, one.y),
        );
        assert!(app.workspace_press.is_some() && app.chrome_drag.is_none());
    }
}

#[tokio::test]
async fn a_pressed_row_keeps_the_pointer_over_an_unfocused_pane() {
    let terms = vec![plain("t1", "one"), plain("t2", "one"), plain("t3", "two")];
    let mut app = drag_app(terms, vec![]);
    let mut rx = operations(&mut app);
    let (one, two) = (local(&app, "one"), local(&app, "two"));
    let pane = app.hit_map.panes.iter().find(|p| p.pane_id == "t2");
    let pane = pane.unwrap().inner_rect;
    let over_pane = (pane.x + 1, two.bottom().max(pane.y));
    assert!(pane.contains(over_pane.into()));
    // The drag keeps the pointer over the pane, where nothing can land.
    let under = (3, two.bottom());
    grab(&mut app, one, under);
    mouse(&mut app, MouseEventKind::Drag(MouseButton::Left), over_pane);
    assert_eq!(drop_row(&app), None);
    mouse(&mut app, MouseEventKind::Drag(MouseButton::Left), under);
    assert_eq!(drop_row(&app), Some(two.bottom()));
    release(&mut app, under);
    let stored = commit(&mut app, &mut rx).await;
    assert_eq!(stored, json!({"":["space:3:two","space:3:one"]}));
}

#[tokio::test]
async fn a_release_beside_the_sidebar_moves_nothing() {
    let (mut app, mut rx, one, three) = watched();
    let beside = (app.hit_map.workspace_body.right(), one.y - 1);
    grab(&mut app, three, (3, one.y - 1));
    release(&mut app, beside);
    assert!(app.chrome_drag.is_none() && app.workspace_press.is_none());
    tokio::task::yield_now().await;
    assert!(rx.try_recv().is_err(), "no layout write");
}

/// What the loop does after a turn that changed what is on screen.
fn turn(app: &mut App) {
    app.housekeeping(WakeKind::Input, None, false, false);
}

/// The drag is over: no line, and neither a release nor a later press's
/// release reorders.
async fn assert_dropped(app: &mut App, rx: &mut mpsc::Receiver<crate::testcore::FakeCore>) {
    assert!(app.chrome_drag.is_none() && app.workspace_press.is_none());
    let one = local(app, "one");
    release(app, (3, one.y - 1));
    tokio::task::yield_now().await;
    assert!(rx.try_recv().is_err(), "no layout write");
}

#[tokio::test]
async fn an_overlay_opened_during_a_drag_ends_it() {
    let overlays: [Overlay; 4] = [
        (popup, |app| app.popup = None),
        (file_preview, |app| app.file_preview = None),
        (
            |app| app.on_action(A::RenameTab, 100),
            |app| app.dialog = None,
        ),
        // A popup still starting takes the mouse too, and may never open.
        (
            |app| {
                app.popup_pending = Some(PopupPending {
                    width: None,
                    height: None,
                    persistent: false,
                    owner: String::new(),
                    command: String::new(),
                })
            },
            |app| app.popup_pending = None,
        ),
    ];
    for (open, close) in overlays {
        let (mut app, mut rx, one, three) = watched();
        grab(&mut app, three, (3, one.y - 1));
        assert!(drop_row(&app).is_some());
        turn(&mut app);
        assert!(drop_row(&app).is_some(), "a turn alone ends nothing");
        open(&mut app);
        turn(&mut app);
        close(&mut app);
        turn(&mut app);
        assert_dropped(&mut app, &mut rx).await;
    }
}

#[tokio::test]
async fn a_lost_focus_a_resize_and_a_folded_sidebar_end_the_drag() {
    let events: [fn(&mut App); 3] = [
        |app| {
            app.on_input(input::UiEvent::Focus(false), 100);
        },
        |app| {
            let resize = input::UiEvent::Resize {
                cols: 100,
                rows: H - 1,
            };
            app.on_input(resize, 100);
        },
        |app| {
            app.on_action(A::ToggleSidebar, 100);
            app.on_action(A::ToggleSidebar, 100);
        },
    ];
    for event in events {
        let (mut app, mut rx, one, three) = watched();
        grab(&mut app, three, (3, one.y - 1));
        assert!(drop_row(&app).is_some());
        event(&mut app);
        assert_dropped(&mut app, &mut rx).await;
    }
}

#[tokio::test]
async fn a_new_left_press_ends_a_drag_whose_release_was_lost() {
    let (mut app, mut rx, one, three) = watched();
    grab(&mut app, three, (3, one.y - 1));
    let pane = app.hit_map.panes[0].inner_rect;
    mouse(
        &mut app,
        MouseEventKind::Down(MouseButton::Left),
        (pane.x + 1, pane.y + 1),
    );
    assert_dropped(&mut app, &mut rx).await;
}

#[tokio::test]
async fn a_core_replacement_ends_the_drag() {
    let mut app = three();
    let (one, three) = (local(&app, "one"), local(&app, "three"));
    grab(&mut app, three, (3, one.y));
    assert!(drop_row(&app).is_some());
    core_id(&mut app, "replacement");
    app.reconcile_published_view();
    assert!(app.chrome_drag.is_none() && app.workspace_press.is_none());
}
