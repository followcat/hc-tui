//! `keys.toggle_lock`: what locks and unlocks the keyboard, and what the
//! program receives meanwhile.
use super::*;
use hc_vt::{Action, Key, Mods};

pub(super) fn live_with_lock(key: &str) -> crate::config::LiveKeybindConfig {
    let config: crate::config::Config =
        toml::from_str(&format!("[keys]\ntoggle_lock = \"{key}\"\n")).unwrap();
    config.live_keybinds()
}

fn app_with_program() -> App {
    let mut app = app_with_spaces(&[("t1", "work")]);
    app.open_attach = Arc::new(|_| Box::pin(std::future::pending()));
    app.pane = pane::Pane::new(app.pane_tx.clone(), app.open_attach.clone());
    app.focused = Some("t1".into());
    app.refresh_projection();
    app.sync_target();
    app
}

fn key(app: &mut App, key: Key, mods: Mods, action: Action) {
    app.on_input(UiEvent::Key(term_key(key, mods, action)), 120);
}

/// Presses and releases Ctrl+`c`.
fn ctrl(app: &mut App, c: char) {
    key(app, Key::Char(c), Mods::CTRL, Action::Press);
    key(app, Key::Char(c), Mods::CTRL, Action::Release);
}

fn sent(app: &App) -> usize {
    app.pane.input_backlog().0
}

fn screen(app: &mut App) -> String {
    screen_lines(&draw_to(app, 120, 40)).join("\n")
}

#[tokio::test]
async fn ctrl_g_belongs_to_the_program_until_the_prefix_locks() {
    let mut app = app_with_program();
    key(&mut app, Key::Char('g'), Mods::CTRL, Action::Press);
    assert!(!app.keyboard_locked);
    assert_eq!(sent(&app), 1);
    key(&mut app, Key::Char('g'), Mods::CTRL, Action::Release);

    let before = sent(&app);
    ctrl(&mut app, 'b');
    ctrl(&mut app, 'g');
    assert!(app.keyboard_locked);
    assert_eq!(sent(&app), before, "the chord stays out of the program");
}

#[tokio::test]
async fn a_locked_prefix_is_typed_at_once_and_the_key_alone_unlocks() {
    let mut app = app_with_program();
    ctrl(&mut app, 'b');
    ctrl(&mut app, 'g');
    assert!(screen(&mut app).contains(" LOCKED  ctrl+g unlock"));

    let before = sent(&app);
    key(&mut app, Key::Char('b'), Mods::CTRL, Action::Press);
    assert_eq!(sent(&app), before + 1, "the prefix is not held back");
    assert!(!app.prefix.armed());
    key(&mut app, Key::Char('b'), Mods::CTRL, Action::Release);

    let before = sent(&app);
    ctrl(&mut app, 'g');
    assert!(!app.keyboard_locked);
    assert_eq!(
        sent(&app),
        before,
        "the unlock key stays out of the program"
    );
    assert!(!screen(&mut app).contains("LOCKED"));
}

#[tokio::test]
async fn holding_the_key_toggles_once_and_types_nothing() {
    let mut app = app_with_program();
    ctrl(&mut app, 'b');
    for locked in [true, false] {
        let before = sent(&app);
        key(&mut app, Key::Char('g'), Mods::CTRL, Action::Press);
        assert_eq!(app.keyboard_locked, locked);
        for _ in 0..3 {
            key(&mut app, Key::Char('g'), Mods::CTRL, Action::Repeat);
        }
        assert_eq!(app.keyboard_locked, locked);
        key(&mut app, Key::Char('g'), Mods::CTRL, Action::Release);
        assert_eq!(sent(&app), before);
    }
}

#[tokio::test]
async fn a_direct_key_locks_and_unlocks_and_leaves_ctrl_g_alone() {
    let mut app = app_with_program();
    app.live = live_with_lock("f12");
    for locked in [true, false] {
        key(&mut app, Key::F(12), Mods::NONE, Action::Press);
        key(&mut app, Key::F(12), Mods::NONE, Action::Release);
        assert_eq!(app.keyboard_locked, locked);
        assert_eq!(screen(&mut app).contains(" LOCKED  f12 unlock"), locked);
        let before = sent(&app);
        key(&mut app, Key::Char('g'), Mods::CTRL, Action::Press);
        assert_eq!(app.keyboard_locked, locked);
        assert_eq!(sent(&app), before + 1);
        key(&mut app, Key::Char('g'), Mods::CTRL, Action::Release);
    }
}

#[tokio::test]
async fn a_direct_lock_key_leaves_its_prefix_chord_to_another_action() {
    let mut app = app_with_program();
    let config: crate::config::Config =
        toml::from_str("[keys]\ntoggle_lock = \"ctrl+g\"\nhelp = \"prefix+ctrl+g\"\n").unwrap();
    app.live = config.live_keybinds();
    ctrl(&mut app, 'b');
    ctrl(&mut app, 'g');
    assert!(app.help);
    assert!(!app.keyboard_locked);
}

#[tokio::test]
async fn reloading_without_a_lock_key_unlocks() {
    let mut app = app_with_program();
    let root = crate::test_support::TestDir::new("hctui-lock-reload");
    app.shell.local_config_path = root.join("config.toml");
    let mut reload = |text: &str| {
        std::fs::write(&app.shell.local_config_path, text).unwrap();
        app.keyboard_locked = true;
        app.on_action(crate::input::KeybindAction::ReloadConfig, 120);
        app.keyboard_locked
    };
    assert!(reload("[keys]\ntoggle_lock = \"f12\"\n"));
    assert!(!reload("[keys]\ntoggle_lock = []\n"));
}
