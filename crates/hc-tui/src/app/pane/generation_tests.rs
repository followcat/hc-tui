use super::*;

fn mouse(action: hc_vt::MouseAction) -> hc_vt::MouseInput {
    hc_vt::MouseInput {
        action,
        button: Some(hc_vt::MouseButton::Left),
        mods: Mods::NONE,
        position: hc_vt::MousePosition::Cell { column: 1, row: 1 },
    }
}

#[tokio::test]
async fn mouse_taps_never_queue_in_down_or_survive_retry() {
    let (mut pane, mut events, _accepted) = rig();
    pane.want(Some(spec(Role::Active)));
    let original = pane.generation();
    assert!(pane.mouse(mouse(hc_vt::MouseAction::Press)));
    pane.on_event(
        PaneEv::Failed {
            generation: original,
            why: "offline".into(),
            permanent: false,
        },
        Instant::now(),
    );
    assert!(!pane.mouse(mouse(hc_vt::MouseAction::Release)));
    assert!(!pane.mouse(mouse(hc_vt::MouseAction::Press)));
    pane.fire_retry(Instant::now() + Duration::from_secs(20));
    assert_ne!(pane.generation(), original);
    assert_eq!(pane.input_backlog().0, 0);
    assert!(pane.take_input_rejection().is_some());
    events.close();
}

#[tokio::test]
async fn observer_handshake_has_no_display_claim() {
    let (mut pane, _events, mut accepted) = rig();
    let facts = HostFacts {
        cell_px: Some((10, 20)),
        ..Default::default()
    };
    pane.set_host_facts(facts);
    pane.want(Some(spec(Role::Observe)));
    let (_core, params) = timeout(T, accepted.recv()).await.unwrap().unwrap();
    assert!(params.observe);
    assert!(params.display.is_none());
}

