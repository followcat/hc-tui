//! Rendering tests for `[ui] show_terminal_id` in the desktop tab bar:
//! single/multi-pane labels, clipped tabs, left/right/both overflow ellipses,
//! mouse capture on/off, zoomed `" Z"`, CJK names, and partially missing inventory.

use std::collections::BTreeMap;
use std::path::PathBuf;

use ratatui::{buffer::Buffer, layout::Rect};

use super::ClientShellConfig;
use super::render::ShellHitMap;
use super::snapshot::{ClientShellPane, ClientShellSnapshot, ClientShellTab};
use super::status::AgentStatus;
use super::tabs::render_tab_bar;
use crate::structure::{TabLayout, Tree};

fn shell_config(show_terminal_id: bool, mouse_capture: bool) -> ClientShellConfig {
    let mut raw = crate::config::Config::default();
    raw.ui.show_terminal_id = show_terminal_id;
    raw.ui.mouse_capture = mouse_capture;
    ClientShellConfig::from_config(&raw, None, None, PathBuf::new())
}

fn tab(id: &str, label: &str, zoomed: bool, focused: bool) -> ClientShellTab {
    ClientShellTab {
        tab_id: id.into(),
        workspace_id: "ws1".into(),
        number: 1,
        label: label.into(),
        custom_label: true,
        zoomed,
        focused,
        agent_status: AgentStatus::Unknown,
    }
}

fn pane(tab_id: &str, pane_id: &str) -> ClientShellPane {
    ClientShellPane {
        pane_id: pane_id.into(),
        workspace_id: "ws1".into(),
        tab_id: tab_id.into(),
        label: None,
        cwd: None,
        foreground_cwd: None,
        focused: false,
        right_click_passthrough: false,
    }
}

fn snapshot(tabs: Vec<ClientShellTab>, panes: Vec<ClientShellPane>) -> ClientShellSnapshot {
    ClientShellSnapshot {
        boot_id: "1".into(),
        revision: 1,
        focused_workspace_id: Some("ws1".into()),
        focused_tab_id: tabs.first().map(|t| t.tab_id.clone()),
        focused_pane_id: panes.first().map(|p| p.pane_id.clone()),
        tab_bar_right: Vec::new(),
        tab_bar_right_separator: String::new(),
        agent_order: Vec::new(),
        agent_view_label: None,
        workspaces: Vec::new(),
        tabs,
        panes,
        agents: Vec::new(),
        commands: Vec::new(),
    }
}

fn row_text(buffer: &Buffer, width: u16) -> String {
    (0..width)
        .map(|x| buffer[(x, 0)].symbol())
        .collect::<String>()
}

fn render_bar(
    width: u16,
    snap: &ClientShellSnapshot,
    cfg: &ClientShellConfig,
    tab_scroll: &mut usize,
    layouts: Option<&BTreeMap<String, TabLayout>>,
) -> (Buffer, ShellHitMap, String) {
    let area = Rect::new(0, 0, width, 1);
    let mut buf = Buffer::empty(area);
    let mut reveal = false;
    let mut hits = ShellHitMap::default();
    render_tab_bar(
        &mut buf,
        area,
        snap,
        cfg,
        tab_scroll,
        &mut reveal,
        None,
        None,
        layouts,
        &mut hits,
    );
    let text = row_text(&buf, width);
    (buf, hits, text)
}

