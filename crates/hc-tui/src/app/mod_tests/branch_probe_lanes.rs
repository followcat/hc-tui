//! The workspace branch probe's per-machine lanes on a fake core: a
//! machine that hangs never holds up another machine's answer, and the
//! home rule uses this client's own home, never a lookup on the core.
use super::branch_probe::{
    Answers, CONNECT, HOME, METHODS, execs, hang, local_branch, next_reply, publish, ran, serve,
};
use super::waiting::waiting_app;
use crate::sidebar::fixture::term;
use crate::testcore;
use serde_json::Value;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;

#[tokio::test]
async fn a_hung_machine_does_not_hold_up_the_others() {
    let (mut app, rpc_rx) = waiting_app();
    let (requests, mut recorded) = mpsc::channel(64);
    let answers: Answers = Arc::new(|req| {
        if req["params"]["on"] == "host-b" {
            hang()
        } else {
            ran(0, false, "/home/user/proj\nmain\n", "")
        }
    });
    let serve = serve(rpc_rx, requests, METHODS, answers);
    // host-b's exec goes out and never comes back (until its ~5 s bound).
    let stuck = term("host-b/t3");
    publish(&mut app, vec![stuck.clone()], &[]);
    let mut connects = 0;
    loop {
        let req = tokio::time::timeout(testcore::DEADLINE, recorded.recv())
            .await
            .expect("host-b never asked")
            .unwrap();
        connects += usize::from(req["method"] == CONNECT);
        if req["method"] == "machine.exec" {
            assert_eq!(req["params"]["on"], "host-b");
            break;
        }
    }
    // Local and host-a answer at once, not after host-b's timeout.
    publish(&mut app, vec![stuck, term("t1"), term("host-a/t2")], &[]);
    let mut machines = Vec::new();
    for _ in 0..2 {
        let reply = tokio::time::timeout(Duration::from_secs(1), app.branch.rx.recv())
            .await
            .expect("waited on host-b")
            .unwrap();
        machines.push(reply.ask.machine.clone());
        app.on_branch_reply(reply);
    }
    machines.sort();
    assert_eq!(machines, [None, Some("host-a".to_owned())]);
    assert_eq!(local_branch(&app).as_deref(), Some("main"));
    assert!(app.branch.rx.try_recv().is_err(), "host-b answered");
    // Still the one shared connection.
    connects += std::iter::from_fn(|| recorded.try_recv().ok())
        .filter(|req| req["method"] == CONNECT)
        .count();
    assert_eq!(connects, 1);
    serve.abort();
}

#[tokio::test]
async fn a_local_terminal_at_this_clients_home_is_not_probed() {
    let (mut app, rpc_rx) = waiting_app();
    let (requests, mut recorded) = mpsc::channel(64);
    let answers: Answers = Arc::new(|_| ran(0, false, "/home/user\nmain\n", ""));
    let serve = serve(rpc_rx, requests, METHODS, answers);
    // Not `--remote`: the core runs here, so this client's home applies.
    app.set_branch_home(Some(HOME.into()));
    let mut home = term("t1");
    home.cwd = format!("{HOME}/");
    let mut remote = term("host-a/t2");
    remote.cwd = HOME.into();
    publish(&mut app, vec![home, remote.clone()], &[]);
    let reply = next_reply(&mut app).await;
    assert_eq!(reply.ask.machine.as_deref(), Some("host-a"));
    assert!(!app.branch.checks.contains_key("t1"), "home queued");
    assert_eq!(local_branch(&app), None, "home shows no branch");
    // Another machine's home is asked; only git is ever sent.
    let sent = execs(&mut recorded);
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(sent[0]["on"], "host-a");
    // A folder below home is asked as usual.
    let mut proj = term("t1");
    proj.cwd = format!("{HOME}/proj");
    publish(&mut app, vec![proj, remote], &[]);
    next_reply(&mut app).await;
    assert_eq!(local_branch(&app).as_deref(), Some("main"));
    let sent = execs(&mut recorded);
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(sent[0]["on"], Value::Null);
    serve.abort();
}

#[tokio::test]
async fn under_remote_the_home_folder_is_probed() {
    let (mut app, rpc_rx) = waiting_app();
    let (requests, mut recorded) = mpsc::channel(64);
    let answers: Answers = Arc::new(|_| ran(0, false, "/home/user\nmain\n", ""));
    let serve = serve(rpc_rx, requests, METHODS, answers);
    // `--remote`: no home of this client applies to the core's machine.
    app.set_branch_home(None);
    let mut home = term("t1");
    home.cwd = HOME.into();
    publish(&mut app, vec![home], &[]);
    next_reply(&mut app).await;
    assert_eq!(local_branch(&app).as_deref(), Some("main"));
    let sent = execs(&mut recorded);
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(sent[0]["on"], Value::Null);
    assert_eq!(sent[0]["argv"][2], HOME);
    serve.abort();
}
