//! Drawing of a file panel: border with the path, column headers, the
//! list in the columns of the view mode, the status line of the current
//! entry and the totals.

use std::path::Path;

use nearmc_core::format::{self, plural_t};
use nearmc_core::{Column, ColumnSpec, Entry, EntryKind, Panel, ViewSpec};
use nearmc_core::{t, tf};
use ratatui_core::buffer::Buffer;
use ratatui_core::layout::Rect;
use ratatui_core::style::{Color, Modifier, Style};

use crate::draw;
use crate::theme::{IconSet, Theme};

/// A name column never gets narrower than this; other columns are dropped
/// (from the right) first.
const MIN_NAME: u16 = 8;

/// One column of one stripe on screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Cell {
    column: Column,
    x: u16,
    width: u16,
}

/// Where things ended up on screen, for mouse hit-testing.
#[derive(Clone, Debug, Default)]
pub struct Geometry {
    pub area: Rect,
    /// The list rows.
    pub list: Rect,
    /// Stripes (x, width) of the list, left to right.
    pub stripes: Vec<(u16, u16)>,
}

impl Geometry {
    /// Entry index under (x, y), if any.
    #[must_use]
    pub fn hit(&self, panel: &Panel, x: u16, y: u16) -> Option<usize> {
        if !self.list.contains((x, y).into()) {
            return None;
        }
        let row = usize::from(y - self.list.y);
        let stripe = self.stripes.iter().position(|&(sx, sw)| x >= sx && x < sx + sw)?;
        let index = panel.top + stripe * usize::from(self.list.height) + row;
        (index < panel.entries().len()).then_some(index)
    }
}

/// Lays out the columns of one stripe in `width` cells from `x`.
fn stripe_cells(columns: &[ColumnSpec], x: u16, width: u16) -> Vec<Cell> {
    let mut columns = columns.to_vec();
    let widths = loop {
        let separators = u16::try_from(columns.len().saturating_sub(1)).unwrap_or(0);
        let fixed: u16 = columns.iter().map(|c| c.width).fold(0, u16::saturating_add);
        let free = width.saturating_sub(fixed.saturating_add(separators));
        let flexible = u16::try_from(columns.iter().filter(|c| c.width == 0).count()).unwrap_or(0);
        let mut widths: Vec<u16> = columns.iter().map(|c| c.width).collect();
        if let Some(share) = free.checked_div(flexible) {
            let mut rest = free % flexible;
            for w in widths.iter_mut().filter(|w| **w == 0) {
                *w = share + rest;
                rest = 0;
            }
        } else {
            // Nothing flexible: the name takes the rest.
            widths[0] = widths[0].saturating_add(free);
        }
        if widths[0] >= MIN_NAME || columns.len() == 1 {
            break widths;
        }
        columns.pop();
    };
    let mut cx = x;
    columns
        .iter()
        .zip(widths)
        .map(|(spec, w)| {
            let cell = Cell { column: spec.column, x: cx, width: w };
            cx = cx.saturating_add(w + 1);
            cell
        })
        .collect()
}

/// All stripes: their extent and cells.
fn layout(view: &ViewSpec, x: u16, width: u16) -> Vec<((u16, u16), Vec<Cell>)> {
    let n = u16::try_from(view.stripes.max(1)).unwrap_or(1).min(width.max(1));
    let each = width.saturating_sub(n - 1) / n;
    (0..n)
        .map(|i| {
            let sx = x + i * (each + 1);
            let sw = if i == n - 1 { width - i * (each + 1) } else { each };
            ((sx, sw), stripe_cells(&view.columns, sx, sw))
        })
        .collect()
}

