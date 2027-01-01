//! The worktree actions on a space that holds terminals of both the main
//! checkout and a linked worktree: they act on the checkout the space's row
//! stands for, its first terminal's, whichever terminal has the focus.
use super::branch_probe_support::{next_reply, publish, serve, workspace_menu};
use super::sidebar_tab_rows_worktree::in_checkout;
use super::waiting::waiting_app;
use super::worktree::{WORKTREE_METHODS, settle};
use super::worktree_remove_fixture::{LINKED, REPO, RemoveAnswers, serve_answers};
use super::*;
use crate::chrome::worktree::WorktreeOverlay;
use crate::input::KeybindAction as A;
use crate::sidebar::fixture::term;
use serde_json::Value;
use std::sync::Arc;
use tokio::sync::mpsc;

/// Every focus, with the checkout facts from the client's probe (`false`) and
/// from the core's own `repository` (`true`).
const CASES: [(bool, &str); 4] = [(false, "t1"), (false, "t2"), (true, "t1"), (true, "t2")];

/// One space: its first terminal `t1` in `first`, its second tab `t2` in
/// `second`. The recorded requests start empty.
async fn mixed_space(
    first: &str,
    second: &str,
    (core_facts, focused): (bool, &str),
) -> (App, mpsc::Receiver<Value>, tokio::task::JoinHandle<()>) {
    let (mut app, rpc_rx) = waiting_app();
    let (requests, mut recorded) = mpsc::channel(64);
    let answers = serve_answers(Arc::new(RemoveAnswers::new()));
    let serve = serve(rpc_rx, requests, WORKTREE_METHODS, answers);
    let terms = [("t1", first), ("t2", second)].map(|(id, cwd)| {
        let mut t = term(id);
        t.cwd = cwd.into();
        t.labels.insert("herdr.space".into(), "mixed".into());
        t.labels.insert("herdr.tab".into(), format!("tab-{id}"));
        if !core_facts {
            return t;
        }
        let name = if cwd == LINKED { "feat-x" } else { "main" };
        in_checkout(t, "core-fake-1", name, cwd == LINKED)
    });
    publish(&mut app, terms.to_vec(), &[]);
    app.view.core.as_mut().unwrap().id = "core-fake-1".into();
    if !core_facts {
        next_reply(&mut app).await;
        next_reply(&mut app).await;
    }
    app.focused = Some(focused.into());
    app.refresh_projection();
    while recorded.try_recv().is_ok() {}
    (app, recorded, serve)
}

/// The folders the recorded `git` calls ran in.
fn git_folders(recorded: &mut mpsc::Receiver<Value>) -> Vec<String> {
    std::iter::from_fn(|| recorded.try_recv().ok())
        .filter(|req| req["params"]["argv"][0] == "git")
        .map(|req| req["params"]["argv"][2].as_str().unwrap_or("").to_owned())
        .collect()
}

#[tokio::test]
async fn the_menu_offers_the_items_of_the_checkout_the_row_stands_for() {
    let main = ["Rename", "Close", "New worktree", "Open worktree..."];
    let linked = ["Rename", "Close", "Delete worktree checkout..."];
    for case in CASES {
        let (mut app, _recorded, serve) = mixed_space(REPO, LINKED, case).await;
        assert_eq!(workspace_menu(&mut app), main, "{case:?}");
        serve.abort();
        let (mut app, _recorded, serve) = mixed_space(LINKED, REPO, case).await;
        assert_eq!(workspace_menu(&mut app), linked, "{case:?}");
        serve.abort();
    }
}

#[tokio::test]
async fn new_and_open_start_from_the_main_checkout_the_row_stands_for() {
    for case in CASES {
        for action in [A::NewWorktree, A::OpenWorktree] {
            let (mut app, mut recorded, serve) = mixed_space(REPO, LINKED, case).await;
            app.on_action(action, 120);
            assert_eq!(app.pending_actions, 1, "{action:?}, {case:?}");
            settle(&mut app).await;
            let root = match &app.worktree {
                Some(WorktreeOverlay::Create(create)) => &create.repo_root,
                Some(WorktreeOverlay::Open(open)) => &open.entries[0].path,
                _ => panic!("no overlay for {action:?}, {case:?}"),
            };
            assert_eq!(root, REPO);
            let folders = git_folders(&mut recorded);
            assert!(!folders.is_empty());
            assert!(
                folders.iter().all(|folder| folder == REPO),
                "{action:?}, {case:?}: {folders:?}"
            );
            serve.abort();
        }
    }
}

#[tokio::test]
async fn delete_targets_the_linked_worktree_the_row_stands_for() {
    for case in CASES {
        let (mut app, _recorded, serve) = mixed_space(LINKED, REPO, case).await;
        app.on_action(A::RemoveWorktree, 120);
        assert_eq!(app.pending_actions, 1, "{case:?}");
        settle(&mut app).await;
        let Some(WorktreeOverlay::Remove(remove)) = &app.worktree else {
            let notice = app.notice.as_ref().map(|n| &n.body);
            panic!("no confirmation, {case:?}: {notice:?}");
        };
        assert_eq!(remove.path, LINKED);
        assert_eq!(remove.repo_root, REPO);
        serve.abort();
    }
}

/// Deleting closes every terminal of the space, so a space in the main
/// checkout never offers it because of the terminal in front.
#[tokio::test]
async fn delete_is_refused_on_a_space_in_the_main_checkout() {
    for case in CASES {
        let (mut app, mut recorded, serve) = mixed_space(REPO, LINKED, case).await;
        app.on_action(A::RemoveWorktree, 120);
        assert_eq!(app.pending_actions, 0, "{case:?}");
        assert!(app.worktree.is_none());
        assert_eq!(
            app.notice.as_ref().map(|n| n.body.as_str()),
            Some("This workspace is not a linked worktree checkout.")
        );
        assert!(recorded.try_recv().is_err(), "nothing was sent");
        serve.abort();
    }
}

#[tokio::test]
async fn new_and_open_are_refused_on_a_space_in_a_linked_worktree() {
    for case in CASES {
        for action in [A::NewWorktree, A::OpenWorktree] {
            let (mut app, mut recorded, serve) = mixed_space(LINKED, REPO, case).await;
            app.on_action(action, 120);
            assert_eq!(app.pending_actions, 0, "{action:?}, {case:?}");
            assert_eq!(
                app.notice.as_ref().map(|n| n.body.as_str()),
                Some("New and open worktree actions start from the repo parent workspace.")
            );
            assert!(recorded.try_recv().is_err(), "nothing was sent");
            serve.abort();
        }
    }
}
