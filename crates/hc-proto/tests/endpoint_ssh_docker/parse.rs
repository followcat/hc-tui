use hc_proto::endpoint::{Endpoint, Env, Platform, resolve, ssh_docker};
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
