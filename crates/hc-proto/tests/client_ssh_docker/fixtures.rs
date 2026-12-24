use crate::common;
use crate::common::fakecore;
use crate::common::scratch::{TestDir, isolate_ssh_control_dir};
use crate::common::subscribe;
use hc_proto::endpoint::{self, Endpoint};
use hc_proto::frame::Frame;
use serde_json::{Value, json};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

pub(crate) const DEADLINE: Duration = Duration::from_secs(15);

/// Includes `rpc.discover`, `events.subscribe`, `terminal.attach`, and
/// `terminal.list` so any post-`hello` failure to abort before discovery or
/// subscribe/attach would be caught immediately.
pub(crate) const FULL_METHODS: &[&str] = &[
    "hello",
    "rpc.discover",
    "terminal.list",
    "terminal.attach",
    "events.subscribe",
];

/// Methods without `rpc.discover` for deterministic scripted RPC request IDs.
pub(crate) const SCRIPTED_METHODS: &[&str] = &[
    "hello",
    "terminal.list",
    "terminal.attach",
    "events.subscribe",
];

pub(crate) async fn timeout<F: std::future::Future>(f: F) -> F::Output {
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

pub(crate) fn json_line(value: &Value) -> String {
    serde_json::to_string(value).unwrap()
}

pub(crate) fn write_script(path: &Path, body: &str) {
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

pub(crate) fn hello_reply(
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
pub(crate) fn fixtures() -> &'static Path {
    FIXTURES
        .get_or_init(|| {
            let _ = isolate_ssh_control_dir();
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

            let make_reject_probe = |name: &str, reply: &str| {
                let log = dir.join(format!("{name}.post_hello"));
                write_script(
                    &dir.join(name),
                    &format!(
                        "IFS= read -r _hello\n\
                         : > '{log}'\n\
                         printf '%s\\n' '{reply}'\n\
                         cat >> '{log}'",
                        log = log.display(),
                    ),
                );
            };

            let hello_a_framed = hello_reply("core-A", "box-a", true, 1, SCRIPTED_METHODS);
            let hello_b_framed_full = hello_reply("core-B", "box-b", true, 1, FULL_METHODS);
            let hello_a_plain = hello_reply("core-A", "box-a", false, 1, SCRIPTED_METHODS);
            let hello_b_plain_full = hello_reply("core-B", "box-b", false, 1, FULL_METHODS);

            // 1–4. Framed RPC & attach servers for core-A and core-B reject probes.
            for (name, bin) in [("rpc-core-a", &list_bin), ("attach-core-a", &attach_bin)] {
                write_script(
                    &dir.join(name),
                    &format!(
                        "{FRAME_READER_SH}\n\
                         IFS= read -r _hello\n\
                         printf '%s\\n' '{hello_a_framed}'\n\
                         read_ctrl_data || exit 0\n\
                         cat '{}'\n\
                         cat >/dev/null",
                        bin.display(),
                    ),
                );
            }
            make_reject_probe("rpc-core-b-probe", &hello_b_framed_full);
            make_reject_probe("attach-core-b-probe", &hello_b_framed_full);

            // 5–6. Plain-mode subscription servers for core-A and core-B reject probe.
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
            make_reject_probe("sub-core-b-probe", &hello_b_plain_full);

            // 7. Invalid / empty / unsupported hello probes (framed and plain).
            for (name, id, label, framed, generation) in [
                ("hello-gen99", "core-bad-gen", "bad", true, 99),
                ("hello-framed-refused", "core-no-frame", "bad", false, 1),
                ("hello-empty-id", "", "empty", true, 1),
                ("hello-whitespace-id", "  \t ", "ws", true, 1),
                ("hello-plain-empty-id", "  ", "ws", false, 1),
            ] {
                make_reject_probe(
                    name,
                    &hello_reply(id, label, framed, generation, FULL_METHODS),
                );
            }
            make_reject_probe("hello-malformed", "{not-json");

            // 8. Switchable shared_rpc server (reads mode file: "a", "a_drop", "b").
            let rpc_mode = dir.join("shared_rpc.mode");
            let rpc_b_log = dir.join("shared_rpc_b.post_hello");
            write_script(
                &dir.join("shared-rpc-switch"),
                &format!(
                    "{FRAME_READER_SH}\n\
                     mode=$(cat '{mode}')\n\
                     IFS= read -r _hello\n\
                     if [ \"$mode\" = \"b\" ]; then\n\
                       : > '{log}'\n\
                       printf '%s\\n' '{hello_b_framed_full}'\n\
                       cat >> '{log}'\n\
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
                       : > '{log}'\n\
                       printf '%s\\n' '{hello_b_framed_full}'\n\
                       cat >> '{log}'\n\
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
            write_script(
                &dir.join("watcher-switch"),
                &format!(
                    "{FRAME_READER_SH}\n\
                     mode=$(cat '{mode}')\n\
                     IFS= read -r hello\n\
                     case \"$hello\" in\n\
                       *'\"framed\":true'*)\n\
                         if [ \"$mode\" = \"b\" ]; then\n\
                           : >> '{log}'\n\
                           printf '%s\\n' '{hello_b_framed_full}'\n\
                           cat >> '{log}'\n\
                           exit 0\n\
                         fi\n\
                         printf '%s\\n' '{hello_a_framed}'\n\
                         cat >/dev/null\n\
                         ;;\n\
                       *)\n\
                         if [ \"$mode\" = \"b\" ]; then\n\
                           : >> '{log}'\n\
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

            // 11. Concurrent first-hello race pair: core-R1 and core-R2.
            let hello_r1 = hello_reply("core-R1", "race-1", true, 1, SCRIPTED_METHODS);
            let hello_r2 = hello_reply("core-R2", "race-2", true, 1, SCRIPTED_METHODS);
            for (name, reply) in [("race-r1", &hello_r1), ("race-r2", &hello_r2)] {
                let log = dir.join(format!("{name}.post_hello"));
                write_script(
                    &dir.join(name),
                    &format!(
                        "IFS= read -r _hello\n\
                         : > '{log}'\n\
                         printf '%s\\n' '{reply}'\n\
                         cat >> '{log}'",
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

pub(crate) fn script(name: &str) -> PathBuf {
    fixtures().join(name)
}

pub(crate) fn sd_endpoint(target: &str, session: &str) -> Endpoint {
    let _ = isolate_ssh_control_dir();
    Endpoint::SshDocker(endpoint::ssh_docker(target, session).unwrap())
}
