use crate::common::attach::{observer, params};
use crate::fixtures::{fixtures, script, sd_endpoint, timeout};
use hc_proto::client::{
    Attach, AttachConn, AttachError, Client, Error as ClientError, Output, shared_rpc_counted,
};
use hc_proto::endpoint::CoreDrift;
use hc_proto::events::ServerNotification;
use hc_proto::stats::ConnStats;
use hc_proto::subscribe::{SubscribeError, Subscription};
use hc_proto::terminal::ListParams;
use std::sync::Arc;

#[tokio::test]
async fn client_connect_counted_pins_core_id_and_fails_closed_before_discover() {
    let ep = sd_endpoint("ssh+docker://alice@host-a/dev-box", "default");
    let stats = Arc::new(ConnStats::default());

    // First connect pins core-A and succeeds.
    let client = timeout(Client::connect_counted(
        &ep,
        Some(script("rpc-core-a").as_os_str()),
        &stats,
    ))
    .await
    .unwrap();
    assert_eq!(ep.core_pin().unwrap().pinned().as_deref(), Some("core-A"));
    assert_eq!(stats.snapshot().connects, 1);
    let list = timeout(client.terminal_list(ListParams::default()))
        .await
        .unwrap();
    assert_eq!(list.terminals.len(), 1);
    timeout(client.close()).await.unwrap();

    // Reconnect with same core.id succeeds.
    let client2 = timeout(Client::connect_counted(
        &ep,
        Some(script("rpc-core-a").as_os_str()),
        &stats,
    ))
    .await
    .unwrap();
    assert_eq!(stats.snapshot().connects, 2);
    timeout(client2.close()).await.unwrap();

    // Subsequent connect returning core-B fails closed BEFORE rpc.discover and
    // without incrementing stats.connects.
    let err = timeout(Client::connect_counted(
        &ep,
        Some(script("rpc-core-b-probe").as_os_str()),
        &stats,
    ))
    .await
    .unwrap_err();
    match err {
        ClientError::CoreMismatch { expected, actual } => {
            assert_eq!(expected, "core-A");
            assert_eq!(actual, "core-B");
        }
        other => panic!("expected CoreMismatch, got {other:?}"),
    }
    assert_eq!(stats.snapshot().connects, 2);
    assert_eq!(
        ep.core_pin().unwrap().drifted(),
        Some(CoreDrift {
            expected: "core-A".into(),
            actual: "core-B".into(),
        })
    );
    let post_hello = std::fs::read(fixtures().join("rpc-core-b-probe.post_hello")).unwrap();
    assert!(
        post_hello.is_empty(),
        "mismatched peer must receive hello ONLY, got {} bytes: {:?}",
        post_hello.len(),
        String::from_utf8_lossy(&post_hello)
    );
}

#[tokio::test]
async fn subscription_connect_counted_pins_core_id_and_blocks_events_subscribe_on_mismatch() {
    let ep = sd_endpoint("ssh+docker://host-a/dev-box", "default");
    let stats = Arc::new(ConnStats::default());
    let sub_params = hc_proto::events::SubscribeParams::default();

    let mut sub = timeout(Subscription::connect_counted(
        &ep,
        Some(script("sub-core-a").as_os_str()),
        &sub_params,
        &stats,
    ))
    .await
    .unwrap();
    assert_eq!(stats.snapshot().connects, 1);
    assert_eq!(sub.snapshot().terminals.len(), 1);
    let notif = timeout(sub.recv()).await.unwrap();
    assert!(matches!(notif, ServerNotification::Event(_)));
    timeout(sub.close()).await.unwrap();

    // Same core.id reconnect succeeds.
    let mut sub2 = timeout(Subscription::connect_counted(
        &ep,
        Some(script("sub-core-a").as_os_str()),
        &sub_params,
        &stats,
    ))
    .await
    .unwrap();
    assert_eq!(stats.snapshot().connects, 2);
    let notif2 = timeout(sub2.recv()).await.unwrap();
    assert!(matches!(notif2, ServerNotification::Event(_)));
    timeout(sub2.close()).await.unwrap();

    // Differing core.id fails closed before events.subscribe.
    let err = timeout(Subscription::connect_counted(
        &ep,
        Some(script("sub-core-b-probe").as_os_str()),
        &sub_params,
        &stats,
    ))
    .await
    .unwrap_err();
    match err {
        SubscribeError::Open(ClientError::CoreMismatch { expected, actual }) => {
            assert_eq!(expected, "core-A");
            assert_eq!(actual, "core-B");
        }
        other => panic!("expected Open(CoreMismatch), got {other:?}"),
    }
    assert_eq!(stats.snapshot().connects, 2);
    let post_hello = std::fs::read(fixtures().join("sub-core-b-probe.post_hello")).unwrap();
    assert!(
        post_hello.is_empty(),
        "mismatched subscription peer must receive hello ONLY, got {} bytes",
        post_hello.len()
    );
}

