//! Core-drift notice layout, transient notice lifecycle, and drifted notice
//! precedence tests for `Endpoint::SshDocker`.

use std::sync::Arc;
use std::time::Duration;

use hc_proto::frame::Kind;
use hc_proto::watch::Link;
use tokio::sync::mpsc;

use super::ssh_docker_endpoint::{buffer_text, env_with, sd_ep};
use super::*;
use crate::cli_endpoint::apply_endpoint_app;

#[tokio::test]
async fn drift_notice_renders_untruncated_at_40_64_and_80_columns() {
    let ep = sd_ep("ssh+docker://host-a/dev-box", "default");
    ep.core_pin().unwrap().verify("core-1").unwrap();
    assert!(ep.core_pin().unwrap().verify("core-2").is_err());

    let mut app = app_with(&["t1"]);
    apply_endpoint_app(&mut app, &ep, &env_with(&[]));

    // Mobile widths (40 and 64): 1-row banner shows action-first title untruncated
    // with no " · " body tail.
    for width in [40u16, 64] {
        let frame = buffer_text(draw_to(&mut app, width, 24).buffer());
        let banner_row = frame
            .lines()
            .find(|line| line.contains("Core changed — restart hc-tui"))
            .unwrap_or_else(|| panic!("width {width}: missing untruncated drift title:\n{frame}"));
        assert!(
            !banner_row.contains(" · "),
            "width {width}: mobile drift banner must omit body tail, got {banner_row:?}"
        );
        assert!(
            !frame.contains("Restart hc-tui to connect to the new core."),
            "width {width}: mobile banner must not duplicate body:\n{frame}"
        );
    }

    // Desktop width (80): card renders both title and body completely untruncated.
    let desktop = buffer_text(draw_to(&mut app, 80, 24).buffer());
    assert!(
        desktop.contains("Core changed — restart hc-tui"),
        "width 80: missing untruncated drift title:\n{desktop}"
    );
    assert!(
        desktop.contains("Restart hc-tui to connect to the new core."),
        "width 80: missing untruncated drift body:\n{desktop}"
    );
}

