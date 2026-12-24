//! SSH-tunneled Docker exec endpoint parsing, allowlist validation, argv,
//! CorePin, and real POSIX shell unquoting tests.

#[cfg(unix)]
#[path = "common/tmp.rs"]
mod tmp;

#[cfg(unix)]
use hc_proto::endpoint::{CONTROL_PATH_MAX, MAX_SOCKET_PATH};
use hc_proto::endpoint::{
    CoreDrift, CorePinError, Endpoint, Env, Platform, remote, resolve, ssh_docker,
};
use std::ffi::{OsStr, OsString};
use std::io;
use std::path::{Path, PathBuf};

#[derive(Default)]
struct NoPlatform;

impl Platform for NoPlatform {
    fn run_user_dir(&self) -> Option<PathBuf> {
        None
    }

    fn read_file(&self, _path: &Path) -> io::Result<String> {
        Err(io::Error::from(io::ErrorKind::NotFound))
    }
}

struct PanicPlatform;

impl Platform for PanicPlatform {
    fn run_user_dir(&self) -> Option<PathBuf> {
        panic!("ssh+docker resolution must not consult run_user_dir")
    }

    fn read_file(&self, path: &Path) -> io::Result<String> {
        panic!(
            "ssh+docker resolution must not read local files: {}",
            path.display()
        )
    }
}

fn mk_env(pairs: &[(&str, &str)]) -> Env {
    pairs
        .iter()
        .map(|(k, v)| (OsString::from(k), OsString::from(v)))
        .collect()
}

#[test]
fn resolves_basic_alias_and_default_session() {
    let env = mk_env(&[]);
    let ep = resolve(&env, None, Some("ssh+docker://host-a/dev-box"), &NoPlatform).unwrap();
    let Endpoint::SshDocker(sd) = &ep else {
        panic!("expected ssh+docker endpoint, got {ep:?}");
    };
    assert_eq!(sd.ssh_user, None);
    assert_eq!(sd.ssh_host, "host-a");
    assert_eq!(sd.ssh_port, None);
    assert_eq!(sd.container_user, None);
    assert_eq!(sd.container, "dev-box");
    assert_eq!(sd.session, "default");
    assert_eq!(sd.display_target(), "ssh+docker://host-a/dev-box");
    assert_eq!(sd.exit_target(), "host-a/dev-box");
    assert_eq!(
        sd.line(),
        "docker exec -i dev-box hc connect '--session=default'"
    );
    assert!(ep.is_remote());
    assert_eq!(
        ep.remote_target().as_deref(),
        Some("ssh+docker://host-a/dev-box")
    );
    assert_eq!(ep.diag_transport(), "ssh+docker");
    assert!(ep.core_pin().is_some());
}

#[test]
fn resolves_full_target_ipv4_and_ipv6_canonicalization() {
    let env = mk_env(&[]);

    let full = resolve(
        &env,
        Some(OsStr::new("work")),
        Some("ssh+docker://alice@host-a:2222/1000:1000@dev-box"),
        &NoPlatform,
    )
    .unwrap();
    let Endpoint::SshDocker(sd) = full else {
        panic!("expected ssh+docker");
    };
    assert_eq!(sd.ssh_user.as_deref(), Some("alice"));
    assert_eq!(sd.ssh_host, "host-a");
    assert_eq!(sd.ssh_port, Some(2222));
    assert_eq!(sd.container_user.as_deref(), Some("1000:1000"));
    assert_eq!(sd.container, "dev-box");
    assert_eq!(sd.session, "work");
    assert_eq!(
        sd.display_target(),
        "ssh+docker://alice@host-a:2222/1000:1000@dev-box"
    );
    assert_eq!(sd.exit_target(), "alice@host-a:2222/dev-box");
    assert_eq!(
        sd.line(),
        "docker exec -i -u 1000:1000 dev-box hc connect '--session=work'"
    );

    // Valid IPv4 and numeric alias (without dots) and underscore/dot SSH user.
    let v4 = ssh_docker("ssh+docker://_ops.1-a@127.0.0.1:22/bob@0123abcd", "default").unwrap();
    assert_eq!(v4.ssh_host, "127.0.0.1");
    assert_eq!(v4.ssh_port, Some(22));
    assert_eq!(
        v4.display_target(),
        "ssh+docker://_ops.1-a@127.0.0.1:22/bob@0123abcd"
    );

    let numeric_alias = ssh_docker("ssh+docker://123/dev-box", "default").unwrap();
    assert_eq!(numeric_alias.ssh_host, "123");

    // Equivalent bracketed IPv6 spellings canonicalize identically.
    let v6_long = ssh_docker("ssh+docker://alice@[0:0::1]:2222/dev-box", "default").unwrap();
    let v6_short = ssh_docker("ssh+docker://alice@[::1]:2222/dev-box", "default").unwrap();
    assert_eq!(v6_long, v6_short);
    assert_eq!(v6_long.ssh_host, "::1");
    assert_eq!(
        v6_long.display_target(),
        "ssh+docker://alice@[::1]:2222/dev-box"
    );
    assert_eq!(v6_long.exit_target(), "alice@[::1]:2222/dev-box");

    let v6_plain = ssh_docker("ssh+docker://[2001:0db8::0001]/dev-box", "default").unwrap();
    assert_eq!(v6_plain.ssh_host, "2001:db8::1");
    assert_eq!(
        v6_plain.display_target(),
        "ssh+docker://[2001:db8::1]/dev-box"
    );
}

