//! What the user sees of the home folder's `~` label: the drawn sidebar and
//! the name a new workspace gets. `project_home_label_tests.rs` covers each
//! way a folder becomes a label.
use super::*;
use crate::app::creation::suggested_name;

fn home() -> String {
    let home = std::env::var("HOME").expect("HOME is set");
    home.trim_end_matches('/').to_owned()
}

/// A focused shell hc-tui started in `/srv/acme-shop`, now in `live`.
fn shell_in(live: &str) -> App {
    let mut shell = crate::sidebar::fixture::term("t1");
    shell.pid = Some(1);
    shell.cwd = "/srv/acme-shop".into();
    shell.labels.insert(
        "herdr.space".into(),
        "0123456789abcdef0123456789abcdef".into(),
    );
    shell.foreground = Some(hc_proto::terminal::Foreground {
        pid: 100,
        name: "zsh".into(),
        argv: vec!["-zsh".into()],
        cwd: live.into(),
    });
    let mut app = app_with_terms(vec![shell]);
    app.open_attach = Arc::new(|_| Box::pin(std::future::pending()));
    app.pane = pane::Pane::new(app.pane_tx.clone(), app.open_attach.clone());
    app.focused = Some("t1".into());
    app.refresh_projection();
    app
}

/// The workspace's row as drawn in the sidebar.
fn drawn_workspace(app: &mut App) -> String {
    let backend = draw_to(app, 100, 24);
    let rect = app.hit_map.workspaces[0].rect;
    screen_lines(&backend)[usize::from(rect.y)]
        .chars()
        .skip(usize::from(rect.x))
        .take(usize::from(rect.width))
        .collect()
}

fn words(row: &str) -> Vec<&str> {
    row.split_whitespace().collect()
}

#[tokio::test]
async fn the_sidebar_draws_a_tilde_for_a_workspace_in_the_home_folder() {
    let home = home();
    let name = home.rsplit('/').next().unwrap();
    for compact in [false, true] {
        let mut app = shell_in(&home);
        app.shell.compact_sidebar = compact;
        let row = drawn_workspace(&mut app);
        assert!(words(&row).contains(&"~"), "compact={compact}: {row:?}");
        assert!(!words(&row).contains(&name), "compact={compact}: {row:?}");

        let mut app = shell_in(&format!("{home}/site"));
        app.shell.compact_sidebar = compact;
        let row = drawn_workspace(&mut app);
        assert!(words(&row).contains(&"site"), "compact={compact}: {row:?}");
        assert!(!row.contains('~'), "compact={compact}: {row:?}");
    }
}

#[tokio::test]
async fn a_new_workspace_in_the_home_folder_is_named_with_a_tilde() {
    let home = home();
    let app = shell_in(&home);
    let (creation, suggested) = app.workspace_creation().unwrap();
    assert_eq!(creation.params.cwd.as_deref(), Some(home.as_str()));
    assert_eq!(suggested, "~");
    let adoption = creation.space_adoption.as_ref().unwrap();
    assert_eq!(adoption.name, "~");
    assert!(!adoption.custom_label, "the name still follows the folder");
}

#[test]
fn the_suggested_name_is_a_tilde_only_for_the_home_folder() {
    let home = home();
    assert_eq!(suggested_name(&home), "~");
    assert_eq!(suggested_name(&format!("{home}/")), "~");
    assert_eq!(suggested_name(&format!("{home}/site")), "site");
    assert_eq!(suggested_name(&format!("{home}-old/shop")), "shop");
}
