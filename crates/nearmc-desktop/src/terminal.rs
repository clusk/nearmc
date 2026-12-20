//! The terminal inside the window: the shell's output goes through a VTE
//! parser into a grid (`alacritty_terminal`, as in uwterm), which is drawn
//! as the same cells as the panels.

use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};

use alacritty_terminal::event::{Event, EventListener, WindowSize};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line, Point, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::color::Colors;
use alacritty_terminal::term::{Config, Term, TermMode};
use alacritty_terminal::vte::ansi::{self, CursorShape, NamedColor, Processor};
use nearmc_app::{Buffer, Key, KeyCode, Mods};
use ratatui_core::style::{Color, Modifier};

use crate::renderer;

/// The background of selected text.
const SELECTION_BG: Color = Color::Rgb(0x26, 0x4f, 0x78);

/// What a mouse drag selects.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelectionKind {
    Chars,
    /// A double click: whole words.
    Words,
    /// A triple click: whole lines.
    Lines,
}

/// A mouse event for a program that asked for the mouse.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseButton {
    Left,
    Middle,
    Right,
    WheelUp,
    WheelDown,
}

/// Lines kept above the screen.
const SCROLLBACK: usize = 10_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Size {
    cols: u16,
    rows: u16,
}

impl Dimensions for Size {
    fn total_lines(&self) -> usize {
        usize::from(self.rows)
    }

    fn screen_lines(&self) -> usize {
        usize::from(self.rows)
    }

    fn columns(&self) -> usize {
        usize::from(self.cols)
    }
}

/// Requests from the emulated program that need an answer.
enum Captured {
    Reply(Vec<u8>),
    Color(usize, Arc<dyn Fn(ansi::Rgb) -> String + Send + Sync>),
    TextAreaSize(Arc<dyn Fn(WindowSize) -> String + Send + Sync>),
    Title(String),
}

#[derive(Clone)]
struct Listener(Sender<Captured>);

impl EventListener for Listener {
    fn send_event(&self, event: Event) {
        let captured = match event {
            Event::PtyWrite(text) => Captured::Reply(text.into_bytes()),
            Event::ColorRequest(index, format) => Captured::Color(index, format),
            Event::TextAreaSizeRequest(format) => Captured::TextAreaSize(format),
            Event::Title(title) => Captured::Title(title),
            _ => return,
        };
        let _ = self.0.send(captured);
    }
}

pub struct Terminal {
    term: Term<Listener>,
    parser: Processor,
    events: Receiver<Captured>,
    size: Size,
    cell_px: (u16, u16),
    title: Option<String>,
}

impl Terminal {
    #[must_use]
    pub fn new(cols: u16, rows: u16) -> Self {
        let (tx, events) = mpsc::channel();
        let size = Size { cols: cols.max(1), rows: rows.max(1) };
        let config = Config { scrolling_history: SCROLLBACK, ..Config::default() };
        Self {
            term: Term::new(config, &size, Listener(tx)),
            parser: Processor::new(),
            events,
            size,
            cell_px: (0, 0),
            title: None,
        }
    }

    /// Output of the shell and its programs.
    pub fn advance(&mut self, bytes: &[u8]) {
        self.parser.advance(&mut self.term, bytes);
    }

    pub fn resize(&mut self, cols: u16, rows: u16) {
        let size = Size { cols: cols.max(1), rows: rows.max(1) };
        if size != self.size {
            self.size = size;
            self.term.resize(size);
        }
    }

    #[must_use]
    pub const fn size(&self) -> (u16, u16) {
        (self.size.cols, self.size.rows)
    }

    /// For programs that ask how big a cell is (`CSI 14 t`).
    pub const fn set_cell_pixels(&mut self, width: u16, height: u16) {
        self.cell_px = (width, height);
    }

    /// The window title the program set, if any.
    #[must_use]
    pub fn title(&self) -> Option<&str> {
        self.title.as_deref()
    }

    /// Scrolls through history; positive is up (older output).
    pub fn scroll(&mut self, lines: i32) {
        self.term.scroll_display(Scroll::Delta(lines));
    }

