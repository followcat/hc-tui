//! The navigator's `w` (working) filter lists agents shown as Waiting:
//! Waiting is work still in flight, which `fold_idle_agents` also keeps
//! out of the idle group. The `i` (idle) filter lists only Idle agents.
use super::*;
use crate::chrome::navigator::{NavigatorTarget, navigator_rows};
use crate::chrome::status::AgentStatus;
use crate::input::KeybindAction as A;
use hc_proto::terminal::{Foreground, Status};
use hc_vt::{Action, Key, Mods};

/// A live `devin` agent on `word` with a foreground pid, alone in `space`.
fn agent(address: &str, word: &str, space: &str) -> hc_proto::terminal::Terminal {
    let mut term = crate::sidebar::fixture::agent(address, word);
    term.status = Some(Status {
        state: word.into(),
        app: "devin".into(),
        ..Status::default()
    });
    term.foreground = Some(Foreground {
        pid: 4242,
        name: "devin".into(),
        argv: vec!["devin".into()],
        cwd: "/home/user/proj".into(),
    });
    term.labels.insert("herdr.space".into(), space.into());
    term.labels.insert("herdr.tab".into(), "tab".into());
    term
}

/// `t1` works, `t2` is idle with background work still running (shown
/// Waiting), `t3` is idle.
fn app_waiting() -> App {
    let mut app = app();
    let waiting = agent("t2", "idle", "bg");
    app.view = crate::sidebar::fixture::view(
        vec![
            agent("t1", "working", "work"),
            waiting.clone(),
            agent("t3", "idle", "rest"),
        ],
        vec![],
    );
    app.focused = Some("t1".into());
    app.open_attach = Arc::new(|_| Box::pin(std::future::pending()));
    app.pane = pane::Pane::new(app.pane_tx.clone(), app.open_attach.clone());
    app.reconcile_published_view();
    app.on_waiting_result(crate::app::waiting::Outcome {
        address: "t2".into(),
        fingerprint: crate::waiting::Fingerprint::of(&waiting).unwrap(),
        waiting: true,
        candidate: false,
    });
    app
}

/// The panes the open navigator lists after pressing `filter`.
fn listed(app: &mut App, filter: char) -> Vec<String> {
    app.on_input(
        input::UiEvent::Key(term_key(Key::Char(filter), Mods::NONE, Action::Press)),
        120,
    );
    navigator_rows(
        &app.projection.endpoints,
        &app.projection.active_endpoint_id,
        app.navigator.as_ref().unwrap(),
    )
    .into_iter()
    .filter_map(|row| match row.target {
        NavigatorTarget::Pane { pane_id, .. } => Some(pane_id),
        _ => None,
    })
    .collect()
}

#[tokio::test]
async fn the_working_filter_lists_waiting_agents_and_idle_only_idle_ones() {
    let mut app = app_waiting();
    let status = |app: &App, pane: &str| {
        app.projection
            .snapshot
            .agents
            .iter()
            .find(|agent| agent.pane_id == pane)
            .unwrap()
            .agent_status
    };
    assert_eq!(status(&app, "t2"), AgentStatus::Waiting);
    assert_eq!(status(&app, "t3"), AgentStatus::Idle);
    app.on_action(A::OpenNavigator, 120);
    assert_eq!(listed(&mut app, 'w'), ["t1", "t2"]);
    assert_eq!(listed(&mut app, 'i'), ["t3"]);
    assert!(listed(&mut app, 'b').is_empty());
}
