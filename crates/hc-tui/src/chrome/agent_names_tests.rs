//! A hidden worker's own name in its agent row: the slot it takes, in every
//! panel mode, and the titles an unnamed worker keeps.

use crate::chrome::agent_tree_fixture::{
    agent_rows, config, config_with_row, lines, plan_terminals, row, worker,
};
use crate::chrome::snapshot::ClientShellSnapshot;
use crate::config::AgentPanelSortConfig::{Priority, Spaces};
use crate::config::AgentSidebarToken;
use crate::project::project;
use crate::sidebar::fixture::view;
use hc_proto::terminal::Terminal;

#[rustfmt::skip]
fn snapshot(terms: Vec<Terminal>) -> ClientShellSnapshot {
    project(&view(terms, vec![]), Some("t1")).snapshot
}

#[rustfmt::skip]
fn first_line(snapshot: &ClientShellSnapshot, tokens: Vec<AgentSidebarToken>, pane: &str, width: u16) -> String {
    let shell = config_with_row(Spaces, tokens);
    let rows = agent_rows(snapshot, &shell);
    lines(row(&rows, pane), &shell, width).remove(0)
}

#[rustfmt::skip]
#[test]
fn a_workers_row_reads_its_own_name_in_every_panel_mode() {
    let snapshot = snapshot(plan_terminals());
    for (sort, nested) in [(Spaces, true), (Priority, false)] {
        let shell = config(sort);
        let rows = agent_rows(&snapshot, &shell);
        for (pane, name) in [("t2", "task-1"), ("t3", "task-1a"), ("t4", "task-2")] {
            let row = row(&rows, pane);
            let first = lines(row, &shell, 40).remove(0);
            let label = first.trim_end_matches([' ', '▾']);
            assert!(label.ends_with(name), "{sort:?}: {first:?}");
            assert!(!first.contains("acme-shop"), "{sort:?}: {first:?}");
            assert_eq!(row.depth() > 0, nested, "{sort:?} {pane}");
        }
        assert!(lines(row(&rows, "t1"), &shell, 40)[0].trim_end_matches([' ', '▾']).ends_with("acme-shop"));
    }

    // A reporter stays on the second line; `helper` has none, so its name is
    // not repeated and the row is one line.
    let shell = config(Spaces);
    let rows = agent_rows(&snapshot, &shell);
    let task = lines(row(&rows, "t2"), &shell, 40);
    assert_eq!(task[1].trim_start_matches([' ', '│']), "codex");
    let helper = lines(row(&rows, "t5"), &shell, 40);
    assert_eq!(helper.len(), 1, "{helper:?}");
    assert!(helper[0].ends_with("helper"), "{helper:?}");
}

/// `t6`, a worker of `t1` with no name, a reported title and a terminal
/// title; the parent has a tab of its own named `main`.
#[rustfmt::skip]
fn unnamed_worker_terminals() -> Vec<Terminal> {
    let mut terms = plan_terminals();
    terms[0].labels.insert("herdr.tab".into(), "main".into());
    let mut unnamed = worker(("t6", "x"), "t1", Some("working"), "codex", 5);
    unnamed.name = None;
    unnamed.status.as_mut().expect("reporter").title = "fix the build".into();
    unnamed.title = "zsh".into();
    terms.push(unnamed);
    terms
}

#[rustfmt::skip]
#[test]
fn an_unnamed_worker_shows_its_address_in_the_workspace_slot_and_its_titles_elsewhere() {
    use AgentSidebarToken::*;
    let snapshot = snapshot(unnamed_worker_terminals());
    let first = |pane, tokens| first_line(&snapshot, tokens, pane, 60);
    let default_rows = first("t6", vec![StateIcon, Workspace, Tab, Pane]);
    assert!(default_rows.ends_with("t6 · fix the build"), "{default_rows:?}");
    assert!(!first("t2", vec![StateIcon, Workspace, Tab]).contains("main"));
    assert!(first("t1", vec![StateIcon, Workspace, Tab]).trim_end_matches([' ', '▾']).ends_with("acme-shop · main"));
}
