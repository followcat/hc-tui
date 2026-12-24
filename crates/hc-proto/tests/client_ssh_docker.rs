//! End-to-end `hc-proto` client, shared RPC, `Subscription`, `Watcher`,
//! dedicated `Attach`, and shared `AttachConn` tests over `Endpoint::SshDocker`,
//! verifying in-negotiation `hello.core.id` pinning and fail-closed behavior.
#![cfg(unix)]

mod common;

use common::attach::{observer, params};
use common::fakecore;
use common::scratch::TestDir;
use common::subscribe;
use hc_proto::client::{
    Attach, AttachConn, AttachError, Client, Error as ClientError, Output, shared_rpc_counted,
};
use hc_proto::endpoint::{self, CoreDrift, Endpoint};
use hc_proto::events::ServerNotification;
use hc_proto::frame::Frame;
use hc_proto::stats::ConnStats;
use hc_proto::subscribe::{SubscribeError, Subscription};
use hc_proto::terminal::ListParams;
use hc_proto::watch::{Link, WatchParams, Watcher};
use serde_json::{Value, json};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

const DEADLINE: Duration = Duration::from_secs(15);

/// Includes `rpc.discover`, `events.subscribe`, `terminal.attach`, and
/// `terminal.list` so any post-`hello` failure to abort before discovery or
/// subscribe/attach would be caught immediately.
const FULL_METHODS: &[&str] = &[
    "hello",
    "rpc.discover",
    "terminal.list",
    "terminal.attach",
    "events.subscribe",
];

/// Methods without `rpc.discover` for deterministic scripted RPC request IDs.
const SCRIPTED_METHODS: &[&str] = &[
    "hello",
    "terminal.list",
    "terminal.attach",
    "events.subscribe",
];

async fn timeout<F: std::future::Future>(f: F) -> F::Output {
    tokio::time::timeout(DEADLINE, f)
        .await
        .expect("deadline exceeded")
}

static FIXTURES: OnceLock<TestDir> = OnceLock::new();

extern "C" fn remove_fixtures() {
    if let Some(dir) = FIXTURES.get() {
        dir.cleanup();
    }
}

fn json_line(value: &Value) -> String {
    serde_json::to_string(value).unwrap()
}

fn write_script(path: &Path, body: &str) {
    std::fs::write(path, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

fn write_frames(path: &Path, frames: &[Frame]) {
    let mut bytes = Vec::new();
    for frame in frames {
        bytes.extend_from_slice(&frame.encode());
    }
    std::fs::write(path, bytes).unwrap();
}

fn rpc_reply_frame(id: u64, result: Value) -> Frame {
    Frame::data(
        0,
        serde_json::to_vec(&json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": result,
        }))
        .unwrap(),
    )
}

fn hello_reply(
    core_id: &str,
    core_name: &str,
    framed: bool,
    generation: u32,
    methods: &[&str],
) -> String {
    json_line(&json!({
        "jsonrpc": "2.0",
        "id": 0,
        "result": {
            "generation": generation,
            "version": "fake-core 0.0",
            "framed": framed,
            "core": {"id": core_id, "name": core_name},
            "methods": methods,
            "features": [],
        },
    }))
}

