//! Terminal post-drift policy tests for `Endpoint::SshDocker`: pane retry
//! suppression, input/action gating, background worker cancellation, and
//! multipane scrollback preservation + clean detach.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use hc_proto::client::{AttachError, Error as ClientError};
use hc_proto::watch::Link;
use hc_vt::{Action as KeyAction, Mods};
use tokio::sync::mpsc;

use super::branch_probe_support::publish;
use super::image_paste::{core_id, ctrl_v, operations, png_image, press_key};
use super::ssh_docker_endpoint::{env_with, sd_ep};
use super::waiting::waiting_app;
use super::*;
use crate::cli_endpoint::apply_endpoint_app;

#[tokio::test]
async fn post_drift_pane_never_retries_discards_buffered_input_and_rejects_new_input() {
    let ep = sd_ep("ssh+docker://host-a/dev-box", "default");
    ep.core_pin().unwrap().verify("core-1").unwrap();

    let opens = Arc::new(AtomicUsize::new(0));
    let mut app = app_with(&["t1"]);
    let (ev_tx, ev_rx) = mpsc::channel(32);
    app.pane_rx = ev_rx;
    app.pane = crate::app::pane::Pane::new(
        ev_tx,
        Arc::new({
            let opens = Arc::clone(&opens);
            move |_| {
                let opens = Arc::clone(&opens);
                Box::pin(async move {
                    opens.fetch_add(1, Ordering::SeqCst);
                    Err(AttachError::Open(ClientError::Closed))
                })
            }
        }),
    );
    app.view.link = Link::Online;
    app.view.rpc = Link::Online;
    app.focused = Some("t1".into());
    apply_endpoint_app(&mut app, &ep, &env_with(&[]));
    app.reconcile_published_view();

    // First attach open runs and fails retryably -> pane enters Down with buffered input.
    let first_ev = tokio::time::timeout(Duration::from_secs(2), app.pane_rx.recv())
        .await
        .unwrap()
        .unwrap();
    app.pane_event(first_ev, Instant::now());
    let opens_before_drift = opens.load(Ordering::SeqCst);
    assert_eq!(opens_before_drift, 1);
    app.pane.paste(b"buffered-while-down");
    assert!(app.pane.pending_has_paste());
    assert!(app.pane.next_wake().is_some());

    // Latch drift and process it.
    assert!(ep.core_pin().unwrap().verify("core-2").is_err());
    assert!(app.sync_core_drift());

    // Buffered Down input is discarded, no retry timer is armed, and firing retries spawns 0 opens.
    assert_eq!(app.pane.input_backlog().0, 0);
    assert!(!app.pane.pending_has_paste());
    assert!(app.pane.next_wake().is_none());
    assert!(!app.pane_retry(Instant::now() + Duration::from_secs(60)));
    app.reconcile_published_view();
    assert_eq!(opens.load(Ordering::SeqCst), opens_before_drift);

    // New input (paste + key) is rejected cleanly and never buffered.
    app.on_input(UiEvent::Paste(b"after-drift".to_vec()), 100);
    app.on_input(
        UiEvent::Key(term_key(
            hc_vt::Key::Char('x'),
            Mods::NONE,
            KeyAction::Press,
        )),
        100,
    );
    assert_eq!(app.pane.input_backlog().0, 0);
    assert!(app.pane.take_input_rejection().is_some());
}

#[tokio::test]
async fn concurrent_input_and_action_synchronize_latched_drift_before_dispatch() {
    let ep = sd_ep("ssh+docker://host-a/dev-box", "default");
    ep.core_pin().unwrap().verify("core-1").unwrap();

    let mut app = app_with(&["t1"]);
    app.view.link = Link::Online;
    app.view.rpc = Link::Online;
    let mut op_rx = operations(&mut app);
    core_id(&mut app, "core-1");
    apply_endpoint_app(&mut app, &ep, &env_with(&[]));
    app.reconcile_published_view();
    assert!(app.core_drift.is_none());

    // Latch drift on CorePin WITHOUT running App's drift select arm first.
    assert!(ep.core_pin().unwrap().verify("core-2").is_err());

    // Input arriving synchronously observes drift BEFORE forwarding to the pane.
    app.on_input(UiEvent::Paste(b"must-not-reach-core".to_vec()), 100);
    assert!(app.core_drift.is_some());
    assert_eq!(app.pane.input_backlog().0, 0);
    assert!(app.operations.is_none());

    // Action submission also refuses immediately with zero RPC opens.
    let submitted = app.try_submit_action(crate::operations::Action::Machine(
        crate::operations::MachineOp::Connect {
            machine: "host-b".into(),
        },
    ));
    assert!(!submitted);
    assert_eq!(app.pending_actions, 0);
    assert!(op_rx.try_recv().is_err());
}

