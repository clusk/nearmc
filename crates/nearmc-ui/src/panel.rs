//! Drawing of a file panel: border with the path, column headers, the
//! list, the status line of the current entry and the totals.

use std::path::Path;

use nearmc_core::format::{self, plural};
use nearmc_core::{Entry, EntryKind, Panel, ViewMode};
use ratatui_core::buffer::Buffer;
use ratatui_core::layout::Rect;
use ratatui_core::style::{Color, Modifier, Style};

use crate::draw;
use crate::theme::Theme;

const SIZE_W: u16 = 8;
const DATE_W: u16 = 8;
const TIME_W: u16 = 5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Column {
    Name,
    Size,
    Date,
    Time,
}

/// Where things ended up on screen, for mouse hit-testing.
#[derive(Clone, Debug, Default)]
pub struct Geometry {
    pub area: Rect,
    /// The list rows.
    pub list: Rect,
    /// Name columns (x, width) of the list, left to right.
    pub columns: Vec<(u16, u16)>,
}

impl Geometry {
    /// Entry index under (x, y), if any.
    #[must_use]
    pub fn hit(&self, panel: &Panel, x: u16, y: u16) -> Option<usize> {
        if !self.list.contains((x, y).into()) {
            return None;
        }
        let row = usize::from(y - self.list.y);
        let column = self.columns.iter().position(|&(cx, cw)| x >= cx && x < cx + cw)?;
        let index = panel.top + column * usize::from(self.list.height) + row;
        (index < panel.entries().len()).then_some(index)
    }
}

/// Draws `panel` into `area` and updates its page size and scroll.
#[allow(clippy::many_single_char_names, reason = "x/y/w/h geometry")]
pub fn render(
    buf: &mut Buffer,
    area: Rect,
    panel: &mut Panel,
    active: bool,
    theme: &Theme,
    home: Option<&Path>,
) -> Geometry {
    let c = &theme.colors;
    let l = &theme.lines;
    let base = Theme::style(c.panel_fg, c.panel_bg);
    draw::fill(buf, area, base);
    if area.width < 12 || area.height < 6 {
        return Geometry { area, ..Geometry::default() };
    }
    let border = Theme::style(if active { c.border_active } else { c.border }, c.panel_bg);
    let (x0, y0, w, h) = (area.x, area.y, area.width, area.height);
    let inner_x = x0 + 1;
    let inner_w = w - 2;
    let list = Rect::new(inner_x, y0 + 2, inner_w, h - 5);
    panel.page_rows = usize::from(list.height).max(1);
    panel.ensure_visible();

    let layout = columns(panel.view, inner_x, inner_w);
    let separators: Vec<u16> = layout.windows(2).map(|pair| pair[1].1 - 1).collect();

    // Frame: top border, sides, divider, bottom border.
    draw::frame(buf, area, &l.panel, border);
    let divider_y = y0 + h - 3;
    for x in inner_x..inner_x + inner_w {
        draw::put(buf, x, divider_y, l.divider, border);
    }
    draw::put(buf, x0, divider_y, l.divider_left, border);
    draw::put(buf, x0 + w - 1, divider_y, l.divider_right, border);
    if let Some(sep) = l.column {
        for &x in &separators {
            draw::put(buf, x, y0, l.column_top, border);
            draw::put(buf, x, divider_y, l.divider_join, border);
            for y in y0 + 1..divider_y {
                draw::put(buf, x, y, sep, border);
            }
        }
    }

    title(buf, area, panel, active, theme, home);
    headers(buf, y0 + 1, &layout, theme);

    // The list.
    let rows = usize::from(list.height);
    let names: Vec<(u16, u16)> = layout.iter().filter(|c| c.0 == Column::Name).map(|c| (c.1, c.2)).collect();
    let entries = panel.entries();
    if entries.is_empty() || (panel.loading && entries.len() <= 1) {
        let note = if panel.loading { "Načítám…" } else { "" };
        let style = Theme::style(c.header, c.panel_bg);
        draw::text(buf, inner_x, list.y + list.height / 2, &draw::center(note, usize::from(inner_w)), inner_w, style);
    }
    for (slot, &(nx, nw)) in names.iter().enumerate() {
        for row in 0..rows {
            let index = panel.top + slot * rows + row;
            let Some(entry) = entries.get(index) else { break };
            let y = list.y + u16::try_from(row).unwrap_or(0);
            let cursor = active && index == panel.cursor;
            let selected = panel.is_selected(entry);
            let style = entry_style(entry, selected, cursor, theme);
            if panel.view == ViewMode::Full {
                // One row spans all columns; paint the cursor bar across them.
                for &(column, cx, cw) in &layout {
                    let cell_style = if column == Column::Name { style } else { meta_style(style, cursor, theme) };
                    let text = match column {
                        Column::Name => String::new(),
                        Column::Size => draw::pad_left(&size_text(entry), usize::from(cw)),
                        Column::Date | Column::Time => {
                            let (date, time) = format::date_time(entry.modified);
                            let text = if column == Column::Date { date } else { time };
                            draw::pad_left(&text, usize::from(cw))
                        }
                    };
                    if column != Column::Name {
                        draw::text(buf, cx, y, &text, cw, cell_style);
                    }
                }
                if cursor && l.column.is_none() {
                    // No separators: one continuous bar.
                    for &x in &separators {
                        draw::put(buf, x, y, ' ', Style::new().bg(c.cursor_bg));
                    }
                }
            }
            name_cell(buf, nx, y, nw, entry, selected, style, theme);
        }
    }

    status_line(buf, Rect::new(inner_x, y0 + h - 2, inner_w, 1), panel, theme);
    footer(buf, area, panel, theme);

    Geometry { area, list, columns: names }
}

