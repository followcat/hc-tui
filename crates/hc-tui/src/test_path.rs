//! The system part of `PATH` for tests that pin a child's `PATH`.
//!
//! Tests pin it so that a real `hc`, `herdr` or agent of the developer stays
//! out of reach. `/usr/bin:/bin` does that where common tools live there. NixOS
//! and others keep them elsewhere, so there the tests get a directory holding
//! links to the commands they run, and nothing else.

use std::ffi::OsStr;
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use super::TestDir;

/// Every command a test under a pinned `PATH` runs by name.
const COMMANDS: [&str; 4] = ["cat", "head", "sleep", "stty"];

static LINKS: OnceLock<Option<TestDir>> = OnceLock::new();

/// `/usr/bin:/bin` when those hold every command in [`COMMANDS`], else a
/// directory of links, created once per test binary and removed at its exit.
pub fn system_path() -> String {
    let links = LINKS.get_or_init(|| {
        let search = std::env::var_os("PATH").unwrap_or_default();
        let system = [Path::new("/usr/bin"), Path::new("/bin")];
        let links = link_commands(&system, &search, &COMMANDS, &std::env::temp_dir())
            .unwrap_or_else(|missing| panic!("{missing}"));
        if links.is_some() {
            // A static is never dropped.
            unsafe {
                libc::atexit(remove_links);
            }
        }
        links
    });
    match links {
        Some(dir) => dir.display().to_string(),
        None => "/usr/bin:/bin".into(),
    }
}

extern "C" fn remove_links() {
    if let Some(Some(dir)) = LINKS.get() {
        dir.cleanup();
    }
}

/// `None` when the `system` directories have all of `commands`. Otherwise a
/// new directory under `parent` that links each one as found on `search`.
fn link_commands(
    system: &[&Path],
    search: &OsStr,
    commands: &[&str],
    parent: &Path,
) -> Result<Option<TestDir>, String> {
    let present = |name: &&str| system.iter().any(|dir| runnable(&dir.join(name)));
    if commands.iter().all(present) {
        return Ok(None);
    }
    let links = TestDir::new_in(parent, "hctui-path");
    for name in commands {
        let found = find(search, name)
            .ok_or_else(|| format!("tests need `{name}`, which is not on PATH"))?;
        symlink(&found, links.join(name))
            .map_err(|error| format!("link {}: {error}", found.display()))?;
    }
    Ok(Some(links))
}

fn find(search: &OsStr, name: &str) -> Option<PathBuf> {
    std::env::split_paths(search)
        .map(|dir| dir.join(name))
        .find(|path| runnable(path))
        // A relative `PATH` entry would dangle from the link's directory.
        .and_then(|path| std::path::absolute(path).ok())
}

fn runnable(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A directory with an executable file for each name.
    fn tools(names: &[&str]) -> TestDir {
        let dir = TestDir::new("hctui-path-tools");
        for name in names {
            let path = dir.join(name);
            fs::write(&path, "").unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        }
        dir
    }

    #[test]
    fn only_the_needed_commands_are_reachable() {
        let developer = tools(&["cat", "sleep", "hc", "herdr"]);
        let empty = tools(&[]);
        let parent = tools(&[]);
        let links = link_commands(
            &[empty.path()],
            developer.as_os_str(),
            &["cat", "sleep"],
            &parent,
        )
        .unwrap()
        .expect("the system directory has nothing");
        let mut names: Vec<_> = fs::read_dir(links.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        names.sort();
        assert_eq!(names, ["cat", "sleep"]);
        assert_eq!(
            fs::read_link(links.join("cat")).unwrap(),
            std::path::absolute(developer.join("cat")).unwrap()
        );
    }

    #[test]
    fn a_missing_command_is_named() {
        let developer = tools(&["cat"]);
        let parent = tools(&[]);
        let error = link_commands(&[], developer.as_os_str(), &["cat", "stty"], &parent)
            .err()
            .expect("stty is nowhere");
        assert!(error.contains("`stty`"), "{error}");
    }

    #[test]
    fn complete_system_directories_need_no_links() {
        let system = tools(&["cat"]);
        let parent = tools(&[]);
        let links = link_commands(&[system.path()], OsStr::new(""), &["cat"], &parent).unwrap();
        assert!(links.is_none());
    }
}
