//! End-to-end integration tests for Phase 3 compact sidebar shell behavior:
//! baseline parity, top search bar + keybind hints + click-through, compact
//! `+`/`«` header, dedicated bottom footer + update dot, and divider drag.
use super::endpoint_nav::pending_attach;
use super::worker_fixture::{child, opened, press, row_app, spaced};
use super::*;
use crate::app::input::{MouseButton, MouseEventKind};
use crate::config::AgentPanelSortConfig::Spaces;
use crate::sidebar::fixture::{agent, machine};
use hc_vt::Mods;
use ratatui::layout::Rect;
use std::path::PathBuf;

fn build_compact_app(
    compact_sidebar: bool,
    sidebar_search_bar: bool,
    custom_goto: Option<&str>,
    terms: Vec<hc_proto::terminal::Terminal>,
    machines: Vec<hc_proto::machine::MachineView>,
) -> App {
    let mut cfg = crate::config::Config::default();
    cfg.ui.agent_panel_sort = Spaces;
    cfg.ui.agent_panel_space_headers = true;
    cfg.ui.compact_sidebar = compact_sidebar;
    cfg.ui.sidebar_search_bar = sidebar_search_bar;
    if let Some(goto) = custom_goto {
        cfg.keys.goto = crate::config::BindingConfig::one(goto);
    }
    let live = cfg.live_keybinds();
    let shell = crate::chrome::ClientShellConfig::from_config(&cfg, None, None, PathBuf::new());
    let (accepted, _rx) = mpsc::channel(8);
    let (rpc, sub) = crate::testcore::openers(accepted);
    let watcher = Watcher::with_openers(
        rpc,
        sub,
        hc_proto::watch::WatchParams {
            traversal: Some(crate::project::agent_traversal),
            ..hc_proto::watch::WatchParams::default()
        },
    );
    let mut app = App::new(
        watcher,
        Arc::new(|_| Box::pin(std::future::pending())),
        live,
        shell,
        Arc::new(Probe::default()),
    );
    app.area = (80, 30);
    app.sidebar_width = 24;
    pending_attach(&mut app);
    let mut view = View {
        link: hc_proto::watch::Link::Online,
        rpc: hc_proto::watch::Link::Online,
        core: Some(hc_proto::hello::CoreInfo {
            id: "id-local".into(),
            name: "local".into(),
            hostname: None,
        }),
        machines: Some(machines),
        ..Default::default()
    };
    view.inventory_mut().replace(1, terms);
    app.view = view;
    app.focused = app
        .view
        .inventory
        .terminals()
        .values()
        .next()
        .map(|term| term.address.clone());
    app.refresh_projection();
    app
}

#[tokio::test]
async fn baseline_parity_when_compact_off_even_with_search_bar_flag() {
    let terms = vec![spaced("t1", "alpha", 0), agent("t2", "working")];
    let mut baseline = build_compact_app(false, false, None, terms.clone(), vec![]);
    let mut with_inert_flag = build_compact_app(false, true, None, terms, vec![]);
    baseline.sidebar_width = 30;
    with_inert_flag.sidebar_width = 30;
    baseline.update_latest = Some("9.9.9".into());
    with_inert_flag.update_latest = Some("9.9.9".into());

    let buf_base = draw_to(&mut baseline, 80, 30);
    let buf_inert = draw_to(&mut with_inert_flag, 80, 30);
    assert_eq!(buf_base.buffer(), buf_inert.buffer());
    assert!(baseline.hit_map.extra.sidebar_search.is_none());
    assert!(with_inert_flag.hit_map.extra.sidebar_search.is_none());
    assert!(!baseline.hit_map.update_badge.is_empty());
    assert_eq!(
        baseline.hit_map.update_badge,
        with_inert_flag.hit_map.update_badge
    );

    let line0 = screen_lines(&buf_base)[0].clone();
    assert!(
        line0.contains("spaces") && line0.contains("↑v9.9.9"),
        "baseline badge stays: {line0:?}"
    );
    baseline.set_sidebar_section_from_row(15);
    assert!(
        (baseline.shell_state.sidebar_section_split - 0.5).abs() < 1e-4,
        "baseline ratio unchanged"
    );
}

