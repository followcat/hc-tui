//! Text committed by an input method comes without any key event, so no
//! release ever follows it. It must not count as a held key: a pane left
//! with one keeps its old wire open.

use super::pane_cache::{drive_until, next_attach, serve, visit, with_openers};
use super::*;
use crate::testcore;
use hc_proto::frame::Kind;

/// `key` typed on a host that sends plain text for it.
fn typed(key: char) -> input::TerminalKey {
    input::TerminalKey::new(hc_vt::KeyInput {
        key: hc_vt::Key::Char(key),
        mods: hc_vt::Mods::default(),
        action: hc_vt::Action::Press,
    })
    .with_text_commit()
    .with_vt_bytes(key.to_string().into_bytes())
}

/// A key report as the host's bytes decode to it.
fn reported(sequence: &str) -> input::TerminalKey {
    crate::raw_events::parse_terminal_key_sequence(sequence)
        .unwrap()
        .with_vt_bytes(sequence.as_bytes().to_vec())
}

/// t1 has the focus, its program asked for all kitty key flags, and `press`
/// went into it.
async fn pane_with_press(
    press: input::TerminalKey,
) -> (
    App,
    mpsc::Receiver<(testcore::FakeCore, hc_proto::terminal::AttachParams)>,
    testcore::FakeCore,
) {
    let mut app = app_with(&["t1", "t2"]);
    app.host_reports_key_releases = true;
    let mut requests = with_openers(&mut app);
    visit(&mut app, "t1");
    let (core, params) = next_attach(&mut app, &mut requests).await;
    let mut core = serve(core, &params, 1).await;
    core.send_stream(1, Kind::Data, b"\x1b[?9001l\x1b[=31uready")
        .await;
    drive_until(&mut app, |app| {
        app.pane
            .vt_ref()
            .is_some_and(|vt| !vt.keyboard_negotiated_nothing())
    })
    .await;
    app.on_key(press, 80);
    (app, requests, core)
}

/// What the program got from the wire until it closed.
async fn data_until_close(core: &mut testcore::FakeCore) -> Vec<u8> {
    let mut data = Vec::new();
    tokio::time::timeout(testcore::DEADLINE, async {
        loop {
            let frame = core.read_stream(1).await;
            match frame.kind {
                Kind::Data => data.extend_from_slice(&frame.payload),
                Kind::Close => break,
                _ => {}
            }
        }
    })
    .await
    .expect("the old wire closes");
    data
}

#[tokio::test]
async fn input_method_text_leaves_no_key_held() {
    for (text, delivered) in [
        // U+4F60, a Chinese character, as plain bytes.
        (typed('\u{4f60}'), "\x1b[20320;;20320u"),
        // Key code 0: what kitty sends for it while reporting all keys.
        (reported("\x1b[0;;20320:22909u"), "\u{4f60}\u{597d}"),
        (reported("\x1b[0;;97u"), "a"),
    ] {
        let (mut app, _requests, mut original) = pane_with_press(text).await;
        assert_eq!(app.pane_leases.len(), 0, "{delivered:?} is no key");
        let wire = app.pane.generation();
        visit(&mut app, "t2");
        assert!(!app.pane.parked_has(wire), "nothing is owed");
        assert_eq!(
            String::from_utf8(data_until_close(&mut original).await).unwrap(),
            delivered,
            "delivered once, with no invented release"
        );
    }
}

#[tokio::test]
async fn a_typed_letter_still_owes_its_release() {
    // An ASCII letter and U+00E9, which a key of a French layout types.
    for letter in ['x', '\u{e9}'] {
        let (mut app, _requests, _original) = pane_with_press(typed(letter)).await;
        let wire = app.pane.generation();
        visit(&mut app, "t2");
        assert!(app.pane.parked_has(wire), "{letter:?}");
    }
}

#[test]
fn chords_near_key_code_zero_are_keys() {
    // Ctrl+Space as a control byte and as a report, Ctrl+@, and a NUL in the
    // `modifyOtherKeys` form: none carries text.
    for sequence in ["\0", "\x1b[32;5u", "\x1b[64;5u", "\x1b[27;5;0~"] {
        assert!(!reported(sequence).is_input_method_text(), "{sequence:?}");
    }
}