#[test]
fn single_pane_local_remote_multi_pane_and_disabled_parity() {
    let snap = snapshot(
        vec![
            tab("tab1", "zsh", false, true),
            tab("tab2", "work", false, false),
            tab("tab3", "split", false, false),
        ],
        vec![
            pane("tab1", "t1"),
            pane("tab2", "host-b/t3p"),
            pane("tab3", "t4"),
            pane("tab3", "t5"),
        ],
    );

    let off = shell_config(false, true);
    let (buf_off, _, text_off) = render_bar(80, &snap, &off, &mut 0, None);
    assert!(text_off.contains("zsh"), "{text_off:?}");
    assert!(text_off.contains("work"), "{text_off:?}");
    assert!(text_off.contains("split"), "{text_off:?}");
    assert!(!text_off.contains("·(t1)"), "{text_off:?}");
    assert!(!text_off.contains("·(t3p)"), "{text_off:?}");

    let on = shell_config(true, true);
    let (_, _, text_on) = render_bar(80, &snap, &on, &mut 0, None);
    assert!(text_on.contains("zsh·(t1)"), "{text_on:?}");
    assert!(text_on.contains("work·(t3p)"), "{text_on:?}");
    assert!(text_on.contains("split"), "{text_on:?}");
    assert!(!text_on.contains("·(t4)"), "{text_on:?}");
    assert!(!text_on.contains("host-b/"), "{text_on:?}");

    // Turning the option off again produces byte-for-byte identical cells.
    let (buf_off2, _, _) = render_bar(80, &snap, &off, &mut 0, None);
    assert_eq!(buf_off, buf_off2);
}

#[test]
fn status_indicator_preserves_the_terminal_id_and_zoom_suffix_when_clipped() {
    let mut agent = tab("tab1", "very-long-tab-name", true, true);
    agent.agent_status = AgentStatus::Blocked;
    let snap = snapshot(vec![agent], vec![pane("tab1", "t1")]);
    let mut cfg = shell_config(true, false);
    cfg.tab_status_indicators = true;
    cfg.status_indicators = crate::config::StatusIndicatorStyle::Symbols;

    let (_, _, full) = render_bar(40, &snap, &cfg, &mut 0, None);
    assert!(full.contains("× very-long-tab-name·(t1) Z"), "{full:?}");

    let (_, _, clipped) = render_bar(12, &snap, &cfg, &mut 0, None);
    assert!(clipped.contains("× "), "{clipped:?}");
    assert!(clipped.ends_with("·(t1) Z"), "{clipped:?}");

    let (_, _, narrow) = render_bar(7, &snap, &cfg, &mut 0, None);
    assert_eq!(narrow.trim(), "t1 Z");
}

#[test]
fn partially_missing_inventory_uses_layout_root_to_keep_multi_pane_tab_clean() {
    let snap = snapshot(
        vec![tab("tab1", "work", false, true)],
        vec![pane("tab1", "t1")],
    );
    let mut layouts = BTreeMap::new();
    layouts.insert(
        "tab1".into(),
        TabLayout {
            root: Some(Tree::split(Tree::pane("t1"), Tree::pane("t2"), false, 0.5)),
            ..Default::default()
        },
    );
    let on = shell_config(true, true);
    let (_, _, text) = render_bar(60, &snap, &on, &mut 0, Some(&layouts));
    assert!(text.contains("work"), "{text:?}");
    assert!(
        !text.contains("·(t1)"),
        "must classify as multi-pane: {text:?}"
    );
}

#[test]
fn single_oversized_and_zoomed_clipped_tabs_preserve_suffix_and_zoom_marker() {
    let snap = snapshot(
        vec![tab("tab1", "very-long-tab-name", false, true)],
        vec![pane("tab1", "t3p")],
    );
    for mouse in [true, false] {
        let cfg = shell_config(true, mouse);
        let (_, _, text) = render_bar(16, &snap, &cfg, &mut 0, None);
        assert!(
            text.contains("·(t3p)"),
            "mouse={mouse}: clipped single tab must keep ·(t3p): {text:?}"
        );
        assert!(text.contains('…'), "mouse={mouse}: {text:?}");
    }

    let zoomed_snap = snapshot(
        vec![tab("tab1", "very-long-tab-name", true, true)],
        vec![pane("tab1", "t1")],
    );
    let cfg = shell_config(true, false);
    let (_, _, full_text) = render_bar(40, &zoomed_snap, &cfg, &mut 0, None);
    assert!(
        full_text.contains("very-long-tab-name·(t1) Z"),
        "{full_text:?}"
    );

    let (_, _, clipped_text) = render_bar(12, &zoomed_snap, &cfg, &mut 0, None);
    assert!(
        clipped_text.contains("·(t1) Z"),
        "clipped zoomed single-pane tab must preserve '·(t1) Z': {clipped_text:?}"
    );

    let (_, _, tiny_text) = render_bar(6, &zoomed_snap, &cfg, &mut 0, None);
    assert!(
        tiny_text.contains("t1 Z"),
        "ultra-narrow zoomed tab must fall back to 't1 Z': {tiny_text:?}"
    );
}