#[tokio::test]
async fn search_bar_hints_clicks_plus_collapse_and_popup_click_through() {
    // 1. Default goto hint (`prefix+g`) fits at 24 cols without overlapping `«`.
    let terms = vec![spaced("t1", "alpha", 0), spaced("t2", "beta", 1)];
    let mut app = build_compact_app(true, true, None, terms.clone(), vec![]);
    app.update_latest = Some("9.9.9".into());
    let backend = draw_to(&mut app, 80, 30);
    let lines = screen_lines(&backend);
    assert!(lines[0].starts_with(" / Search"));
    assert!(lines[0].contains("prefix+g"));
    assert!(!lines[0].contains("^P"));
    assert!(lines[1].starts_with(" spaces"));
    assert!(!lines[1].contains(&format!("v{}", env!("CARGO_PKG_VERSION"))));
    assert!(!lines[1].contains("↑v9.9.9"));
    assert!(app.hit_map.update_badge.is_empty());

    let toggle = app.hit_map.sidebar_toggle;
    let search = app
        .hit_map
        .extra
        .sidebar_search
        .expect("search bar hit present");
    assert_eq!(search.y, 0);
    assert_eq!(search.right(), toggle.x);
    assert_eq!(app.hit_map.new_workspace, Rect::new(22, 1, 1, 1));

    // Left click search bar opens Navigator; left click `«` toggles collapse only.
    press(&mut app, search);
    assert!(app.navigator.is_some());
    app.navigator = None;
    press(&mut app, toggle);
    assert!(app.shell_state.sidebar_collapsed);
    assert!(app.navigator.is_none());

    // 2. Custom `goto`, unbound `goto = ""`, narrow omission, and !mouse_capture.
    let mut custom = build_compact_app(true, true, Some("alt+p"), terms.clone(), vec![]);
    let custom_backend = draw_to(&mut custom, 80, 30);
    assert!(screen_lines(&custom_backend)[0].contains("alt+p"));

    let mut unbound = build_compact_app(true, true, Some(""), terms.clone(), vec![]);
    let unbound_backend = draw_to(&mut unbound, 80, 30);
    let row0 = &screen_lines(&unbound_backend)[0];
    assert!(row0.starts_with(" / Search"));
    assert!(!row0.contains("prefix+g") && !row0.contains("^P"));
    assert!(unbound.hit_map.extra.sidebar_search.is_some());

    let mut narrow = build_compact_app(true, true, None, terms.clone(), vec![]);
    narrow.sidebar_width = 18;
    let narrow_backend = draw_to(&mut narrow, 80, 24);
    assert!(!screen_lines(&narrow_backend)[0].contains("prefix+g"));

    let mut no_mouse = build_compact_app(true, true, None, terms, vec![]);
    no_mouse.shell.mouse_capture = false;
    draw_to(&mut no_mouse, 80, 30);
    assert!(no_mouse.hit_map.extra.sidebar_search.is_none());
    assert!(no_mouse.hit_map.new_workspace.is_empty());

    // 3. Compact without search bar pairs `+ «` cleanly on spaces heading.
    let mut plain = build_compact_app(true, false, None, vec![spaced("t1", "alpha", 0)], vec![]);
    let plain_backend = draw_to(&mut plain, 80, 30);
    let head = screen_lines(&plain_backend)[0].clone();
    assert!(head.contains("spaces") && head.contains("+ «"));
    assert!(plain.hit_map.extra.sidebar_search.is_none());
    assert!(plain.hit_map.new_workspace.right() < plain.hit_map.sidebar_toggle.x);

    // 4. Left-clicking `+` queues new workspace RPC without colliding with `«`.
    let mut rpc_rx = super::floats::operations(&mut plain);
    let plus = plain.hit_map.new_workspace;
    press(&mut plain, plus);
    tokio::task::yield_now().await;
    assert_eq!(plain.pending_actions, 1);
    assert!(rpc_rx.try_recv().is_ok());

    // 5. Clicking search bar while nested worker popup is open dismisses popup & opens Navigator.
    let mut pop_app = row_app(
        vec![
            spaced("t3", "S", 0),
            child("t5", "t3", 1),
            spaced("t9", "U", 2),
        ],
        vec![],
    );
    pop_app.shell.compact_sidebar = true;
    pop_app.shell.sidebar_search_bar = true;
    pop_app.area = (120, 40);
    pop_app.sidebar_width = 24;
    draw_to(&mut pop_app, 120, 40);
    let t5_rect = pop_app
        .hit_map
        .agents
        .iter()
        .find(|(_, id)| id == "t5")
        .unwrap()
        .0;
    press(&mut pop_app, t5_rect);
    assert_eq!(opened(&pop_app), Some("t5"));
    draw_to(&mut pop_app, 120, 40);
    let pop_search = pop_app.hit_map.extra.sidebar_search.unwrap();
    press(&mut pop_app, pop_search);
    assert!(pop_app.popup.is_none());
    assert!(pop_app.navigator.is_some());
}

