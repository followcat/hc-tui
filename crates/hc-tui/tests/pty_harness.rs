//! Regression tests for shared PTY harness I/O, draining, FD_CLOEXEC,
//! bounded exit waits, and Drop cleanup (Unix: Linux and macOS).

#![cfg(unix)]

#[path = "common/pty_io.rs"]
mod pty_io;
mod support;

use pty_io::PtyIo;

use std::collections::BTreeSet;
use std::io;
use std::process::{Child, Command, ExitStatus};
use std::time::{Duration, Instant};

struct ManagedPty {
    io: PtyIo,
    child: Child,
    reap_timeout: Duration,
}

impl Drop for ManagedPty {
    fn drop(&mut self) {
        self.io
            .kill_drain_and_reap(&mut self.child, self.reap_timeout);
    }
}

fn spawn_sh(script: &str, reap_timeout: Duration) -> ManagedPty {
    let mut cmd = Command::new("/bin/sh");
    cmd.args(["-c", script])
        .env_clear()
        .env("PATH", support::system_path())
        .env("LC_ALL", "C");
    let (io, child) = PtyIo::spawn(120, 34, &mut cmd).expect("spawn sh in pty");
    ManagedPty {
        io,
        child,
        reap_timeout,
    }
}

fn wait_output_contains(pty: &PtyIo, buf: &mut Vec<u8>, needle: &[u8], timeout: Duration) {
    let deadline = Instant::now() + timeout;
    loop {
        pty.drain_with(|chunk| buf.extend_from_slice(chunk));
        if buf.windows(needle.len()).any(|w| w == needle) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for {:?}; saw {} bytes:\n{}",
            String::from_utf8_lossy(needle),
            buf.len(),
            String::from_utf8_lossy(buf)
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn wait_exit_draining(
    pty: &mut ManagedPty,
    timeout: Duration,
    mut on_bytes: impl FnMut(&[u8]),
) -> io::Result<ExitStatus> {
    let deadline = Instant::now() + timeout;
    loop {
        let mut progressed = false;
        let result = pty.io.poll_exit_draining(&mut pty.child, &mut |chunk| {
            progressed = true;
            on_bytes(chunk);
        })?;
        if let Some(status) = result {
            return Ok(status);
        }
        let now = Instant::now();
        if now >= deadline {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "child did not exit before deadline",
            ));
        }
        if !progressed {
            std::thread::sleep(
                Duration::from_millis(5).min(deadline.saturating_duration_since(now)),
            );
        }
    }
}

fn inherited_tty_fds() -> BTreeSet<u32> {
    let out = Command::new("/bin/sh")
        .args([
            "-c",
            "i=3; while [ \"$i\" -lt 64 ]; do if [ -t \"$i\" ]; then echo \"$i\"; fi; i=$((i + 1)); done",
        ])
        .env_clear()
        .env("PATH", support::system_path())
        .output()
        .expect("probe inherited tty fds");
    assert!(out.status.success(), "tty probe exited with {}", out.status);
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|line| line.trim().parse::<u32>().ok())
        .collect()
}

#[test]
fn exit_drains_large_burst_and_checks_modes() {
    // Emit >256 KiB (exceeding Darwin ~1-2 KiB and Linux PTY buffers) before
    // exiting cleanly so poll_exit_draining must drain master output.
    let line = "A".repeat(511);
    let script = format!(
        "i=0; while [ \"$i\" -lt 512 ]; do printf '{line}\\n'; i=$((i + 1)); done; \
         printf 'BURST_DONE\\n'"
    );
    let mut pty = spawn_sh(&script, Duration::from_secs(10));
    let mut out = Vec::new();
    let status = wait_exit_draining(&mut pty, Duration::from_secs(10), |chunk| {
        out.extend_from_slice(chunk)
    })
    .expect("poll_exit_draining must drain large burst and exit within deadline");
    assert!(status.success(), "child exited with {status}");
    assert!(
        out.len() >= 256 * 1024,
        "expected >=256 KiB drained output, got {} bytes",
        out.len()
    );
    assert!(
        out.windows(b"BURST_DONE".len()).any(|w| w == b"BURST_DONE"),
        "missing trailing BURST_DONE marker after {} bytes",
        out.len()
    );
    pty.io.assert_modes_restored();
}

