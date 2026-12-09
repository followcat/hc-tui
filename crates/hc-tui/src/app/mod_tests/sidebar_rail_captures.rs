//! Deterministic offline TestBackend captures (a)-(e) for Phase 5 folded rail mode.
use super::endpoint_nav::pending_attach;
use super::*;
use crate::chrome::snapshot::{ClientEndpointId, ClientShellWorktree};
use crate::chrome::workspace::workspace_selection_background;
use crate::config::AgentPanelSortConfig::Spaces;
use crate::config::{SidebarCollapsedModeConfig, SpaceIdentityMarkStyle};
use crate::sidebar::fixture::{agent, machine};
use hc_proto::terminal::Terminal;
use ratatui::style::Modifier;
use std::path::PathBuf;

fn cap_term(
    addr: &str,
    name: Option<&str>,
    space: &str,
    status: &str,
    parent: Option<&str>,
    ms: u64,
) -> Terminal {
    let mut term = agent(addr, status);
    term.name = name.map(str::to_owned);
    term.parent = parent.map(str::to_owned);
    term.created_ms = ms;
    if !space.is_empty() || parent.is_none() {
        term.labels.insert("herdr.space".into(), space.into());
        term.labels.insert("herdr.tab".into(), "tab".into());
    }
    term
}

fn capture_rail_app(
    compact_sidebar: bool,
    mode: SidebarCollapsedModeConfig,
    marks: SpaceIdentityMarkStyle,
    terms: Vec<Terminal>,
    machines: Vec<hc_proto::machine::MachineView>,
) -> App {
    let mut cfg = crate::config::Config::default();
    cfg.ui.agent_panel_sort = Spaces;
    cfg.ui.agent_panel_space_headers = true;
    cfg.ui.compact_sidebar = compact_sidebar;
    cfg.ui.sidebar_collapsed_mode = mode;
    cfg.ui.space_identity_marks = marks;
    cfg.ui.nest_worker_terminals = true;
    cfg.ui.fold_worker_helpers = true;
    cfg.ui.fold_idle_agents = true;
    cfg.ui.pinned_agents = true;
    cfg.ui.mobile_width_threshold = 4;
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
    app.area = (32, 24);
    app.sidebar_width = 24;
    app.shell_state.sidebar_collapsed = true;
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
    app.focused = Some("t1".into());
    app.refresh_projection();
    app
}

fn attach_worktree(app: &mut App, main_label: &str, linked_label: &str) {
    let ws = &mut app.projection.snapshot.workspaces;
    if let Some(main_ws) = ws.iter_mut().find(|w| w.label == main_label) {
        main_ws.worktree = Some(ClientShellWorktree {
            key: "repo".into(),
            label: "main".into(),
            is_linked_worktree: false,
        });
    }
    if let Some(child_ws) = ws.iter_mut().find(|w| w.label == linked_label) {
        child_ws.worktree = Some(ClientShellWorktree {
            key: "repo".into(),
            label: linked_label.into(),
            is_linked_worktree: true,
        });
    }
    app.projection.endpoints[0].snapshot = Some(Box::new(app.projection.snapshot.clone()));
}

fn single_terms() -> Vec<Terminal> {
    vec![
        cap_term("t1", Some("lead"), "acme-shop", "working", None, 0),
        cap_term("h1", Some("bwau-1"), "", "blocked", Some("t1"), 1),
        cap_term("h2", Some("helper-2"), "", "idle", Some("t1"), 2),
        cap_term("p1", Some("pin-api"), "core-api", "blocked", None, 3),
        cap_term("c1", Some("auth-wt"), "auth-flow", "working", None, 4),
        cap_term("f1", Some("fold-sp"), "docs-site", "working", None, 5),
        cap_term("i1", Some("idle-ops"), "ops-kit", "idle", None, 6),
    ]
}

