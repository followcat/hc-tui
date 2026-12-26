//! A twin continues a terminal's state without its history or pictures.

use hc_vt::{Action, Key, Vt, VtKeyEvent};

fn busy_vt() -> Vt {
    let mut vt = Vt::new(20, 4, 1 << 20);
    vt.enable_kitty_graphics().expect("kitty graphics");
    vt.feed(b"1\r\n2\r\n3\r\n4\r\n5\r\n6");
    vt.feed(b"\x1b_Ga=T,f=32,s=2,v=2,i=7,c=4,r=2,q=2;/wAA/wD/AP8AAP///////w==\x1b\\");
    vt.feed(b"\x1b[?1h\x1b[=31u\x1b[2;5H");
    vt
}

fn release_of_x(vt: &Vt) -> Vec<u8> {
    vt.key_event(&VtKeyEvent {
        action: Action::Release,
        key: Key::Char('x'),
        unshifted_codepoint: Some('x' as u32),
        ..VtKeyEvent::default()
    })
    .expect("an encoded release")
}

fn cursor_report(vt: &mut Vt) -> Vec<u8> {
    vt.take_replies().expect("replies");
    vt.feed(b"\x1b[6n");
    vt.take_replies().expect("replies")
}

#[test]
fn a_twin_has_the_modes_and_cursor_of_its_terminal() {
    let mut vt = busy_vt();
    let mut twin = vt.twin().unwrap();
    assert_eq!(release_of_x(&vt), b"\x1b[120;1:3u");
    assert_eq!(release_of_x(&twin), b"\x1b[120;1:3u");
    assert!(twin.mode(1).unwrap(), "cursor key mode");
    assert_eq!(cursor_report(&mut twin), b"\x1b[2;5R");
    assert_eq!(cursor_report(&mut vt), b"\x1b[2;5R");
}

#[test]
fn a_twin_keeps_grapheme_clusters_as_the_program_set_them() {
    let mut vt = busy_vt();
    assert!(vt.twin().unwrap().mode(2027).unwrap());
    vt.feed(b"\x1b[?2027l");
    assert!(!vt.twin().unwrap().mode(2027).unwrap());
}

#[test]
fn a_twin_has_no_history_and_no_pictures_and_leaves_its_terminal_alone() {
    let vt = busy_vt();
    let rows = vt.total_rows().unwrap();
    assert!(rows > 4);
    let twin = vt.twin().unwrap();
    assert_eq!(twin.total_rows().unwrap(), 4);
    assert!(twin.kitty_image_info(7).is_none());
    assert_eq!(vt.total_rows().unwrap(), rows);
    assert!(vt.kitty_image_info(7).is_some());
}

#[test]
fn a_twin_goes_its_own_way() {
    let vt = busy_vt();
    let mut twin = vt.twin().unwrap();
    twin.feed(b"\x1b[=0u");
    assert!(twin.keyboard_negotiated_nothing());
    assert!(!vt.keyboard_negotiated_nothing());
}

#[test]
fn a_half_received_sequence_has_no_twin() {
    let mut vt = busy_vt();
    vt.feed(b"\x1b[3");
    assert!(vt.twin().is_err());
    vt.feed(b"1m");
    assert!(vt.twin().is_ok());
}
