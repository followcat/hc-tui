use std::collections::HashSet;

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

use crate::config::SidebarCollapsedModeConfig;

use super::agent_folds::AgentFolds;
use super::render::{ShellHitMap, UpdateBadge};
use super::sidebar_rail::render_rail;
use super::sidebar_rail_tests::{ep, render_single, rich_snapshot, test_config, with_render_state};
use super::snapshot::{ClientEndpointId, ClientEndpointStatus};

#[test]
fn boundary_widths_and_heights_preserve_toggle_and_update_badge_fallback() {
    let snap = rich_snapshot();
    let cfg = test_config(SidebarCollapsedModeConfig::Rail);
    let accent = cfg.palette.accent;
    let ep_c = HashSet::new();

    for width in 1u16..=5 {
        for height in 1u16..=10 {
            let area = Rect::new(0, 0, width, height);
            let mut buffer = Buffer::empty(area);
            let mut hits = ShellHitMap::default();
            let mut ws_s = 0;
            with_render_state(
                &[],
                &ep_c,
                AgentFolds::empty(),
                &mut ws_s,
                UpdateBadge::Update("1.2.3"),
                |mut s| {
                    render_rail(&mut buffer, area, &snap, &cfg, &mut s, &mut hits);
                },
            );
            for y in 0..height {
                assert_eq!(buffer[(width - 1, y)].symbol(), "│");
            }
            if width >= 2 {
                assert_eq!(hits.sidebar_toggle, Rect::new(0, 0, width - 1, 1));
                let cx = ((width - 1).min(4)) / 2;
                assert_eq!(buffer[(cx, 0)].symbol(), "»");
                if height < 3 {
                    assert_eq!(buffer[(cx, 0)].fg, accent);
                } else {
                    assert_eq!(buffer[(cx, 0)].fg, cfg.palette.overlay0);
                    assert_eq!(buffer[(cx, height - 1)].symbol(), "≡");
                    assert_eq!(buffer[(cx, height - 1)].fg, accent);
                }
            } else {
                assert_eq!(hits.sidebar_toggle, Rect::default());
            }
        }
    }
}

#[test]
fn multi_endpoint_labels_clip_before_col3_status_and_mouse_capture_off_hides_hits() {
    let snap = rich_snapshot();
    let cfg = test_config(SidebarCollapsedModeConfig::Rail);
    let mut endpoints = vec![ep(
        ClientEndpointId::Local,
        "local",
        ClientEndpointStatus::Online,
        None,
    )];
    let mut collapsed_eps: HashSet<ClientEndpointId> = (1..=101)
        .map(|i| {
            let id = ClientEndpointId::Remote(format!("host-{i}"));
            let st = if i == 100 {
                ClientEndpointStatus::Reconnecting
            } else {
                ClientEndpointStatus::Online
            };
            endpoints.push(ep(id.clone(), &format!("host-{i}"), st, None));
            id
        })
        .collect();
    collapsed_eps.insert(ClientEndpointId::Local);

    let area = Rect::new(0, 0, 5, 110);
    let mut buffer = Buffer::empty(area);
    let mut hits = ShellHitMap::default();
    let mut ws_s = 92;
    with_render_state(
        &endpoints,
        &collapsed_eps,
        AgentFolds::empty(),
        &mut ws_s,
        UpdateBadge::None,
        |mut s| {
            render_rail(&mut buffer, area, &snap, &cfg, &mut s, &mut hits);
        },
    );
    let hit_100 = hits
        .machines
        .iter()
        .find(|m| m.endpoint_id == ClientEndpointId::Remote("host-100".into()))
        .expect("100th remote machine visible after scroll");
    assert!(!hit_100.status_badge.is_empty());
    assert_eq!(hit_100.status_badge.x, 3);
    assert_eq!(hit_100.collapse_toggle, Rect::new(0, hit_100.rect.y, 1, 1));
    assert_ne!(buffer[(3, hit_100.rect.y)].symbol(), "1");
    assert_eq!(buffer[(1, hit_100.rect.y)].symbol(), "1");
    assert_eq!(buffer[(2, hit_100.rect.y)].symbol(), "0");

    let mut no_mouse = cfg;
    no_mouse.mouse_capture = false;
    let (_, hits_off, _) = render_single(32, 24, &no_mouse, &snap, UpdateBadge::None);
    assert_eq!(hits_off.sidebar_toggle, Rect::new(0, 0, 4, 1));
    assert!(hits_off.global_launcher.is_empty());
    assert!(hits_off.extra.sidebar_search.is_none());
    assert!(hits_off.new_workspace.is_empty());
    assert!(hits_off.workspace_body.is_empty());
    assert!(hits_off.agent_body.is_empty());
    assert!(hits_off.workspaces.is_empty());
    assert!(hits_off.agents.is_empty());
    assert!(hits_off.extra.agent_space_headers.is_empty());
    assert!(hits_off.extra.agent_pinned_header.is_none());
    assert!(hits_off.extra.agent_idle_header.is_none());
    assert!(hits_off.extra.agent_helper_summaries.is_empty());
}
