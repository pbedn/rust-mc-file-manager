use std::time::SystemTime;

use ratatui::{
    Frame,
    layout::{Position, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, BorderType, Borders, Clear, Paragraph, Wrap},
};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

use crate::{
    app::{self, App, FUNCTION_KEYS, Menu, Prompt, Screen},
    document,
    fs_ops::display_path,
    panel::{Panel, printable, size_label},
};

const BACKGROUND: Color = Color::Rgb(11, 18, 30);
const PANEL: Color = Color::Rgb(17, 26, 42);
const PANEL_ALT: Color = Color::Rgb(20, 31, 49);
const BAR: Color = Color::Rgb(26, 40, 62);
const OUTLINE: Color = Color::Rgb(66, 87, 113);
const TEXT: Color = Color::Rgb(228, 238, 251);
const MUTED: Color = Color::Rgb(148, 171, 198);
const ACCENT: Color = Color::Rgb(102, 229, 208);
const GOLD: Color = Color::Rgb(255, 213, 130);
const ERROR: Color = Color::Rgb(255, 159, 159);

pub const HELP: &[&str] = &[
    "PANELS",
    "Tab                         Switch active panel",
    "↑ / ↓ / PgUp / PgDn         Move selection",
    "Enter / double-click       Open the selected item",
    "Backspace                   Go to the parent directory",
    "Insert / Space              Mark an item and advance",
    "Ctrl+K                      Clear all marks in the active panel",
    "Type a name prefix          Jump to a visible item",
    "/                           Filter by part of a name",
    "Esc                         Clear the active filter",
    "Ctrl+L                      Go to a directory by path",
    "Alt+D / Alt+F1 / Alt+F2      Choose a drive for a panel",
    "Ctrl+H                      Toggle hidden items",
    "Ctrl+R                      Refresh both panels",
    "Alt+I / Ctrl+U               Match the other panel / swap panels",
    "Ctrl+O                      Open a shell in the active directory",
    "",
    "FILES",
    "F3 / F4                     View a file / edit UTF-8 text",
    "Shift+F4                    Create a text file",
    "F5 / F6                     Copy / move to a chosen destination",
    "Shift+F6                    Rename the selected item",
    "F7 / F8                     Create a folder / permanently delete",
    "F2 / F9                     Panel commands / file commands",
    "F10 / Ctrl+Q                Quit",
    "",
    "Copy, Move and Delete use all marked items if there are any.",
    "Copy and Move propose the directory shown in the other panel.",
    "F3 in the viewer switches between text and hex.",
    "F2 or Ctrl+S saves in the editor. Esc returns to the panels.",
];

#[derive(Clone, Copy)]
pub struct Layout {
    area: Rect,
    header: Rect,
    pub panels: [Rect; 2],
    pub rows: [Rect; 2],
    body: Rect,
    status: Rect,
    footer: Rect,
    pub keys: [Rect; 10],
    pub document: Rect,
}

impl Layout {
    pub fn new(area: Rect, app: &App) -> Self {
        let columns = if area.width >= 75 { 10 } else { 5 };
        let footer_height = (10 / columns as u16).min(area.height.saturating_sub(2));
        let footer = Rect::new(
            area.x,
            area.bottom() - footer_height,
            area.width,
            footer_height,
        );
        let header_height = u16::from(area.height > 0);
        let header = Rect::new(area.x, area.y, area.width, header_height);
        let status_height =
            if app.notice.as_ref().is_some_and(|notice| notice.error) && area.height >= 14 {
                2
            } else {
                1
            };
        let status_height = status_height.min(area.height - footer_height - header_height);
        let status = Rect::new(area.x, footer.y - status_height, area.width, status_height);
        let body = Rect::new(
            area.x,
            header.bottom(),
            area.width,
            status.y - header.bottom(),
        );
        let mut panels = [Rect::default(); 2];
        if area.width < 44 {
            panels[app.active] = body;
        } else {
            let left = (body.width - 1) / 2;
            panels[0] = Rect::new(body.x, body.y, left, body.height);
            panels[1] = Rect::new(
                body.x + left + 1,
                body.y,
                body.width - left - 1,
                body.height,
            );
        }
        let rows = panels.map(|panel| {
            let inner = inset(panel, 1, 1);
            Rect::new(
                inner.x,
                inner.y + u16::from(inner.height > 0),
                inner.width,
                inner.height.saturating_sub(2),
            )
        });
        let keys = key_areas(footer, columns);
        Self {
            area,
            header,
            panels,
            rows,
            body,
            status,
            footer,
            keys,
            document: inset(body, 1, 1),
        }
    }

