//! SSH-tunneled Docker exec transport tests using scripted fake-ssh helpers.
#![cfg(unix)]

#[path = "common/tmp.rs"]
mod tmp;

use hc_proto::codec::{Reader, Writer};
use hc_proto::endpoint::{self, Endpoint};
use hc_proto::frame::{Frame, Kind};
use hc_proto::transport::{self, Error, ExitKind, ReadHalf, WriteHalf};
use std::ffi::OsStr;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;
use tmp::TestDir;

const DEADLINE: Duration = Duration::from_secs(15);

static FIXTURES: OnceLock<TestDir> = OnceLock::new();

fn fixtures() -> PathBuf {
    FIXTURES
        .get_or_init(|| {
            tmp::arm_ssh_control_dir_cleanup();
            let dir = TestDir::new("hc-tui-fake-ssh-docker");
            for (name, body) in SCRIPTS {
                let path = dir.join(name);
                std::fs::write(&path, format!("#!/bin/sh\n{body}")).unwrap();
                std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
            }
            unsafe {
                libc::atexit(remove_fixtures);
            }
            dir
        })
        .path()
        .to_path_buf()
}

extern "C" fn remove_fixtures() {
    if let Some(dir) = FIXTURES.get() {
        dir.cleanup();
    }
}

const SCRIPTS: &[(&str, &str)] = &[
    ("echo", "exec cat\n"),
    (
        "argv",
        "printf '%s\\n' \"$#\"\nfor a in \"$@\"; do printf '%s\\n' \"$a\"; done\nexec cat\n",
    ),
    (
        "exit",
        "echo 'Error response from daemon: No such container: dev-box' >&2\nexit 125\n",
    ),
    (
        "flood",
        "i=0; while [ $i -lt 5000 ]; do echo \"ssh-docker-flood-$i\" >&2; i=$((i+1)); done\nexec cat\n",
    ),
    (
        "env",
        concat!(
            "printf '%s\\n' ",
            "\"${SSH_ASKPASS-unset}\" ",
            "\"${SSH_ASKPASS_REQUIRE-unset}\" ",
            "\"${DOCKER_HOST-unset}\" ",
            "\"${DOCKER_CONTEXT-unset}\" ",
            "\"${DOCKER_CONFIG-unset}\" ",
            "\"${DOCKER_TLS_VERIFY-unset}\" ",
            "\"${DOCKER_CERT_PATH-unset}\" ",
            "\"${HC_TEST_KEEP-unset}\"\n",
            "exec cat\n",
        ),
    ),
    ("hang", "echo $$ >&2\nexec sleep 60\n"),
];

fn fake(name: &str) -> PathBuf {
    fixtures().join(name)
}

fn ssh_docker_endpoint(target: &str, session: &str) -> Endpoint {
    Endpoint::SshDocker(endpoint::ssh_docker(target, session).unwrap())
}

async fn connect_fake(
    script: &str,
    target: &str,
    session: &str,
) -> (Reader<ReadHalf>, Writer<WriteHalf>, transport::Guard) {
    let conn = transport::connect(
        &ssh_docker_endpoint(target, session),
        Some(fake(script).as_os_str()),
    )
    .await
    .unwrap();
    conn.split()
}

fn reaped(pid: u32) -> bool {
    let err = unsafe { libc::kill(pid as i32, 0) };
    err == -1 && io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
}

