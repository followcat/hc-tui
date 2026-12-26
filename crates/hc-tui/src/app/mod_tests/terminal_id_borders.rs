//! Rendering tests for `[ui] show_terminal_id` on multi-pane top-left borders,
//! mouse badge width clearance, zoomed/mobile/hidden-tab-bar layouts, partially
//! missing inventory, duplicate remote IDs, and borderless/always-border modes.

use ratatui::{buffer::Buffer, layout::Rect, widgets::Borders};

use super::*;
use crate::chrome::mouse_badge::MouseBadgeState;
use crate::chrome::palette::Palette;
use crate::chrome::panes::PaneInfo;
use crate::chrome::panes_draw::{render_pane_borders, render_pane_mouse_badges};
use crate::chrome::terminal_id::PaneBorderTitle;
use crate::config::PaneBordersConfig;
use crate::structure::{TabLayout, Tree};

fn labeled_term(address: &str, space: &str, tab: &str) -> hc_proto::terminal::Terminal {
    let mut t = crate::sidebar::fixture::term(address);
    t.pid = Some(1);
    t.labels.insert("herdr.space".into(), space.into());
    t.labels.insert("herdr.tab".into(), tab.into());
    t
}

fn buffer_row(buf: &Buffer, y: u16, width: u16) -> String {
    let mut out = String::new();
    let mut x = 0u16;
    while x < width {
        let sym = buf[(x, y)].symbol();
        out.push_str(sym);
        let step = unicode_width::UnicodeWidthStr::width(sym).max(1) as u16;
        x = x.saturating_add(step);
    }
    out
}

#[tokio::test]
async fn multi_pane_borders_show_bare_id_manual_osc_and_agent_labels_with_clean_tab() {
    let t1 = labeled_term("t1", "acme-shop", "work");

    let mut t2 = labeled_term("t2", "acme-shop", "work");
    t2.labels.insert("herdr.title".into(), "api".into());

    let mut t3p = crate::sidebar::fixture::agent("t3p", "working");
    t3p.labels.insert("herdr.space".into(), "acme-shop".into());
    t3p.labels.insert("herdr.tab".into(), "work".into());
    t3p.status = Some(hc_proto::terminal::Status {
        state: "working".into(),
        app: "claude".into(),
        title: "fix login".into(),
        ..Default::default()
    });

    let mut t4 = crate::sidebar::fixture::agent("t4", "idle");
    t4.labels.insert("herdr.space".into(), "acme-shop".into());
    t4.labels.insert("herdr.tab".into(), "work".into());
    t4.status = Some(hc_proto::terminal::Status {
        state: "idle".into(),
        app: "claude".into(),
        ..Default::default()
    });

    let mut app = app_with_terms(vec![t1, t2, t3p, t4]);
    app.focused = Some("t1".into());
    app.refresh_projection();
    app.shell.show_terminal_id = true;
    app.shell.show_agent_labels_on_pane_borders = true;

    let lines = screen_lines(&draw_to(&mut app, 140, 30));
    let tab_row = &lines[0];
    assert!(tab_row.contains("work"), "{tab_row:?}");
    assert!(
        !tab_row.contains("·(t"),
        "multi-pane tab must stay clean: {tab_row:?}"
    );

    let body = lines[1..].join("\n");
    assert!(body.contains(" t1 "), "bare id missing: {body}");
    assert!(
        body.contains(" api·(t2) "),
        "manual herdr.title missing: {body}"
    );
    assert!(
        body.contains(" fix login·(t3p) "),
        "OSC 7501 status.title missing: {body}"
    );
    assert!(
        body.contains(" claude·(t4) "),
        "agent border label missing: {body}"
    );

    // Turning show_terminal_id back off restores baseline border labels.
    app.shell.show_terminal_id = false;
    let off_body = screen_lines(&draw_to(&mut app, 140, 30))[1..].join("\n");
    assert!(!off_body.contains("·(t"), "{off_body}");
    assert!(off_body.contains(" api "), "{off_body}");
    assert!(off_body.contains(" fix login "), "{off_body}");
    assert!(off_body.contains(" claude "), "{off_body}");
}

