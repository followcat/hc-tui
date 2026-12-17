//! hc-tui only: `[ui] workspace_tab_rows` entries in short or widely spaced
//! sidebar bodies.
use super::endpoint_nav::pending_attach;
use super::sidebar_tab_rows::tab_rows_app;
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

fn drawn(app: &App, workspace: &str) -> bool {
    let id = super::agent_fixtures::workspace_of(app, workspace);
    app.hit_map
        .workspaces
        .iter()
        .any(|hit| hit.workspace_id == id)
}

#[tokio::test]
async fn a_focused_workspace_with_many_child_rows_fits_below_its_machine_heading() {
    // At these heights the sidebar body is 2 to 5 rows: `Local` plus shop's
    // own row fit, but not with all four of shop's child rows.
    let mut app = tab_rows_app(true);
    for rows in 9..=16 {
        let backend = draw_to(&mut app, 100, rows);
        let lines = screen_lines(&backend);
        assert!(drawn(&app, "shop"), "{rows} rows: {lines:#?}");
        assert!(
            lines.iter().any(|line| line.contains("▾ Local")),
            "{rows} rows: {lines:#?}"
        );
    }
}