    pub fn reveal(self, app: &mut App) {
        for (panel, rows) in app.panels.iter_mut().zip(self.rows) {
            panel.scroll_to_selection(rows.height as usize);
        }
        if let Screen::Editor { editor, .. } = &mut app.screen {
            editor.scroll_to_cursor(self.document.width as usize, self.document.height as usize);
        }
    }
}

fn key_areas(footer: Rect, columns: usize) -> [Rect; 10] {
    let mut keys = [Rect::default(); 10];
    for (row, group) in keys.chunks_exact_mut(columns).enumerate() {
        let mut x = footer.x;
        let labels = &FUNCTION_KEYS[row * columns..(row + 1) * columns];
        let required =
            |index: usize| labels[index].0.len() + 3 + usize::from(row * columns + index == 9);
        let minimum: usize = (0..columns).map(required).sum();
        let space = footer.width as usize;
        for (index, rect) in group.iter_mut().enumerate() {
            let width = if space >= minimum {
                let extra = space - minimum;
                required(index) + extra / columns + usize::from(index < extra % columns)
            } else {
                space / columns + usize::from(index < space % columns)
            };
            *rect = Rect::new(
                x,
                footer.y + row as u16,
                width as u16,
                u16::from(row < footer.height as usize),
            );
            x += width as u16;
        }
    }
    keys
}

pub fn draw(frame: &mut Frame, app: &App, layout: &Layout) {
    frame.render_widget(Block::default().style(color(TEXT, BACKGROUND)), layout.area);
    let title = Span::styled(
        format!(" {} ", crate::APP_NAME),
        color(BACKGROUND, ACCENT).add_modifier(Modifier::BOLD),
    );
    let hint = Span::styled(
        "  Tab Switch pane  ·  Ctrl+L Go to  ·  Ctrl+O Shell",
        color(MUTED, BACKGROUND),
    );
    put(frame, layout.header, Line::from(vec![title, hint]));

    match &app.screen {
        Screen::Help { top } => {
            box_frame(frame, layout.body, "Keyboard help", true);
            let top = (*top).min(HELP.len().saturating_sub(layout.document.height as usize));
            for (row, &line) in HELP
                .iter()
                .skip(top)
                .take(layout.document.height as usize)
                .enumerate()
            {
                let style = if matches!(line, "PANELS" | "FILES") {
                    color(ACCENT, PANEL).add_modifier(Modifier::BOLD)
                } else {
                    color(TEXT, PANEL)
                };
                put(
                    frame,
                    row_rect(layout.document, row),
                    Line::styled(crop(line, 0, layout.document.width as usize), style),
                );
            }
            document_footer(frame, layout, " ↑↓ Scroll   Esc Back");
        }
        Screen::Viewer(viewer) => {
            let title = format!(
                "{} · {}",
                if viewer.hex { "Hex view" } else { "Text view" },
                display_path(&viewer.path)
            );
            box_frame(frame, layout.body, &title, true);
            let top = viewer.top.min(
                viewer
                    .rows()
                    .saturating_sub(layout.document.height as usize),
            );
            render_document(frame, layout.document, top, viewer.left, |row| {
                viewer.line(row)
            });
            let preview = if viewer.truncated { "First 1 MiB" } else { "" };
            status(frame, app, layout, preview);
            document_footer(frame, layout, " ↑↓←→ Scroll   F3 Text/hex   Esc Back");
        }
        Screen::Editor { editor, discard } => {
            let title = format!(
                "Edit{} · {}",
                if editor.dirty { " *" } else { "" },
                display_path(&editor.path)
            );
            box_frame(frame, layout.body, &title, true);
            render_document(frame, layout.document, editor.top, editor.left, |row| {
                editor.line(row)
            });
            status(frame, app, layout, &format!("Line {}", editor.row + 1));
            document_footer(frame, layout, " F2 / Ctrl+S Save   Esc Back");
            if *discard {
                confirm(
                    frame,
                    layout,
                    "Unsaved changes",
                    "Discard the edits to this file?",
                );
            } else if layout.document.width > 0 && layout.document.height > 0 {
                let column = editor.visual_column().saturating_sub(editor.left);
                let row = editor.row.saturating_sub(editor.top);
                frame.set_cursor_position(Position::new(
                    layout.document.x + column as u16,
                    layout.document.y + row as u16,
                ));
            }
        }
        screen => {
            for (index, panel) in app.panels.iter().enumerate() {
                draw_panel(
                    frame,
                    panel,
                    layout.panels[index],
                    layout.rows[index],
                    index,
                    index == app.active,
                );
            }
            let panel = &app.panels[app.active];
            let detail = panel.current().map_or_else(
                || "No matching items".to_owned(),
                |entry| {
                    let size = entry
                        .size
                        .map_or(String::new(), |size| format!("  ·  {size} bytes"));
                    let kind = if entry.link { "  ·  link" } else { "" };
                    format!("{}{size}{kind}", entry.display)
                },
            );
            status(frame, app, layout, &detail);
            draw_keys(frame, layout);
            match screen {
                Screen::Prompt(prompt) => draw_prompt(frame, layout, prompt),
                Screen::Menu(menu) => draw_menu(frame, layout, menu),
                Screen::Delete(sources) => confirm(
                    frame,
                    layout,
                    "Permanent deletion",
                    &app::delete_description(sources),
                ),
                _ => {}
            }
        }
    }
}

