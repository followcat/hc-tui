use super::*;

async fn report_size(
    pane: &mut Pane,
    rx: &mut mpsc::Receiver<PaneEv>,
    core: &mut FakeCore,
    cols: u8,
) {
    core.send_stream(CH, Kind::Resize, &[cols, 0, 24, 0]).await;
    timeout(T, async {
        while !matches!(&pane.state, State::Live(live) if live.core_grid == (cols.into(), 24)) {
            step(pane, rx).await;
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn delayed_reports_during_local_resizes_do_not_flash_the_ownership_notice() {
    let (mut pane, mut rx, mut accept) = rig();
    pane.want(Some(spec(Role::Active)));
    let mut core = serve(&mut accept, true).await;
    step_until_live(&mut pane, &mut rx).await;
    paint(&mut pane, &mut rx, &mut core, b"ready").await;

    // The drag crosses the same size twice before the core reports catch up.
    for cols in [81, 82, 81] {
        pane.allocated(cols, 24);
        let resize = read_kind(&mut core, CH, Kind::Resize).await;
        assert_eq!(resize.payload.as_slice(), &[cols as u8, 0, 24, 0]);
        assert!(pane.notice().is_none());
    }
    // A slow remote round trip: reports arrive long after the requests.
    let slow = Instant::now() + std::time::Duration::from_millis(500);
    assert!(!pane.fire_retry(slow));
    assert!(pane.notice().is_none());
    for cols in [81, 82, 81] {
        report_size(&mut pane, &mut rx, &mut core, cols).await;
        assert!(pane.notice().is_none());
    }
    assert!(
        pane.next_wake().is_none(),
        "every echo arrived: no backstop wake"
    );
}

#[tokio::test]
async fn a_foreign_grid_after_our_echo_offers_control_at_once() {
    let (mut pane, mut rx, mut accept) = rig();
    pane.want(Some(spec(Role::Active)));
    let mut core = serve(&mut accept, true).await;
    step_until_live(&mut pane, &mut rx).await;
    paint(&mut pane, &mut rx, &mut core, b"ready").await;
    pane.allocated(81, 24);
    read_kind(&mut core, CH, Kind::Resize).await;
    report_size(&mut pane, &mut rx, &mut core, 81).await;
    assert!(pane.notice().is_none());
    report_size(&mut pane, &mut rx, &mut core, 90).await;
    assert!(pane.notice().is_some_and(|notice| notice.take_control));
    assert!(pane.next_wake().is_none());
}

#[tokio::test]
async fn a_foreign_grid_during_our_resizes_waits_for_our_echoes() {
    let (mut pane, mut rx, mut accept) = rig();
    pane.want(Some(spec(Role::Active)));
    let mut core = serve(&mut accept, true).await;
    step_until_live(&mut pane, &mut rx).await;
    paint(&mut pane, &mut rx, &mut core, b"ready").await;
    for cols in [81, 82] {
        pane.allocated(cols, 24);
        read_kind(&mut core, CH, Kind::Resize).await;
    }
    report_size(&mut pane, &mut rx, &mut core, 90).await;
    assert!(pane.notice().is_none(), "our requests are still in flight");
    report_size(&mut pane, &mut rx, &mut core, 82).await;
    assert!(pane.notice().is_none());
    report_size(&mut pane, &mut rx, &mut core, 90).await;
    assert!(pane.notice().is_some_and(|notice| notice.take_control));
}

#[tokio::test]
async fn a_missing_echo_offers_control_at_the_backstop() {
    let (mut pane, mut rx, mut accept) = rig();
    pane.want(Some(spec(Role::Active)));
    let mut core = serve(&mut accept, true).await;
    step_until_live(&mut pane, &mut rx).await;
    paint(&mut pane, &mut rx, &mut core, b"ready").await;
    pane.allocated(81, 24);
    read_kind(&mut core, CH, Kind::Resize).await;
    let due = pane.next_wake().expect("echo backstop armed");
    assert!(!pane.fire_retry(due - std::time::Duration::from_millis(1)));
    assert!(pane.notice().is_none());
    assert!(
        pane.fire_retry(due),
        "redraw even without another core event"
    );
    assert!(pane.notice().is_some_and(|notice| notice.take_control));
    assert!(pane.next_wake().is_none(), "the backstop is one-shot");
    report_size(&mut pane, &mut rx, &mut core, 81).await;
    assert!(pane.notice().is_none());
}

#[tokio::test]
async fn a_stale_inventory_grid_after_a_claiming_attach_does_not_flash_the_notice() {
    // A switch opens a fresh attach at our allocation. The core applies the
    // claim before it replies, but the inventory still shows the old grid
    // until its size event arrives.
    let (mut pane, mut rx, mut accept) = rig();
    pane.allocated(100, 30);
    pane.want(Some(spec(Role::Active)));
    pane.on_view(&live_view(80, 24));
    let (mut core, _params) = timeout(T, accept.recv()).await.unwrap().unwrap();
    let mut terminal = testcore::minimal_terminal();
    terminal["cols"] = json!(100);
    terminal["rows"] = json!(30);
    core.serve_attach(testcore::attach_result(CH, terminal, false))
        .await;
    step_until_live(&mut pane, &mut rx).await;
    paint(&mut pane, &mut rx, &mut core, b"ready").await;
    assert!(pane.notice().is_none());
    pane.on_view(&live_view(80, 24));
    assert!(pane.notice().is_none(), "the old grid predates our claim");
    pane.on_view(&live_view(100, 30));
    assert!(pane.notice().is_none());
    assert!(pane.next_wake().is_none(), "the claim's echo arrived");
    pane.on_view(&live_view(90, 30));
    assert!(pane.notice().is_some_and(|notice| notice.take_control));
}

#[tokio::test]
async fn a_relayed_reply_that_predates_our_claim_does_not_flash_the_notice() {
    // A remote terminal: the reply still carries the old grid while the
    // claim travels. The allocation settles back to that grid during the
    // attach, so the late report of the claim is ours, not another viewer's.
    let (mut pane, mut rx, mut accept) = rig();
    pane.allocated(100, 30);
    pane.want(Some(spec(Role::Active)));
    pane.on_view(&live_view(80, 24));
    pane.allocated(80, 24);
    let (mut core, params) = timeout(T, accept.recv()).await.unwrap().unwrap();
    assert_eq!((params.cols, params.rows), (100, 30));
    core.serve_attach(testcore::attach_result(
        CH,
        testcore::minimal_terminal(),
        false,
    ))
    .await;
    step_until_live(&mut pane, &mut rx).await;
    paint(&mut pane, &mut rx, &mut core, b"ready").await;
    let resize = read_kind(&mut core, CH, Kind::Resize).await;
    assert_eq!(resize.payload, [80, 0, 24, 0]);
    pane.on_view(&live_view(100, 30));
    assert!(pane.notice().is_none(), "the claim's late report is ours");
    pane.on_view(&live_view(80, 24));
    assert!(pane.notice().is_none());
    assert!(pane.next_wake().is_none(), "every report arrived");
}