#[test]
fn multi_tab_overflow_reserves_left_right_and_both_ellipses_for_ascii_and_cjk() {
    for mouse in [true, false] {
        let cfg = shell_config(true, mouse);

        // 1. Right overflow: multiple tabs where the last visible tab is clipped.
        let right_snap = snapshot(
            vec![
                tab("tab1", "a", false, true),
                tab("tab2", "very-long-second-tab", false, false),
                tab("tab3", "third", false, false),
            ],
            vec![pane("tab1", "t1"), pane("tab2", "t2p"), pane("tab3", "t3")],
        );
        let (_, _, text) = render_bar(34, &right_snap, &cfg, &mut 0, None);
        assert!(
            text.contains("·(t2p)…") || (text.contains("·(t2p)") && text.contains('…')),
            "mouse={mouse}: right overflow must not overwrite ·(t2p): {text:?}"
        );

        // 2. Left overflow: scrolled past tab1 so tab2 starts under the left '…'.
        let left_snap = snapshot(
            vec![
                tab("tab1", "first-tab", false, false),
                tab("tab2", "long-scrolled-second", false, true),
            ],
            vec![pane("tab1", "t1"), pane("tab2", "t2p")],
        );
        let mut scroll = 1;
        let (_, _, text) = render_bar(24, &left_snap, &cfg, &mut scroll, None);
        assert!(
            text.contains("·(t2p)") && text.contains('…'),
            "mouse={mouse}: left overflow must preserve ·(t2p) and left '…': {text:?}"
        );

        // 3. Both-edge overflow (ASCII and CJK): tab2 is the only visible tab
        // with tab1 off to the left and tab3 off to the right.
        for (label, id) in [
            ("very-long-middle-tab", "t2p"),
            ("模块组织非常長名稱", "t2p"),
        ] {
            let both_snap = snapshot(
                vec![
                    tab("tab1", "left-hidden", false, false),
                    tab("tab2", label, false, true),
                    tab("tab3", "right-hidden", false, false),
                ],
                vec![pane("tab1", "t1"), pane("tab2", id), pane("tab3", "t3")],
            );
            let mut scroll = 1;
            let width = if mouse { 22 } else { 15 };
            let (buf, hits, text) = render_bar(width, &both_snap, &cfg, &mut scroll, None);
            assert_eq!(hits.tabs.len(), 1, "mouse={mouse}, label={label}: {text:?}");
            let tab_rect = hits.tabs[0].0;
            // Leftmost and rightmost cells of the visible tab carry the overflow ellipses,
            // while the interior preserves ·(t2p) completely intact.
            assert_eq!(
                buf[(tab_rect.x, 0)].symbol(),
                "…",
                "mouse={mouse}, label={label}: left ellipsis missing in {text:?}"
            );
            assert_eq!(
                buf[(tab_rect.right() - 1, 0)].symbol(),
                "…",
                "mouse={mouse}, label={label}: right ellipsis missing in {text:?}"
            );
            let interior: String = (tab_rect.x + 1..tab_rect.right() - 1)
                .map(|x| buf[(x, 0)].symbol())
                .collect();
            assert!(
                interior.contains("·(t2p)"),
                "mouse={mouse}, label={label}: ellipses overwrote ·(t2p); interior={interior:?}, row={text:?}"
            );
        }
    }
}
