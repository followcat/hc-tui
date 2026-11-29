//! The connectors a nested row draws: `├` for a child with a sibling below,
//! `└` for the last one, `│` to carry a branch past a deeper child, on the
//! first line and on the later ones.

use super::{AgentRow, PanelRow, panel_rows};
use crate::chrome::agent_tree_fixture::{NEST, config, lines, plan_terminals, worker};
use crate::config::AgentPanelSortConfig::Spaces;
use crate::project::project_with_options;
use crate::sidebar::fixture::{agent, view};
use hc_proto::terminal::Terminal;

/// The drawn lines of every agent row of the grouped panel, by pane id.
fn drawn(terms: Vec<Terminal>) -> Vec<(String, Vec<String>)> {
    let snapshot = project_with_options(&view(terms, vec![]), Some("t1"), NEST).snapshot;
    let shell = config(Spaces, true);
    panel_rows(&snapshot, &shell, &Default::default())
        .into_iter()
        .filter_map(|row| match row {
            PanelRow::Agent(row) => Some((row.pane_id.clone(), lines(&row, &shell, 40))),
            PanelRow::Space { .. } => None,
        })
        .collect()
}

/// The first `n` cells of `line`.
fn head(line: &str, n: usize) -> String {
    line.chars().take(n).collect()
}

fn lines_of<'a>(rows: &'a [(String, Vec<String>)], pane: &str) -> &'a [String] {
    &rows
        .iter()
        .find(|(id, _)| id == pane)
        .unwrap_or_else(|| panic!("no row for {pane}"))
        .1
}

#[test]
fn a_child_with_a_sibling_below_draws_a_tee_and_the_last_one_an_elbow() {
    let rows = drawn(plan_terminals());
    // First lines: the margin, the outer levels, then the row's own.
    assert_eq!(head(&lines_of(&rows, "t1")[0], 3), " ● ", "plan is flat");
    assert_eq!(head(&lines_of(&rows, "t2")[0], 3), " ├ ", "task-1");
    assert_eq!(head(&lines_of(&rows, "t3")[0], 4), " │ └", "task-1a");
    assert_eq!(head(&lines_of(&rows, "t4")[0], 3), " ├ ", "task-2");
    assert_eq!(head(&lines_of(&rows, "t5")[0], 3), " └ ", "helper");
}

#[test]
fn a_later_line_carries_every_level_that_continues_and_the_text_does_not_move() {
    let rows = drawn(plan_terminals());
    // Second lines: `│` for each level with a sibling below, the row's own
    // level included, then the two blanks that put the text under the name.
    assert_eq!(lines_of(&rows, "t2")[1], " │   codex", "task-1");
    assert_eq!(lines_of(&rows, "t3")[1], " │     codex", "task-1a");
    assert_eq!(lines_of(&rows, "t4")[1], " │   codex", "task-2");
    // `plan` is flat: today's three-cell indent.
    assert_eq!(lines_of(&rows, "t1")[1], "   claude");
    // `helper` has no reporter, so it is one line.
    assert_eq!(lines_of(&rows, "t5").len(), 1);
}

#[test]
fn the_second_line_of_a_last_child_has_no_connector() {
    let mut terms = plan_terminals();
    // The last child, `task-2`, now has a reporter and no `helper` follows.
    terms.truncate(4);
    let rows = drawn(terms);
    assert_eq!(head(&lines_of(&rows, "t4")[0], 3), " └ ", "task-2");
    assert_eq!(lines_of(&rows, "t4")[1], "     codex");
    assert!(!lines_of(&rows, "t4")[1].contains('│'));
}