#[tokio::test]
async fn capture_phase5_rail_modes_a_to_e() {
    // (a) Single-endpoint desktop collapsed to rail with default marks (`"none"` -> letter) and compact_sidebar = false, 32x24.
    let mut a = capture_rail_app(
        false,
        SidebarCollapsedModeConfig::Rail,
        SpaceIdentityMarkStyle::None,
        single_terms(),
        vec![],
    );
    a.update_latest = Some("9.9.9".into());
    a.shell_state.pinned_agents.insert("p1".into());
    a.shell_state
        .collapsed_agent_spaces
        .insert("space:9:docs-site".into());
    attach_worktree(&mut a, "acme-shop", "auth-flow");
    let buf_a = draw_to(&mut a, 32, 24);
    let lines_a = screen_lines(&buf_a);
    println!(
        "=== CAPTURE (a) Rail default compact=false (32x24) ===\n{}\n",
        lines_a.join("\n")
    );
    let pal_a = &a.shell.palette;
    assert_eq!(buf_a.buffer()[(4, 0)].symbol(), "│");
    assert_eq!(buf_a.buffer()[(2, 0)].symbol(), "»");
    assert_eq!(buf_a.buffer()[(2, 1)].symbol(), "/");
    assert_eq!(buf_a.buffer()[(2, 23)].symbol(), "≡");
    assert_eq!(buf_a.buffer()[(2, 23)].fg, pal_a.accent);
    assert!(lines_a.iter().any(|l| l.starts_with(" 2!")));

    // (b) Single-endpoint desktop rail with compact_sidebar = true and space_identity_marks = "color", 32x24.
    let mut b = capture_rail_app(
        true,
        SidebarCollapsedModeConfig::Rail,
        SpaceIdentityMarkStyle::Color,
        single_terms(),
        vec![],
    );
    b.shell_state.sidebar_section_split = 0.40;
    b.shell_state.pinned_agents.insert("p1".into());
    b.shell_state
        .collapsed_agent_spaces
        .insert("space:9:docs-site".into());
    b.navigate_target = crate::chrome::navigate::navigation_target(
        &b.projection.endpoints,
        &ClientEndpointId::Local,
        "space:8:core-api",
    );
    attach_worktree(&mut b, "acme-shop", "auth-flow");
    let buf_b = draw_to(&mut b, 32, 24);
    let lines_b = screen_lines(&buf_b);
    println!(
        "=== CAPTURE (b) Rail color marks compact=true (32x24) ===\n{}\n",
        lines_b.join("\n")
    );
    let core_ws = b
        .hit_map
        .workspaces
        .iter()
        .find(|w| w.workspace_id == "space:8:core-api")
        .unwrap()
        .rect;
    assert_eq!(buf_b.buffer()[(1, core_ws.y)].symbol(), "▪");
    assert_eq!(
        buf_b.buffer()[(1, core_ws.y)].bg,
        workspace_selection_background(&b.shell.palette)
    );

    // (c) Multi-endpoint desktop rail with letter marks (Local + online host-a + unreachable host-b), 32x24.
    let multi_terms = vec![
        cap_term("t1", Some("lead"), "acme-shop", "working", None, 0),
        cap_term("host-a/t2", Some("api-w"), "core-api", "blocked", None, 1),
        cap_term("host-b/t3", Some("ops-w"), "ops-kit", "working", None, 2),
    ];
    let mut c = capture_rail_app(
        false,
        SidebarCollapsedModeConfig::Rail,
        SpaceIdentityMarkStyle::Letter,
        multi_terms,
        vec![
            machine("host-a", "connected"),
            machine("host-b", "unreachable"),
        ],
    );
    let buf_c = draw_to(&mut c, 32, 24);
    let lines_c = screen_lines(&buf_c);
    println!(
        "=== CAPTURE (c) Multi-endpoint rail letter marks (32x24) ===\n{}\n",
        lines_c.join("\n")
    );
    let host_b = ClientEndpointId::Remote("host-b".into());
    let stale_row = c
        .hit_map
        .endpoint_agents
        .iter()
        .find(|(_, ep, _)| *ep == host_b)
        .unwrap()
        .0;
    assert_eq!(
        buf_c.buffer()[(3, stale_row.y)].fg,
        c.shell.palette.overlay0
    );
    assert!(
        buf_c.buffer()[(3, stale_row.y)]
            .modifier
            .contains(Modifier::DIM)
    );

    // (d) `"hidden"` vs `"compact"` collapsed comparison with compact_sidebar = true, 32x24.
    let mut d_hidden = capture_rail_app(
        true,
        SidebarCollapsedModeConfig::Hidden,
        SpaceIdentityMarkStyle::Letter,
        single_terms(),
        vec![],
    );
    let mut d_compact = capture_rail_app(
        true,
        SidebarCollapsedModeConfig::Compact,
        SpaceIdentityMarkStyle::Letter,
        single_terms(),
        vec![],
    );
    let buf_dh = draw_to(&mut d_hidden, 32, 24);
    let buf_dc = draw_to(&mut d_compact, 32, 24);
    println!(
        "=== CAPTURE (d1) Hidden collapsed (32x24) ===\n{}\n\n=== CAPTURE (d2) Compact collapsed (32x24) ===\n{}\n",
        screen_lines(&buf_dh).join("\n"),
        screen_lines(&buf_dc).join("\n")
    );
    assert!(d_hidden.hit_map.sidebar_toggle.is_empty());
    assert_eq!(
        d_compact.hit_map.sidebar_toggle,
        ratatui::layout::Rect::new(1, 23, 1, 1)
    );
    assert_ne!(buf_dh.buffer()[(3, 0)].symbol(), "│");
    assert_eq!(buf_dc.buffer()[(3, 0)].symbol(), "│");

    // (e) Narrow clamped rail at 16x9 with mobile_width_threshold = 4.
    let mut e = capture_rail_app(
        false,
        SidebarCollapsedModeConfig::Rail,
        SpaceIdentityMarkStyle::Letter,
        single_terms(),
        vec![],
    );
    e.area = (16, 9);
    let buf_e = draw_to(&mut e, 16, 9);
    let lines_e = screen_lines(&buf_e);
    println!(
        "=== CAPTURE (e) Narrow clamped rail (16x9) ===\n{}\n",
        lines_e.join("\n")
    );
    assert_eq!(buf_e.buffer()[(4, 0)].symbol(), "│");
    assert_eq!(buf_e.buffer()[(2, 0)].symbol(), "»");
    assert_eq!(buf_e.buffer()[(2, 8)].symbol(), "≡");
}
