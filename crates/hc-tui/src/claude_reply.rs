//! What Claude wrote, exactly: replies and code blocks from its transcript,
//! matched to a line on the screen.
//!
//! Intent: give back the text before the terminal wrapped, indented and
//! styled it.
//! Constraints: pure functions over text; no paths, wire or clipboard here.
//! Boundary conditions: unreadable transcript lines are skipped, and a line
//! that matches nothing picks nothing.

/// How many rows around the pointer may help to tell two matches apart.
const REACH: usize = 40;
/// How far from the pointer a reply may still be recognised, for rows whose
/// rendering differs from their Markdown (links, tables).
const NEAR: usize = 5;

/// Which part of a reply to copy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Part {
    Reply,
    CodeBlock,
}

/// The painted rows of a pane and the one under the pointer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Spot {
    pub rows: Vec<String>,
    pub row: usize,
}

/// Intent: the exact text of the reply or code block at `spot`.
/// Constraints: of equal matches the newest wins.
/// Boundary conditions: `None` when the line belongs to no reply or block.
pub(crate) fn pick(transcript: &str, spot: &Spot, part: Part) -> Option<String> {
    let replies = replies(transcript);
    let rows: Vec<String> = spot.rows.iter().map(|row| bare(row)).collect();
    match part {
        Part::CodeBlock => {
            let blocks = replies.iter().flat_map(|reply| code_blocks(reply));
            best(blocks.collect(), &rows, spot.row)
        }
        Part::Reply => {
            let near = (0..=NEAR).flat_map(|d| [spot.row.checked_sub(d), spot.row.checked_add(d)]);
            near.flatten()
                .filter(|row| rows.get(*row).is_some_and(|text| !text.is_empty()))
                .find_map(|row| best(replies.clone(), &rows, row))
        }
    }
}

/// Intent: the text blocks of Claude's own messages, oldest first.
/// Constraints: tool calls, thinking and sub-agent messages are left out.
/// Boundary conditions: lines that are not JSON are skipped.
fn replies(transcript: &str) -> Vec<String> {
    let mut found = Vec::new();
    for line in transcript.lines() {
        let Ok(entry) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        if entry["type"] != "assistant" || entry["isSidechain"] == true {
            continue;
        }
        let content = entry["message"]["content"].as_array();
        for item in content.into_iter().flatten() {
            if item["type"] == "text"
                && let Some(text) = item["text"].as_str()
            {
                found.push(text.to_owned());
            }
        }
    }
    found
}

/// Intent: the fenced code blocks of a Markdown text, in order.
/// Constraints: CommonMark fences: backticks or tildes, closed by the same
/// character at least as long; the opening indent comes off every line.
/// Boundary conditions: an unclosed fence runs to the end; empty blocks are
/// left out.
fn code_blocks(markdown: &str) -> Vec<String> {
    let mut blocks = Vec::new();
    let mut open: Option<(char, usize, usize, Vec<&str>)> = None;
    for line in markdown.lines() {
        let text = line.trim_start();
        let run = |mark: char| text.chars().take_while(|c| *c == mark).count();
        match &mut open {
            None => {
                open = ['`', '~'].into_iter().find_map(|mark| {
                    let length = run(mark);
                    let inline = mark == '`' && text[length..].contains('`');
                    let indent = line.len() - text.len();
                    (length >= 3 && !inline).then(|| (mark, length, indent, Vec::new()))
                });
            }
            Some((mark, length, _, body))
                if run(*mark) >= *length && text[run(*mark)..].trim().is_empty() =>
            {
                blocks.push(body.join("\n"));
                open = None;
            }
            Some((_, _, indent, body)) => {
                let spaces = line.len() - text.len();
                body.push(line.get(spaces.min(*indent)..).unwrap_or(text));
            }
        }
    }
    blocks.extend(open.map(|(_, _, _, body)| body.join("\n")));
    blocks.retain(|block| !block.trim().is_empty());
    blocks
}

/// Intent: compare texts whatever the terminal did to them.
/// Constraints: keeps letters and digits only, so wrapping, indents, box
/// lines and Markdown marks do not matter.
/// Boundary conditions: a row of punctuation becomes empty.
fn bare(text: &str) -> String {
    text.chars().filter(|c| c.is_alphanumeric()).collect()
}

/// Intent: the candidate that explains most text around `row`.
/// Constraints: `rows` are bare; the pointer's own row must match.
/// Boundary conditions: `None` when no candidate matches any text.
fn best(candidates: Vec<String>, rows: &[String], row: usize) -> Option<String> {
    let mut found: Option<(usize, String)> = None;
    for candidate in candidates.into_iter().rev() {
        let score = matched(&bare(&candidate), rows, row);
        if score > found.as_ref().map_or(0, |(best, _)| *best) {
            found = Some((score, candidate));
        }
    }
    found.map(|(_, candidate)| candidate)
}

/// Intent: how much consecutive screen text around `row` is in `text`.
/// Constraints: grows upwards, then downwards, at most `REACH` rows each.
/// Boundary conditions: zero when the row is off the screen or not in it.
fn matched(text: &str, rows: &[String], row: usize) -> usize {
    let Some(start) = rows.get(row).filter(|start| text.contains(*start)) else {
        return 0;
    };
    let mut run = start.clone();
    for above in rows[..row].iter().rev().take(REACH) {
        let longer = format!("{above}{run}");
        if !text.contains(&longer) {
            break;
        }
        run = longer;
    }
    for below in rows[row + 1..].iter().take(REACH) {
        let longer = format!("{run}{below}");
        if !text.contains(&longer) {
            break;
        }
        run = longer;
    }
    run.len()
}

#[cfg(test)]
#[path = "claude_reply_tests.rs"]
mod tests;