    /// The first row on screen, counted from the oldest line kept.
    #[must_use]
    pub fn top_line(&self) -> usize {
        let grid = self.term.grid();
        grid.history_size().saturating_sub(grid.display_offset())
    }

    /// How many lines of history the screen is scrolled back.
    #[must_use]
    pub fn display_offset(&self) -> usize {
        self.term.grid().display_offset()
    }

    pub fn scroll_to_bottom(&mut self) {
        self.term.scroll_display(Scroll::Bottom);
    }

    /// Starts a selection at a screen cell.
    pub fn select_start(&mut self, col: u16, row: u16, kind: SelectionKind) {
        let ty = match kind {
            SelectionKind::Chars => SelectionType::Simple,
            SelectionKind::Words => SelectionType::Semantic,
            SelectionKind::Lines => SelectionType::Lines,
        };
        let point = self.point(col, row);
        self.term.selection = Some(Selection::new(ty, point, Side::Left));
    }

    /// Moves the selection's end to a screen cell.
    pub fn select_to(&mut self, col: u16, row: u16) {
        let point = self.point(col, row);
        if let Some(selection) = self.term.selection.as_mut() {
            selection.update(point, Side::Right);
        }
    }

    pub fn select_clear(&mut self) {
        self.term.selection = None;
    }

    /// The selected text, if anything is selected.
    #[must_use]
    pub fn selection(&self) -> Option<String> {
        self.term.selection_to_string().filter(|text| !text.is_empty())
    }

    /// A screen cell as a grid point (the screen may show history).
    fn point(&self, col: u16, row: u16) -> Point {
        let offset = i32::try_from(self.term.grid().display_offset()).unwrap_or(0);
        let row = i32::from(row.min(self.size.rows.saturating_sub(1)));
        let col = usize::from(col.min(self.size.cols.saturating_sub(1)));
        Point::new(Line(row - offset), Column(col))
    }

    /// The program wants the mouse (mc, htop, vim with `mouse=a`).
    #[must_use]
    pub fn wants_mouse(&self) -> bool {
        self.term.mode().intersects(TermMode::MOUSE_MODE)
    }

    /// A full-screen program without the mouse (less, man): the wheel
    /// sends arrow keys, as other terminals do.
    #[must_use]
    pub fn wheel_as_arrows(&self) -> bool {
        self.term.mode().contains(TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL)
    }

    /// Whether the program wants to hear about moves with a button held.
    #[must_use]
    pub fn wants_drags(&self) -> bool {
        self.term.mode().intersects(TermMode::MOUSE_DRAG | TermMode::MOUSE_MOTION)
    }

    /// A mouse event as the program asked for it (SGR or the old X10
    /// encoding); `None` when it does not want the mouse.
    #[must_use]
    pub fn encode_mouse(
        &self,
        button: MouseButton,
        pressed: bool,
        moved: bool,
        col: u16,
        row: u16,
        mods: Mods,
    ) -> Option<Vec<u8>> {
        let term_mode = *self.term.mode();
        if !term_mode.intersects(TermMode::MOUSE_MODE) {
            return None;
        }
        let mut code: u8 = match button {
            MouseButton::Left => 0,
            MouseButton::Middle => 1,
            MouseButton::Right => 2,
            MouseButton::WheelUp => 64,
            MouseButton::WheelDown => 65,
        };
        if moved {
            code += 32;
        }
        code += u8::from(mods.shift) * 4 + u8::from(mods.alt) * 8 + u8::from(mods.ctrl) * 16;
        let (x, y) = (u32::from(col) + 1, u32::from(row) + 1);
        if term_mode.contains(TermMode::SGR_MOUSE) {
            let end = if pressed { 'M' } else { 'm' };
            return Some(format!("\x1b[<{code};{x};{y}{end}").into_bytes());
        }
        // X10: release is button 3; coordinates only up to 223.
        let code = if pressed { code } else { 3 + (code & !3) };
        let byte = |v: u32| u8::try_from(32 + v).ok();
        Some(vec![0x1b, b'[', b'M', 32 + code, byte(x)?, byte(y)?])
    }

