//! Low-level drawing helpers over a ratatui buffer (width-aware text,
//! fills, frames, shadows).

use ratatui_core::buffer::Buffer;
use ratatui_core::layout::Rect;
use ratatui_core::style::{Color, Style};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::theme::Frame;

/// Display width of `text` in cells.
#[must_use]
pub fn width(text: &str) -> usize {
    UnicodeWidthStr::width(text)
}

/// One character at (x, y); ignored outside the buffer.
pub fn put(buf: &mut Buffer, x: u16, y: u16, ch: char, style: Style) {
    if let Some(cell) = buf.cell_mut((x, y)) {
        cell.set_char(ch).set_style(style);
    }
}

/// Text from (x, y), at most `max` cells. Returns the cells used.
pub fn text(buf: &mut Buffer, x: u16, y: u16, text: &str, max: u16, style: Style) -> u16 {
    let area = buf.area;
    if y < area.y || y >= area.bottom() || x >= area.right() || max == 0 {
        return 0;
    }
    let max = max.min(area.right() - x);
    let (end, _) = buf.set_stringn(x, y, text, usize::from(max), style);
    end.saturating_sub(x)
}

/// A label without its `&` hot-key marker (`&&` is a literal `&`).
#[must_use]
pub fn strip_hotkey(label: &str) -> String {
    let mut out = String::with_capacity(label.len());
    let mut chars = label.chars();
    while let Some(c) = chars.next() {
        match (c, chars.clone().next()) {
            ('&', Some('&')) => {
                out.push('&');
                chars.next();
            }
            ('&', _) => {}
            _ => out.push(c),
        }
    }
    out
}

/// The hot key of a label: the character after its `&`, lowercase.
#[must_use]
pub fn hotkey(label: &str) -> Option<char> {
    let mut chars = label.chars();
    while let Some(c) = chars.next() {
        if c == '&' {
            match chars.next() {
                Some('&') => {}
                next => return next.and_then(|n| n.to_lowercase().next()),
            }
        }
    }
    None
}

/// A label with its hot key in `hot`. Returns the cells used.
pub fn label(buf: &mut Buffer, x: u16, y: u16, label: &str, max: u16, style: Style, hot: Style) -> u16 {
    let mut used = 0;
    let mut chars = label.chars();
    let mut hot_next = false;
    while let Some(c) = chars.next() {
        if c == '&' && !hot_next {
            if chars.clone().next() == Some('&') {
                chars.next();
            } else {
                hot_next = true;
                continue;
            }
        }
        let style = if hot_next { hot } else { style };
        hot_next = false;
        let mut tmp = [0; 4];
        used += text(buf, x + used, y, c.encode_utf8(&mut tmp), max.saturating_sub(used), style);
    }
    used
}

/// Fills `area` with spaces in `style`.
pub fn fill(buf: &mut Buffer, area: Rect, style: Style) {
    let area = area.intersection(buf.area);
    for y in area.top()..area.bottom() {
        for x in area.left()..area.right() {
            put(buf, x, y, ' ', style);
        }
    }
}

/// `text` cut to `width` cells, ending in `marker` when cut.
#[must_use]
pub fn fit(text: &str, width: usize, marker: char) -> String {
    if self::width(text) <= width {
        return text.to_string();
    }
    if width == 0 {
        return String::new();
    }
    let mut out = String::new();
    let mut used = 0;
    let room = width - 1;
    for c in text.chars() {
        let w = c.width().unwrap_or(0);
        if used + w > room {
            break;
        }
        out.push(c);
        used += w;
    }
    while used < room {
        out.push(' ');
        used += 1;
    }
    out.push(marker);
    out
}

/// `text` cut from the left to `width` cells (for paths): `…ong/path`.
#[must_use]
pub fn fit_left(text: &str, width: usize, marker: char) -> String {
    if self::width(text) <= width {
        return text.to_string();
    }
    if width == 0 {
        return String::new();
    }
    let mut tail: Vec<char> = Vec::new();
    let mut used = 0;
    for c in text.chars().rev() {
        let w = c.width().unwrap_or(0);
        if used + w > width - 1 {
            break;
        }
        tail.push(c);
        used += w;
    }
    std::iter::once(marker).chain(tail.into_iter().rev()).collect()
}

