// Derived from herdr-core crates/herdr-core/src/{client,machines}.rs and
// platform/unix.rs at ec8adcdf (Apache-2.0).
//
//! The shared ssh control-socket directory every remote stream asks for:
//! one private 0700 dir per user so a burst of streams rides one login,
//! and `None` — always off Unix, or when no private directory is usable —
//! leaves every stream its own login.

#[cfg(unix)]
use crate::endpoint::Env;
#[cfg(unix)]
use std::ffi::{OsStr, OsString};
#[cfg(unix)]
use std::path::Path;
use std::path::PathBuf;
#[cfg(unix)]
use std::sync::OnceLock;

#[cfg(unix)]
static TEST_RUNTIME_DIR: OnceLock<PathBuf> = OnceLock::new();

/// Test seam: pins [`control_dir`] to `<dir>/hc-tui-ssh` for the lifetime of
/// the test binary without mutating the process environment. Production code
/// never calls this.
#[cfg(unix)]
#[doc(hidden)]
pub fn set_test_runtime_dir(dir: PathBuf) -> Result<(), PathBuf> {
    TEST_RUNTIME_DIR.set(dir)
}

/// The control-socket directory every remote stream shares its login
/// through: `$XDG_RUNTIME_DIR/hc-tui-ssh` when the variable is set, else
/// `hc-tui-ssh-<uid>` under the temp dir (`/tmp` on macOS). `None` —
/// always off Unix, or whenever no private directory is usable — leaves
/// every stream its own login (the user's ssh config may still share it).
pub(super) fn control_dir() -> Option<PathBuf> {
    #[cfg(unix)]
    {
        if let Some(runtime) = TEST_RUNTIME_DIR.get() {
            let mut env = Env::new();
            env.insert(
                OsString::from("XDG_RUNTIME_DIR"),
                runtime.as_os_str().to_os_string(),
            );
            return control_dir_in(&env);
        }
        control_dir_in(&crate::endpoint::env_snapshot())
    }
    #[cfg(not(unix))]
    {
        None
    }
}

/// Pure control-dir path resolution: `$XDG_RUNTIME_DIR/hc-tui-ssh` when the
/// variable is set and non-empty, else `<fallback_parent>/hc-tui-ssh-<uid>`.
#[cfg(unix)]
fn resolve_control_dir(env: &Env, fallback_parent: &Path, uid: u32) -> PathBuf {
    match env.get(OsStr::new("XDG_RUNTIME_DIR")) {
        Some(runtime) if !runtime.is_empty() => {
            PathBuf::from(runtime.as_os_str()).join("hc-tui-ssh")
        }
        _ => fallback_parent.join(format!("hc-tui-ssh-{uid}")),
    }
}

/// Resolves and prepares the control dir for `env`.
#[cfg(unix)]
fn control_dir_in(env: &Env) -> Option<PathBuf> {
    let dir = resolve_control_dir(env, &control_parent(), unsafe { libc::getuid() });
    if !crate::endpoint::is_safe_control_dir(&dir) {
        return None;
    }
    private_dir(dir)
}

/// The fallback parent of the control dir. macOS has no
/// `XDG_RUNTIME_DIR`, and `$TMPDIR` is a long per-user path that pushes
/// `dir/%C` past `CONTROL_PATH_MAX` — `control_options` would drop the
/// options and every stream would silently become its own SSH login.
/// `/tmp` keeps the socket name short; `private_dir` still enforces a
/// user-owned 0700 directory.
#[cfg(target_os = "macos")]
fn control_parent() -> PathBuf {
    PathBuf::from("/tmp")
}

/// Everywhere else the system temp dir is short enough.
#[cfg(all(unix, not(target_os = "macos")))]
fn control_parent() -> PathBuf {
    std::env::temp_dir()
}