#[test]
fn narrow_border_truncation_widths_zero_to_four_and_mouse_badge_clearance() {
    let palette = Palette::catppuccin();

    // Widths 0..=4 draw no border title.
    for width in 0..=4u16 {
        let area = Rect::new(0, 0, width.max(1), 3);
        let mut buf = Buffer::empty(area);
        let info = PaneInfo {
            id: "t3p".into(),
            rect: Rect::new(0, 0, width, 3),
            borders: Borders::ALL,
            is_focused: true,
        };
        let titles = vec![PaneBorderTitle {
            label: Some("fix login".into()),
            terminal_id: Some("t3p".into()),
        }];
        render_pane_borders(
            &mut buf,
            PaneBordersConfig::Always,
            true,
            &[info],
            &[],
            &titles,
            &palette,
        );
        let row = buffer_row(&buf, 0, area.width);
        assert!(
            !row.contains("t3p") && !row.contains('f'),
            "width={width} must omit title: {row:?}"
        );
    }

    // Exact ASCII & CJK thresholds on rendered top border.
    for (width, label, expected) in [
        (11u16, "fix login", " t3p "),
        (12, "fix login", " f…·(t3p) "),
        (12, "模块组织", " t3p "),
        (13, "模块组织", " 模…·(t3p) "),
    ] {
        let area = Rect::new(0, 0, width, 3);
        let mut buf = Buffer::empty(area);
        let info = PaneInfo {
            id: "t3p".into(),
            rect: area,
            borders: Borders::ALL,
            is_focused: true,
        };
        let titles = vec![PaneBorderTitle {
            label: Some(label.into()),
            terminal_id: Some("t3p".into()),
        }];
        render_pane_borders(
            &mut buf,
            PaneBordersConfig::Always,
            true,
            &[info],
            &[],
            &titles,
            &palette,
        );
        let row = buffer_row(&buf, 0, width);
        assert!(
            row.contains(expected),
            "width={width}, label={label}: expected {expected:?} in {row:?}"
        );
    }

    // Mouse badge clearance: formatted " fix login·(t3p) " is 17 cols;
    // at width 24, span_width = 22, reserved_title = 18, available = 4 (too tight
    // for a 7-col " MOUSE " badge), so the badge MUST NOT overwrite "·(t3p)".
    // At width 30, span_width = 28, reserved_title = 18, available = 10, so BOTH
    // " fix login·(t3p) " and the badge appear without colliding.
    for (width, expect_badge) in [(24u16, false), (30, true)] {
        let area = Rect::new(0, 0, width, 3);
        let mut buf = Buffer::empty(area);
        let info = PaneInfo {
            id: "t3p".into(),
            rect: area,
            borders: Borders::ALL,
            is_focused: true,
        };
        let titles = vec![PaneBorderTitle {
            label: Some("fix login".into()),
            terminal_id: Some("t3p".into()),
        }];
        render_pane_borders(
            &mut buf,
            PaneBordersConfig::Always,
            true,
            std::slice::from_ref(&info),
            &[],
            &titles,
            &palette,
        );
        let hits = render_pane_mouse_badges(
            &mut buf,
            std::slice::from_ref(&info),
            &titles,
            &|_| Some(MouseBadgeState::App),
            &palette,
        );
        let row = buffer_row(&buf, 0, width);
        assert!(
            row.contains(" fix login·(t3p) "),
            "width={width}: mouse badge overwrote border title: {row:?}"
        );
        assert_eq!(
            !hits.is_empty(),
            expect_badge,
            "width={width}: badge presence mismatch in {row:?}"
        );
    }
}

