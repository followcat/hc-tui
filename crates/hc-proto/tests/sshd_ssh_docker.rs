//! Isolated opt-in (`#[ignore]`) integration tests for `ssh+docker://` against
//! ephemeral scratch `sshd` servers on `127.0.0.1` with temporary keys and a
//! stub `docker` invoking a scratch fake core. Never touches real user SSH
//! config, real `$XDG_RUNTIME_DIR`, or real `hc` sessions.
//!
//! Run with:
//! `cargo test -p hc-proto --test sshd_ssh_docker -- --ignored --nocapture`
#![cfg(unix)]

#[path = "common/tmp.rs"]
mod tmp;

use hc_proto::client::Client;
use hc_proto::endpoint::{self, CONTROL_PATH_MAX, Endpoint};
use hc_proto::transport::{self, Error as TransportError};
use serde_json::json;
use std::io;
use std::net::TcpListener;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};
use tmp::TestDir;

const DEADLINE: Duration = Duration::from_secs(20);

fn find_sshd() -> PathBuf {
    for candidate in ["/usr/sbin/sshd", "/usr/bin/sshd", "/sbin/sshd"] {
        let p = Path::new(candidate);
        if p.is_file() {
            return p.to_path_buf();
        }
    }
    panic!("sshd not found; install openssh-server to run ignored sshd tests");
}

fn current_user() -> String {
    let out = Command::new("id").arg("-un").output().unwrap();
    assert!(out.status.success(), "id -un failed");
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

fn free_port() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.local_addr().unwrap().port()
}

