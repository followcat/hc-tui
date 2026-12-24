//! An agent that checks a saved sign-in while it starts reports `blocked`
//! with kind `auth` before anything else, then `idle` by itself. That first
//! status asks nobody for anything, so it raises no alert; every other way
//! into `blocked` still does.
use super::m4s2::{app_alerts, captured, notification_count, publish_status, visible_title};
use super::waiting::agent_status_of;
use super::*;
use crate::chrome::status::AgentStatus;
use crate::config::ToastDelivery;
use hc_proto::terminal::Status;

fn blocked(kind: &str) -> Option<Status> {
    Some(Status {
        kind: Some(kind.into()),
        ..crate::sidebar::fixture::status("blocked")
    })
}

fn word(word: &str) -> Option<Status> {
    Some(crate::sidebar::fixture::status(word))
}

/// `t1` sits on an unwatched tab with a plain shell in it; `t2` is watched.
fn app_with_a_shell() -> App {
    let mut app = app_alerts();
    publish_status(&mut app, "t1", None, 0);
    app
}

/// The bells rung while `run` publishes to `address`, with toasts off.
fn bells(address: &str, run: &[Option<Status>]) -> usize {
    let mut app = app_alerts();
    app.shell.toast_delivery = ToastDelivery::Off;
    publish_status(&mut app, address, None, 0);
    let (bytes, sink) = captured();
    app.set_host_control(sink);
    for status in run {
        publish_status(&mut app, address, status.clone(), 0);
    }
    let bytes = bytes.lock().expect("the recorder never panics");
    bytes.iter().filter(|b| b.as_slice() == b"\x07").count()
}

/// One bell, or none where the environment mutes hc-tui: `cargo nextest`
/// sets one of these switches.
fn one_bell() -> usize {
    let mutes = ["HERDR_DISABLE_SOUND", "NEXTEST"];
    usize::from(mutes.iter().all(|name| std::env::var_os(name).is_none()))
}

#[tokio::test]
async fn a_sign_in_check_at_startup_is_quiet() {
    let mut app = app_with_a_shell();
    publish_status(&mut app, "t1", blocked("auth"), 0);
    assert_eq!(notification_count(&app), 0, "the check alerted");
    assert_eq!(
        agent_status_of(&app, "t1"),
        AgentStatus::Blocked,
        "the sidebar must still show it"
    );
    publish_status(&mut app, "t1", word("idle"), 0);
    assert_eq!(notification_count(&app), 0, "leaving the check alerted");

    // The request sound rings even on the watched tab, so check both.
    for address in ["t1", "t2"] {
        let startup = [blocked("auth"), blocked("auth"), word("idle")];
        assert_eq!(bells(address, &startup), 0, "{address} rang");
    }
}

#[tokio::test]
async fn any_other_first_block_alerts() {
    for kind in ["permission", "question"] {
        let mut app = app_with_a_shell();
        publish_status(&mut app, "t1", blocked(kind), 0);
        assert_eq!(
            visible_title(&app).as_deref(),
            Some("t1 needs attention"),
            "{kind}"
        );
        assert_eq!(bells("t2", &[blocked(kind)]), one_bell(), "{kind}");
    }
}

#[tokio::test]
async fn a_question_right_after_the_startup_check_alerts() {
    let mut app = app_with_a_shell();
    publish_status(&mut app, "t1", blocked("auth"), 0);
    publish_status(&mut app, "t1", blocked("question"), 0);
    assert_eq!(visible_title(&app).as_deref(), Some("t1 needs attention"));
}

#[tokio::test]
async fn losing_the_sign_in_later_alerts() {
    for before in ["idle", "working", "done"] {
        let mut app = app_with_a_shell();
        publish_status(&mut app, "t1", blocked("auth"), 0);
        publish_status(&mut app, "t1", word(before), 0);
        publish_status(&mut app, "t1", blocked("auth"), 0);
        assert_eq!(
            visible_title(&app).as_deref(),
            Some("t1 needs attention"),
            "{before}"
        );
    }
}

/// `working` came and went between two publishes: only `turn` shows it.
#[tokio::test]
async fn losing_the_sign_in_in_an_unseen_turn_alerts() {
    let startup_then_work = [(0, 0), (1, 1)];
    for (turn, alerts) in startup_then_work {
        let mut app = app_with_a_shell();
        publish_status(&mut app, "t1", blocked("auth"), 0);
        publish_status(&mut app, "t1", blocked("auth"), turn);
        assert_eq!(notification_count(&app), alerts, "turn {turn}");
    }
}

#[tokio::test]
async fn an_agent_restarted_in_its_pane_starts_over() {
    let mut app = app_with_a_shell();
    publish_status(&mut app, "t1", word("idle"), 0);
    publish_status(&mut app, "t1", None, 0);
    publish_status(&mut app, "t1", blocked("auth"), 0);
    assert_eq!(notification_count(&app), 0, "the restart alerted");
    publish_status(&mut app, "t1", word("idle"), 0);
    publish_status(&mut app, "t1", blocked("permission"), 0);
    assert_eq!(visible_title(&app).as_deref(), Some("t1 needs attention"));
}

/// A client that connects sees `blocked` first too. Whatever was there before
/// it is not news, and the pane alerts again from then on.
#[tokio::test]
async fn connecting_to_a_pane_that_waits_for_sign_in_is_quiet() {
    let mut app = app_with_a_shell();
    publish_status(&mut app, "t1", word("idle"), 0);
    app.view.generation += 1;
    publish_status(&mut app, "t1", blocked("auth"), 0);
    assert_eq!(notification_count(&app), 0, "connecting alerted");
    publish_status(&mut app, "t1", word("working"), 0);
    publish_status(&mut app, "t1", blocked("auth"), 1);
    assert_eq!(visible_title(&app).as_deref(), Some("t1 needs attention"));
}