#[test]
fn session_precedence_and_local_docker_env_isolation() {
    // Invalid local DOCKER_CONTEXT / DOCKER_HOST / config must never be read.
    let env = mk_env(&[
        ("HC_SOCKET", "/tmp/ignored.sock"),
        ("XDG_RUNTIME_DIR", "/tmp/ignored-runtime"),
        ("DOCKER_CONTEXT", "bad context!! ; rm -rf"),
        ("DOCKER_HOST", "ssh://broken-host"),
        ("DOCKER_CONFIG", "/nonexistent/docker-config"),
        ("DOCKER_TLS_VERIFY", "1"),
        ("DOCKER_CERT_PATH", "/nonexistent/certs"),
        ("HC_SESSION", "env-work"),
    ]);

    let Endpoint::SshDocker(from_env) = resolve(
        &env,
        None,
        Some("ssh+docker://host-a/dev-box"),
        &PanicPlatform,
    )
    .unwrap() else {
        panic!("expected ssh+docker");
    };
    assert_eq!(from_env.session, "env-work");

    let Endpoint::SshDocker(from_arg) = resolve(
        &env,
        Some(OsStr::new("cli-work")),
        Some("ssh+docker://host-a/dev-box"),
        &PanicPlatform,
    )
    .unwrap() else {
        panic!("expected ssh+docker");
    };
    assert_eq!(from_arg.session, "cli-work");

    let empty_env = mk_env(&[("HC_SESSION", "   ")]);
    let Endpoint::SshDocker(defaulted) = resolve(
        &empty_env,
        None,
        Some("ssh+docker://host-a/dev-box"),
        &PanicPlatform,
    )
    .unwrap() else {
        panic!("expected ssh+docker");
    };
    assert_eq!(defaulted.session, "default");
}

#[test]
fn argv_formats_control_master_fallback_port_and_unbracketed_ipv6() {
    let sd = ssh_docker("ssh+docker://alice@[0:0::1]:2222/bob@dev-box", "work").unwrap();

    // Without control dir: no ControlMaster/ControlPath/ControlPersist.
    let no_ctrl: Vec<String> = sd
        .argv(None)
        .into_iter()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        no_ctrl,
        [
            "-T",
            "-o",
            "BatchMode=yes",
            "-o",
            "ConnectTimeout=10",
            "-o",
            "ServerAliveInterval=15",
            "-o",
            "ServerAliveCountMax=4",
            "-p",
            "2222",
            "alice@::1",
            "docker exec -i -u bob dev-box hc connect '--session=work'",
        ]
    );

    // Overlong control dir falls back cleanly without control options.
    let long_dir = PathBuf::from(format!("/{}", "a".repeat(80)));
    assert_eq!(sd.argv(Some(&long_dir)), sd.argv(None));

    // Usable short control dir on Unix includes ControlMaster options.
    #[cfg(unix)]
    {
        let ctrl_dir = Path::new("/tmp/hc-ctrl");
        let with_ctrl: Vec<String> = sd
            .argv(Some(ctrl_dir))
            .into_iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            with_ctrl,
            [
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
                "ControlPath=/tmp/hc-ctrl/sdxh22kbmhxknvo-%C",
                "-o",
                "ControlPersist=600",
                "-p",
                "2222",
                "alice@::1",
                "docker exec -i -u bob dev-box hc connect '--session=work'",
            ]
        );
    }

    // Without port or ssh_user, -p is omitted and IPv6 destination has no brackets.
    let plain_v6 = ssh_docker("ssh+docker://[::1]/dev-box", "default").unwrap();
    let argv: Vec<String> = plain_v6
        .argv(None)
        .into_iter()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    assert!(!argv.contains(&"-p".to_string()));
    assert_eq!(argv[argv.len() - 2], "::1");
}

