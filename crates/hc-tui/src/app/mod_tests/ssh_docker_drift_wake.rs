//! Event-driven core-ID drift wakeup tests for `Endpoint::SshDocker`:
//! pre-subscription latched drift and idle `App::run` waking on RPC-only or
//! attach-only core-ID mismatches.

#[cfg(unix)]
use std::sync::Arc;
#[cfg(unix)]
use std::sync::atomic::Ordering;
#[cfg(unix)]
use std::time::Duration;

#[cfg(unix)]
use hc_proto::client::{Attach, AttachError, Client, Error as ClientError};
#[cfg(unix)]
use hc_proto::stats::ConnStats;
use hc_proto::watch::Link;
#[cfg(unix)]
use serde_json::json;
#[cfg(unix)]
use tokio::sync::mpsc;

use super::ssh_docker_endpoint::{buffer_text, env_with, primary_status, sd_ep};
use super::*;
use crate::chrome::snapshot::ClientEndpointStatus;
use crate::cli_endpoint::apply_endpoint_app;
#[cfg(unix)]
use crate::test_support::TestDir;
#[cfg(unix)]
use crate::testcore;

#[tokio::test]
async fn ssh_docker_pre_subscription_latched_drift_surfaces_immediately_and_persists() {
    let ep = sd_ep("ssh+docker://host-a/dev-box", "default");
    let pin = ep.core_pin().unwrap();
    pin.verify("core-1").unwrap();
    assert!(pin.verify("core-2").is_err());

    let mut app = app_with(&["t1"]);
    app.view.link = Link::Online;
    app.view.rpc = Link::Online;
    app.reconcile_published_view();
    assert_eq!(primary_status(&app), ClientEndpointStatus::Online);

    // Wiring the endpoint after drift already latched must degrade status and
    // render the persistent notice right away.
    apply_endpoint_app(&mut app, &ep, &env_with(&[]));
    assert_eq!(primary_status(&app), ClientEndpointStatus::Attention);

    let first = buffer_text(draw_to(&mut app, 100, 30).buffer());
    assert!(
        first.contains("Core changed — restart hc-tui"),
        "expected drift title in frame:\n{first}"
    );
    assert!(
        first.contains("Restart hc-tui to connect to the new core."),
        "expected restart guidance in frame:\n{first}"
    );

    // Remains Attention + persistent notice across subsequent Online view
    // updates and unrelated redraws.
    app.reconcile_published_view();
    assert_eq!(primary_status(&app), ClientEndpointStatus::Attention);
    let second = buffer_text(draw_to(&mut app, 104, 30).buffer());
    assert!(second.contains("Core changed — restart hc-tui"), "{second}");
    assert!(
        second.contains("Restart hc-tui to connect to the new core."),
        "{second}"
    );
}

#[cfg(unix)]
fn write_mismatch_script(dir: &TestDir, name: &str) -> std::path::PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let reply = serde_json::to_string(&json!({
        "jsonrpc": "2.0",
        "id": 0,
        "result": {
            "generation": 1,
            "version": "fake-core 0.0",
            "framed": true,
            "core": {"id": "core-drifted-2", "name": "other-core"},
            "methods": ["hello", "rpc.discover", "terminal.attach", "terminal.list"],
            "features": [],
        },
    }))
    .unwrap();
    let path = dir.join(name);
    std::fs::write(
        &path,
        format!("#!/bin/sh\nIFS= read -r _hello\nprintf '%s\\n' '{reply}'\ncat >/dev/null\n"),
    )
    .unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}

#[cfg(unix)]
fn idle_online_app() -> (App, mpsc::Receiver<testcore::FakeCore>) {
    let (sub_accepted, sub_rx) = mpsc::channel(4);
    let (_rpc, sub) = testcore::openers(sub_accepted);
    let (rpc_accepted, mut rpc_rx) = mpsc::channel(4);
    let (rpc, _sub) = testcore::openers(rpc_accepted);
    tokio::spawn(async move {
        while let Some(mut core) = rpc_rx.recv().await {
            core.read_hello().await;
            tokio::spawn(testcore::serve_rpc(core));
        }
    });
    let watcher = Watcher::with_openers(
        rpc,
        sub,
        hc_proto::watch::WatchParams {
            documents: Vec::new(),
            traversal: Some(crate::project::agent_traversal),
            ..hc_proto::watch::WatchParams::default()
        },
    );
    let open: OpenAttach = Arc::new(|_params| {
        Box::pin(async {
            std::future::pending::<Result<hc_proto::client::Attach, hc_proto::client::AttachError>>(
            )
            .await
        })
    });
    let config = crate::config::Config::default();
    let live = config.live_keybinds();
    let shell = crate::chrome::ClientShellConfig::from_config(
        &config,
        None,
        None,
        std::path::PathBuf::new(),
    );
    let app = App::new(watcher, open, live, shell, Arc::new(Probe::default()));
    (app, sub_rx)
}

