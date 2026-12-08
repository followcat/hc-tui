//! Opt-in real-core PTY smoke: the actual `hc-tui` binary hosted in a
//! PTY against the core at `HC_TUI_TEST_CORE`, in a `ScratchCore`-style
//! isolated session. Assertions read the emulated screen (`hc-vt`), so
//! they hold on any generation-1 core — fork and official alike.
//!
//! Ignored by default: `cargo test` never touches a real core. Run
//! explicitly with
//!
//! ```sh
//! HC_TUI_TEST_CORE=$(command -v hc) \
//!     cargo test -p hc-tui --test real_core_smoke -- --ignored --test-threads=1
//! ```
//!
//! Covers: idle start, two terminals in the sidebar, attach + echo,
//! pane switching, tab and split creation, an OSC 7501 status word in
//! the sidebar, and a clean detach with restored terminal modes.

#![cfg(unix)]

#[path = "common/pty_io.rs"]
mod pty_io;
#[path = "../../hc-proto/tests/common/scratch.rs"]
mod scratch;

use pty_io::PtyIo;
use scratch::ScratchCore;

use hc_proto::client::Client;
use hc_proto::endpoint::Endpoint;
use hc_proto::terminal::{ListParams, ReadParams, RunParams};
use hc_vt::Vt;

use std::collections::BTreeMap;
use std::process::{Child, Command};
use std::time::{Duration, Instant};

/// Geometry big enough for sidebar plus a usable pane.
const COLS: u16 = 120;
const ROWS: u16 = 34;
/// Finite bound on any single real-core step.
const DEADLINE: Duration = Duration::from_secs(20);
/// Bounded kill/drain/reap timeout on Drop cleanup.
const KILL_REAP_TIMEOUT: Duration = Duration::from_secs(5);
/// Read pump cadence while waiting on a screen predicate.
const POLL: Duration = Duration::from_millis(40);

/// The `hc-tui` binary under test — cargo exports it for this target.
fn tui_bin() -> &'static str {
    env!("CARGO_BIN_EXE_hc-tui")
}

/// The environment `hc-tui` sees: the scratch fixture's own, nothing
/// inherited — a real user session can never leak in.
fn tui_env(scratch: &ScratchCore) -> Vec<(String, String)> {
    let root = |dir: &str| scratch.root.join(dir).to_string_lossy().into_owned();
    let Endpoint::Local(local) = &scratch.endpoint else {
        panic!("scratch endpoint is always local");
    };
    vec![
        ("PATH".into(), "/usr/bin:/bin".into()),
        ("LANG".into(), "C.UTF-8".into()),
        ("TERM".into(), "xterm-256color".into()),
        ("HOME".into(), root("home")),
        ("XDG_STATE_HOME".into(), root("state")),
        ("XDG_CONFIG_HOME".into(), root("config")),
        ("XDG_RUNTIME_DIR".into(), root("run")),
        ("HC_SESSION".into(), scratch.session.clone()),
        (
            "HC_SOCKET".into(),
            local.socket.to_string_lossy().into_owned(),
        ),
    ]
}

/// `hc-tui` hosted in a PTY: own session, controlling terminal, non-blocking
/// draining I/O, and bounded Drop cleanup so aborted tests never leak children.
struct Tui {
    io: PtyIo,
    child: Child,
}

impl Drop for Tui {
    fn drop(&mut self) {
        self.io
            .kill_drain_and_reap(&mut self.child, KILL_REAP_TIMEOUT);
    }
}

fn spawn_tui(scratch: &ScratchCore) -> Tui {
    let mut command = Command::new(tui_bin());
    command
        .env_clear()
        .envs(tui_env(scratch))
        .current_dir(&scratch.work);
    let (io, child) = PtyIo::spawn(COLS, ROWS, &mut command)
        .unwrap_or_else(|e| panic!("cannot spawn {}: {e}", tui_bin()));
    Tui { io, child }
}

impl Tui {
    /// Everything the child wrote since the last pump, fed to `vt`;
    /// replies the emulated terminal owes (queries, reports) go back via
    /// non-blocking buffered writes interleaved with master draining.
    fn pump(&self, vt: &mut Vt) {
        self.io.drain_with(|chunk| vt.feed(chunk));
        let replies = vt.take_replies().unwrap_or_default();
        let _ = self.io.flush_nonblocking(&replies);
        self.io.drain_with(|chunk| vt.feed(chunk));
    }

