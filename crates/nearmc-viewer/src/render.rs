//! Drawing the viewer into a ratatui buffer: the whole screen (status line
//! and text) or just the text, as in the quick view panel.

use std::fmt::Write as _;

use nearmc_core::{format, tf};
use nearmc_ui::draw;
use nearmc_ui::theme::Theme;
use ratatui_core::buffer::Buffer;
use ratatui_core::layout::Rect;
use ratatui_core::style::Style;

use crate::view::{Glyph, Mode, Viewer};

/// Full-screen viewer: status line on top, text below.
pub fn render(buf: &mut Buffer, area: Rect, viewer: &mut Viewer, theme: &Theme) {
    if area.height < 2 {
        return;
    }
    let body = Rect::new(area.x, area.y + 1, area.width, area.height - 1);
    render_body(buf, body, viewer, theme);
    status(buf, Rect::new(area.x, area.y, area.width, 1), viewer, theme);
}

fn status(buf: &mut Buffer, area: Rect, viewer: &Viewer, theme: &Theme) {
    let c = &theme.colors;
    let style = Theme::style(c.key_label_fg, c.key_label_bg);
    draw::fill(buf, area, style);
    let mut right = String::new();
    if let Some(progress) = viewer.search_progress() {
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "a percentage")]
        let percent = (progress * 100.0).floor() as u32;
        right.push_str(&tf!("Hledám… {percent} %  (Esc přeruší)  ", "Searching… {percent} %  (Esc stops)  "));
    } else if let Some(err) = viewer.read_error() {
        right.push_str(&tf!("Chyba čtení: {err}  ", "Read error: {err}  "));
    }
    right.push_str(viewer.encoding().name());
    right.push_str("  ");
    if viewer.mode() == Mode::Hex {
        let _ = write!(right, "{:0digits$X}  ", viewer.top(), digits = viewer.offset_digits());
    } else if !viewer.wraps() {
        right.push_str(&tf!("Sl {}  ", "Col {}  ", viewer.left() + 1));
    }
    right.push_str(&format::size_grouped(viewer.len()));
    right.push_str(" B");
    let _ = write!(right, "  {:>3} % ", viewer.percent());
    let right_w = draw::width(&right);
    let room = usize::from(area.width).saturating_sub(right_w + 2);
    let path = viewer.path().to_string_lossy();
    draw::text(buf, area.x, area.y, &format!(" {}", draw::fit_left(&path, room, '…')), area.width, style);
    let x = area.x + area.width.saturating_sub(u16::try_from(right_w).unwrap_or(area.width));
    draw::text(buf, x, area.y, &right, area.width, style);
}

/// Just the text (or hex rows) of `viewer` in `area`.
pub fn render_body(buf: &mut Buffer, area: Rect, viewer: &mut Viewer, theme: &Theme) {
    let c = &theme.colors;
    let base = Theme::style(c.panel_fg, c.panel_bg);
    draw::fill(buf, area, base);
    if area.width == 0 || area.height == 0 {
        return;
    }
    viewer.set_size(usize::from(area.width), usize::from(area.height));
    let styles = Styles {
        base,
        found: Theme::style(c.cursor_fg, c.cursor_bg),
        control: Theme::style(c.hidden, c.panel_bg),
        offset: Theme::style(c.header, c.panel_bg),
    };
    match viewer.mode() {
        Mode::Text => text(buf, area, viewer, &styles),
        Mode::Hex => hex(buf, area, viewer, &styles),
    }
}

struct Styles {
    base: Style,
    found: Style,
    control: Style,
    offset: Style,
}

/// Collects runs of one style and draws them.
struct Runs<'a> {
    buf: &'a mut Buffer,
    y: u16,
    x: u16,
    start: u16,
    text: String,
    style: Style,
}

impl<'a> Runs<'a> {
    const fn new(buf: &'a mut Buffer, x: u16, y: u16, style: Style) -> Self {
        Self { buf, y, x, start: x, text: String::new(), style }
    }

    fn push(&mut self, s: &str, width: u16, style: Style) {
        if style != self.style && !self.text.is_empty() {
            self.flush();
        }
        if self.text.is_empty() {
            self.start = self.x;
            self.style = style;
        }
        self.text.push_str(s);
        self.x += width;
    }

    /// A combining mark joins the character before it.
    fn mark(&mut self, c: char) {
        if !self.text.is_empty() {
            self.text.push(c);
        }
    }

    fn flush(&mut self) {
        if !self.text.is_empty() {
            let width = self.x - self.start;
            draw::text(self.buf, self.start, self.y, &self.text, width, self.style);
            self.text.clear();
        }
    }
}

