//! `terminal.kitty_graphics`: off by default (hc-tui differs from herdr
//! 0.9.5 here until occlusion lands), with herdr's legacy alias.

use super::tests::load_text;

fn enabled(text: &str) -> bool {
    let loaded = load_text(text);
    assert!(loaded.diagnostics.is_empty(), "{:?}", loaded.diagnostics);
    loaded.config.kitty_graphics_enabled()
}

#[test]
fn kitty_graphics_is_off_unless_asked_for() {
    assert!(!enabled(""));
    assert!(!enabled("[ui]\nsidebar_width = 30\n"));
    assert!(enabled("[terminal]\nkitty_graphics = true\n"));
    assert!(!enabled("[terminal]\nkitty_graphics = false\n"));
}

#[test]
fn legacy_experimental_key_still_turns_it_on() {
    assert!(enabled("[experimental]\nkitty_graphics = true\n"));
}

#[test]
fn the_terminal_key_wins_over_the_legacy_one() {
    assert!(!enabled(
        "[terminal]\nkitty_graphics = false\n[experimental]\nkitty_graphics = true\n"
    ));
    assert!(enabled(
        "[terminal]\nkitty_graphics = true\n[experimental]\nkitty_graphics = false\n"
    ));
}

#[test]
fn herdr_only_terminal_keys_are_accepted_and_a_typo_is_flagged() {
    let text = "[terminal]\ndefault_shell = 'sh'\nshell_mode = 'login'\nnew_cwd = 'home'\n";
    assert!(load_text(text).diagnostics.is_empty());

    let loaded = load_text("[terminal]\nkitty_graphic = true\n");
    assert_eq!(
        loaded.diagnostics,
        ["unknown config key terminal.kitty_graphic; ignoring key"]
    );
}