/// Creates `dir` private to this user (0700) and returns it, or `None`
/// when it exists and this user does not own it or group/other can
/// write it — a control socket in such a directory could be taken over.
#[cfg(unix)]
fn private_dir(dir: PathBuf) -> Option<PathBuf> {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let safe = |meta: &std::fs::Metadata| {
        meta.is_dir()
            && meta.uid() == unsafe { libc::getuid() }
            && meta.permissions().mode() & 0o022 == 0
    };
    if let Ok(meta) = std::fs::metadata(&dir)
        && !safe(&meta)
    {
        return None;
    }
    std::fs::create_dir_all(&dir).ok()?;
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).ok()?;
    let meta = std::fs::metadata(&dir).ok()?;
    safe(&meta).then_some(dir)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::DirBuilderExt;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn env_with(pairs: &[(&str, &str)]) -> Env {
        pairs
            .iter()
            .map(|(k, v)| (OsString::from(k), OsString::from(v)))
            .collect()
    }

    #[test]
    fn resolve_control_dir_uses_explicit_xdg_runtime_dir() {
        let env = env_with(&[("XDG_RUNTIME_DIR", "/run/user/1000")]);
        let dir = resolve_control_dir(&env, Path::new("/custom/tmp"), 1000);
        assert_eq!(dir, PathBuf::from("/run/user/1000/hc-tui-ssh"));
    }

    #[test]
    fn resolve_control_dir_falls_back_when_xdg_unset() {
        let env = Env::new();
        let dir = resolve_control_dir(&env, Path::new("/custom/tmp"), 1234);
        assert_eq!(dir, PathBuf::from("/custom/tmp/hc-tui-ssh-1234"));
    }

    #[test]
    fn resolve_control_dir_falls_back_when_xdg_empty() {
        let env = env_with(&[("XDG_RUNTIME_DIR", "")]);
        let dir = resolve_control_dir(&env, Path::new("/custom/tmp"), 1234);
        assert_eq!(dir, PathBuf::from("/custom/tmp/hc-tui-ssh-1234"));
    }

    #[test]
    fn resolve_control_dir_uses_injected_fallback_parent() {
        let env = Env::new();
        let custom = Path::new("/var/tmp/isolated-parent");
        assert_eq!(
            resolve_control_dir(&env, custom, 42),
            custom.join("hc-tui-ssh-42")
        );
    }

    const TMPDIR_GATE: &str = "HC_TEST_CONTROL_PARENT_TMPDIR_INNER";
    const TMPDIR_EXPECTED: &str = "HC_TEST_CONTROL_PARENT_TMPDIR_EXPECTED";

    struct TempGuard(PathBuf);

    impl TempGuard {
        fn new(prefix: &str) -> Self {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let pid = std::process::id();
            for _ in 0..1000 {
                let n = NEXT.fetch_add(1, Ordering::Relaxed);
                let path = PathBuf::from(format!("/tmp/{prefix}-{pid}-{n}"));
                let mut builder = std::fs::DirBuilder::new();
                builder.mode(0o700);
                match builder.create(&path) {
                    Ok(()) => return Self(path),
                    Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                    Err(e) => panic!("create {}: {e}", path.display()),
                }
            }
            panic!("could not allocate temp dir for {prefix}");
        }
    }

    impl Drop for TempGuard {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn control_parent_follows_tmpdir_off_macos_and_stays_tmp_on_macos() {
        let tmpdir = TempGuard::new("hctui-ctrl-tmpdir");
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "transport::control::tests::control_parent_tmpdir_inner",
                "--nocapture",
                "--test-threads=1",
            ])
            .env_remove("XDG_RUNTIME_DIR")
            .env("TMPDIR", &tmpdir.0)
            .env(TMPDIR_GATE, "1")
            .env(TMPDIR_EXPECTED, &tmpdir.0)
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{stdout}{stderr}");
        assert!(
            stdout.contains("1 passed"),
            "inner test did not run: {stdout}"
        );
    }

    #[test]
    fn control_parent_tmpdir_inner() {
        if std::env::var_os(TMPDIR_GATE).is_none() {
            return;
        }
        let expected_tmpdir = PathBuf::from(std::env::var_os(TMPDIR_EXPECTED).unwrap());
        let uid = unsafe { libc::getuid() };
        let env = crate::endpoint::env_snapshot();
        #[cfg(not(target_os = "macos"))]
        {
            assert_eq!(control_parent(), expected_tmpdir);
            let expected = expected_tmpdir.join(format!("hc-tui-ssh-{uid}"));
            assert_eq!(resolve_control_dir(&env, &control_parent(), uid), expected);
            assert_eq!(control_dir(), Some(expected));
        }
        #[cfg(target_os = "macos")]
        {
            let _ = expected_tmpdir;
            assert_eq!(control_parent(), PathBuf::from("/tmp"));
            // Check path resolution without calling `control_dir()` so we do not
            // create or mutate any shared `/tmp/hc-tui-ssh-<uid>` directory.
            assert_eq!(
                resolve_control_dir(&env, &control_parent(), uid),
                PathBuf::from(format!("/tmp/hc-tui-ssh-{uid}"))
            );
        }
    }
}
