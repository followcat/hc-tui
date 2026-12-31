use super::{ContextMenu, ContextMenuAction, ContextMenuTarget, PaneContextLink};
use crate::chrome::snapshot::ClientEndpointId;

fn labels(menu: &ContextMenu) -> Vec<&'static str> {
    menu.items().iter().map(|item| item.label).collect()
}

fn menu(target: ContextMenuTarget) -> ContextMenu {
    ContextMenu {
        target,
        x: 4,
        y: 4,
        highlighted: 0,
    }
}

#[test]
fn workspace_items_match_reference() {
    // Non-git workspace: rename/close only.
    let plain = menu(ContextMenuTarget::Workspace {
        endpoint_id: ClientEndpointId::Local,
        workspace_id: "s".into(),
        is_git: false,
        is_linked_worktree: false,
        has_worktree_children: false,
        close_group: false,
        collapsed: false,
    });
    assert_eq!(labels(&plain), ["Rename", "Close"]);
    // A git checkout without worktree children gains the worktree rows.
    let git = menu(ContextMenuTarget::Workspace {
        endpoint_id: ClientEndpointId::Local,
        workspace_id: "s".into(),
        is_git: true,
        is_linked_worktree: false,
        has_worktree_children: false,
        close_group: false,
        collapsed: false,
    });
    assert_eq!(
        labels(&git),
        ["Rename", "Close", "New worktree", "Open worktree..."]
    );
    let linked = menu(ContextMenuTarget::Workspace {
        endpoint_id: ClientEndpointId::Local,
        workspace_id: "s".into(),
        is_git: true,
        is_linked_worktree: true,
        has_worktree_children: false,
        close_group: false,
        collapsed: false,
    });
    assert_eq!(
        labels(&linked),
        ["Rename", "Close", "Delete worktree checkout..."]
    );
    let parent = menu(ContextMenuTarget::Workspace {
        endpoint_id: ClientEndpointId::Local,
        workspace_id: "s".into(),
        is_git: true,
        is_linked_worktree: false,
        has_worktree_children: true,
        close_group: true,
        collapsed: true,
    });
    assert_eq!(
        labels(&parent),
        [
            "Rename",
            "Close group",
            "New worktree",
            "Open worktree...",
            "Expand"
        ]
    );
    // Official core grouped parent: ToggleGroup works without core-only git stubs.
    let probe_parent = menu(ContextMenuTarget::Workspace {
        endpoint_id: ClientEndpointId::Local,
        workspace_id: "s".into(),
        is_git: false,
        is_linked_worktree: false,
        has_worktree_children: true,
        close_group: false,
        collapsed: false,
    });
    assert_eq!(labels(&probe_parent), ["Rename", "Close", "Collapse"]);
}

#[test]
fn tab_items_match_reference() {
    let tab = menu(ContextMenuTarget::Tab {
        tab_id: "t".into(),
        workspace_id: "s".into(),
    });
    assert_eq!(labels(&tab), ["New tab", "Rename", "Close"]);
}

#[test]
fn pane_items_match_reference() {
    let pane = menu(ContextMenuTarget::Pane {
        pane_id: "p".into(),
        workspace_id: "s".into(),
        source_pane_id: None,
        has_manual_label: false,
        mouse_tracking_active: false,
        mouse_tracking_bypassed: false,
        right_click_passthrough: false,
        select_reporting_panes: false,
        link: None,
        claude: None,
    });
    assert_eq!(
        labels(&pane),
        [
            "Rename pane",
            "Split right",
            "Split down",
            "Zoom",
            "Send right-clicks to pane",
            "Select text with plain left drag",
            "Close pane",
        ]
    );
    let full = menu(ContextMenuTarget::Pane {
        pane_id: "p".into(),
        workspace_id: "s".into(),
        source_pane_id: Some("q".into()),
        has_manual_label: true,
        mouse_tracking_active: false,
        mouse_tracking_bypassed: false,
        right_click_passthrough: true,
        select_reporting_panes: true,
        link: None,
        claude: None,
    });
    assert_eq!(
        labels(&full),
        [
            "Rename pane",
            "Clear pane name",
            "Swap with focused pane",
            "Split right",
            "Split down",
            "Zoom",
            "Use Herdr right-click menu",
            "Send plain left drags to pane",
            "Close pane",
        ]
    );
    let tracking = menu(ContextMenuTarget::Pane {
        pane_id: "p".into(),
        workspace_id: "s".into(),
        source_pane_id: None,
        has_manual_label: false,
        mouse_tracking_active: true,
        mouse_tracking_bypassed: false,
        right_click_passthrough: false,
        select_reporting_panes: false,
        link: None,
        claude: None,
    });
    assert!(labels(&tracking).contains(&"Pause pane mouse tracking"));
    assert_eq!(
        tracking
            .items()
            .iter()
            .find(|item| item.label == "Pause pane mouse tracking")
            .unwrap()
            .action,
        ContextMenuAction::ToggleMouseTracking
    );
    let paused = menu(ContextMenuTarget::Pane {
        pane_id: "p".into(),
        workspace_id: "s".into(),
        source_pane_id: None,
        has_manual_label: false,
        mouse_tracking_active: true,
        mouse_tracking_bypassed: true,
        right_click_passthrough: false,
        select_reporting_panes: false,
        link: None,
        claude: None,
    });
    assert!(labels(&paused).contains(&"Resume pane mouse tracking"));
}