#[tokio::test]
async fn drifted_transient_notice_lifecycle_and_update_toast_protection() {
    let ep = sd_ep("ssh+docker://host-a/dev-box", "default");
    ep.core_pin().unwrap().verify("core-1").unwrap();
    assert!(ep.core_pin().unwrap().verify("core-2").is_err());

    let mut app = app_with(&["t1"]);
    apply_endpoint_app(&mut app, &ep, &env_with(&[]));

    // 1. Transient input rejection renders above CORE_DRIFT immediately.
    app.reject_input("Key rejected");
    let first_deadline = app.notice.as_ref().expect("transient notice").deadline;
    let shown = buffer_text(draw_to(&mut app, 80, 24).buffer());
    assert!(shown.contains("Input rejected"), "{shown}");
    assert!(shown.contains("Key rejected"), "{shown}");

    // 2. Repeated identical rejection within 3s does NOT extend the deadline.
    tokio::time::sleep(Duration::from_millis(15)).await;
    app.reject_input("Key rejected");
    assert_eq!(
        app.notice.as_ref().unwrap().deadline,
        first_deadline,
        "identical transient notice must not extend its 3s deadline"
    );

    // 3. Passive update toast arriving while drifted + transient notice active
    //    neither overwrites the transient notice nor marks seen_toast_version.
    app.update_latest = Some("9.9.9".into());
    app.maybe_toast_update();
    app.show_update_toast("Update available", "v9.9.9");
    assert_eq!(app.notice.as_ref().unwrap().title, "Input rejected");
    assert_eq!(app.update_state.seen_toast_version, None);

    // 4. Distinct error replaces the transient notice (latest-notice-wins).
    app.show_notice("Restart required", "Remote core changed; restart hc-tui.");
    let replaced_deadline = app.notice.as_ref().unwrap().deadline;
    let replaced = buffer_text(draw_to(&mut app, 80, 24).buffer());
    assert!(replaced.contains("Restart required"), "{replaced}");

    // 5. Expiring past 3s automatically restores CORE_DRIFT.
    assert!(app.expire_notice(replaced_deadline + Duration::from_millis(1)));
    assert!(app.notice.is_none());
    let restored = buffer_text(draw_to(&mut app, 80, 24).buffer());
    assert!(
        restored.contains("Core changed — restart hc-tui"),
        "{restored}"
    );

    // 6. Passive update toast arriving while drifted (with no active transient notice)
    //    neither masks CORE_DRIFT nor marks seen_toast_version.
    app.maybe_toast_update();
    app.show_update_toast("Update available", "v9.9.9");
    assert!(app.notice.is_none());
    assert_eq!(app.update_state.seen_toast_version, None);
    let still_drift = buffer_text(draw_to(&mut app, 80, 24).buffer());
    assert!(
        still_drift.contains("Core changed — restart hc-tui"),
        "{still_drift}"
    );

    // 7. A subsequent rejection after CORE_DRIFT returns shows a fresh 3s notice
    //    and restores CORE_DRIFT again upon expiry.
    app.reject_input("Key rejected");
    let second_deadline = app
        .notice
        .as_ref()
        .expect("fresh transient notice")
        .deadline;
    let again = buffer_text(draw_to(&mut app, 80, 24).buffer());
    assert!(again.contains("Input rejected"), "{again}");
    assert!(app.expire_notice(second_deadline + Duration::from_millis(1)));
    let restored_again = buffer_text(draw_to(&mut app, 80, 24).buffer());
    assert!(
        restored_again.contains("Core changed — restart hc-tui"),
        "{restored_again}"
    );

    // 8. Pin-already-latched race: CorePin latches drift BEFORE App processes its
    //    watch notification while a transient notice is active. `maybe_toast_update`
    //    and `show_update_toast` synchronize drift immediately, leaving the transient
    //    notice intact and `seen_toast_version` unset.
    let ep_race = sd_ep("ssh+docker://host-a/dev-box", "default");
    ep_race.core_pin().unwrap().verify("core-1").unwrap();
    let mut race_app = app_with(&["t1"]);
    apply_endpoint_app(&mut race_app, &ep_race, &env_with(&[]));
    race_app.reject_input("Key rejected");
    race_app.update_latest = Some("9.9.9".into());
    assert!(race_app.core_drift.is_none());

    // Latch drift on CorePin without running App's drift watch arm.
    assert!(ep_race.core_pin().unwrap().verify("core-2").is_err());
    race_app.maybe_toast_update();
    assert!(!race_app.show_update_toast("Update available", "v9.9.9"));
    assert!(race_app.core_drift.is_some());
    assert_eq!(race_app.notice.as_ref().unwrap().title, "Input rejected");
    assert_eq!(race_app.update_state.seen_toast_version, None);
}