/// Column layout: (kind, x, width) for the given view.
fn columns(view: ViewMode, x: u16, width: u16) -> Vec<(Column, u16, u16)> {
    match view {
        ViewMode::Full => {
            let mut extra = vec![Column::Size, Column::Date, Column::Time];
            let need = |cols: &[Column]| {
                cols.iter()
                    .map(|c| match c {
                        Column::Size => SIZE_W + 1,
                        Column::Date => DATE_W + 1,
                        Column::Time => TIME_W + 1,
                        Column::Name => 0,
                    })
                    .sum::<u16>()
            };
            while !extra.is_empty() && width < need(&extra) + 12 {
                extra.pop();
            }
            let name_w = width - need(&extra);
            let mut out = vec![(Column::Name, x, name_w)];
            let mut cx = x + name_w;
            for column in extra {
                let cw = match column {
                    Column::Size => SIZE_W,
                    Column::Date => DATE_W,
                    _ => TIME_W,
                };
                out.push((column, cx + 1, cw));
                cx += cw + 1;
            }
            out
        }
        ViewMode::Medium | ViewMode::Brief => {
            let n = u16::try_from(view.columns()).unwrap_or(1);
            let each = (width.saturating_sub(n - 1)) / n;
            (0..n)
                .map(|i| {
                    let cx = x + i * (each + 1);
                    let cw = if i == n - 1 { width - i * (each + 1) } else { each };
                    (Column::Name, cx, cw)
                })
                .collect()
        }
    }
}

fn headers(buf: &mut Buffer, y: u16, layout: &[(Column, u16, u16)], theme: &Theme) {
    let style = Theme::bold(theme.colors.header, theme.colors.panel_bg);
    for &(column, x, w) in layout {
        let label = match column {
            Column::Name => "Název",
            Column::Size => "Velikost",
            Column::Date => "Datum",
            Column::Time => "Čas",
        };
        draw::text(buf, x, y, &draw::center(label, usize::from(w)), w, style);
    }
}

fn title(buf: &mut Buffer, area: Rect, panel: &Panel, active: bool, theme: &Theme, home: Option<&Path>) {
    let c = &theme.colors;
    let path = display_path(&panel.path, home);
    let room = usize::from(area.width.saturating_sub(8));
    let text = format!(" {} ", draw::fit_left(&path, room, '…'));
    let width = u16::try_from(draw::width(&text)).unwrap_or(0);
    let x = area.x + (area.width - width) / 2;
    let style =
        if active { Theme::bold(c.title_active_fg, c.title_active_bg) } else { Theme::style(c.title, c.panel_bg) };
    draw::text(buf, x, area.y, &text, width, style);
    // Sort mode in the corner, upper case when reversed (as in FAR).
    let letter = panel.sort.key.letter();
    let letter = if panel.sort.reverse { letter.to_ascii_uppercase() } else { letter };
    draw::put(buf, area.x + 1, area.y, letter, Theme::style(c.title, c.panel_bg));
    if !panel.show_hidden {
        draw::put(buf, area.x + 2, area.y, 'h', Theme::style(c.title, c.panel_bg));
    }
}

