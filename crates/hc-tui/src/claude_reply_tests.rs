//! Intent: pin which text a clicked line picks.
//! Constraints: small made-up transcripts, rows as Claude Code paints them.
//! Boundary conditions: named by each test.

use super::*;
use serde_json::json;

/// Intent: one transcript line with Claude's text. Constraints: compact JSON.
/// Boundary conditions: none.
fn said(text: &str) -> String {
    json!({"type":"assistant","message":{"content":[{"type":"text","text":text}]}}).to_string()
}

/// Intent: a click on the row that contains `on`. Constraints: it must exist.
/// Boundary conditions: panics when no row has it.
fn click(rows: &[&str], on: &str) -> Spot {
    Spot {
        rows: rows.iter().map(|row| row.to_string()).collect(),
        row: rows.iter().position(|row| row.contains(on)).unwrap(),
    }
}

const LONG: &str = "curl -fsSL https://example.com/a/very/long/path/install.sh -o install.sh";

#[test]
fn a_wrapped_command_is_copied_as_one_line() {
    let transcript = said(&format!(
        "Run this:\n\n```sh\n{LONG}\nsh install.sh\n```\nDone."
    ));
    let rows = [
        "● Run this:",
        "",
        "  curl -fsSL https://example.com/a/very/lo",
        "  ng/path/install.sh -o install.sh",
        "  sh install.sh",
        "",
        "  Done.",
    ];
    let block = Some(format!("{LONG}\nsh install.sh"));
    for on in ["curl", "ng/path", "sh install.sh"] {
        let spot = click(&rows, on);
        assert_eq!(pick(&transcript, &spot, Part::CodeBlock), block, "{on}");
    }
}

#[test]
fn a_line_cut_at_the_pane_edge_is_copied_whole() {
    let transcript = said(&format!("```sh\n{LONG}\nsh install.sh\n```"));
    let rows = ["  curl -fsSL https://example.com/a/ve…", "  sh install.sh"];
    let block = pick(&transcript, &click(&rows, "curl"), Part::CodeBlock);
    assert_eq!(block, Some(format!("{LONG}\nsh install.sh")));
}

#[test]
fn a_line_outside_code_picks_no_block_but_its_reply() {
    let transcript = [said("First\n```\none\n```"), said("Second answer")].join("\n");
    let rows = ["● First", "  one", "● Second answer", "> my own prompt"];
    let spot = click(&rows, "Second");
    assert_eq!(pick(&transcript, &spot, Part::CodeBlock), None);
    let reply = pick(&transcript, &spot, Part::Reply);
    assert_eq!(reply.as_deref(), Some("Second answer"));
    let spot = click(&rows, "First");
    let reply = pick(&transcript, &spot, Part::Reply);
    assert_eq!(reply.as_deref(), Some("First\n```\none\n```"));
}

#[test]
fn neighbouring_rows_tell_equal_lines_apart() {
    let transcript =
        said("```\nfn a() {\n    run();\n}\n```\ntext\n```\nfn b() {\n    run();\n}\n```");
    let rows = [
        "fn a() {",
        "    run();",
        "}",
        "text",
        "fn b() {",
        "    run();",
        "}",
    ];
    for (row, name) in [(1, "a"), (2, "a"), (5, "b"), (6, "b")] {
        let spot = Spot {
            rows: rows.iter().map(|row| row.to_string()).collect(),
            row,
        };
        let block = pick(&transcript, &spot, Part::CodeBlock).unwrap();
        assert!(
            block.starts_with(&format!("fn {name}")),
            "row {row}: {block}"
        );
    }
}

#[test]
fn equal_blocks_pick_the_newest() {
    let transcript = [said("```\nmake  test\n```"), said("```\nmake test\n```")].join("\n");
    let spot = click(&["make test"], "make");
    let block = pick(&transcript, &spot, Part::CodeBlock);
    assert_eq!(block.as_deref(), Some("make test"));
}

#[test]
fn a_reply_is_recognised_from_the_rows_around_a_rendered_link() {
    let transcript = said("Intro line\n\nSee [the guide](https://example.com/guide) first");
    let spot = click(&["Intro line", "", "See the guide first"], "guide");
    assert!(pick(&transcript, &spot, Part::Reply).is_some());
}

#[test]
fn an_empty_screen_a_missing_row_and_broken_lines_pick_nothing() {
    let transcript = format!("not json\n{}", said("```\nls\n```"));
    let blank = click(&["", ""], "");
    let outside = Spot {
        rows: vec!["ls".into()],
        row: 9,
    };
    for spot in [blank, outside] {
        for part in [Part::Reply, Part::CodeBlock] {
            assert_eq!(pick(&transcript, &spot, part), None);
        }
    }
    let spot = click(&["ls"], "ls");
    assert!(pick(&transcript, &spot, Part::CodeBlock).is_some());
    assert_eq!(pick("", &spot, Part::CodeBlock), None);
}

#[test]
fn only_claudes_own_text_counts() {
    let side = json!({"type":"assistant","isSidechain":true,
        "message":{"content":[{"type":"text","text":"helper"}]}});
    let tool = json!({"type":"assistant","message":{"content":[{"type":"tool_use","name":"x"}]}});
    let user = json!({"type":"user","message":{"content":"helper"}});
    let transcript = format!("{side}\n{tool}\n{user}\n{}", said("mine"));
    assert_eq!(replies(&transcript), ["mine"]);
}

#[test]
fn fences_follow_commonmark() {
    let text = "```rust\nfn a() {\n    1\n}\n```\n   ~~~\n   in\n     deeper\n   ~~~\n````md\n```\nx\n```\n````\n```\n```\ninline ```code``` only\n```sh\nopen";
    assert_eq!(
        code_blocks(text),
        ["fn a() {\n    1\n}", "in\n  deeper", "```\nx\n```", "open"]
    );
}