    /// Pasted text: bracketed when the program asked for it, so that a shell
    /// does not run it line by line.
    #[must_use]
    pub fn encode_paste(&self, text: &str) -> Vec<u8> {
        if self.term.mode().contains(TermMode::BRACKETED_PASTE) {
            let mut out = b"\x1b[200~".to_vec();
            // An ESC inside could end the bracket early.
            out.extend(text.bytes().filter(|&b| b != 0x1b));
            out.extend_from_slice(b"\x1b[201~");
            out
        } else {
            text.replace("\r\n", "\r").replace('\n', "\r").into_bytes()
        }
    }

    /// Bytes to send back to the program: answers to its queries (cursor
    /// position, colors, size).
    pub fn replies(&mut self) -> Vec<Vec<u8>> {
        let mut out = Vec::new();
        while let Ok(captured) = self.events.try_recv() {
            match captured {
                Captured::Reply(bytes) => out.push(bytes),
                Captured::Color(index, format) => {
                    let [r, g, b] = self.term.colors()[index].map_or_else(
                        || match u8::try_from(index) {
                            Ok(i) => renderer::rgb_of(Color::Indexed(i)),
                            Err(_) if index == 257 => renderer::DEFAULT_BG,
                            Err(_) => renderer::DEFAULT_FG,
                        },
                        |c| [c.r, c.g, c.b],
                    );
                    out.push(format(ansi::Rgb { r, g, b }).into_bytes());
                }
                Captured::TextAreaSize(format) => {
                    let size = WindowSize {
                        num_lines: self.size.rows,
                        num_cols: self.size.cols,
                        cell_width: self.cell_px.0,
                        cell_height: self.cell_px.1,
                    };
                    out.push(format(size).into_bytes());
                }
                Captured::Title(title) => self.title = Some(title),
            }
        }
        out
    }

    /// Encodes a key for the program, as xterm does.
    #[must_use]
    pub fn encode(&self, key: Key) -> Option<Vec<u8>> {
        encode_key(key, *self.term.mode())
    }

    /// Draws the screen into `buf` (which has the terminal's size); returns
    /// the cursor.
    pub fn render(&self, buf: &mut Buffer) -> Option<(u16, u16)> {
        let area = buf.area;
        let content = self.term.renderable_content();
        let colors = content.colors;
        let selection = content.selection;
        let offset = self.term.grid().display_offset();
        let grid = self.term.grid();
        let offset_lines = i32::try_from(offset).unwrap_or(0);
        let rows = area.height.min(self.size.rows);
        let cols = area.width.min(self.size.cols);
        for y in 0..rows {
            let line = Line(i32::from(y) - offset_lines);
            let row = &grid[line];
            for x in 0..cols {
                let source = &row[Column(usize::from(x))];
                let cell = &mut buf[(area.x + x, area.y + y)];
                if source.flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER) {
                    cell.set_symbol(" ");
                } else {
                    let mut symbol = String::from(source.c);
                    if let Some(extra) = source.zerowidth() {
                        symbol.extend(extra);
                    }
                    cell.set_symbol(&symbol);
                }
                let mut fg = resolve(source.fg, colors, renderer::DEFAULT_FG);
                let mut bg = resolve(source.bg, colors, renderer::DEFAULT_BG);
                if source.flags.contains(Flags::INVERSE) {
                    std::mem::swap(&mut fg, &mut bg);
                }
                if source.flags.contains(Flags::HIDDEN) {
                    fg = bg;
                }
                if selection.is_some_and(|s| s.contains(Point::new(line, Column(usize::from(x))))) {
                    bg = SELECTION_BG;
                }
                cell.fg = fg;
                cell.bg = bg;
                let mut modifier = Modifier::empty();
                for (flag, m) in [
                    (Flags::BOLD, Modifier::BOLD),
                    (Flags::ITALIC, Modifier::ITALIC),
                    (Flags::DIM, Modifier::DIM),
                    (Flags::STRIKEOUT, Modifier::CROSSED_OUT),
                ] {
                    if source.flags.contains(flag) {
                        modifier |= m;
                    }
                }
                if source.flags.intersects(Flags::ALL_UNDERLINES) {
                    modifier |= Modifier::UNDERLINED;
                }
                cell.modifier = modifier;
            }
        }
        let cursor = content.cursor;
        let visible = content.mode.contains(TermMode::SHOW_CURSOR) && cursor.shape != CursorShape::Hidden;
        let row = cursor.point.line.0 + offset_lines;
        (visible && (0..i32::from(rows)).contains(&row)).then(|| {
            let col = u16::try_from(cursor.point.column.0).unwrap_or(0).min(cols.saturating_sub(1));
            (area.x + col, area.y + u16::try_from(row).unwrap_or(0))
        })
    }

    /// The screen as text, one line per row, for tests.
    #[must_use]
    pub fn screen_text(&self) -> String {
        let mut buf = Buffer::empty(ratatui_core::layout::Rect::new(0, 0, self.size.cols, self.size.rows));
        let _ = self.render(&mut buf);
        let mut out = String::new();
        for y in 0..self.size.rows {
            let line: String = (0..self.size.cols).map(|x| buf[(x, y)].symbol().to_string()).collect();
            out.push_str(line.trim_end());
            out.push('\n');
        }
        out
    }
}

