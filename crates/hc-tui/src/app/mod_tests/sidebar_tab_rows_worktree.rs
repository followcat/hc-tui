//! hc-tui only: `[ui] workspace_tab_rows` next to linked-worktree nesting in
//! the expanded sidebar, on the local machine and on a remote one.
use super::endpoint_nav::{app_multi, pending_attach};
use super::sidebar_tab_rows::tabbed;
use super::*;
use crate::sidebar::fixture::machine;
use hc_proto::terminal::{Checkout, RepositoryFacts, Terminal};

/// `tabbed` in a checkout of the repository `acme-shop`: the main one, or
/// a linked worktree named `checkout`.
fn in_checkout(mut term: Terminal, core: &str, checkout: &str, linked: bool) -> Terminal {
    term.repository = Some(RepositoryFacts {
        core_id: core.into(),
        cwd: format!("/home/user/{checkout}"),
        state: "ready".into(),
        auto_label: None,
        checkout: Some(Checkout {
            repository_key: "acme-shop".into(),
            checkout_key: checkout.into(),
            repo_name: "acme-shop".into(),
            checkout_name: checkout.into(),
            repo_root: "/home/user/acme-shop".into(),
            is_linked_worktree: linked,
            is_bare: false,
        }),
        branch: None,
        ahead_behind: None,
    });
    term
}

/// One machine's group: `main` (tabs `dev`, `docs`) with linked worktrees
/// `wt-a` (tabs `dev`, `test`) and `wt-b` (one tab `dev` holding two
/// agents). The tab name `dev` repeats in every checkout.
fn group(core: &str, prefix: &str) -> Vec<Terminal> {
    let mut terms = Vec::new();
    let mut add = |n: &str, space: &str, tab: &str, status: &str, linked: bool| {
        let term = tabbed(&format!("{prefix}{n}"), space, tab, Some(status));
        terms.push(in_checkout(term, core, space, linked));
    };
    add("p1", "main", "dev", "working", false);
    add("p2", "main", "docs", "idle", false);
    add("a1", "wt-a", "dev", "working", true);
    add("a2", "wt-a", "test", "blocked", true);
    add("b1", "wt-b", "dev", "working", true);
    add("b2", "wt-b", "dev", "done", true);
    terms
}

pub(super) fn worktree_app(enabled: bool) -> App {
    let mut terms = group("id-local", "");
    terms.extend(group("id-host-a", "host-a/"));
    let mut app = app_multi(terms, vec![machine("host-a", "connected")]);
    pending_attach(&mut app);
    app.shell.status_indicators = crate::config::StatusIndicatorStyle::Symbols;
    app.shell.workspace_tab_rows = enabled;
    app.focused = Some("p1".into());
    app.refresh_projection();
    app
}

/// Tall enough that the whole tree fits the sidebar.
const H: u16 = 50;

fn lines(app: &mut App) -> Vec<String> {
    let backend = draw_to(app, 100, H);
    screen_lines(&backend)
        .into_iter()
        .map(|line| {
            line.chars()
                .take(26)
                .collect::<String>()
                .trim_end()
                .to_owned()
        })
        .collect()
}

#[tokio::test]
async fn tab_rows_nest_under_linked_worktrees_on_each_machine() {
    let mut app = worktree_app(true);
    let lines = lines(&mut app);
    let group = |header: &str, badge: &str| {
        [
            format!(" ▾ {header:<21}{badge}│"),
            "   ◐ main               ▾│".to_owned(),
            "     │ ├ ◐ dev           │".to_owned(),
            "     │ └ ○ docs          │".to_owned(),
            "     ├─ × wt-a           │".to_owned(),
            "     │    ├ ◐ dev        │".to_owned(),
            "     │    └ × test       │".to_owned(),
            "     └─ ◐ wt-b           │".to_owned(),
            "          └ ◐ dev        │".to_owned(),
            "            ├ ◐ n-b1     │".to_owned(),
            "            └ ○ n-b2     │".to_owned(),
        ]
    };
    assert_eq!(lines[2..13], group("Local", " "));
    assert_eq!(lines[13..24], group("host-a", "●"));
}

#[tokio::test]
async fn a_workspace_without_a_worktree_below_it_keeps_the_plain_connectors() {
    let mut app = worktree_app(true);
    // Fold wt-a and wt-b away: nothing is listed below `main` any more.
    let key = snapshot_of(&app, &ClientEndpointId::Local).workspaces[0]
        .worktree
        .as_ref()
        .unwrap()
        .key
        .clone();
    app.shell_state.collapsed_groups.insert(key);
    app.focused = Some("p1".into());
    app.refresh_projection();
    let lines = lines(&mut app);
    assert_eq!(
        lines[3..6],
        [
            "   × main               ▸│",
            "     ├ ◐ dev             │",
            "     └ ○ docs            │",
        ]
    );
}

fn snapshot_of<'a>(
    app: &'a App,
    endpoint: &ClientEndpointId,
) -> &'a crate::chrome::snapshot::ClientShellSnapshot {
    app.projection
        .endpoints
        .iter()
        .find(|e| &e.endpoint_id == endpoint)
        .and_then(|e| e.snapshot.as_deref())
        .unwrap()
}
