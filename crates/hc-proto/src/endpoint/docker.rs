//! Docker exec endpoint resolution and validation (`docker://[user@]<container>`).

use crate::jsonrpc::RpcError;
use std::ffi::OsString;

/// A remote core reached over `docker exec -i`: a validated container target,
/// optional user override, and the fixed command `hc connect --session=<name>`.
#[derive(Debug, Clone, PartialEq)]
pub struct Docker {
    /// Docker container name or ID (`[a-zA-Z0-9][a-zA-Z0-9_.-]*`).
    pub container: String,
    /// Optional `-u <user>` (`<name-or-uid>[:<group-or-gid>]`).
    pub user: Option<String>,
    /// The session to reach inside the container.
    pub session: String,
}

fn bad_docker_target(target: &str) -> RpcError {
    RpcError::new(
        -32000,
        "usage",
        format!("bad docker target {target:?}"),
        "docker://[user@]<container>",
    )
}

fn is_valid_container(s: &str) -> bool {
    let mut bytes = s.bytes();
    let Some(first) = bytes.next() else {
        return false;
    };
    first.is_ascii_alphanumeric()
        && bytes.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
}

fn is_valid_user_seg(s: &str) -> bool {
    let mut bytes = s.bytes();
    let Some(first) = bytes.next() else {
        return false;
    };
    (first.is_ascii_alphanumeric() || first == b'_')
        && bytes.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
}

fn is_valid_user(s: &str) -> bool {
    match s.split_once(':') {
        Some((u, g)) => is_valid_user_seg(u) && is_valid_user_seg(g),
        None => is_valid_user_seg(s),
    }
}

/// Parses and validates a `docker://[user@]<container>` target for `session`.
pub fn docker(target: &str, session: &str) -> Result<Docker, RpcError> {
    let Some(rest) = target.strip_prefix("docker://") else {
        return Err(bad_docker_target(target));
    };
    let (user, container) = match rest.split_once('@') {
        Some((user, container)) => {
            if !is_valid_user(user) || !is_valid_container(container) {
                return Err(bad_docker_target(target));
            }
            (Some(user.to_owned()), container.to_owned())
        }
        None => {
            if !is_valid_container(rest) {
                return Err(bad_docker_target(target));
            }
            (None, rest.to_owned())
        }
    };
    Ok(Docker {
        container,
        user,
        session: session.into(),
    })
}

impl Docker {
    /// Canonical target string `"docker://[user@]<container>"`, used for
    /// client preference isolation and `{machine}` expansion.
    pub fn display_target(&self) -> String {
        match &self.user {
            Some(user) => format!("docker://{user}@{}", self.container),
            None => format!("docker://{}", self.container),
        }
    }

    /// The `docker` argument vector after the program name:
    /// `exec -i [-u <user>] <container> hc connect --session=<session>`.
    /// Never allocates a PTY (`-t`) and never wraps in a shell, so `session`
    /// passes directly as an argument without shell quoting. The session is
    /// joined to the flag as one argument so a name starting with `-` cannot
    /// be read as an option by `hc connect`.
    pub fn argv(&self) -> Vec<OsString> {
        let mut argv = vec![OsString::from("exec"), OsString::from("-i")];
        if let Some(user) = &self.user {
            argv.push(OsString::from("-u"));
            argv.push(OsString::from(user));
        }
        argv.push(OsString::from(&self.container));
        argv.push(OsString::from("hc"));
        argv.push(OsString::from("connect"));
        let mut session_arg = OsString::from("--session=");
        session_arg.push(&self.session);
        argv.push(session_arg);
        argv
    }
}
