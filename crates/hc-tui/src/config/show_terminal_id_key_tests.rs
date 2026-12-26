//! hc-tui only: the `[ui] show_terminal_id` key, off by default and live-reloaded.
use super::tests::load_text;

#[test]
fn show_terminal_id_defaults_off_and_parses_cleanly() {
    let def = load_text("");
    assert!(def.diagnostics.is_empty(), "{:?}", def.diagnostics);
    assert!(!def.config.ui.show_terminal_id);
    let default_shell = crate::chrome::ClientShellConfig::from_config(
        &def.config,
        None,
        None,
        std::path::PathBuf::new(),
    );
    assert!(!default_shell.show_terminal_id);

    let on = load_text("[ui]\nshow_terminal_id = true\n");
    assert!(on.diagnostics.is_empty(), "{:?}", on.diagnostics);
    assert!(on.config.ui.show_terminal_id);
    let shell = crate::chrome::ClientShellConfig::from_config(
        &on.config,
        None,
        None,
        std::path::PathBuf::new(),
    );
    assert!(shell.show_terminal_id);
}

#[test]
fn show_terminal_id_live_reloads_through_load_live() {
    let dir = crate::test_support::TestDir::new("hctui-show-terminal-id-live");
    let cfg = dir.join("config.toml");

    std::fs::write(&cfg, "[ui]\nshow_terminal_id = true\n").unwrap();
    let enabled = super::load_live(&cfg).expect("live load enabled");
    assert!(enabled.diagnostics.is_empty(), "{:?}", enabled.diagnostics);
    assert!(enabled.invalid_sections.is_empty());
    assert!(enabled.config.ui.show_terminal_id);

    std::fs::write(&cfg, "[ui]\nshow_terminal_id = false\n").unwrap();
    let disabled = super::load_live(&cfg).expect("live load disabled");
    assert!(
        disabled.diagnostics.is_empty(),
        "{:?}",
        disabled.diagnostics
    );
    assert!(disabled.invalid_sections.is_empty());
    assert!(!disabled.config.ui.show_terminal_id);
}