#[tokio::test]
async fn post_drift_cancels_workers_discards_late_image_read_and_guards_direct_rpcs() {
    let ep = sd_ep("ssh+docker://host-a/dev-box", "default");
    ep.core_pin().unwrap().verify("core-1").unwrap();

    let (mut app, mut rpc_rx) = waiting_app();
    let mut term = crate::sidebar::fixture::term("t1");
    term.cwd = "/work/demo".into();
    term.state = "live".into();
    term.turn = 3;
    term.status = Some(hc_proto::terminal::Status {
        state: "idle".into(),
        app: "claude".into(),
        ..Default::default()
    });
    let mut exited = crate::sidebar::fixture::term("t2");
    exited.state = "finished".into();
    exited.reason = Some("exited".into());
    exited.created_ms = 1;
    publish(&mut app, vec![term, exited], &[]);
    apply_endpoint_app(&mut app, &ep, &env_with(&[]));

    // Arm an in-flight image read (simulating a spawn_blocking reader that finishes after drift).
    let (block_tx, block_rx) = std::sync::mpsc::channel::<()>();
    let block_rx = Mutex::new(block_rx);
    app.image_paste_reader = Arc::new(move || {
        let _ = block_rx
            .lock()
            .unwrap()
            .recv_timeout(Duration::from_secs(2));
        png_image()
    });
    press_key(&mut app, ctrl_v(KeyAction::Press));
    assert!(app.image_read.is_some());
    let in_flight_seq = app.image_read.as_ref().unwrap().seq;

    // Drain any pre-drift RPC worker opens.
    while rpc_rx.try_recv().is_ok() {}

    // Latch drift and synchronize: workers abort, queues drop, seq bumps.
    assert!(ep.core_pin().unwrap().verify("core-2").is_err());
    assert!(app.sync_core_drift());
    assert!(app.operations.is_none());
    assert!(app.seen_task.is_none());
    assert!(app.reap_task.is_none());
    assert!(app.reap_tx.is_none());
    assert!(app.waiting_task.is_none());
    assert!(app.waiting_due.is_none());
    assert!(app.file_preview_task.is_none());
    assert!(app.image_read.is_none());
    assert!(app.image_read_task.is_none());
    assert_ne!(app.image_read_seq, in_flight_seq);

    // Release the blocking reader so a late ImageReadDone arrives after drift.
    let _ = block_tx.send(());
    if let Ok(Some(done)) =
        tokio::time::timeout(Duration::from_secs(2), app.image_read_done_rx.recv()).await
    {
        app.on_image_read_done(done);
    }
    // Also feed a synthetic matching-seq late completion to verify the sync_core_drift guard.
    app.on_image_read_done(crate::app::image_paste::ImageReadDone {
        seq: app.image_read_seq,
        read: png_image(),
    });
    assert_eq!(app.pane.input_backlog().0, 0);
    assert_eq!(app.pending_actions, 0);

    // Direct non-Store RPC triggers are all guarded after drift.
    app.share_seen();
    app.reap_exited();
    app.tick_waiting(Instant::now() + Duration::from_secs(30));
    app.tick_branch(Instant::now() + Duration::from_secs(30));
    app.ensure_default_workspace();
    app.log_in_or_connect("host-b".into());
    app.mark_active_seen();
    assert!(!app.try_image_paste_bridge(b""));
    assert!(
        app.route_image_paste_key(&ctrl_v(KeyAction::Press))
            .is_none()
    );
    app.activate_file_link(
        "t1",
        crate::file_links::FileLink {
            raw: "/work/demo/src/main.rs:1".into(),
            path: "/work/demo/src/main.rs".into(),
            line: Some(1),
            end_line: None,
            column: None,
        },
    );
    assert!(app.file_preview.is_none());
    tokio::time::sleep(Duration::from_millis(40)).await;
    assert!(
        rpc_rx.try_recv().is_err(),
        "no background worker or direct RPC may open after drift"
    );
}

