use crate::env::{ScratchEnv, conn_line, control_sockets, stop_control_sockets, timeout};
use crate::tmp::TestDir;
use hc_proto::client::Client;
use hc_proto::endpoint::{self, CONTROL_PATH_MAX, Endpoint};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::Command;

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
            "aliases_and_bounds::sshd_ssh_docker_aliases_inner",
            "--ignored",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(ALIAS_INNER_GATE, "1")
        .env("XDG_RUNTIME_DIR", runtime.path())
        .output()
        .unwrap();

    stop_control_sockets(runtime.path());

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
                "aliases_and_bounds::sshd_ssh_docker_bounds_inner",
                "--ignored",
                "--nocapture",
                "--test-threads=1",
            ])
            .env(BOUNDS_INNER_GATE, "1")
            .env(BOUNDS_MODE_ENV, mode)
            .env("XDG_RUNTIME_DIR", rt)
            .output()
            .unwrap();

        stop_control_sockets(rt);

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
