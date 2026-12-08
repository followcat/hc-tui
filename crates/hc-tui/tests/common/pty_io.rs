//! Shared PTY lifecycle, non-blocking draining, bounded exit waiting, and
//! Drop cleanup helpers for `hc-tui` Unix integration tests.

use std::collections::VecDeque;
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

const DRAIN_LIMIT_DROP: usize = 256 * 1024;
const IDLE_POLL_INTERVAL: Duration = Duration::from_millis(5);
const WRITE_IDLE_INTERVAL: Duration = Duration::from_millis(2);

type FdFlagSpec = (libc::c_int, libc::c_int, libc::c_int);
const FD_CLOEXEC_SPEC: FdFlagSpec = (libc::F_GETFD, libc::F_SETFD, libc::FD_CLOEXEC);
const O_NONBLOCK_SPEC: FdFlagSpec = (libc::F_GETFL, libc::F_SETFL, libc::O_NONBLOCK);

fn set_fd_flag(fd: RawFd, (get, set, flag): FdFlagSpec) -> io::Result<()> {
    let flags = unsafe { libc::fcntl(fd, get) };
    if flags < 0 {
        return Err(io::Error::last_os_error());
    }
    if (flags & flag) == 0 && unsafe { libc::fcntl(fd, set, flags | flag) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Clears `FD_CLOEXEC` on standard descriptors 0..=2 inside `pre_exec` so stdio
/// cloned with `FD_CLOEXEC` remains open after `exec` even if `sfd <= 2`.
unsafe fn clear_stdio_cloexec() {
    for fd in 0..=2 {
        let flags = unsafe { libc::fcntl(fd, libc::F_GETFD) };
        if flags >= 0 && (flags & libc::FD_CLOEXEC) != 0 {
            unsafe {
                libc::fcntl(fd, libc::F_SETFD, flags & !libc::FD_CLOEXEC);
            }
        }
    }
}

// Apple's openpty takes `*mut winsize`; the `&mut` is required there and
// harmless on Linux where it coerces to `*const`.
#[allow(clippy::unnecessary_mut_passed)]
fn openpty(cols: u16, rows: u16) -> io::Result<(OwnedFd, OwnedFd)> {
    unsafe {
        let mut ws = libc::winsize {
            ws_col: cols,
            ws_row: rows,
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        let (mut master, mut slave) = (-1, -1);
        if libc::openpty(
            &mut master,
            &mut slave,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut ws,
        ) != 0
        {
            return Err(io::Error::last_os_error());
        }
        let master = OwnedFd::from_raw_fd(master);
        let slave = OwnedFd::from_raw_fd(slave);
        set_fd_flag(master.as_raw_fd(), FD_CLOEXEC_SPEC)?;
        set_fd_flag(slave.as_raw_fd(), FD_CLOEXEC_SPEC)?;
        set_fd_flag(master.as_raw_fd(), O_NONBLOCK_SPEC)?;
        Ok((master, slave))
    }
}

#[derive(Copy, Clone, Eq, PartialEq)]
enum DrainStatus {
    Drained,
    Eof,
}

#[derive(Copy, Clone, Eq, PartialEq)]
enum FlushOutcome {
    Complete,
    Stalled,
}

fn read_master_into(master_fd: RawFd, dst: &mut Vec<u8>) -> io::Result<DrainStatus> {
    let mut buf = [0u8; 65536];
    loop {
        let n = unsafe { libc::read(master_fd, buf.as_mut_ptr().cast(), buf.len()) };
        if n > 0 {
            dst.extend_from_slice(&buf[..n as usize]);
            continue;
        }
        if n == 0 {
            return Ok(DrainStatus::Eof);
        }
        let err = io::Error::last_os_error();
        if err.kind() == io::ErrorKind::Interrupted {
            continue;
        }
        if err.kind() == io::ErrorKind::WouldBlock {
            return Ok(DrainStatus::Drained);
        }
        if err.raw_os_error() == Some(libc::EIO) {
            return Ok(DrainStatus::Eof);
        }
        return Err(err);
    }
}

fn drain_up_to(master_fd: RawFd, max_bytes: usize) -> bool {
    let mut buf = [0u8; 8192];
    let mut total = 0usize;
    while total < max_bytes {
        let n = unsafe { libc::read(master_fd, buf.as_mut_ptr().cast(), buf.len()) };
        if n > 0 {
            total = total.saturating_add(n as usize);
            continue;
        }
        if n < 0 && io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
            continue;
        }
        break;
    }
    total > 0
}

fn is_pty_closed_write_err(err: &io::Error) -> bool {
    matches!(
        err.raw_os_error(),
        Some(libc::EIO | libc::EPIPE | libc::ENXIO)
    )
}

fn write_available(master_fd: RawFd, queue: &mut VecDeque<u8>) -> io::Result<()> {
    while !queue.is_empty() {
        let (front, back) = queue.as_slices();
        let slice = if front.is_empty() { back } else { front };
        let n = unsafe { libc::write(master_fd, slice.as_ptr().cast(), slice.len()) };
        if n > 0 {
            queue.drain(..n as usize);
            continue;
        }
        if n == 0 {
            return Err(io::Error::new(
                io::ErrorKind::WriteZero,
                "pty write returned 0 bytes",
            ));
        }
        let err = io::Error::last_os_error();
        if err.kind() == io::ErrorKind::Interrupted {
            continue;
        }
        return Err(err);
    }
    Ok(())
}

fn tcgetattr(fd: RawFd) -> io::Result<libc::termios> {
    let mut modes: libc::termios = unsafe { std::mem::zeroed() };
    if unsafe { libc::tcgetattr(fd, &mut modes) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(modes)
}

#[cfg(target_os = "macos")]
fn is_tty_revoked_err(err: &io::Error) -> bool {
    matches!(
        err.raw_os_error(),
        Some(libc::EIO | libc::ENXIO | libc::ENOTTY | libc::EBADF)
    )
}

#[derive(Default)]
struct IoState {
    pending_write: VecDeque<u8>,
    read_backlog: Vec<u8>,
}

/// Host side of a test PTY: non-blocking `FD_CLOEXEC` master fd, parent copy of
/// slave fd kept for post-exit `tcgetattr` checks (dropped early during kill),
/// and ordered buffered write/read queues to avoid Darwin/Linux PTY deadlocks.
pub struct PtyIo {
    master: OwnedFd,
    slave: Option<OwnedFd>,
    initial_modes: libc::termios,
    state: Mutex<IoState>,
}

impl PtyIo {
    /// Opens a `cols`x`rows` PTY with `FD_CLOEXEC`, captures initial termios,
    /// and spawns `command` attached via `login_tty` in its own session.
    pub fn spawn(cols: u16, rows: u16, command: &mut Command) -> io::Result<(Self, Child)> {
        let (master, slave) = openpty(cols, rows)?;
        let initial_modes = tcgetattr(slave.as_raw_fd())?;
        // `try_clone()` duplicates via F_DUPFD_CLOEXEC so sibling threads
        // calling fork+exec before this spawn completes never inherit slave fds.
        let sfd = slave.as_raw_fd();
        command
            .stdin(Stdio::from(slave.try_clone()?))
            .stdout(Stdio::from(slave.try_clone()?))
            .stderr(Stdio::from(slave.try_clone()?));
        unsafe {
            command.pre_exec(move || {
                if libc::login_tty(sfd) != 0 {
                    return Err(io::Error::last_os_error());
                }
                clear_stdio_cloexec();
                Ok(())
            });
        }
        let child = command.spawn()?;
        Ok((
            Self {
                master,
                slave: Some(slave),
                initial_modes,
                state: Mutex::default(),
            },
            child,
        ))
    }

    /// Drains any buffered backlog and all currently readable master bytes.
    pub fn drain_with(&self, mut on_bytes: impl FnMut(&[u8])) {
        let mut chunk = {
            let mut guard = self.state.lock().expect("pty io lock");
            let mut buf = std::mem::take(&mut guard.read_backlog);
            let _ = read_master_into(self.master.as_raw_fd(), &mut buf);
            buf
        };
        if !chunk.is_empty() {
            on_bytes(&chunk);
            chunk.clear();
        }
    }

    fn flush_until_stalled(
        master_fd: RawFd,
        state: &mut IoState,
        fail_on_close: bool,
    ) -> io::Result<FlushOutcome> {
        while !state.pending_write.is_empty() {
            match write_available(master_fd, &mut state.pending_write) {
                Ok(()) => return Ok(FlushOutcome::Complete),
                Err(err) if err.kind() == io::ErrorKind::WouldBlock => {
                    let prev_len = state.read_backlog.len();
                    match read_master_into(master_fd, &mut state.read_backlog)? {
                        DrainStatus::Eof => {
                            if fail_on_close {
                                return Err(io::Error::new(
                                    io::ErrorKind::BrokenPipe,
                                    "pty slave closed while writing",
                                ));
                            }
                            state.pending_write.clear();
                            return Ok(FlushOutcome::Complete);
                        }
                        DrainStatus::Drained => {
                            if state.read_backlog.len() > prev_len {
                                continue;
                            }
                            return Ok(FlushOutcome::Stalled);
                        }
                    }
                }
                Err(err) if is_pty_closed_write_err(&err) => {
                    if fail_on_close {
                        return Err(err);
                    }
                    state.pending_write.clear();
                    return Ok(FlushOutcome::Complete);
                }
                Err(err) => return Err(err),
            }
        }
        Ok(FlushOutcome::Complete)
    }

    /// Queues `replies` behind any pending writes and flushes without blocking,
    /// interleaving master reads to avoid bidirectional PTY deadlocks. Drops any
    /// remaining replies cleanly if the slave closed (`EIO`/`EPIPE`/`ENXIO`).
    pub fn flush_nonblocking(&self, replies: &[u8]) -> io::Result<()> {
        let mut guard = self.state.lock().expect("pty io lock");
        if !replies.is_empty() {
            guard.pending_write.extend(replies);
        }
        let _ = Self::flush_until_stalled(self.master.as_raw_fd(), &mut guard, false)?;
        Ok(())
    }

    /// Queues `bytes` after any pending replies and writes everything within
    /// `timeout`, continuously draining master output to avoid deadlocking small
    /// kernel PTY buffers.
    pub fn write_all_draining(&self, bytes: &[u8], timeout: Duration) -> io::Result<()> {
        let deadline = Instant::now() + timeout;
        let mut guard = self.state.lock().expect("pty io lock");
        guard.pending_write.extend(bytes);
        loop {
            match Self::flush_until_stalled(self.master.as_raw_fd(), &mut guard, true)? {
                FlushOutcome::Complete => return Ok(()),
                FlushOutcome::Stalled => {
                    let remaining = guard.pending_write.len();
                    drop(guard);
                    let now = Instant::now();
                    if now >= deadline {
                        return Err(io::Error::new(
                            io::ErrorKind::TimedOut,
                            format!("pty write timed out with {remaining} bytes remaining"),
                        ));
                    }
                    std::thread::sleep(
                        WRITE_IDLE_INTERVAL.min(deadline.saturating_duration_since(now)),
                    );
                    guard = self.state.lock().expect("pty io lock");
                }
            }
        }
    }

    /// Runs one non-blocking detach poll: flushes queued replies, drains master
    /// output into `on_bytes`, and checks `child.try_wait()`. When exited,
    /// performs one final master drain pass before returning `Some(status)`.
    pub fn poll_exit_draining(
        &self,
        child: &mut Child,
        on_bytes: &mut impl FnMut(&[u8]),
    ) -> io::Result<Option<ExitStatus>> {
        let _ = self.flush_nonblocking(&[]);
        self.drain_with(|chunk| on_bytes(chunk));
        if let Some(status) = child.try_wait()? {
            self.drain_with(|chunk| on_bytes(chunk));
            return Ok(Some(status));
        }
        Ok(None)
    }

    /// Asserts that `slave` terminal flags match initial modes captured at spawn.
    pub fn assert_modes_restored(&self) {
        let slave = self.slave.as_ref().expect("slave fd must still be open");
        let modes = match tcgetattr(slave.as_raw_fd()) {
            Ok(modes) => modes,
            #[cfg(target_os = "macos")]
            Err(err) if is_tty_revoked_err(&err) => {
                // Darwin's exit1() revokes the controlling slave vnode on login_tty
                // session-leader exit; probe master once without re-opening ptsname()
                // (which resets t_termios to defaults).
                match tcgetattr(self.master.as_raw_fd()) {
                    Ok(modes) => modes,
                    Err(m_err) if is_tty_revoked_err(&m_err) => return,
                    Err(m_err) => panic!(
                        "tcgetattr(master) failed after slave revocation ({err}): \
                         {m_err} (raw errno {:?})",
                        m_err.raw_os_error()
                    ),
                }
            }
            Err(err) => panic!(
                "tcgetattr(slave) failed: {err} (raw errno {:?})",
                err.raw_os_error()
            ),
        };
        let flags = |m: &libc::termios| (m.c_lflag, m.c_iflag, m.c_oflag);
        assert_eq!(
            flags(&modes),
            flags(&self.initial_modes),
            "terminal modes were not restored on detach"
        );
    }

    /// Closes parent's slave fd first, kills the child if still running, and
    /// drains master while polling `try_wait()` up to `timeout`.
    pub fn kill_drain_and_reap(&mut self, child: &mut Child, timeout: Duration) {
        drop(self.slave.take());
        if !matches!(child.try_wait(), Ok(Some(_))) {
            let _ = child.kill();
            let deadline = Instant::now() + timeout;
            loop {
                let read_any = drain_up_to(self.master.as_raw_fd(), DRAIN_LIMIT_DROP);
                match child.try_wait() {
                    Ok(Some(_)) | Err(_) => break,
                    Ok(None) => {}
                }
                let now = Instant::now();
                if now >= deadline {
                    break;
                }
                if !read_any {
                    std::thread::sleep(
                        IDLE_POLL_INTERVAL.min(deadline.saturating_duration_since(now)),
                    );
                }
            }
        }
        let _ = drain_up_to(self.master.as_raw_fd(), DRAIN_LIMIT_DROP);
    }
}
