use crate::fixtures::{
    ARGV_CTRL_GATE, ARGV_FALLBACK_GATE, ENV_GATE, connect_fake, read_argv, run_reexec,
    run_reexec_os, timeout,
};
use crate::tmp::TestDir;
use hc_proto::endpoint;
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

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
        "argv_and_env::ssh_docker_argv_ctrl_inner",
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
        "argv_and_env::ssh_docker_argv_fallback_inner",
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
        "argv_and_env::ssh_docker_argv_fallback_inner",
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
            "argv_and_env::ssh_docker_argv_fallback_inner",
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
        "argv_and_env::ssh_docker_argv_fallback_inner",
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
        "argv_and_env::ssh_docker_argv_fallback_inner",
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

#[test]
fn ssh_docker_scrubs_askpass_and_five_local_docker_vars() {
    let runtime = TestDir::new_short_in(Path::new("/tmp"), "r");
    run_reexec(
        "argv_and_env::ssh_docker_env_inner",
        ENV_GATE,
        &[
            ("XDG_RUNTIME_DIR", runtime.path().to_str().unwrap()),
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