/// Draws `panel` into `area` in view mode `view` and updates its page size
/// and scroll.
#[allow(clippy::many_single_char_names, reason = "x/y/w/h geometry")]
pub fn render(
    buf: &mut Buffer,
    area: Rect,
    panel: &mut Panel,
    view: &ViewSpec,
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
    let stripes = layout(view, inner_x, inner_w);
    panel.page_rows = usize::from(list.height).max(1);
    panel.stripes = stripes.len();
    panel.ensure_visible();

    // Separators: between the columns of a stripe and between stripes.
    let mut inner_separators: Vec<u16> = Vec::new();
    let mut stripe_separators: Vec<u16> = Vec::new();
    for (i, (_, cells)) in stripes.iter().enumerate() {
        if i > 0 {
            stripe_separators.push(cells[0].x - 1);
        }
        inner_separators.extend(cells.iter().skip(1).map(|cell| cell.x - 1));
    }

    // Frame: top border, sides, divider, bottom border.
    draw::frame(buf, area, &l.panel, border);
    let divider_y = y0 + h - 3;
    for x in inner_x..inner_x + inner_w {
        draw::put(buf, x, divider_y, l.divider, border);
    }
    draw::put(buf, x0, divider_y, l.divider_left, border);
    draw::put(buf, x0 + w - 1, divider_y, l.divider_right, border);
    if let Some(sep) = l.column {
        for &x in inner_separators.iter().chain(&stripe_separators) {
            draw::put(buf, x, y0, l.column_top, border);
            draw::put(buf, x, divider_y, l.divider_join, border);
            for y in y0 + 1..divider_y {
                draw::put(buf, x, y, sep, border);
            }
        }
    }

    title(buf, area, panel, active, theme, home);
    let header = Theme::bold(c.header, c.panel_bg);
    for cell in stripes.iter().flat_map(|(_, cells)| cells) {
        let label = match &cell.column {
            Column::Plugin(code) => panel.plugin_column(*code).map_or(code.as_str(), |c| c.header.as_str()),
            column => column.label(),
        };
        draw::text(buf, cell.x, y0 + 1, &draw::center(label, usize::from(cell.width)), cell.width, header);
    }

    let rows = usize::from(list.height);
    let entries = panel.entries();
    if entries.is_empty() || (panel.loading && entries.len() <= 1) {
        let note = if panel.loading { t!("Načítám…", "Loading…") } else { "" };
        let style = Theme::style(c.header, c.panel_bg);
        draw::text(buf, inner_x, list.y + list.height / 2, &draw::center(note, usize::from(inner_w)), inner_w, style);
    }
    for (slot, (_, cells)) in stripes.iter().enumerate() {
        for row in 0..rows {
            let index = panel.top + slot * rows + row;
            let Some(entry) = entries.get(index) else { break };
            let y = list.y + u16::try_from(row).unwrap_or(0);
            let cursor = active && index == panel.cursor;
            let selected = panel.is_selected(entry);
            let style = entry_style(entry, selected, cursor, theme);
            for cell in cells {
                if cell.column == Column::Name {
                    name_cell(buf, *cell, y, entry, selected, style, theme);
                } else {
                    let (text, right) = match cell.column {
                        Column::Plugin(code) => (
                            panel.plugin_value(code, entry).unwrap_or_default().to_string(),
                            panel.plugin_column(code).is_some_and(|c| c.right_aligned),
                        ),
                        column => (cell_text(entry, column), column.right_aligned()),
                    };
                    let text = if right {
                        draw::pad_left(&text, usize::from(cell.width))
                    } else {
                        draw::pad(&text, usize::from(cell.width), theme.lines.truncation)
                    };
                    draw::text(buf, cell.x, y, &text, cell.width, meta_style(style, cursor, theme));
                }
            }
            if cursor && l.column.is_none() {
                // No separator characters: one continuous bar over the stripe.
                for cell in cells.iter().skip(1) {
                    draw::put(buf, cell.x - 1, y, ' ', Style::new().bg(c.cursor_bg));
                }
            }
        }
    }

    status_line(buf, Rect::new(inner_x, y0 + h - 2, inner_w, 1), panel, theme);
    footer(buf, area, panel, theme);

    Geometry { area, list, stripes: stripes.iter().map(|(extent, _)| *extent).collect() }
}

/// The frame of a panel that shows something else than files (quick view,
/// info, tree): border, `title` on top, `status` in the line under the
/// divider. Returns the area inside.
pub fn frame(buf: &mut Buffer, area: Rect, title: &str, status: &str, active: bool, theme: &Theme) -> Rect {
    let c = &theme.colors;
    let l = &theme.lines;
    draw::fill(buf, area, Theme::style(c.panel_fg, c.panel_bg));
    if area.width < 4 || area.height < 4 {
        return Rect::new(area.x, area.y, 0, 0);
    }
    let border = Theme::style(if active { c.border_active } else { c.border }, c.panel_bg);
    let (x0, y0, w, h) = (area.x, area.y, area.width, area.height);
    draw::frame(buf, area, &l.panel, border);
    let divider_y = y0 + h - 3;
    for x in x0 + 1..x0 + w - 1 {
        draw::put(buf, x, divider_y, l.divider, border);
    }
    draw::put(buf, x0, divider_y, l.divider_left, border);
    draw::put(buf, x0 + w - 1, divider_y, l.divider_right, border);
    let text = format!(" {} ", draw::fit(title, usize::from(w.saturating_sub(6)), '…'));
    let width = u16::try_from(draw::width(&text)).unwrap_or(0);
    let style =
        if active { Theme::bold(c.title_active_fg, c.title_active_bg) } else { Theme::style(c.title, c.panel_bg) };
    draw::text(buf, x0 + (w - width.min(w)) / 2, y0, &text, width, style);
    frame_status(buf, area, status, theme);
    Rect::new(x0 + 1, y0 + 1, w - 2, h - 4)
}

