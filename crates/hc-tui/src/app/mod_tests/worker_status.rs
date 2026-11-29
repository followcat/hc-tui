//! A hidden worker's status as the Herdr app reads a child with no pane: a
//! finished child is idle, `error` is blocked, and the parent takes the
//! urgency of its most urgent child.
use super::agent_fixtures::spaced;
use super::worker_popup::row_app;
use super::*;
use crate::chrome::status::AgentStatus;
use crate::config::AgentPanelSortConfig;
use crate::sidebar::fixture::{agent, status};
use crate::waiting::{Fingerprint, Verdict};
use hc_proto::terminal::{Foreground, Terminal};

/// `t3` in space `S` (one tab), reporting `word`.
fn parent(word: &str) -> Terminal {
    let mut parent = spaced("t3", "S", 0);
    parent.status = Some(status(word));
    parent
}

/// A worker of `parent`, reporting `word`, with a foreground process so the
/// Waiting overlay can judge it.
fn worker(address: &str, parent: &str, word: &str, created_ms: u64) -> Terminal {
    let mut worker = agent(address, word);
    worker.created_ms = created_ms;
    worker.parent = Some(parent.into());
    worker.name = Some(format!("name-{address}"));
    worker.foreground = Some(Foreground {
        pid: 4242,
        name: "codex".into(),
        argv: vec!["codex".into()],
        cwd: "/home/user/proj".into(),
    });
    worker
}

/// `done` with a completion nobody has seen.
fn unseen(mut term: Terminal) -> Terminal {
    term.turn = 5;
    term.labels.insert("herdr.seen".into(), "0".into());
    term
}

fn app_of(terms: Vec<Terminal>) -> App {
    let mut app = row_app(terms, vec![]);
    app.focused = Some("t3".into());
    app.refresh_projection();
    app
}

fn status_of(app: &App, id: &str) -> AgentStatus {
    app.projection
        .snapshot
        .agents
        .iter()
        .find(|agent| agent.pane_id == id)
        .unwrap_or_else(|| panic!("no row for {id}"))
        .agent_status
}

/// The parent's tab and space dots.
fn dots(app: &App) -> (AgentStatus, AgentStatus) {
    let snapshot = &app.projection.snapshot;
    (
        snapshot.tabs[0].agent_status,
        snapshot.workspaces[0].agent_status,
    )
}

fn verdict(app: &mut App, id: &str, waiting: bool) {
    let term = app.view.inventory.get(id).unwrap();
    app.waiting.insert(
        id.to_owned(),
        Verdict {
            fingerprint: Fingerprint::of(term).expect("a live reporter with a foreground"),
            waiting,
            candidate: false,
            probed_at: std::time::Instant::now(),
        },
    );
    app.apply_waiting_overlay();
}

#[tokio::test]
async fn a_finished_worker_reads_idle_and_leaves_the_parents_dots_as_they_were() {
    for parent_word in ["idle", "working", "blocked"] {
        let alone = app_of(vec![parent(parent_word)]);
        let mut app = app_of(vec![
            parent(parent_word),
            unseen(worker("t5", "t3", "done", 1)),
        ]);
        let case = format!("parent {parent_word}");
        // The first projection.
        assert_eq!(status_of(&app, "t5"), AgentStatus::Idle, "{case}");
        assert_eq!(dots(&app), dots(&alone), "{case}");
        // After the worker's completion is acknowledged.
        app.presentation
            .acknowledge(&mut app.projection, "t5", Some(true), &app.waiting);
        assert_eq!(status_of(&app, "t5"), AgentStatus::Idle, "{case}");
        assert_eq!(dots(&app), dots(&alone), "{case}");
        // After a Waiting overlay pass with a negative verdict.
        verdict(&mut app, "t5", false);
        assert_eq!(status_of(&app, "t5"), AgentStatus::Idle, "{case}");
        assert_eq!(dots(&app), dots(&alone), "{case}");
    }
}

