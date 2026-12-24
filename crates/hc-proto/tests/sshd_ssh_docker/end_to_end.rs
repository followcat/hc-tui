use crate::env::{ScratchEnv, conn_line, control_sockets, pid_gone, stop_control_sockets, timeout};
use crate::tmp::TestDir;
use hc_proto::client::Client;
use hc_proto::endpoint::{self, Endpoint};
use hc_proto::transport::{self, Error as TransportError};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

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
            "end_to_end::sshd_ssh_docker_inner",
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
    stop_control_sockets(runtime.path());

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

    // 7. Descendant cleanup on EOF/close and on drop without close().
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