const FRAME_READER_SH: &str = r#"
read_frame() {
  hdr=$(dd bs=1 count=9 2>/dev/null | od -An -tu1 -v)
  set -- $hdr
  [ $# -eq 9 ] || return 1
  frame_ch=$(($1 + $2 * 256 + $3 * 65536 + $4 * 16777216))
  frame_kind=$5
  frame_len=$(($6 + $7 * 256 + $8 * 65536 + $9 * 16777216))
  if [ "$frame_len" -gt 0 ]; then
    frame_payload=$(dd bs=1 count="$frame_len" 2>/dev/null)
  else
    frame_payload=""
  fi
}
read_ctrl_data() {
  while read_frame; do
    if [ "$frame_ch" = "0" ] && [ "$frame_kind" = "0" ]; then
      return 0
    fi
  done
  return 1
}
"#;

/// All executable fake-ssh scripts are written once before any child spawns so
/// forked children never cause ETXTBSY. Data files (logs / mode switches) are
/// plain non-executable files.
fn fixtures() -> &'static Path {
    FIXTURES
        .get_or_init(|| {
            common::scratch::arm_ssh_control_dir_cleanup();
            let dir = TestDir::new("hc-tui-client-ssh-docker");

            let list_bin = dir.join("list.bin");
            write_frames(
                &list_bin,
                &[rpc_reply_frame(
                    1,
                    json!({ "terminals": [common::minimal_terminal()], "hidden_finished": 0 }),
                )],
            );

            let attach_bin = dir.join("attach.bin");
            write_frames(
                &attach_bin,
                &[
                    rpc_reply_frame(
                        1,
                        fakecore::attach_result(1, common::minimal_terminal(), true, false),
                    ),
                    Frame::data(1, b"hello-pane".to_vec()),
                ],
            );

            let sub_snap = json_line(&json!({
                "jsonrpc": "2.0",
                "id": 1,
                "result": { "seq": 1, "terminals": [common::minimal_terminal()] },
            }));
            let sub_notif = json_line(&subscribe::event_line(
                2,
                "started",
                Some("t2"),
                common::minimal_terminal(),
            ));

            // Helper: script that reads hello, replies with given JSON line,
            // and records every subsequent stdin byte into a named log file.
            let make_reject_probe = |name: &str, reply: &str| {
                let log = dir.join(format!("{name}.post_hello"));
                write_script(
                    &dir.join(name),
                    &format!(
                        "IFS= read -r _hello\n\
                         printf '%s\\n' '{reply}'\n\
                         cat > '{log}'",
                        log = log.display(),
                    ),
                );
            };

            // 1. Framed RPC server answering core-A.
            let hello_a_framed = hello_reply("core-A", "box-a", true, 1, SCRIPTED_METHODS);
            write_script(
                &dir.join("rpc-core-a"),
                &format!(
                    "{FRAME_READER_SH}\n\
                     IFS= read -r _hello\n\
                     printf '%s\\n' '{hello_a_framed}'\n\
                     read_ctrl_data || exit 0\n\
                     cat '{list}'\n\
                     cat >/dev/null",
                    list = list_bin.display(),
                ),
            );

            // 2. Framed RPC server answering core-B (with rpc.discover advertised!)
            //    capturing any bytes received after hello.
            make_reject_probe(
                "rpc-core-b-probe",
                &hello_reply("core-B", "box-b", true, 1, FULL_METHODS),
            );

            // 3. Framed attach server answering core-A.
            write_script(
                &dir.join("attach-core-a"),
                &format!(
                    "{FRAME_READER_SH}\n\
                     IFS= read -r _hello\n\
                     printf '%s\\n' '{hello_a_framed}'\n\
                     read_ctrl_data || exit 0\n\
                     cat '{attach}'\n\
                     cat >/dev/null",
                    attach = attach_bin.display(),
                ),
            );

            // 4. Framed attach server answering core-B capturing post-hello bytes.
            make_reject_probe(
                "attach-core-b-probe",
                &hello_reply("core-B", "box-b", true, 1, FULL_METHODS),
            );

            // 5. Plain-mode subscription server answering core-A.
            let hello_a_plain = hello_reply("core-A", "box-a", false, 1, SCRIPTED_METHODS);
            write_script(
                &dir.join("sub-core-a"),
                &format!(
                    "IFS= read -r _hello\n\
                     printf '%s\\n' '{hello_a_plain}'\n\
                     IFS= read -r _sub || exit 0\n\
                     printf '%s\\n' '{sub_snap}'\n\
                     printf '%s\\n' '{sub_notif}'\n\
                     cat >/dev/null",
                ),
            );

            // 6. Plain-mode subscription server answering core-B capturing post-hello bytes.
            make_reject_probe(
                "sub-core-b-probe",
                &hello_reply("core-B", "box-b", false, 1, FULL_METHODS),
            );

            // 7. Invalid / empty / unsupported hello probes (framed and plain).
            make_reject_probe(
                "hello-gen99",
                &hello_reply("core-bad-gen", "bad", true, 99, FULL_METHODS),
            );
            make_reject_probe(
                "hello-framed-refused",
                &hello_reply("core-no-frame", "bad", false, 1, FULL_METHODS),
            );
            make_reject_probe("hello-malformed", "{not-json");
            make_reject_probe(
                "hello-empty-id",
                &hello_reply("", "empty", true, 1, FULL_METHODS),
            );
            make_reject_probe(
                "hello-whitespace-id",
                &hello_reply("  \t ", "ws", true, 1, FULL_METHODS),
            );
            make_reject_probe(
                "hello-plain-empty-id",
                &hello_reply("  ", "ws", false, 1, FULL_METHODS),
            );

            // 8. Switchable shared_rpc server (reads mode file: "a", "a_drop", "b").
            let rpc_mode = dir.join("shared_rpc.mode");
            let rpc_b_log = dir.join("shared_rpc_b.post_hello");
            let hello_b_framed_full = hello_reply("core-B", "box-b", true, 1, FULL_METHODS);
            write_script(
                &dir.join("shared-rpc-switch"),
                &format!(
                    "{FRAME_READER_SH}\n\
                     mode=$(cat '{mode}')\n\
                     IFS= read -r _hello\n\
                     if [ \"$mode\" = \"b\" ]; then\n\
                       printf '%s\\n' '{hello_b_framed_full}'\n\
                       cat > '{log}'\n\
                       exit 0\n\
                     fi\n\
                     printf '%s\\n' '{hello_a_framed}'\n\
                     read_ctrl_data || exit 0\n\
                     cat '{list}'\n\
                     if [ \"$mode\" = \"a_drop\" ]; then\n\
                       exit 0\n\
                     fi\n\
                     cat >/dev/null",
                    mode = rpc_mode.display(),
                    log = rpc_b_log.display(),
                    list = list_bin.display(),
                ),
            );

            // 9. Switchable AttachConn server (reads mode file: "a_drop", "a", "b").
            let attach_mode = dir.join("shared_attach.mode");
            let attach_b_log = dir.join("shared_attach_b.post_hello");
            write_script(
                &dir.join("shared-attach-switch"),
                &format!(
                    "{FRAME_READER_SH}\n\
                     mode=$(cat '{mode}')\n\
                     IFS= read -r _hello\n\
                     if [ \"$mode\" = \"b\" ]; then\n\
                       printf '%s\\n' '{hello_b_framed_full}'\n\
                       cat > '{log}'\n\
                       exit 0\n\
                     fi\n\
                     printf '%s\\n' '{hello_a_framed}'\n\
                     read_ctrl_data || exit 0\n\
                     cat '{attach}'\n\
                     if [ \"$mode\" = \"a_drop\" ]; then\n\
                       read_frame || true\n\
                       exit 0\n\
                     fi\n\
                     cat >/dev/null",
                    mode = attach_mode.display(),
                    log = attach_b_log.display(),
                    attach = attach_bin.display(),
                ),
            );

            // 10. Switchable Watcher server: inspects hello framed flag (plain vs framed)
            //     and mode file ("a_drop", "a_stay", "b").
            let watch_mode = dir.join("watcher.mode");
            let watch_b_log = dir.join("watcher_b.post_hello");
            let hello_b_plain_full = hello_reply("core-B", "box-b", false, 1, FULL_METHODS);
            write_script(
                &dir.join("watcher-switch"),
                &format!(
                    "{FRAME_READER_SH}\n\
                     mode=$(cat '{mode}')\n\
                     IFS= read -r hello\n\
                     case \"$hello\" in\n\
                       *'\"framed\":true'*)\n\
                         if [ \"$mode\" = \"b\" ]; then\n\
                           printf '%s\\n' '{hello_b_framed_full}'\n\
                           cat >> '{log}'\n\
                           exit 0\n\
                         fi\n\
                         printf '%s\\n' '{hello_a_framed}'\n\
                         cat >/dev/null\n\
                         ;;\n\
                       *)\n\
                         if [ \"$mode\" = \"b\" ]; then\n\
                           printf '%s\\n' '{hello_b_plain_full}'\n\
                           cat >> '{log}'\n\
                           exit 0\n\
                         fi\n\
                         printf '%s\\n' '{hello_a_plain}'\n\
                         IFS= read -r _sub || exit 0\n\
                         printf '%s\\n' '{sub_snap}'\n\
                         if [ \"$mode\" = \"a_drop\" ]; then\n\
                           exit 0\n\
                         fi\n\
                         cat >/dev/null\n\
                         ;;\n\
                     esac",
                    mode = watch_mode.display(),
                    log = watch_b_log.display(),
                ),
            );

            // 11. Concurrent first-hello race pair: core-R1 and core-R2, both
            //     recording post-hello bytes (the loser must receive 0 bytes;
            //     the winner stays alive until closed).
            let hello_r1 = hello_reply("core-R1", "race-1", true, 1, SCRIPTED_METHODS);
            let hello_r2 = hello_reply("core-R2", "race-2", true, 1, SCRIPTED_METHODS);
            for (name, reply) in [("race-r1", &hello_r1), ("race-r2", &hello_r2)] {
                let log = dir.join(format!("{name}.post_hello"));
                write_script(
                    &dir.join(name),
                    &format!(
                        "IFS= read -r _hello\n\
                         printf '%s\\n' '{reply}'\n\
                         cat > '{log}'",
                        log = log.display(),
                    ),
                );
            }

            // 12. Two distinct fake cores sharing an identical cloned core.id.
            let hello_clone1 =
                hello_reply("cloned-id-42", "container-1", true, 1, SCRIPTED_METHODS);
            let hello_clone2 =
                hello_reply("cloned-id-42", "container-2", true, 1, SCRIPTED_METHODS);
            for (name, reply) in [("clone-1", &hello_clone1), ("clone-2", &hello_clone2)] {
                write_script(
                    &dir.join(name),
                    &format!(
                        "IFS= read -r _hello\n\
                         printf '%s\\n' '{reply}'\n\
                         cat >/dev/null",
                    ),
                );
            }

            unsafe {
                libc::atexit(remove_fixtures);
            }
            dir
        })
        .path()
}

