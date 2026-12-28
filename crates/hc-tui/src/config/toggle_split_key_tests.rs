use super::tests::load_text;
use crate::input::{KeybindAction, KeybindMatch, resolve_prefix_binding, terminal_key_of};
use crate::raw_events::parse_terminal_key_sequence;

fn prefix_action(text: &str, sequence: &str) -> Option<KeybindAction> {
    let (live, diagnostics) = load_text(text)
        .config
        .live_keybinds_with_diagnostics()
        .unwrap();
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    let key = terminal_key_of(&parse_terminal_key_sequence(sequence).unwrap());
    match resolve_prefix_binding(&live.keybinds, &key)? {
        KeybindMatch::Action(action) => Some(action),
        KeybindMatch::Command(_) => None,
    }
}

#[test]
fn the_split_toggle_is_unbound_by_default() {
    let (live, _) = load_text("")
        .config
        .live_keybinds_with_diagnostics()
        .unwrap();
    assert!(live.keybinds.toggle_split_direction.bindings.is_empty());
    for sequence in ["_", "V"] {
        assert_eq!(prefix_action("", sequence), None, "{sequence:?}");
    }
}

#[test]
fn a_configured_key_toggles_the_split() {
    let text = "[keys]\ntoggle_split_direction = \"prefix+f\"\n";
    assert_eq!(
        prefix_action(text, "f"),
        Some(KeybindAction::ToggleSplitDirection)
    );
}
