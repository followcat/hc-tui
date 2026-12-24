//! Where a dragged workspace can land: the rows of its own machine, down to the
//! last one, and the order a landing leaves in every list.
use super::endpoint_nav::remote;
use super::image_paste::operations;
use super::sidebar_tab_rows::tabbed;
use super::sidebar_tab_rows_worktree::in_checkout;
use super::workspace_drag::{H, commit, drag_app, grab, local, mouse, plain, release, row};
use super::*;
use crate::app::input::{MouseButton, MouseEventKind};
use crate::app::mouse::ChromeDrag;
use crate::chrome::agents::ordered_agent_pane_ids;
use crate::chrome::navigator::{NavigatorState, NavigatorTarget, navigator_rows};
use crate::config::AgentPanelSortConfig;
use crate::input::KeybindAction as A;
use crate::sidebar::fixture::machine;
use hc_proto::terminal::Terminal as Term;
use ratatui::layout::Rect;
use serde_json::json;
use std::ops::Range;

/// The block a release would land in front of, and the row of the drop line.
fn landing(app: &App) -> Option<(usize, u16)> {
    match &app.chrome_drag {
        Some(ChromeDrag::Workspace { drop }) => drop.map(|drop| (drop.index, drop.row)),
        _ => None,
    }
}

/// `names` as workspaces of `machine`, each with one terminal.
fn spaces(machine: Option<&str>, names: &[&str]) -> Vec<Term> {
    let prefix = machine.map(|name| format!("{name}/")).unwrap_or_default();
    (1..)
        .zip(names)
        .map(|(n, name)| plain(&format!("{prefix}t{n}"), name))
        .collect()
}

/// Drags `from` over every row of the list area and the ones around it; it
/// must find a landing on the rows of `section` and nowhere else.
fn assert_lands_only_in(app: &mut App, from: Rect, section: Range<u16>) {
    let body = app.hit_map.workspace_body;
    // Any landing starts the drag; from then on only the pointer counts.
    grab(app, from, (3, section.start));
    assert!(landing(app).is_some(), "the drag never started");
    for pointer in body.y - 1..=body.bottom() {
        let drag = MouseEventKind::Drag(MouseButton::Left);
        mouse(app, drag, (3, pointer));
        let lands = landing(app).is_some();
        assert_eq!(
            lands,
            section.contains(&pointer),
            "{pointer} of {section:?}"
        );
    }
}

#[tokio::test]
async fn the_last_row_of_a_full_list_is_its_end_with_any_row_gap() {
    let names: Vec<_> = (1..=30).map(|n| format!("s{n}")).collect();
    let names: Vec<_> = names.iter().map(String::as_str).collect();
    for gap in [1, 2] {
        let mut app = drag_app(spaces(None, &names), vec![]);
        app.shell.spaces.row_gap = gap;
        // At some height the last workspace ends exactly where the list does.
        let full = (H..H + 12).any(|height| {
            app.shell_state.workspace_scroll = usize::MAX;
            draw_to(&mut app, 100, height);
            local(&app, "s30").bottom() == app.hit_map.workspace_body.bottom()
        });
        assert!(full, "gap {gap}: no height fills the list");
        let (dragged, last) = (local(&app, "s28"), local(&app, "s30"));
        let bottom = last.bottom() - 1;
        grab(&mut app, dragged, (3, bottom));
        assert_eq!(landing(&app), Some((30, bottom)), "gap {gap}");
    }
}

#[tokio::test]
async fn the_row_above_the_next_machine_is_a_lists_end_with_any_row_gap() {
    for gap in [1, 2] {
        let mut terms = spaces(None, &["one", "two"]);
        terms.extend(spaces(Some("host-a"), &["three"]));
        let mut app = drag_app(terms, vec![machine("host-a", "connected")]);
        app.shell.spaces.row_gap = gap;
        draw_to(&mut app, 100, H);
        let mut rx = operations(&mut app);
        let (one, two) = (local(&app, "one"), local(&app, "two"));
        let heading = app.hit_map.machines[1].rect.y;
        assert_eq!(two.bottom(), heading, "no blank row in between");
        let bottom = (3, two.bottom() - 1);
        grab(&mut app, one, bottom);
        assert_eq!(landing(&app), Some((2, bottom.1)), "gap {gap}");
        release(&mut app, bottom);
        let stored = commit(&mut app, &mut rx).await;
        assert_eq!(stored, json!({"":["space:3:two","space:3:one"]}));
    }
}

#[tokio::test]
async fn blank_rows_of_another_machine_take_no_landing() {
    let mut terms = spaces(None, &["one", "two"]);
    terms.extend(spaces(Some("host-a"), &["three", "four"]));
    for compact in [false, true] {
        let mut app = drag_app(terms.clone(), vec![machine("host-a", "connected")]);
        app.shell.compact_sidebar = compact;
        app.shell.spaces.row_gap = 2;
        draw_to(&mut app, 100, H);
        let mut rx = operations(&mut app);
        let host = remote("host-a");
        let (one, two) = (local(&app, "one"), local(&app, "two"));
        let (three, four) = (row(&app, &host, "three"), row(&app, &host, "four"));
        let end = app.hit_map.workspace_body.bottom();
        assert!(four.bottom() < end, "blank rows under the last machine");
        if !compact {
            assert_eq!(four.y - three.bottom(), 2, "a gap inside host-a");
        }
        // Each section starts at the heading over its first workspace.
        assert_lands_only_in(&mut app, one, one.y - 1..two.bottom());
        assert_lands_only_in(&mut app, three, three.y - 1..end);

        assert_lands_only_in(&mut app, one, one.y - 1..two.bottom());
        release(&mut app, (3, three.bottom()));
        tokio::task::yield_now().await;
        assert!(rx.try_recv().is_err(), "no layout write");
    }
}

