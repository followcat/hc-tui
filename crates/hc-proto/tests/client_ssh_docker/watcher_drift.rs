use crate::common;
use crate::fixtures::{
    SCRIPTED_METHODS, fixtures, hello_reply, json_line, script, sd_endpoint, timeout,
};
use hc_proto::client::{Client, Error as ClientError};
use hc_proto::endpoint::{CoreDrift, CorePin};
use hc_proto::subscribe::{SubscribeError, Subscription};
use hc_proto::watch::{Link, SubAttempt, View, WatchParams, Watcher};
use serde_json::json;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use tokio::io::AsyncWriteExt;

async fn wait_view(watcher: &Watcher, pred: impl Fn(&View) -> bool) -> View {
    timeout(async {
        loop {
            let v = watcher.view();
            if pred(&v) {
                break v;
            }
            watcher.changed_since(v.version).await;
        }
    })
    .await
}

async fn open_in_memory_core_a() -> (Client, Subscription) {
    let hello_framed = hello_reply("core-A", "box-a", true, 1, SCRIPTED_METHODS);
    let (rpc_client_io, rpc_server_io) = tokio::io::duplex(4096);
    let (rpc_sr, mut rpc_sw) = tokio::io::split(rpc_server_io);
    tokio::spawn(async move {
        let mut r = hc_proto::codec::Reader::new(rpc_sr);
        let _ = r.read_line().await;
        let _ = rpc_sw
            .write_all(format!("{hello_framed}\n").as_bytes())
            .await;
        while let Ok(Some(_)) = r.read_frame().await {}
    });
    let (rpc_cr, rpc_cw) = tokio::io::split(rpc_client_io);
    let client = Client::open(Box::pin(rpc_cr), Box::pin(rpc_cw), None)
        .await
        .unwrap();

    let hello_plain = hello_reply("core-A", "box-a", false, 1, SCRIPTED_METHODS);
    let sub_snap = json_line(&json!({
        "jsonrpc": "2.0",
        "id": 1,
        "result": { "seq": 1, "terminals": [common::minimal_terminal()] },
    }));
    let (sub_client_io, sub_server_io) = tokio::io::duplex(4096);
    let (sub_sr, mut sub_sw) = tokio::io::split(sub_server_io);
    tokio::spawn(async move {
        let mut r = hc_proto::codec::Reader::new(sub_sr);
        let _ = r.read_line().await;
        let _ = sub_sw
            .write_all(format!("{hello_plain}\n").as_bytes())
            .await;
        let _ = r.read_line().await;
        let _ = sub_sw.write_all(format!("{sub_snap}\n").as_bytes()).await;
        let _ = r.read_line().await;
    });
    let (sub_cr, sub_cw) = tokio::io::split(sub_client_io);
    let sub = Subscription::open(
        Box::pin(sub_cr),
        Box::pin(sub_cw),
        None,
        &hc_proto::events::SubscribeParams::default(),
    )
    .await
    .unwrap();

    (client, sub)
}

#[tokio::test]
async fn watcher_reconnects_same_core_id_and_latches_drift_on_core_change() {
    let ep = sd_endpoint("ssh+docker://host-a/dev-box", "default");
    let _ = std::fs::remove_file(fixtures().join("watcher_b.post_hello"));
    std::fs::write(fixtures().join("watcher.mode"), "a_drop").unwrap();

    let watch_params = WatchParams {
        documents: Vec::new(),
        reconnect_initial: Duration::from_millis(30),
        reconnect_max: Duration::from_millis(100),
        ..WatchParams::default()
    };
    let watcher = Watcher::connect(
        &ep,
        Some(script("watcher-switch").as_os_str()),
        watch_params,
    );

    // Wait for first Online snapshot from core-A.
    let first_gen = wait_view(&watcher, |v| v.link == Link::Online && v.generation >= 1)
        .await
        .generation;
    assert_eq!(ep.core_pin().unwrap().pinned().as_deref(), Some("core-A"));

    // Allow a second connect to core-A (same ID) to verify reconnect succeeds.
    let second_gen = wait_view(&watcher, |v| {
        v.link == Link::Online && v.generation > first_gen
    })
    .await
    .generation;
    assert!(second_gen > first_gen);
    assert_eq!(ep.core_pin().unwrap().drifted(), None);

    // Switch peer to core-B: Watcher reconnect must latch drift without
    // sending events.subscribe to core-B.
    let mut drift_rx = ep.core_pin().unwrap().subscribe_drift();
    std::fs::write(fixtures().join("watcher.mode"), "b").unwrap();

    let drift = timeout(drift_rx.wait_for(Option::is_some))
        .await
        .unwrap()
        .clone()
        .unwrap();
    assert_eq!(
        drift,
        CoreDrift {
            expected: "core-A".into(),
            actual: "core-B".into(),
        }
    );

    timeout(watcher.close()).await;
    let post_hello = std::fs::read(fixtures().join("watcher_b.post_hello")).unwrap();
    assert!(
        post_hello.is_empty(),
        "watcher must never send post-hello bytes to mismatched core-B, got {} bytes",
        post_hello.len()
    );
}