fn write_exec(path: &Path, body: &str) {
    std::fs::write(path, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

struct ScratchSshd {
    port: u16,
    child: Child,
}

impl ScratchSshd {
    fn start(
        dir: &Path,
        name: &str,
        host_key: &Path,
        authorized_keys: &Path,
        stub_bin: &Path,
    ) -> Self {
        let port = free_port();
        let cfg = dir.join(format!("sshd_config_{name}"));
        let pid_file = dir.join(format!("sshd_{name}.pid"));
        let config_text = format!(
            "ListenAddress 127.0.0.1\n\
             Port {port}\n\
             HostKey {host_key}\n\
             AuthorizedKeysFile {auth_keys}\n\
             PidFile {pid_file}\n\
             PasswordAuthentication no\n\
             KbdInteractiveAuthentication no\n\
             PubkeyAuthentication yes\n\
             UsePAM no\n\
             StrictModes no\n\
             PermitUserEnvironment yes\n\
             AcceptEnv DOCKER_HOST DOCKER_CONTEXT DOCKER_CONFIG DOCKER_TLS_VERIFY DOCKER_CERT_PATH\n\
             SetEnv PATH={stub_bin}:/usr/bin:/bin\n",
            host_key = host_key.display(),
            auth_keys = authorized_keys.display(),
            pid_file = pid_file.display(),
            stub_bin = stub_bin.display(),
        );
        std::fs::write(&cfg, config_text).unwrap();

        let child = Command::new(find_sshd())
            .args(["-D", "-e", "-f"])
            .arg(&cfg)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("failed to spawn scratch sshd");

        let guard = Self { port, child };
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(5) {
            if std::net::TcpStream::connect(("127.0.0.1", port)).is_ok() {
                return guard;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        panic!("scratch sshd on 127.0.0.1:{port} did not start listening in time");
    }
}

impl Drop for ScratchSshd {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

struct ScratchEnv {
    dir: TestDir,
    user: String,
    sshd1: ScratchSshd,
    sshd2: ScratchSshd,
    ssh_wrap: PathBuf,
    ssh_wrap_setenv: PathBuf,
    ssh_wrap_aliases: PathBuf,
    ssh_cfg: PathBuf,
    log_dir: PathBuf,
}

impl ScratchEnv {
    fn new() -> Self {
        let dir = TestDir::new("hct-sshd");
        let user = current_user();

        let host_key = dir.join("host_ed25519");
        let client_key = dir.join("client_ed25519");
        for key in [&host_key, &client_key] {
            let status = Command::new("ssh-keygen")
                .args(["-q", "-t", "ed25519", "-N", "", "-f"])
                .arg(key)
                .status()
                .expect("ssh-keygen failed");
            assert!(status.success(), "ssh-keygen exited nonzero");
        }

        let auth_keys = dir.join("authorized_keys");
        let pub_key = std::fs::read_to_string(dir.join("client_ed25519.pub")).unwrap();
        std::fs::write(&auth_keys, pub_key).unwrap();
        std::fs::set_permissions(&auth_keys, std::fs::Permissions::from_mode(0o600)).unwrap();

        let stub_bin = dir.join("bin");
        let log_dir = dir.join("logs");
        std::fs::create_dir_all(&stub_bin).unwrap();
        std::fs::create_dir_all(&log_dir).unwrap();

        let hello_json = |core_id: &str| {
            serde_json::to_string(&json!({
                "jsonrpc": "2.0",
                "id": 0,
                "result": {
                    "generation": 1,
                    "version": "fake-core 0.0",
                    "framed": true,
                    "core": {"id": core_id, "name": "sshd-fake"},
                    "methods": ["hello", "terminal.list"],
                    "features": [],
                }
            }))
            .unwrap()
        };
        let hello_ok = hello_json("sshd-core-1");
        let hello_ctx_a = hello_json("sshd-core-ctx-a");
        let hello_ctx_b = hello_json("sshd-core-ctx-b");

        // Stub `docker` executed by scratch sshd on remote PATH.
        // Supports container names that select behaviors:
        // - `dev-box`: normal fake core; logs SSH_CONNECTION and DOCKER_* env.
        //   Returns a context-specific core.id when DOCKER_CONTEXT is ctx-a/ctx-b.
        // - `flood-box`: floods > 16 KiB to stderr before answering hello.
        // - `fail-box`: writes stderr and exits 125.
        // - `child-box`: spawns a reader descendant, records its PID, and exits on EOF.
        let docker_stub = stub_bin.join("docker");
        write_exec(
            &docker_stub,
            &format!(
                r#"
container="$3"
stamp="{log_dir}/call.$$.$container"
printf 'SSH_CONNECTION=%s\nDOCKER_HOST=%s\nDOCKER_CONTEXT=%s\nDOCKER_CONFIG=%s\nDOCKER_TLS_VERIFY=%s\nDOCKER_CERT_PATH=%s\n' \
  "${{SSH_CONNECTION-unset}}" \
  "${{DOCKER_HOST-unset}}" \
  "${{DOCKER_CONTEXT-unset}}" \
  "${{DOCKER_CONFIG-unset}}" \
  "${{DOCKER_TLS_VERIFY-unset}}" \
  "${{DOCKER_CERT_PATH-unset}}" > "$stamp"

case "${{DOCKER_CONTEXT-}}" in
  ctx-a) hello='{hello_ctx_a}' ;;
  ctx-b) hello='{hello_ctx_b}' ;;
  *) hello='{hello_ok}' ;;
esac

case "$container" in
  fail-box)
    echo 'Error response from daemon: No such container: fail-box' >&2
    exit 125
    ;;
  flood-box)
    i=0
    while [ $i -lt 1200 ]; do
      echo "sshd-stderr-flood-line-$i" >&2
      i=$((i+1))
    done
    IFS= read -r _hello
    printf '%s\n' "$hello"
    cat >/dev/null
    ;;
  child-box)
    IFS= read -r _hello
    printf '%s\n' "$hello"
    sh -c 'echo $$ > "{log_dir}/descendant.pid"; exec cat >/dev/null'
    ;;
  *)
    IFS= read -r _hello
    printf '%s\n' "$hello"
    cat >/dev/null
    ;;
esac
"#,
                log_dir = log_dir.display(),
            ),
        );

        let sshd1 = ScratchSshd::start(dir.path(), "one", &host_key, &auth_keys, &stub_bin);
        let sshd2 = ScratchSshd::start(dir.path(), "two", &host_key, &auth_keys, &stub_bin);

        // Isolated SSH client config with SendEnv DOCKER_* to verify our local
        // scrubbing blocks accidental inherited forwarding.
        let ssh_cfg = dir.join("ssh_config");
        std::fs::write(
            &ssh_cfg,
            format!(
                "Host *\n\
                 \tIdentityFile {key}\n\
                 \tIdentitiesOnly yes\n\
                 \tStrictHostKeyChecking no\n\
                 \tUserKnownHostsFile /dev/null\n\
                 \tLogLevel ERROR\n\
                 \tSendEnv DOCKER_HOST DOCKER_CONTEXT DOCKER_CONFIG DOCKER_TLS_VERIFY DOCKER_CERT_PATH\n",
                key = client_key.display(),
            ),
        )
        .unwrap();

        let ssh_wrap = dir.join("ssh-wrap");
        write_exec(
            &ssh_wrap,
            &format!("exec /usr/bin/ssh -F '{}' \"$@\"", ssh_cfg.display()),
        );

        // Second isolated SSH config with explicit SetEnv DOCKER_CONTEXT=explicit-setenv.
        let ssh_cfg_setenv = dir.join("ssh_config_setenv");
        std::fs::write(
            &ssh_cfg_setenv,
            format!(
                "Host *\n\
                 \tIdentityFile {key}\n\
                 \tIdentitiesOnly yes\n\
                 \tStrictHostKeyChecking no\n\
                 \tUserKnownHostsFile /dev/null\n\
                 \tLogLevel ERROR\n\
                 \tSetEnv DOCKER_CONTEXT=explicit-setenv\n",
                key = client_key.display(),
            ),
        )
        .unwrap();

        let ssh_wrap_setenv = dir.join("ssh-wrap-setenv");
        write_exec(
            &ssh_wrap_setenv,
            &format!("exec /usr/bin/ssh -F '{}' \"$@\"", ssh_cfg_setenv.display()),
        );

        // Third isolated SSH config defining two Host aliases that resolve to
        // the exact same (127.0.0.1, port, user) with different SetEnv DOCKER_CONTEXT.
        let ssh_cfg_aliases = dir.join("ssh_config_aliases");
        std::fs::write(
            &ssh_cfg_aliases,
            format!(
                "Host alias-ctx-a\n\
                 \tHostName 127.0.0.1\n\
                 \tPort {port}\n\
                 \tUser {user}\n\
                 \tSetEnv DOCKER_CONTEXT=ctx-a\n\
                 Host alias-ctx-b\n\
                 \tHostName 127.0.0.1\n\
                 \tPort {port}\n\
                 \tUser {user}\n\
                 \tSetEnv DOCKER_CONTEXT=ctx-b\n\
                 Host *\n\
                 \tIdentityFile {key}\n\
                 \tIdentitiesOnly yes\n\
                 \tStrictHostKeyChecking no\n\
                 \tUserKnownHostsFile /dev/null\n\
                 \tLogLevel ERROR\n",
                port = sshd1.port,
                key = client_key.display(),
            ),
        )
        .unwrap();

        let ssh_wrap_aliases = dir.join("ssh-wrap-aliases");
        write_exec(
            &ssh_wrap_aliases,
            &format!(
                "exec /usr/bin/ssh -F '{}' \"$@\"",
                ssh_cfg_aliases.display()
            ),
        );

        Self {
            dir,
            user,
            sshd1,
            sshd2,
            ssh_wrap,
            ssh_wrap_setenv,
            ssh_wrap_aliases,
            ssh_cfg,
            log_dir,
        }
    }

    fn clear_logs(&self) {
        if let Ok(entries) = std::fs::read_dir(&self.log_dir) {
            for e in entries.flatten() {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }

    fn call_logs(&self, container: &str) -> Vec<String> {
        let suffix = format!(".{container}");
        let mut out = Vec::new();
        for entry in std::fs::read_dir(&self.log_dir).unwrap().flatten() {
            if entry.file_name().to_string_lossy().ends_with(&suffix) {
                out.push(std::fs::read_to_string(entry.path()).unwrap());
            }
        }
        out
    }
}

fn control_sockets(runtime: &Path) -> Vec<PathBuf> {
    let dir = runtime.join("hc-tui-ssh");
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| !p.file_name().unwrap().to_string_lossy().contains(".tmp"))
        .collect()
}

