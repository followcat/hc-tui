use crate::fixtures::{
    child_pid, connect_fake, deadline_wait, fake, fixtures, reaped, ssh_docker_endpoint, timeout,
};
use crate::tmp::TestDir;
use hc_proto::frame::{Frame, Kind};
use hc_proto::transport::{self, Error, ExitKind};
use std::time::Duration;

#[tokio::test]
async fn ssh_docker_stdio_plain_and_framed_round_trip_and_eof_close() {
    let (mut reader, mut writer, guard) =
        connect_fake("echo", "ssh+docker://alice@host-a/dev-box", "work").await;
    timeout(async {
        writer
            .write_line(b"{\"jsonrpc\":\"2.0\",\"id\":1}")
            .await
            .unwrap();
        let line = reader.read_line().await.unwrap().unwrap();
        assert_eq!(line, b"{\"jsonrpc\":\"2.0\",\"id\":1}");

        // Binary framed round trip over the same stdio pipe.
        let frame = Frame {
            channel: 0,
            kind: Kind::Data,
            payload: br#"{"jsonrpc":"2.0","id":2}"#.to_vec(),
        };
        writer.write_frame(&frame).await.unwrap();
        let echoed = reader.read_frame().await.unwrap().unwrap();
        assert_eq!(echoed, frame);
    })
    .await;
    drop(writer);
    let closed = timeout(guard.close()).await.unwrap();
    assert!(closed.status.unwrap().success());
}

#[tokio::test]
async fn ssh_docker_nonzero_exit_reports_target_and_stderr_tail() {
    let conn = transport::connect(
        &ssh_docker_endpoint("ssh+docker://alice@[::1]:2222/bob@dev-box", "default"),
        Some(fake("exit").as_os_str()),
    )
    .await
    .unwrap();
    let err = timeout(conn.close()).await.unwrap_err();
    let msg = err.to_string();
    assert!(
        msg.starts_with("ssh+docker on alice@[::1]:2222/dev-box exited with "),
        "{msg}"
    );
    assert!(msg.contains("No such container: dev-box"), "{msg}");
    let Error::Exit {
        kind,
        target,
        status,
        stderr_tail,
    } = err
    else {
        panic!("expected Exit, got {err:?}");
    };
    assert_eq!(kind, ExitKind::SshDocker);
    assert_eq!(target, "alice@[::1]:2222/dev-box");
    assert_eq!(status.code(), Some(125));
    assert!(stderr_tail.contains("No such container: dev-box"));
}

#[tokio::test]
async fn ssh_docker_stderr_flood_keeps_bounded_tail() {
    let (mut reader, mut writer, guard) =
        connect_fake("flood", "ssh+docker://host-a/dev-box", "default").await;
    timeout(async {
        writer.write_line(b"{\"id\":2}").await.unwrap();
        assert_eq!(reader.read_line().await.unwrap().unwrap(), b"{\"id\":2}");
    })
    .await;
    deadline_wait(|| guard.stderr_tail().len() >= 8 * 1024).await;
    let tail = guard.stderr_tail();
    assert!(tail.len() <= 8 * 1024, "tail len={}", tail.len());
    assert!(tail.contains("ssh-docker-flood-"), "{tail}");
    drop((reader, writer, guard));
}

#[tokio::test]
async fn dropping_unclosed_ssh_docker_guard_kills_and_reaps() {
    let (_reader, _writer, guard) =
        connect_fake("hang", "ssh+docker://host-a/dev-box", "default").await;
    let pid = child_pid(&guard).await;
    let start = std::time::Instant::now();
    drop(guard);
    deadline_wait(move || reaped(pid)).await;
    assert!(
        start.elapsed() < Duration::from_secs(2),
        "drop took {:?}",
        start.elapsed()
    );
}

#[tokio::test]
async fn cancelled_ssh_docker_close_kills_and_reaps_child() {
    let (_reader, writer, guard) =
        connect_fake("hang", "ssh+docker://host-a/dev-box", "default").await;
    let pid = child_pid(&guard).await;
    drop(writer);
    let mut close = Box::pin(guard.close());
    let early = tokio::time::timeout(Duration::from_millis(50), &mut close).await;
    assert!(early.is_err(), "hang child ignores stdin EOF until timeout");
    drop(close);
    deadline_wait(move || reaped(pid)).await;
}

#[tokio::test]
async fn missing_ssh_binary_is_a_spawn_error() {
    fixtures();
    let scratch = TestDir::new("hct-sd-missing");
    let missing = scratch.join("ssh");
    let err = transport::connect(
        &ssh_docker_endpoint("ssh+docker://host-a/dev-box", "default"),
        Some(missing.as_os_str()),
    )
    .await
    .unwrap_err();
    let Error::Spawn { program, .. } = err else {
        panic!("expected Spawn, got {err:?}");
    };
    assert!(program.contains("ssh"), "{program}");
}

#[test]
fn ssh_docker_exit_message_formatting() {
    use std::os::unix::process::ExitStatusExt;
    let status = std::process::ExitStatus::from_raw(255 << 8);
    let err = Error::Exit {
        kind: ExitKind::SshDocker,
        target: "alice@host-a:2222/dev-box".into(),
        status,
        stderr_tail: "\n  Permission denied \n".into(),
    };
    assert_eq!(
        err.to_string(),
        format!("ssh+docker on alice@host-a:2222/dev-box exited with {status}: Permission denied")
    );

    let blank = Error::Exit {
        kind: ExitKind::SshDocker,
        target: "host-a/dev-box".into(),
        status,
        stderr_tail: "  \n\t ".into(),
    };
    assert_eq!(
        blank.to_string(),
        format!("ssh+docker on host-a/dev-box exited with {status}")
    );
}