#[tokio::test]
async fn watcher_parks_terminally_with_zero_post_drift_retries() {
    let pin = CorePin::new();
    assert_eq!(pin.verify("core-A"), Ok(()));
    let sub_opens = Arc::new(AtomicUsize::new(0));
    let rpc_opens = Arc::new(AtomicUsize::new(0));

    let rpc: hc_proto::watch::OpenRpc = {
        let rpc_opens = Arc::clone(&rpc_opens);
        let pin = pin.clone();
        Arc::new(move || {
            let rpc_opens = Arc::clone(&rpc_opens);
            let pin = pin.clone();
            Box::pin(async move {
                let n = rpc_opens.fetch_add(1, Ordering::SeqCst);
                if n == 0 {
                    let (client, _sub) = open_in_memory_core_a().await;
                    Ok(client)
                } else {
                    let _ = pin.verify("core-B");
                    Err(ClientError::CoreMismatch {
                        expected: "core-A".into(),
                        actual: "core-B".into(),
                    })
                }
            })
        })
    };
    let sub: hc_proto::watch::OpenSub = {
        let sub_opens = Arc::clone(&sub_opens);
        let pin = pin.clone();
        Arc::new(move |_| {
            let sub_opens = Arc::clone(&sub_opens);
            let pin = pin.clone();
            Box::pin(async move {
                let n = sub_opens.fetch_add(1, Ordering::SeqCst);
                if n == 0 {
                    let (_client, sub) = open_in_memory_core_a().await;
                    SubAttempt::Subscribed(Box::new(sub))
                } else {
                    let _ = pin.verify("core-B");
                    SubAttempt::Failed(SubscribeError::Open(ClientError::CoreMismatch {
                        expected: "core-A".into(),
                        actual: "core-B".into(),
                    }))
                }
            })
        })
    };

    let watcher = Watcher::with_openers_and_pin(
        rpc,
        sub,
        WatchParams {
            documents: Vec::new(),
            reconnect_initial: Duration::from_millis(15),
            reconnect_max: Duration::from_millis(30),
            ..WatchParams::default()
        },
        Some(pin.clone()),
    );

    wait_view(&watcher, |v| {
        v.link == Link::Online && v.rpc == Link::Online && v.inventory.terminals().len() == 1
    })
    .await;

    // Latch drift and wait for terminal parking.
    assert!(pin.verify("core-B").is_err());
    let parked = wait_view(&watcher, |v| {
        v.link == Link::Stopped && v.rpc == Link::Stopped
    })
    .await;

    assert!(parked.inventory.is_offline());
    assert_eq!(parked.inventory.terminals().len(), 1);
    assert!(parked.notes.contains_key("core_drift"));

    let sub_at_park = sub_opens.load(Ordering::SeqCst);
    let rpc_at_park = rpc_opens.load(Ordering::SeqCst);
    assert_eq!(sub_at_park, 1);
    assert_eq!(rpc_at_park, 1);

    // Wait across multiple backoff intervals and send refresh commands: zero retries.
    watcher.refresh();
    watcher.refresh_machines();
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert_eq!(sub_opens.load(Ordering::SeqCst), sub_at_park);
    assert_eq!(rpc_opens.load(Ordering::SeqCst), rpc_at_park);

    timeout(watcher.close()).await;
}