#[test]
fn pane_items_prepend_link_actions_when_pointer_hits_a_link() {
    let web = menu(ContextMenuTarget::Pane {
        pane_id: "p".into(),
        workspace_id: "s".into(),
        source_pane_id: None,
        has_manual_label: false,
        mouse_tracking_active: false,
        mouse_tracking_bypassed: false,
        right_click_passthrough: false,
        select_reporting_panes: false,
        link: Some(PaneContextLink {
            link: crate::file_links::ResolvedLink::Web("https://example.com".into()),
            open_label: "Open link",
        }),
        claude: None,
    });
    let web_items = web.items();
    assert_eq!(web_items[0].label, "Open link");
    assert_eq!(web_items[0].action, ContextMenuAction::ActivateLink);
    assert_eq!(web_items[1].label, "Copy link");
    assert_eq!(web_items[1].action, ContextMenuAction::CopyLink);
    assert_eq!(web_items[2].label, "Rename pane");

    let file = menu(ContextMenuTarget::Pane {
        pane_id: "p".into(),
        workspace_id: "s".into(),
        source_pane_id: None,
        has_manual_label: false,
        mouse_tracking_active: false,
        mouse_tracking_bypassed: false,
        right_click_passthrough: false,
        select_reporting_panes: false,
        link: Some(PaneContextLink {
            link: crate::file_links::ResolvedLink::File(crate::file_links::FileLink {
                raw: "vscode://file/home/alice/demo.html".into(),
                path: "/home/alice/demo.html".into(),
                line: None,
                end_line: None,
                column: None,
            }),
            open_label: "Preview file",
        }),
        claude: None,
    });
    let file_items = file.items();
    assert_eq!(file_items[0].label, "Preview file");
    assert_eq!(file_items[0].action, ContextMenuAction::ActivateLink);
    assert_eq!(file_items[1].label, "Copy file path");
    assert_eq!(file_items[1].action, ContextMenuAction::CopyLink);
    assert_eq!(file_items[2].label, "Rename pane");
}