/// The status line of a [`frame`].
pub fn frame_status(buf: &mut Buffer, area: Rect, status: &str, theme: &Theme) {
    if area.width < 4 || area.height < 4 {
        return;
    }
    let width = area.width - 2;
    let line = draw::pad(status, usize::from(width), theme.lines.truncation);
    draw::text(
        buf,
        area.x + 1,
        area.bottom() - 2,
        &line,
        width,
        Theme::style(theme.colors.status, theme.colors.panel_bg),
    );
}

/// Text of a non-name column.
fn cell_text(entry: &Entry, column: Column) -> String {
    let date_time = |time| {
        let (date, time) = format::date_time(time);
        if date.is_empty() { String::new() } else { format!("{date} {time}") }
    };
    if entry.is_parent() && column != Column::Size {
        return String::new();
    }
    match column {
        Column::Name => entry.display.clone(),
        Column::Size => size_text(entry),
        Column::Date => format::date_time(entry.modified).0,
        Column::Time => format::date_time(entry.modified).1,
        Column::Modified => date_time(entry.modified),
        Column::Created => date_time(entry.created),
        Column::Accessed => date_time(entry.accessed),
        Column::Mode => {
            if entry.mode == 0 {
                String::new()
            } else {
                format::mode_string(entry)
            }
        }
        Column::Owner => entry.owner.as_deref().map_or_else(|| entry.uid.to_string(), str::to_string),
        Column::Group => entry.group.as_deref().map_or_else(|| entry.gid.to_string(), str::to_string),
        Column::Links => entry.nlink.to_string(),
        Column::Extension => entry.extension().unwrap_or_default(),
        Column::Plugin(_) => String::new(),
    }
}

fn title(buf: &mut Buffer, area: Rect, panel: &Panel, active: bool, theme: &Theme, home: Option<&Path>) {
    let c = &theme.colors;
    let dim = Theme::style(c.title, c.panel_bg);
    // The filter in the right corner.
    let mut filter_w = 0;
    if !panel.filter().is_empty() {
        let text = format!(" [{}] ", draw::fit(panel.filter(), usize::from(area.width / 4), '…'));
        filter_w = u16::try_from(draw::width(&text)).unwrap_or(0);
        let x = area.right().saturating_sub(filter_w + 1);
        draw::text(buf, x, area.y, &text, filter_w, Theme::bold(c.selected, c.panel_bg));
    }
    let path = panel.temporary.clone().unwrap_or_else(|| display_path(&panel.path, home));
    let room = usize::from(area.width.saturating_sub(8 + 2 * filter_w));
    let text = format!(" {} ", draw::fit_left(&path, room, '…'));
    let width = u16::try_from(draw::width(&text)).unwrap_or(0);
    let x = area.x + (area.width - width) / 2;
    let style = if active { Theme::bold(c.title_active_fg, c.title_active_bg) } else { dim };
    draw::text(buf, x, area.y, &text, width, style);
    // Sort mode in the corner, upper case when reversed (as in FAR).
    let letter = panel.sort.key.letter();
    let letter = if panel.sort.reverse { letter.to_ascii_uppercase() } else { letter };
    draw::put(buf, area.x + 1, area.y, letter, dim);
    if !panel.show_hidden {
        draw::put(buf, area.x + 2, area.y, 'h', dim);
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
        EntryKind::Parent => t!("<NAHORU>", "<UP>").to_string(),
        EntryKind::Dir => entry.dir_size.map_or_else(|| "<DIR>".to_string(), format::size_short),
        EntryKind::Symlink { to_dir: true, .. } => "<LINK>".to_string(),
        EntryKind::Symlink { broken: true, .. } => "<?>".to_string(),
        _ => format::size_short(entry.size),
    }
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
        _ => theme.highlight(&entry.display).unwrap_or(c.panel_fg),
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

/// Non-name columns: dimmer than the name, but follow the cursor bar.
fn meta_style(name_style: Style, cursor: bool, theme: &Theme) -> Style {
    let c = &theme.colors;
    if cursor {
        let fg = if c.cursor_keeps_color { c.status } else { c.cursor_fg };
        Style::new().fg(fg).bg(c.cursor_bg)
    } else {
        Style::new().fg(c.status).bg(name_style.bg.unwrap_or(c.panel_bg))
    }
}

/// What an icon depicts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Look {
    Parent,
    Git,
    Dir,
    DirLink,
    FileLink,
    BrokenLink,
    Special,
    Executable,
    Rust,
    Python,
    JavaScript,
    Markdown,
    Pdf,
    Archive,
    Image,
    Audio,
    Video,
    Text,
    Code,
    File,
}