#[tokio::test]
async fn shared_rpc_and_dedicated_and_shared_attach_enforce_core_pin() {
    // 1. shared_rpc pins core-A, drops, reconnects to core-A, then rejects core-B
    //    on its own isolated endpoint.
    let ep_rpc = sd_endpoint("ssh+docker://host-a/dev-box", "work");
    let rpc_stats = Arc::new(ConnStats::default());
    std::fs::write(fixtures().join("shared_rpc.mode"), "a_drop").unwrap();
    let rpc = shared_rpc_counted(
        ep_rpc.clone(),
        Some(script("shared-rpc-switch").into_os_string()),
        Arc::clone(&rpc_stats),
    );
    let c1 = timeout(rpc()).await.unwrap();
    let list = timeout(c1.terminal_list(ListParams::default()))
        .await
        .unwrap();
    assert_eq!(list.terminals.len(), 1);
    assert_eq!(rpc_stats.snapshot().connects, 1);
    timeout(c1.closed()).await;

    // Reconnect with same core.id succeeds.
    std::fs::write(fixtures().join("shared_rpc.mode"), "a_drop").unwrap();
    let c2 = timeout(rpc()).await.unwrap();
    let _ = timeout(c2.terminal_list(ListParams::default()))
        .await
        .unwrap();
    assert_eq!(rpc_stats.snapshot().connects, 2);
    timeout(c2.closed()).await;

    // Switch shared_rpc to core-B -> CoreMismatch, 0 post-hello bytes.
    std::fs::write(fixtures().join("shared_rpc.mode"), "b").unwrap();
    let err = timeout(rpc()).await.unwrap_err();
    assert!(matches!(
        err,
        ClientError::CoreMismatch {
            ref expected,
            ref actual
        } if expected == "core-A" && actual == "core-B"
    ));
    assert_eq!(rpc_stats.snapshot().connects, 2);
    assert!(
        std::fs::read(fixtures().join("shared_rpc_b.post_hello"))
            .unwrap()
            .is_empty()
    );

    // 2. Dedicated Attach::connect on its own isolated endpoint pins core-A and
    //    rejects core-B at hello before terminal.attach.
    let ep_ded = sd_endpoint("ssh+docker://host-a/dev-box", "work");
    let dedicated = timeout(Attach::connect(
        &ep_ded,
        Some(script("attach-core-a").as_os_str()),
        &observer(),
    ))
    .await
    .unwrap();
    let out = timeout(dedicated.recv()).await.unwrap();
    assert!(matches!(out, Output::Data(ref b) if b == b"hello-pane"));
    drop(dedicated);

    let err = timeout(Attach::connect(
        &ep_ded,
        Some(script("attach-core-b-probe").as_os_str()),
        &observer(),
    ))
    .await
    .unwrap_err();
    assert!(matches!(
        err,
        AttachError::Open(ClientError::CoreMismatch {
            ref expected,
            ref actual
        }) if expected == "core-A" && actual == "core-B"
    ));
    assert!(
        std::fs::read(fixtures().join("attach-core-b-probe.post_hello"))
            .unwrap()
            .is_empty()
    );

    // 3. Shared AttachConn on its own isolated endpoint pins core-A, drops,
    //    reconnects with core-A, then rejects core-B at hello before terminal.attach.
    let ep_shared = sd_endpoint("ssh+docker://host-a/dev-box", "work");
    let attach_stats = Arc::new(ConnStats::default());
    std::fs::write(fixtures().join("shared_attach.mode"), "a_drop").unwrap();
    let shared_attach = AttachConn::with_stats(
        ep_shared.clone(),
        Some(script("shared-attach-switch").into_os_string()),
        Arc::clone(&attach_stats),
    );
    let a1 = timeout(shared_attach.attach(&params())).await.unwrap();
    let out1 = timeout(a1.recv()).await.unwrap();
    assert!(matches!(out1, Output::Data(ref b) if b == b"hello-pane"));
    assert_eq!(attach_stats.snapshot().connects, 1);
    timeout(a1.send_input(b"drop")).await.unwrap();
    while !matches!(
        timeout(a1.recv()).await,
        Some(Output::Failed(_) | Output::Closed(_)) | None
    ) {}
    drop(a1);

    std::fs::write(fixtures().join("shared_attach.mode"), "a_drop").unwrap();
    let a2 = timeout(shared_attach.attach(&params())).await.unwrap();
    let out2 = timeout(a2.recv()).await.unwrap();
    assert!(matches!(out2, Output::Data(ref b) if b == b"hello-pane"));
    assert_eq!(attach_stats.snapshot().connects, 2);
    timeout(a2.send_input(b"drop")).await.unwrap();
    while !matches!(
        timeout(a2.recv()).await,
        Some(Output::Failed(_) | Output::Closed(_)) | None
    ) {}
    drop(a2);

    std::fs::write(fixtures().join("shared_attach.mode"), "b").unwrap();
    let err = timeout(shared_attach.attach(&params())).await.unwrap_err();
    assert!(matches!(
        err,
        AttachError::Open(ClientError::CoreMismatch {
            ref expected,
            ref actual
        }) if expected == "core-A" && actual == "core-B"
    ));
    assert_eq!(attach_stats.snapshot().connects, 2);
    assert!(
        std::fs::read(fixtures().join("shared_attach_b.post_hello"))
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn invalid_unsupported_or_empty_hello_never_poisons_pin() {
    let ep = sd_endpoint("ssh+docker://host-a/dev-box", "default");
    let stats = Arc::new(ConnStats::default());

    // Unsupported generation.
    let err = timeout(Client::connect_counted(
        &ep,
        Some(script("hello-gen99").as_os_str()),
        &stats,
    ))
    .await
    .unwrap_err();
    assert!(matches!(err, ClientError::Generation(_)), "{err:?}");
    assert_eq!(ep.core_pin().unwrap().pinned(), None);
    assert_eq!(ep.core_pin().unwrap().drifted(), None);

    // Framed refused.
    let err = timeout(Client::connect_counted(
        &ep,
        Some(script("hello-framed-refused").as_os_str()),
        &stats,
    ))
    .await
    .unwrap_err();
    assert!(matches!(err, ClientError::FramedRefused), "{err:?}");
    assert_eq!(ep.core_pin().unwrap().pinned(), None);

    // Malformed JSON.
    let err = timeout(Client::connect_counted(
        &ep,
        Some(script("hello-malformed").as_os_str()),
        &stats,
    ))
    .await
    .unwrap_err();
    assert!(matches!(err, ClientError::Shape(_)), "{err:?}");
    assert_eq!(ep.core_pin().unwrap().pinned(), None);

    // Empty and whitespace-only core.id on Client and Subscription.
    for probe in ["hello-empty-id", "hello-whitespace-id"] {
        let err = timeout(Client::connect_counted(
            &ep,
            Some(script(probe).as_os_str()),
            &stats,
        ))
        .await
        .unwrap_err();
        assert!(matches!(err, ClientError::Shape(_)), "{probe}: {err:?}");
        assert!(
            std::fs::read(fixtures().join(format!("{probe}.post_hello")))
                .unwrap()
                .is_empty()
        );
    }
    let sub_err = timeout(Subscription::connect_counted(
        &ep,
        Some(script("hello-plain-empty-id").as_os_str()),
        &hc_proto::events::SubscribeParams::default(),
        &stats,
    ))
    .await
    .unwrap_err();
    assert!(
        matches!(sub_err, SubscribeError::Open(ClientError::Shape(_))),
        "{sub_err:?}"
    );
    assert!(
        std::fs::read(fixtures().join("hello-plain-empty-id.post_hello"))
            .unwrap()
            .is_empty()
    );

    // Pin is still clean and stats.connects is still 0.
    assert_eq!(ep.core_pin().unwrap().pinned(), None);
    assert_eq!(ep.core_pin().unwrap().drifted(), None);
    assert_eq!(stats.snapshot().connects, 0);

    // Now a valid core-A handshake succeeds and pins core-A.
    let client = timeout(Client::connect_counted(
        &ep,
        Some(script("rpc-core-a").as_os_str()),
        &stats,
    ))
    .await
    .unwrap();
    assert_eq!(ep.core_pin().unwrap().pinned().as_deref(), Some("core-A"));
    assert_eq!(stats.snapshot().connects, 1);
    timeout(client.close()).await.unwrap();
}

/// Documents the scoped cloned-state boundary: two distinct fake cores
/// (different `core.name`) sharing an identical `hello.core.id` both succeed
/// without triggering drift, because pinning detects differing `core.id`
/// values rather than container or daemon instance IDs.
#[tokio::test]
async fn distinct_cores_sharing_identical_core_id_are_not_distinguished() {
    let ep = sd_endpoint("ssh+docker://host-a/dev-box", "default");
    let stats = Arc::new(ConnStats::default());

    let c1 = timeout(Client::connect_counted(
        &ep,
        Some(script("clone-1").as_os_str()),
        &stats,
    ))
    .await
    .unwrap();
    assert_eq!(c1.core().name, "container-1");
    assert_eq!(c1.core().id, "cloned-id-42");

    let c2 = timeout(Client::connect_counted(
        &ep,
        Some(script("clone-2").as_os_str()),
        &stats,
    ))
    .await
    .unwrap();
    assert_eq!(c2.core().name, "container-2");
    assert_eq!(c2.core().id, "cloned-id-42");

    assert_eq!(ep.core_pin().unwrap().drifted(), None);
    assert_eq!(stats.snapshot().connects, 2);

    timeout(c1.close()).await.unwrap();
    timeout(c2.close()).await.unwrap();
}
