//! The worker popup's `from <parent>`: the parent's current name, its
//! address when it has none.
use super::worker_popup::single;
use super::*;

/// The title bar line of a popup opened on `t5`, with `t3`'s name set to
/// `name` first.
fn bar_with_parent_name(app: &mut App, name: Option<&str>) -> String {
    let mut terms: Vec<_> = app.view.inventory.terminals().values().cloned().collect();
    let parent = terms.iter_mut().find(|t| t.address == "t3").unwrap();
    parent.name = name.map(str::to_owned);
    app.view.inventory_mut().replace(3, terms);
    app.focused = Some("t3".into());
    app.refresh_projection();
    if app.worker_popup_terminal().is_none() {
        app.open_worker_popup("t5".into());
    }
    let screen = screen_lines(&draw_to(app, 120, 40));
    screen
        .into_iter()
        .find(|line| line.contains("↗ keep"))
        .expect("a title bar")
}

#[tokio::test]
async fn the_title_names_the_parent_and_follows_a_rename() {
    let mut app = single();
    let bar = bar_with_parent_name(&mut app, Some("task-1"));
    assert!(bar.contains("from task-1"), "{bar:?}");
    assert!(!bar.contains("from t3"), "{bar:?}");
    let renamed = bar_with_parent_name(&mut app, Some("task-9"));
    assert!(renamed.contains("from task-9"), "{renamed:?}");
}

#[tokio::test]
async fn the_title_falls_back_to_the_parents_address_with_no_name_or_an_empty_one() {
    let mut app = single();
    assert!(bar_with_parent_name(&mut app, None).contains("from t3"));
    let mut app = single();
    let bar = bar_with_parent_name(&mut app, Some(""));
    assert!(bar.contains("from t3"), "{bar:?}");
}

#[tokio::test]
async fn the_title_shows_the_status_the_row_shows() {
    let mut app = single();
    let mut terms: Vec<_> = app.view.inventory.terminals().values().cloned().collect();
    for term in terms.iter_mut().filter(|t| t.address == "t5") {
        // A finished worker with a completion nobody has seen.
        term.status.as_mut().unwrap().state = "done".into();
        term.turn = 5;
        term.labels.insert("herdr.seen".into(), "0".into());
    }
    app.view.inventory_mut().replace(3, terms);
    app.focused = Some("t3".into());
    app.refresh_projection();
    app.open_worker_popup("t5".into());
    let screen = screen_lines(&draw_to(&mut app, 120, 40));
    let bar = screen
        .into_iter()
        .find(|line| line.contains("↗ keep"))
        .expect("a title bar");
    assert!(bar.contains("idle") && !bar.contains("done"), "{bar:?}");
}