fn script(name: &str) -> PathBuf {
    fixtures().join(name)
}

fn sd_endpoint(target: &str, session: &str) -> Endpoint {
    Endpoint::SshDocker(endpoint::ssh_docker(target, session).unwrap())
}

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
    let ep = sd_endpoint("ssh+docker://host-a/dev-box", "work");
    let rpc_stats = Arc::new(ConnStats::default());
    let attach_stats = Arc::new(ConnStats::default());

    // 1. shared_rpc pins core-A, drops, reconnects to core-A, then rejects core-B.
    std::fs::write(fixtures().join("shared_rpc.mode"), "a_drop").unwrap();
    let rpc = shared_rpc_counted(
        ep.clone(),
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

    // 2. Dedicated Attach::connect on same endpoint succeeds with core-A,
    //    and rejects core-B before terminal.attach.
    let dedicated = timeout(Attach::connect(
        &ep,
        Some(script("attach-core-a").as_os_str()),
        &observer(),
    ))
    .await
    .unwrap();
    let out = timeout(dedicated.recv()).await.unwrap();
    assert!(matches!(out, Output::Data(ref b) if b == b"hello-pane"));
    drop(dedicated);

    // 3. Shared AttachConn on same endpoint succeeds with core-A, drops,
    //    reconnects with core-A, then rejects core-B before terminal.attach.
    std::fs::write(fixtures().join("shared_attach.mode"), "a_drop").unwrap();
    let shared_attach = AttachConn::with_stats(
        ep.clone(),
        Some(script("shared-attach-switch").into_os_string()),
        Arc::clone(&attach_stats),
    );
    let a1 = timeout(shared_attach.attach(&params())).await.unwrap();
    let out1 = timeout(a1.recv()).await.unwrap();
    assert!(matches!(out1, Output::Data(ref b) if b == b"hello-pane"));
    assert_eq!(attach_stats.snapshot().connects, 1);
    // Signal the scripted peer to drop the transport, then wait for death.
    timeout(a1.send_input(b"drop")).await.unwrap();
    while !matches!(
        timeout(a1.recv()).await,
        Some(Output::Failed(_) | Output::Closed(_)) | None
    ) {}
    drop(a1);

    // Reconnect shared AttachConn with same core-A.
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

    // Now switch shared_rpc to core-B -> CoreMismatch, 0 post-hello bytes.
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

    // Dedicated Attach::connect against core-B -> Open(CoreMismatch), 0 post-hello bytes.
    let err = timeout(Attach::connect(
        &ep,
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

    // Shared AttachConn against core-B -> Open(CoreMismatch), 0 post-hello bytes, stats unchanged.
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
    let first_gen = timeout(async {
        loop {
            let v = watcher.view();
            if v.link == Link::Online && v.generation >= 1 {
                break v.generation;
            }
            watcher.changed_since(v.version).await;
        }
    })
    .await;
    assert_eq!(ep.core_pin().unwrap().pinned().as_deref(), Some("core-A"));

    // Allow a second connect to core-A (same ID) to verify reconnect succeeds.
    let second_gen = timeout(async {
        loop {
            let v = watcher.view();
            if v.link == Link::Online && v.generation > first_gen {
                break v.generation;
            }
            watcher.changed_since(v.version).await;
        }
    })
    .await;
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