#[test]
fn machine_items_are_the_hc_tui_extension() {
    let local = menu(ContextMenuTarget::Machine {
        name: None,
        connected: true,
        can_log_in: true,
        network: false,
        shadows_network: false,
        blocked: false,
        network_capable: false,
        network_joined: false,
    });
    assert_eq!(labels(&local), ["New workspace", "Add machine"]);
    let local_net = menu(ContextMenuTarget::Machine {
        name: None,
        connected: true,
        can_log_in: true,
        network: false,
        shadows_network: false,
        blocked: false,
        network_capable: true,
        network_joined: false,
    });
    assert_eq!(
        labels(&local_net),
        [
            "New workspace",
            "Add machine",
            "Network login",
            "Network status"
        ]
    );
    let local_joined = menu(ContextMenuTarget::Machine {
        name: None,
        connected: true,
        can_log_in: true,
        network: false,
        shadows_network: false,
        blocked: false,
        network_capable: true,
        network_joined: true,
    });
    assert_eq!(
        labels(&local_joined),
        [
            "New workspace",
            "Add machine",
            "Network invite",
            "Network status"
        ]
    );
    let connected = menu(ContextMenuTarget::Machine {
        name: Some("host-a".into()),
        connected: true,
        can_log_in: true,
        network: false,
        shadows_network: false,
        blocked: false,
        network_capable: false,
        network_joined: false,
    });
    assert_eq!(
        labels(&connected),
        ["New workspace", "Rename machine", "Remove machine"]
    );
    let shadowing = menu(ContextMenuTarget::Machine {
        name: Some("host-a".into()),
        connected: true,
        can_log_in: false,
        network: false,
        shadows_network: true,
        blocked: false,
        network_capable: true,
        network_joined: true,
    });
    assert_eq!(
        labels(&shadowing),
        ["New workspace", "Rename machine", "Remove SSH entry"]
    );
    let net_peer = menu(ContextMenuTarget::Machine {
        name: Some("peer-a".into()),
        connected: true,
        can_log_in: false,
        network: true,
        shadows_network: false,
        blocked: false,
        network_capable: true,
        network_joined: true,
    });
    assert_eq!(
        labels(&net_peer),
        ["New workspace", "Block device", "Revoke device"]
    );
    let net_blocked = menu(ContextMenuTarget::Machine {
        name: Some("peer-a".into()),
        connected: false,
        can_log_in: false,
        network: true,
        shadows_network: false,
        blocked: true,
        network_capable: true,
        network_joined: true,
    });
    assert_eq!(labels(&net_blocked), ["Unblock device", "Revoke device"]);
    // A disconnected machine offers Connect and Log in, and cannot create
    // a workspace.
    let offline = menu(ContextMenuTarget::Machine {
        name: Some("host-a".into()),
        connected: false,
        can_log_in: true,
        network: false,
        shadows_network: false,
        blocked: false,
        network_capable: false,
        network_joined: false,
    });
    assert_eq!(
        labels(&offline),
        ["Connect", "Log in", "Rename machine", "Remove machine"]
    );
}

#[test]
fn context_menu_uses_rounded_frame_and_drop_shadow() {
    use super::render_context_menu;
    use crate::chrome::palette::Palette;
    use ratatui::buffer::Buffer;
    use ratatui::layout::Rect;
    use ratatui::style::Style;

    let palette = Palette::catppuccin();
    let shadow_bg = palette.elevation().shadow.expect("rgb shadow");
    let m = menu(ContextMenuTarget::Tab {
        tab_id: "t".into(),
        workspace_id: "s".into(),
    });
    let area = Rect::new(0, 0, 40, 12);
    let mut with_shadow = Buffer::empty(area);
    with_shadow.set_style(area, Style::default().bg(palette.panel_bg));
    assert!(render_context_menu(&mut with_shadow, &m, &palette).is_some());
    assert_eq!(with_shadow[(m.x, m.y)].symbol(), "╭");
    assert_eq!(with_shadow[(m.x + 1, m.y + 5)].bg, shadow_bg);
}

#[test]
fn agent_menu_pin_item_respects_pin_state() {
    use super::super::snapshot::ClientEndpointId;
    let base = menu(ContextMenuTarget::Agent {
        endpoint_id: ClientEndpointId::Local,
        pane_id: "t1".into(),
        pin_state: None,
    });
    assert!(!labels(&base).contains(&"Pin agent"));
    assert!(!labels(&base).contains(&"Unpin agent"));

    let unpinned = menu(ContextMenuTarget::Agent {
        endpoint_id: ClientEndpointId::Local,
        pane_id: "t1".into(),
        pin_state: Some(false),
    });
    assert_eq!(labels(&unpinned).last().copied(), Some("Pin agent"));
    assert_eq!(
        unpinned.items().last().unwrap().action,
        ContextMenuAction::TogglePinAgent
    );

    let pinned = menu(ContextMenuTarget::Agent {
        endpoint_id: ClientEndpointId::Local,
        pane_id: "t1".into(),
        pin_state: Some(true),
    });
    assert_eq!(labels(&pinned).last().copied(), Some("Unpin agent"));
    assert_eq!(
        pinned.items().last().unwrap().action,
        ContextMenuAction::TogglePinAgent
    );
}
