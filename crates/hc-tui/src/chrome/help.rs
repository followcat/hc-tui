// Derived from herdr src/client/shell/overlays.rs and state.rs (Apache-2.0).
use super::{
    dialogs::{button, contrast},
    palette::Palette,
    popup_frame::{self, PopupChrome, overlay_bg},
    render::put_text,
    text_editor,
    text_editor::TextEditor,
};
use crate::config::LiveKeybindConfig;
use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Modifier, Style},
};

#[derive(Debug, Default)]
pub(crate) struct HelpState {
    pub query: TextEditor,
    pub search_focused: bool,
    pub scroll: usize,
}
#[derive(Default)]
pub(crate) struct HelpRender {
    pub area: Rect,
    pub cancel: Rect,
    pub scrollbar: Rect,
    pub metrics: Option<super::scroll::ScrollMetrics>,
    pub max_scroll: usize,
    pub cursor: Option<CursorState>,
}
pub(crate) struct CursorState {
    pub x: u16,
    pub y: u16,
    pub visible: bool,
}
fn help_lines(
    keybinds: &LiveKeybindConfig,
    query: &str,
    palette: &Palette,
    text_width: usize,
) -> Vec<(usize, ratatui::text::Line<'static>)> {
    use ratatui::text::{Line, Span};

    let groups = crate::keybind_help::filter_keybind_help_groups(
        crate::keybind_help::keybind_help_groups(&keybinds.keybinds, &keybinds.prefix),
        query,
    );
    // The key column is as wide as the widest key label. When that would push
    // a description past the text width, labels too long to share a row with
    // the longest description stay out of the width. Their own rows wrap, and
    // the other rows keep key and description together.
    let longest_description = groups
        .iter()
        .flat_map(|(_, entries)| entries.iter().map(|(_, label)| label.chars().count()))
        .max()
        .unwrap_or(0);
    let widest_fitting_key = text_width.saturating_sub(2 + longest_description);
    let key_width = groups
        .iter()
        .flat_map(|(_, entries)| entries.iter().map(|(key, _)| key.chars().count()))
        .filter(|width| *width <= widest_fitting_key)
        .max()
        .unwrap_or(8);
    let bg = overlay_bg(palette);
    if groups.is_empty() {
        let message = " no matching keybinds";
        return vec![(
            message.chars().count(),
            Line::from(Span::styled(
                message,
                Style::default().fg(palette.overlay1).bg(bg),
            )),
        )];
    }

    let mut lines = Vec::new();
    for (group, entries) in groups {
        lines.push((
            group.len() + 1,
            Line::from(Span::styled(
                format!(" {group}"),
                Style::default()
                    .fg(palette.accent)
                    .bg(bg)
                    .add_modifier(Modifier::BOLD),
            )),
        ));
        for (key, label) in entries {
            let padded_key = format!(" {key:<key_width$} ");
            let width = padded_key.chars().count() + label.chars().count();
            lines.push((
                width,
                Line::from(vec![
                    Span::styled(
                        padded_key,
                        Style::default()
                            .fg(palette.mauve)
                            .bg(bg)
                            .add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(label.into_owned(), Style::default().fg(palette.text).bg(bg)),
                ]),
            ));
        }
        lines.push((0, Line::raw("")));
    }
    lines
}

pub(crate) fn render_help_overlay_with_shadow(
    b: &mut Buffer,
    h: &HelpState,
    k: &LiveKeybindConfig,
    p: &Palette,
    shadow: bool,
) -> Option<HelpRender> {
    use ratatui::widgets::{Paragraph, Widget, Wrap};

    let geom = popup_frame::open_centered(
        b,
        b.area,
        74,
        20,
        4,
        4,
        p.accent,
        PopupChrome::Standard,
        p,
        shadow,
    )?;
    let q = geom.outer;
    let i = geom.inner;
    if i.width < 20 || i.height < 6 {
        return None;
    }
    let bg = overlay_bg(p);
    put_text(
        b,
        i.x,
        i.y,
        i.width,
        "keybinds",
        Style::default()
            .fg(p.text)
            .bg(bg)
            .add_modifier(Modifier::BOLD),
    );
    let close = Rect::new(i.right() - 13, i.y, 13, 1);
    button(
        b,
        close,
        if h.search_focused {
            " esc back "
        } else {
            " esc close "
        },
        Style::default()
            .fg(contrast(p))
            .bg(p.accent)
            .add_modifier(Modifier::BOLD),
    );
    let sy = i.y + 1;
    put_text(
        b,
        i.x,
        sy,
        i.width,
        &if h.search_focused {
            " / ".to_owned()
        } else {
            " / press / to filter by command or shortcut".to_owned()
        },
        Style::default()
            .fg(if h.search_focused { p.text } else { p.overlay0 })
            .bg(bg),
    );
    let cursor = if h.search_focused {
        text_editor::render(
            b,
            Rect::new(i.x + 3, sy, i.width.saturating_sub(3), 1),
            &h.query,
            Style::default().fg(p.text).bg(bg),
        )
    } else {
        None
    };

    let body = Rect::new(i.x, i.y + 3, i.width, i.height.saturating_sub(5));
    // One column stays free for the scrollbar.
    let lines = help_lines(k, &h.query, p, usize::from(body.width.saturating_sub(1)));
    let viewport_rows = usize::from(body.height.max(1));
    let wrapped_rows = |width: u16| {
        let width = usize::from(width.max(1));
        lines
            .iter()
            .map(|(line_width, _)| line_width.max(&1).div_ceil(width))
            .sum::<usize>()
    };
    let needs_scrollbar = wrapped_rows(body.width) > viewport_rows;
    let text_area = if needs_scrollbar {
        Rect::new(body.x, body.y, body.width.saturating_sub(1), body.height)
    } else {
        body
    };
    let total_rows = wrapped_rows(text_area.width);
    let max_scroll = total_rows.saturating_sub(viewport_rows);
    let scroll = h.scroll.min(max_scroll);
    let metrics = super::scroll::ScrollMetrics {
        offset_from_bottom: max_scroll.saturating_sub(scroll),
        max_offset_from_bottom: max_scroll,
        viewport_rows,
    };
    let scrollbar = needs_scrollbar.then_some(Rect::new(
        body.right().saturating_sub(1),
        body.y,
        1,
        body.height,
    ));
    Widget::render(
        Paragraph::new(lines.into_iter().map(|(_, line)| line).collect::<Vec<_>>())
            .wrap(Wrap { trim: false })
            .scroll((u16::try_from(scroll).unwrap_or(u16::MAX), 0)),
        text_area,
        b,
    );
    if let Some(track) = scrollbar
        && let Some(thumb) = super::scroll::scrollbar_thumb(metrics, track)
    {
        for y in track.y..track.bottom() {
            b[(track.x, y)]
                .set_symbol("▐")
                .set_style(Style::default().fg(p.overlay0).bg(bg));
        }
        for y in thumb.top..thumb.top.saturating_add(thumb.len) {
            b[(track.x, y)]
                .set_symbol("▐")
                .set_style(Style::default().fg(p.overlay1).bg(bg));
        }
    }

    put_text(
        b,
        i.x,
        i.bottom() - 1,
        i.width,
        if h.search_focused {
            " edit ←→/home/end · kill ^u/^k · yank ^y · scroll ↑↓ · back esc"
        } else {
            " search / · scroll j/k/↑↓/pgup/pgdn · close esc/enter"
        },
        Style::default().fg(p.overlay0).bg(bg),
    );
    Some(HelpRender {
        area: q,
        cancel: close,
        scrollbar: scrollbar.unwrap_or_default(),
        metrics: Some(metrics),
        max_scroll,
        cursor,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn render_text(config: &str) -> Vec<String> {
        let root = crate::test_support::TestDir::new("hctui-help-render");
        let path = root.join("config.toml");
        std::fs::write(&path, config).unwrap();
        let live = crate::config::load(&path).config.live_keybinds();
        let palette = Palette::catppuccin();
        let mut buf = Buffer::empty(Rect::new(0, 0, 100, 40));
        render_help_overlay_with_shadow(&mut buf, &HelpState::default(), &live, &palette, false)
            .unwrap();
        (0..buf.area.height)
            .map(|y| (0..buf.area.width).map(|x| buf[(x, y)].symbol()).collect())
            .collect()
    }

    #[test]
    fn unfiltered_rows_keep_key_and_description_together() {
        // Several keys on one action make a long key label, as in real configs.
        let rows = render_text(
            "[keys]\nreload_config = ['alt+a', 'alt+b', 'alt+c', 'alt+d', 'alt+e', 'alt+f', 'alt+g', 'alt+h']\n",
        );
        assert!(
            rows.iter()
                .any(|row| row.contains("lock / unlock keyboard shortcuts")
                    && row.contains("prefix+ctrl+g")),
            "{}",
            rows.join("\n")
        );
    }

    #[test]
    fn default_overlay_keeps_the_widest_key_column() {
        let rows = render_text("");
        let key = "h / j / k / l / left / right";
        assert_eq!(key.chars().count(), 28);
        let row = rows
            .iter()
            .find(|row| row.contains(key) && row.contains("move focus"))
            .unwrap_or_else(|| panic!("{}", rows.join("\n")));
        let start = row.find(key).unwrap();
        // One space after the 28-column key, then the description.
        assert_eq!(&row[start + key.len()..][..12], " move focus ");
        let other = rows
            .iter()
            .find(|row| row.contains("lock / unlock keyboard shortcuts"))
            .unwrap();
        assert_eq!(
            other.find("lock / unlock").unwrap(),
            row.find("move focus").unwrap()
        );
    }
}
