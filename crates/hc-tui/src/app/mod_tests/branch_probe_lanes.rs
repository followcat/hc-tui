//! The workspace branch probe's per-machine lanes on a fake core: a
//! machine that hangs never holds up another machine's answer.
use super::branch_probe::{Answers, CONNECT, METHODS, hang, local_branch, publish, ran, serve};
use super::waiting::waiting_app;
use crate::sidebar::fixture::term;
use crate::testcore;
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