#[cfg(unix)]
#[test]
fn control_path_namespaces_by_canonical_authority_and_accounts_for_prefix_length() {
    let extract_cp = |argv: Vec<OsString>| -> Option<String> {
        argv.into_iter()
            .map(|a| a.to_string_lossy().into_owned())
            .find(|a| a.starts_with("ControlPath="))
    };

    let ctrl_dir = Path::new("/tmp/hc");

    // Known-answer vectors (short and long authorities) and FNV-32 collision pair.
    let host_a = ssh_docker("ssh+docker://host-a/dev-box", "default").unwrap();
    assert_eq!(
        extract_cp(host_a.argv(Some(ctrl_dir))).as_deref(),
        Some("ControlPath=/tmp/hc/sdb4bvurjvrfxdk-%C")
    );
    let long_auth = ssh_docker(
        "ssh+docker://very-long-ssh-user.name_01@very-long-ssh-host-alias-0123456789.example.internal:65535/dev-box",
        "default",
    )
    .unwrap();
    assert_eq!(
        extract_cp(long_auth.argv(Some(ctrl_dir))).as_deref(),
        Some("ControlPath=/tmp/hc/sdjby7jxc2gt7zs-%C")
    );
    let alias_a = ssh_docker("ssh+docker://alias-93151/dev-box", "default").unwrap();
    let alias_b = ssh_docker("ssh+docker://alias-94659/dev-box", "default").unwrap();
    let cp_alias_a = extract_cp(alias_a.argv(Some(ctrl_dir))).unwrap();
    let cp_alias_b = extract_cp(alias_b.argv(Some(ctrl_dir))).unwrap();
    assert_eq!(cp_alias_a, "ControlPath=/tmp/hc/sdjkijpqnfynlhi-%C");
    assert_eq!(cp_alias_b, "ControlPath=/tmp/hc/sd2koie6m56tsoo-%C");
    assert_ne!(cp_alias_a, cp_alias_b);

    // Distinct aliases, users, and ports get distinct ControlPath tags.
    let other_alias = ssh_docker("ssh+docker://host-b/dev-box", "default").unwrap();
    let with_user = ssh_docker("ssh+docker://alice@host-a/dev-box", "default").unwrap();
    let with_port = ssh_docker("ssh+docker://host-a:2222/dev-box", "default").unwrap();
    let cp_host_a = extract_cp(host_a.argv(Some(ctrl_dir))).unwrap();
    assert_ne!(
        cp_host_a,
        extract_cp(other_alias.argv(Some(ctrl_dir))).unwrap()
    );
    assert_ne!(
        cp_host_a,
        extract_cp(with_user.argv(Some(ctrl_dir))).unwrap()
    );
    assert_ne!(
        cp_host_a,
        extract_cp(with_port.argv(Some(ctrl_dir))).unwrap()
    );

    // Different containers, container users, and sessions on the same authority share one tag.
    let other_container = ssh_docker("ssh+docker://host-a/bob@other-box", "work").unwrap();
    assert_eq!(
        cp_host_a,
        extract_cp(other_container.argv(Some(ctrl_dir))).unwrap()
    );

    // Equivalent IPv6 spellings share the same canonical authority tag.
    let v6_long = ssh_docker("ssh+docker://alice@[0:0::1]:2222/box-a", "default").unwrap();
    let v6_short = ssh_docker("ssh+docker://alice@[::1]:2222/box-b", "work").unwrap();
    assert_eq!(
        extract_cp(v6_long.argv(Some(ctrl_dir))),
        extract_cp(v6_short.argv(Some(ctrl_dir)))
    );

    // Plain SSH Remote keeps ControlPath=<dir>/%C, strictly distinct from ssh+docker.
    let plain = remote("host-a", "default").unwrap();
    let cp_plain = extract_cp(plain.argv(Some(ctrl_dir))).unwrap();
    assert_eq!(cp_plain, "ControlPath=/tmp/hc/%C");
    assert_ne!(cp_plain, cp_host_a);

    // Exact length-bound check accounting for the 16-byte `sd<13-base32>-` prefix
    // and OpenSSH's 17-byte temporary mux bind suffix:
    // dir.len() + 1 ('/') + 16 (prefix) + 40 (%C) <= CONTROL_PATH_MAX (MAX_SOCKET_PATH - 17).
    use std::os::unix::ffi::OsStrExt;
    assert_eq!(CONTROL_PATH_MAX, MAX_SOCKET_PATH - 17);
    let max_sd_dir = CONTROL_PATH_MAX - 1 - 16 - 40;
    let exact_fit = PathBuf::from(format!("/{}", "a".repeat(max_sd_dir - 1)));
    assert_eq!(exact_fit.as_os_str().as_bytes().len(), max_sd_dir);
    assert!(extract_cp(host_a.argv(Some(&exact_fit))).is_some());

    let one_too_long = PathBuf::from(format!("/{}", "a".repeat(max_sd_dir)));
    assert_eq!(one_too_long.as_os_str().as_bytes().len(), max_sd_dir + 1);
    assert!(extract_cp(host_a.argv(Some(&one_too_long))).is_none());
    // Plain SSH without the 16-byte prefix still fits at max_sd_dir + 1.
    assert!(extract_cp(plain.argv(Some(&one_too_long))).is_some());

    // Unsafe or non-absolute control directories omit all hc-tui control options.
    let no_control = |argv: Vec<OsString>| {
        assert!(
            argv.iter()
                .all(|a| !a.to_string_lossy().starts_with("Control")),
            "{argv:?}"
        );
    };
    for bad in [
        "",
        "rel/dir",
        "./rel",
        "~/hc-ctrl",
        "/tmp/my dir",
        "/tmp/my\tdir",
        "/tmp/my\ndir",
        "/tmp/my\u{00A0}dir",
        "/tmp/a'b",
        "/tmp/a\"b",
        "/tmp/rt%C",
        "/tmp/100%",
        "/tmp/${HOME}",
        "/tmp/$foo",
        "/tmp/ctrl\x07dir",
        "/tmp/ctrl\x7fdir",
    ] {
        no_control(host_a.argv(Some(Path::new(bad))));
    }
    let non_utf8 = Path::new(OsStr::from_bytes(b"/tmp/bad\xffdir"));
    no_control(host_a.argv(Some(non_utf8)));
}

