//! Drawing the editor: a status line on top, the text below.

use std::fmt::Write as _;

use nearmc_core::{t, tf};
use nearmc_ui::draw;
use nearmc_ui::theme::Theme;
use ratatui_core::buffer::Buffer;
use ratatui_core::layout::Rect;
use ratatui_core::style::Style;

use crate::editor::Editor;

/// Draws `editor` over `area`; returns where the text cursor is.
pub fn render(buf: &mut Buffer, area: Rect, editor: &mut Editor, theme: &Theme) -> Option<(u16, u16)> {
    if area.height < 2 || area.width == 0 {
        return None;
    }
    let body = Rect::new(area.x, area.y + 1, area.width, area.height - 1);
    editor.set_size(usize::from(body.width), usize::from(body.height));
    let cursor = text(buf, body, editor, theme);
    status(buf, Rect::new(area.x, area.y, area.width, 1), editor, theme);
    cursor
}

/// The status line: file, position, character, encoding, line endings.
fn status(buf: &mut Buffer, area: Rect, editor: &Editor, theme: &Theme) {
    let c = &theme.colors;
    let style = Theme::style(c.key_label_fg, c.key_label_bg);
    draw::fill(buf, area, style);
    let (line, col) = editor.cursor();
    let mut right = String::new();
    if editor.lossy() {
        right.push_str(t!("neplatné bajty  ", "invalid bytes  "));
    }
    right.push_str(&tf!(
        "Ř {}/{}  Sl {}  ",
        "Ln {}/{}  Col {}  ",
        line + 1,
        editor.line_count(),
        editor.cursor_x() + 1
    ));
    let _ = col;
    if let Some(ch) = editor.current_char() {
        let _ = write!(right, "U+{:04X}  ", u32::from(ch));
    }
    let format = editor.format();
    right.push_str(format.encoding.name());
    if format.bom {
        right.push_str(" BOM");
    }
    right.push_str("  ");
    right.push_str(format.eol.name());
    if editor.mixed_eol() {
        right.push('*');
    }
    right.push_str("  ");
    right.push_str(if editor.overwrite() { t!("Přep", "Ovr") } else { "Ins" });
    right.push(' ');
    let right_w = draw::width(&right);
    let mark = if editor.modified() { "*" } else { " " };
    let room = usize::from(area.width).saturating_sub(right_w + 3);
    let path = editor.path().to_string_lossy();
    draw::text(buf, area.x, area.y, &format!("{mark}{}", draw::fit_left(&path, room, '…')), area.width, style);
    let x = area.x + area.width.saturating_sub(u16::try_from(right_w).unwrap_or(area.width));
    draw::text(buf, x, area.y, &right, area.width, style);
}

struct Styles {
    base: Style,
    block: Style,
    control: Style,
    control_block: Style,
}

fn text(buf: &mut Buffer, area: Rect, editor: &Editor, theme: &Theme) -> Option<(u16, u16)> {
    let c = &theme.colors;
    let styles = Styles {
        base: Theme::style(c.panel_fg, c.panel_bg),
        block: Theme::style(c.cursor_fg, c.cursor_bg),
        control: Theme::style(c.hidden, c.panel_bg),
        control_block: Theme::style(c.hidden, c.cursor_bg),
    };
    draw::fill(buf, area, styles.base);
    let (top, left) = (editor.top(), editor.left());
    let width = usize::from(area.width);
    let stream = editor.selection();
    let column = editor.column_selection();
    let rope = editor.rope();
    for (row, y) in (area.y..area.y + area.height).enumerate() {
        let line = top + row;
        if line >= editor.line_count() {
            break;
        }
        let start = rope.line_to_char(line);
        let in_column = |x: usize| column.as_ref().is_some_and(|(lines, xs)| lines.contains(&line) && xs.contains(&x));
        let mut x = 0;
        let mut last: Option<(u16, u16)> = None;
        for (col, ch) in editor.line_chars(line).into_iter().enumerate() {
            let w = editor.char_width(ch, x);
            let selected = stream.as_ref().is_some_and(|r| r.contains(&(start + col))) || in_column(x);
            if w == 0 {
                // A combining mark joins the character before it.
                if let Some(cell) = last.and_then(|p| buf.cell_mut(p)) {
                    let symbol = format!("{}{ch}", cell.symbol());
                    cell.set_symbol(&symbol);
                }
                continue;
            }
            if x + w <= left {
                x += w;
                continue;
            }
            if x >= left + width {
                break;
            }
            let (symbol, style) = match ch {
                '\t' => (" ".to_string(), if selected { styles.block } else { styles.base }),
                ch if ch.is_control() => {
                    let shown = char::from_u32(u32::from(ch) ^ 0x40).filter(|c| !c.is_control()).unwrap_or('?');
                    (shown.to_string(), if selected { styles.control_block } else { styles.control })
                }
                ch => (ch.to_string(), if selected { styles.block } else { styles.base }),
            };
            // A wide character cut by the left edge shows as a space.
            let cut = x < left;
            for i in 0..w {
                let cx = x + i;
                if cx < left || cx >= left + width {
                    continue;
                }
                let Ok(sx) = u16::try_from(cx - left) else { continue };
                let cell_style = if in_column(cx) || selected {
                    if ch.is_control() { styles.control_block } else { styles.block }
                } else {
                    style
                };
                if let Some(cell) = buf.cell_mut((area.x + sx, y)) {
                    if i == 0 && !cut && ch != '\t' {
                        cell.set_symbol(&symbol);
                        last = Some((area.x + sx, y));
                    } else if ch == '\t' || cut {
                        cell.set_symbol(" ");
                    } else {
                        // The second half of a wide character.
                        cell.set_symbol("");
                    }
                    cell.set_style(cell_style);
                }
            }
            x += w;
        }
        // A marked line feed: one cell after the end of the line.
        let end = start + editor.line_len(line);
        if stream.as_ref().is_some_and(|r| r.contains(&end)) && line + 1 < editor.line_count() {
            mark(buf, area, y, left, x..x + 1, styles.block);
        }
        // A column block reaches past short lines.
        if let Some((lines, xs)) = &column
            && lines.contains(&line)
        {
            mark(buf, area, y, left, xs.start.max(x)..xs.end, styles.block);
        }
    }
    let (line, _) = editor.cursor();
    let cx = editor.cursor_x();
    let row = line.checked_sub(top)?;
    let col = cx.checked_sub(left)?;
    (row < usize::from(area.height) && col < width)
        .then(|| (area.x + u16::try_from(col).unwrap_or(0), area.y + u16::try_from(row).unwrap_or(0)))
}

/// Gives the cells of text columns `xs` on screen row `y` the block style.
fn mark(buf: &mut Buffer, area: Rect, y: u16, left: usize, xs: std::ops::Range<usize>, style: Style) {
    let width = usize::from(area.width);
    for cx in xs.start.max(left)..xs.end.min(left + width) {
        if let Ok(sx) = u16::try_from(cx - left)
            && let Some(cell) = buf.cell_mut((area.x + sx, y))
        {
            cell.set_style(style);
        }
    }
}