#[tokio::test]
async fn drifted_supersedes_unbounded_pane_and_offline_notices_while_non_drift_preserves_order() {
    // Build a live pane attached to a scripted FakeCore so we can trigger a real
    // `Terminal size` (take_control = true) mismatch notice.
    let mut app = app_with(&["t1"]);
    let mut requests = super::pane_cache::with_openers(&mut app);
    super::pane_cache::visit(&mut app, "t1");
    let _ = draw_to(&mut app, 100, 30);

    let (core, params) = super::pane_cache::next_attach(&mut app, &mut requests).await;
    let mut core = super::pane_cache::serve(core, &params, 1).await;
    // Complete first paint, then send a foreign smaller grid so `pane.notice()`
    // reports `"Terminal size"` with `take_control == true`.
    core.send_stream(1, Kind::Data, b"\x1b[?9001lready").await;
    super::pane_cache::drive_until(&mut app, |app| app.pane.has_fresh_paint()).await;
    core.send_stream(1, Kind::Resize, &[40, 0, 12, 0]).await;
    super::pane_cache::drive_until(&mut app, |app| {
        app.pane
            .notice()
            .is_some_and(|n| n.title == "Terminal size" && n.take_control)
    })
    .await;

    // 1. Non-drifted baseline: `Terminal size` shows and arms `take_control_hit`.
    let size_frame = buffer_text(draw_to(&mut app, 100, 30).buffer());
    assert!(size_frame.contains("Terminal size"), "{size_frame}");
    assert_ne!(app.take_control_hit, ratatui::layout::Rect::default());

    // 2. Non-drifted regression: `maybe_toast_update` still displays the update toast
    //    ahead of `Terminal size` and persists `seen_toast_version`.
    app.update_latest = Some("9.9.9".into());
    app.maybe_toast_update();
    assert_eq!(
        app.update_state.seen_toast_version.as_deref(),
        Some("9.9.9")
    );
    let toast_frame = buffer_text(draw_to(&mut app, 100, 30).buffer());
    assert!(toast_frame.contains("9.9.9"), "{toast_frame}");
    assert_ne!(app.update_toast_hit, ratatui::layout::Rect::default());
    assert_eq!(app.take_control_hit, ratatui::layout::Rect::default());

    // 3. Once drifted, CORE_DRIFT supersedes an existing update toast AND
    //    `Terminal size` (with `take_control_hit` and `update_toast_hit` both empty).
    app.core_drift = Some(hc_proto::endpoint::CoreDrift {
        expected: "core-1".into(),
        actual: "core-2".into(),
    });
    let drift_over_size = buffer_text(draw_to(&mut app, 100, 30).buffer());
    assert!(
        drift_over_size.contains("Core changed — restart hc-tui"),
        "{drift_over_size}"
    );
    assert!(
        !drift_over_size.contains("Terminal size"),
        "{drift_over_size}"
    );
    assert_eq!(app.take_control_hit, ratatui::layout::Rect::default());
    assert_eq!(app.update_toast_hit, ratatui::layout::Rect::default());

    // Clear the stale update toast so pane/offline notices are directly tested against CORE_DRIFT.
    app.notice = None;

    // 4. Unbounded `Terminal error` does not mask CORE_DRIFT.
    app.pane.set_test_vt_broken(Some("vt broken"));
    assert_eq!(app.pane.notice().unwrap().title, "Terminal error");
    let drift_over_vt_err = buffer_text(draw_to(&mut app, 100, 30).buffer());
    assert!(
        drift_over_vt_err.contains("Core changed — restart hc-tui"),
        "{drift_over_vt_err}"
    );
    assert!(
        !drift_over_vt_err.contains("Terminal error"),
        "{drift_over_vt_err}"
    );
    app.pane.set_test_vt_broken(None);

    // 5. Unbounded `Input drain failed` does not mask CORE_DRIFT.
    app.pane.set_test_close_error(Some("drain timed out"));
    assert_eq!(app.pane.notice().unwrap().title, "Input drain failed");
    let drift_over_drain = buffer_text(draw_to(&mut app, 100, 30).buffer());
    assert!(
        drift_over_drain.contains("Core changed — restart hc-tui"),
        "{drift_over_drain}"
    );
    assert!(
        !drift_over_drain.contains("Input drain failed"),
        "{drift_over_drain}"
    );
    app.pane.set_test_close_error(None);

    // 6. Unbounded `State::Gone` and `offline` (`Link::Offline` / `Link::Stopped`)
    //    do not mask CORE_DRIFT.
    app.pane.park_permanent("remote core changed".into());
    assert_eq!(app.pane.notice().unwrap().title, "Terminal unavailable");
    app.view.link = Link::Offline {
        attempt: 1,
        error: "connection reset".into(),
    };
    let drift_over_gone = buffer_text(draw_to(&mut app, 100, 30).buffer());
    assert!(
        drift_over_gone.contains("Core changed — restart hc-tui"),
        "{drift_over_gone}"
    );
    assert!(
        !drift_over_gone.contains("Terminal unavailable")
            && !drift_over_gone.contains("Connection lost"),
        "{drift_over_gone}"
    );

    // 7. Unbounded `State::Down` does not mask CORE_DRIFT.
    let (ev_tx2, _ev_rx2) = mpsc::channel(16);
    app.pane = crate::app::pane::Pane::new(ev_tx2, Arc::new(|_| Box::pin(std::future::pending())));
    app.pane.want(Some(Spec {
        terminal: "t1".into(),
        role: Role::Active,
    }));
    let generation = app.pane.generation();
    app.pane.on_event(
        PaneEv::Failed {
            generation,
            why: "wire dropped".into(),
            permanent: false,
        },
        Instant::now(),
    );
    assert_eq!(app.pane.notice().unwrap().title, "Terminal disconnected");
    let drift_over_down = buffer_text(draw_to(&mut app, 100, 30).buffer());
    assert!(
        drift_over_down.contains("Core changed — restart hc-tui"),
        "{drift_over_down}"
    );
    assert!(
        !drift_over_down.contains("Terminal disconnected"),
        "{drift_over_down}"
    );
}
