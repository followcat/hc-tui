use crate::common::attach::{observer, params};
use crate::common::scratch::TestDir;
use crate::fixtures::{
    FULL_METHODS, SCRIPTED_METHODS, fixtures, hello_reply, script, sd_endpoint, timeout,
    write_script,
};
use hc_proto::client::{
    Attach, AttachConn, AttachError, Client, ConnectParts, Error as ClientError,
    shared_rpc_counted, shared_rpc_with_pin,
};
use hc_proto::endpoint::CorePin;
use hc_proto::stats::ConnStats;
use hc_proto::subscribe::{SubscribeError, Subscription};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use tokio::io::AsyncWriteExt;
use tokio::sync::Notify;

fn assert_mismatch_a_to_b(err: ClientError) {
    match err {
        ClientError::CoreMismatch { expected, actual } => {
            assert_eq!(expected, "core-A");
            assert_eq!(actual, "core-B");
        }
        other => panic!("expected CoreMismatch(core-A -> core-B), got {other:?}"),
    }
}

#[tokio::test]
async fn post_latch_pre_spawn_admission_spawns_zero_children_across_all_entrypoints() {
    let dir = TestDir::new("hct-drift-prespawn");
    let spawned = dir.join("spawned");
    let sentinel = dir.join("sentinel");
    write_script(
        &sentinel,
        &format!("echo spawned >> '{}'\nexit 1", spawned.display()),
    );

    let ep = sd_endpoint("ssh+docker://host-a/dev-box", "default");
    let pin = ep.core_pin().unwrap();
    assert_eq!(pin.verify("core-A"), Ok(()));
    assert!(pin.verify("core-B").is_err());

    let stats = Arc::new(ConnStats::default());

    // 1. Client::connect_counted
    assert_mismatch_a_to_b(
        timeout(Client::connect_counted(
            &ep,
            Some(sentinel.as_os_str()),
            &stats,
        ))
        .await
        .unwrap_err(),
    );

    // 2. Subscription::connect_counted
    match timeout(Subscription::connect_counted(
        &ep,
        Some(sentinel.as_os_str()),
        &hc_proto::events::SubscribeParams::default(),
        &stats,
    ))
    .await
    .unwrap_err()
    {
        SubscribeError::Open(e) => assert_mismatch_a_to_b(e),
        other => panic!("expected Open(CoreMismatch), got {other:?}"),
    }

    // 3. shared_rpc_counted
    let rpc = shared_rpc_counted(
        ep.clone(),
        Some(sentinel.clone().into_os_string()),
        Arc::clone(&stats),
    );
    assert_mismatch_a_to_b(timeout(rpc()).await.unwrap_err());

    // 4. Dedicated Attach::connect
    match timeout(Attach::connect(
        &ep,
        Some(sentinel.as_os_str()),
        &observer(),
    ))
    .await
    .unwrap_err()
    {
        AttachError::Open(e) => assert_mismatch_a_to_b(e),
        other => panic!("expected Open(CoreMismatch), got {other:?}"),
    }

    // 5. Shared AttachConn
    let attach_conn = AttachConn::with_stats(
        ep.clone(),
        Some(sentinel.into_os_string()),
        Arc::clone(&stats),
    );
    match timeout(attach_conn.attach(&params())).await.unwrap_err() {
        AttachError::Open(e) => assert_mismatch_a_to_b(e),
        other => panic!("expected Open(CoreMismatch), got {other:?}"),
    }

    assert!(
        !spawned.exists(),
        "no transport child may be spawned after CoreDrift latches"
    );
    assert_eq!(stats.snapshot().connects, 0);
}

