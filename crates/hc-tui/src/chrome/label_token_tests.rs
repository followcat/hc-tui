//! Custom `$name` tokens of the sidebar rows show terminal labels.

use ratatui::style::Color;

use super::agent_rows::agent_row;
use super::agent_tree_fixture::{buffer, lines};
use super::sidebar_render::workspace_rows;
use super::snapshot::ClientShellSnapshot;
use super::tokens::ResolvedTokenKind;
use crate::chrome::ClientShellConfig;
use hc_proto::terminal::Terminal;

const ROWS: &str = "[ui.sidebar.agents]\nrows = [['agent', '$tag']]\n\
                    [ui.sidebar.spaces]\nrows = [['workspace'], ['$account', '$tag']]\n";

/// An agent of the `acme-shop` workspace with `labels`.
fn labeled(address: &str, labels: &[(&str, &str)]) -> Terminal {
    let mut term = crate::sidebar::fixture::agent(address, "working");
    term.status.as_mut().unwrap().app = "claude-code".into();
    for (name, value) in [("herdr.space", "acme-shop")].iter().chain(labels) {
        term.labels.insert((*name).into(), (*value).into());
    }
    term
}

fn snapshot(terms: Vec<Terminal>, selected: &str) -> ClientShellSnapshot {
    crate::project::project(
        &crate::sidebar::fixture::view(terms, vec![]),
        Some(selected),
    )
    .snapshot
}

fn shell(text: &str) -> ClientShellConfig {
    let config: crate::config::Config = toml::from_str(text).unwrap();
    ClientShellConfig::from_config(&config, None, None, std::path::PathBuf::new())
}

/// The lines of the agent row of `t1` when its `tag` label is `tag`.
fn agent_lines(tag: &str) -> Vec<String> {
    let shell = shell(ROWS);
    let snapshot = snapshot(vec![labeled("t1", &[("tag", tag)])], "t1");
    let row = agent_row(&snapshot, "t1", &shell, None).expect("t1 row");
    lines(&row, &shell, 40)
        .iter()
        .map(|line| line.trim().to_owned())
        .collect()
}

/// The token texts of the only workspace's rows.
fn workspace_texts(terms: Vec<Terminal>, selected: &str) -> Vec<Vec<String>> {
    let snapshot = snapshot(terms, selected);
    assert_eq!(snapshot.workspaces.len(), 1);
    let workspace = &snapshot.workspaces[0];
    workspace_rows(
        workspace,
        workspace.agent_status,
        false,
        &shell(ROWS).spaces,
    )
    .iter()
    .map(|row| {
        row.iter()
            .filter_map(|token| match &token.kind {
                ResolvedTokenKind::Workspace(text) | ResolvedTokenKind::Custom(text) => {
                    Some(text.clone())
                }
                _ => None,
            })
            .collect()
    })
    .collect()
}

#[test]
fn an_agent_row_shows_its_terminals_label() {
    assert_eq!(agent_lines("review"), ["claude-code · review"]);
}

#[test]
fn a_blank_label_leaves_no_trace_and_escapes_never_reach_the_row() {
    for blank in ["", "  ", "\x1b[0m"] {
        assert_eq!(agent_lines(blank), ["claude-code"], "{blank:?}");
    }
    assert_eq!(
        agent_lines("\x1b[31mred\x1b[0m\nmore"),
        ["claude-code · red"]
    );
}

#[test]
fn a_rule_colours_the_label_by_its_value() {
    let shell = shell(
        "[ui.sidebar.agents]\nrows = [[{ token = '$tag', \
         rules = [{ equals = 'review', fg = '#e6c384' }] }]]\n",
    );
    let snapshot = snapshot(vec![labeled("t1", &[("tag", "review")])], "t1");
    let row = agent_row(&snapshot, "t1", &shell, None).expect("t1 row");
    let cells = buffer(&row, &shell, 40);
    let x = (0..40).find(|x| cells[(*x, 0)].symbol() == "r").unwrap();
    assert_eq!(cells[(x, 0)].fg, Color::Rgb(0xe6, 0xc3, 0x84));
}

#[test]
fn a_workspace_row_prefers_the_selected_terminal_then_the_first_labelled() {
    let terms = || {
        vec![
            labeled("t1", &[("account", "work")]),
            labeled("t2", &[("tag", "todo")]),
            labeled("t3", &[("tag", "review")]),
        ]
    };
    // Each token falls back on its own: t3 has no `account`.
    assert_eq!(
        workspace_texts(terms(), "t3"),
        [vec!["acme-shop"], vec!["work", "review"]]
    );
    assert_eq!(
        workspace_texts(terms(), "t1"),
        [vec!["acme-shop"], vec!["work", "todo"]]
    );
}

#[test]
fn a_workspace_without_labels_draws_no_token_row() {
    assert_eq!(
        workspace_texts(vec![labeled("t1", &[])], "t1"),
        [["acme-shop"]]
    );
}