#[tokio::test]
async fn compact_footer_update_dot_menu_and_divider_drag() {
    // 1. Single-endpoint footer: ` Local` + `menu`, `● ` in accent only when update/restart ready.
    let mut app = build_compact_app(true, true, None, vec![spaced("t1", "alpha", 0)], vec![]);
    let clean = draw_to(&mut app, 80, 30);
    let footer_clean = &screen_lines(&clean)[29];
    assert!(footer_clean.starts_with(" Local") && footer_clean.contains("menu"));
    assert!(!footer_clean.contains('●'));

    app.update_latest = Some("9.9.9".into());
    let badged = draw_to(&mut app, 80, 30);
    let footer_badged = &screen_lines(&badged)[29];
    let dot_x = footer_badged.find('●').expect("update dot shown") as u16;
    assert_eq!(badged.buffer()[(dot_x, 29)].fg, app.shell.palette.accent);
    assert!(footer_badged.contains("● menu"));
    let launcher = app.hit_map.global_launcher;
    assert_eq!(launcher.y, 29);
    assert!(launcher.x <= dot_x && dot_x < launcher.right());

    press(&mut app, launcher);
    assert!(app.global_menu.is_some());
    draw_to(&mut app, 80, 30);
    assert!(
        app.hit_map
            .global_menu_rows
            .iter()
            .all(|(row, _)| row.y < launcher.y)
    );

    // 2. Multi-endpoint footer renders active endpoint label instead of `Local`.
    let mut multi = build_compact_app(
        true,
        true,
        None,
        vec![spaced("t1", "one", 0), spaced("host-a/t2", "two", 1)],
        vec![machine("host-a", "connected")],
    );
    multi.projection.active_endpoint_id =
        crate::chrome::snapshot::ClientEndpointId::Remote("host-a".into());
    let multi_backend = draw_to(&mut multi, 80, 30);
    let multi_footer = &screen_lines(&multi_backend)[29];
    assert!(multi_footer.starts_with(" host-a") && multi_footer.contains("menu"));

    // 3. Divider drag maps inner sections cleanly when search bar is on or off.
    let mut drag_app = build_compact_app(true, true, None, vec![spaced("t1", "alpha", 0)], vec![]);
    draw_to(&mut drag_app, 80, 30);
    let sec_div = drag_app.hit_map.sidebar_section_divider;
    assert!(!sec_div.is_empty());
    drag_app.on_input(
        input::UiEvent::Mouse(input::MouseInput {
            kind: MouseEventKind::Down(MouseButton::Left),
            col: sec_div.x,
            row: sec_div.y,
            mods: Mods::NONE,
            sgr_position: None,
        }),
        120,
    );
    drag_app.on_input(
        input::UiEvent::Mouse(input::MouseInput {
            kind: MouseEventKind::Drag(MouseButton::Left),
            col: sec_div.x,
            row: 8,
            mods: Mods::NONE,
            sgr_position: None,
        }),
        120,
    );
    // Sections span rows 1..=28 (28 rows): dragging to row 8 yields 7 / 28 = 0.25.
    assert!((drag_app.shell_state.sidebar_section_split - 0.25).abs() < 1e-4);

    let mut plain_drag =
        build_compact_app(true, false, None, vec![spaced("t1", "alpha", 0)], vec![]);
    draw_to(&mut plain_drag, 80, 30);
    plain_drag.set_sidebar_section_from_row(10);
    // Without search bar, sections span rows 0..=28 (29 rows): row 10 yields 10 / 29.
    assert!((plain_drag.shell_state.sidebar_section_split - (10.0 / 29.0)).abs() < 1e-4);
}
