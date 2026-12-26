//! hc-tui only: `zoom` on a `[[keys.command]]` entry with `type = "pane"`.
use super::tests::load_text;

/// `zoom` of the one command configured with `lines`, and the diagnostics.
fn command_zoom(lines: &str) -> (bool, Vec<String>) {
    let text = format!("[[keys.command]]\nkey = \"alt+a\"\ncommand = \"my-tool\"\n{lines}");
    let loaded = load_text(&text);
    let (live, diagnostics) = loaded.config.live_keybinds_with_diagnostics().unwrap();
    assert_eq!(live.keybinds.custom_commands.len(), 1);
    (live.keybinds.custom_commands[0].zoom, diagnostics)
}

#[test]
fn a_pane_command_zooms_unless_told_not_to() {
    for (lines, zoom) in [
        ("type = \"pane\"\n", true),
        ("type = \"pane\"\nzoom = true\n", true),
        ("type = \"pane\"\nzoom = false\n", false),
    ] {
        assert_eq!(command_zoom(lines), (zoom, Vec::new()), "{lines}");
    }
}

#[test]
fn zoom_on_any_other_command_is_ignored_with_a_diagnostic() {
    for kind in ["shell", "popup", "plugin_action"] {
        for zoom in [true, false] {
            let (resolved, diagnostics) =
                command_zoom(&format!("type = \"{kind}\"\nzoom = {zoom}\n"));
            assert!(resolved, "{kind} ignores the value");
            assert_eq!(
                diagnostics,
                ["zoom on non-pane custom command: keys.command[0]; ignoring zoom"],
                "{kind}"
            );
        }
    }
}