#[test]
fn assert_modes_restored_panics_while_live_child_holds_modified_modes() {
    let pty = spawn_sh(
        "stty -echo; printf 'RAW\\n'; exec sleep 10",
        Duration::from_secs(5),
    );
    let mut out = Vec::new();
    wait_output_contains(&pty.io, &mut out, b"RAW", Duration::from_secs(10));

    let panic = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        pty.io.assert_modes_restored();
    }))
    .expect_err("assert_modes_restored must fail while child holds modified modes");
    let msg = panic
        .downcast_ref::<String>()
        .map(String::as_str)
        .or_else(|| panic.downcast_ref::<&'static str>().copied())
        .unwrap_or("");
    assert!(
        msg.contains("terminal modes were not restored on detach"),
        "expected mode mismatch message, got: {msg:?}"
    );

    let drop_start = Instant::now();
    drop(pty);
    assert!(
        drop_start.elapsed() < Duration::from_secs(5),
        "Drop took too long: {:?}",
        drop_start.elapsed()
    );
}

#[test]
fn spawn_marks_pty_fds_cloexec() {
    let baseline = inherited_tty_fds();
    let pty = spawn_sh("exec sleep 10", Duration::from_secs(5));
    let during1 = inherited_tty_fds();
    let during2 = inherited_tty_fds();
    drop(pty);
    let persistent: BTreeSet<u32> = during1.intersection(&during2).copied().collect();
    let extra: Vec<u32> = persistent.difference(&baseline).copied().collect();
    assert!(
        extra.is_empty(),
        "child spawned while PTY is active inherited leaked tty fds: {extra:?}"
    );
}

#[test]
fn drop_kills_drains_and_reaps_blocked_child() {
    // Spawn a pure shell-builtin writer flooding PTY output without exiting;
    // Drop must close slave, SIGKILL, drain master, and reap within bound.
    let pty = spawn_sh(
        "while printf 'FLOOD_AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA\\n'; do :; done",
        Duration::from_secs(5),
    );
    let mut seen = Vec::new();
    wait_output_contains(&pty.io, &mut seen, b"FLOOD_", Duration::from_secs(10));
    let pid = pty.child.id() as libc::pid_t;

    let drop_start = Instant::now();
    drop(pty);
    assert!(
        drop_start.elapsed() < Duration::from_secs(5),
        "Drop took too long: {:?}",
        drop_start.elapsed()
    );

    let rc = unsafe { libc::kill(pid, 0) };
    let err = std::io::Error::last_os_error();
    assert_eq!(
        rc, -1,
        "child process {pid} survived Drop (kill(0) succeeded)"
    );
    assert_eq!(
        err.raw_os_error(),
        Some(libc::ESRCH),
        "expected ESRCH after reap, got {err}"
    );
}

fn count_lines_script(pre_read_burst_lines: usize) -> String {
    format!(
        "stty -icanon -echo; \
         printf 'READY\\n'; \
         i=0; while [ \"$i\" -lt {pre_read_burst_lines} ]; do \
           printf 'OUT_AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA\\n'; \
           i=$((i + 1)); \
         done; \
         count=0; \
         while IFS= read -r line; do \
           [ \"$line\" = \"__INPUT_END__\" ] && break; \
           count=$((count + 1)); \
         done; \
         printf 'RECV_LINES=%d\\n' \"$count\""
    )
}

fn tagged_lines(prefix: char, start: usize, end: usize) -> Vec<u8> {
    let pad = prefix.to_string().repeat(58);
    let mut bytes = Vec::with_capacity((end - start) * 63);
    for i in start..end {
        bytes.extend_from_slice(format!("{prefix}{i:03}_{pad}\n").as_bytes());
    }
    bytes
}

fn stop_and_wait(pid: libc::pid_t) {
    let rc = unsafe { libc::kill(pid, libc::SIGSTOP) };
    assert_eq!(rc, 0, "SIGSTOP failed: {}", io::Error::last_os_error());
    let mut status: libc::c_int = 0;
    loop {
        let waited = unsafe { libc::waitpid(pid, &mut status, libc::WUNTRACED) };
        if waited == pid {
            assert!(
                libc::WIFSTOPPED(status),
                "expected child {pid} to enter stopped state, got status {status:#x}"
            );
            return;
        }
        let err = io::Error::last_os_error();
        assert_eq!(
            err.kind(),
            io::ErrorKind::Interrupted,
            "waitpid(WUNTRACED) failed: {err}"
        );
    }
}