#[tokio::test]
async fn zoomed_mobile_and_hidden_tab_bar_multi_pane_tabs_render_border_ids() {
    let mut t1 = labeled_term("t1", "acme-shop", "work");
    t1.labels.insert("herdr.title".into(), "left".into());
    let mut t3p = labeled_term("t3p", "acme-shop", "work");
    t3p.labels.insert("herdr.title".into(), "right".into());

    let mut app = app_with_terms(vec![t1, t3p]);
    app.focused = Some("t3p".into());
    app.refresh_projection();
    app.shell.show_terminal_id = true;

    // 1. Zoomed multi-pane tab: tab bar shows "work Z" (no ID), border shows "right·(t3p)".
    let tab_id = app.projection.snapshot.focused_tab_id.clone().unwrap();
    app.projection.snapshot.tabs[0].zoomed = true;
    app.projection.layouts.get_mut(&tab_id).unwrap().zoomed = Some("t3p".into());
    let zoomed_lines = screen_lines(&draw_to(&mut app, 100, 24));
    assert!(zoomed_lines[0].contains("work Z"), "{:?}", zoomed_lines[0]);
    assert!(
        !zoomed_lines[0].contains("·(t3p)"),
        "zoomed multi-pane tab bar must not add ID: {:?}",
        zoomed_lines[0]
    );
    assert!(
        zoomed_lines[1..].join("\n").contains(" right·(t3p) "),
        "{}",
        zoomed_lines[1..].join("\n")
    );

    // Clear zoom for mobile & hidden-tab-bar multi-pane checks.
    app.projection.snapshot.tabs[0].zoomed = false;
    app.projection.layouts.get_mut(&tab_id).unwrap().zoomed = None;

    // 2. Hidden tab bar on single-tab workspace: multi-pane borders still show IDs.
    app.shell.hide_tab_bar_when_single_tab = true;
    let hidden_body = screen_lines(&draw_to(&mut app, 100, 24)).join("\n");
    assert!(hidden_body.contains(" left·(t1) "), "{hidden_body}");
    assert!(hidden_body.contains(" right·(t3p) "), "{hidden_body}");

    // 3. Mobile layout (cols <= mobile_width_threshold = 64): multi-pane borders still show IDs.
    app.shell.hide_tab_bar_when_single_tab = false;
    let mobile_body = screen_lines(&draw_to(&mut app, 56, 20)).join("\n");
    assert!(mobile_body.contains(" left·(t1) "), "{mobile_body}");
    assert!(mobile_body.contains(" right·(t3p) "), "{mobile_body}");
}

#[tokio::test]
async fn partially_missing_inventory_is_consistent_between_tab_bar_and_borders() {
    let mut app = app_with_tabs(&[("t1", "acme-shop", "work")]);
    app.focused = Some("t1".into());
    app.refresh_projection();
    app.shell.show_terminal_id = true;

    // Simulate a layout tree holding two terminals while only `t1` is in snapshot.panes.
    let tab_id = app.projection.snapshot.focused_tab_id.clone().unwrap();
    app.projection.layouts.insert(
        tab_id,
        TabLayout {
            root: Some(Tree::split(Tree::pane("t1"), Tree::pane("t2"), false, 0.5)),
            focused: Some("t1".into()),
            ..Default::default()
        },
    );

    let lines = screen_lines(&draw_to(&mut app, 100, 24));
    assert!(lines[0].contains("work"), "{:?}", lines[0]);
    assert!(
        !lines[0].contains("·(t1)"),
        "tab bar must classify partially-resolved multi-pane tab as multi-pane: {:?}",
        lines[0]
    );
    let body = lines[1..].join("\n");
    assert!(body.contains(" t1 "), "resolved pane must show t1: {body}");
    assert!(
        body.contains(" t2 "),
        "unresolved layout pane must show t2: {body}"
    );
}