#[test]
fn rejects_malformed_and_hostile_targets_with_usage_error() {
    let env = mk_env(&[]);
    let bad_targets = [
        // Missing / or extra / or empty segments
        "ssh+docker://",
        "ssh+docker://host-a",
        "ssh+docker://host-a/",
        "ssh+docker:///dev-box",
        "ssh+docker://host-a/a/b",
        "ssh+docker://host-a/dev-box/",
        // Bad SSH user
        "ssh+docker://@host-a/dev-box",
        "ssh+docker://-alice@host-a/dev-box",
        "ssh+docker://.alice@host-a/dev-box",
        "ssh+docker://a@b@host-a/dev-box",
        "ssh+docker://al;ice@host-a/dev-box",
        "ssh+docker://al%h@host-a/dev-box",
        "ssh+docker://al$x@host-a/dev-box",
        // Bad SSH host / punctuation / options / percent / query / fragment
        "ssh+docker://-oProxyCommand=x/dev-box",
        "ssh+docker://-host/dev-box",
        "ssh+docker://.host/dev-box",
        "ssh+docker://_host/dev-box",
        "ssh+docker://host;id/dev-box",
        "ssh+docker://host%h/dev-box",
        "ssh+docker://host%20a/dev-box",
        "ssh+docker://host$x/dev-box",
        "ssh+docker://host*/dev-box",
        "ssh+docker://host?user=bob/dev-box",
        "ssh+docker://host#frag/dev-box",
        "ssh+docker://host a/dev-box",
        "ssh+docker://host\ta/dev-box",
        "ssh+docker://host\na/dev-box",
        "ssh+docker://host\x00a/dev-box",
        // Malformed dotted-numeric IPv4
        "ssh+docker://999.1.1.1/dev-box",
        "ssh+docker://1.2.3.4.5/dev-box",
        "ssh+docker://1..2/dev-box",
        "ssh+docker://1.2.3/dev-box",
        "ssh+docker://01.2.3.4/dev-box",
        "ssh+docker://1.2.3.4./dev-box",
        // Unmatched/stray brackets, unbracketed IPv6, scoped IPv6
        "ssh+docker://[::1/dev-box",
        "ssh+docker://::1]/dev-box",
        "ssh+docker://::1/dev-box",
        "ssh+docker://fe80::1/dev-box",
        "ssh+docker://[fe80::1%eth0]/dev-box",
        "ssh+docker://[fe80::1%25eth0]/dev-box",
        "ssh+docker://[]/dev-box",
        "ssh+docker://[host-a]/dev-box",
        "ssh+docker://[::1]extra/dev-box",
        "ssh+docker://ho[st]/dev-box",
        "ssh+docker://[[::1]]/dev-box",
        // Bad ports
        "ssh+docker://host-a:/dev-box",
        "ssh+docker://host-a:0/dev-box",
        "ssh+docker://host-a:022/dev-box",
        "ssh+docker://host-a:65536/dev-box",
        "ssh+docker://host-a:99999/dev-box",
        "ssh+docker://host-a:-22/dev-box",
        "ssh+docker://host-a:+22/dev-box",
        "ssh+docker://host-a:ssh/dev-box",
        "ssh+docker://host-a:22:22/dev-box",
        "ssh+docker://[::1]:0/dev-box",
        "ssh+docker://[::1]:022/dev-box",
        "ssh+docker://[::1]:65536/dev-box",
        // Bad Docker part
        "ssh+docker://host-a/@dev-box",
        "ssh+docker://host-a/bob@",
        "ssh+docker://host-a/-dev-box",
        "ssh+docker://host-a/_dev-box",
        "ssh+docker://host-a/.dev-box",
        "ssh+docker://host-a/dev:box",
        "ssh+docker://host-a/dev%20box",
        "ssh+docker://host-a/dev;id",
        "ssh+docker://host-a/dev$x",
        "ssh+docker://host-a/dev*",
        "ssh+docker://host-a/-u@dev-box",
        "ssh+docker://host-a/1000:@dev-box",
        "ssh+docker://host-a/:1000@dev-box",
        "ssh+docker://host-a/1:2:3@dev-box",
        "ssh+docker://host-a/a@b@dev-box",
        "ssh+docker://host-a/dev-box?x=1",
        "ssh+docker://host-a/dev-box#x",
    ];

    for bad in bad_targets {
        let err = resolve(&env, None, Some(bad), &NoPlatform).unwrap_err();
        assert_eq!(err.kind(), Some("usage"), "{bad:?} -> {err}");
        assert!(
            err.hint()
                .unwrap_or_default()
                .contains("ssh+docker://[ssh_user@]ssh_host[:port]/[container_user@]<container>"),
            "{bad:?} hint missing expected syntax: {:?}",
            err.hint()
        );
    }

    // Wrong scheme passed directly to ssh_docker()
    assert_eq!(
        ssh_docker("docker://dev-box", "default")
            .unwrap_err()
            .kind(),
        Some("usage")
    );
}