fn pid_gone(pid: i32) -> bool {
    let rc = unsafe { libc::kill(pid, 0) };
    rc == -1 && io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
}

async fn timeout<F: std::future::Future>(f: F) -> F::Output {
    tokio::time::timeout(DEADLINE, f)
        .await
        .expect("sshd integration test deadline exceeded")
}

const INNER_GATE: &str = "HC_TEST_SSHD_SSH_DOCKER_INNER";

/// Opt-in integration test exercising real OpenSSH `ControlMaster=auto`,
/// multiplexing, port/user socket isolation, `SendEnv` scrubbing vs `SetEnv`,
/// stderr draining, descendant cleanup, and recovery after master loss.
#[test]
#[ignore = "requires local sshd and spawns ephemeral 127.0.0.1 SSH servers"]
fn sshd_ssh_docker_end_to_end() {
    let runtime = TestDir::new_in(Path::new("/tmp"), "srt");
    let ctrl_dir = runtime.join("hc-tui-ssh");
    let sd = endpoint::ssh_docker("ssh+docker://alice@127.0.0.1:22/dev-box", "default").unwrap();
    assert!(
        sd.argv(Some(&ctrl_dir))
            .iter()
            .any(|a| a == "ControlMaster=auto"),
        "fixture control dir must fit within ControlPath bound: {}",
        ctrl_dir.display()
    );
    let output = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "sshd_ssh_docker_inner",
            "--ignored",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(INNER_GATE, "1")
        .env("XDG_RUNTIME_DIR", runtime.path())
        .env("DOCKER_HOST", "tcp://local-leak:2375")
        .env("DOCKER_CONTEXT", "local-leak-ctx")
        .env("DOCKER_CONFIG", "/tmp/local-leak-cfg")
        .env("DOCKER_TLS_VERIFY", "1")
        .env("DOCKER_CERT_PATH", "/tmp/local-leak-certs")
        .output()
        .unwrap();

    // Clean up any persisting ControlMaster sockets before TempDir drops.
    for sock in control_sockets(runtime.path()) {
        let _ = Command::new("/usr/bin/ssh")
            .args(["-S"])
            .arg(&sock)
            .args(["-O", "exit", "127.0.0.1"])
            .output();
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stdout}{stderr}");
    assert!(
        stdout.contains("1 passed"),
        "inner test did not run: {stdout}"
    );
}