#[cfg(unix)]
async fn assert_idle_online_app_wakes_on_independent_drift(trigger_attach: bool) {
    let _ = crate::test_support::isolate_ssh_control_dir();
    let scratch = TestDir::new("hc-tui-sd-drift");
    let fake_ssh = write_mismatch_script(&scratch, "fake-ssh-mismatch");

    let ep = sd_ep("ssh+docker://alice@host-a/dev-box", "default");
    ep.core_pin().unwrap().verify("core-initial-1").unwrap();

    let (mut app, mut sub_rx) = idle_online_app();
    apply_endpoint_app(&mut app, &ep, &env_with(&[]));
    let probe = Arc::clone(&app.probe);

    // Serve ONE Online snapshot, then keep the subscription completely silent.
    let (subscribed_tx, subscribed_rx) = tokio::sync::oneshot::channel::<()>();
    let sub_task = tokio::spawn(async move {
        let mut core = sub_rx.recv().await.unwrap();
        core.serve_hello().await;
        let req = core.read_message().await;
        assert_eq!(req["method"], "events.subscribe");
        let mut t1 = testcore::minimal_terminal();
        t1["address"] = json!("t1");
        t1["labels"] = json!({"herdr.space": "demo", "herdr.tab": "main"});
        core.reply_line(&req["id"], json!({"seq": 1, "terminals": [t1]}))
            .await;
        let _ = subscribed_tx.send(());
        // Stay alive and silent — no further watcher updates!
        let _ = std::future::pending::<()>().await;
    });

    let (ui_tx, mut ui_rx) = mpsc::channel::<UiEvent>(16);
    let (_rep_tx, mut rep_rx) = mpsc::channel::<crate::host::HostReply>(4);
    let mut term = Terminal::new(ratatui::backend::TestBackend::new(100, 30)).unwrap();

    let ep_bg = ep.clone();
    let probe_bg = Arc::clone(&probe);
    let driver = async move {
        // Wait for initial Online view to publish, draw, and go completely idle.
        tokio::time::timeout(Duration::from_secs(5), async {
            let _ = subscribed_rx.await;
            while probe_bg.draws.load(Ordering::Relaxed) < 1 {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("initial online draw");
        tokio::time::sleep(Duration::from_millis(80)).await;
        let draws_before = probe_bg.draws.load(Ordering::Relaxed);

        // Trigger an independent mismatch on RPC or Attach with NO user input,
        // NO watcher update, and NO forced draw.
        if trigger_attach {
            let params = hc_proto::terminal::AttachParams {
                terminal: "t1".into(),
                observe: true,
                resize_notifications: true,
                size_control: false,
                quiet_human_release: false,
                history: 0,
                cols: 80,
                rows: 24,
                display: None,
                resumed: false,
                caller: None,
            };
            let err = Attach::connect(&ep_bg, Some(fake_ssh.as_os_str()), &params)
                .await
                .unwrap_err();
            assert!(
                matches!(err, AttachError::Open(ClientError::CoreMismatch { .. })),
                "expected CoreMismatch on attach, got {err:?}"
            );
        } else {
            let stats = Arc::new(ConnStats::default());
            let err = Client::connect_counted(&ep_bg, Some(fake_ssh.as_os_str()), &stats)
                .await
                .unwrap_err();
            assert!(
                matches!(err, ClientError::CoreMismatch { .. }),
                "expected CoreMismatch on RPC, got {err:?}"
            );
            assert_eq!(stats.snapshot().connects, 0);
        }

        // The idle App::run loop must wake via core_drift_rx and draw promptly.
        tokio::time::timeout(Duration::from_secs(5), async {
            while probe_bg.draws.load(Ordering::Relaxed) <= draws_before {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("idle app should wake and redraw on core drift");

        // Confirm no repeated spurious redraws occur after the drift draw.
        tokio::time::sleep(Duration::from_millis(40)).await;
        let draws_after = probe_bg.draws.load(Ordering::Relaxed);
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(
            probe_bg.draws.load(Ordering::Relaxed),
            draws_after,
            "core drift must disarm its select arm and not cause repeated redraws"
        );

        drop(ui_tx);
    };

    let (run_res, ()) = tokio::join!(app.run(&mut term, &mut ui_rx, &mut rep_rx), driver);
    run_res.unwrap();
    sub_task.abort();

    // Verify both the rendered screen and projected primary endpoint status.
    assert_eq!(primary_status(&app), ClientEndpointStatus::Attention);
    let rendered = buffer_text(term.backend().buffer());
    assert!(
        rendered.contains("Core changed — restart hc-tui"),
        "missing persistent drift title:\n{rendered}"
    );
    assert!(
        rendered.contains("Restart hc-tui to connect to the new core."),
        "missing restart guidance:\n{rendered}"
    );

    // Verify both remain after an unrelated redraw.
    let after_redraw = buffer_text(draw_to(&mut app, 104, 30).buffer());
    assert_eq!(primary_status(&app), ClientEndpointStatus::Attention);
    assert!(
        after_redraw.contains("Core changed — restart hc-tui"),
        "drift notice lost after unrelated redraw:\n{after_redraw}"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn ssh_docker_idle_online_app_wakes_on_rpc_only_drift() {
    assert_idle_online_app_wakes_on_independent_drift(false).await;
}

#[cfg(unix)]
#[tokio::test]
async fn ssh_docker_idle_online_app_wakes_on_attach_only_drift() {
    assert_idle_online_app_wakes_on_independent_drift(true).await;
}
