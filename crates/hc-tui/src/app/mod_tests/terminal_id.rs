//! End-to-end rendering and dialog tests for `[ui] show_terminal_id`.

use super::*;
use crate::app::dialogs::Body;

fn labeled_term(address: &str, space: &str, tab: &str) -> hc_proto::terminal::Terminal {
    let mut t = crate::sidebar::fixture::term(address);
    t.pid = Some(1);
    t.labels.insert("herdr.space".into(), space.into());
    t.labels.insert("herdr.tab".into(), tab.into());
    t
}

#[tokio::test]
async fn single_pane_tab_renders_id_and_rename_tab_prefills_clean_label() {
    let mut app = app_with_tabs(&[("t3p", "acme-shop", "work")]);
    app.focused = Some("t3p".into());
    app.refresh_projection();
    app.shell.show_terminal_id = true;

    let lines = screen_lines(&draw_to(&mut app, 100, 24));
    assert!(
        lines[0].contains("work·(t3p)"),
        "desktop tab bar must show work·(t3p): {:?}",
        lines[0]
    );
    // Underlying ClientShellTab.label stays clean and rename_tab edits it.
    assert_eq!(app.projection.snapshot.tabs[0].label, "work");
    app.rename_tab();
    let Some(dialog) = app.dialog.as_ref() else {
        panic!("rename_tab must open rename dialog");
    };
    let Body::Rename(rename) = &dialog.body else {
        panic!("expected Rename dialog body");
    };
    assert_eq!(rename.input.as_str(), "work");
}

#[tokio::test]
async fn duplicate_short_ids_across_local_and_remote_endpoints_stay_isolated() {
    let local = labeled_term("t3p", "local-space", "local-tab");
    let remote = labeled_term("host-b/t3p", "remote-space", "remote-tab");
    let mut app = super::endpoint_nav::app_multi(
        vec![local, remote],
        vec![crate::sidebar::fixture::machine("host-b", "connected")],
    );
    app.shell.show_terminal_id = true;

    app.focused = Some("t3p".into());
    app.refresh_projection();
    let local_row = screen_lines(&draw_to(&mut app, 100, 24))[0].clone();
    assert!(local_row.contains("local-tab·(t3p)"), "{local_row:?}");
    assert!(!local_row.contains("remote-tab"), "{local_row:?}");
    assert!(!local_row.contains("host-b/"), "{local_row:?}");

    app.focused = Some("host-b/t3p".into());
    app.refresh_projection();
    let remote_row = screen_lines(&draw_to(&mut app, 100, 24))[0].clone();
    assert!(remote_row.contains("remote-tab·(t3p)"), "{remote_row:?}");
    assert!(!remote_row.contains("local-tab"), "{remote_row:?}");
    assert!(!remote_row.contains("host-b/"), "{remote_row:?}");
}

#[tokio::test]
async fn single_pane_hidden_tab_bar_and_mobile_layout_stay_clean() {
    let mut app = app_with_tabs(&[("t1", "acme-shop", "work")]);
    app.focused = Some("t1".into());
    app.refresh_projection();
    app.shell.show_terminal_id = true;
    app.shell.hide_tab_bar_when_single_tab = true;
    app.shell.pane_borders = crate::config::PaneBordersConfig::Always;

    let hidden_screen = screen_lines(&draw_to(&mut app, 100, 24)).join("\n");
    assert!(
        !hidden_screen.contains("·(t1)") && !hidden_screen.contains(" t1 "),
        "hidden single-pane tab bar must not draw terminal id: {hidden_screen:?}"
    );

    // Mobile layout (cols <= mobile_width_threshold = 64): single-pane tab stays clean.
    app.shell.hide_tab_bar_when_single_tab = false;
    let mobile_screen = screen_lines(&draw_to(&mut app, 50, 20)).join("\n");
    assert!(
        !mobile_screen.contains("·(t1)") && !mobile_screen.contains(" t1 "),
        "mobile single-pane layout must not draw terminal id: {mobile_screen:?}"
    );
}