#[tokio::test]
async fn inflight_open_fails_closed_at_hello_with_zero_post_hello_bytes_when_drift_latches() {
    let dir = TestDir::new("hct-drift-inflight");
    let ready = dir.join("ready");
    let go = dir.join("go");
    let post_hello = dir.join("post_hello");
    let gate_script = dir.join("gate-core-a");
    let hello_a_full = hello_reply("core-A", "box-a", true, 1, FULL_METHODS);
    write_script(
        &gate_script,
        &format!(
            "IFS= read -r _hello\n\
             : > '{ready}'\n\
             while [ ! -f '{go}' ]; do sleep 0.01; done\n\
             : > '{post_hello}'\n\
             printf '%s\\n' '{hello_a_full}'\n\
             cat >> '{post_hello}'",
            ready = ready.display(),
            go = go.display(),
            post_hello = post_hello.display(),
        ),
    );

    let ep = sd_endpoint("ssh+docker://host-a/dev-box", "default");
    assert_eq!(ep.core_pin().unwrap().verify("core-A"), Ok(()));
    let stats = Arc::new(ConnStats::default());

    let ep_task = ep.clone();
    let stats_task = Arc::clone(&stats);
    let script_os = gate_script.into_os_string();
    let handle = tokio::spawn(async move {
        Client::connect_counted(&ep_task, Some(script_os.as_os_str()), &stats_task).await
    });

    // Wait until the transport child has spawned and received hello.
    timeout(async {
        while !ready.exists() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;

    // Latch drift while the core-A open is still awaiting its hello reply.
    assert!(ep.core_pin().unwrap().verify("core-B").is_err());
    std::fs::write(&go, b"1").unwrap();

    assert_mismatch_a_to_b(timeout(handle).await.unwrap().unwrap_err());
    assert_eq!(stats.snapshot().connects, 0);
    let trailing = std::fs::read(&post_hello).unwrap();
    assert!(
        trailing.is_empty(),
        "in-flight open failing closed at hello must send 0 post-hello bytes, got {}",
        trailing.len()
    );
}

#[tokio::test]
async fn shared_rpc_and_attach_conn_cached_and_connecting_waiters_fail_closed_before_publication() {
    // Part A: Cached Stage::Live handles in SharedRpc and AttachConn fail closed
    // immediately on drift without spawning new transports.
    let ep = sd_endpoint("ssh+docker://host-a/dev-box", "default");
    let rpc_stats = Arc::new(ConnStats::default());
    let attach_stats = Arc::new(ConnStats::default());
    let rpc = shared_rpc_counted(
        ep.clone(),
        Some(script("rpc-core-a").into_os_string()),
        Arc::clone(&rpc_stats),
    );
    let attach_conn = AttachConn::with_stats(
        ep.clone(),
        Some(script("attach-core-a").into_os_string()),
        Arc::clone(&attach_stats),
    );

    let live_rpc = timeout(rpc()).await.unwrap();
    let live_attach = timeout(attach_conn.attach(&params())).await.unwrap();
    assert_eq!(rpc_stats.snapshot().connects, 1);
    assert_eq!(attach_stats.snapshot().connects, 1);

    assert!(ep.core_pin().unwrap().verify("core-B").is_err());

    assert_mismatch_a_to_b(timeout(rpc()).await.unwrap_err());
    match timeout(attach_conn.attach(&params())).await.unwrap_err() {
        AttachError::Open(e) => assert_mismatch_a_to_b(e),
        other => panic!("expected Open(CoreMismatch), got {other:?}"),
    }
    assert_eq!(rpc_stats.snapshot().connects, 1);
    assert_eq!(attach_stats.snapshot().connects, 1);
    drop(live_attach);
    drop(live_rpc);

    // Part B: SharedRpc Stage::Connecting initiator + concurrent waiter fail
    // closed without publishing Stage::Live when drift latches before publication.
    let rpc_pin = CorePin::new();
    assert_eq!(rpc_pin.verify("core-A"), Ok(()));
    let rpc_opens = Arc::new(AtomicUsize::new(0));
    let rpc_opened = Arc::new(Notify::new());
    let rpc_release = Arc::new(Notify::new());
    let rpc_gated = {
        let rpc_opens = Arc::clone(&rpc_opens);
        let rpc_opened = Arc::clone(&rpc_opened);
        let rpc_release = Arc::clone(&rpc_release);
        shared_rpc_with_pin(rpc_pin.clone(), move || {
            let rpc_opens = Arc::clone(&rpc_opens);
            let rpc_opened = Arc::clone(&rpc_opened);
            let rpc_release = Arc::clone(&rpc_release);
            async move {
                rpc_opens.fetch_add(1, Ordering::SeqCst);
                let (client_io, server_io) = tokio::io::duplex(4096);
                let (server_read, mut server_write) = tokio::io::split(server_io);
                let hello_a = hello_reply("core-A", "box-a", true, 1, SCRIPTED_METHODS);
                tokio::spawn(async move {
                    let mut r = hc_proto::codec::Reader::new(server_read);
                    let _ = r.read_line().await;
                    let _ = server_write
                        .write_all(format!("{hello_a}\n").as_bytes())
                        .await;
                    let _ = r.read_frame().await;
                });
                let (cr, cw) = tokio::io::split(client_io);
                let client = Client::open(Box::pin(cr), Box::pin(cw), None).await?;
                rpc_opened.notify_one();
                rpc_release.notified().await;
                Ok(client)
            }
        })
    };

    let w1 = tokio::spawn({
        let rpc_gated = Arc::clone(&rpc_gated);
        async move { rpc_gated().await }
    });
    timeout(rpc_opened.notified()).await;
    let w2 = tokio::spawn({
        let rpc_gated = Arc::clone(&rpc_gated);
        async move { rpc_gated().await }
    });
    for _ in 0..8 {
        tokio::task::yield_now().await;
    }
    assert!(rpc_pin.verify("core-B").is_err());
    rpc_release.notify_one();

    for res in [timeout(w1).await.unwrap(), timeout(w2).await.unwrap()] {
        assert_mismatch_a_to_b(res.unwrap_err());
    }
    assert_eq!(rpc_opens.load(Ordering::SeqCst), 1);
    assert_mismatch_a_to_b(timeout(rpc_gated()).await.unwrap_err());
    assert_eq!(rpc_opens.load(Ordering::SeqCst), 1);

    // Part C: AttachConn Stage::Connecting initiator + concurrent waiter fail
    // closed without publishing Stage::Live when drift latches after negotiate.
    let attach_pin = CorePin::new();
    assert_eq!(attach_pin.verify("core-A"), Ok(()));
    let attach_opens = Arc::new(AtomicUsize::new(0));
    let attach_negotiated = Arc::new(Notify::new());
    let attach_release = Arc::new(Notify::new());
    let attach_gated = {
        let attach_opens = Arc::clone(&attach_opens);
        let attach_negotiated = Arc::clone(&attach_negotiated);
        let attach_release = Arc::clone(&attach_release);
        AttachConn::with_connector_and_pin(
            attach_pin.clone(),
            move || {
                let attach_opens = Arc::clone(&attach_opens);
                async move {
                    attach_opens.fetch_add(1, Ordering::SeqCst);
                    let (client_io, server_io) = tokio::io::duplex(4096);
                    let (server_read, mut server_write) = tokio::io::split(server_io);
                    let hello_a = hello_reply("core-A", "box-a", true, 1, SCRIPTED_METHODS);
                    tokio::spawn(async move {
                        let mut r = hc_proto::codec::Reader::new(server_read);
                        let _ = r.read_line().await;
                        let _ = server_write
                            .write_all(format!("{hello_a}\n").as_bytes())
                            .await;
                        assert!(
                            r.read_frame().await.unwrap().is_none(),
                            "unpublished AttachConn must never send post-hello frames"
                        );
                    });
                    let (cr, cw) = tokio::io::split(client_io);
                    Ok(ConnectParts {
                        read: Box::pin(cr),
                        write: Box::pin(cw),
                        guard: None,
                    })
                }
            },
            move || {
                let attach_negotiated = Arc::clone(&attach_negotiated);
                let attach_release = Arc::clone(&attach_release);
                async move {
                    attach_negotiated.notify_one();
                    attach_release.notified().await;
                }
            },
        )
    };

    let aw1 = tokio::spawn({
        let attach_gated = attach_gated.clone();
        async move { attach_gated.attach(&params()).await }
    });
    timeout(attach_negotiated.notified()).await;
    let aw2 = tokio::spawn({
        let attach_gated = attach_gated.clone();
        async move { attach_gated.attach(&params()).await }
    });
    for _ in 0..8 {
        tokio::task::yield_now().await;
    }
    assert!(attach_pin.verify("core-B").is_err());
    attach_release.notify_one();

    for res in [timeout(aw1).await.unwrap(), timeout(aw2).await.unwrap()] {
        match res.unwrap_err() {
            AttachError::Open(e) => assert_mismatch_a_to_b(e),
            other => panic!("expected Open(CoreMismatch), got {other:?}"),
        }
    }
    assert_eq!(attach_opens.load(Ordering::SeqCst), 1);
    assert_eq!(attach_gated.channel_map_len(), 0);
    assert_eq!(attach_gated.attach_call_count(), 0);
    assert!(matches!(
        timeout(attach_gated.attach(&params())).await.unwrap_err(),
        AttachError::Open(ClientError::CoreMismatch { .. })
    ));
    assert_eq!(attach_opens.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn concurrent_first_handshakes_with_differing_ids_resolve_atomically() {
    let ep = sd_endpoint("ssh+docker://host-a/dev-box", "default");
    let stats = Arc::new(ConnStats::default());
    let s1 = script("race-r1");
    let s2 = script("race-r2");

    let (res1, res2) = timeout(async {
        tokio::join!(
            Client::connect_counted(&ep, Some(s1.as_os_str()), &stats),
            Client::connect_counted(&ep, Some(s2.as_os_str()), &stats),
        )
    })
    .await;

    let (winner, loser_err, loser_log) = match (res1, res2) {
        (Ok(c), Err(e)) => (c, e, fixtures().join("race-r2.post_hello")),
        (Err(e), Ok(c)) => (c, e, fixtures().join("race-r1.post_hello")),
        (Ok(_), Ok(_)) => panic!("both differing first handshakes must not succeed"),
        (Err(e1), Err(e2)) => panic!("one handshake must win: e1={e1:?}, e2={e2:?}"),
    };

    let pinned = ep.core_pin().unwrap().pinned().unwrap();
    match loser_err {
        ClientError::CoreMismatch { expected, actual } => {
            assert_eq!(expected, pinned);
            assert_ne!(actual, pinned);
        }
        other => panic!("expected CoreMismatch for race loser, got {other:?}"),
    }
    assert_eq!(stats.snapshot().connects, 1);
    assert!(ep.core_pin().unwrap().drifted().is_some());
    assert!(
        std::fs::read(&loser_log).unwrap().is_empty(),
        "losing peer must receive hello ONLY"
    );

    timeout(winner.close()).await.unwrap();
}