#[test]
fn core_pin_verifies_latches_drift_and_is_ignored_by_partial_eq() {
    let a = ssh_docker("ssh+docker://host-a/dev-box", "default").unwrap();
    let b = ssh_docker("ssh+docker://host-a/dev-box", "default").unwrap();
    let a_clone = a.clone();

    // Empty / whitespace core.id is rejected without pinning or drifting.
    assert_eq!(a.core_pin().verify(""), Err(CorePinError::EmptyId));
    assert_eq!(a.core_pin().verify("   \t\n "), Err(CorePinError::EmptyId));
    assert_eq!(a.core_pin().pinned(), None);
    assert_eq!(a.core_pin().drifted(), None);

    // First valid non-empty ID pins atomically.
    let rx = a_clone.core_pin().subscribe_drift();
    assert_eq!(a.core_pin().check_drifted(), Ok(()));
    assert_eq!(a.core_pin().verify("core-1"), Ok(()));
    assert_eq!(a_clone.core_pin().pinned().as_deref(), Some("core-1"));
    assert_eq!(a_clone.core_pin().verify("core-1"), Ok(()));
    assert_eq!(a_clone.core_pin().check_drifted(), Ok(()));
    assert!(rx.borrow().is_none());

    // PartialEq ignores pin state.
    assert_eq!(a, b);

    // Differing core.id latches the first CoreDrift and notifies subscribers.
    let first_mismatch = CorePinError::Mismatch {
        expected: "core-1".into(),
        actual: "core-2".into(),
    };
    assert_eq!(
        a_clone.core_pin().verify("core-2"),
        Err(first_mismatch.clone())
    );
    let expected_drift = CoreDrift {
        expected: "core-1".into(),
        actual: "core-2".into(),
    };
    assert_eq!(a.core_pin().drifted(), Some(expected_drift.clone()));
    assert_eq!(*rx.borrow(), Some(expected_drift.clone()));
    assert_eq!(a.core_pin().check_drifted(), Err(first_mismatch.clone()));

    // Once latched, the original pinned ID, a third ID, and empty IDs all fail
    // closed with the first latched drift.
    assert_eq!(a.core_pin().verify("core-1"), Err(first_mismatch.clone()));
    assert_eq!(a.core_pin().verify("core-3"), Err(first_mismatch.clone()));
    assert_eq!(a.core_pin().verify(""), Err(first_mismatch));
    assert_eq!(a.core_pin().drifted(), Some(expected_drift));
    assert_eq!(a, b);
}