#[test]
fn bidirectional_queue_pressure_drains_without_deadlock_or_loss() {
    // Disable canonical input buffering and echo in child, signal READY, blast
    // 128 KiB stdout BEFORE reading stdin (filling PTY output queue), then
    // count all lines read from stdin until __INPUT_END__.
    let script = count_lines_script(2048);
    let mut pty = spawn_sh(&script, Duration::from_secs(5));

    let mut out = Vec::new();
    wait_output_contains(&pty.io, &mut out, b"READY", Duration::from_secs(10));

    // Send 512 lines (~32 KiB) exceeding typical 4 KiB / 1 KiB input queues:
    // first half via flush_nonblocking (pump reply path), second half + marker
    // via write_all_draining (type_keys path) while child blocks on stdout.
    let replies = tagged_lines('R', 0, 256);
    let mut keys = tagged_lines('K', 256, 512);
    keys.extend_from_slice(b"__INPUT_END__\n");

    pty.io
        .flush_nonblocking(&replies)
        .expect("flush_nonblocking should buffer/flush without failing");
    pty.io
        .write_all_draining(&keys, Duration::from_secs(10))
        .expect("write_all_draining must interleave draining to avoid deadlock");

    let status = wait_exit_draining(&mut pty, Duration::from_secs(10), |chunk| {
        out.extend_from_slice(chunk)
    })
    .expect("child should finish reading all input and exit");
    assert!(status.success(), "child exited with {status}");
    let text = String::from_utf8_lossy(&out);
    assert!(
        text.contains("RECV_LINES=512"),
        "expected child to receive all 512 lines without truncation; output tail:\n{}",
        text.lines().rev().take(10).collect::<Vec<_>>().join("\n")
    );
}

#[test]
fn stalled_flush_nonblocking_completes_via_pump_ticks() {
    // Pause child with SIGSTOP once stty+READY completes so stdin is not drained
    // and stdout is quiet; a >32 KiB flush_nonblocking payload must hit
    // WouldBlock and park its tail in pending_write. After SIGCONT, strictly
    // pump-equivalent drain_with + flush_nonblocking(&[]) ticks (without
    // write_all_draining or poll_exit_draining) must deliver all 512 lines.
    let script = count_lines_script(0);
    let mut pty = spawn_sh(&script, Duration::from_secs(5));

    let mut out = Vec::new();
    wait_output_contains(&pty.io, &mut out, b"READY", Duration::from_secs(10));

    let pid = pty.child.id() as libc::pid_t;
    stop_and_wait(pid);

    let mut replies = tagged_lines('P', 0, 512);
    replies.extend_from_slice(b"__INPUT_END__\n");
    pty.io
        .flush_nonblocking(&replies)
        .expect("flush_nonblocking should buffer stalled tail cleanly");

    let rc = unsafe { libc::kill(pid, libc::SIGCONT) };
    assert_eq!(rc, 0, "SIGCONT failed: {}", io::Error::last_os_error());

    let deadline = Instant::now() + Duration::from_secs(10);
    let status = loop {
        let mut progressed = false;
        pty.io.drain_with(|chunk| {
            progressed = true;
            out.extend_from_slice(chunk);
        });
        pty.io
            .flush_nonblocking(&[])
            .expect("empty pump tick should flush stalled pending_write tail");
        pty.io.drain_with(|chunk| {
            progressed = true;
            out.extend_from_slice(chunk);
        });
        if let Some(status) = pty.child.try_wait().expect("try_wait child") {
            pty.io.drain_with(|chunk| out.extend_from_slice(chunk));
            break status;
        }
        let now = Instant::now();
        assert!(
            now < deadline,
            "stalled flush_nonblocking did not finish via empty pump ticks; saw {} bytes:\n{}",
            out.len(),
            String::from_utf8_lossy(&out)
        );
        if !progressed {
            std::thread::sleep(
                Duration::from_millis(5).min(deadline.saturating_duration_since(now)),
            );
        }
    };

    assert!(status.success(), "child exited with {status}");
    let text = String::from_utf8_lossy(&out);
    assert!(
        text.contains("RECV_LINES=512"),
        "expected stalled pump ticks to deliver all 512 lines; output tail:\n{}",
        text.lines().rev().take(10).collect::<Vec<_>>().join("\n")
    );
}
