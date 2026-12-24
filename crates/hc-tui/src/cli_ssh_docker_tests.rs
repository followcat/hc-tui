//! `ssh+docker://` endpoint tests for `cli` and `cli_endpoint`.
use super::*;
use crate::test_support::TestDir;
use hc_proto::endpoint::{Docker, Remote, docker, ssh_docker};

fn env_with(pairs: &[(&str, &str)]) -> Env {
    pairs
        .iter()
        .map(|(k, v)| (OsString::from(k), OsString::from(v)))
        .collect()
}

fn sd_ep(target: &str, session: &str) -> Endpoint {
    Endpoint::SshDocker(ssh_docker(target, session).unwrap())
}

#[test]
fn help_text_documents_ssh_docker_remote_transport() {
    let help = help_text();
    assert!(
        help.contains("ssh+docker://[ssh_user@]ssh_host[:port]/[container_user@]<container>"),
        "{help}"
    );
    assert!(help.contains("docker://[user@]<container>"), "{help}");
}

#[test]
fn caller_never_crosses_an_ssh_docker_endpoint() {
    let env = env_with(&[
        ("HC_TERMINAL_ID", "t7"),
        ("HC_TERMINAL_SOCKET", "/run/scratch/hc.sock"),
    ]);
    let ep = sd_ep("ssh+docker://alice@host-a:2222/bob@dev-box", "scratch");
    assert_eq!(self_caller(&env, &ep), None);
}

#[test]
fn ssh_docker_endpoint_gets_shared_attach_and_rpc() {
    let ep = sd_ep("ssh+docker://host-a/dev-box", "scratch");
    let _ = shared_attach(&ep, &None);
    let _ = shared_rpc(&ep, &None, Arc::default());
}

#[test]
fn ssh_docker_preferences_isolate_components_and_unify_ipv6_spellings() {
    let state = TestDir::new("hc-tui-ssh-docker-prefs");
    let env = env_with(&[("XDG_STATE_HOME", state.to_str().unwrap())]);
    let config = crate::config::Config::default();
    let path_for = |ep: &Endpoint| {
        let shell = crate::chrome::ClientShellConfig::from_config(
            &config,
            None,
            None,
            std::path::PathBuf::new(),
        );
        apply_endpoint_shell(shell, ep, &env)
            .preferences_path
            .expect("preferences path")
    };

    // Equivalent IPv6 spellings share one canonical preference path.
    let v6_long = sd_ep("ssh+docker://alice@[0:0::1]:2222/dev-box", "work");
    let v6_short = sd_ep("ssh+docker://alice@[::1]:2222/dev-box", "work");
    assert_eq!(path_for(&v6_long), path_for(&v6_short));

    let v6_plain_long = sd_ep("ssh+docker://[2001:0db8::0001]/dev-box", "work");
    let v6_plain_short = sd_ep("ssh+docker://[2001:db8::1]/dev-box", "work");
    assert_eq!(path_for(&v6_plain_long), path_for(&v6_plain_short));

    // Distinct transports, containers, explicit vs omitted port/SSH user/container user
    // all produce distinct preference paths.
    let distinct = [
        Endpoint::Remote(Remote {
            target: "host-a".into(),
            session: "work".into(),
        }),
        Endpoint::Docker(Docker {
            container: "dev-box".into(),
            user: None,
            session: "work".into(),
            context: None,
        }),
        Endpoint::Docker(docker("docker://dev-box", "work").unwrap()),
        sd_ep("ssh+docker://host-a/dev-box", "work"),
        sd_ep("ssh+docker://host-a:22/dev-box", "work"),
        sd_ep("ssh+docker://alice@host-a/dev-box", "work"),
        sd_ep("ssh+docker://host-a/bob@dev-box", "work"),
        sd_ep("ssh+docker://host-a/other-box", "work"),
        sd_ep("ssh+docker://[::1]/dev-box", "work"),
        sd_ep("ssh+docker://[::1]:22/dev-box", "work"),
    ];
    // Compare all non-identical pairs (indices 1 and 2 are both plain docker://dev-box).
    let paths: Vec<_> = distinct.iter().map(path_for).collect();
    for i in 0..paths.len() {
        for j in (i + 1)..paths.len() {
            if i == 1 && j == 2 {
                assert_eq!(paths[i], paths[j]);
                continue;
            }
            assert_ne!(
                paths[i], paths[j],
                "preference path collision between {i} ({:?}) and {j} ({:?})",
                distinct[i], distinct[j]
            );
        }
    }

    // Target/session boundary: length-prefixed encoding prevents (ab, c) == (a, bc).
    let boundary_a = sd_ep("ssh+docker://host-a/dev-box", "work");
    let boundary_b = sd_ep("ssh+docker://host-a/dev-bo", "xwork");
    assert_ne!(path_for(&boundary_a), path_for(&boundary_b));
}
