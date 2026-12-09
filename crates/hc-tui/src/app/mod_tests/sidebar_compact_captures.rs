//! Offline `TestBackend` frame-buffer captures `(a)`–`(e)` verifying compact
//! sidebar layouts across baseline, search bar on/off, narrow, and multi-endpoint.
use super::endpoint_nav::pending_attach;
use super::*;
use crate::config::AgentPanelSortConfig::Spaces;
use crate::sidebar::fixture::{agent, machine};
use hc_proto::terminal::Terminal as ProtoTerminal;
use std::path::PathBuf;
use std::time::Duration;

fn sample_agent(
    address: &str,
    name: Option<&str>,
    space: &str,
    tab: &str,
    status: &str,
    parent: Option<&str>,
    created_ms: u64,
) -> ProtoTerminal {
    let mut term = agent(address, status);
    term.name = name.map(str::to_owned);
    term.parent = parent.map(str::to_owned);
    term.created_ms = created_ms;
    if parent.is_none() {
        term.labels.insert("herdr.space".into(), space.into());
        term.labels.insert("herdr.tab".into(), tab.into());
    }
    term
}

fn capture_app(
    compact_sidebar: bool,
    sidebar_search_bar: bool,
    sidebar_width: u16,
    terms: Vec<ProtoTerminal>,
    machines: Vec<hc_proto::machine::MachineView>,
) -> App {
    let mut cfg = crate::config::Config::default();
    cfg.ui.agent_panel_sort = Spaces;
    cfg.ui.agent_panel_space_headers = true;
    cfg.ui.nest_worker_terminals = true;
    cfg.ui.fold_worker_helpers = true;
    cfg.ui.compact_sidebar = compact_sidebar;
    cfg.ui.sidebar_search_bar = sidebar_search_bar;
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
    app.sidebar_width = sidebar_width;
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

fn render_slice(app: &mut App, w: u16, h: u16, cols: usize, now: Instant) -> Vec<String> {
    app.area = (w, h);
    let backend = TestBackend::new(w, h);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal.draw(|frame| draw::draw(app, frame, now)).unwrap();
    screen_lines(terminal.backend())
        .into_iter()
        .map(|line| {
            line.chars()
                .take(cols)
                .collect::<String>()
                .trim_end()
                .to_string()
        })
        .collect()
}

fn stamp_transition(app: &mut App) -> Instant {
    let now = Instant::now();
    app.sync_agent_status_clock(now);
    let mut updated: Vec<_> = app.view.inventory.terminals().values().cloned().collect();
    if let Some(first) = updated.first_mut() {
        first.records.clear();
        first.status = agent(&first.address, "blocked").status;
    }
    app.view.inventory_mut().replace(2, updated);
    app.refresh_projection();
    app.focused = Some("t1".into());
    Instant::now()
}

#[tokio::test]
async fn capture_phase3_compact_sidebar_modes_a_to_e() {
    let base_terms = vec![
        sample_agent("t1", Some("lead"), "acme-shop", "build", "working", None, 0),
        sample_agent(
            "t2",
            Some("helper-a"),
            "acme-shop",
            "",
            "idle",
            Some("t1"),
            1,
        ),
        sample_agent(
            "t3",
            Some("helper-b"),
            "acme-shop",
            "",
            "blocked",
            Some("t1"),
            2,
        ),
        sample_agent("t4", None, "api-server", "tab", "idle", None, 3),
    ];
    let t0 = Instant::now();

    // (a) Baseline desktop (compact_sidebar = false, sidebar_search_bar = false), 24x30.
    let mut a = capture_app(false, false, 24, base_terms.clone(), vec![]);
    let cap_a = render_slice(&mut a, 80, 30, 24, t0);
    println!(
        "=== CAPTURE (a) Baseline (24x30) ===\n{}\n",
        cap_a.join("\n")
    );
    assert!(cap_a[0].contains("spaces") && cap_a[0].contains("v"));
    assert!(!cap_a[0].contains("/ Search"));

    // (b) Compact + sidebar_search_bar = true, 24x30.
    let mut b = capture_app(true, true, 24, base_terms.clone(), vec![]);
    b.update_latest = Some("9.9.9".into());
    let stamped_b = stamp_transition(&mut b);
    let cap_b = render_slice(&mut b, 80, 30, 24, stamped_b + Duration::from_secs(300));
    println!(
        "=== CAPTURE (b) Compact + search bar (24x30) ===\n{}\n",
        cap_b.join("\n")
    );
    assert!(cap_b[0].starts_with(" / Search") && cap_b[0].contains("prefix+g"));
    assert!(cap_b[1].starts_with(" spaces") && cap_b[1].contains('+'));
    assert!(cap_b[29].starts_with(" Local") && cap_b[29].contains("● menu"));
    assert!(cap_b.join("\n").contains("agents 4"));
    assert!(cap_b.join("\n").contains("5m"));

    // (c) Compact + sidebar_search_bar = false, 24x30.
    let mut c = capture_app(true, false, 24, base_terms.clone(), vec![]);
    let cap_c = render_slice(&mut c, 80, 30, 24, t0);
    println!(
        "=== CAPTURE (c) Compact plain header (24x30) ===\n{}\n",
        cap_c.join("\n")
    );
    assert!(!cap_c[0].contains("/ Search"));
    assert!(cap_c[0].contains("spaces") && cap_c[0].contains("+ «"));
    assert!(cap_c[29].starts_with(" Local") && cap_c[29].contains("menu"));

    // (d) Narrow Compact (compact_sidebar = true, sidebar_search_bar = true), 18x24.
    let narrow_terms = vec![
        sample_agent(
            "t1",
            Some("lead"),
            "very-long-workspace-name",
            "build",
            "working",
            None,
            0,
        ),
        sample_agent("t2", None, "api-server", "tab", "blocked", None, 1),
    ];
    let mut d = capture_app(true, true, 18, narrow_terms, vec![]);
    let cap_d = render_slice(&mut d, 80, 24, 18, t0);
    println!(
        "=== CAPTURE (d) Narrow compact (18x24) ===\n{}\n",
        cap_d.join("\n")
    );
    assert!(cap_d[0].starts_with(" / Search") && !cap_d[0].contains("prefix+g"));
    assert!(cap_d.join("\n").contains('…'));
    assert!(cap_d[23].starts_with(" Local") && cap_d[23].contains("menu"));

    // (e) Multi-endpoint Compact (26x30).
    let multi_terms = vec![
        sample_agent("t1", None, "acme-shop", "tab", "working", None, 0),
        sample_agent("host-a/t2", None, "remote-api", "tab", "blocked", None, 1),
        sample_agent("host-b/t3", None, "staging-box", "tab", "idle", None, 2),
    ];
    let mut e = capture_app(
        true,
        true,
        26,
        multi_terms,
        vec![
            machine("host-a", "connected"),
            machine("host-b", "unreachable"),
        ],
    );
    let cap_e = render_slice(&mut e, 80, 30, 26, t0);
    println!(
        "=== CAPTURE (e) Multi-endpoint compact (26x30) ===\n{}\n",
        cap_e.join("\n")
    );
    assert!(cap_e[1].contains("machines") && cap_e[1].contains('+'));
    let body_e = cap_e.join("\n");
    assert!(body_e.contains("Local") && body_e.contains("host-a") && body_e.contains("host-b"));
    assert!(body_e.contains("agents 3") && body_e.contains("1 blocked"));
}