/// `~` for the home directory.
#[must_use]
pub fn display_path(path: &Path, home: Option<&Path>) -> String {
    if let Some(home) = home
        && let Ok(rest) = path.strip_prefix(home)
    {
        if rest.as_os_str().is_empty() {
            return "~".to_string();
        }
        return format!("~/{}", rest.to_string_lossy());
    }
    path.to_string_lossy().into_owned()
}

fn size_text(entry: &Entry) -> String {
    match entry.kind {
        EntryKind::Parent => "<NAHORU>".to_string(),
        EntryKind::Dir => "<DIR>".to_string(),
        EntryKind::Symlink { to_dir: true, .. } => "<LINK>".to_string(),
        EntryKind::Symlink { broken: true, .. } => "<?>".to_string(),
        _ => format::size_short(entry.size),
    }
}

fn is_archive(ext: &str) -> bool {
    matches!(ext, "zip" | "tar" | "gz" | "tgz" | "xz" | "zst" | "bz2" | "7z" | "rar" | "deb" | "rpm" | "jar")
}

fn is_media(ext: &str) -> bool {
    matches!(
        ext,
        "png"
            | "jpg"
            | "jpeg"
            | "gif"
            | "webp"
            | "svg"
            | "bmp"
            | "ico"
            | "mp3"
            | "flac"
            | "wav"
            | "ogg"
            | "mp4"
            | "mkv"
            | "avi"
            | "mov"
            | "webm"
    )
}

fn type_color(entry: &Entry, theme: &Theme) -> Color {
    let c = &theme.colors;
    if entry.is_hidden() {
        return c.hidden;
    }
    match entry.kind {
        EntryKind::Parent | EntryKind::Dir => c.dir,
        EntryKind::Symlink { broken: true, .. } => c.broken,
        EntryKind::Symlink { .. } => c.link,
        _ if entry.is_executable() => c.exec,
        _ => match entry.extension() {
            Some(ext) if is_archive(&ext) => c.archive,
            Some(ext) if is_media(&ext) => c.media,
            _ => c.panel_fg,
        },
    }
}

fn entry_style(entry: &Entry, selected: bool, cursor: bool, theme: &Theme) -> Style {
    let c = &theme.colors;
    let fg = if selected {
        c.selected
    } else if cursor && !c.cursor_keeps_color {
        c.cursor_fg
    } else {
        type_color(entry, theme)
    };
    let bg = if cursor { c.cursor_bg } else { c.panel_bg };
    let mut style = Style::new().fg(fg).bg(bg);
    if selected || entry.is_dir_like() {
        style = style.add_modifier(Modifier::BOLD);
    }
    style
}

/// Size/date columns: dimmer than the name, but follow the cursor bar.
fn meta_style(name_style: Style, cursor: bool, theme: &Theme) -> Style {
    let c = &theme.colors;
    if cursor {
        let fg = if c.cursor_keeps_color { c.status } else { c.cursor_fg };
        Style::new().fg(fg).bg(c.cursor_bg)
    } else {
        Style::new().fg(c.status).bg(name_style.bg.unwrap_or(c.panel_bg))
    }
}

#[allow(clippy::too_many_arguments, reason = "a drawing call with its full context")]
fn name_cell(buf: &mut Buffer, x: u16, y: u16, w: u16, entry: &Entry, selected: bool, style: Style, theme: &Theme) {
    if w < 2 {
        return;
    }
    let mark = if selected { theme.lines.selected_mark } else { ' ' };
    draw::put(buf, x, y, mark, style);
    let text = draw::pad(&entry.display, usize::from(w - 1), theme.lines.truncation);
    draw::text(buf, x + 1, y, &text, w - 1, style);
}

