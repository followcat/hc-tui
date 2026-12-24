//! End-to-end integration tests for built-in pinned agents.
use super::endpoint_nav::{app_multi, pending_attach};
use super::worker_fixture::{opened, press};
use super::*;
use crate::app::input::{MouseButton, MouseEventKind};
use crate::chrome::snapshot::ClientEndpointId;
use crate::config::AgentPanelSortConfig::Spaces;
use crate::input::KeybindAction as A;
use crate::sidebar::fixture::{agent, machine};
use crate::test_support::TestDir;
use hc_proto::machine::MachineView;
use hc_proto::terminal::Terminal;
use std::path::PathBuf;

fn tabbed(address: &str, name: &str, space: &str, status: &str, created_ms: u64) -> Terminal {
    let mut term = agent(address, status);
    term.name = Some(name.into());
    term.created_ms = created_ms;
    term.labels.insert("herdr.space".into(), space.into());
    term.labels.insert("herdr.tab".into(), "tab".into());
    term
}

fn worker_with(address: &str, name: &str, parent: &str, status: &str, created_ms: u64) -> Terminal {
    let mut term = agent(address, status);
    term.name = Some(name.into());
    term.parent = Some(parent.into());
    term.created_ms = created_ms;
    term
}

fn build_pin_app(
    fold_idle: bool,
    prefs_file: PathBuf,
    terms: Vec<Terminal>,
    machines: Vec<MachineView>,
) -> App {
    let mut cfg = crate::config::Config::default();
    cfg.ui.agent_panel_sort = Spaces;
    cfg.ui.fold_idle_agents = fold_idle;
    let live = cfg.live_keybinds();
    let mut shell = crate::chrome::ClientShellConfig::from_config(&cfg, None, None, PathBuf::new());
    shell.preferences = crate::preferences::load(&prefs_file).unwrap_or_default();
    shell.preferences_path = Some(prefs_file);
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
    app.area = (120, 40);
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
    app.refresh_projection();
    app
}

fn right_click(app: &mut App, rect: ratatui::layout::Rect) {
    app.on_input(
        input::UiEvent::Mouse(input::MouseInput {
            kind: MouseEventKind::Down(MouseButton::Right),
            col: rect.x,
            row: rect.y,
            mods: hc_vt::Mods::NONE,
            sgr_position: None,
        }),
        120,
    );
}

#[tokio::test]
async fn header_click_menu_and_persistence_round_trip() {
    let dir = TestDir::new("hc-tui-p2-persist");
    let prefs_file = dir.join("prefs.json");
    let terms = vec![
        tabbed("t1", "lead", "shop", "working", 0),
        worker_with("t2", "helper-done", "t1", "done", 1),
        worker_with("t3", "helper-blk", "t1", "blocked", 2),
        tabbed("t4", "solo", "ops", "working", 3),
    ];
    let mut app = build_pin_app(false, prefs_file.clone(), terms.clone(), vec![]);
    app.focused = Some("t4".into());
    app.refresh_projection();
    draw_to(&mut app, 120, 40);

    // Right-click nested worker `t2` -> `"Pin agent"` normalizes target to root `t1`.
    // Wait: first expand `t1` helpers so `t2` is rendered and clickable!
    let summary_rect = app.hit_map.extra.agent_helper_summaries[0].0;
    press(&mut app, summary_rect);
    draw_to(&mut app, 120, 40);
    let t2_rect = app
        .hit_map
        .agents
        .iter()
        .find(|(_, id)| id == "t2")
        .unwrap()
        .0;
    right_click(&mut app, t2_rect);
    let items = app.menu.as_ref().unwrap().items();
    let pin_idx = items.iter().position(|i| i.label == "Pin agent").unwrap();
    app.menu.as_mut().unwrap().highlighted = pin_idx;
    app.on_input(
        input::UiEvent::Key(term_key(
            hc_vt::Key::Enter,
            hc_vt::Mods::NONE,
            hc_vt::Action::Press,
        )),
        120,
    );
    assert!(app.shell_state.pinned_agents.contains("t1"));
    assert!(!app.shell_state.pinned_agents.contains("t2"));
    assert_eq!(app.shell_state.agent_pinned_group_expanded, None);

    // Default state renders `▾ pinned 3` expanded; clicking header collapses without focusing `t1`.
    draw_to(&mut app, 120, 40);
    let header_rect = app.hit_map.extra.agent_pinned_header.unwrap();
    press(&mut app, header_rect);
    assert_eq!(app.shell_state.agent_pinned_group_expanded, Some(false));
    assert_eq!(app.focused.as_deref(), Some("t4"));
    let backend = draw_to(&mut app, 120, 40);
    assert!(screen_lines(&backend).join("\n").contains("▸ pinned 3"));

    // Reload from disk preserves pinned agents and collapsed toggle; click expands back.
    let mut reloaded = build_pin_app(false, prefs_file.clone(), terms, vec![]);
    assert!(reloaded.shell_state.pinned_agents.contains("t1"));
    assert_eq!(
        reloaded.shell_state.agent_pinned_group_expanded,
        Some(false)
    );
    draw_to(&mut reloaded, 120, 40);
    let header_rect = reloaded.hit_map.extra.agent_pinned_header.unwrap();
    press(&mut reloaded, header_rect);
    assert_eq!(reloaded.shell_state.agent_pinned_group_expanded, Some(true));

    // Global command menu lists `"unpin agent"` / `"pin agent"` and `"toggle pinned agents"` before `"detach"`.
    reloaded.focused = Some("t2".into());
    reloaded.refresh_projection();
    assert_eq!(
        reloaded
            .global_menu_items()
            .iter()
            .map(|i| i.label)
            .collect::<Vec<_>>(),
        [
            "settings",
            "keybinds",
            "reload config",
            "unpin agent",
            "toggle pinned agents",
            "detach",
        ]
    );
    reloaded.activate_global_menu_item(3);
    assert!(!reloaded.shell_state.pinned_agents.contains("t1"));
    assert_eq!(
        reloaded
            .global_menu_items()
            .iter()
            .map(|i| i.label)
            .collect::<Vec<_>>()[3],
        "pin agent"
    );

    // View filter turns menu pin action off and treats key actions as no-ops.
    reloaded.shell_state.pinned_agents.insert("t1".into());
    reloaded.projection.snapshot.agent_view_label = Some("blocked".into());
    draw_to(&mut reloaded, 120, 40);
    assert!(reloaded.hit_map.extra.agent_pinned_header.is_none());
    let blk_rect = reloaded.hit_map.agents[0].0;
    right_click(&mut reloaded, blk_rect);
    assert!(
        !reloaded
            .menu
            .as_ref()
            .unwrap()
            .items()
            .iter()
            .any(|i| i.label == "Pin agent" || i.label == "Unpin agent")
    );
}

