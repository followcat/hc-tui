use super::{sidebar_tab_rows::tab_rows_app, *};
use crate::{
    chrome::{ClientShellConfig, render::ShellHitMap, status::panel_contrast_fg},
    config::StatusIndicatorStyle,
};
use ratatui::{buffer::Buffer, layout::Rect};

fn tab_titles(app: &App, buf: &Buffer) -> Vec<String> {
    app.hit_map
        .tabs
        .iter()
        .map(|(rect, _)| {
            (rect.x..rect.right())
                .map(|x| buf[(x, rect.y)].symbol())
                .collect::<String>()
                .trim()
                .into()
        })
        .collect()
}

#[tokio::test]
async fn tab_status_indicators_use_each_tabs_status_and_sidebar_style() {
    let mut app = tab_rows_app(false);
    let before = draw_to(&mut app, 100, 24);
    assert_eq!(tab_titles(&app, before.buffer()), ["api", "web"]);

    let config =
        toml::from_str("[ui]\ntab_status_indicators = true\nstatus_indicators = 'symbols'\n")
            .unwrap();
    app.shell = ClientShellConfig::from_config(&config, None, None, Default::default());
    let after = draw_to(&mut app, 100, 24);
    let buf = after.buffer();
    // The workspace is blocked, but only the web tab inherits that status
    // from its blocked split; the api tab still shows Working.
    assert_eq!(tab_titles(&app, buf), ["◐ api", "× web"]);
    for ((rect, _), (icon, foreground, background)) in app.hit_map.tabs.iter().zip([
        (
            "◐",
            panel_contrast_fg(&app.shell.palette),
            app.shell.palette.accent,
        ),
        ("×", app.shell.palette.red, app.shell.palette.surface0),
    ]) {
        let cell = (rect.x..rect.right())
            .map(|x| &buf[(x, rect.y)])
            .find(|cell| cell.symbol() == icon)
            .unwrap();
        assert_eq!((cell.fg, cell.bg), (foreground, background));
    }

    app.shell.status_indicators = StatusIndicatorStyle::Dots;
    let dots = draw_to(&mut app, 100, 24);
    assert_eq!(tab_titles(&app, dots.buffer()), ["● api", "● web"]);

    app.focused = Some("t4".into());
    app.refresh_projection();
    let no_agent = draw_to(&mut app, 100, 24);
    assert_eq!(tab_titles(&app, no_agent.buffer()), ["main"]);
}

#[tokio::test]
async fn focused_tab_status_indicators_stay_legible_when_accent_matches_status_color() {
    let mut app = tab_rows_app(false);
    app.shell.tab_status_indicators = true;
    let palette = &mut app.shell.palette;
    palette.accent = palette.yellow;
    let (accent, surface, title_fg) =
        (palette.accent, palette.surface0, panel_contrast_fg(palette));

    for (mode, glyph, expected) in [
        (StatusIndicatorStyle::Symbols, "◐", (title_fg, accent)),
        (StatusIndicatorStyle::Dots, "●", (accent, surface)),
    ] {
        app.shell.status_indicators = mode;
        let screen = draw_to(&mut app, 100, 24);
        let (rect, _) = &app.hit_map.tabs[0];
        let cell = |symbol| {
            (rect.x..rect.right())
                .map(|x| &screen.buffer()[(x, rect.y)])
                .find(|cell| cell.symbol() == symbol)
                .unwrap()
        };
        let icon = cell(glyph);
        assert_eq!((icon.fg, icon.bg), expected, "{mode:?}");
        for symbol in [" ", "a", "p", "i"] {
            let title = cell(symbol);
            assert_eq!((title.fg, title.bg), (title_fg, accent), "{mode:?}");
        }
    }
}

#[tokio::test]
async fn tab_status_indicators_survive_clipping_in_the_scrolled_tab_strip() {
    let mut app = tab_rows_app(false);
    app.shell.tab_status_indicators = true;
    let mut snapshot = app.projection.snapshot.clone();
    let tab = snapshot
        .tabs
        .iter_mut()
        .find(|tab| tab.label == "web")
        .unwrap();
    tab.label = "長いタブタイトル".into();
    let blocked_tab_id = tab.tab_id.clone();
    let strip = Rect::new(0, 0, 17, 1);
    let mut buf = Buffer::empty(strip);
    let mut hits = ShellHitMap::default();
    crate::chrome::tabs::render_tab_bar(
        &mut buf, strip, &snapshot, &app.shell, &mut 1, &mut false, None, None, None, &mut hits,
    );
    assert_eq!(hits.tabs, [(Rect::new(3, 0, 8, 1), blocked_tab_id)]);
    assert_eq!(buf[(3, 0)].symbol(), "…");
    assert_eq!(buf[(4, 0)].symbol(), "×");
    assert_eq!(buf[(4, 0)].fg, app.shell.palette.red);
    assert_eq!(buf[(6, 0)].symbol(), "長");
    assert_eq!(buf[(15, 0)].symbol(), "+");
}
