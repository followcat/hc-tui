use hc_proto::endpoint::ssh_docker;
#[cfg(unix)]
use hc_proto::endpoint::{CONTROL_PATH_MAX, MAX_SOCKET_PATH, remote};
#[cfg(unix)]
use std::ffi::{OsStr, OsString};
#[cfg(unix)]
use std::path::Path;
use std::path::PathBuf;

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