#[tokio::test]
async fn cancelling_shutdown_aborts_the_owned_drain_and_writer() {
    let (mut pane, _events, _accepted) = rig();
    let writer = tokio::spawn(std::future::pending::<Result<(), String>>());
    let writer_abort = writer.abort_handle();
    let reader = tokio::spawn(std::future::pending::<()>());
    let reader_abort = reader.abort_handle();
    let done = tokio::spawn(std::future::pending::<Result<(), String>>());
    let done_abort = done.abort_handle();
    pane.closing.push(Closing {
        route: 1,
        terminal: "t1".into(),
        done,
        writer_abort: writer_abort.clone(),
        reader_abort: reader_abort.clone(),
    });
    assert!(
        timeout(Duration::from_millis(5), pane.shutdown())
            .await
            .is_err()
    );
    timeout(T, async {
        while !writer_abort.is_finished()
            || !done_abort.is_finished()
            || !reader_abort.is_finished()
        {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert!(writer.await.unwrap_err().is_cancelled());
    assert!(reader.await.unwrap_err().is_cancelled());
}

#[tokio::test]
async fn dropping_a_drain_before_its_first_poll_aborts_its_real_reader() {
    let (mut pane, mut events, mut accepted) = rig();
    pane.want(Some(spec(Role::Observe)));
    let mut _silent_peer = serve(&mut accepted, true).await;
    step_until_live(&mut pane, &mut events).await;
    paint(&mut pane, &mut events, &mut _silent_peer, b"ready").await;
    let State::Live(live) = &pane.state else {
        unreachable!()
    };
    let reader = live.reader.abort_handle();
    let writer = live.writer.abort_handle();
    let route = pane.park_outgoing().unwrap();
    pane.unpark(route);
    let drain = pane.closing.last().unwrap().done.abort_handle();
    // No await here: on this current-thread runtime the drain has not polled.
    drop(pane);
    timeout(T, async {
        while !reader.is_finished() || !writer.is_finished() || !drain.is_finished() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn core_mismatch_open_failure_parks_permanently_and_discards_pending_input() {
    let (ev_tx, mut ev_rx) = mpsc::channel(32);
    let open: OpenAttach = Arc::new(|_| {
        Box::pin(async {
            Err(AttachError::Open(hc_proto::client::Error::CoreMismatch {
                expected: "core-A".into(),
                actual: "core-B".into(),
            }))
        })
    });
    let mut pane = Pane::new(ev_tx, open);
    pane.want(Some(spec(Role::Active)));
    pane.paste(b"buffered-secret");
    assert!(pane.pending_has_paste());

    let ev = timeout(T, ev_rx.recv()).await.unwrap().unwrap();
    pane.on_event(ev, Instant::now());

    assert!(matches!(
        pane.state,
        State::Gone {
            permanent: true,
            ..
        }
    ));
    assert!(pane.next_wake().is_none(), "CoreMismatch must never retry");
    assert_eq!(pane.input_backlog().0, 0);
    assert!(!pane.pending_has_paste());
    assert!(pane.take_input_rejection().is_some());

    // Subsequent input is rejected.
    pane.paste(b"after-mismatch");
    assert_eq!(pane.input_backlog().0, 0);
    assert!(pane.take_input_rejection().is_some());
}

#[tokio::test]
async fn park_permanent_invalidates_queued_events_guards_on_opened_and_preserves_vt() {
    let (mut pane, mut events, mut accepted) = rig();
    pane.want(Some(spec(Role::Active)));
    let mut peer = serve(&mut accepted, true).await;
    step_until_live(&mut pane, &mut events).await;
    paint(&mut pane, &mut events, &mut peer, b"retained-scrollback").await;
    assert!(pane.vt().is_some());

    let old_gen = pane.generation();
    let old_attach = match &pane.state {
        State::Live(live) => Arc::clone(&live.attach),
        _ => unreachable!(),
    };
    // Queue pending human input (e.g. while opening/live) before parking.
    pane.pending
        .push_back(Pending::Paste(b"queued-text".to_vec()));
    pane.pending_bytes += b"queued-text".len();

    pane.park_permanent("remote core changed".into());

    assert_ne!(pane.generation(), old_gen);
    assert!(matches!(
        pane.state,
        State::Gone {
            permanent: true,
            ..
        }
    ));
    assert!(pane.next_wake().is_none());
    assert_eq!(pane.input_backlog().0, 0);
    assert!(
        pane.vt().is_some(),
        "park_permanent must preserve VT scrollback"
    );

    // Stale queued events carrying the old generation are ignored.
    let now = Instant::now();
    pane.on_event(
        PaneEv::Opened {
            generation: old_gen,
            attach: Arc::clone(&old_attach),
        },
        now,
    );
    pane.on_event(
        PaneEv::Out {
            generation: old_gen,
            out: Output::Data(b"stale".to_vec()),
        },
        now,
    );
    pane.on_event(
        PaneEv::WriterProgress {
            generation: old_gen,
        },
        now,
    );
    pane.on_event(
        PaneEv::Failed {
            generation: old_gen,
            why: "stale".into(),
            permanent: false,
        },
        now,
    );
    pane.on_event(
        PaneEv::Ended {
            generation: old_gen,
        },
        now,
    );
    // Even a direct same-generation `Opened` cannot overwrite permanent `Gone`.
    let current_gen = pane.generation();
    pane.on_event(
        PaneEv::Opened {
            generation: current_gen,
            attach: old_attach,
        },
        now,
    );
    assert!(matches!(
        pane.state,
        State::Gone {
            permanent: true,
            ..
        }
    ));

    // Subsequent input is rejected cleanly.
    pane.paste(b"rejected");
    assert_eq!(pane.input_backlog().0, 0);
    assert!(pane.take_input_rejection().is_some());
}

#[tokio::test]
async fn park_permanent_aborts_parked_and_closing_drains_without_sending_bytes() {
    // 1. Closing drain with queued pending input: abort before any byte hits the wire.
    let (mut pane, mut events, mut accepted) = rig();
    pane.want(Some(spec(Role::Active)));
    let mut peer = serve(&mut accepted, true).await;
    step_until_live(&mut pane, &mut events).await;
    paint(&mut pane, &mut events, &mut peer, b"live-screen").await;

    let State::Live(live) = &pane.state else {
        unreachable!()
    };
    let reader = live.reader.abort_handle();
    let writer = live.writer.abort_handle();
    let route = pane.park_outgoing().unwrap();
    pane.push_parked_pending(route, b"must-not-drain".to_vec());
    pane.unpark(route);
    let drain = pane.closing.last().unwrap().done.abort_handle();

    // Immediately park permanently before the drain task polls.
    pane.park_permanent("remote core changed".into());
    assert!(pane.parked.is_empty());
    assert!(pane.closing.is_empty());

    timeout(T, async {
        while !reader.is_finished() || !writer.is_finished() || !drain.is_finished() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();

    // Verify no queued drain DATA frame arrived on the peer wire before EOF/close.
    let drained_data = timeout(Duration::from_millis(200), async {
        let mut saw_forbidden = false;
        while let Some(frame) = peer.try_read_frame().await {
            if frame.kind == hc_proto::frame::Kind::Data
                && frame
                    .payload
                    .windows(b"must-not-drain".len())
                    .any(|w| w == b"must-not-drain")
            {
                saw_forbidden = true;
            }
        }
        saw_forbidden
    })
    .await;
    assert_ne!(
        drained_data,
        Ok(true),
        "aborted Closing drain must not send queued drain bytes to the wire"
    );

    // 2. Also verify an active parked route (not yet unparked) has reader & writer aborted.
    let (mut pane2, mut events2, mut accepted2) = rig();
    pane2.want(Some(spec(Role::Active)));
    let mut peer2 = serve(&mut accepted2, true).await;
    step_until_live(&mut pane2, &mut events2).await;
    paint(&mut pane2, &mut events2, &mut peer2, b"parked-screen").await;
    let State::Live(live2) = &pane2.state else {
        unreachable!()
    };
    let p_reader = live2.reader.abort_handle();
    let p_writer = live2.writer.abort_handle();
    let _route2 = pane2.park_outgoing().unwrap();
    assert_eq!(pane2.parked.len(), 1);
    pane2.park_permanent("remote core changed".into());
    assert!(pane2.parked.is_empty());
    timeout(T, async {
        while !p_reader.is_finished() || !p_writer.is_finished() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
}