/// A cell color: the program's own palette changes first; the default
/// colors become concrete ones so that inverse video works.
fn resolve(color: ansi::Color, colors: &Colors, default: [u8; 3]) -> Color {
    let rgb = |c: ansi::Rgb| Color::Rgb(c.r, c.g, c.b);
    match color {
        ansi::Color::Spec(c) => rgb(c),
        ansi::Color::Indexed(i) => colors[usize::from(i)].map_or(Color::Indexed(i), rgb),
        ansi::Color::Named(name) => {
            if let Some(c) = colors[name] {
                return rgb(c);
            }
            match name {
                NamedColor::Black | NamedColor::DimBlack => Color::Black,
                NamedColor::Red | NamedColor::DimRed => Color::Red,
                NamedColor::Green | NamedColor::DimGreen => Color::Green,
                NamedColor::Yellow | NamedColor::DimYellow => Color::Yellow,
                NamedColor::Blue | NamedColor::DimBlue => Color::Blue,
                NamedColor::Magenta | NamedColor::DimMagenta => Color::Magenta,
                NamedColor::Cyan | NamedColor::DimCyan => Color::Cyan,
                NamedColor::White | NamedColor::DimWhite => Color::Gray,
                NamedColor::BrightBlack => Color::DarkGray,
                NamedColor::BrightRed => Color::LightRed,
                NamedColor::BrightGreen => Color::LightGreen,
                NamedColor::BrightYellow => Color::LightYellow,
                NamedColor::BrightBlue => Color::LightBlue,
                NamedColor::BrightMagenta => Color::LightMagenta,
                NamedColor::BrightCyan => Color::LightCyan,
                NamedColor::BrightWhite => Color::White,
                _ => {
                    let [r, g, b] = default;
                    Color::Rgb(r, g, b)
                }
            }
        }
    }
}

/// xterm key sequences; DECCKM (application cursor keys) honored.
fn encode_key(key: Key, mode: TermMode) -> Option<Vec<u8>> {
    let Key { code, mods, .. } = key;
    let app_cursor = mode.contains(TermMode::APP_CURSOR);
    let mut out = Vec::with_capacity(8);
    let alt = |out: &mut Vec<u8>| {
        if mods.alt {
            out.push(0x1b);
        }
    };
    match code {
        KeyCode::Char(c) => {
            alt(&mut out);
            if mods.ctrl {
                out.push(ctrl_byte(c)?);
            } else {
                let mut buf = [0u8; 4];
                out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
            }
        }
        KeyCode::Enter => {
            alt(&mut out);
            out.push(b'\r');
            if mode.contains(TermMode::LINE_FEED_NEW_LINE) {
                out.push(b'\n');
            }
        }
        KeyCode::Backspace => {
            alt(&mut out);
            out.push(if mods.ctrl { 0x08 } else { 0x7f });
        }
        KeyCode::Tab => out.push(b'\t'),
        KeyCode::BackTab => out.extend_from_slice(b"\x1b[Z"),
        KeyCode::Esc => out.push(0x1b),
        KeyCode::Up => cursor_key(&mut out, b'A', mods, app_cursor),
        KeyCode::Down => cursor_key(&mut out, b'B', mods, app_cursor),
        KeyCode::Right => cursor_key(&mut out, b'C', mods, app_cursor),
        KeyCode::Left => cursor_key(&mut out, b'D', mods, app_cursor),
        KeyCode::Home => cursor_key(&mut out, b'H', mods, app_cursor),
        KeyCode::End => cursor_key(&mut out, b'F', mods, app_cursor),
        KeyCode::Insert => tilde_key(&mut out, 2, mods),
        KeyCode::Delete => tilde_key(&mut out, 3, mods),
        KeyCode::PageUp => tilde_key(&mut out, 5, mods),
        KeyCode::PageDown => tilde_key(&mut out, 6, mods),
        KeyCode::F(n @ 1..=4) => {
            let last = b"PQRS"[usize::from(n - 1)];
            match xterm_param(mods) {
                None => out.extend_from_slice(&[0x1b, b'O', last]),
                Some(p) => out.extend_from_slice(format!("\x1b[1;{p}{}", char::from(last)).as_bytes()),
            }
        }
        KeyCode::F(n @ 5..=12) => {
            const CODES: [u8; 8] = [15, 17, 18, 19, 20, 21, 23, 24];
            tilde_key(&mut out, CODES[usize::from(n - 5)], mods);
        }
        KeyCode::F(_) => return None,
    }
    Some(out)
}