/// `text` padded with spaces (or cut) to exactly `width` cells.
#[must_use]
pub fn pad(text: &str, width: usize, marker: char) -> String {
    let mut out = fit(text, width, marker);
    let used = self::width(&out);
    out.extend(std::iter::repeat_n(' ', width.saturating_sub(used)));
    out
}

/// `text` right-aligned in `width` cells.
#[must_use]
pub fn pad_left(text: &str, width: usize) -> String {
    let used = self::width(text);
    if used >= width {
        return fit(text, width, '…');
    }
    let mut out: String = std::iter::repeat_n(' ', width - used).collect();
    out.push_str(text);
    out
}

/// `text` centered in `width` cells.
#[must_use]
pub fn center(text: &str, width: usize) -> String {
    let text = fit(text, width, '…');
    let used = self::width(&text);
    let left = (width - used) / 2;
    let mut out: String = std::iter::repeat_n(' ', left).collect();
    out.push_str(&text);
    out.extend(std::iter::repeat_n(' ', width - used - left));
    out
}

/// A frame around `area` (its outermost cells).
pub fn frame(buf: &mut Buffer, area: Rect, frame: &Frame, style: Style) {
    if area.width < 2 || area.height < 2 {
        return;
    }
    let (left, right, top, bottom) = (area.left(), area.right() - 1, area.top(), area.bottom() - 1);
    for x in left + 1..right {
        put(buf, x, top, frame.top, style);
        put(buf, x, bottom, frame.bottom, style);
    }
    for y in top + 1..bottom {
        put(buf, left, y, frame.left, style);
        put(buf, right, y, frame.right, style);
    }
    put(buf, left, top, frame.top_left, style);
    put(buf, right, top, frame.top_right, style);
    put(buf, left, bottom, frame.bottom_left, style);
    put(buf, right, bottom, frame.bottom_right, style);
}

/// A `width` × `height` rectangle centered in `outer`.
#[must_use]
pub fn centered(outer: Rect, width: u16, height: u16) -> Rect {
    let width = width.min(outer.width);
    let height = height.min(outer.height);
    Rect::new(outer.x + (outer.width - width) / 2, outer.y + (outer.height - height) / 2, width, height)
}

fn darken(color: Color) -> Color {
    match color {
        Color::Rgb(r, g, b) => {
            let f = |c: u8| u8::try_from(u16::from(c) * 2 / 5).unwrap_or(c);
            Color::Rgb(f(r), f(g), f(b))
        }
        other => other,
    }
}

/// The drop shadow of a box at `area`: the cells right of and below it are
/// darkened (like FAR's dialogs).
pub fn shadow(buf: &mut Buffer, area: Rect) {
    let right = Rect::new(area.right(), area.y + 1, 2, area.height);
    let below = Rect::new(area.x + 2, area.bottom(), area.width, 1);
    for rect in [right, below] {
        let rect = rect.intersection(buf.area);
        for y in rect.top()..rect.bottom() {
            for x in rect.left()..rect.right() {
                if let Some(cell) = buf.cell_mut((x, y)) {
                    cell.fg = darken(cell.fg);
                    cell.bg = darken(cell.bg);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fitting() {
        assert_eq!(fit("hello", 10, '}'), "hello");
        assert_eq!(fit("hello world", 6, '}'), "hello}");
        assert_eq!(fit("čšřžýá", 4, '…'), "čšř…");
        assert_eq!(fit("日本語", 4, '…'), "日 …");
        assert_eq!(fit_left("/home/user/projects", 10, '…'), "…/projects");
        assert_eq!(pad("ab", 4, '…'), "ab  ");
        assert_eq!(pad_left("12", 4), "  12");
        assert_eq!(center("ab", 6), "  ab  ");
    }
}