#[test]
fn core_pin_concurrent_verify_race_and_lock_order_safety() {
    use std::sync::{Arc, Barrier, mpsc};
    use std::time::{Duration, Instant};

    // 1. Concurrent verify("core-A") vs verify("core-B") on a pinned endpoint
    //    linearizes cleanly: B always latches drift, A either precedes the latch
    //    (Ok) or follows it (Err with the latched drift), and afterwards every
    //    subsequent verify("core-A") fails closed.
    for _ in 0..32 {
        let sd = ssh_docker("ssh+docker://host-a/dev-box", "default").unwrap();
        let pin = sd.core_pin().clone();
        assert_eq!(pin.verify("core-A"), Ok(()));

        let barrier = Arc::new(Barrier::new(2));
        let p1 = pin.clone();
        let b1 = barrier.clone();
        let t1 = std::thread::spawn(move || {
            b1.wait();
            p1.verify("core-A")
        });
        let p2 = pin.clone();
        let b2 = barrier;
        let t2 = std::thread::spawn(move || {
            b2.wait();
            p2.verify("core-B")
        });

        let r1 = t1.join().unwrap();
        let r2 = t2.join().unwrap();
        let expected_err = CorePinError::Mismatch {
            expected: "core-A".into(),
            actual: "core-B".into(),
        };
        assert_eq!(r2, Err(expected_err.clone()));
        assert!(
            r1 == Ok(()) || r1 == Err(expected_err.clone()),
            "unexpected r1={r1:?}"
        );
        assert_eq!(pin.verify("core-A"), Err(expected_err));
    }

    // 2. Two-thread lock-order regression: thread 1 holds watch::Ref from
    //    rx.borrow() while thread 2 triggers the first-latching verify("core-B")
    //    and blocks in drift_tx.send_replace(). Because CorePin drops its mutex
    //    before send_replace(), thread 1 can call drifted(), check_drifted(),
    //    and already-latched verify("core-A") without deadlocking.
    let sd = ssh_docker("ssh+docker://host-a/dev-box", "default").unwrap();
    let pin = sd.core_pin().clone();
    assert_eq!(pin.verify("core-A"), Ok(()));
    let rx = pin.subscribe_drift();

    let (ready_tx, ready_rx) = mpsc::channel();
    let (done_tx, done_rx) = mpsc::channel();
    let pin2 = pin.clone();
    let t2 = std::thread::spawn(move || {
        ready_rx.recv().unwrap();
        let res = pin2.verify("core-B");
        let _ = done_tx.send(res);
    });

    let guard = rx.borrow();
    ready_tx.send(()).unwrap();

    // Wait up to 2s for thread 2 to latch state.drifted and release CorePin's
    // mutex before blocking on watch::Sender::send_replace().
    let deadline = Instant::now() + Duration::from_secs(2);
    let expected_drift = CoreDrift {
        expected: "core-A".into(),
        actual: "core-B".into(),
    };
    while pin.drifted().is_none() {
        assert!(
            Instant::now() < deadline,
            "timed out waiting for thread 2 to latch CoreDrift (possible lock-order deadlock)"
        );
        std::thread::yield_now();
    }

    let expected_err = CorePinError::Mismatch {
        expected: "core-A".into(),
        actual: "core-B".into(),
    };
    assert_eq!(pin.drifted(), Some(expected_drift.clone()));
    assert_eq!(pin.check_drifted(), Err(expected_err.clone()));
    assert_eq!(pin.verify("core-A"), Err(expected_err.clone()));

    // Dropping the watch read guard lets thread 2 complete send_replace().
    drop(guard);
    let t2_res = done_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("thread 2 must finish send_replace promptly after watch::Ref drops");
    assert_eq!(t2_res, Err(expected_err));
    t2.join().unwrap();
    assert_eq!(rx.borrow().clone(), Some(expected_drift));
}