fn draw_panel(
    frame: &mut Frame,
    panel: &Panel,
    area: Rect,
    rows: Rect,
    index: usize,
    active: bool,
) {
    if area.width < 2 || area.height < 2 {
        return;
    }
    let side = if index == 0 { "L" } else { "R" };
    let prefix = format!("{side}{} ", if active { "*" } else { " " });
    let path = printable(&display_path(&panel.directory));
    let title = format!(
        "{prefix}{}",
        tail(&path, (area.width as usize).saturating_sub(7))
    );
    box_frame(frame, area, &title, active);
    if rows.height == 0 {
        return;
    }
    let show_time = rows.width >= 48;
    let show_size = rows.width >= 21;
    let name_width = (rows.width as usize)
        .saturating_sub(3 + 11 * usize::from(show_size) + 12 * usize::from(show_time));
    let headers = columns(
        " Name", "Size", "Modified", name_width, show_size, show_time,
    );
    let heading = Rect::new(rows.x, rows.y - 1, rows.width, 1);
    put(frame, heading, Line::styled(headers, color(MUTED, BAR)));

    for (row, entry) in panel.rows().take(rows.height as usize).enumerate() {
        let selected = panel.top + row == panel.selected;
        let marked = panel.is_marked(entry);
        let background = match (active, selected, row % 2 == 0) {
            (true, true, _) => ACCENT,
            (false, true, _) => BAR,
            (_, _, true) => PANEL,
            _ => PANEL_ALT,
        };
        let foreground = if selected && active {
            BACKGROUND
        } else if marked {
            GOLD
        } else if entry.directory {
            ACCENT
        } else {
            TEXT
        };
        let base = color(foreground, background);
        let marker = if marked {
            "*"
        } else if selected && active {
            "›"
        } else {
            " "
        };
        let suffix = if entry.link {
            "@"
        } else if entry.directory {
            "/"
        } else {
            ""
        };
        let name = format!(" {marker} {}{suffix}", entry.display);
        let size = if entry.directory {
            "<DIR>".to_owned()
        } else {
            entry.size.map_or(String::new(), size_label)
        };
        let age = entry.modified.map_or(String::new(), age_label);
        let line = columns(&name, &size, &age, name_width, show_size, show_time);
        put(frame, row_rect(rows, row), Line::styled(line, base));
    }
    if panel.len() == 0 {
        put(
            frame,
            row_rect(rows, 0),
            Line::styled(" No matching items", color(MUTED, PANEL)),
        );
    }
    let selected = if panel.len() == 0 {
        0
    } else {
        panel.selected + 1
    };
    let mut summary = format!(" {selected}/{}  ·  {}", panel.len(), panel.sort.label());
    if panel.mark_count() > 0 {
        summary.push_str(&format!("  ·  {} marked", panel.mark_count()));
    }
    if !panel.filter.is_empty() {
        summary.push_str(&format!("  ·  /{}", printable(&panel.filter)));
    }
    if panel.show_hidden {
        summary.push_str("  ·  Hidden on");
    }
    if panel.unreadable > 0 {
        summary.push_str(&format!("  ·  {} unreadable", panel.unreadable));
    }
    let summary_area = Rect::new(rows.x, rows.bottom(), rows.width, 1);
    put(
        frame,
        summary_area,
        Line::styled(summary, color(MUTED, BAR)),
    );
}

