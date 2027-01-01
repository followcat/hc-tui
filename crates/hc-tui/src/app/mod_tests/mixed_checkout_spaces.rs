//! A space can hold terminals of several checkouts of one repository. Its
//! place in the sidebar, and what its worktree actions act on, come from its
//! first terminal (the Herdr app's `place`), so moving the focus between its
//! terminals never moves a row.
use super::agent_fixtures::press;
use super::branch_probe_support::{Answers, METHODS, next_reply, publish, ran, serve};
use super::sidebar_tab_rows_worktree::in_checkout;
use super::waiting::waiting_app;
use super::workspace_drag::release;
use super::*;
use crate::input::KeybindAction as A;
use crate::sidebar::fixture::term;
use hc_proto::terminal::Terminal;
use std::sync::Arc;
use tokio::sync::mpsc;

const REPO: &str = "/home/user/acme-shop";

/// One machine's spaces, as `(terminal, space, tab, checkout)`. `main` is the
/// main checkout, `notes` no repository, any other a linked worktree.
/// `mixed` starts in the main checkout and `tree` in a linked one; each also
/// holds the other kind, as a second tab and as a split of the first.
const SPACES: &[(&str, &str, &str, &str)] = &[
    ("m1", "mixed", "m-a", "main"),
    ("m2", "mixed", "m-a", "feat-x"),
    ("m3", "mixed", "m-b", "feat-y"),
    ("r1", "report", "r-a", "main"),
    ("t1", "tree", "t-a", "feat-x"),
    ("t2", "tree", "t-a", "main"),
    ("t3", "tree", "t-b", "main"),
    ("n1", "plain", "n-a", "notes"),
    ("n2", "plain", "n-b", "feat-y"),
];

/// Every row in order, and whether it is listed under the main checkout.
const ROWS: [(&str, bool); 4] = [
    ("mixed", false),
    ("report", false),
    ("tree", true),
    ("plain", false),
];

/// Folders the probe asks about per machine.
const FOLDERS: usize = 4;

/// Where the checkout facts come from: the client's probe on official `hc`,
/// or the core's own `repository`.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Facts {
    Probe,
    Core,
}

fn folder(checkout: &str) -> String {
    match checkout {
        "main" => REPO.to_owned(),
        "notes" => "/home/user/notes".to_owned(),
        linked => format!("/home/user/worktrees/{linked}"),
    }
}

fn terminals(prefix: &str, facts: Facts) -> Vec<Terminal> {
    SPACES
        .iter()
        .map(|(id, space, tab, checkout)| {
            let mut t = term(&format!("{prefix}{id}"));
            t.cwd = folder(checkout);
            t.labels.insert("herdr.space".into(), (*space).into());
            t.labels.insert("herdr.tab".into(), (*tab).into());
            if facts == Facts::Probe {
                return t;
            }
            let core = format!("id-{prefix}");
            let mut t = in_checkout(t, &core, checkout, !matches!(*checkout, "main" | "notes"));
            let repository = t.repository.as_mut().unwrap();
            if *checkout == "notes" {
                repository.checkout = None;
            } else {
                repository.branch = Some((*checkout).into());
            }
            t
        })
        .collect()
}

/// `git rev-parse` in one of the folders above.
pub(super) fn git() -> Answers {
    Arc::new(|req| {
        let cwd = req["params"]["argv"][2].as_str().unwrap_or("");
        if req["params"]["argv"][3] != "rev-parse" {
            return ran(128, false, "", "fatal: no upstream configured");
        }
        if cwd == REPO {
            let out = format!("{REPO}\n{REPO}/.git\n{REPO}/.git\nmain\n");
            return ran(0, false, &out, "");
        }
        match cwd.strip_prefix("/home/user/worktrees/") {
            Some(name) => {
                let out = format!("{cwd}\n{REPO}/.git/worktrees/{name}\n{REPO}/.git\n{name}\n");
                ran(0, false, &out, "")
            }
            None => ran(128, false, "", "fatal: not a git repository"),
        }
    })
}

/// `SPACES` on this machine and on `host-a`, every checkout known.
async fn mixed_app(facts: Facts) -> (App, tokio::task::JoinHandle<()>) {
    let (mut app, rpc_rx) = waiting_app();
    let (requests, mut recorded) = mpsc::channel(256);
    let serve = serve(rpc_rx, requests, METHODS, git());
    tokio::spawn(async move { while recorded.recv().await.is_some() {} });
    let mut terms = terminals("", facts);
    terms.extend(terminals("host-a/", facts));
    publish(&mut app, terms, &[]);
    if facts == Facts::Probe {
        for _ in 0..2 * FOLDERS {
            next_reply(&mut app).await;
        }
    }
    (app, serve)
}

/// Moves the focus the way the event loop leaves it: the projection is
/// rebuilt for the new terminal, the probe's answers laid over it.
fn focus(app: &mut App, terminal: Option<&str>) {
    app.focused = terminal.map(str::to_owned);
    app.refresh_projection();
}