fn status_line(buf: &mut Buffer, area: Rect, panel: &Panel, theme: &Theme) {
    let c = &theme.colors;
    let style = Theme::style(c.status, c.panel_bg);
    let Some(entry) = panel.current() else { return };
    let (date, time) = format::date_time(entry.modified);
    let size = match entry.kind {
        EntryKind::Parent | EntryKind::Dir | EntryKind::Symlink { to_dir: true, .. } => size_text(entry),
        _ => format::size_grouped(entry.size),
    };
    let mut right = format!("{size}  {date} {time}");
    // Permissions only when the name keeps a sensible width.
    if entry.mode != 0 && !entry.is_parent() && usize::from(area.width) >= draw::width(&right) + 12 + 20 {
        right = format!("{}  {right}", format::mode_string(entry));
    }
    let mut name = entry.display.clone();
    if let Some(target) = &entry.link_target {
        name = format!("{name} → {}", target.to_string_lossy());
    }
    let total = usize::from(area.width);
    let right_w = draw::width(&right);
    if right_w + 4 > total {
        right = String::new();
    }
    let name_w = total.saturating_sub(draw::width(&right) + 1);
    let line = format!("{} {right}", draw::pad(&name, name_w, theme.lines.truncation));
    draw::text(buf, area.x, area.y, &line, area.width, style);
}

fn footer(buf: &mut Buffer, area: Rect, panel: &Panel, theme: &Theme) {
    let c = &theme.colors;
    let selection = panel.selection_totals();
    let (text, style) = if selection.files + selection.dirs > 0 {
        let n = selection.files + selection.dirs;
        (
            format!(
                " Vybráno {n} {}: {} ",
                plural(n, "položka", "položky", "položek"),
                format::size_short(selection.bytes)
            ),
            Theme::bold(c.selected, c.panel_bg),
        )
    } else {
        let totals = panel.totals();
        (
            format!(
                " {} {}, {} ",
                totals.files,
                plural(totals.files, "soubor", "soubory", "souborů"),
                format::size_short(totals.bytes)
            ),
            Theme::style(c.info, c.panel_bg),
        )
    };
    let width = u16::try_from(draw::width(&text)).unwrap_or(0).min(area.width.saturating_sub(4));
    let x = area.x + (area.width - width) / 2;
    draw::text(buf, x, area.y + area.height - 1, &text, width, style);
}

/// The quick-search box over the bottom of a panel. Returns the cursor.
pub fn quick_search(buf: &mut Buffer, area: Rect, pattern: &str, theme: &Theme) -> (u16, u16) {
    let c = &theme.colors;
    // Covers the divider, status line and bottom border of the panel.
    let rect = Rect::new(area.x, area.y + area.height.saturating_sub(3), area.width, 3.min(area.height));
    let style = Theme::style(c.dialog_fg, c.dialog_bg);
    draw::fill(buf, rect, style);
    draw::frame(buf, rect, &theme.lines.dialog, Theme::style(c.dialog_border, c.dialog_bg));
    let title = " Rychlé hledání ";
    let title_w = u16::try_from(draw::width(title)).unwrap_or(0).min(rect.width.saturating_sub(4));
    draw::text(buf, rect.x + 2, rect.y, title, title_w, Theme::bold(c.dialog_title, c.dialog_bg));
    let hint = " ↑↓ další · Enter vstoupit · Esc ";
    let hint_w = u16::try_from(draw::width(hint)).unwrap_or(0);
    if rect.width > hint_w + title_w + 6 {
        draw::text(buf, rect.right() - hint_w - 2, rect.y + 2, hint, hint_w, Theme::style(c.header, c.dialog_bg));
    }
    let x = rect.x + 2;
    let field_w = rect.width.saturating_sub(4);
    let input = Theme::style(c.input_fg, c.input_bg);
    draw::text(buf, x, rect.y + 1, &draw::pad(pattern, usize::from(field_w), '…'), field_w, input);
    let cursor_x = x + u16::try_from(draw::width(pattern)).unwrap_or(0).min(field_w.saturating_sub(1));
    (cursor_x, rect.y + 1)
}