#[tokio::test]
#[ignore = "invoked by sshd_ssh_docker_end_to_end"]
async fn sshd_ssh_docker_inner() {
    if std::env::var_os(INNER_GATE).is_none() {
        return;
    }

    let runtime = PathBuf::from(std::env::var("XDG_RUNTIME_DIR").unwrap());
    let env = ScratchEnv::new();

    let target1 = format!(
        "ssh+docker://{}@127.0.0.1:{}/dev-box",
        env.user, env.sshd1.port
    );
    let ep1 = Endpoint::SshDocker(endpoint::ssh_docker(&target1, "default").unwrap());

    // 1. Concurrent initial opens succeed safely under ControlMaster=auto.
    let (c1, c2, c3) = timeout(async {
        tokio::join!(
            Client::connect(&ep1, Some(env.ssh_wrap.as_os_str())),
            Client::connect(&ep1, Some(env.ssh_wrap.as_os_str())),
            Client::connect(&ep1, Some(env.ssh_wrap.as_os_str())),
        )
    })
    .await;
    let c1 = c1.expect("concurrent open 1");
    let c2 = c2.expect("concurrent open 2");
    let c3 = c3.expect("concurrent open 3");
    assert_eq!(c1.core().id, "sshd-core-1");
    assert_eq!(c2.core().id, "sshd-core-1");
    assert_eq!(c3.core().id, "sshd-core-1");

    let socks_after_1 = control_sockets(&runtime);
    assert_eq!(
        socks_after_1.len(),
        1,
        "expected 1 control socket for port 1, got {socks_after_1:?}"
    );
    timeout(c1.close()).await.unwrap();
    timeout(c2.close()).await.unwrap();
    timeout(c3.close()).await.unwrap();

    // 2. Subsequent streams reuse the established master (identical SSH_CONNECTION).
    env.clear_logs();
    let r1 = timeout(Client::connect(&ep1, Some(env.ssh_wrap.as_os_str())))
        .await
        .unwrap();
    let r2 = timeout(Client::connect(&ep1, Some(env.ssh_wrap.as_os_str())))
        .await
        .unwrap();
    timeout(r1.close()).await.unwrap();
    timeout(r2.close()).await.unwrap();

    let logs = env.call_logs("dev-box");
    assert_eq!(logs.len(), 2, "expected 2 call logs, got {logs:?}");
    let conn_line = |s: &str| {
        s.lines()
            .find(|l| l.starts_with("SSH_CONNECTION="))
            .unwrap()
            .to_owned()
    };
    assert_eq!(
        conn_line(&logs[0]),
        conn_line(&logs[1]),
        "subsequent streams must reuse the same SSH ControlMaster TCP connection"
    );

    // 3. Inherited local DOCKER_* variables are scrubbed even with SendEnv DOCKER_*.
    for log in &logs {
        for var in [
            "DOCKER_HOST=unset",
            "DOCKER_CONTEXT=unset",
            "DOCKER_CONFIG=unset",
            "DOCKER_TLS_VERIFY=unset",
            "DOCKER_CERT_PATH=unset",
        ] {
            assert!(
                log.contains(var),
                "expected {var} in remote env (SendEnv leak check), got:\n{log}"
            );
        }
    }

    // 4. Distinct port creates a distinct control socket; distinct user does
    //    not reuse the established master socket.
    let target2 = format!(
        "ssh+docker://{}@127.0.0.1:{}/dev-box",
        env.user, env.sshd2.port
    );
    let ep2 = Endpoint::SshDocker(endpoint::ssh_docker(&target2, "default").unwrap());
    let p2 = timeout(Client::connect(&ep2, Some(env.ssh_wrap.as_os_str())))
        .await
        .unwrap();
    timeout(p2.close()).await.unwrap();
    let socks_after_2 = control_sockets(&runtime);
    assert_eq!(
        socks_after_2.len(),
        2,
        "distinct ports must produce distinct control sockets: {socks_after_2:?}"
    );

    let other_user = if env.user == "nobody" {
        "nonexistent_hc_user"
    } else {
        "nobody"
    };
    let target_other_user = format!(
        "ssh+docker://{other_user}@127.0.0.1:{}/dev-box",
        env.sshd1.port
    );
    let ep_other_user =
        Endpoint::SshDocker(endpoint::ssh_docker(&target_other_user, "default").unwrap());
    assert!(
        timeout(Client::connect(
            &ep_other_user,
            Some(env.ssh_wrap.as_os_str())
        ))
        .await
        .is_err(),
        "distinct ssh_user must not reuse the existing user's ControlMaster"
    );

    // 5. Explicit SSH SetEnv still reaches the remote host on a fresh connection
    //    (and persists when reusing that master).
    // Stop port 2's master first so SetEnv establishes a fresh master on port 2.
    for sock in &socks_after_2 {
        if !socks_after_1.contains(sock) {
            let _ = Command::new("/usr/bin/ssh")
                .args(["-F"])
                .arg(&env.ssh_cfg)
                .args(["-S"])
                .arg(sock)
                .args(["-O", "exit", "127.0.0.1"])
                .output();
        }
    }
    env.clear_logs();
    let s1 = timeout(Client::connect(&ep2, Some(env.ssh_wrap_setenv.as_os_str())))
        .await
        .unwrap();
    let s2 = timeout(Client::connect(&ep2, Some(env.ssh_wrap_setenv.as_os_str())))
        .await
        .unwrap();
    timeout(s1.close()).await.unwrap();
    timeout(s2.close()).await.unwrap();
    let setenv_logs = env.call_logs("dev-box");
    assert_eq!(setenv_logs.len(), 2);
    for log in &setenv_logs {
        assert!(
            log.contains("DOCKER_CONTEXT=explicit-setenv"),
            "explicit SSH SetEnv should remain under user control:\n{log}"
        );
    }

    // 6. Stderr draining (> 16 KiB flood) and nonzero exit stderr tail.
    let flood_target = format!(
        "ssh+docker://{}@127.0.0.1:{}/flood-box",
        env.user, env.sshd1.port
    );
    let ep_flood = Endpoint::SshDocker(endpoint::ssh_docker(&flood_target, "default").unwrap());
    let flood_client = timeout(Client::connect(&ep_flood, Some(env.ssh_wrap.as_os_str())))
        .await
        .unwrap();
    timeout(flood_client.close()).await.unwrap();

    let fail_target = format!(
        "ssh+docker://{}@127.0.0.1:{}/fail-box",
        env.user, env.sshd1.port
    );
    let ep_fail = Endpoint::SshDocker(endpoint::ssh_docker(&fail_target, "default").unwrap());
    let fail_conn = timeout(transport::connect(&ep_fail, Some(env.ssh_wrap.as_os_str())))
        .await
        .unwrap();
    let fail_err = timeout(fail_conn.close()).await.unwrap_err();
    match fail_err {
        TransportError::Exit {
            stderr_tail,
            status,
            ..
        } => {
            assert_eq!(status.code(), Some(125));
            assert!(
                stderr_tail.contains("No such container: fail-box"),
                "stderr_tail={stderr_tail:?}"
            );
        }
        other => panic!("expected Exit, got {other:?}"),
    }

    // 7. Descendant cleanup on EOF/close.
    let pid_path = env.log_dir.join("descendant.pid");
    let _ = std::fs::remove_file(&pid_path);
    let child_target = format!(
        "ssh+docker://{}@127.0.0.1:{}/child-box",
        env.user, env.sshd1.port
    );
    let ep_child = Endpoint::SshDocker(endpoint::ssh_docker(&child_target, "default").unwrap());
    let child_client = timeout(Client::connect(&ep_child, Some(env.ssh_wrap.as_os_str())))
        .await
        .unwrap();
    let desc_pid: i32 = timeout(async {
        loop {
            if let Ok(text) = std::fs::read_to_string(&pid_path)
                && let Ok(pid) = text.trim().parse::<i32>()
            {
                break pid;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    timeout(child_client.close()).await.unwrap();
    timeout(async {
        while !pid_gone(desc_pid) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;

    // Also verify descendant cleanup when the client is dropped without close().
    let _ = std::fs::remove_file(&pid_path);
    let drop_client = timeout(Client::connect(&ep_child, Some(env.ssh_wrap.as_os_str())))
        .await
        .unwrap();
    let drop_pid: i32 = timeout(async {
        loop {
            if let Ok(text) = std::fs::read_to_string(&pid_path)
                && let Ok(pid) = text.trim().parse::<i32>()
            {
                break pid;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    drop(drop_client);
    timeout(async {
        while !pid_gone(drop_pid) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;

    // 8. Recovery after ControlMaster loss.
    for sock in control_sockets(&runtime) {
        let _ = Command::new("/usr/bin/ssh")
            .args(["-F"])
            .arg(&env.ssh_cfg)
            .args(["-S"])
            .arg(&sock)
            .args(["-O", "exit", "127.0.0.1"])
            .output();
    }
    timeout(async {
        while !control_sockets(&runtime).is_empty() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    let recovered = timeout(Client::connect(&ep1, Some(env.ssh_wrap.as_os_str())))
        .await
        .unwrap();
    assert_eq!(recovered.core().id, "sshd-core-1");
    timeout(recovered.close()).await.unwrap();
    assert_eq!(control_sockets(&runtime).len(), 1);
    drop(env.dir);
}

const ALIAS_INNER_GATE: &str = "HC_TEST_SSHD_SSH_DOCKER_ALIASES_INNER";

/// Opt-in regression test verifying that two `~/.ssh/config` Host aliases
/// resolving to the exact same `(127.0.0.1, port, user)` with different
/// `SetEnv DOCKER_CONTEXT` directives get distinct namespaced `ControlPath`
/// sockets and do not cross-reuse an active `ControlMaster`.
#[test]
#[ignore = "requires local sshd and spawns ephemeral 127.0.0.1 SSH servers"]
fn sshd_ssh_docker_distinct_aliases_isolate_control_master() {
    let runtime = TestDir::new_in(Path::new("/tmp"), "sra");
    let ctrl_dir = runtime.join("hc-tui-ssh");
    for target in [
        "ssh+docker://alias-ctx-a/dev-box",
        "ssh+docker://alias-ctx-b/dev-box",
    ] {
        let sd = endpoint::ssh_docker(target, "default").unwrap();
        assert!(
            sd.argv(Some(&ctrl_dir))
                .iter()
                .any(|a| a == "ControlMaster=auto"),
            "fixture control dir must fit within ControlPath bound for {target}: {}",
            ctrl_dir.display()
        );
    }

    let output = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "sshd_ssh_docker_aliases_inner",
            "--ignored",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(ALIAS_INNER_GATE, "1")
        .env("XDG_RUNTIME_DIR", runtime.path())
        .output()
        .unwrap();

    for sock in control_sockets(runtime.path()) {
        let _ = Command::new("/usr/bin/ssh")
            .args(["-S"])
            .arg(&sock)
            .args(["-O", "exit", "127.0.0.1"])
            .output();
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stdout}{stderr}");
    assert!(
        stdout.contains("1 passed"),
        "inner alias test did not run: {stdout}"
    );
}

#[tokio::test]
#[ignore = "invoked by sshd_ssh_docker_distinct_aliases_isolate_control_master"]
async fn sshd_ssh_docker_aliases_inner() {
    if std::env::var_os(ALIAS_INNER_GATE).is_none() {
        return;
    }

    let runtime = PathBuf::from(std::env::var("XDG_RUNTIME_DIR").unwrap());
    let env = ScratchEnv::new();
    let conn_line = |s: &str| {
        s.lines()
            .find(|l| l.starts_with("SSH_CONNECTION="))
            .unwrap()
            .to_owned()
    };

    let ep_a = Endpoint::SshDocker(
        endpoint::ssh_docker("ssh+docker://alias-ctx-a/dev-box", "default").unwrap(),
    );
    let ep_b = Endpoint::SshDocker(
        endpoint::ssh_docker("ssh+docker://alias-ctx-b/dev-box", "default").unwrap(),
    );

    // 1. Open two streams on alias-ctx-a: establishes and reuses alias-ctx-a's master.
    env.clear_logs();
    let a1 = timeout(Client::connect(
        &ep_a,
        Some(env.ssh_wrap_aliases.as_os_str()),
    ))
    .await
    .unwrap();
    let a2 = timeout(Client::connect(
        &ep_a,
        Some(env.ssh_wrap_aliases.as_os_str()),
    ))
    .await
    .unwrap();
    assert_eq!(a1.core().id, "sshd-core-ctx-a");
    assert_eq!(a2.core().id, "sshd-core-ctx-a");
    timeout(a1.close()).await.unwrap();
    timeout(a2.close()).await.unwrap();

    let socks_a = control_sockets(&runtime);
    assert_eq!(
        socks_a.len(),
        1,
        "expected 1 control socket for alias-ctx-a, got {socks_a:?}"
    );
    let logs_a = env.call_logs("dev-box");
    assert_eq!(logs_a.len(), 2);
    for log in &logs_a {
        assert!(
            log.contains("DOCKER_CONTEXT=ctx-a"),
            "alias-ctx-a must observe DOCKER_CONTEXT=ctx-a:\n{log}"
        );
    }
    let conn_a = conn_line(&logs_a[0]);
    assert_eq!(
        conn_a,
        conn_line(&logs_a[1]),
        "alias-ctx-a subsequent stream must reuse its own master"
    );

    // 2. While alias-ctx-a's ControlMaster stays active, open two streams on alias-ctx-b.
    env.clear_logs();
    let b1 = timeout(Client::connect(
        &ep_b,
        Some(env.ssh_wrap_aliases.as_os_str()),
    ))
    .await
    .unwrap();
    let b2 = timeout(Client::connect(
        &ep_b,
        Some(env.ssh_wrap_aliases.as_os_str()),
    ))
    .await
    .unwrap();
    assert_eq!(b1.core().id, "sshd-core-ctx-b");
    assert_eq!(b2.core().id, "sshd-core-ctx-b");
    timeout(b1.close()).await.unwrap();
    timeout(b2.close()).await.unwrap();

    let socks_ab = control_sockets(&runtime);
    assert_eq!(
        socks_ab.len(),
        2,
        "alias-ctx-b must create a distinct control socket while alias-ctx-a stays active: {socks_ab:?}"
    );
    assert!(
        socks_ab.contains(&socks_a[0]),
        "alias-ctx-a master socket must still be active"
    );
    let logs_b = env.call_logs("dev-box");
    assert_eq!(logs_b.len(), 2);
    for log in &logs_b {
        assert!(
            log.contains("DOCKER_CONTEXT=ctx-b"),
            "alias-ctx-b must observe DOCKER_CONTEXT=ctx-b:\n{log}"
        );
    }
    let conn_b = conn_line(&logs_b[0]);
    assert_eq!(
        conn_b,
        conn_line(&logs_b[1]),
        "alias-ctx-b subsequent stream must reuse its own master"
    );
    assert_ne!(
        conn_a, conn_b,
        "distinct aliases must not share the same SSH ControlMaster TCP connection"
    );

    // 3. Reconnecting alias-ctx-a still reuses its original master with ctx-a.
    env.clear_logs();
    let a3 = timeout(Client::connect(
        &ep_a,
        Some(env.ssh_wrap_aliases.as_os_str()),
    ))
    .await
    .unwrap();
    assert_eq!(a3.core().id, "sshd-core-ctx-a");
    timeout(a3.close()).await.unwrap();
    let logs_a3 = env.call_logs("dev-box");
    assert_eq!(logs_a3.len(), 1);
    assert!(logs_a3[0].contains("DOCKER_CONTEXT=ctx-a"));
    assert_eq!(conn_line(&logs_a3[0]), conn_a);
    assert_eq!(control_sockets(&runtime).len(), 2);

    drop(env.dir);
}

const BOUNDS_INNER_GATE: &str = "HC_TEST_SSHD_SSH_DOCKER_BOUNDS_INNER";
const BOUNDS_MODE_ENV: &str = "HC_TEST_SSHD_SSH_DOCKER_BOUNDS_MODE";

/// Opt-in real-OpenSSH verification of `CONTROL_PATH_MAX` (`MAX_SOCKET_PATH - 17`)
/// exact fit, `+1` overflow fallback, and unsafe `XDG_RUNTIME_DIR` sanitization.
#[test]
#[ignore = "requires local sshd and spawns ephemeral 127.0.0.1 SSH servers"]
fn sshd_ssh_docker_control_path_bounds_and_sanitization() {
    let base = TestDir::new_in(Path::new("/tmp"), "b");
    let base_len = base.path().as_os_str().as_bytes().len();
    // Expanded ssh+docker ControlPath: `<runtime>/hc-tui-ssh/<16-byte-prefix><40-byte-%C>`.
    let target_rt_len = CONTROL_PATH_MAX - "/hc-tui-ssh".len() - 1 - 16 - 40;
    assert!(
        base_len + 2 <= target_rt_len,
        "base dir {base_len} leaves no room for exact boundary test (target {target_rt_len})"
    );

    let exact_rt = base.join("a".repeat(target_rt_len - base_len - 1));
    let over_rt = base.join("b".repeat(target_rt_len - base_len));
    let unsafe_rt = base.join("rt space%C");
    for d in [&exact_rt, &over_rt, &unsafe_rt] {
        std::fs::create_dir_all(d).unwrap();
    }

    let exact_ctrl = exact_rt.join("hc-tui-ssh");
    let over_ctrl = over_rt.join("hc-tui-ssh");
    let unsafe_ctrl = unsafe_rt.join("hc-tui-ssh");
    assert_eq!(
        exact_ctrl.as_os_str().as_bytes().len() + 1 + 16 + 40,
        CONTROL_PATH_MAX
    );
    assert_eq!(
        over_ctrl.as_os_str().as_bytes().len() + 1 + 16 + 40,
        CONTROL_PATH_MAX + 1
    );

    let sd = endpoint::ssh_docker("ssh+docker://alice@127.0.0.1:22/dev-box", "default").unwrap();
    assert!(
        sd.argv(Some(&exact_ctrl))
            .iter()
            .any(|a| a == "ControlMaster=auto"),
        "exact CONTROL_PATH_MAX dir must emit ControlMaster=auto: {}",
        exact_ctrl.display()
    );
    assert!(
        !sd.argv(Some(&over_ctrl))
            .iter()
            .any(|a| a == "ControlMaster=auto"),
        "CONTROL_PATH_MAX + 1 dir must omit ControlMaster=auto: {}",
        over_ctrl.display()
    );
    assert!(
        !sd.argv(Some(&unsafe_ctrl))
            .iter()
            .any(|a| a == "ControlMaster=auto"),
        "unsafe dir must omit ControlMaster=auto: {}",
        unsafe_ctrl.display()
    );

    for (mode, rt) in [
        ("exact", &exact_rt),
        ("over", &over_rt),
        ("unsafe", &unsafe_rt),
    ] {
        let output = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "sshd_ssh_docker_bounds_inner",
                "--ignored",
                "--nocapture",
                "--test-threads=1",
            ])
            .env(BOUNDS_INNER_GATE, "1")
            .env(BOUNDS_MODE_ENV, mode)
            .env("XDG_RUNTIME_DIR", rt)
            .output()
            .unwrap();

        for sock in control_sockets(rt) {
            let _ = Command::new("/usr/bin/ssh")
                .args(["-S"])
                .arg(&sock)
                .args(["-O", "exit", "127.0.0.1"])
                .output();
        }

        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "mode={mode}\n{stdout}{stderr}");
        assert!(
            stdout.contains("1 passed"),
            "inner bounds test ({mode}) did not run: {stdout}"
        );
    }

    assert!(
        !unsafe_rt.join("hc-tui-ssh").exists(),
        "unsafe XDG_RUNTIME_DIR must not have hc-tui-ssh created"
    );
}

#[tokio::test]
#[ignore = "invoked by sshd_ssh_docker_control_path_bounds_and_sanitization"]
async fn sshd_ssh_docker_bounds_inner() {
    if std::env::var_os(BOUNDS_INNER_GATE).is_none() {
        return;
    }

    let mode = std::env::var(BOUNDS_MODE_ENV).unwrap();
    let runtime = PathBuf::from(std::env::var("XDG_RUNTIME_DIR").unwrap());
    let env = ScratchEnv::new();
    let target = format!(
        "ssh+docker://{}@127.0.0.1:{}/dev-box",
        env.user, env.sshd1.port
    );
    let ep = Endpoint::SshDocker(endpoint::ssh_docker(&target, "default").unwrap());
    let conn_line = |s: &str| {
        s.lines()
            .find(|l| l.starts_with("SSH_CONNECTION="))
            .unwrap()
            .to_owned()
    };

    match mode.as_str() {
        "exact" => {
            let c1 = timeout(Client::connect(&ep, Some(env.ssh_wrap.as_os_str())))
                .await
                .unwrap();
            let c2 = timeout(Client::connect(&ep, Some(env.ssh_wrap.as_os_str())))
                .await
                .unwrap();
            assert_eq!(c1.core().id, "sshd-core-1");
            assert_eq!(c2.core().id, "sshd-core-1");
            timeout(c1.close()).await.unwrap();
            timeout(c2.close()).await.unwrap();

            let socks = control_sockets(&runtime);
            assert_eq!(
                socks.len(),
                1,
                "OpenSSH must create a control socket at exact CONTROL_PATH_MAX: {socks:?}"
            );
            let logs = env.call_logs("dev-box");
            assert_eq!(logs.len(), 2);
            assert_eq!(
                conn_line(&logs[0]),
                conn_line(&logs[1]),
                "consecutive streams at exact CONTROL_PATH_MAX must reuse the master"
            );
        }
        "over" => {
            let c1 = timeout(Client::connect(&ep, Some(env.ssh_wrap.as_os_str())))
                .await
                .unwrap();
            let c2 = timeout(Client::connect(&ep, Some(env.ssh_wrap.as_os_str())))
                .await
                .unwrap();
            assert_eq!(c1.core().id, "sshd-core-1");
            assert_eq!(c2.core().id, "sshd-core-1");
            timeout(c1.close()).await.unwrap();
            timeout(c2.close()).await.unwrap();

            let socks = control_sockets(&runtime);
            assert!(
                socks.is_empty(),
                "CONTROL_PATH_MAX + 1 must not create a control socket: {socks:?}"
            );
            let logs = env.call_logs("dev-box");
            assert_eq!(logs.len(), 2);
            assert_ne!(
                conn_line(&logs[0]),
                conn_line(&logs[1]),
                "fallback connections without ControlMaster must use distinct SSH connections"
            );
        }
        "unsafe" => {
            let c1 = timeout(Client::connect(&ep, Some(env.ssh_wrap.as_os_str())))
                .await
                .unwrap();
            assert_eq!(c1.core().id, "sshd-core-1");
            timeout(c1.close()).await.unwrap();

            assert!(
                !runtime.join("hc-tui-ssh").exists(),
                "unsafe XDG_RUNTIME_DIR must not create hc-tui-ssh"
            );
            let logs = env.call_logs("dev-box");
            assert_eq!(logs.len(), 1);
        }
        other => panic!("unexpected bounds test mode: {other}"),
    }

    drop(env.dir);
}
