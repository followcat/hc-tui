use super::super::{Space, read_with};
use super::is_orphan_agent;
use crate::sidebar::fixture::{agent, term};
use crate::test_workers::{app_doc, orphan, plain_worker};
use hc_proto::terminal::Terminal;
use serde_json::Value;

fn read(terms: &[Terminal], doc: &Value, popup_orphans: bool) -> Vec<Space> {
    read_with(&terms.iter().collect::<Vec<_>>(), doc, None, popup_orphans)
}

fn hidden(space: &Space) -> Vec<(&str, &str)> {
    space
        .workers
        .iter()
        .map(|w| (w.address.as_str(), w.parent.as_str()))
        .collect()
}

#[test]
fn only_a_live_unplaced_parentless_agent_program_counts() {
    assert!(is_orphan_agent(&orphan("t5", 1)));
    let with = |edit: fn(&mut Terminal)| {
        let mut terminal = orphan("t5", 1);
        edit(&mut terminal);
        is_orphan_agent(&terminal)
    };
    assert!(!with(|t| t.parent = Some("t3".into())));
    assert!(!with(|t| {
        t.labels.insert("herdr.space".into(), "S".into());
    }));
    assert!(!with(|t| t.status = None), "no reporter");
    assert!(!with(|t| t.state = "finished".into()));
    assert!(!with(|t| t.argv.clear()), "argv unknown");
    assert!(!with(|t| t.argv = vec!["/bin/zsh".into(), "-l".into()]));
    assert!(!with(|t| t.argv = vec!["-bash".into()]));
    assert!(with(
        |t| t.argv = ["sh", "-c", "claude"].map(String::from).to_vec()
    ));
}

#[test]
fn the_option_alone_decides_and_off_keeps_the_tab() {
    let terms = [term("t3"), orphan("t5", 1)];
    let doc = app_doc(&[("tab", "t3")]);
    let off = read(&terms, &doc, false);
    assert_eq!(off.len(), 2);
    assert_eq!(off[1].tabs[0].root.terminals(), ["t5"]);

    let on = read(&terms, &doc, true);
    assert_eq!(on.len(), 1);
    assert_eq!(on[0].tabs.len(), 1);
    assert_eq!(hidden(&on[0]), [("t5", "t3")]);
}

#[test]
fn a_row_follows_its_folders_space_else_the_first_one() {
    let mut other = term("t4");
    other.cwd = "/home/user/other".into();
    let mut same = orphan("t5", 1);
    same.cwd = other.cwd.clone();
    let mut elsewhere = orphan("t6", 2);
    elsewhere.cwd = "/home/user/elsewhere".into();
    let doc = app_doc(&[("tab", "t3")]);
    let spaces = read(&[term("t3"), other, same, elsewhere], &doc, true);
    assert_eq!(hidden(&spaces[0]), [("t6", "t3")]);
    assert_eq!(hidden(&spaces[1]), [("t5", "t4")]);
}

#[test]
fn creation_order_does_not_matter_and_workers_chain_under_an_orphan() {
    let mut shell = agent("t9", "idle");
    shell.created_ms = 9;
    let terms = [
        orphan("t5", 1),
        plain_worker("t6", "t5", "helper", 2),
        shell,
    ];
    let spaces = read(&terms, &Value::Null, true);
    assert_eq!(spaces.len(), 1);
    assert_eq!(spaces[0].tabs[0].root.terminals(), ["t9"]);
    assert_eq!(hidden(&spaces[0]), [("t5", "t9"), ("t6", "t5")]);
}

#[test]
fn with_no_other_tab_the_first_orphan_keeps_one() {
    let spaces = read(&[orphan("t5", 1), orphan("t6", 2)], &Value::Null, true);
    assert_eq!(spaces.len(), 1);
    assert_eq!(spaces[0].tabs[0].root.terminals(), ["t5"]);
    assert_eq!(hidden(&spaces[0]), [("t6", "t5")]);
}