async fn child_pid(guard: &transport::Guard) -> u32 {
    timeout(async {
        loop {
            let tail = guard.stderr_tail();
            if let Some(pid) = tail.lines().next().and_then(|l| l.trim().parse().ok()) {
                break pid;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
}

async fn timeout<F: std::future::Future>(f: F) -> F::Output {
    tokio::time::timeout(DEADLINE, f)
        .await
        .expect("deadline exceeded")
}

async fn deadline_wait(cond: impl Fn() -> bool) {
    timeout(async {
        while !cond() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
}

async fn read_argv(reader: &mut Reader<ReadHalf>) -> Vec<String> {
    timeout(async {
        let count_line = reader.read_line().await.unwrap().unwrap();
        let count: usize = String::from_utf8(count_line).unwrap().parse().unwrap();
        let mut args = Vec::with_capacity(count);
        for _ in 0..count {
            let line = reader.read_line().await.unwrap().unwrap();
            args.push(String::from_utf8(line).unwrap());
        }
        args
    })
    .await
}

fn run_reexec_os(test_name: &str, gate: &str, cwd: Option<&Path>, envs: &[(&str, &OsStr)]) {
    let mut cmd = std::process::Command::new(std::env::current_exe().unwrap());
    cmd.args(["--exact", test_name, "--nocapture", "--test-threads=1"])
        .env(gate, "1");
    if let Some(dir) = cwd {
        cmd.current_dir(dir);
    }
    for (k, v) in envs {
        cmd.env(k, v);
    }
    let output = cmd.output().unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stdout}{stderr}");
    assert!(
        stdout.contains("1 passed"),
        "inner test did not run: {stdout}"
    );
}

fn run_reexec(test_name: &str, gate: &str, envs: &[(&str, &str)]) {
    let os_envs: Vec<(&str, &OsStr)> = envs.iter().map(|(k, v)| (*k, OsStr::new(v))).collect();
    run_reexec_os(test_name, gate, None, &os_envs);
}

const ARGV_CTRL_GATE: &str = "HC_TEST_SSH_DOCKER_ARGV_CTRL";

#[test]
fn ssh_docker_argv_includes_control_master_port_and_ipv6_dest() {
    let runtime = TestDir::new_in(Path::new("/tmp"), "sd");
    let ctrl_dir = runtime.join("hc-tui-ssh");
    let sd =
        endpoint::ssh_docker("ssh+docker://alice@[0:0::1]:2222/bob@dev-box", "o'clock").unwrap();
    assert!(
        sd.argv(Some(&ctrl_dir))
            .iter()
            .any(|a| a == "ControlMaster=auto"),
        "fixture control dir must fit within ControlPath bound: {}",
        ctrl_dir.display()
    );
    run_reexec(
        "ssh_docker_argv_ctrl_inner",
        ARGV_CTRL_GATE,
        &[("XDG_RUNTIME_DIR", runtime.path().to_str().unwrap())],
    );
}

#[tokio::test]
async fn ssh_docker_argv_ctrl_inner() {
    if std::env::var_os(ARGV_CTRL_GATE).is_none() {
        return;
    }
    let runtime = std::env::var("XDG_RUNTIME_DIR").unwrap();
    let expected_cp = format!("ControlPath={runtime}/hc-tui-ssh/sdxh22kbmhxknvo-%C");
    let (mut reader, writer, guard) = connect_fake(
        "argv",
        "ssh+docker://alice@[0:0::1]:2222/bob@dev-box",
        "o'clock",
    )
    .await;
    let args = read_argv(&mut reader).await;
    assert_eq!(
        args,
        vec![
            "-T",
            "-o",
            "BatchMode=yes",
            "-o",
            "ConnectTimeout=10",
            "-o",
            "ServerAliveInterval=15",
            "-o",
            "ServerAliveCountMax=4",
            "-o",
            "ControlMaster=auto",
            "-o",
            &expected_cp,
            "-o",
            "ControlPersist=600",
            "-p",
            "2222",
            "alice@::1",
            "docker exec -i -u bob dev-box hc connect '--session=o'\\''clock'",
        ]
    );
    drop(writer);
    let closed = timeout(guard.close()).await.unwrap();
    assert!(closed.status.unwrap().success());
}

const ARGV_FALLBACK_GATE: &str = "HC_TEST_SSH_DOCKER_ARGV_FALLBACK";

#[test]
fn ssh_docker_argv_falls_back_cleanly_when_control_dir_is_unusable() {
    let sd = endpoint::ssh_docker("ssh+docker://host-a/dev-box", "default").unwrap();
    let base = TestDir::new("hct-sd-fb");
    let long_runtime = base.join("x".repeat(70));
    std::fs::create_dir_all(&long_runtime).unwrap();
    let long_ctrl = long_runtime.join("hc-tui-ssh");
    assert!(
        !sd.argv(Some(&long_ctrl))
            .iter()
            .any(|a| a == "ControlMaster=auto"),
        "overlong fixture control dir must exceed ControlPath bound: {}",
        long_ctrl.display()
    );
    run_reexec(
        "ssh_docker_argv_fallback_inner",
        ARGV_FALLBACK_GATE,
        &[("XDG_RUNTIME_DIR", long_runtime.to_str().unwrap())],
    );

    // Also verify unsafe (world-writable) hc-tui-ssh dir drops control options.
    let unsafe_runtime = TestDir::new_in(Path::new("/tmp"), "sdu");
    let unsafe_ctrl = unsafe_runtime.join("hc-tui-ssh");
    assert!(
        sd.argv(Some(&unsafe_ctrl))
            .iter()
            .any(|a| a == "ControlMaster=auto"),
        "unsafe-permission fixture control dir must fit within ControlPath bound: {}",
        unsafe_ctrl.display()
    );
    std::fs::create_dir_all(&unsafe_ctrl).unwrap();
    std::fs::set_permissions(&unsafe_ctrl, std::fs::Permissions::from_mode(0o777)).unwrap();
    run_reexec(
        "ssh_docker_argv_fallback_inner",
        ARGV_FALLBACK_GATE,
        &[("XDG_RUNTIME_DIR", unsafe_runtime.path().to_str().unwrap())],
    );

    // Unsafe characters (whitespace, quotes, '%', '$'), non-UTF-8 bytes, and relative
    // XDG_RUNTIME_DIR paths must omit control options without creating hc-tui-ssh.
    let short_base = TestDir::new_in(Path::new("/tmp"), "sds");
    for leaf in ["rt space", "rt'q", "rt\"q", "rt%C", "rt${HOME}"] {
        let dir = short_base.join(leaf);
        std::fs::create_dir_all(&dir).unwrap();
        run_reexec_os(
            "ssh_docker_argv_fallback_inner",
            ARGV_FALLBACK_GATE,
            None,
            &[("XDG_RUNTIME_DIR", dir.as_os_str())],
        );
        assert!(
            !dir.join("hc-tui-ssh").exists(),
            "rejected XDG_RUNTIME_DIR must not create hc-tui-ssh: {}",
            dir.display()
        );
    }

    let non_utf8_dir = short_base.join(OsStr::from_bytes(b"rt\xffbad"));
    // Creating non-UTF-8 filenames fails on strict filesystems like macOS APFS;
    // either way, control_dir_in must reject it without creating hc-tui-ssh.
    let _ = std::fs::create_dir_all(&non_utf8_dir);
    run_reexec_os(
        "ssh_docker_argv_fallback_inner",
        ARGV_FALLBACK_GATE,
        None,
        &[("XDG_RUNTIME_DIR", non_utf8_dir.as_os_str())],
    );
    assert!(
        !non_utf8_dir.join("hc-tui-ssh").exists(),
        "non-UTF-8 XDG_RUNTIME_DIR must not create hc-tui-ssh"
    );

    let rel_dir = short_base.join("rel-rt");
    std::fs::create_dir_all(&rel_dir).unwrap();
    run_reexec_os(
        "ssh_docker_argv_fallback_inner",
        ARGV_FALLBACK_GATE,
        Some(short_base.path()),
        &[("XDG_RUNTIME_DIR", OsStr::new("rel-rt"))],
    );
    assert!(
        !rel_dir.join("hc-tui-ssh").exists(),
        "relative XDG_RUNTIME_DIR must not create hc-tui-ssh"
    );
}

#[tokio::test]
async fn ssh_docker_argv_fallback_inner() {
    if std::env::var_os(ARGV_FALLBACK_GATE).is_none() {
        return;
    }
    let (mut reader, writer, guard) =
        connect_fake("argv", "ssh+docker://host-a/dev-box", "default").await;
    let args = read_argv(&mut reader).await;
    assert_eq!(
        args,
        vec![
            "-T",
            "-o",
            "BatchMode=yes",
            "-o",
            "ConnectTimeout=10",
            "-o",
            "ServerAliveInterval=15",
            "-o",
            "ServerAliveCountMax=4",
            "host-a",
            "docker exec -i dev-box hc connect '--session=default'",
        ]
    );
    drop(writer);
    let closed = timeout(guard.close()).await.unwrap();
    assert!(closed.status.unwrap().success());
}

const ENV_GATE: &str = "HC_TEST_SSH_DOCKER_ENV_INNER";

#[test]
fn ssh_docker_scrubs_askpass_and_five_local_docker_vars() {
    run_reexec(
        "ssh_docker_env_inner",
        ENV_GATE,
        &[
            ("SSH_ASKPASS", "/bin/true"),
            ("SSH_ASKPASS_REQUIRE", "force"),
            ("DOCKER_HOST", "tcp://127.0.0.1:2375"),
            ("DOCKER_CONTEXT", "local-bad"),
            ("DOCKER_CONFIG", "/tmp/local-docker-cfg"),
            ("DOCKER_TLS_VERIFY", "1"),
            ("DOCKER_CERT_PATH", "/tmp/local-certs"),
            ("HC_TEST_KEEP", "preserved"),
        ],
    );
}

#[tokio::test]
async fn ssh_docker_env_inner() {
    if std::env::var_os(ENV_GATE).is_none() {
        return;
    }
    let (mut reader, writer, guard) =
        connect_fake("env", "ssh+docker://host-a/dev-box", "default").await;
    let mut seen = Vec::new();
    for _ in 0..8 {
        let line = timeout(reader.read_line()).await.unwrap().unwrap();
        seen.push(String::from_utf8(line).unwrap());
    }
    assert_eq!(
        seen,
        [
            "unset",     // SSH_ASKPASS
            "never",     // SSH_ASKPASS_REQUIRE
            "unset",     // DOCKER_HOST
            "unset",     // DOCKER_CONTEXT
            "unset",     // DOCKER_CONFIG
            "unset",     // DOCKER_TLS_VERIFY
            "unset",     // DOCKER_CERT_PATH
            "preserved", // HC_TEST_KEEP
        ]
    );
    drop(writer);
    timeout(guard.close()).await.unwrap();
}

#[tokio::test]
async fn ssh_docker_stdio_plain_and_framed_round_trip_and_eof_close() {
    let (mut reader, mut writer, guard) =
        connect_fake("echo", "ssh+docker://alice@host-a/dev-box", "work").await;
    timeout(async {
        writer
            .write_line(b"{\"jsonrpc\":\"2.0\",\"id\":1}")
            .await
            .unwrap();
        let line = reader.read_line().await.unwrap().unwrap();
        assert_eq!(line, b"{\"jsonrpc\":\"2.0\",\"id\":1}");

        // Binary framed round trip over the same stdio pipe.
        let frame = Frame {
            channel: 0,
            kind: Kind::Data,
            payload: br#"{"jsonrpc":"2.0","id":2}"#.to_vec(),
        };
        writer.write_frame(&frame).await.unwrap();
        let echoed = reader.read_frame().await.unwrap().unwrap();
        assert_eq!(echoed, frame);
    })
    .await;
    drop(writer);
    let closed = timeout(guard.close()).await.unwrap();
    assert!(closed.status.unwrap().success());
}

#[tokio::test]
async fn ssh_docker_nonzero_exit_reports_target_and_stderr_tail() {
    let conn = transport::connect(
        &ssh_docker_endpoint("ssh+docker://alice@[::1]:2222/bob@dev-box", "default"),
        Some(fake("exit").as_os_str()),
    )
    .await
    .unwrap();
    let err = timeout(conn.close()).await.unwrap_err();
    let msg = err.to_string();
    assert!(
        msg.starts_with("ssh+docker on alice@[::1]:2222/dev-box exited with "),
        "{msg}"
    );
    assert!(msg.contains("No such container: dev-box"), "{msg}");
    let Error::Exit {
        kind,
        target,
        status,
        stderr_tail,
    } = err
    else {
        panic!("expected Exit, got {err:?}");
    };
    assert_eq!(kind, ExitKind::SshDocker);
    assert_eq!(target, "alice@[::1]:2222/dev-box");
    assert_eq!(status.code(), Some(125));
    assert!(stderr_tail.contains("No such container: dev-box"));
}

#[tokio::test]
async fn ssh_docker_stderr_flood_keeps_bounded_tail() {
    let (mut reader, mut writer, guard) =
        connect_fake("flood", "ssh+docker://host-a/dev-box", "default").await;
    timeout(async {
        writer.write_line(b"{\"id\":2}").await.unwrap();
        assert_eq!(reader.read_line().await.unwrap().unwrap(), b"{\"id\":2}");
    })
    .await;
    deadline_wait(|| guard.stderr_tail().len() >= 8 * 1024).await;
    let tail = guard.stderr_tail();
    assert!(tail.len() <= 8 * 1024, "tail len={}", tail.len());
    assert!(tail.contains("ssh-docker-flood-"), "{tail}");
    drop((reader, writer, guard));
}

#[tokio::test]
async fn dropping_unclosed_ssh_docker_guard_kills_and_reaps() {
    let (_reader, _writer, guard) =
        connect_fake("hang", "ssh+docker://host-a/dev-box", "default").await;
    let pid = child_pid(&guard).await;
    let start = std::time::Instant::now();
    drop(guard);
    deadline_wait(move || reaped(pid)).await;
    assert!(
        start.elapsed() < Duration::from_secs(2),
        "drop took {:?}",
        start.elapsed()
    );
}

#[tokio::test]
async fn cancelled_ssh_docker_close_kills_and_reaps_child() {
    let (_reader, writer, guard) =
        connect_fake("hang", "ssh+docker://host-a/dev-box", "default").await;
    let pid = child_pid(&guard).await;
    drop(writer);
    let mut close = Box::pin(guard.close());
    let early = tokio::time::timeout(Duration::from_millis(50), &mut close).await;
    assert!(early.is_err(), "hang child ignores stdin EOF until timeout");
    drop(close);
    deadline_wait(move || reaped(pid)).await;
}

#[tokio::test]
async fn missing_ssh_binary_is_a_spawn_error() {
    fixtures();
    let scratch = TestDir::new("hct-sd-missing");
    let missing = scratch.join("ssh");
    let err = transport::connect(
        &ssh_docker_endpoint("ssh+docker://host-a/dev-box", "default"),
        Some(missing.as_os_str()),
    )
    .await
    .unwrap_err();
    let Error::Spawn { program, .. } = err else {
        panic!("expected Spawn, got {err:?}");
    };
    assert!(program.contains("ssh"), "{program}");
}

#[test]
fn ssh_docker_exit_message_formatting() {
    use std::os::unix::process::ExitStatusExt;
    let status = std::process::ExitStatus::from_raw(255 << 8);
    let err = Error::Exit {
        kind: ExitKind::SshDocker,
        target: "alice@host-a:2222/dev-box".into(),
        status,
        stderr_tail: "\n  Permission denied \n".into(),
    };
    assert_eq!(
        err.to_string(),
        format!("ssh+docker on alice@host-a:2222/dev-box exited with {status}: Permission denied")
    );

    let blank = Error::Exit {
        kind: ExitKind::SshDocker,
        target: "host-a/dev-box".into(),
        status,
        stderr_tail: "  \n\t ".into(),
    };
    assert_eq!(
        blank.to_string(),
        format!("ssh+docker on host-a/dev-box exited with {status}")
    );
}
