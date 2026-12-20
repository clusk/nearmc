//! The viewer state: a file, how to show it (text or hex, wrapped or not,
//! which encoding) and where in it the screen is.
//!
//! Positions are byte offsets. In text mode the screen starts at the start
//! of a row: a line, or a piece of a wrapped line. Lines are found by
//! scanning for line feeds around the screen, so nothing is read ahead and
//! files of any size open at once.

use std::io;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use unicode_width::UnicodeWidthChar;

use crate::encoding::{self, Detection, Encoding};
use crate::search::{Outcome, Pattern, Query, Search};
use crate::source::Source;

/// Lines longer than this many bytes are cut into pieces.
pub const MAX_LINE: u64 = 64 * 1024;
/// How often a file is checked for growth.
const CHECK_EVERY: Duration = Duration::from_millis(500);
/// Bytes looked at to guess the encoding.
const SAMPLE: usize = 64 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Text,
    Hex,
}

/// A character on the screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Glyph {
    pub pos: u64,
    pub ch: char,
    /// Cells it takes (tabs: up to the next stop; combining marks: 0).
    pub width: u8,
}

/// A line laid out into rows.
struct Line {
    start: u64,
    glyphs: Vec<Glyph>,
    /// Rows as ranges of `glyphs`.
    rows: Vec<Range<usize>>,
    /// Where the next line starts.
    next: u64,
}

impl Line {
    fn row_start(&self, row: &Range<usize>) -> u64 {
        self.glyphs.get(row.start).map_or(self.start, |g| g.pos)
    }
}

/// Cells a character takes; control characters show as one mark.
fn char_width(c: char) -> usize {
    if c.is_control() { 1 } else { UnicodeWidthChar::width(c).unwrap_or(1) }
}

/// Cuts `glyphs` into rows at most `width` cells wide, at spaces where
/// possible; one row when `width` is `None`. Sets glyph widths.
fn wrap(glyphs: &mut [Glyph], width: Option<usize>, tab: usize) -> Vec<Range<usize>> {
    let mut rows = Vec::new();
    let (mut row_start, mut col, mut space) = (0, 0, None);
    let mut i = 0;
    while i < glyphs.len() {
        let c = glyphs[i].ch;
        let w = if c == '\t' { tab - col % tab } else { char_width(c) };
        if let Some(width) = width
            && col + w > width
            && i > row_start
        {
            let cut = space.filter(|&s| s > row_start).unwrap_or(i);
            rows.push(row_start..cut);
            (row_start, col, space, i) = (cut, 0, None, cut);
            continue;
        }
        glyphs[i].width = u8::try_from(w).unwrap_or(u8::MAX);
        col += w;
        i += 1;
        if c == ' ' || c == '\t' {
            space = Some(i);
        }
    }
    rows.push(row_start..glyphs.len());
    rows
}