fn columns(
    name: &str,
    size: &str,
    time: &str,
    name_width: usize,
    show_size: bool,
    show_time: bool,
) -> String {
    let name = ellipsis(name, name_width);
    let mut line = format!(
        "{}{}",
        name,
        " ".repeat(name_width.saturating_sub(name.width()))
    );
    if show_size {
        line.push_str(&format!("{size:>11}"));
    }
    if show_time {
        line.push_str(&format!("{time:>12}"));
    }
    line
}

fn age_label(time: SystemTime) -> String {
    let Ok(age) = time.elapsed() else {
        return "Future".into();
    };
    let seconds = age.as_secs();
    if seconds < 60 {
        "<1m ago".into()
    } else if seconds < 3600 {
        format!("{}m ago", seconds / 60)
    } else if seconds < 86_400 {
        format!("{}h ago", seconds / 3600)
    } else if seconds < 86_400 * 365 {
        format!("{}d ago", seconds / 86_400)
    } else {
        format!("{}y ago", seconds / (86_400 * 365))
    }
}

fn status(frame: &mut Frame, app: &App, layout: &Layout, default: &str) {
    if let Some(notice) = &app.notice {
        let style = color(if notice.error { ERROR } else { ACCENT }, BACKGROUND);
        let text = format!(" {}", printable(&notice.text));
        if notice.error && layout.status.height > 1 {
            frame.render_widget(
                Paragraph::new(text).style(style).wrap(Wrap { trim: true }),
                layout.status,
            );
        } else {
            put(frame, layout.status, Line::styled(text, style));
        }
    } else {
        put(
            frame,
            layout.status,
            Line::styled(format!(" {}", printable(default)), color(MUTED, BACKGROUND)),
        );
    }
}

fn draw_keys(frame: &mut Frame, layout: &Layout) {
    frame.render_widget(Block::default().style(color(TEXT, BAR)), layout.footer);
    for (index, &(label, _)) in FUNCTION_KEYS.iter().enumerate() {
        let number = Span::styled(
            format!("{}", index + 1),
            color(ACCENT, BAR).add_modifier(Modifier::BOLD),
        );
        let label = Span::styled(format!(" {label}"), color(TEXT, BAR));
        put(frame, layout.keys[index], Line::from(vec![number, label]));
    }
}

fn document_footer(frame: &mut Frame, layout: &Layout, text: &str) {
    frame.render_widget(Block::default().style(color(TEXT, BAR)), layout.footer);
    put(
        frame,
        row_rect(layout.footer, 0),
        Line::styled(text, color(ACCENT, BAR)),
    );
}

fn draw_prompt(frame: &mut Frame, layout: &Layout, prompt: &Prompt) {
    let area = dialog(layout, 72, 7);
    box_frame(frame, area, prompt.title, true);
    let inner = inset(area, 1, 1);
    put(
        frame,
        row_rect(inner, 0),
        Line::styled(
            ellipsis(&printable(&prompt.description), inner.width as usize),
            color(TEXT, PANEL),
        ),
    );
    let input = row_rect(inner, 2);
    let width = input.width as usize;
    if width > 0 && input.height > 0 {
        let before = document::text_for_display(&prompt.value[..prompt.cursor]);
        let value = document::text_for_display(&prompt.value);
        let offset = (before.width() + 1).saturating_sub(width);
        let visible = crop(&value, offset, width);
        let style = if prompt.replace {
            color(BACKGROUND, ACCENT)
        } else {
            color(TEXT, BAR)
        };
        frame.render_widget(Paragraph::new(visible).style(style), input);
        frame.set_cursor_position(Position::new(
            input.x + (before.width() - offset) as u16,
            input.y,
        ));
    }
    put(
        frame,
        row_rect(inner, 4),
        Line::styled(" Enter Confirm   Esc Cancel", color(MUTED, PANEL)),
    );
}