#[tokio::test]
async fn multi_endpoint_right_click_worker_popup_pin_and_reveal_without_draw_mutation() {
    let dir = TestDir::new("hc-tui-p2-multi");
    let prefs_file = dir.join("prefs.json");
    let mut app = app_multi(
        vec![
            tabbed("t1", "loc-idle", "shop", "idle", 0),
            worker_with("t2", "loc-done", "t1", "done", 1),
            worker_with("t3", "loc-blk", "t1", "blocked", 2),
            tabbed("host-a/t3", "rem-lead", "shop", "working", 0),
            worker_with("host-a/t4", "rem-done", "host-a/t3", "done", 1),
        ],
        vec![machine("host-a", "connected")],
    );
    pending_attach(&mut app);
    app.shell.agent_panel_sort = Spaces;
    app.shell.fold_idle_agents = true;
    app.shell.preferences_path = Some(prefs_file);
    app.focused = Some("t1".into());
    app.refresh_projection();
    draw_to(&mut app, 120, 40);

    // Right-click remote agent row via `endpoint_agents` hit map -> pins in `remote_pinned_agents`.
    let rem_ep = ClientEndpointId::Remote("host-a".into());
    let rem_rect = app
        .hit_map
        .endpoint_agents
        .iter()
        .find(|(_, ep, id)| *ep == rem_ep && id == "host-a/t3")
        .unwrap()
        .0;
    right_click(&mut app, rem_rect);
    let pin_idx = app
        .menu
        .as_ref()
        .unwrap()
        .items()
        .iter()
        .position(|i| i.label == "Pin agent")
        .unwrap();
    app.menu.as_mut().unwrap().highlighted = pin_idx;
    app.on_input(
        input::UiEvent::Key(term_key(
            hc_vt::Key::Enter,
            hc_vt::Mods::NONE,
            hc_vt::Action::Press,
        )),
        120,
    );
    assert!(app.shell_state.pinned_agents.is_empty());
    assert!(app.shell_state.remote_pinned_agents[&rem_ep].contains("host-a/t3"));

    // Worker popup pin toggles enclosing remote root and preserves collapsed state checks.
    app.on_action(A::TogglePinAgent, 120);
    assert!(app.shell_state.pinned_agents.contains("t1"));
    app.open_worker_popup("host-a/t4".into());
    assert_eq!(opened(&app), Some("host-a/t4"));
    app.on_action(A::TogglePinAgent, 120); // unpins host-a/t3 via child popup
    assert!(!app.shell_state.remote_pinned_agents[&rem_ep].contains("host-a/t3"));
    app.close_worker_popup();

    // Collapsed original workspace `shop` + collapsed `pinned` + pure draw with focused pinned `t2`:
    // draw never mutates prefs; explicit reveal expands `pinned` and `t1` helpers, NOT `idle` or `shop`!
    let shop_ws = app
        .projection
        .snapshot
        .agents
        .iter()
        .find(|a| a.pane_id == "t1")
        .unwrap()
        .workspace_id
        .clone();
    app.shell_state
        .collapsed_agent_spaces
        .insert(shop_ws.clone());
    app.shell_state.agent_pinned_group_expanded = Some(false);
    app.shell_state.agent_idle_group_expanded = None;
    app.focused = Some("t1".into());
    app.refresh_projection();
    draw_to(&mut app, 120, 40);
    assert_eq!(app.shell_state.agent_pinned_group_expanded, Some(false));
    assert_eq!(app.shell_state.agent_idle_group_expanded, None);
    assert!(app.shell_state.collapsed_agent_spaces.contains(&shop_ws));

    // Reveal peeking Blocked child `t3` first: opens `pinned`, leaves `t2` folded and `shop`/`idle` collapsed.
    app.unfold_agent_space_of(&ClientEndpointId::Local, "t3");
    assert_eq!(app.shell_state.agent_pinned_group_expanded, Some(true));
    assert_eq!(app.shell_state.agent_idle_group_expanded, None);
    assert!(app.shell_state.collapsed_agent_spaces.contains(&shop_ws));
    assert!(!app.shell_state.expanded_agent_helpers.contains("t1"));

    // Reveal hidden non-Blocked child `t2`: opens `t1` helpers while still leaving `idle` and `shop` untouched.
    app.unfold_agent_space_of(&ClientEndpointId::Local, "t2");
    assert!(app.shell_state.expanded_agent_helpers.contains("t1"));
    assert_eq!(app.shell_state.agent_idle_group_expanded, None);
    assert!(app.shell_state.collapsed_agent_spaces.contains(&shop_ws));
}

#[path = "sidebar_pinned_agent_captures.rs"]
mod captures;