#[cfg(unix)]
#[test]
fn line_unquotes_intact_under_real_posix_shells() {
    use std::os::unix::fs::PermissionsExt;
    use std::process::Command;

    let tmp = tmp::TestDir::new("hct-sd-sh");

    // Stub `docker` that prints each argument on its own NUL-terminated record
    // and never runs any subcommand.
    let stub = tmp.join("docker");
    std::fs::write(
        &stub,
        "#!/bin/sh\nfor a in \"$@\"; do printf '%s\\0' \"$a\"; done\n",
    )
    .unwrap();
    let mut perms = std::fs::metadata(&stub).unwrap().permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(&stub, perms).unwrap();

    let marker = tmp.join("pwned");
    let shells: Vec<&str> = ["/bin/sh", "bash"]
        .into_iter()
        .filter(|sh| Command::new(sh).arg("-c").arg("true").status().is_ok())
        .collect();
    assert!(shells.contains(&"/bin/sh"), "/bin/sh must be available");

    let sessions = [
        "default",
        "my work",
        "o'clock",
        "a$(touch pwned)",
        "a;touch pwned",
        "-work",
        "--help",
        "quote'and$var;end",
    ];

    let path_env = format!(
        "{}:{}",
        tmp.path().display(),
        std::env::var("PATH").unwrap_or_default()
    );

    for sh in shells {
        for session in sessions {
            let sd = ssh_docker("ssh+docker://alice@host-a/bob@dev-box", session).unwrap();
            let output = Command::new(sh)
                .arg("-c")
                .arg(sd.line())
                .current_dir(tmp.path())
                .env("PATH", &path_env)
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{sh} failed for session {session:?}: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            assert!(
                !marker.exists(),
                "{sh} executed injected command for session {session:?}"
            );
            let got: Vec<String> = output
                .stdout
                .split(|&b| b == 0)
                .filter(|s| !s.is_empty())
                .map(|s| String::from_utf8(s.to_vec()).unwrap())
                .collect();
            assert_eq!(
                got,
                vec![
                    "exec",
                    "-i",
                    "-u",
                    "bob",
                    "dev-box",
                    "hc",
                    "connect",
                    &format!("--session={session}"),
                ],
                "shell={sh} session={session:?}"
            );
        }
    }
}