/// What the layout depends on: length, encoding, mode, wrapping, size.
type LayoutKey = (u64, &'static str, Mode, bool, usize, usize);

pub struct Viewer {
    path: PathBuf,
    src: Source,
    detected: Detection,
    encoding: Encoding,
    mode: Mode,
    wrap: bool,
    tab: usize,
    /// Start of the first row on the screen.
    top: u64,
    /// Horizontal scroll in cells (text without wrapping).
    left: usize,
    /// Size of the text area at the last render.
    width: usize,
    height: usize,
    /// Where the screen ended at the last render.
    bottom: u64,
    found: Option<(u64, u64)>,
    search: Option<Search>,
    last_query: Option<Query>,
    checked: Instant,
    /// The top that shows the end of the file, for the layout it was
    /// computed for.
    end_cache: Option<(LayoutKey, u64)>,
}

impl Viewer {
    /// Opens a file, guessing its encoding; binary files start in hex.
    ///
    /// # Errors
    /// When the file cannot be read.
    pub fn open(path: &Path) -> io::Result<Self> {
        Ok(Self::new(path.to_path_buf(), Source::open(path)?))
    }

    /// A viewer over bytes in memory.
    #[must_use]
    #[allow(clippy::needless_pass_by_value, reason = "callers hand over what they built")]
    pub fn from_bytes(name: &str, data: Vec<u8>) -> Self {
        Self::new(PathBuf::from(name), Source::memory(&data))
    }

    fn new(path: PathBuf, mut src: Source) -> Self {
        let sample = src.read(0, SAMPLE);
        let detected = encoding::detect(&sample, sample.len() as u64 >= src.len());
        Self {
            path,
            src,
            detected,
            encoding: detected.encoding,
            mode: if detected.binary { Mode::Hex } else { Mode::Text },
            wrap: true,
            tab: 8,
            top: detected.bom,
            left: 0,
            width: 80,
            height: 24,
            bottom: 0,
            found: None,
            search: None,
            last_query: None,
            checked: Instant::now(),
            end_cache: None,
        }
    }

    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Shows `path` as the name of what is viewed (a copy unpacked from an
    /// archive shows where it came from).
    pub fn set_path(&mut self, path: PathBuf) {
        self.path = path;
    }

    #[must_use]
    pub const fn len(&self) -> u64 {
        self.src.len()
    }

    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.src.is_empty()
    }

    #[must_use]
    pub const fn encoding(&self) -> Encoding {
        self.encoding
    }

    /// The encoding the file seemed to be in.
    #[must_use]
    pub const fn detected(&self) -> Encoding {
        self.detected.encoding
    }

    #[must_use]
    pub const fn mode(&self) -> Mode {
        self.mode
    }

    #[must_use]
    pub const fn wraps(&self) -> bool {
        self.wrap
    }

    #[must_use]
    pub const fn top(&self) -> u64 {
        self.top
    }

    #[must_use]
    pub const fn left(&self) -> usize {
        self.left
    }

    #[must_use]
    pub const fn found(&self) -> Option<(u64, u64)> {
        self.found
    }

    #[must_use]
    pub fn read_error(&self) -> Option<&str> {
        self.src.error.as_deref()
    }

    pub const fn set_tab(&mut self, tab: usize) {
        self.tab = if tab == 0 { 8 } else { tab };
    }

    /// Whether the end of the file was on the screen at the last render.
    #[must_use]
    pub const fn at_end(&self) -> bool {
        self.bottom >= self.src.len()
    }

    /// How far down the screen's end is, 0–100.
    #[must_use]
    pub fn percent(&self) -> u64 {
        let len = self.src.len();
        if len == 0 {
            100
        } else {
            u64::try_from(u128::from(self.bottom.min(len)) * 100 / u128::from(len)).unwrap_or(100)
        }
    }

    /// Where text starts (after a byte order mark of the encoding in use).
    fn origin(&self) -> u64 {
        if self.encoding == self.detected.encoding { self.detected.bom } else { 0 }
    }

    fn align(&self, pos: u64) -> u64 {
        pos - pos % self.encoding.unit()
    }

    /// Bytes per hex row for the current width.
    #[must_use]
    pub fn hex_columns(&self) -> usize {
        let digits = self.offset_digits();
        [16, 8].into_iter().find(|&n| digits + 2 + n * 3 + n / 8 + n <= self.width).unwrap_or(4)
    }

    /// Hex digits of offsets.
    #[must_use]
    pub fn offset_digits(&self) -> usize {
        let bits = 64 - self.src.len().leading_zeros() as usize;
        bits.div_ceil(4).max(8)
    }

    // ---- settings --------------------------------------------------------

    /// Sets the text area size; called by the renderer.
    pub fn set_size(&mut self, width: usize, height: usize) {
        let width = width.max(1);
        let height = height.max(1);
        if (width, height) == (self.width, self.height) {
            return;
        }
        let relayout = width != self.width && self.wrap;
        (self.width, self.height) = (width, height);
        if relayout && self.mode == Mode::Text {
            self.top = self.row_start_at(self.top);
        }
    }

    pub fn set_encoding(&mut self, encoding: Encoding) {
        self.encoding = encoding;
        self.top = self.align(self.top).max(self.origin());
        if self.mode == Mode::Text {
            self.top = self.row_start_at(self.top);
        }
    }

    pub fn toggle_mode(&mut self) {
        self.mode = match self.mode {
            Mode::Text => Mode::Hex,
            Mode::Hex => Mode::Text,
        };
        if self.mode == Mode::Text {
            self.top = self.row_start_at(self.top);
        }
    }

    pub fn toggle_wrap(&mut self) {
        self.wrap = !self.wrap;
        self.left = 0;
        if self.mode == Mode::Text {
            self.top = self.row_start_at(self.top);
        }
    }

    // ---- lines -----------------------------------------------------------

    /// The character at `pos`: (char, length, is a line feed).
    fn char_at(&mut self, pos: u64) -> Option<(char, usize, bool)> {
        let encoding = self.encoding;
        let decode = |bytes: &[u8]| {
            if encoding.is_newline(bytes) {
                ('\n', usize::try_from(encoding.unit()).unwrap_or(1), true)
            } else {
                let (c, n) = encoding.decode(bytes);
                (c, n, false)
            }
        };
        let piece = self.src.tail_of_chunk(pos);
        if piece.is_empty() {
            return None;
        }
        if piece.len() >= 4 {
            return Some(decode(piece));
        }
        let bytes = self.src.read(pos, 4);
        Some(decode(&bytes))
    }

    /// Start of the line that holds `pos` (`pos` itself right after a line
    /// feed).
    fn line_start(&mut self, pos: u64) -> u64 {
        const PIECE: u64 = 4096;
        let unit = self.encoding.unit();
        let origin = self.origin();
        let floor = pos.saturating_sub(MAX_LINE).max(origin);
        let mut end = pos;
        while end > floor {
            let start = end.saturating_sub(PIECE).max(floor);
            let data = self.src.read(start, usize::try_from(end - start).unwrap_or(0));
            let mut i = data.len();
            while i >= usize::try_from(unit).unwrap_or(1) {
                i -= usize::try_from(unit).unwrap_or(1);
                let at = start + i as u64;
                if at.is_multiple_of(unit) && self.encoding.is_newline(&data[i..]) {
                    return at + unit;
                }
            }
            end = start;
        }
        if floor == origin {
            return origin;
        }
        // No line feed nearby: a piece of a long line, starting at a character.
        let mut at = self.align(floor);
        if self.encoding == Encoding::Utf8 {
            let head = self.src.read(at, 3);
            at += head.iter().take_while(|&&b| b & 0xC0 == 0x80).count() as u64;
        }
        at
    }

    /// Lays out the line starting at `start`.
    fn layout(&mut self, start: u64) -> Line {
        let len = self.src.len();
        let limit = (start + MAX_LINE).min(len);
        let mut glyphs = Vec::new();
        let mut pos = start;
        let mut next = len;
        let mut newline = false;
        while pos < limit {
            let Some((ch, n, is_newline)) = self.char_at(pos) else { break };
            if is_newline {
                next = pos + n as u64;
                newline = true;
                break;
            }
            glyphs.push(Glyph { pos, ch, width: 1 });
            pos += n as u64;
        }
        if !newline {
            next = pos.min(len);
        }
        if newline && glyphs.last().is_some_and(|g| g.ch == '\r') {
            glyphs.pop();
        }
        let width = (self.wrap && self.mode == Mode::Text).then_some(self.width);
        let rows = wrap(&mut glyphs, width, self.tab);
        Line { start, glyphs, rows, next: next.max(start + 1).min(len.max(start)) }
    }

    /// Rows from the one starting at `from` on: (start, glyphs), at most
    /// `count`.
    fn rows_forward(&mut self, from: u64, count: usize) -> Vec<(u64, Vec<Glyph>)> {
        let len = self.src.len();
        let mut out = Vec::new();
        let mut start = self.line_start(from);
        while out.len() < count && start < len {
            let line = self.layout(start);
            for row in &line.rows {
                let row_start = line.row_start(row);
                if row_start >= from {
                    out.push((row_start, line.glyphs[row.clone()].to_vec()));
                    if out.len() == count {
                        break;
                    }
                }
            }
            if line.next <= start {
                break;
            }
            start = line.next;
        }
        out
    }

    /// Starts of up to `count` rows before `pos`, the nearest first.
    fn rows_back(&mut self, pos: u64, count: usize) -> Vec<u64> {
        let origin = self.origin();
        let unit = self.encoding.unit();
        let mut out = Vec::new();
        let mut limit = pos.min(self.src.len().max(origin));
        while out.len() < count && limit > origin {
            let mut start = self.line_start(limit);
            if start == limit {
                start = self.line_start(limit - unit);
            }
            if start >= limit {
                break;
            }
            let mut starts = Vec::new();
            let mut at = start;
            while at < limit {
                let line = self.layout(at);
                starts.extend(line.rows.iter().map(|r| line.row_start(r)).filter(|&s| s < limit));
                if line.next <= at {
                    break;
                }
                at = line.next;
            }
            out.extend(starts.into_iter().rev().take(count - out.len()));
            limit = start;
        }
        out
    }

    /// Start of the row that holds `pos`.
    fn row_start_at(&mut self, pos: u64) -> u64 {
        let origin = self.origin();
        let len = self.src.len();
        let pos = self.align(pos).max(origin);
        if pos >= len {
            return self.rows_back(len, 1).first().copied().unwrap_or(origin);
        }
        let mut best = self.line_start(pos);
        let mut at = best;
        loop {
            let line = self.layout(at);
            for row in &line.rows {
                let start = line.row_start(row);
                if start <= pos {
                    best = start;
                }
            }
            if line.next > pos || line.next <= at {
                break;
            }
            at = line.next;
        }
        best
    }

    /// The rows on the screen, and where the screen ends.
    pub fn text_rows(&mut self) -> Vec<Vec<Glyph>> {
        let mut rows = self.rows_forward(self.top, self.height + 1);
        self.bottom = if rows.len() > self.height { rows[self.height].0 } else { self.src.len() };
        rows.truncate(self.height);
        rows.into_iter().map(|(_, glyphs)| glyphs).collect()
    }

    /// The bytes on the screen in hex mode: (offset, bytes) per row.
    pub fn hex_rows(&mut self) -> Vec<(u64, Vec<u8>)> {
        let columns = self.hex_columns();
        let data = self.src.read(self.top, columns * self.height);
        self.bottom = self.top + data.len() as u64;
        data.chunks(columns).enumerate().map(|(i, bytes)| (self.top + (i * columns) as u64, bytes.to_vec())).collect()
    }

    /// Decoded characters of `bytes` at `pos` for the hex text column.
    #[must_use]
    pub fn hex_char(&self, byte: u8) -> char {
        let c = match self.encoding {
            Encoding::Single(table) => table.char(byte),
            _ => byte as char,
        };
        if c.is_control() || (!c.is_ascii() && !matches!(self.encoding, Encoding::Single(_))) || c == '\u{FFFD}' {
            '.'
        } else {
            c
        }
    }

    // ---- moving ----------------------------------------------------------

    /// The top that shows the end of the file.
    fn last_top(&mut self) -> u64 {
        let key = (self.src.len(), self.encoding.name(), self.mode, self.wrap, self.width, self.height);
        if let Some((cached, top)) = self.end_cache
            && cached == key
        {
            return top;
        }
        let top = match self.mode {
            Mode::Text => {
                let len = self.src.len();
                self.rows_back(len, self.height).last().copied().unwrap_or_else(|| self.origin())
            }
            Mode::Hex => {
                let columns = self.hex_columns() as u64;
                let len = self.src.len();
                let shift = self.top % columns;
                if len <= shift {
                    0
                } else {
                    let last_row = shift + (len - 1 - shift) / columns * columns;
                    last_row.saturating_sub(columns * (self.height as u64 - 1))
                }
            }
        };
        self.end_cache = Some((key, top));
        top
    }

    pub fn down(&mut self, rows: usize) {
        let last = self.last_top();
        match self.mode {
            Mode::Text => {
                let starts = self.rows_forward(self.top, rows + 1);
                if let Some((start, _)) = starts.get(rows).or(starts.last()) {
                    self.top = (*start).min(last).max(self.top.min(last));
                }
            }
            Mode::Hex => {
                let step = (self.hex_columns() * rows) as u64;
                self.top = (self.top + step).min(last.max(self.top % self.hex_columns() as u64));
            }
        }
    }

    pub fn up(&mut self, rows: usize) {
        match self.mode {
            Mode::Text => {
                if let Some(&start) = self.rows_back(self.top, rows).last() {
                    self.top = start;
                }
            }
            Mode::Hex => self.top = self.top.saturating_sub((self.hex_columns() * rows) as u64),
        }
    }

    pub fn page_down(&mut self) {
        self.down(self.height.saturating_sub(1).max(1));
    }

    pub fn page_up(&mut self) {
        self.up(self.height.saturating_sub(1).max(1));
    }

    pub fn home(&mut self) {
        self.top = self.origin();
        self.left = 0;
    }

    pub fn end(&mut self) {
        self.top = self.last_top();
    }

    /// Left/right: scrolls text sideways, shifts hex rows by a byte.
    pub fn sideways(&mut self, delta: isize) {
        match self.mode {
            Mode::Text if !self.wrap => {
                self.left = self.left.saturating_add_signed(delta).min(usize::try_from(MAX_LINE).unwrap_or(0));
            }
            Mode::Text => {}
            Mode::Hex => {
                let len = self.src.len();
                self.top = self.top.saturating_add_signed(delta as i64).min(len.saturating_sub(1));
            }
        }
    }

    /// Left edge of the text.
    pub const fn line_home(&mut self) {
        self.left = 0;
    }

    /// Moves the screen to show `pos`.
    pub fn goto(&mut self, pos: u64) {
        let pos = pos.min(self.src.len());
        self.top = match self.mode {
            Mode::Text => self.row_start_at(pos),
            Mode::Hex => {
                let columns = self.hex_columns() as u64;
                pos / columns * columns
            }
        };
        self.top = self.top.min(self.last_top());
    }

    /// Brings the match `start..end` onto the screen with some context.
    fn reveal(&mut self, start: u64, end: u64) {
        let visible = start >= self.top && end <= self.bottom && self.bottom > self.top;
        if !visible {
            // A few rows above the match, as far as the end of the file lets.
            self.top = match self.mode {
                Mode::Text => self.row_start_at(start),
                Mode::Hex => {
                    let columns = self.hex_columns() as u64;
                    start / columns * columns
                }
            };
            self.up(self.height / 4);
            self.top = self.top.min(self.last_top());
        }
        if self.mode == Mode::Text && !self.wrap {
            let line = self.line_start(start);
            let line = self.layout(line);
            let col: usize = line.glyphs.iter().take_while(|g| g.pos < start).map(|g| usize::from(g.width)).sum();
            let span: usize =
                line.glyphs.iter().filter(|g| g.pos >= start && g.pos < end).map(|g| usize::from(g.width)).sum();
            if col < self.left || col + span > self.left + self.width {
                self.left = col.saturating_sub(self.width / 4);
            }
        }
    }

    // ---- search ----------------------------------------------------------

    /// Starts a search; continue it with [`Self::search_step`].
    ///
    /// # Errors
    /// When the query cannot be searched for in the current encoding.
    pub fn start_search(&mut self, query: Query) -> Result<(), String> {
        let pattern = Pattern::new(&query, self.encoding)?;
        let unit = self.encoding.unit();
        let from = if query.backward {
            self.found.map_or(self.bottom.max(self.top), |(start, _)| start)
        } else {
            self.found.map_or(self.top, |(start, _)| start + unit)
        };
        self.search = Some(Search::new(pattern, from, query.backward, self.origin()));
        self.last_query = Some(query);
        Ok(())
    }

    /// Repeats the last search forward or backward; false without one.
    ///
    /// # Errors
    /// As [`Self::start_search`].
    pub fn search_again(&mut self, backward: bool) -> Result<bool, String> {
        let Some(query) = self.last_query.clone() else { return Ok(false) };
        self.start_search(Query { backward, ..query })?;
        Ok(true)
    }

    /// Highlights `start..end` and brings it onto the screen (a match the
    /// file search found).
    pub fn show_match(&mut self, start: u64, end: u64) {
        let start = self.align(start.min(self.src.len()));
        let end = end.clamp(start, self.src.len());
        self.found = Some((start, end));
        self.reveal(start, end);
    }

    /// What Shift+F7 searches for next.
    pub fn set_last_query(&mut self, query: Query) {
        self.last_query = Some(query);
    }

    #[must_use]
    pub const fn last_query(&self) -> Option<&Query> {
        self.last_query.as_ref()
    }

    #[must_use]
    pub const fn searching(&self) -> bool {
        self.search.is_some()
    }

    /// Progress of the running search, 0 to 1.
    #[must_use]
    pub fn search_progress(&self) -> Option<f64> {
        self.search.as_ref().map(|s| s.progress(self.src.len()))
    }

    pub fn cancel_search(&mut self) {
        self.search = None;
    }

    /// Searches for up to `budget`; `None` while still searching.
    pub fn search_step(&mut self, budget: Duration) -> Option<Outcome> {
        let search = self.search.as_mut()?;
        let outcome = search.step(&mut self.src, budget)?;
        self.search = None;
        if let Outcome::Found(start, end) = outcome {
            self.found = Some((start, end));
            self.reveal(start, end);
        }
        Some(outcome)
    }

    // ---- growing files ---------------------------------------------------

    /// Checks now and then whether the file changed; a viewer at the end
    /// of a growing file follows it. Returns whether to redraw.
    pub fn tick(&mut self, now: Instant) -> bool {
        if now.duration_since(self.checked) < CHECK_EVERY {
            return false;
        }
        self.checked = now;
        let at_end = self.at_end();
        if !self.src.refresh() {
            return false;
        }
        let last = self.last_top();
        self.top = if at_end { last } else { self.top.min(last) };
        if self.found.is_some_and(|(_, end)| end > self.src.len()) {
            self.found = None;
        }
        true
    }

    /// Reads the file again (after it changed on disk).
    pub fn reload(&mut self) {
        if self.src.refresh() {
            let last = self.last_top();
            self.top = self.top.min(last);
        }
    }
}

/// A position typed by the user: `50%`, `0x1F00`, `1F00h` or decimal.
#[must_use]
pub fn parse_position(text: &str, len: u64) -> Option<u64> {
    let text: String = text.chars().filter(|c| !c.is_whitespace() && *c != '_').collect();
    if let Some(percent) = text.strip_suffix('%') {
        let percent: f64 = percent.replace(',', ".").parse().ok()?;
        if !(0.0..=100.0).contains(&percent) {
            return None;
        }
        #[allow(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            clippy::cast_precision_loss,
            reason = "a percentage of the file size"
        )]
        return Some((len as f64 * percent / 100.0) as u64);
    }
    let lower = text.to_ascii_lowercase();
    if let Some(hex) = lower.strip_prefix("0x").or_else(|| lower.strip_suffix('h')).or_else(|| lower.strip_prefix('$'))
    {
        return u64::from_str_radix(hex, 16).ok();
    }
    lower.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn viewer(text: &str, width: usize, height: usize) -> Viewer {
        let mut v = Viewer::from_bytes("t", text.as_bytes().to_vec());
        v.set_size(width, height);
        v
    }

    fn screen(v: &mut Viewer) -> Vec<String> {
        v.text_rows().into_iter().map(|row| row.iter().map(|g| g.ch).collect()).collect()
    }

    #[test]
    fn wraps_at_spaces() {
        let mut v = viewer("jedna dva tři čtyři\nkonec\n", 10, 5);
        assert_eq!(screen(&mut v), ["jedna dva ", "tři čtyři", "konec"]);
        v.toggle_wrap();
        assert_eq!(screen(&mut v), ["jedna dva tři čtyři", "konec"]);
        assert!(v.at_end());
    }

    #[test]
    fn scrolls_by_rows_and_pages() {
        let text = (1..=20).map(|i| format!("řádek {i}\r\n")).collect::<Vec<_>>().concat();
        let mut v = viewer(&text, 40, 5);
        v.down(1);
        assert_eq!(screen(&mut v)[0], "řádek 2");
        v.page_down();
        assert_eq!(screen(&mut v)[0], "řádek 6");
        v.end();
        assert_eq!(screen(&mut v), ["řádek 16", "řádek 17", "řádek 18", "řádek 19", "řádek 20"]);
        v.down(3);
        assert_eq!(screen(&mut v)[0], "řádek 16");
        v.up(2);
        assert_eq!(screen(&mut v)[0], "řádek 14");
        v.page_up();
        assert_eq!(screen(&mut v)[0], "řádek 10");
        v.home();
        assert_eq!(screen(&mut v)[0], "řádek 1");
        v.up(1);
        assert_eq!(v.top(), 0);
    }

    #[test]
    fn scrolls_inside_wrapped_lines() {
        let mut v = viewer("aaaa bbbb cccc dddd\nx\n", 5, 2);
        v.down(1);
        assert_eq!(screen(&mut v), ["bbbb ", "cccc "]);
        v.down(10);
        assert_eq!(screen(&mut v), ["dddd", "x"]);
        v.up(3);
        assert_eq!(screen(&mut v), ["aaaa ", "bbbb "]);
    }

    #[test]
    fn tabs_wide_and_control_characters() {
        let mut v = viewer("a\tb\n日本\x01\n", 20, 5);
        let rows = v.text_rows();
        assert_eq!(rows[0].iter().map(|g| g.width).collect::<Vec<_>>(), [1, 7, 1]);
        assert_eq!(rows[1].iter().map(|g| g.width).collect::<Vec<_>>(), [2, 2, 1]);
    }

    #[test]
    fn hex_rows_and_moves() {
        let data: Vec<u8> = (0..100).collect();
        let mut v = Viewer::from_bytes("b", data);
        assert_eq!(v.mode(), Mode::Hex);
        v.set_size(80, 3);
        assert_eq!(v.hex_columns(), 16);
        let rows = v.hex_rows();
        assert_eq!(rows[1].0, 16);
        v.end();
        assert_eq!(v.top(), 64);
        v.sideways(1);
        assert_eq!(v.top(), 65);
        v.up(10);
        assert_eq!(v.top(), 0);
        v.set_size(50, 3);
        assert_eq!(v.hex_columns(), 8);
    }

    #[test]
    fn binary_files_start_in_hex() {
        let v = Viewer::from_bytes("b", vec![0, 1, 2, 3, 0, 0, 0]);
        assert_eq!(v.mode(), Mode::Hex);
    }

    #[test]
    fn search_moves_the_screen() {
        let text = (1..=50).map(|i| format!("řádek {i}\n")).collect::<Vec<_>>().concat();
        let mut v = viewer(&text, 40, 8);
        screen(&mut v);
        let run = |v: &mut Viewer| loop {
            if let Some(outcome) = v.search_step(Duration::from_millis(50)) {
                break outcome;
            }
        };
        v.start_search(Query { text: "ŘÁDEK 30".into(), ..Query::default() }).unwrap();
        let Outcome::Found(start, _) = run(&mut v) else { panic!("not found") };
        assert!(screen(&mut v).contains(&"řádek 30".to_string()));
        assert_eq!(v.found().map(|f| f.0), Some(start));
        v.start_search(Query { text: "dek 4".into(), ..Query::default() }).unwrap();
        let Outcome::Found(fourty, _) = run(&mut v) else { panic!("not found") };
        assert!(screen(&mut v).contains(&"řádek 40".to_string()));
        assert!(v.search_again(true).unwrap());
        assert!(matches!(run(&mut v), Outcome::Found(s, _) if s < start));
        assert!(v.search_again(false).unwrap());
        assert_eq!(run(&mut v), Outcome::Found(fourty, fourty + 5));
    }

    #[test]
    fn goto_and_positions() {
        assert_eq!(parse_position("50%", 1000), Some(500));
        assert_eq!(parse_position("0x10", 0), Some(16));
        assert_eq!(parse_position("1Fh", 0), Some(31));
        assert_eq!(parse_position("1 000", 0), Some(1000));
        assert_eq!(parse_position("abc", 0), None);
        let text = (1..=50).map(|i| format!("{i:02}\n")).collect::<Vec<_>>().concat();
        let mut v = viewer(&text, 10, 5);
        v.goto(31);
        assert_eq!(screen(&mut v)[0], "11");
        v.goto(u64::MAX);
        assert_eq!(screen(&mut v)[4], "50");
    }

    #[test]
    fn long_lines_are_cut() {
        let long = "x".repeat(usize::try_from(MAX_LINE).unwrap() * 2 + 10);
        let mut v = viewer(&long, 80, 3);
        v.toggle_wrap();
        let rows = v.text_rows();
        assert_eq!(rows[0].len() as u64, MAX_LINE);
        assert_eq!(rows.len(), 3);
        v.set_size(80, 2);
        v.end();
        assert!(v.top() > 0);
        v.up(5);
        assert_eq!(v.top(), 0);
    }

    #[test]
    fn utf16_text_reads() {
        let mut bytes = vec![0xFF, 0xFE];
        bytes.extend("první\ndruhý\n".encode_utf16().flat_map(u16::to_le_bytes));
        let mut v = Viewer::from_bytes("u", bytes);
        v.set_size(20, 5);
        assert_eq!(screen(&mut v), ["první", "druhý"]);
        v.set_size(20, 1);
        v.down(1);
        assert_eq!(screen(&mut v)[0], "druhý");
        v.up(5);
        assert_eq!(v.top(), 2);
    }

    #[test]
    fn a_growing_file_is_followed_at_the_end() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("log");
        let text = (1..=10).map(|i| format!("{i}\n")).collect::<Vec<_>>().concat();
        std::fs::write(&path, &text).unwrap();
        let mut v = Viewer::open(&path).unwrap();
        v.set_size(20, 3);
        v.end();
        screen(&mut v);
        std::fs::write(&path, format!("{text}11\n12\n")).unwrap();
        assert!(v.tick(Instant::now() + Duration::from_secs(1)));
        assert_eq!(screen(&mut v), ["10", "11", "12"]);
    }
}
