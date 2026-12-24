//! Client behavior and event-driven core-ID drift tests for
//! `Endpoint::SshDocker`: branch-home suppression, remote clipboard image
//! uploads, `{machine}` canonical expansion, pre-subscription latched drift,
//! and idle `App::run` waking on RPC-only or attach-only core-ID mismatches.

use std::ffi::OsString;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use hc_proto::client::{Attach, AttachError, Client, Error as ClientError};
use hc_proto::endpoint::{Endpoint, Env, ssh_docker};
use hc_proto::stats::ConnStats;
use hc_proto::watch::Link;
use hc_vt::{Action as KeyAction, Mods};
use serde_json::{Value, json};
use tokio::sync::mpsc;

use super::branch_probe_support::{
    Answers, HOME, METHODS, execs, local_branch, next_reply, publish, ran, serve,
};
use super::image_paste::{
    PNG, core_id, ctrl_v, get_reply, operations, pending, png_image, press_key, settle, settle_read,
};
use super::waiting::waiting_app;
use super::*;
use crate::app::input::{MouseButton, MouseEventKind, MouseInput};
use crate::chrome::snapshot::{ClientEndpointId, ClientEndpointStatus};
use crate::cli_endpoint::apply_endpoint_app;
use crate::config::FileLinkAction;
use crate::test_support::TestDir;
use crate::testcore;

fn env_with(pairs: &[(&str, &str)]) -> Env {
    pairs
        .iter()
        .map(|(k, v)| (OsString::from(k), OsString::from(v)))
        .collect()
}

fn sd_ep(target: &str, session: &str) -> Endpoint {
    Endpoint::SshDocker(ssh_docker(target, session).unwrap())
}

fn buffer_text(buf: &ratatui::buffer::Buffer) -> String {
    let area = buf.area;
    let mut out = String::new();
    for y in area.y..area.y + area.height {
        for x in area.x..area.x + area.width {
            out.push_str(buf[(x, y)].symbol());
        }
        out.push('\n');
    }
    out
}

fn primary_status(app: &App) -> ClientEndpointStatus {
    app.projection
        .endpoints
        .iter()
        .find(|e| e.endpoint_id == ClientEndpointId::Local)
        .expect("primary endpoint")
        .status
}

