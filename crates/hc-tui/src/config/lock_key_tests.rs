//! hc-tui only: the `keys.toggle_lock` binding, `prefix+ctrl+g` by default.
use super::tests::load_text;
use crate::config::Keybinds;

fn keybinds(text: &str) -> (Keybinds, Vec<String>) {
    let (live, diagnostics) = load_text(text)
        .config
        .live_keybinds_with_diagnostics()
        .unwrap();
    (live.keybinds, diagnostics)
}

fn lock_labels(text: &str) -> (Option<String>, Option<String>) {
    let (keybinds, diagnostics) = keybinds(text);
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    let lock = keybinds.toggle_lock;
    (lock.label(), lock.unlock_label())
}

#[test]
fn a_prefix_binding_unlocks_with_its_key_alone_and_a_direct_one_with_itself() {
    let labels = |lock: &str, unlock: &str| (Some(lock.to_owned()), Some(unlock.to_owned()));
    assert_eq!(lock_labels(""), labels("prefix+ctrl+g", "ctrl+g"));
    for key in ["ctrl+g", "ctrl+shift+g", "f12"] {
        let text = format!("[keys]\ntoggle_lock = \"{key}\"\n");
        assert_eq!(lock_labels(&text), labels(key, key));
    }
    assert_eq!(
        lock_labels("[keys]\ntoggle_lock = [\"prefix+ctrl+g\", \"ctrl+g\", \"prefix+f9\"]\n"),
        labels("prefix+ctrl+g / ctrl+g / prefix+f9", "ctrl+g / f9")
    );
}

#[test]
fn an_empty_binding_turns_the_lock_off() {
    for value in ["[]", "\"\""] {
        let text = format!("[keys]\ntoggle_lock = {value}\n");
        assert_eq!(lock_labels(&text), (None, None));
    }
}

#[test]
fn a_prefix_key_the_program_needs_while_locked_is_refused() {
    for key in ["l", "shift+l", "space", "enter", "esc", "tab", "up"] {
        let (keybinds, diagnostics) =
            keybinds(&format!("[keys]\ntoggle_lock = \"prefix+{key}\"\n"));
        assert!(keybinds.toggle_lock.bindings.is_empty(), "{key}");
        assert_eq!(diagnostics.len(), 1, "{key}: {diagnostics:?}");
        assert!(
            diagnostics[0].contains("keys.toggle_lock"),
            "{diagnostics:?}"
        );
        // The refused binding claims nothing: `prefix+l` still moves focus.
        assert_eq!(
            keybinds.focus_pane_right.label().as_deref(),
            Some("prefix+l")
        );
    }
}

#[test]
fn a_user_binding_on_the_default_chord_wins() {
    let (keybinds, diagnostics) = keybinds("[keys]\nzoom = \"prefix+ctrl+g\"\n");
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    assert!(keybinds.toggle_lock.bindings.is_empty());
    assert_eq!(keybinds.zoom.label().as_deref(), Some("prefix+ctrl+g"));
}
