#[cfg(unix)]
use crate::tmp;
use hc_proto::endpoint::{CoreDrift, CorePinError, ssh_docker};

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