/// xterm's modifier parameter (`1 + shift + 2·alt + 4·ctrl`).
fn xterm_param(mods: Mods) -> Option<u8> {
    let bits = u8::from(mods.shift) | (u8::from(mods.alt) << 1) | (u8::from(mods.ctrl) << 2);
    (bits != 0).then_some(1 + bits)
}

fn cursor_key(out: &mut Vec<u8>, last: u8, mods: Mods, app_cursor: bool) {
    match xterm_param(mods) {
        Some(p) => out.extend_from_slice(format!("\x1b[1;{p}{}", char::from(last)).as_bytes()),
        None if app_cursor => out.extend_from_slice(&[0x1b, b'O', last]),
        None => out.extend_from_slice(&[0x1b, b'[', last]),
    }
}

fn tilde_key(out: &mut Vec<u8>, code: u8, mods: Mods) {
    match xterm_param(mods) {
        Some(p) => out.extend_from_slice(format!("\x1b[{code};{p}~").as_bytes()),
        None => out.extend_from_slice(format!("\x1b[{code}~").as_bytes()),
    }
}

/// Ctrl+`c` as a control code (Ctrl+A → 1, Ctrl+[ → ESC, Ctrl+Space → NUL).
fn ctrl_byte(c: char) -> Option<u8> {
    let byte = u8::try_from(c).ok()?;
    match c {
        'a'..='z' => Some(byte - b'a' + 1),
        'A'..='Z' => Some(byte - b'A' + 1),
        ' ' | '@' | '2' => Some(0),
        '[' | '3' => Some(0x1b),
        '\\' | '4' => Some(0x1c),
        ']' | '5' => Some(0x1d),
        '^' | '6' => Some(0x1e),
        '_' | '-' | '7' => Some(0x1f),
        '?' | '8' => Some(0x7f),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(code: KeyCode, mods: Mods) -> Key {
        Key { code, mods, keypad: false }
    }

    #[test]
    fn text_colors_and_cursor() {
        let mut t = Terminal::new(20, 4);
        t.advance(b"hello\r\n\x1b[31mred\x1b[0m \x1b[7minv\x1b[0m");
        assert_eq!(t.screen_text(), "hello\nred inv\n\n\n");
        let mut buf = Buffer::empty(ratatui_core::layout::Rect::new(0, 0, 20, 4));
        let cursor = t.render(&mut buf);
        assert_eq!(cursor, Some((7, 1)));
        assert_eq!(buf[(0, 1)].fg, Color::Red);
        let [r, g, b] = renderer::DEFAULT_FG;
        assert_eq!(buf[(4, 1)].bg, Color::Rgb(r, g, b), "inverse video");
    }

    #[test]
    fn queries_are_answered_and_history_scrolls() {
        let mut t = Terminal::new(10, 2);
        t.advance(b"\x1b[2;3H\x1b[6n");
        assert_eq!(t.replies(), [b"\x1b[2;3R".to_vec()]);
        t.advance(b"\x1b[2J\x1b[Hl1\r\nl2\r\nl3\r\nl4");
        t.scroll(2);
        assert!(t.screen_text().starts_with("l1\n"), "{:?}", t.screen_text());
        t.scroll_to_bottom();
        assert_eq!(t.screen_text(), "l3\nl4\n");
        t.resize(30, 5);
        assert_eq!(t.size(), (30, 5));
    }

    #[test]
    fn selection_and_paste() {
        let mut t = Terminal::new(20, 3);
        t.advance(b"one two\r\nthree");
        t.select_start(0, 0, SelectionKind::Chars);
        t.select_to(2, 0);
        assert_eq!(t.selection().as_deref(), Some("one"));
        let mut buf = Buffer::empty(ratatui_core::layout::Rect::new(0, 0, 20, 3));
        let _ = t.render(&mut buf);
        assert_eq!((buf[(1, 0)].bg, buf[(4, 0)].bg == SELECTION_BG), (SELECTION_BG, false));
        t.select_start(5, 0, SelectionKind::Words);
        assert_eq!(t.selection().as_deref(), Some("two"));
        t.select_start(1, 1, SelectionKind::Lines);
        assert_eq!(t.selection().as_deref(), Some("three\n"));
        t.select_clear();
        assert_eq!(t.selection(), None);

        assert_eq!(t.encode_paste("a\nb"), b"a\rb");
        t.advance(b"\x1b[?2004h");
        assert_eq!(t.encode_paste("ls\x1b"), b"\x1b[200~ls\x1b[201~");
    }

    #[test]
    fn mouse_for_programs() {
        let mut t = Terminal::new(20, 3);
        assert!(!t.wants_mouse());
        assert_eq!(t.encode_mouse(MouseButton::Left, true, false, 0, 0, Mods::NONE), None);
        t.advance(b"\x1b[?1000h");
        assert!(t.wants_mouse() && !t.wants_drags());
        assert_eq!(t.encode_mouse(MouseButton::Left, true, false, 1, 2, Mods::NONE), Some(b"\x1b[M \"#".to_vec()));
        assert_eq!(t.encode_mouse(MouseButton::Left, false, false, 1, 2, Mods::NONE), Some(b"\x1b[M#\"#".to_vec()));
        t.advance(b"\x1b[?1006h\x1b[?1002h");
        assert!(t.wants_drags());
        assert_eq!(t.encode_mouse(MouseButton::Right, false, false, 4, 0, Mods::NONE), Some(b"\x1b[<2;5;1m".to_vec()));
        assert_eq!(
            t.encode_mouse(MouseButton::WheelUp, true, false, 0, 0, Mods::CTRL),
            Some(b"\x1b[<80;1;1M".to_vec())
        );
        assert_eq!(t.encode_mouse(MouseButton::Left, true, true, 0, 0, Mods::NONE), Some(b"\x1b[<32;1;1M".to_vec()));
    }

    #[test]
    fn keys() {
        let t = Terminal::new(10, 2);
        assert_eq!(t.encode(key(KeyCode::Char('c'), Mods::CTRL)), Some(vec![3]));
        assert_eq!(t.encode(key(KeyCode::Char('ž'), Mods::NONE)), Some("ž".as_bytes().to_vec()));
        assert_eq!(t.encode(key(KeyCode::Up, Mods::NONE)), Some(b"\x1b[A".to_vec()));
        assert_eq!(t.encode(key(KeyCode::Left, Mods::CTRL)), Some(b"\x1b[1;5D".to_vec()));
        assert_eq!(t.encode(key(KeyCode::F(5), Mods::NONE)), Some(b"\x1b[15~".to_vec()));
        assert_eq!(t.encode(key(KeyCode::F(1), Mods::SHIFT)), Some(b"\x1b[1;2P".to_vec()));
        assert_eq!(t.encode(key(KeyCode::Char('x'), Mods::ALT)), Some(b"\x1bx".to_vec()));
        assert_eq!(t.encode(key(KeyCode::Enter, Mods::NONE)), Some(b"\r".to_vec()));
    }
}