#[tokio::test]
async fn sections_follow_a_scrolled_list() {
    let mut terms = spaces(None, &["l1", "l2", "l3", "l4", "l5"]);
    terms.extend(spaces(Some("host-a"), &["a1", "a2", "a3"]));
    terms.extend(spaces(Some("host-b"), &["b1", "b2", "b3"]));
    let machines = ["host-a", "host-b"].map(|name| machine(name, "connected"));
    let mut app = drag_app(terms, machines.to_vec());
    app.shell.spaces.row_gap = 1;
    app.shell_state.workspace_scroll = 3;
    draw_to(&mut app, 100, H);
    let body = app.hit_map.workspace_body;
    let (a, b) = (remote("host-a"), remote("host-b"));
    // The local heading, `l1` and `l2` are scrolled away.
    let headings = app.hit_map.machines.iter().map(|hit| &hit.endpoint_id);
    assert_eq!(headings.collect::<Vec<_>>(), [&a, &b]);
    let (l3, l5) = (local(&app, "l3"), local(&app, "l5"));
    assert_eq!(l3.y, body.y);
    let (a1, a3) = (row(&app, &a, "a1"), row(&app, &a, "a3"));
    let b1 = row(&app, &b, "b1");

    assert_lands_only_in(&mut app, l5, body.y - 1..l5.bottom());
    assert_lands_only_in(&mut app, a3, a1.y - 1..a3.bottom());
    assert_lands_only_in(&mut app, b1, b1.y - 1..body.bottom());

    // The slot over the list is the one in front of the first row shown.
    grab(&mut app, l5, (3, body.y - 1));
    assert_eq!(landing(&app), Some((2, body.y - 1)));
}

/// The worktrees of `main` were opened around it and `tools`; an agent works in
/// every workspace.
fn scattered_repository() -> App {
    let work = |address: &str, space: &str| tabbed(address, space, "tab", Some("working"));
    let member = |address: &str, name: &str, linked: bool| {
        in_checkout(work(address, name), "core-fake-1", name, linked)
    };
    let terms = vec![
        work("t1", "docs"),
        member("t2", "wt-a", true),
        member("t3", "main", false),
        work("t4", "tools"),
        member("t5", "wt-b", true),
    ];
    drag_app(terms, vec![])
}

#[tokio::test]
async fn a_move_past_a_scattered_repository_leaves_every_list_in_sidebar_order() {
    let mut app = scattered_repository();
    let mut rx = operations(&mut app);
    let (docs, tools) = (local(&app, "docs"), local(&app, "tools"));
    let top = (3, docs.y - 1);
    grab(&mut app, tools, top);
    release(&mut app, top);
    let stored = commit(&mut app, &mut rx).await;
    assert_eq!(
        stored,
        json!({"":["space:5:tools","space:4:docs","space:4:main","space:4:wt-a","space:4:wt-b"]})
    );

    let order = ["tools", "docs", "main", "wt-a", "wt-b"];
    draw_to(&mut app, 100, H);
    let snapshot = &app.projection.snapshot;
    let mut rows = Vec::new();
    for hit in &app.hit_map.workspaces {
        let mut spaces = snapshot.workspaces.iter();
        let space = spaces.find(|w| w.workspace_id == hit.workspace_id);
        rows.push(space.map(|w| (w.number, w.label.as_str())).unwrap());
    }
    assert_eq!(rows, (1..).zip(order).collect::<Vec<_>>());

    let listed = navigator_rows(
        &app.projection.endpoints,
        &app.projection.active_endpoint_id,
        &NavigatorState::default(),
    );
    let listed = listed
        .iter()
        .filter(|row| matches!(row.target, NavigatorTarget::Workspace { .. }));
    assert_eq!(listed.map(|row| &row.label).collect::<Vec<_>>(), order);

    let panes = ["t4", "t1", "t3", "t2", "t5"];
    let agents = ordered_agent_pane_ids(snapshot, AgentPanelSortConfig::Spaces);
    assert_eq!(agents, panes);

    // `docs`, the second row, is focused. A folded sidebar steps by number.
    for folded in [false, true] {
        app.shell_state.sidebar_collapsed = folded;
        for expected in ["t3", "t2", "t5", "t4", "t1"] {
            app.on_action(A::NextWorkspace, 100);
            assert_eq!(app.focused.as_deref(), Some(expected), "folded {folded}");
            app.refresh_projection();
        }
    }
}

#[tokio::test]
async fn cached_rows_of_a_disconnected_machine_can_be_reordered() {
    let mut terms = spaces(None, &["one"]);
    terms.extend(spaces(Some("host-a"), &["three", "four"]));
    let mut app = drag_app(terms, vec![machine("host-a", "disconnected")]);
    let mut rx = operations(&mut app);
    let host = remote("host-a");
    let (three, four) = (row(&app, &host, "three"), row(&app, &host, "four"));
    let top = (3, three.y - 1);
    grab(&mut app, four, top);
    release(&mut app, top);
    let stored = commit(&mut app, &mut rx).await;
    assert_eq!(stored, json!({"host-a":["space:4:four","space:5:three"]}));
}
