//! Test-only scratch directories that clean up after themselves.

#![allow(dead_code)]

use std::fs;
use std::io;
use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT: AtomicU64 = AtomicU64::new(0);

/// A unique directory under the system temp dir, removed when dropped —
/// including while a panicking test unwinds.
pub struct TestDir {
    path: PathBuf,
    /// Set by [`keep`](Self::keep) — a teardown that must not delete its
    /// evidence.
    keep: bool,
}

impl TestDir {
    /// An empty directory named `<prefix>-<pid>-<n>` under
    /// `std::env::temp_dir()`.
    pub fn new(prefix: &str) -> TestDir {
        Self::new_in(&std::env::temp_dir(), prefix)
    }

    /// [`new`](Self::new) under `parent`, for tests that need a short path.
    pub fn new_in(parent: &Path, prefix: &str) -> TestDir {
        loop {
            let path = parent.join(format!(
                "{prefix}-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            // Claim the name atomically; never adopt a leftover directory. The
            // mode is set by the `mkdir` itself, so the umask cannot leave the
            // directory open to other users.
            match create_private_atomic(&path) {
                Ok(()) => {
                    return TestDir { path, keep: false };
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => panic!("create test dir {}: {e}", path.display()),
            }
        }
    }

    /// Bounded short-name directory `<prefix><pid_b36><seq_b36>` under `parent`
    /// with atomic `0o700` permissions, independent of `NEXT`.
    pub fn new_short_in(parent: &Path, prefix: &str) -> TestDir {
        create_short_runtime_dir_in(parent, prefix, std::process::id(), 0)
    }

    /// Removes the directory now, unless `HC_TUI_KEEP_TEST_DIRS` is set. For a
    /// `TestDir` in a static, which is never dropped: call it from an
    /// `atexit` handler. [`Drop`] does the same.
    pub fn cleanup(&self) {
        if self.keep {
            return;
        }
        if std::env::var_os("HC_TUI_KEEP_TEST_DIRS").is_some() {
            eprintln!("keeping test dir {}", self.path.display());
            return;
        }
        let _ = fs::remove_dir_all(&self.path);
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Keeps the directory when it drops.
    pub fn keep(&mut self) {
        self.keep = true;
    }
}

impl Deref for TestDir {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.path
    }
}

impl AsRef<Path> for TestDir {
    fn as_ref(&self) -> &Path {
        &self.path
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        self.cleanup();
    }
}

/// `mkdir path` with mode `0o700` on Unix; fails with `AlreadyExists` rather
/// than adopting an existing directory.
fn create_private_atomic(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new().mode(0o700).create(path)
    }
    #[cfg(not(unix))]
    fs::create_dir(path)
}

/// Creates `path` and any missing parents, tightening `path` to `0o700` on Unix.
pub fn create_private_dir(path: &Path) -> io::Result<()> {
    fs::create_dir_all(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

/// Ensures `state`, `state/herdr-core`, and `state/herdr-core/<session>` exist
/// under `root` as private scratch directories.
pub fn create_private_state_dir(root: &Path, session: &str) -> io::Result<PathBuf> {
    let state_root = root.join("state");
    let herdr_core = state_root.join("herdr-core");
    let session_dir = herdr_core.join(session);
    create_private_dir(&state_root)?;
    create_private_dir(&herdr_core)?;
    create_private_dir(&session_dir)?;
    Ok(session_dir)
}

/// Upper bound (exclusive) on base-36 collision retries (`36^2 = 1296`),
/// keeping the sequence suffix to at most two characters (`"0"`..`"zz"`).
pub const SHORT_DIR_MAX_RETRIES: u64 = 36 * 36;

/// Encodes `n` in lowercase base-36 (`0-9a-z`, safe on case-insensitive APFS).
pub fn encode_base36(mut n: u64) -> String {
    const DIGITS: &[u8; 36] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    if n == 0 {
        return String::from("0");
    }
    let mut buf = Vec::new();
    while n > 0 {
        buf.push(DIGITS[(n % 36) as usize]);
        n /= 36;
    }
    buf.reverse();
    String::from_utf8(buf).expect("base-36 digits are ASCII")
}

/// Formats `<prefix><pid_b36><seq_b36>` for a bounded short runtime directory.
pub fn short_runtime_dir_name(prefix: &str, pid: u32, seq: u64) -> String {
    format!(
        "{prefix}{}{}",
        encode_base36(u64::from(pid)),
        encode_base36(seq)
    )
}

/// Atomically creates a private (`0o700`) short-named directory under `parent`,
/// retrying `AlreadyExists` from `start_seq` up to [`SHORT_DIR_MAX_RETRIES`].
pub fn create_short_runtime_dir_in(
    parent: &Path,
    prefix: &str,
    pid: u32,
    start_seq: u64,
) -> TestDir {
    for seq in start_seq..SHORT_DIR_MAX_RETRIES {
        let path = parent.join(short_runtime_dir_name(prefix, pid, seq));
        match create_private_atomic(&path) {
            Ok(()) => return TestDir { path, keep: false },
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => panic!("create short runtime dir {}: {e}", path.display()),
        }
    }
    panic!(
        "exhausted {SHORT_DIR_MAX_RETRIES} retries allocating short runtime dir under {}",
        parent.display()
    );
}

/// Asserts that `ctrl` fits within the production OpenSSH `ControlPath` bound
/// for both `Remote` and namespaced `SshDocker` endpoints.
#[cfg(unix)]
pub fn assert_control_dir_fits(ctrl: &Path) {
    let remote = hc_proto::endpoint::remote("host-a", "default").unwrap();
    let remote_argv = remote.argv(Some(ctrl));
    assert!(
        remote_argv
            .iter()
            .any(|arg| arg == std::ffi::OsStr::new("ControlMaster=auto")),
        "isolated control dir {} exceeds Remote ControlPath bound: {remote_argv:?}",
        ctrl.display(),
    );
    let sd = hc_proto::endpoint::ssh_docker("ssh+docker://host-a/dev", "default").unwrap();
    let sd_argv = sd.argv(Some(ctrl));
    assert!(
        sd_argv
            .iter()
            .any(|arg| arg == std::ffi::OsStr::new("ControlMaster=auto")),
        "isolated control dir {} exceeds SshDocker ControlPath bound: {sd_argv:?}",
        ctrl.display(),
    );
}

#[cfg(unix)]
static ISOLATED_SSH_RUNTIME_DIR: std::sync::OnceLock<TestDir> = std::sync::OnceLock::new();

/// Pins `hc_proto`'s SSH `ControlPath` runtime directory to a per-test-binary
/// private (`0o700`) short directory under `/tmp` (`/tmp/r<pid_b36><seq_b36>`)
/// and registers an `atexit` handler to remove only that directory on exit.
///
/// Idempotent within a test binary; returns the isolated runtime directory
/// path (`hc-tui-ssh` is created beneath it).
#[cfg(unix)]
pub fn isolate_ssh_control_dir() -> &'static Path {
    ISOLATED_SSH_RUNTIME_DIR
        .get_or_init(|| {
            let dir = TestDir::new_short_in(Path::new("/tmp"), "r");
            let ctrl = dir.join("hc-tui-ssh");
            assert_control_dir_fits(&ctrl);
            hc_proto::transport::set_test_runtime_dir(dir.path().to_path_buf())
                .expect("isolate_ssh_control_dir: TEST_RUNTIME_DIR already set");
            unsafe {
                libc::atexit(cleanup_isolated_ssh_runtime_dir);
            }
            dir
        })
        .path()
}

#[cfg(unix)]
extern "C" fn cleanup_isolated_ssh_runtime_dir() {
    if let Some(dir) = ISOLATED_SSH_RUNTIME_DIR.get() {
        dir.cleanup();
    }
}
