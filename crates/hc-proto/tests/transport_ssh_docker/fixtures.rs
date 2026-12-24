use crate::tmp::{self, TestDir};
use hc_proto::codec::{Reader, Writer};
use hc_proto::endpoint::{self, Endpoint};
use hc_proto::transport::{self, ReadHalf, WriteHalf};
use std::ffi::OsStr;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

pub(crate) const DEADLINE: Duration = Duration::from_secs(15);

pub(crate) const ARGV_CTRL_GATE: &str = "HC_TEST_SSH_DOCKER_ARGV_CTRL";
pub(crate) const ARGV_FALLBACK_GATE: &str = "HC_TEST_SSH_DOCKER_ARGV_FALLBACK";
pub(crate) const ENV_GATE: &str = "HC_TEST_SSH_DOCKER_ENV_INNER";

static FIXTURES: OnceLock<TestDir> = OnceLock::new();

pub(crate) fn fixtures() -> PathBuf {
    FIXTURES
        .get_or_init(|| {
            let in_reexec = [ARGV_CTRL_GATE, ARGV_FALLBACK_GATE, ENV_GATE]
                .iter()
                .any(|gate| std::env::var_os(gate).is_some());
            if !in_reexec {
                let _ = tmp::isolate_ssh_control_dir();
            }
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

pub(crate) fn fake(name: &str) -> PathBuf {
    fixtures().join(name)
}

pub(crate) fn ssh_docker_endpoint(target: &str, session: &str) -> Endpoint {
    Endpoint::SshDocker(endpoint::ssh_docker(target, session).unwrap())
}

pub(crate) async fn connect_fake(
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

pub(crate) fn reaped(pid: u32) -> bool {
    let err = unsafe { libc::kill(pid as i32, 0) };
    err == -1 && io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
}

pub(crate) async fn child_pid(guard: &transport::Guard) -> u32 {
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

pub(crate) async fn timeout<F: std::future::Future>(f: F) -> F::Output {
    tokio::time::timeout(DEADLINE, f)
        .await
        .expect("deadline exceeded")
}

pub(crate) async fn deadline_wait(cond: impl Fn() -> bool) {
    timeout(async {
        while !cond() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
}

pub(crate) async fn read_argv(reader: &mut Reader<ReadHalf>) -> Vec<String> {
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

pub(crate) fn run_reexec_os(
    test_name: &str,
    gate: &str,
    cwd: Option<&Path>,
    envs: &[(&str, &OsStr)],
) {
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

pub(crate) fn run_reexec(test_name: &str, gate: &str, envs: &[(&str, &str)]) {
    let os_envs: Vec<(&str, &OsStr)> = envs.iter().map(|(k, v)| (*k, OsStr::new(v))).collect();
    run_reexec_os(test_name, gate, None, &os_envs);
}