impl Look {
    #[cfg(test)]
    const ALL: [Self; 20] = [
        Self::Parent,
        Self::Git,
        Self::Dir,
        Self::DirLink,
        Self::FileLink,
        Self::BrokenLink,
        Self::Special,
        Self::Executable,
        Self::Rust,
        Self::Python,
        Self::JavaScript,
        Self::Markdown,
        Self::Pdf,
        Self::Archive,
        Self::Image,
        Self::Audio,
        Self::Video,
        Self::Text,
        Self::Code,
        Self::File,
    ];

    fn of(entry: &Entry) -> Self {
        match entry.kind {
            EntryKind::Parent => Self::Parent,
            EntryKind::Dir if entry.display == ".git" => Self::Git,
            EntryKind::Dir => Self::Dir,
            EntryKind::Symlink { broken: true, .. } => Self::BrokenLink,
            EntryKind::Symlink { to_dir: true, .. } => Self::DirLink,
            EntryKind::Symlink { .. } => Self::FileLink,
            EntryKind::Device | EntryKind::Fifo | EntryKind::Socket | EntryKind::Other => Self::Special,
            EntryKind::File if entry.is_executable() => Self::Executable,
            EntryKind::File => match entry.extension().as_deref() {
                Some("rs") => Self::Rust,
                Some("py") => Self::Python,
                Some("js" | "mjs") => Self::JavaScript,
                Some("md") => Self::Markdown,
                Some("pdf") => Self::Pdf,
                Some(
                    "zip" | "tar" | "gz" | "tgz" | "xz" | "zst" | "bz2" | "7z" | "rar" | "deb" | "rpm" | "jar" | "iso",
                ) => Self::Archive,
                Some("png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "bmp" | "ico" | "heic" | "avif") => Self::Image,
                Some("mp3" | "flac" | "wav" | "ogg" | "opus" | "m4a") => Self::Audio,
                Some("mp4" | "mkv" | "avi" | "mov" | "webm") => Self::Video,
                Some(
                    "txt" | "doc" | "docx" | "odt" | "ods" | "odp" | "xls" | "xlsx" | "ppt" | "pptx" | "rtf" | "csv"
                    | "log" | "epub",
                ) => Self::Text,
                Some(
                    "c" | "h" | "cpp" | "hpp" | "ts" | "tsx" | "jsx" | "go" | "java" | "kt" | "php" | "rb" | "lua"
                    | "sh" | "html" | "css" | "json" | "toml" | "yaml" | "yml" | "xml" | "sql",
                ) => Self::Code,
                _ => Self::File,
            },
        }
    }

    /// Plain symbols, one cell wide, present in Cascadia Mono, Consolas and
    /// DejaVu Sans Mono (and so in Menlo); none has an emoji form.
    const fn simple(self) -> char {
        match self {
            Self::Parent => '↑',
            Self::Dir | Self::Git => '▸',
            Self::DirLink => '»',
            Self::FileLink => '→',
            Self::BrokenLink => '×',
            Self::Special => '◊',
            Self::Executable => '*',
            Self::Archive => '■',
            Self::Image => '☼',
            Self::Audio => '♪',
            Self::Video => '►',
            Self::Text | Self::Markdown | Self::Pdf => '≡',
            Self::Code | Self::Rust | Self::Python | Self::JavaScript => 'λ',
            Self::File => '·',
        }
    }

    /// Nerd Font code points (Font Awesome, Devicons, Octicons).
    const fn nerd(self) -> char {
        match self {
            Self::Parent => '\u{f062}',
            Self::Git => '\u{e702}',
            Self::Dir => '\u{f07b}',
            Self::DirLink => '\u{f482}',
            Self::FileLink => '\u{f481}',
            Self::BrokenLink => '\u{f127}',
            Self::Special => '\u{f0a0}',
            Self::Executable => '\u{f489}',
            Self::Rust => '\u{e7a8}',
            Self::Python => '\u{e73c}',
            Self::JavaScript => '\u{e74e}',
            Self::Markdown => '\u{e73e}',
            Self::Pdf => '\u{f1c1}',
            Self::Archive => '\u{f1c6}',
            Self::Image => '\u{f1c5}',
            Self::Audio => '\u{f1c7}',
            Self::Video => '\u{f1c8}',
            Self::Text => '\u{f15c}',
            Self::Code => '\u{f1c9}',
            Self::File => '\u{f15b}',
        }
    }
}

/// The icon for `entry` in `set`, if icons are on.
#[must_use]
pub fn icon(entry: &Entry, set: IconSet) -> Option<char> {
    match set {
        IconSet::Off => None,
        IconSet::Simple => Some(Look::of(entry).simple()),
        IconSet::Nerd => Some(Look::of(entry).nerd()),
    }
}

fn name_cell(buf: &mut Buffer, cell: Cell, y: u16, entry: &Entry, selected: bool, style: Style, theme: &Theme) {
    if cell.width < 2 {
        return;
    }
    let mark = if selected { theme.lines.selected_mark } else { ' ' };
    draw::put(buf, cell.x, y, mark, style);
    let mut x = cell.x + 1;
    let mut room = cell.width - 1;
    if let Some(icon) = icon(entry, theme.icons)
        && room > 4
    {
        draw::put(buf, x, y, icon, style);
        draw::put(buf, x + 1, y, ' ', style);
        x += 2;
        room -= 2;
    }
    let text = draw::pad(&entry.display, usize::from(room), theme.lines.truncation);
    draw::text(buf, x, y, &text, room, style);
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
            tf!(
                " Vybráno {n} {}: {} ",
                " Selected {n} {}: {} ",
                plural_t(n, ["položka", "položky", "položek"], ["item", "items"]),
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
                plural_t(totals.files, ["soubor", "soubory", "souborů"], ["file", "files"]),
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
    let title = t!(" Rychlé hledání ", " Quick search ");
    let title_w = u16::try_from(draw::width(title)).unwrap_or(0).min(rect.width.saturating_sub(4));
    draw::text(buf, rect.x + 2, rect.y, title, title_w, Theme::bold(c.dialog_title, c.dialog_bg));
    let hint = t!(" ↑↓ další · Enter vstoupit · Esc ", " ↑↓ next · Enter open · Esc ");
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn simple_icons_are_plain_single_cells() {
        use unicode_width::UnicodeWidthChar;
        for look in Look::ALL {
            let (simple, nerd) = (look.simple(), look.nerd());
            assert_eq!(simple.width(), Some(1), "{look:?}");
            assert!(!('\u{e000}'..='\u{f8ff}').contains(&simple), "{look:?} must not need a special font");
            assert!(('\u{e000}'..='\u{f8ff}').contains(&nerd), "{look:?}");
        }
        let script = Entry::new("run.sh", EntryKind::File);
        assert_eq!(icon(&script, IconSet::Simple), Some('λ'));
        assert_eq!(icon(&script, IconSet::Off), None);
        assert_eq!(icon(&Entry::new("x", EntryKind::Dir), IconSet::Simple), Some('▸'));
    }

    fn widths(cells: &[Cell]) -> Vec<(Column, u16)> {
        cells.iter().map(|c| (c.column, c.width)).collect()
    }

    #[test]
    fn full_view_layout() {
        let view = ViewSpec::parse("f", "N,S,D,T", "0,8,8,5");
        let cells = stripe_cells(&view.columns, 1, 48);
        // 48 = name + 8 + 8 + 5 + 3 separators.
        assert_eq!(widths(&cells), [(Column::Name, 24), (Column::Size, 8), (Column::Date, 8), (Column::Time, 5)]);
        assert_eq!(cells[1].x, 1 + 24 + 1);
        // Too narrow: columns drop from the right, the name keeps its minimum.
        let cells = stripe_cells(&view.columns, 0, 20);
        assert_eq!(widths(&cells), [(Column::Name, 11), (Column::Size, 8)]);
    }

    #[test]
    fn stripes_share_the_width() {
        let view = ViewSpec::parse("b", "N,N,N", "");
        let stripes = layout(&view, 1, 47);
        let extents: Vec<(u16, u16)> = stripes.iter().map(|(e, _)| *e).collect();
        assert_eq!(extents, [(1, 15), (17, 15), (33, 15)]);
        let wide = ViewSpec::parse("w", "N,S,N,S", "0,6,0,6");
        let stripes = layout(&wide, 0, 41);
        assert_eq!(widths(&stripes[1].1), [(Column::Name, 13), (Column::Size, 6)]);
    }
}