#[tokio::test]
async fn watcher_started_with_already_drifted_core_pin_parks_with_zero_opens() {
    let pin = CorePin::new();
    assert_eq!(pin.verify("core-A"), Ok(()));
    assert!(pin.verify("core-B").is_err());

    let opens = Arc::new(AtomicUsize::new(0));
    let rpc: hc_proto::watch::OpenRpc = {
        let opens = Arc::clone(&opens);
        Arc::new(move || {
            let opens = Arc::clone(&opens);
            Box::pin(async move {
                opens.fetch_add(1, Ordering::SeqCst);
                Err(ClientError::Closed)
            })
        })
    };
    let sub: hc_proto::watch::OpenSub = {
        let opens = Arc::clone(&opens);
        Arc::new(move |_| {
            let opens = Arc::clone(&opens);
            Box::pin(async move {
                opens.fetch_add(1, Ordering::SeqCst);
                SubAttempt::Failed(SubscribeError::Open(ClientError::Closed))
            })
        })
    };

    let watcher = Watcher::with_openers_and_pin(
        rpc,
        sub,
        WatchParams {
            documents: Vec::new(),
            reconnect_initial: Duration::from_millis(15),
            reconnect_max: Duration::from_millis(30),
            ..WatchParams::default()
        },
        Some(pin),
    );

    let view = wait_view(&watcher, |v| {
        v.version >= 1 && v.link == Link::Stopped && v.rpc == Link::Stopped
    })
    .await;

    watcher.refresh();
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(opens.load(Ordering::SeqCst), 0);
    assert_eq!(view.link, Link::Stopped);
    assert_eq!(view.rpc, Link::Stopped);
    assert!(view.inventory.is_offline());
    assert!(view.notes.contains_key("core_drift"));

    timeout(watcher.close()).await;
}

#[tokio::test]
async fn watcher_drift_first_and_stop_first_produce_identical_offline_stopped_views() {
    use std::sync::mpsc;

    let make_live_watcher = |pin: CorePin| {
        let rpc: hc_proto::watch::OpenRpc = Arc::new(move || {
            Box::pin(async move {
                let (client, _sub) = open_in_memory_core_a().await;
                Ok(client)
            })
        });
        let sub: hc_proto::watch::OpenSub = Arc::new(move |_| {
            Box::pin(async move {
                let (_client, sub) = open_in_memory_core_a().await;
                SubAttempt::Subscribed(Box::new(sub))
            })
        });
        Watcher::with_openers_and_pin(
            rpc,
            sub,
            WatchParams {
                documents: Vec::new(),
                reconnect_initial: Duration::from_millis(20),
                reconnect_max: Duration::from_millis(40),
                ..WatchParams::default()
            },
            Some(pin),
        )
    };

    // 1. Drift-first ordering.
    let pin1 = CorePin::new();
    assert_eq!(pin1.verify("core-A"), Ok(()));
    let w1 = make_live_watcher(pin1.clone());
    wait_view(&w1, |v| {
        v.link == Link::Online && v.rpc == Link::Online && v.inventory.terminals().len() == 1
    })
    .await;
    assert!(pin1.verify("core-B").is_err());
    wait_view(&w1, |v| v.link == Link::Stopped && v.rpc == Link::Stopped).await;
    w1.stop();
    let v1 = w1.view();

    // 2. Stop-first ordering: hold a watch::Ref so CorePin::drifted() is latched
    //    while watch notification is still blocked, then fire watcher.stop() so
    //    the biased stop arm runs Actor::shutdown() ahead of the drift arm.
    let pin2 = CorePin::new();
    assert_eq!(pin2.verify("core-A"), Ok(()));
    let w2 = make_live_watcher(pin2.clone());
    let v2_online = wait_view(&w2, |v| {
        v.link == Link::Online && v.rpc == Link::Online && v.inventory.terminals().len() == 1
    })
    .await;

    let rx2 = pin2.subscribe_drift();
    let hold = rx2.borrow();
    let (done_tx, done_rx) = mpsc::channel();
    let pin2_bg = pin2.clone();
    let bg = std::thread::spawn(move || {
        let _ = pin2_bg.verify("core-B");
        let _ = done_tx.send(());
    });
    while pin2.drifted().is_none() {
        std::thread::yield_now();
    }
    w2.stop();
    let v2 = wait_view(&w2, |v| {
        v.version > v2_online.version && v.link == Link::Stopped && v.rpc == Link::Stopped
    })
    .await;
    drop(hold);
    done_rx.recv_timeout(Duration::from_secs(2)).unwrap();
    bg.join().unwrap();

    assert_eq!(v1.link, Link::Stopped);
    assert_eq!(v2.link, Link::Stopped);
    assert_eq!(v1.rpc, Link::Stopped);
    assert_eq!(v2.rpc, Link::Stopped);
    assert!(v1.inventory.is_offline());
    assert!(v2.inventory.is_offline());
    assert_eq!(v1.inventory.terminals().len(), 1);
    assert_eq!(v2.inventory.terminals().len(), 1);
    assert_eq!(v1.notes.get("core_drift"), v2.notes.get("core_drift"));
    assert!(v1.notes.contains_key("core_drift"));

    timeout(w1.close()).await;
    timeout(w2.close()).await;
}