#[tokio::test]
async fn a_positive_verdict_reads_waiting_never_done() {
    let mut app = app_of(vec![parent("idle"), unseen(worker("t5", "t3", "done", 1))]);
    verdict(&mut app, "t5", true);
    assert_eq!(status_of(&app, "t5"), AgentStatus::Waiting);
    // And back: the verdict lifting does not surface the completion.
    verdict(&mut app, "t5", false);
    assert_eq!(status_of(&app, "t5"), AgentStatus::Idle);
}

#[tokio::test]
async fn error_reads_blocked_also_beside_a_working_record_and_reaches_the_parents_dots() {
    // `error` alone.
    let app = app_of(vec![parent("idle"), worker("t5", "t3", "error", 1)]);
    assert_eq!(status_of(&app, "t5"), AgentStatus::Blocked);
    assert_eq!(dots(&app), (AgentStatus::Blocked, AgentStatus::Blocked));
    // `error` in a named record beside a `working` root record.
    let mut beside = worker("t5", "t3", "working", 1);
    beside.records.insert("review".into(), status("error"));
    let app = app_of(vec![parent("idle"), beside]);
    assert_eq!(status_of(&app, "t5"), AgentStatus::Blocked);
    assert_eq!(dots(&app), (AgentStatus::Blocked, AgentStatus::Blocked));
}

#[tokio::test]
async fn an_ordinary_terminals_done_and_error_read_as_they_did() {
    let mut finished = unseen(agent("t9", "done"));
    finished.labels.insert("herdr.space".into(), "U".into());
    let mut broken = agent("t8", "error");
    broken.labels.insert("herdr.space".into(), "U".into());
    broken.created_ms = 1;
    let app = app_of(vec![parent("idle"), finished, broken]);
    assert_eq!(status_of(&app, "t9"), AgentStatus::Done);
    assert_eq!(status_of(&app, "t8"), AgentStatus::Unknown);
}

#[tokio::test]
async fn a_worker_that_is_kept_reads_done_again() {
    let mut app = app_of(vec![parent("idle"), unseen(worker("t5", "t3", "done", 1))]);
    assert_eq!(status_of(&app, "t5"), AgentStatus::Idle);
    // Kept: the worker gets a tab of its own, so it is no hidden worker.
    let mut terms: Vec<_> = app.view.inventory.terminals().values().cloned().collect();
    for term in &mut terms {
        if term.address == "t5" {
            term.labels.insert("herdr.space".into(), "S".into());
            term.labels.insert("herdr.tab".into(), "kept".into());
        }
    }
    let seq = app.view.inventory.seq() + 1;
    app.view.inventory_mut().replace(seq, terms);
    app.reconcile_published_view();
    app.refresh_projection();
    assert_eq!(status_of(&app, "t5"), AgentStatus::Done);
}

#[tokio::test]
async fn a_parent_with_a_blocked_grandchild_sorts_with_the_blocked_rows_and_navigation_agrees() {
    let mut other = spaced("t9", "U", 5);
    other.status = Some(status("working"));
    let mut app = app_of(vec![
        parent("idle"),
        worker("t5", "t3", "idle", 1),
        worker("t6", "t5", "blocked", 2),
        other,
    ]);
    app.shell.agent_panel_sort = AgentPanelSortConfig::Priority;
    app.refresh_projection();
    let snapshot = &app.projection.snapshot;
    // `t3` and `t5` carry their descendant's urgency and stay ahead of the
    // merely working `t9`; they would sort behind it by their own status.
    assert_eq!(
        crate::chrome::agents::ordered_agent_pane_ids(snapshot, AgentPanelSortConfig::Priority),
        ["t3", "t5", "t6", "t9"]
    );
    // Previous/next agent walks the same order.
    let targets = crate::chrome::endpoints::online_agent_targets(
        &app.projection.endpoints,
        &app.projection.active_endpoint_id,
        AgentPanelSortConfig::Priority,
    );
    assert_eq!(
        targets
            .iter()
            .map(|target| target.pane_id.as_str())
            .collect::<Vec<_>>(),
        ["t3", "t5", "t6", "t9"]
    );
}