#[tokio::test]
async fn duplicate_short_ids_across_multi_pane_local_and_remote_workspaces() {
    let l1 = labeled_term("t1", "local-space", "work");
    let l2 = labeled_term("t3p", "local-space", "work");
    let r1 = labeled_term("host-b/t1", "remote-space", "work");
    let r2 = labeled_term("host-b/t3p", "remote-space", "work");
    let mut app = super::endpoint_nav::app_multi(
        vec![l1, l2, r1, r2],
        vec![crate::sidebar::fixture::machine("host-b", "connected")],
    );
    app.shell.show_terminal_id = true;

    app.focused = Some("t3p".into());
    app.refresh_projection();
    let local_body = screen_lines(&draw_to(&mut app, 100, 24))[1..].join("\n");
    assert!(
        local_body.contains(" t1 ") && local_body.contains(" t3p "),
        "{local_body}"
    );
    assert!(!local_body.contains("host-b/"), "{local_body}");

    app.focused = Some("host-b/t3p".into());
    app.refresh_projection();
    let remote_body = screen_lines(&draw_to(&mut app, 100, 24))[1..].join("\n");
    assert!(
        remote_body.contains(" t1 ") && remote_body.contains(" t3p "),
        "{remote_body}"
    );
    assert!(!remote_body.contains("host-b/"), "{remote_body}");
}

#[tokio::test]
async fn single_pane_always_borders_and_multi_pane_borderless_modes() {
    // Single-pane tab with pane_borders = Always: ID in tab bar only, NOT duplicated on border.
    let mut single_term = labeled_term("t1", "acme-shop", "work");
    single_term
        .labels
        .insert("herdr.title".into(), "shell".into());
    let mut single = app_with_terms(vec![single_term]);
    single.focused = Some("t1".into());
    single.refresh_projection();
    single.shell.show_terminal_id = true;
    single.shell.pane_borders = PaneBordersConfig::Always;
    let single_lines = screen_lines(&draw_to(&mut single, 100, 24));
    assert!(
        single_lines[0].contains("work·(t1)"),
        "{:?}",
        single_lines[0]
    );
    let single_body = single_lines[1..].join("\n");
    assert!(single_body.contains(" shell "), "{single_body}");
    assert!(
        !single_body.contains("·(t1)") && !single_body.contains(" t1 "),
        "single-pane border must not duplicate terminal id: {single_body}"
    );

    // Multi-pane tab with pane_borders = Off: no border IDs drawn anywhere.
    let mut multi = app_with_tabs(&[("t1", "acme-shop", "work"), ("t2", "acme-shop", "work")]);
    multi.focused = Some("t1".into());
    multi.refresh_projection();
    multi.shell.show_terminal_id = true;
    multi.shell.pane_borders = PaneBordersConfig::Off;
    let off_screen = screen_lines(&draw_to(&mut multi, 100, 24)).join("\n");
    assert!(
        !off_screen.contains(" t1 ") && !off_screen.contains(" t2 "),
        "pane_borders = off must not draw border IDs: {off_screen}"
    );

    // Vertical split with pane_outer_borders = false: top pane has no top border
    // (must not draw over viewport), while bottom pane has an inner top border
    // and renders its ID.
    let tab_id = multi.projection.snapshot.focused_tab_id.clone().unwrap();
    multi.projection.layouts.insert(
        tab_id,
        TabLayout {
            root: Some(Tree::split(Tree::pane("t1"), Tree::pane("t2"), true, 0.5)),
            focused: Some("t1".into()),
            ..Default::default()
        },
    );
    multi.shell.pane_borders = PaneBordersConfig::Auto;
    multi.shell.pane_outer_borders = false;
    let no_outer_body = screen_lines(&draw_to(&mut multi, 100, 24))[1..].join("\n");
    assert!(
        !no_outer_body.contains(" t1 "),
        "top-row pane without top border must not draw t1 over viewport: {no_outer_body}"
    );
    assert!(
        no_outer_body.contains(" t2 "),
        "bottom-row pane with inner top border must draw t2: {no_outer_body}"
    );
}
