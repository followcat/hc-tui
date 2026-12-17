//! hc-tui only: `[ui] workspace_tab_rows` entries in short or widely spaced
//! sidebar bodies.
use super::endpoint_nav::pending_attach;
use super::*;

#[tokio::test]
async fn a_huge_row_gap_does_not_overflow_the_single_machine_list() {
    let mut app = app_with_tabs(&[
        ("t1", "shop", "api"),
        ("t2", "shop", "web"),
        ("t3", "docs", "main"),
    ]);
    pending_attach(&mut app);
    app.shell.workspace_tab_rows = true;
    app.shell.spaces.row_gap = u16::MAX;
    app.focused = Some("t1".into());
    app.refresh_projection();
    draw_to(&mut app, 100, 32);
    let drawn = app
        .hit_map
        .workspaces
        .iter()
        .map(|hit| hit.workspace_id.clone())
        .collect::<Vec<_>>();
    assert_eq!(drawn, [super::agent_fixtures::workspace_of(&app, "shop")]);
}