    /// Keystrokes for the TUI: plain text types through; chords are the
    /// prefix (Ctrl+B = `\x02`) plus the bound key.
    fn type_keys(&self, keys: &[u8]) {
        self.io
            .write_all_draining(keys, DEADLINE)
            .expect("pty write failed");
    }
}

/// The whole emulated screen as text rows.
fn screen(vt: &Vt) -> String {
    let (cols, rows) = vt.size().expect("vt size");
    (0..rows)
        .map(|row| vt.screen_row_text(row.into(), cols).unwrap_or_default())
        .collect::<Vec<_>>()
        .join("\n")
}

/// Pump until `pred` holds on the screen — bounded, always.
async fn until_screen(tui: &Tui, vt: &mut Vt, pred: impl Fn(&Vt) -> bool, what: &str) {
    let deadline = Instant::now() + DEADLINE;
    loop {
        tui.pump(vt);
        if pred(vt) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for {what}; screen was:\n{}",
            screen(vt)
        );
        tokio::time::sleep(POLL).await;
    }
}

async fn connect(scratch: &ScratchCore) -> Client {
    Client::connect(&scratch.endpoint, None::<&std::ffi::OsStr>)
        .await
        .expect("connect to scratch core")
}

/// `terminal.run` a named program under the scratch work directory —
/// one shared cwd keeps every agent in the same workspace and tab.
async fn run(scratch: &ScratchCore, client: &Client, name: &str, argv: Vec<String>) {
    client
        .terminal_run(RunParams {
            argv,
            name: Some(name.into()),
            cwd: Some(scratch.work.to_string_lossy().into_owned()),
            labels: BTreeMap::from([("herdr.seen".into(), "0".into())]),
            ..RunParams::default()
        })
        .await
        .unwrap_or_else(|e| panic!("terminal.run {name}: {e}"));
}

/// A shell that reports `state` once over OSC 7501, then stays — an
/// agent (`status.is_some()`) that still answers typed input.
fn reporter(state: &str) -> Vec<String> {
    vec![
        "sh".into(),
        "-c".into(),
        format!("printf '\\033]7501;state={state}\\033\\\\'; exec sh"),
    ]
}

/// Live terminal count the core reports.
async fn terminal_count(client: &Client) -> usize {
    client
        .terminal_list(ListParams::default())
        .await
        .expect("terminal.list")
        .terminals
        .len()
}

/// `terminal.read` for one terminal — just the text.
async fn read_text(client: &Client, terminal: &str) -> String {
    client
        .terminal_read(ReadParams {
            terminal: terminal.into(),
            lines: 50,
            caller: None,
        })
        .await
        .expect("terminal.read")
        .text
}

/// Pump for `dur` so the app can process keys and repaint.
async fn settle(tui: &Tui, vt: &mut Vt, dur: Duration) {
    let deadline = Instant::now() + dur;
    while Instant::now() < deadline {
        tui.pump(vt);
        tokio::time::sleep(POLL).await;
    }
}

/// Type `keys` at whichever pane is focused until `terminal.read` on
/// `names` reports `needle`, retyping while the attach may still be
/// opening. Returns the terminal that received the input.
async fn type_until_read(
    tui: &Tui,
    vt: &mut Vt,
    client: &Client,
    names: &[&str],
    keys: &[u8],
    needle: &str,
) -> String {
    let deadline = Instant::now() + DEADLINE;
    let mut typed = false;
    loop {
        if std::mem::replace(&mut typed, true) {
            tokio::time::sleep(POLL * 10).await;
        }
        tui.type_keys(keys);
        tui.pump(vt);
        let settle_deadline = (Instant::now() + Duration::from_millis(400)).min(deadline);
        loop {
            for name in names {
                if read_text(client, name).await.contains(needle) {
                    return (*name).to_owned();
                }
            }
            if Instant::now() >= settle_deadline {
                break;
            }
            tui.pump(vt);
            tokio::time::sleep(POLL).await;
        }
        assert!(
            Instant::now() < deadline,
            "typed marker {needle:?} never reached any terminal"
        );
    }
}