#[tokio::test]
async fn post_drift_preserves_multipane_scrollback_and_clean_detach() {
    let ep = sd_ep("ssh+docker://host-a/dev-box", "default");
    ep.core_pin().unwrap().verify("core-1").unwrap();

    let mut app = app();
    let mut t1 = crate::sidebar::fixture::term("t1");
    t1.pid = Some(1);
    t1.created_ms = 1;
    t1.labels.insert("herdr.space".into(), "demo".into());
    t1.labels.insert("herdr.tab".into(), "main".into());
    let mut t2 = crate::sidebar::fixture::term("t2");
    t2.pid = Some(2);
    t2.created_ms = 2;
    t2.labels.insert("herdr.space".into(), "demo".into());
    t2.labels.insert("herdr.tab".into(), "main".into());

    let mut view = View {
        link: Link::Online,
        rpc: Link::Online,
        core: Some(hc_proto::hello::CoreInfo {
            id: "core-1".into(),
            name: "box-a".into(),
            hostname: None,
        }),
        ..Default::default()
    };
    view.inventory_mut().replace(1, vec![t1, t2]);
    app.view = view;
    app.focused = Some("t1".into());
    apply_endpoint_app(&mut app, &ep, &env_with(&[]));
    app.reconcile_published_view();

    // Populate scrollback on BOTH split panes: t1 in app.pane and t2 in app.observers.
    let mut vt1 = hc_vt::Vt::new(80, 10, 64 * 1024);
    for i in 0..40 {
        vt1.feed(format!("pane-one-line-{i}\r\n").as_bytes());
    }
    app.pane.install_vt(vt1);

    let mut obs2 = app.new_tiled_pane();
    obs2.want(Some(Spec {
        terminal: "t2".into(),
        role: Role::Observe,
    }));
    let mut vt2 = hc_vt::Vt::new(80, 10, 64 * 1024);
    for i in 0..40 {
        vt2.feed(format!("pane-two-line-{i}\r\n").as_bytes());
    }
    obs2.install_vt(vt2);
    app.observers.insert("t2".into(), obs2);

    // Latch drift and sync.
    assert!(ep.core_pin().unwrap().verify("core-2").is_err());
    assert!(app.sync_core_drift());

    // Subsequent projections, reconciliations, and draw passes keep BOTH VTs intact.
    app.reconcile_published_view();
    let _ = draw_to(&mut app, 120, 30);
    assert!(app.displayed_pane("t1").and_then(|p| p.vt_ref()).is_some());
    assert!(app.displayed_pane("t2").and_then(|p| p.vt_ref()).is_some());

    // Switch focus from t1 -> t2 -> t1: neither VT is evicted or cleared, and
    // scrolling works on the focused pane (t2 via observer VT, t1 via pane VT).
    app.focused = Some("t2".into());
    app.refresh_projection();
    app.sync_target();
    app.sync_observers();
    assert!(app.displayed_pane("t1").and_then(|p| p.vt_ref()).is_some());
    assert!(app.displayed_pane("t2").and_then(|p| p.vt_ref()).is_some());
    let scrolled_t2 =
        app.pane_page_scroll(&term_key(hc_vt::Key::PageUp, Mods::SHIFT, KeyAction::Press));
    assert!(
        scrolled_t2,
        "Shift+PageUp must scroll focused observer pane t2 after drift"
    );

    app.focused = Some("t1".into());
    app.refresh_projection();
    app.sync_target();
    app.sync_observers();
    let scrolled_t1 =
        app.pane_page_scroll(&term_key(hc_vt::Key::PageUp, Mods::SHIFT, KeyAction::Press));
    assert!(
        scrolled_t1,
        "Shift+PageUp must scroll focused primary pane t1 after drift"
    );

    // Copy mode (`Ctrl+B [`) works on retained scrollback, and `Ctrl+B q` detaches cleanly.
    let _ = draw_to(&mut app, 120, 30);
    assert!(app.enter_copy_mode());
    assert_eq!(app.mode, crate::app::Mode::Copy);
    app.exit_copy_mode(false);
    assert_eq!(app.mode, crate::app::Mode::Normal);

    // Ctrl+B q -> quitting == true.
    app.on_input(
        UiEvent::Key(term_key(
            hc_vt::Key::Char('b'),
            Mods::CTRL,
            KeyAction::Press,
        )),
        120,
    );
    app.on_input(
        UiEvent::Key(term_key(
            hc_vt::Key::Char('q'),
            Mods::NONE,
            KeyAction::Press,
        )),
        120,
    );
    assert!(
        app.quitting,
        "Ctrl+B q must detach cleanly after core drift"
    );
}