fn text(buf: &mut Buffer, area: Rect, viewer: &mut Viewer, styles: &Styles) {
    let found = viewer.found();
    let left = viewer.left();
    let width = usize::from(area.width);
    let rows = viewer.text_rows();
    for (y, row) in (area.y..).zip(rows) {
        let mut runs = Runs::new(buf, area.x, y, styles.base);
        let mut col = 0;
        for glyph in &row {
            let Glyph { pos, ch, width: w } = *glyph;
            let w = usize::from(w);
            if w == 0 {
                if col > left {
                    runs.mark(ch);
                }
                continue;
            }
            let style = if found.is_some_and(|(s, e)| pos >= s && pos < e) {
                styles.found
            } else if ch.is_control() && ch != '\t' {
                styles.control
            } else {
                styles.base
            };
            let end = col + w;
            col = end;
            if end <= left {
                continue;
            }
            // Cells of this character that are on the screen.
            let first = end - w;
            let visible_from = first.max(left);
            let visible_to = end.min(left + width);
            if visible_from >= visible_to {
                break;
            }
            let cells = u16::try_from(visible_to - visible_from).unwrap_or(0);
            if ch == '\t' || first < left || end > left + width {
                // A tab, or a wide character cut by an edge.
                runs.push(&" ".repeat(usize::from(cells)), cells, style);
            } else if ch.is_control() {
                runs.push("·", 1, style);
            } else {
                runs.push(ch.encode_utf8(&mut [0; 4]), cells, style);
            }
            if end >= left + width {
                break;
            }
        }
        runs.flush();
    }
}

fn hex(buf: &mut Buffer, area: Rect, viewer: &mut Viewer, styles: &Styles) {
    let found = viewer.found();
    let columns = viewer.hex_columns();
    let digits = viewer.offset_digits();
    let rows = viewer.hex_rows();
    let text_x = digits + 2 + columns * 3 + columns / 8;
    for (y, (offset, bytes)) in (area.y..).zip(rows) {
        let mut runs = Runs::new(buf, area.x, y, styles.offset);
        runs.push(&format!("{offset:0digits$X}: "), u16::try_from(digits + 2).unwrap_or(0), styles.offset);
        for (i, &byte) in bytes.iter().enumerate() {
            let pos = offset + i as u64;
            let style = if found.is_some_and(|(s, e)| pos >= s && pos < e) { styles.found } else { styles.base };
            if i > 0 && i % 8 == 0 {
                runs.push(" ", 1, styles.base);
            }
            runs.push(&format!("{byte:02X}"), 2, style);
            runs.push(" ", 1, styles.base);
        }
        runs.flush();
        let mut runs = Runs::new(buf, area.x + u16::try_from(text_x).unwrap_or(0), y, styles.base);
        for (i, &byte) in bytes.iter().enumerate() {
            let pos = offset + i as u64;
            let style = if found.is_some_and(|(s, e)| pos >= s && pos < e) { styles.found } else { styles.base };
            runs.push(viewer.hex_char(byte).encode_utf8(&mut [0; 4]), 1, style);
        }
        runs.flush();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nearmc_ui::{LineStyle, PaletteKind};

    fn line(buf: &Buffer, y: u16) -> String {
        (0..buf.area.width).map(|x| buf[(x, y)].symbol().to_string()).collect::<String>()
    }

    #[test]
    fn draws_status_and_text() {
        let theme = Theme::new(LineStyle::Modern, PaletteKind::Dark);
        let mut viewer = Viewer::from_bytes("soubor.txt", "Ahoj\tsvěte\n日本語\n".as_bytes().to_vec());
        let area = Rect::new(0, 0, 40, 4);
        let mut buf = Buffer::empty(area);
        render(&mut buf, area, &mut viewer, &theme);
        assert!(line(&buf, 0).starts_with(" soubor.txt"));
        assert!(line(&buf, 0).contains("UTF-8"));
        assert!(line(&buf, 1).starts_with("Ahoj    světe"));
        // The second cell of a wide character is blank.
        assert!(line(&buf, 2).starts_with("日 本 語"), "{:?}", line(&buf, 2));
    }

    #[test]
    fn draws_hex() {
        let theme = Theme::new(LineStyle::Modern, PaletteKind::Dark);
        let mut viewer = Viewer::from_bytes("b", b"Hello\0\x01binary".to_vec());
        let area = Rect::new(0, 0, 80, 3);
        let mut buf = Buffer::empty(area);
        render_body(&mut buf, area, &mut viewer, &theme);
        let first = line(&buf, 0);
        assert!(first.starts_with("00000000: 48 65 6C 6C 6F 00 01 62  69 6E 61 72 79"), "{first}");
        assert!(first.contains("Hello..binary"));
    }
}