#[tokio::test]
#[ignore = "needs HC_TUI_TEST_CORE: a real pinned herdr-core binary"]
async fn real_core_smoke() {
    let scratch = ScratchCore::spawn().await;
    let client = connect(&scratch).await;
    let mut tui = spawn_tui(&scratch);
    let mut vt = Vt::new(COLS, ROWS, 4096);

    // 1. No terminals: the UI still renders — chrome, not an error.
    until_screen(
        &tui,
        &mut vt,
        |v| screen(v).contains("agents"),
        "initial UI render",
    )
    .await;

    // 2. Two shells: both names reach the sidebar.
    run(&scratch, &client, "smoke-a", reporter("idle")).await;
    run(&scratch, &client, "smoke-b", reporter("idle")).await;
    until_screen(
        &tui,
        &mut vt,
        |v| {
            let s = screen(v);
            s.contains("smoke-a") && s.contains("smoke-b")
        },
        "both terminals in the sidebar",
    )
    .await;

    // 3. Type at the focused pane: the marker lands in one of the two
    // shells; `terminal.read` on each name tells which.
    let first = type_until_read(
        &tui,
        &mut vt,
        &client,
        &["smoke-a", "smoke-b"],
        b"echo AAA1\r",
        "AAA1",
    )
    .await;
    let second = if first == "smoke-a" {
        "smoke-b"
    } else {
        "smoke-a"
    };
    until_screen(
        &tui,
        &mut vt,
        |v| screen(v).contains("AAA1"),
        "echo in pane",
    )
    .await;

    // 4. Cycle panes: the next marker must land in the other shell.
    tui.type_keys(b"\x02\x09"); // prefix+tab
    settle(&tui, &mut vt, Duration::from_millis(300)).await;
    let landed = type_until_read(
        &tui,
        &mut vt,
        &client,
        &["smoke-a", "smoke-b"],
        b"echo BBB2\r",
        "BBB2",
    )
    .await;
    assert_eq!(landed, second, "cycle did not move focus to the other pane");

    // 5. New tab (name prompt takes Enter) and a split each create a
    // fresh terminal on the core.
    tui.type_keys(b"\x02c\r"); // prefix+c, confirm the name
    let deadline = Instant::now() + DEADLINE;
    while terminal_count(&client).await < 3 {
        assert!(
            Instant::now() < deadline,
            "new tab never created a terminal; screen was:\n{}",
            screen(&vt)
        );
        tui.pump(&mut vt);
        tokio::time::sleep(POLL).await;
    }
    settle(&tui, &mut vt, Duration::from_millis(400)).await;
    tui.type_keys(b"\x02v"); // prefix+v
    let deadline = Instant::now() + DEADLINE;
    while terminal_count(&client).await < 4 {
        assert!(
            Instant::now() < deadline,
            "split never created a terminal; screen was:\n{}",
            screen(&vt)
        );
        tui.pump(&mut vt);
        tokio::time::sleep(POLL).await;
    }

    // 6. OSC 7501: the report's `app` field surfaces as the sidebar
    // label — `display_agent` replaces `name` on either core.
    run(
        &scratch,
        &client,
        "smoke-osc",
        reporter("working:app=smokeapp"),
    )
    .await;
    until_screen(
        &tui,
        &mut vt,
        |v| screen(v).contains("smokeapp"),
        "OSC 7501 status in the sidebar",
    )
    .await;

    // 7. Detach: clean exit while draining master output, restored modes.
    tui.type_keys(b"\x02q"); // prefix+q
    let deadline = Instant::now() + DEADLINE;
    let status = loop {
        if let Some(status) = tui
            .io
            .poll_exit_draining(&mut tui.child, &mut |chunk| vt.feed(chunk))
            .expect("poll_exit_draining")
        {
            break status;
        }
        assert!(
            Instant::now() < deadline,
            "hc-tui did not exit after detach"
        );
        tokio::time::sleep(POLL).await;
    };
    assert!(status.success(), "hc-tui exited with {status}");
    tui.io.assert_modes_restored();

    drop(client);
    drop(tui);
    scratch.finish().expect("scratch teardown");
}
