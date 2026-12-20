//! A single-line text input (command line, dialog inputs).

use ratatui_core::buffer::Buffer;
use ratatui_core::style::Style;
use unicode_width::UnicodeWidthChar;

use crate::draw;

#[derive(Clone, Debug, Default)]
pub struct TextField {
    chars: Vec<char>,
    /// Cursor position in characters.
    cursor: usize,
    /// Freshly filled: the first typed character replaces everything (like
    /// a selected default in a FAR dialog).
    fresh: bool,
    /// Shown as dots (passwords).
    masked: bool,
}

impl TextField {
    #[must_use]
    pub fn new(text: &str) -> Self {
        let chars: Vec<char> = text.chars().collect();
        Self { cursor: chars.len(), chars, fresh: false, masked: false }
    }

    /// An empty field whose text is shown as dots (a password).
    #[must_use]
    pub fn masked() -> Self {
        Self { masked: true, ..Self::default() }
    }

    /// Prefilled text that the first keystroke replaces.
    #[must_use]
    pub fn prefilled(text: &str) -> Self {
        Self { fresh: !text.is_empty(), ..Self::new(text) }
    }

    #[must_use]
    pub fn text(&self) -> String {
        self.chars.iter().collect()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.chars.is_empty()
    }

    pub fn set(&mut self, text: &str) {
        *self = Self { masked: self.masked, ..Self::new(text) };
    }

    pub fn clear(&mut self) {
        *self = Self { masked: self.masked, ..Self::default() };
    }

    pub fn insert(&mut self, c: char) {
        if self.fresh {
            self.clear();
        }
        self.chars.insert(self.cursor, c);
        self.cursor += 1;
    }

    pub fn insert_str(&mut self, text: &str) {
        for c in text.chars().filter(|c| !c.is_control()) {
            self.insert(c);
        }
    }

    pub fn backspace(&mut self) {
        if self.fresh {
            return self.clear();
        }
        if self.cursor > 0 {
            self.cursor -= 1;
            self.chars.remove(self.cursor);
        }
    }

    pub fn delete(&mut self) {
        if self.fresh {
            return self.clear();
        }
        if self.cursor < self.chars.len() {
            self.chars.remove(self.cursor);
        }
    }

    pub fn left(&mut self) {
        self.fresh = false;
        self.cursor = self.cursor.saturating_sub(1);
    }

    pub fn right(&mut self) {
        self.fresh = false;
        self.cursor = (self.cursor + 1).min(self.chars.len());
    }

    pub fn home(&mut self) {
        self.fresh = false;
        self.cursor = 0;
    }

    pub fn end(&mut self) {
        self.fresh = false;
        self.cursor = self.chars.len();
    }

    /// Draws the field in `width` cells from (x, y), scrolled so the cursor
    /// is visible. Returns the cursor's screen column.
    pub fn render(&self, buf: &mut Buffer, x: u16, y: u16, width: u16, style: Style, fresh_style: Style) -> u16 {
        let width = usize::from(width);
        draw::text(buf, x, y, &" ".repeat(width), u16::try_from(width).unwrap_or(u16::MAX), style);
        if width == 0 {
            return x;
        }
        // Widths of the characters before the cursor decide the scroll.
        let shown: Vec<char> = if self.masked { vec!['•'; self.chars.len()] } else { self.chars.clone() };
        let widths: Vec<usize> = shown.iter().map(|c| c.width().unwrap_or(0)).collect();
        let mut start = 0;
        let before = |start: usize| widths[start..self.cursor].iter().sum::<usize>();
        while start < self.cursor && before(start) >= width {
            start += 1;
        }
        let visible: String = shown[start..].iter().collect();
        let max = u16::try_from(width).unwrap_or(u16::MAX);
        draw::text(buf, x, y, &visible, max, if self.fresh { fresh_style } else { style });
        x + u16::try_from(before(start)).unwrap_or(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editing() {
        let mut field = TextField::new("ls");
        field.insert(' ');
        field.insert_str("-la");
        assert_eq!(field.text(), "ls -la");
        field.home();
        field.delete();
        assert_eq!(field.text(), "s -la");
        field.end();
        field.backspace();
        assert_eq!(field.text(), "s -l");
    }

    #[test]
    fn a_masked_field_shows_dots() {
        let mut field = TextField::masked();
        field.insert_str("tajné");
        field.clear();
        field.insert_str("heslo");
        assert_eq!(field.text(), "heslo");
        let mut buf = Buffer::empty(ratatui_core::layout::Rect::new(0, 0, 10, 1));
        let x = field.render(&mut buf, 0, 0, 10, Style::default(), Style::default());
        let drawn: String = (0..10).map(|i| buf[(i, 0)].symbol().to_string()).collect();
        assert_eq!((drawn.trim_end(), x), ("•••••", 5));
    }

    #[test]
    fn prefilled_text_is_replaced_by_typing() {
        let mut field = TextField::prefilled("old name");
        field.insert('n');
        assert_eq!(field.text(), "n");
        let mut field = TextField::prefilled("old name");
        field.end();
        field.insert('!');
        assert_eq!(field.text(), "old name!");
    }
}