#[tokio::test]
async fn ssh_docker_endpoint_suppresses_branch_home_even_when_host_home_matches() {
    let (mut app, rpc_rx) = waiting_app();
    let (requests, mut recorded) = mpsc::channel(64);
    let answers: Answers = Arc::new(|_| {
        ran(
            0,
            false,
            "/home/user\n/home/user/.git\n/home/user/.git\nmain\n",
            "",
        )
    });
    let serve = serve(rpc_rx, requests, METHODS, answers);

    let ep = sd_ep("ssh+docker://alice@host-a:2222/dev-box", "default");
    apply_endpoint_app(&mut app, &ep, &env_with(&[("HOME", HOME)]));

    let mut home = crate::sidebar::fixture::term("t1");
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

#[tokio::test]
async fn ssh_docker_endpoint_uploads_clipboard_image_via_terminal_put() {
    let mut app = app_with(&["t1"]);
    pending(&mut app);
    app.image_paste_reader = Arc::new(png_image);
    apply_endpoint_app(
        &mut app,
        &sd_ep("ssh+docker://host-a/dev-box", "work"),
        &env_with(&[]),
    );
    app.reconcile_published_view();

    let mut rx = operations(&mut app);
    core_id(&mut app, "core-fake-1");
    let server = tokio::spawn(async move {
        let mut core = rx.recv().await.unwrap();
        core.read_hello().await;
        core.answer_hello(true, &["terminal.get", "terminal.put"], &[])
            .await;
        let get = core.read_request().await;
        assert_eq!(get["method"], "terminal.get");
        core.reply(&get["id"], get_reply("t1", 0)).await;
        let put = core.read_request().await;
        assert_eq!(put["method"], "terminal.put");
        assert_eq!(put["params"]["terminal"], "t1");
        assert_eq!(
            put["params"]["data"],
            json!(crate::selection::base64_encode(PNG))
        );
        core.reply(&put["id"], json!({"path": "/tmp/remote-container.png"}))
            .await;
    });

    press_key(&mut app, ctrl_v(KeyAction::Press));
    assert_eq!(app.pane.input_backlog().0, 0);
    settle_read(&mut app).await;
    settle(&mut app).await;
    server.await.unwrap();
    assert_eq!(app.pane.input_backlog().0, 1);
}

#[tokio::test]
async fn ssh_docker_endpoint_uploads_clipboard_image_via_put_chunks_when_advertised() {
    let mut app = app_with(&["t1"]);
    pending(&mut app);
    app.image_paste_reader = Arc::new(png_image);
    apply_endpoint_app(
        &mut app,
        &sd_ep("ssh+docker://alice@host-a/dev-box", "work"),
        &env_with(&[]),
    );
    app.view.features = vec![hc_proto::hello::feature::PUT_CHUNKS.into()];
    app.reconcile_published_view();

    let mut rx = operations(&mut app);
    core_id(&mut app, "core-fake-1");
    let server = tokio::spawn(async move {
        let mut core = rx.recv().await.unwrap();
        core.read_hello().await;
        core.answer_hello(
            true,
            &[
                "terminal.get",
                "terminal.put_begin",
                "terminal.put_chunk",
                "terminal.put_finish",
            ],
            &[hc_proto::hello::feature::PUT_CHUNKS],
        )
        .await;
        let get = core.read_request().await;
        assert_eq!(get["method"], "terminal.get");
        core.reply(&get["id"], get_reply("t1", 0)).await;

        let begin = core.read_request().await;
        assert_eq!(begin["method"], "terminal.put_begin");
        assert_eq!(begin["params"]["terminal"], "t1");
        assert_eq!(begin["params"]["bytes"], json!(PNG.len()));
        core.reply(&begin["id"], json!({})).await;

        let chunk = core.read_request().await;
        assert_eq!(chunk["method"], "terminal.put_chunk");
        assert_eq!(
            chunk["params"]["data"],
            json!(crate::selection::base64_encode(PNG))
        );
        core.reply(&chunk["id"], json!({"bytes": PNG.len()})).await;

        let finish = core.read_request().await;
        assert_eq!(finish["method"], "terminal.put_finish");
        core.reply(&finish["id"], json!({"path": "/tmp/chunked-sd.png"}))
            .await;
    });

    press_key(&mut app, ctrl_v(KeyAction::Press));
    settle_read(&mut app).await;
    settle(&mut app).await;
    server.await.unwrap();
    assert_eq!(app.pane.input_backlog().0, 1);
}

#[tokio::test]
async fn ssh_docker_endpoint_machine_placeholder_precedence_and_canonical_ipv6() {
    let setup = |pane_id: &str, cwd: &str| {
        let mut app = app();
        let mut term = crate::sidebar::fixture::term(pane_id);
        term.pid = Some(1);
        term.created_ms = 1;
        term.cwd = cwd.to_owned();
        term.labels.insert("herdr.space".into(), "demo".into());
        term.labels.insert("herdr.tab".into(), "main".into());
        let mut view = View {
            link: Link::Online,
            rpc: Link::Online,
            core: Some(hc_proto::hello::CoreInfo {
                id: "core-fake-1".into(),
                name: "fake-core".into(),
                hostname: None,
            }),
            machines: Some(
                crate::project::machine_of(pane_id)
                    .map(|m| vec![crate::sidebar::fixture::machine(m, "online")])
                    .unwrap_or_default(),
            ),
            ..Default::default()
        };
        view.inventory_mut().replace(1, vec![term]);
        app.view = view;
        app.shell.sidebar_start_collapsed = true;
        app.shell_state.sidebar_collapsed = true;
        app.focused = Some(pane_id.to_owned());
        app.refresh_projection();
        app.sync_target();
        let mut vt = hc_vt::Vt::new(80, 10, 1024);
        vt.feed(b"edit src/main.rs:9 ok");
        app.pane.install_vt(vt);

        apply_endpoint_app(
            &mut app,
            &sd_ep("ssh+docker://alice@[0:0::1]:2222/bob@dev-box", "work"),
            &env_with(&[]),
        );
        app.shell.file_link_action = FileLinkAction::External;
        app.shell.file_link_opener = vec![
            "open-remote".into(),
            "{machine}".into(),
            "{path}:{line}".into(),
        ];
        let opened = Arc::new(Mutex::new(Vec::new()));
        let hook = Arc::clone(&opened);
        app.open_external = Arc::new(move |argv: &[String]| {
            hook.lock().unwrap().push(argv.to_vec());
            Ok(())
        });

        draw_to(&mut app, 100, 30);
        let rect = app.hit_map.panes[0].inner_rect;
        app.on_mouse(MouseInput {
            kind: MouseEventKind::Down(MouseButton::Left),
            col: rect.x + 7,
            row: rect.y,
            mods: Mods::CTRL,
            sgr_position: None,
        });
        opened.lock().unwrap().clone()
    };

    assert_eq!(
        setup("t1", "/work/demo"),
        vec![vec![
            "open-remote".to_owned(),
            "ssh+docker://alice@[::1]:2222/bob@dev-box".to_owned(),
            "/work/demo/src/main.rs:9".to_owned(),
        ]]
    );
    assert_eq!(
        setup("host-b/t1", "/srv/demo"),
        vec![vec![
            "open-remote".to_owned(),
            "host-b".to_owned(),
            "/srv/demo/src/main.rs:9".to_owned(),
        ]]
    );
}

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
    crate::test_support::arm_ssh_control_dir_cleanup();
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

#[tokio::test]
async fn post_drift_pane_never_retries_discards_buffered_input_and_rejects_new_input() {
    use std::sync::atomic::AtomicUsize;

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

#[tokio::test]
async fn drift_notice_renders_untruncated_at_40_64_and_80_columns() {
    let ep = sd_ep("ssh+docker://host-a/dev-box", "default");
    ep.core_pin().unwrap().verify("core-1").unwrap();
    assert!(ep.core_pin().unwrap().verify("core-2").is_err());

    let mut app = app_with(&["t1"]);
    apply_endpoint_app(&mut app, &ep, &env_with(&[]));

    // Mobile widths (40 and 64): 1-row banner shows action-first title untruncated
    // with no " · " body tail.
    for width in [40u16, 64] {
        let frame = buffer_text(draw_to(&mut app, width, 24).buffer());
        let banner_row = frame
            .lines()
            .find(|line| line.contains("Core changed — restart hc-tui"))
            .unwrap_or_else(|| panic!("width {width}: missing untruncated drift title:\n{frame}"));
        assert!(
            !banner_row.contains(" · "),
            "width {width}: mobile drift banner must omit body tail, got {banner_row:?}"
        );
        assert!(
            !frame.contains("Restart hc-tui to connect to the new core."),
            "width {width}: mobile banner must not duplicate body:\n{frame}"
        );
    }

    // Desktop width (80): card renders both title and body completely untruncated.
    let desktop = buffer_text(draw_to(&mut app, 80, 24).buffer());
    assert!(
        desktop.contains("Core changed — restart hc-tui"),
        "width 80: missing untruncated drift title:\n{desktop}"
    );
    assert!(
        desktop.contains("Restart hc-tui to connect to the new core."),
        "width 80: missing untruncated drift body:\n{desktop}"
    );
}

#[tokio::test]
async fn drifted_transient_notice_lifecycle_and_update_toast_protection() {
    let ep = sd_ep("ssh+docker://host-a/dev-box", "default");
    ep.core_pin().unwrap().verify("core-1").unwrap();
    assert!(ep.core_pin().unwrap().verify("core-2").is_err());

    let mut app = app_with(&["t1"]);
    apply_endpoint_app(&mut app, &ep, &env_with(&[]));

    // 1. Transient input rejection renders above CORE_DRIFT immediately.
    app.reject_input("Key rejected");
    let first_deadline = app.notice.as_ref().expect("transient notice").deadline;
    let shown = buffer_text(draw_to(&mut app, 80, 24).buffer());
    assert!(shown.contains("Input rejected"), "{shown}");
    assert!(shown.contains("Key rejected"), "{shown}");

    // 2. Repeated identical rejection within 3s does NOT extend the deadline.
    tokio::time::sleep(Duration::from_millis(15)).await;
    app.reject_input("Key rejected");
    assert_eq!(
        app.notice.as_ref().unwrap().deadline,
        first_deadline,
        "identical transient notice must not extend its 3s deadline"
    );

    // 3. Passive update toast arriving while drifted + transient notice active
    //    neither overwrites the transient notice nor marks seen_toast_version.
    app.update_latest = Some("9.9.9".into());
    app.maybe_toast_update();
    app.show_update_toast("Update available", "v9.9.9");
    assert_eq!(app.notice.as_ref().unwrap().title, "Input rejected");
    assert_eq!(app.update_state.seen_toast_version, None);

    // 4. Distinct error replaces the transient notice (latest-notice-wins).
    app.show_notice("Restart required", "Remote core changed; restart hc-tui.");
    let replaced_deadline = app.notice.as_ref().unwrap().deadline;
    let replaced = buffer_text(draw_to(&mut app, 80, 24).buffer());
    assert!(replaced.contains("Restart required"), "{replaced}");

    // 5. Expiring past 3s automatically restores CORE_DRIFT.
    assert!(app.expire_notice(replaced_deadline + Duration::from_millis(1)));
    assert!(app.notice.is_none());
    let restored = buffer_text(draw_to(&mut app, 80, 24).buffer());
    assert!(
        restored.contains("Core changed — restart hc-tui"),
        "{restored}"
    );

    // 6. Passive update toast arriving while drifted (with no active transient notice)
    //    neither masks CORE_DRIFT nor marks seen_toast_version.
    app.maybe_toast_update();
    app.show_update_toast("Update available", "v9.9.9");
    assert!(app.notice.is_none());
    assert_eq!(app.update_state.seen_toast_version, None);
    let still_drift = buffer_text(draw_to(&mut app, 80, 24).buffer());
    assert!(
        still_drift.contains("Core changed — restart hc-tui"),
        "{still_drift}"
    );

    // 7. A subsequent rejection after CORE_DRIFT returns shows a fresh 3s notice
    //    and restores CORE_DRIFT again upon expiry.
    app.reject_input("Key rejected");
    let second_deadline = app
        .notice
        .as_ref()
        .expect("fresh transient notice")
        .deadline;
    let again = buffer_text(draw_to(&mut app, 80, 24).buffer());
    assert!(again.contains("Input rejected"), "{again}");
    assert!(app.expire_notice(second_deadline + Duration::from_millis(1)));
    let restored_again = buffer_text(draw_to(&mut app, 80, 24).buffer());
    assert!(
        restored_again.contains("Core changed — restart hc-tui"),
        "{restored_again}"
    );

    // 8. Pin-already-latched race: CorePin latches drift BEFORE App processes its
    //    watch notification while a transient notice is active. `maybe_toast_update`
    //    and `show_update_toast` synchronize drift immediately, leaving the transient
    //    notice intact and `seen_toast_version` unset.
    let ep_race = sd_ep("ssh+docker://host-a/dev-box", "default");
    ep_race.core_pin().unwrap().verify("core-1").unwrap();
    let mut race_app = app_with(&["t1"]);
    apply_endpoint_app(&mut race_app, &ep_race, &env_with(&[]));
    race_app.reject_input("Key rejected");
    race_app.update_latest = Some("9.9.9".into());
    assert!(race_app.core_drift.is_none());

    // Latch drift on CorePin without running App's drift watch arm.
    assert!(ep_race.core_pin().unwrap().verify("core-2").is_err());
    race_app.maybe_toast_update();
    assert!(!race_app.show_update_toast("Update available", "v9.9.9"));
    assert!(race_app.core_drift.is_some());
    assert_eq!(race_app.notice.as_ref().unwrap().title, "Input rejected");
    assert_eq!(race_app.update_state.seen_toast_version, None);
}

#[tokio::test]
async fn drifted_supersedes_unbounded_pane_and_offline_notices_while_non_drift_preserves_order() {
    use hc_proto::frame::Kind;

    // Build a live pane attached to a scripted FakeCore so we can trigger a real
    // `Terminal size` (take_control = true) mismatch notice.
    let mut app = app_with(&["t1"]);
    let mut requests = super::pane_cache::with_openers(&mut app);
    super::pane_cache::visit(&mut app, "t1");
    let _ = draw_to(&mut app, 100, 30);

    let (core, params) = super::pane_cache::next_attach(&mut app, &mut requests).await;
    let mut core = super::pane_cache::serve(core, &params, 1).await;
    // Complete first paint, then send a foreign smaller grid so `pane.notice()`
    // reports `"Terminal size"` with `take_control == true`.
    core.send_stream(1, Kind::Data, b"\x1b[?9001lready").await;
    super::pane_cache::drive_until(&mut app, |app| app.pane.has_fresh_paint()).await;
    core.send_stream(1, Kind::Resize, &[40, 0, 12, 0]).await;
    super::pane_cache::drive_until(&mut app, |app| {
        app.pane
            .notice()
            .is_some_and(|n| n.title == "Terminal size" && n.take_control)
    })
    .await;

    // 1. Non-drifted baseline: `Terminal size` shows and arms `take_control_hit`.
    let size_frame = buffer_text(draw_to(&mut app, 100, 30).buffer());
    assert!(size_frame.contains("Terminal size"), "{size_frame}");
    assert_ne!(app.take_control_hit, ratatui::layout::Rect::default());

    // 2. Non-drifted regression: `maybe_toast_update` still displays the update toast
    //    ahead of `Terminal size` and persists `seen_toast_version`.
    app.update_latest = Some("9.9.9".into());
    app.maybe_toast_update();
    assert_eq!(
        app.update_state.seen_toast_version.as_deref(),
        Some("9.9.9")
    );
    let toast_frame = buffer_text(draw_to(&mut app, 100, 30).buffer());
    assert!(toast_frame.contains("9.9.9"), "{toast_frame}");
    assert_ne!(app.update_toast_hit, ratatui::layout::Rect::default());
    assert_eq!(app.take_control_hit, ratatui::layout::Rect::default());

    // 3. Once drifted, CORE_DRIFT supersedes an existing update toast AND
    //    `Terminal size` (with `take_control_hit` and `update_toast_hit` both empty).
    app.core_drift = Some(hc_proto::endpoint::CoreDrift {
        expected: "core-1".into(),
        actual: "core-2".into(),
    });
    let drift_over_size = buffer_text(draw_to(&mut app, 100, 30).buffer());
    assert!(
        drift_over_size.contains("Core changed — restart hc-tui"),
        "{drift_over_size}"
    );
    assert!(
        !drift_over_size.contains("Terminal size"),
        "{drift_over_size}"
    );
    assert_eq!(app.take_control_hit, ratatui::layout::Rect::default());
    assert_eq!(app.update_toast_hit, ratatui::layout::Rect::default());

    // Clear the stale update toast so pane/offline notices are directly tested against CORE_DRIFT.
    app.notice = None;

    // 4. Unbounded `Terminal error` does not mask CORE_DRIFT.
    app.pane.set_test_vt_broken(Some("vt broken"));
    assert_eq!(app.pane.notice().unwrap().title, "Terminal error");
    let drift_over_vt_err = buffer_text(draw_to(&mut app, 100, 30).buffer());
    assert!(
        drift_over_vt_err.contains("Core changed — restart hc-tui"),
        "{drift_over_vt_err}"
    );
    assert!(
        !drift_over_vt_err.contains("Terminal error"),
        "{drift_over_vt_err}"
    );
    app.pane.set_test_vt_broken(None);

    // 5. Unbounded `Input drain failed` does not mask CORE_DRIFT.
    app.pane.set_test_close_error(Some("drain timed out"));
    assert_eq!(app.pane.notice().unwrap().title, "Input drain failed");
    let drift_over_drain = buffer_text(draw_to(&mut app, 100, 30).buffer());
    assert!(
        drift_over_drain.contains("Core changed — restart hc-tui"),
        "{drift_over_drain}"
    );
    assert!(
        !drift_over_drain.contains("Input drain failed"),
        "{drift_over_drain}"
    );
    app.pane.set_test_close_error(None);

    // 6. Unbounded `State::Gone` and `offline` (`Link::Offline` / `Link::Stopped`)
    //    do not mask CORE_DRIFT.
    app.pane.park_permanent("remote core changed".into());
    assert_eq!(app.pane.notice().unwrap().title, "Terminal unavailable");
    app.view.link = Link::Offline {
        attempt: 1,
        error: "connection reset".into(),
    };
    let drift_over_gone = buffer_text(draw_to(&mut app, 100, 30).buffer());
    assert!(
        drift_over_gone.contains("Core changed — restart hc-tui"),
        "{drift_over_gone}"
    );
    assert!(
        !drift_over_gone.contains("Terminal unavailable")
            && !drift_over_gone.contains("Connection lost"),
        "{drift_over_gone}"
    );

    // 7. Unbounded `State::Down` does not mask CORE_DRIFT.
    let (ev_tx2, _ev_rx2) = mpsc::channel(16);
    app.pane = crate::app::pane::Pane::new(ev_tx2, Arc::new(|_| Box::pin(std::future::pending())));
    app.pane.want(Some(Spec {
        terminal: "t1".into(),
        role: Role::Active,
    }));
    let generation = app.pane.generation();
    app.pane.on_event(
        PaneEv::Failed {
            generation,
            why: "wire dropped".into(),
            permanent: false,
        },
        Instant::now(),
    );
    assert_eq!(app.pane.notice().unwrap().title, "Terminal disconnected");
    let drift_over_down = buffer_text(draw_to(&mut app, 100, 30).buffer());
    assert!(
        drift_over_down.contains("Core changed — restart hc-tui"),
        "{drift_over_down}"
    );
    assert!(
        !drift_over_down.contains("Terminal disconnected"),
        "{drift_over_down}"
    );
}
