//! End-to-end App tests for rail popup click-through, global menu bounds, identity marks, and scroll.
use super::sidebar_rail::{rail_app, rail_term};
use super::worker_fixture::{opened, press};
use super::*;
use crate::app::input::MouseEventKind;
use crate::chrome::navigate::navigation_target;
use crate::chrome::snapshot::ClientEndpointId;
use crate::chrome::workspace::workspace_selection_background;
use crate::config::{SidebarCollapsedModeConfig, SpaceIdentityMarkStyle};
use crate::sidebar::fixture::machine;
use hc_proto::terminal::Terminal;
use hc_vt::Mods;
use ratatui::style::Modifier;

fn mouse_at(app: &mut App, kind: MouseEventKind, col: u16, row: u16, w: u16) {
    app.on_input(
        input::UiEvent::Mouse(input::MouseInput {
            kind,
            col,
            row,
            mods: Mods::NONE,
            sgr_position: None,
        }),
        w,
    );
}

#[tokio::test]
async fn rail_click_through_global_menu_marks_stale_and_scroll() {
    // 1. Floating worker popup click-through across `/`, agent, collapsed space, helper summary, pinned, idle.
    let terms = vec![
        rail_term("t1", "lead", "acme-shop", "working", None, 0),
        rail_term("h1", "bwau-1", "", "blocked", Some("t1"), 1),
        rail_term("h2", "idle-h", "", "idle", Some("t1"), 2),
        rail_term("p1", "pin-a", "pinned-s", "working", None, 3),
        rail_term("f1", "fold-sp", "core-api", "working", None, 4),
        rail_term("i1", "idle-leaf", "ops-kit", "idle", None, 5),
    ];
    let mut pop = rail_app(
        true,
        SidebarCollapsedModeConfig::Rail,
        SpaceIdentityMarkStyle::Letter,
        true,
        terms,
        vec![],
    );
    pop.shell_state.pinned_agents.insert("p1".into());
    pop.shell_state
        .collapsed_agent_spaces
        .insert("space:8:core-api".into());
    draw_to(&mut pop, 32, 28);

    let open_popup = |a: &mut App| {
        let r = a
            .hit_map
            .agents
            .iter()
            .find(|(_, id)| id == "h1")
            .unwrap()
            .0;
        press(a, r);
        assert_eq!(opened(a), Some("h1"));
        draw_to(a, 32, 28);
    };
    open_popup(&mut pop);
    let srch = pop.hit_map.extra.sidebar_search.unwrap();
    press(&mut pop, srch);
    assert!(opened(&pop).is_none() && pop.navigator.is_some());
    pop.navigator = None;

    open_popup(&mut pop);
    let p1_rect = pop
        .hit_map
        .agents
        .iter()
        .find(|(_, id)| id == "p1")
        .unwrap()
        .0;
    press(&mut pop, p1_rect);
    assert!(opened(&pop).is_none() && pop.focused.as_deref() == Some("p1"));
    pop.focused = Some("t1".into());
    draw_to(&mut pop, 32, 28);

    open_popup(&mut pop);
    let sp_rect = pop.hit_map.extra.agent_space_headers[0].0;
    press(&mut pop, sp_rect);
    assert!(
        opened(&pop).is_none()
            && !pop
                .shell_state
                .collapsed_agent_spaces
                .contains("space:8:core-api")
    );

    open_popup(&mut pop);
    let sum_rect = pop.hit_map.extra.agent_helper_summaries[0].0;
    press(&mut pop, sum_rect);
    assert!(opened(&pop).is_none() && pop.shell_state.expanded_agent_helpers.contains("t1"));

    open_popup(&mut pop);
    let pin_h = pop.hit_map.extra.agent_pinned_header.unwrap();
    press(&mut pop, pin_h);
    assert!(opened(&pop).is_none() && pop.shell_state.agent_pinned_group_expanded == Some(false));

    open_popup(&mut pop);
    let idle_h = pop.hit_map.extra.agent_idle_header.unwrap();
    press(&mut pop, idle_h);
    assert!(opened(&pop).is_none() && pop.shell_state.agent_idle_group_expanded == Some(true));

    // 2. Global menu opens from `≡` strictly within viewport at 32x24 and 16x9.
    for (w, h) in [(32, 24), (16, 9)] {
        pop.global_menu = None;
        draw_to(&mut pop, w, h);
        let gl = pop.hit_map.global_launcher;
        press(&mut pop, gl);
        assert!(pop.global_menu.is_some());
        let b = draw_to(&mut pop, w, h);
        let area = b.buffer().area;
        assert!(!pop.hit_map.global_menu_rows.is_empty());
        assert!(pop.hit_map.global_menu_rows.iter().all(|(r, _)| {
            area.intersects(*r) && r.right() <= area.right() && r.bottom() <= area.bottom()
        }));
    }
    pop.global_menu = None;

    // 3. Marks: None==Letter, Color inherits selection bg, blank label falls back to workspace_id, unreachable dims without losing chip.
    let m_terms = vec![
        rail_term("t1", "lead", "acme-shop", "working", None, 0),
        rail_term("t2", "blank", "", "blocked", None, 1),
        rail_term("host-b/t3", "rem", "remote-api", "working", None, 2),
    ];
    let mut none_app = rail_app(
        false,
        SidebarCollapsedModeConfig::Rail,
        SpaceIdentityMarkStyle::None,
        true,
        m_terms.clone(),
        vec![machine("host-b", "unreachable")],
    );
    let mut lett_app = rail_app(
        false,
        SidebarCollapsedModeConfig::Rail,
        SpaceIdentityMarkStyle::Letter,
        true,
        m_terms.clone(),
        vec![machine("host-b", "unreachable")],
    );
    assert_eq!(
        draw_to(&mut none_app, 32, 24).buffer(),
        draw_to(&mut lett_app, 32, 24).buffer()
    );

    lett_app
        .shell_state
        .collapsed_agent_spaces
        .insert("space:0:".into());
    lett_app.navigate_target = navigation_target(
        &lett_app.projection.endpoints,
        &ClientEndpointId::Local,
        "space:9:acme-shop",
    );
    let lbuf = draw_to(&mut lett_app, 32, 24);
    let pal = &lett_app.shell.palette;
    let b_ws = lett_app
        .hit_map
        .workspaces
        .iter()
        .find(|w| w.workspace_id == "space:0:")
        .unwrap()
        .rect;
    let b_hdr = lett_app
        .hit_map
        .extra
        .endpoint_agent_space_headers
        .iter()
        .find(|(_, _, id)| id == "space:0:")
        .unwrap()
        .0;
    assert_eq!(
        lbuf.buffer()[(1, b_ws.y)].symbol(),
        lbuf.buffer()[(1, b_hdr.y)].symbol()
    );
    let a_ws = lett_app.hit_map.workspaces[0].rect;
    assert_eq!(lbuf.buffer()[(1, a_ws.y)].bg, pal.green);
    assert_eq!(
        lbuf.buffer()[(2, a_ws.y)].bg,
        workspace_selection_background(pal)
    );
    let rem_ag = lett_app
        .hit_map
        .endpoint_agents
        .iter()
        .find(|(_, ep, _)| *ep == ClientEndpointId::Remote("host-b".into()))
        .unwrap()
        .0;
    assert_eq!(lbuf.buffer()[(3, rem_ag.y)].fg, pal.overlay0);
    assert!(
        lbuf.buffer()[(3, rem_ag.y)]
            .modifier
            .contains(Modifier::DIM)
    );
    assert_ne!(lbuf.buffer()[(1, rem_ag.y)].bg, pal.panel_bg);

    let mut col_app = rail_app(
        true,
        SidebarCollapsedModeConfig::Rail,
        SpaceIdentityMarkStyle::Color,
        true,
        m_terms,
        vec![],
    );
    col_app.navigate_target = navigation_target(
        &col_app.projection.endpoints,
        &ClientEndpointId::Local,
        "space:9:acme-shop",
    );
    let cbuf = draw_to(&mut col_app, 32, 24);
    let c_ws = col_app.hit_map.workspaces[0].rect;
    assert_eq!(cbuf.buffer()[(1, c_ws.y)].symbol(), "▪");
    assert_eq!(
        cbuf.buffer()[(1, c_ws.y)].bg,
        workspace_selection_background(&col_app.shell.palette)
    );

    // 4. Wheel scroll bounds, zero scrollbar rects, and focus reveal without fold mutation.
    let many: Vec<Terminal> = (0..18)
        .map(|i| {
            rail_term(
                &format!("s{i}"),
                &format!("a{i}"),
                &format!("sp-{i:02}"),
                "working",
                None,
                i as u64,
            )
        })
        .collect();
    let mut scr = rail_app(
        false,
        SidebarCollapsedModeConfig::Rail,
        SpaceIdentityMarkStyle::Letter,
        true,
        many,
        vec![],
    );
    draw_to(&mut scr, 32, 18);
    assert!(scr.hit_map.workspace_scrollbar.is_empty() && scr.hit_map.agent_scrollbar.is_empty());
    let (wb, ab) = (scr.hit_map.workspace_body, scr.hit_map.agent_body);
    mouse_at(&mut scr, MouseEventKind::ScrollDown, wb.x, wb.y, 32);
    mouse_at(&mut scr, MouseEventKind::ScrollDown, ab.x, ab.y, 32);
    draw_to(&mut scr, 32, 18);
    assert!(scr.shell_state.workspace_scroll > 0 && scr.shell_state.agent_scroll > 0);
    scr.shell_state.workspace_scroll = 999;
    scr.shell_state.agent_scroll = 999;
    draw_to(&mut scr, 32, 18);
    assert_eq!(
        scr.shell_state.workspace_scroll,
        scr.hit_map.workspace_max_scroll
    );
    assert_eq!(scr.shell_state.agent_scroll, scr.hit_map.agent_max_scroll);
    scr.shell_state.pinned_agents.insert("s1".into());
    scr.shell_state.agent_pinned_group_expanded = Some(false);
    scr.shell_state.reveal_focused_workspace = true;
    scr.shell_state.reveal_focused_agent = true;
    draw_to(&mut scr, 32, 18);
    assert_eq!(scr.shell_state.agent_pinned_group_expanded, Some(false));
    assert!(scr.shell_state.pinned_agents.contains("s1"));
}