fn draw_menu(frame: &mut Frame, layout: &Layout, menu: &Menu) {
    let area = dialog(layout, 38, menu.options.len().min(20) as u16 + 4);
    box_frame(frame, area, menu.title, true);
    let inner = inset(area, 1, 1);
    let shown = inner.height.saturating_sub(2) as usize;
    let start = (menu.selected + 1).saturating_sub(shown);
    for (row, (label, _)) in menu.options.iter().skip(start).take(shown).enumerate() {
        let selected = row + start == menu.selected;
        let style = if selected {
            color(BACKGROUND, ACCENT)
        } else {
            color(TEXT, PANEL)
        };
        put(
            frame,
            row_rect(inner, row),
            Line::styled(
                format!(" {} {label}", if selected { "›" } else { " " }),
                style,
            ),
        );
    }
    if menu.options.is_empty() {
        put(
            frame,
            row_rect(inner, 0),
            Line::styled(" No drives available", color(MUTED, PANEL)),
        );
    }
    put(
        frame,
        row_rect(inner, inner.height.saturating_sub(1) as usize),
        Line::styled(" ↑↓ Select   Enter Open   Esc Back", color(MUTED, PANEL)),
    );
}

fn confirm(frame: &mut Frame, layout: &Layout, title: &str, question: &str) {
    let area = dialog(layout, 72, 7);
    box_frame(frame, area, title, true);
    let inner = inset(area, 1, 1);
    let text_area = Rect::new(inner.x, inner.y, inner.width, inner.height.min(3));
    frame.render_widget(
        Paragraph::new(printable(question))
            .style(color(GOLD, PANEL))
            .wrap(Wrap { trim: true }),
        text_area,
    );
    put(
        frame,
        row_rect(inner, 4),
        Line::styled(" Y Confirm   N / Esc Cancel", color(TEXT, PANEL)),
    );
}

fn render_document(
    frame: &mut Frame,
    area: Rect,
    top: usize,
    left: usize,
    mut line: impl FnMut(usize) -> Option<String>,
) {
    for row in 0..area.height as usize {
        if let Some(text) = line(top + row) {
            put(
                frame,
                row_rect(area, row),
                Line::styled(crop(&text, left, area.width as usize), color(TEXT, PANEL)),
            );
        }
    }
}

fn box_frame(frame: &mut Frame, area: Rect, title: &str, active: bool) {
    frame.render_widget(Clear, area);
    let border = if active { ACCENT } else { OUTLINE };
    let title = ellipsis(&printable(title), area.width.saturating_sub(4) as usize);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(border))
        .style(color(TEXT, PANEL))
        .title(Span::styled(
            format!(" {title} "),
            color(if active { ACCENT } else { TEXT }, PANEL),
        ));
    frame.render_widget(block, area);
}

fn dialog(layout: &Layout, width: u16, height: u16) -> Rect {
    let area = layout.body;
    let width = width.min(area.width);
    let height = height.min(area.height);
    Rect::new(
        area.x + (area.width - width) / 2,
        area.y + (area.height - height) / 2,
        width,
        height,
    )
}

fn put(frame: &mut Frame, area: Rect, line: Line<'_>) {
    if area.width > 0 && area.height > 0 {
        let style = line.style;
        frame.render_widget(Paragraph::new(line).style(style), area);
    }
}

fn color(foreground: Color, background: Color) -> Style {
    Style::default().fg(foreground).bg(background)
}

fn inset(area: Rect, x: u16, y: u16) -> Rect {
    Rect::new(
        area.x + x.min(area.width),
        area.y + y.min(area.height),
        area.width.saturating_sub(2 * x),
        area.height.saturating_sub(2 * y),
    )
}

fn row_rect(area: Rect, row: usize) -> Rect {
    Rect::new(
        area.x,
        area.y + row.min(area.height as usize) as u16,
        area.width,
        u16::from(row < area.height as usize),
    )
}

pub fn contains(area: Rect, x: u16, y: u16) -> bool {
    x >= area.x && x < area.right() && y >= area.y && y < area.bottom()
}

fn ellipsis(text: &str, width: usize) -> String {
    if width == 0 {
        return String::new();
    }
    if text.width() <= width {
        return text.to_owned();
    }
    format!("{}…", crop(text, 0, width - 1))
}

fn tail(text: &str, width: usize) -> String {
    if width == 0 {
        return String::new();
    }
    let full = text.width();
    if full <= width {
        return text.to_owned();
    }
    format!("…{}", crop(text, full - (width - 1), width - 1))
}

fn crop(text: &str, offset: usize, width: usize) -> String {
    let mut result = String::new();
    let mut column = 0;
    let right = offset.saturating_add(width);
    for grapheme in text.graphemes(true) {
        let next = column + grapheme.width();
        if next > right {
            break;
        }
        if column >= offset {
            result.push_str(grapheme);
        } else if next > offset {
            result.push_str(&" ".repeat(next - offset));
        }
        column = next;
    }
    result
}