#[test]
fn a_connector_never_continues_from_one_space_into_the_next() {
    let space = |address: &str, name: &str| {
        let mut parent = agent(address, "working");
        parent.name = Some(name.into());
        parent.labels.insert("herdr.space".into(), name.into());
        parent
    };
    // `a` ends its group with a child that has a reporter; the group of `b`
    // follows with a child of its own.
    let rows = drawn(vec![
        space("t1", "a"),
        worker(("t2", "w-a"), "t1", Some("working"), "codex", 1),
        space("t3", "b"),
        worker(("t4", "w-b"), "t3", Some("working"), "codex", 1),
    ]);
    assert_eq!(head(&lines_of(&rows, "t2")[0], 3), " └ ", "last of a");
    assert_eq!(lines_of(&rows, "t2")[1], "     codex");
    assert_eq!(head(&lines_of(&rows, "t4")[0], 3), " └ ", "last of b");
}

#[test]
fn the_row_carries_one_level_per_depth() {
    let snapshot = project_with_options(&view(plan_terminals(), vec![]), Some("t1"), NEST).snapshot;
    let shell = config(Spaces, true);
    let levels = panel_rows(&snapshot, &shell, &Default::default())
        .into_iter()
        .filter_map(|row| match row {
            PanelRow::Agent(AgentRow {
                pane_id, levels, ..
            }) => Some((pane_id, levels)),
            PanelRow::Space { .. } => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(
        levels,
        [
            ("t1".to_owned(), vec![]),
            ("t2".to_owned(), vec![true]),
            ("t3".to_owned(), vec![true, false]),
            ("t4".to_owned(), vec![true]),
            ("t5".to_owned(), vec![false]),
        ]
    );
}

/// The cells of an ordinary two-line row, drawn into an empty buffer: its
/// indent on the later line carries no style at all, as before nesting
/// existed, so setting-off output is unchanged cell for cell.
#[test]
fn an_ordinary_rows_indent_cells_carry_no_style() {
    use crate::chrome::agents::render_agent_row;
    use ratatui::{buffer::Buffer, layout::Rect, style::Color};
    let snapshot = project_with_options(&view(plan_terminals(), vec![]), Some("t1"), NEST).snapshot;
    let shell = config(Spaces, true);
    let row = panel_rows(&snapshot, &shell, &Default::default())
        .into_iter()
        .find_map(|row| match row {
            PanelRow::Agent(row) if row.pane_id == "t1" => Some(row),
            _ => None,
        })
        .expect("the plan row");
    assert!(row.levels.is_empty() && row.rows.len() == 2);
    let mut buffer = Buffer::empty(Rect::new(0, 0, 40, 2));
    render_agent_row(&mut buffer, Rect::new(0, 0, 40, 2), &row, &shell);
    for (x, y) in [(0, 0), (0, 1), (1, 1), (2, 1)] {
        let cell = &buffer[(x, y)];
        assert_eq!(cell.symbol(), " ", "({x},{y})");
        // The row's own background may show (a focused row); no foreground
        // or modifier is set on the indent.
        assert_eq!(cell.fg, Color::Reset, "({x},{y}) has no foreground");
        assert!(cell.modifier.is_empty(), "({x},{y}) has no modifier");
    }
    // The text starts where it always did.
    assert_eq!(buffer[(3, 1)].symbol(), "c");
}

/// A nested row keeps its connectors in the secondary colour on both lines.
#[test]
fn a_nested_rows_connectors_keep_the_secondary_style() {
    use crate::chrome::agents::render_agent_row;
    use ratatui::{buffer::Buffer, layout::Rect};
    let snapshot = project_with_options(&view(plan_terminals(), vec![]), Some("t1"), NEST).snapshot;
    let shell = config(Spaces, true);
    let row = panel_rows(&snapshot, &shell, &Default::default())
        .into_iter()
        .find_map(|row| match row {
            PanelRow::Agent(row) if row.pane_id == "t2" => Some(row),
            _ => None,
        })
        .expect("the task-1 row");
    let mut buffer = Buffer::empty(Rect::new(0, 0, 40, 2));
    render_agent_row(&mut buffer, Rect::new(0, 0, 40, 2), &row, &shell);
    for (x, y, glyph) in [(1, 0, "├"), (1, 1, "│")] {
        assert_eq!(buffer[(x, y)].symbol(), glyph);
        assert_eq!(buffer[(x, y)].fg, shell.palette.overlay0);
    }
}
