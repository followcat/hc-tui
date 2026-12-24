//! hc-tui only: default agent rows include the `status_message` token, and
//! compact agent rows end with the message. Custom `[ui.sidebar.agents]` rows
//! remain the user's.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

use super::agent_rows::agent_row;
use super::agent_tree_fixture::lines;
use super::sidebar_compact::CompactRenderContext;
use super::sidebar_compact_agent_row::{render_compact_agent_row, snapshot_agent_meta};
use super::snapshot::{ClientEndpointId, ClientShellSnapshot};
use crate::chrome::ClientShellConfig;
use hc_proto::terminal::{Status, Terminal};

const MSG: &str = "2 shells still running";

fn claude(msg: &str) -> Terminal {
    let mut term = crate::sidebar::fixture::agent("t1", "working");
    term.status = Some(Status {
        state: "working".into(),
        app: "claude-code".into(),
        msg: msg.into(),
        ..Status::default()
    });
    term.labels.insert("herdr.space".into(), "acme-shop".into());
    term
}

fn snapshot(msg: &str) -> ClientShellSnapshot {
    crate::project::project(
        &crate::sidebar::fixture::view(vec![claude(msg)], vec![]),
        Some("t1"),
    )
    .snapshot
}

/// The shell config of a user config file with `text`.
fn shell(text: &str) -> ClientShellConfig {
    let config: crate::config::Config = toml::from_str(text).unwrap();
    ClientShellConfig::from_config(&config, None, None, std::path::PathBuf::new())
}

fn panel(msg: &str, shell: &ClientShellConfig, width: u16) -> Vec<String> {
    let row = agent_row(&snapshot(msg), "t1", shell, None).expect("t1 row");
    lines(&row, shell, width)
}

#[test]
fn default_rows_show_the_message_after_the_app_name() {
    let default = shell("");
    let drawn = panel(MSG, &default, 40);
    assert_eq!(drawn.len(), 2, "{drawn:?}");
    assert_eq!(drawn[1], "   claude-code · 2 shells still running");
    // Narrow: truncated on the same lines, never an extra one.
    let narrow = panel(MSG, &default, 24);
    assert_eq!(narrow.len(), 2, "{narrow:?}");
    assert!(narrow[1].contains('…'), "{narrow:?}");
    assert!(narrow[1].chars().count() <= 24, "{narrow:?}");
    // No message: clean app name.
    assert_eq!(panel("", &default, 40)[1], "   claude-code");
}

#[test]
fn default_matches_writing_the_token_into_the_default_rows() {
    let default = shell("");
    let by_hand = shell(
        "[ui.sidebar.agents]\nrows = [['state_icon', 'machine', 'workspace', 'tab'], \
         ['agent', 'status_message']]\n",
    );
    assert_eq!(default.agents, by_hand.agents);
    assert_eq!(panel(MSG, &default, 40), panel(MSG, &by_hand, 40));
}

#[test]
fn custom_rows_win_and_are_never_rewritten() {
    let without = "[ui.sidebar.agents]\nrows = [['state_icon', 'agent']]\n";
    assert_eq!(
        panel(MSG, &shell(without), 40),
        panel("", &shell(without), 40)
    );
    let rows = "[ui.sidebar.agents]\nrows = [['agent', 'status_message']]\n";
    let drawn = panel(MSG, &shell(rows), 40);
    assert_eq!(drawn.len(), 1, "{drawn:?}");
    assert!(
        drawn[0].ends_with("claude-code · 2 shells still running"),
        "{drawn:?}"
    );
    // Per-agent rows are the user's as well.
    let by_agent = "[ui.sidebar.agents.rows_by_agent]\nclaude = [['agent']]\n";
    assert_eq!(panel(MSG, &shell(by_agent), 40).len(), 1);
    assert!(!panel(MSG, &shell(by_agent), 40)[0].contains("shells"));
}

/// The compact row of `t1`, `width` wide, as text.
fn compact_line(msg: &str, shell: &ClientShellConfig, width: u16) -> String {
    let snapshot = snapshot(msg);
    let row = agent_row(&snapshot, "t1", shell, None).expect("t1 row");
    let meta = snapshot_agent_meta(&snapshot, "t1").expect("t1 meta");
    let mut buffer = Buffer::empty(Rect::new(0, 0, width, 1));
    render_compact_agent_row(
        &mut buffer,
        Rect::new(0, 0, width, 1),
        &row,
        &ClientEndpointId::Local,
        meta,
        None,
        false,
        shell,
        CompactRenderContext::empty(),
    );
    let text = (0..width)
        .map(|x| buffer[(x, 0)].symbol())
        .collect::<String>();
    text.trim_end().to_owned()
}

#[test]
fn compact_rows_end_with_the_message() {
    let compact_default = "[ui]\ncompact_sidebar = true\n";
    let on = compact_line(MSG, &shell(compact_default), 48);
    assert_eq!(on, " acme-shop · 2 shells still running            ●");
    assert_eq!(
        compact_line("", &shell(compact_default), 48),
        " acme-shop                                     ●"
    );
}

#[test]
fn compact_rows_ignore_custom_rows_and_still_show_the_message() {
    let rows = "[ui]\ncompact_sidebar = true\n[ui.sidebar.agents]\n\
                rows = [['agent']]\n";
    assert!(compact_line(MSG, &shell(rows), 48).contains("2 shells still running"));
}
