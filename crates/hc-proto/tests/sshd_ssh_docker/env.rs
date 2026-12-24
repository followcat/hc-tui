use crate::tmp::TestDir;
use serde_json::json;
use std::io;
use std::net::TcpListener;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

pub(crate) const DEADLINE: Duration = Duration::from_secs(20);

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

pub(crate) struct ScratchSshd {
    pub(crate) port: u16,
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

pub(crate) struct ScratchEnv {
    pub(crate) dir: TestDir,
    pub(crate) user: String,
    pub(crate) sshd1: ScratchSshd,
    pub(crate) sshd2: ScratchSshd,
    pub(crate) ssh_wrap: PathBuf,
    pub(crate) ssh_wrap_setenv: PathBuf,
    pub(crate) ssh_wrap_aliases: PathBuf,
    pub(crate) ssh_cfg: PathBuf,
    pub(crate) log_dir: PathBuf,
}

impl ScratchEnv {
    pub(crate) fn new() -> Self {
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

    pub(crate) fn clear_logs(&self) {
        if let Ok(entries) = std::fs::read_dir(&self.log_dir) {
            for e in entries.flatten() {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }

    pub(crate) fn call_logs(&self, container: &str) -> Vec<String> {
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

pub(crate) fn control_sockets(runtime: &Path) -> Vec<PathBuf> {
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

pub(crate) fn stop_control_sockets(runtime: &Path) {
    for sock in control_sockets(runtime) {
        let _ = Command::new("/usr/bin/ssh")
            .args(["-S"])
            .arg(&sock)
            .args(["-O", "exit", "127.0.0.1"])
            .output();
    }
}

pub(crate) fn conn_line(s: &str) -> String {
    s.lines()
        .find(|l| l.starts_with("SSH_CONNECTION="))
        .unwrap()
        .to_owned()
}

pub(crate) fn pid_gone(pid: i32) -> bool {
    let rc = unsafe { libc::kill(pid, 0) };
    rc == -1 && io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
}

pub(crate) async fn timeout<F: std::future::Future>(f: F) -> F::Output {
    tokio::time::timeout(DEADLINE, f)
        .await
        .expect("sshd integration test deadline exceeded")
}
