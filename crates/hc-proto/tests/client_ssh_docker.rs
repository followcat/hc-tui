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
    Attach, AttachConn, AttachError, Client, ConnectParts, Error as ClientError, Output,
    shared_rpc_counted, shared_rpc_with_pin,
};
use hc_proto::endpoint::{self, CoreDrift, CorePin, Endpoint};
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
    let assert_client_mismatch = |err: ClientError| match err {
        ClientError::CoreMismatch { expected, actual } => {
            assert_eq!(expected, "core-A");
            assert_eq!(actual, "core-B");
        }
        other => panic!("expected CoreMismatch, got {other:?}"),
    };

    // 1. Client::connect_counted
    assert_client_mismatch(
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
        SubscribeError::Open(e) => assert_client_mismatch(e),
        other => panic!("expected Open(CoreMismatch), got {other:?}"),
    }

    // 3. shared_rpc_counted
    let rpc = shared_rpc_counted(
        ep.clone(),
        Some(sentinel.clone().into_os_string()),
        Arc::clone(&stats),
    );
    assert_client_mismatch(timeout(rpc()).await.unwrap_err());

    // 4. Dedicated Attach::connect
    match timeout(Attach::connect(
        &ep,
        Some(sentinel.as_os_str()),
        &observer(),
    ))
    .await
    .unwrap_err()
    {
        AttachError::Open(e) => assert_client_mismatch(e),
        other => panic!("expected Open(CoreMismatch), got {other:?}"),
    }

    // 5. Shared AttachConn
    let attach_conn = AttachConn::with_stats(
        ep.clone(),
        Some(sentinel.into_os_string()),
        Arc::clone(&stats),
    );
    match timeout(attach_conn.attach(&params())).await.unwrap_err() {
        AttachError::Open(e) => assert_client_mismatch(e),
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
             printf '%s\\n' '{hello_a_full}'\n\
             cat > '{post_hello}'",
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

    let err = timeout(handle).await.unwrap().unwrap_err();
    assert!(matches!(
        err,
        ClientError::CoreMismatch {
            ref expected,
            ref actual
        } if expected == "core-A" && actual == "core-B"
    ));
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
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::io::AsyncWriteExt;
    use tokio::sync::Notify;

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

    assert!(matches!(
        timeout(rpc()).await.unwrap_err(),
        ClientError::CoreMismatch {
            ref expected,
            ref actual
        } if expected == "core-A" && actual == "core-B"
    ));
    assert!(matches!(
        timeout(attach_conn.attach(&params())).await.unwrap_err(),
        AttachError::Open(ClientError::CoreMismatch {
            ref expected,
            ref actual
        }) if expected == "core-A" && actual == "core-B"
    ));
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
    // Let w2 enter Stage::Connecting(cell) before latching drift and releasing.
    for _ in 0..8 {
        tokio::task::yield_now().await;
    }
    assert!(rpc_pin.verify("core-B").is_err());
    rpc_release.notify_one();

    for res in [timeout(w1).await.unwrap(), timeout(w2).await.unwrap()] {
        assert!(matches!(
            res.unwrap_err(),
            ClientError::CoreMismatch {
                ref expected,
                ref actual
            } if expected == "core-A" && actual == "core-B"
        ));
    }
    assert_eq!(rpc_opens.load(Ordering::SeqCst), 1);
    assert!(matches!(
        timeout(rpc_gated()).await.unwrap_err(),
        ClientError::CoreMismatch { .. }
    ));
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
                        // Connection must tear down without ever issuing terminal.attach.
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
        assert!(matches!(
            res.unwrap_err(),
            AttachError::Open(ClientError::CoreMismatch {
                ref expected,
                ref actual
            }) if expected == "core-A" && actual == "core-B"
        ));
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

async fn open_in_memory_core_a() -> (Client, Subscription) {
    use tokio::io::AsyncWriteExt;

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
        // Keep subscription stream open until client drops it.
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
async fn watcher_parks_terminally_with_zero_post_drift_retries() {
    use hc_proto::watch::SubAttempt;
    use std::sync::atomic::{AtomicUsize, Ordering};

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

    timeout(async {
        loop {
            let v = watcher.view();
            if v.link == Link::Online && v.rpc == Link::Online && v.inventory.terminals().len() == 1
            {
                break;
            }
            watcher.changed_since(v.version).await;
        }
    })
    .await;

    // Latch drift and wait for terminal parking.
    assert!(pin.verify("core-B").is_err());
    let parked = timeout(async {
        loop {
            let v = watcher.view();
            if v.link == Link::Stopped && v.rpc == Link::Stopped {
                break v;
            }
            watcher.changed_since(v.version).await;
        }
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
    use hc_proto::watch::SubAttempt;
    use std::sync::atomic::{AtomicUsize, Ordering};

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

    let view = timeout(async {
        loop {
            let v = watcher.view();
            if v.version >= 1 && v.link == Link::Stopped && v.rpc == Link::Stopped {
                break v;
            }
            watcher.changed_since(v.version).await;
        }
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
    use hc_proto::watch::SubAttempt;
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
    timeout(async {
        loop {
            let v = w1.view();
            if v.link == Link::Online && v.rpc == Link::Online && v.inventory.terminals().len() == 1
            {
                break;
            }
            w1.changed_since(v.version).await;
        }
    })
    .await;
    assert!(pin1.verify("core-B").is_err());
    timeout(async {
        loop {
            let v = w1.view();
            if v.link == Link::Stopped && v.rpc == Link::Stopped {
                break;
            }
            w1.changed_since(v.version).await;
        }
    })
    .await;
    w1.stop();
    let v1 = w1.view();

    // 2. Stop-first ordering: hold a watch::Ref so CorePin::drifted() is latched
    //    while watch notification is still blocked, then fire watcher.stop() so
    //    the biased stop arm runs Actor::shutdown() ahead of the drift arm.
    let pin2 = CorePin::new();
    assert_eq!(pin2.verify("core-A"), Ok(()));
    let w2 = make_live_watcher(pin2.clone());
    let v2_online = timeout(async {
        loop {
            let v = w2.view();
            if v.link == Link::Online && v.rpc == Link::Online && v.inventory.terminals().len() == 1
            {
                break v;
            }
            w2.changed_since(v.version).await;
        }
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
    let v2 = timeout(async {
        loop {
            let v = w2.view();
            if v.version > v2_online.version && v.link == Link::Stopped && v.rpc == Link::Stopped {
                break v;
            }
            w2.changed_since(v.version).await;
        }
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