fn endpoints() -> [(ClientEndpointId, &'static str); 2] {
    [
        (ClientEndpointId::Local, ""),
        (ClientEndpointId::Remote("host-a".into()), "host-a/"),
    ]
}

/// The space rows on screen for `endpoint`: name, and whether a tree
/// connector hangs the row below another.
fn rows(app: &mut App, endpoint: &ClientEndpointId) -> Vec<(String, bool)> {
    let screen = screen_lines(&draw_to(app, 120, 70));
    let hits = app.hit_map.workspaces.iter();
    hits.filter(|hit| hit.endpoint_id == *endpoint)
        .map(|hit| {
            let line = screen[hit.rect.y as usize].chars().take(26);
            let line = line.collect::<String>();
            let space = hit.workspace_id.rsplit(':').next().unwrap().to_owned();
            (space, line.contains(['├', '└']))
        })
        .collect()
}

fn expected() -> Vec<(String, bool)> {
    ROWS.map(|(space, nested)| (space.to_owned(), nested))
        .to_vec()
}

/// No focus, then each terminal of both machines.
fn focuses() -> Vec<Option<String>> {
    let mut all = vec![None];
    for (_, prefix) in endpoints() {
        all.extend(SPACES.iter().map(|(id, ..)| Some(format!("{prefix}{id}"))));
    }
    all
}

#[tokio::test]
async fn focus_never_moves_a_space_in_the_sidebar() {
    for facts in [Facts::Probe, Facts::Core] {
        let (mut app, serve) = mixed_app(facts).await;
        for compact in [false, true] {
            app.shell.compact_sidebar = compact;
            for focused in focuses() {
                focus(&mut app, focused.as_deref());
                for (endpoint, _) in endpoints() {
                    assert_eq!(
                        rows(&mut app, &endpoint),
                        expected(),
                        "{facts:?}, compact {compact}, {endpoint:?}, focus on {focused:?}"
                    );
                }
            }
        }
        serve.abort();
    }
}

#[tokio::test]
async fn clicking_another_space_leaves_every_row_where_it_was() {
    for facts in [Facts::Probe, Facts::Core] {
        let (mut app, serve) = mixed_app(facts).await;
        for (endpoint, prefix) in endpoints() {
            // On the linked worktree's tab of a space in the main checkout.
            focus(&mut app, Some(&format!("{prefix}m3")));
            let before = rows(&mut app, &endpoint);
            let hit = app
                .hit_map
                .workspaces
                .iter()
                .find(|hit| hit.endpoint_id == endpoint && hit.workspace_id.ends_with(":report"))
                .expect("a row for the other space")
                .rect;
            press(&mut app, hit);
            release(&mut app, (hit.x, hit.y));
            assert_eq!(app.focused, Some(format!("{prefix}r1")), "{facts:?}");
            assert_eq!(rows(&mut app, &endpoint), before, "{facts:?}, {endpoint:?}");
        }
        serve.abort();
    }
}

#[tokio::test]
async fn next_and_previous_space_do_not_depend_on_the_focused_terminal() {
    for facts in [Facts::Probe, Facts::Core] {
        let (mut app, serve) = mixed_app(facts).await;
        for (id, space, ..) in SPACES {
            let at = ROWS.iter().position(|(name, _)| name == space).unwrap();
            // The row below, or the first one of the next machine; the row
            // above, or the last one of the machine before it.
            let below = ROWS[(at + 1) % ROWS.len()].0;
            let above = ROWS[(at + ROWS.len() - 1) % ROWS.len()].0;
            for (action, wanted) in [(A::NextWorkspace, below), (A::PreviousWorkspace, above)] {
                focus(&mut app, Some(id));
                app.on_action(action, 120);
                let landed = app.projection.snapshot.focused_workspace_id.clone();
                assert!(
                    landed.as_deref().unwrap().ends_with(&format!(":{wanted}")),
                    "{facts:?}, {action:?} from {id}: {landed:?}, not {wanted}"
                );
            }
        }
        serve.abort();
    }
}

/// The branch of `space` on this machine.
fn branch(app: &App, space: &str) -> Option<String> {
    let snapshot = app
        .projection
        .endpoints
        .iter()
        .find(|e| e.endpoint_id == ClientEndpointId::Local)
        .and_then(|e| e.snapshot.as_deref())
        .unwrap();
    let workspace = snapshot
        .workspaces
        .iter()
        .find(|w| w.workspace_id.ends_with(&format!(":{space}")));
    workspace.unwrap().branch.clone()
}

#[tokio::test]
async fn the_branch_follows_the_focus_except_on_a_linked_worktrees_row() {
    for facts in [Facts::Probe, Facts::Core] {
        let (mut app, serve) = mixed_app(facts).await;
        for (focused, mixed, tree) in [
            (None, "main", "feat-x"),
            (Some("m1"), "main", "feat-x"),
            (Some("m2"), "feat-x", "feat-x"),
            (Some("m3"), "feat-y", "feat-x"),
            (Some("r1"), "main", "feat-x"),
            (Some("t1"), "main", "feat-x"),
            (Some("t2"), "main", "feat-x"),
            (Some("t3"), "main", "feat-x"),
        ] {
            focus(&mut app, focused);
            assert_eq!(
                branch(&app, "mixed").as_deref(),
                Some(mixed),
                "{facts:?}, focus on {focused:?}"
            );
            assert_eq!(
                branch(&app, "tree").as_deref(),
                Some(tree),
                "{facts:?}, focus on {focused:?}"
            );
        }
        serve.abort();
    }
}

/// The first terminal is the first one on screen: reordering the tabs in the
/// shared layout puts another terminal first, and the row goes with it.
#[tokio::test]
async fn the_first_terminal_is_the_one_in_the_first_tab_on_screen() {
    for facts in [Facts::Probe, Facts::Core] {
        let (mut app, serve) = mixed_app(facts).await;
        let snapshot = &app.projection.endpoints[0].snapshot.as_deref().unwrap();
        let tabs = snapshot.tabs.iter();
        let mut order: Vec<String> = tabs
            .filter(|tab| tab.workspace_id.ends_with(":tree"))
            .map(|tab| tab.tab_id.clone())
            .collect();
        order.reverse();
        let tree = snapshot
            .workspaces
            .iter()
            .find(|w| w.workspace_id.ends_with(":tree"));
        let key = crate::project::layout_key(None, &tree.unwrap().workspace_id);
        set_layout(
            &mut app,
            serde_json::json!({ "schema": 1, "order": { key: order } }),
        );
        for focused in [None, Some("t1"), Some("t2"), Some("t3"), Some("m3")] {
            focus(&mut app, focused);
            assert!(
                rows(&mut app, &ClientEndpointId::Local).contains(&("tree".into(), false)),
                "{facts:?}, focus on {focused:?}"
            );
        }
        serve.abort();
    }
}

/// Two spaces: one in the main checkout, one whose first terminal is in
/// `first` and whose second tab is in `second`.
fn pair(first: &str, second: &str) -> Vec<Terminal> {
    [
        ("t1", "top", "main"),
        ("t2", "side", first),
        ("t3", "side", second),
    ]
    .map(|(id, space, checkout)| {
        let mut t = term(id);
        t.cwd = folder(checkout);
        t.labels.insert("herdr.space".into(), space.into());
        t.labels.insert("herdr.tab".into(), format!("tab-{id}"));
        t
    })
    .to_vec()
}

/// Lays `value` down as the shared layout document.
fn set_layout(app: &mut App, value: serde_json::Value) {
    let document = hc_proto::watch::Document {
        value,
        version: 3,
        ..Default::default()
    };
    let documents = app.view.documents_mut();
    documents.insert(crate::app::shared::key(), Arc::new(document));
}

#[tokio::test]
async fn an_unnamed_worktree_row_keeps_its_own_branch_as_its_name() {
    let (mut app, rpc_rx) = waiting_app();
    let (requests, _recorded) = mpsc::channel(64);
    let serve = serve(rpc_rx, requests, METHODS, git());
    publish(&mut app, pair("feat-x", "main"), &[]);
    next_reply(&mut app).await;
    next_reply(&mut app).await;
    // `side` kept the name hc-tui suggested for it.
    let key = crate::project::layout_key(None, "space:4:side");
    let adoption = serde_json::json!({
        "machine": null, "space": "side", "tabs": {}, "name": "feat-x", "custom_label": false,
    });
    set_layout(
        &mut app,
        serde_json::json!({ "schema": 1, "adoptions": { key: adoption } }),
    );
    for focused in ["t1", "t2", "t3"] {
        focus(&mut app, Some(focused));
        let screen = screen_lines(&draw_to(&mut app, 120, 40)).join("\n");
        assert!(
            screen.contains("└─ · feat-x"),
            "focus on {focused}:\n{screen}"
        );
    }
    serve.abort();
}

#[tokio::test]
async fn a_space_moves_when_its_first_terminal_changes_checkout() {
    let (mut app, rpc_rx) = waiting_app();
    let (requests, _recorded) = mpsc::channel(64);
    let serve = serve(rpc_rx, requests, METHODS, git());
    let nested = |app: &mut App| {
        let rows = rows(app, &ClientEndpointId::Local);
        rows.iter().map(|(_, nested)| *nested).collect::<Vec<_>>()
    };
    publish(&mut app, pair("main", "feat-x"), &[]);
    next_reply(&mut app).await;
    next_reply(&mut app).await;
    focus(&mut app, Some("t1"));
    assert_eq!(nested(&mut app), [false, false]);
    // Its first terminal goes to a linked worktree: the row goes along,
    // though another terminal has the focus.
    publish(&mut app, pair("feat-y", "feat-x"), &[]);
    next_reply(&mut app).await;
    assert_eq!(nested(&mut app), [false, true]);
    // That terminal closes: the space stands for its next one.
    let mut left = pair("feat-y", "main");
    left.remove(1);
    publish(&mut app, left, &[]);
    next_reply(&mut app).await;
    assert_eq!(nested(&mut app), [false, false]);
    serve.abort();
}
