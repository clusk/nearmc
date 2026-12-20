//! The editor: text on a rope, the cursor, blocks, undo and redo.
//!
//! Positions are character indices into the rope; columns on screen
//! ("x") count cells, with tabs to the next stop and wide characters as
//! two.

use std::io;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use nearmc_viewer::encoding::Encoding;
use ropey::Rope;
use unicode_width::UnicodeWidthChar as _;

use crate::doc::{self, Eol, Format};
use crate::search::{Query, Regex};

/// Settings of the editor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Options {
    pub tab_size: usize,
    /// Tab inserts spaces.
    pub expand_tabs: bool,
    /// A new line starts with the indentation of the one above.
    pub auto_indent: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self { tab_size: 8, expand_tabs: false, auto_indent: true }
    }
}

/// Where a block starts; it ends at the cursor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Anchor {
    /// A stream block from this position.
    Stream(usize),
    /// A column block from this line and screen column.
    Column { line: usize, x: usize },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Typing,
    Deleting,
    Other,
}

/// One replacement in the text.
#[derive(Debug)]
struct Change {
    at: usize,
    removed: String,
    inserted: String,
}

/// What one undo takes back.
#[derive(Debug)]
struct Step {
    changes: Vec<Change>,
    before: usize,
    after: usize,
    kind: Kind,
}

#[allow(clippy::struct_excessive_bools, reason = "independent states")]
pub struct Editor {
    rope: Rope,
    path: PathBuf,
    format: Format,
    mixed_eol: bool,
    lossy: bool,
    exists: bool,
    disk_time: Option<SystemTime>,
    options: Options,
    line: usize,
    col: usize,
    /// The screen column up and down movements aim for.
    goal: usize,
    /// The cursor's screen column in a column block (may lie past the end
    /// of the line).
    column_x: Option<usize>,
    anchor: Option<Anchor>,
    top: usize,
    left: usize,
    width: usize,
    height: usize,
    overwrite: bool,
    done: Vec<Step>,
    undone: Vec<Step>,
    /// `done.len()` when the text matched the file; `None`: never again.
    saved: Option<usize>,
    /// Changes of the edit in progress.
    pending: Vec<Change>,
    /// The next typing may join the last undo step.
    joinable: bool,
    last_query: Option<Query>,
}

impl Editor {
    /// Opens `path`; a missing file starts empty and is created on save.
    ///
    /// # Errors
    /// When the file exists but cannot be read.
    pub fn open(path: &Path, options: Options) -> io::Result<Self> {
        let loaded = doc::load(path)?;
        let mut editor = Self::with_text("", path, options);
        if let Some(loaded) = loaded {
            editor.rope = Rope::from_str(&loaded.text);
            editor.format = Format { encoding: loaded.encoding, bom: loaded.bom, eol: loaded.eol };
            editor.mixed_eol = loaded.mixed_eol;
            editor.lossy = loaded.lossy;
            editor.exists = true;
            editor.disk_time = doc::modified(path);
        }
        Ok(editor)
    }

    /// An editor of `text` that saves to `path` (tests, new files).
    #[must_use]
    pub fn with_text(text: &str, path: &Path, options: Options) -> Self {
        Self {
            rope: Rope::from_str(text),
            path: path.to_path_buf(),
            format: Format { encoding: Encoding::Utf8, bom: false, eol: Eol::native() },
            mixed_eol: false,
            lossy: false,
            exists: false,
            disk_time: None,
            options,
            line: 0,
            col: 0,
            goal: 0,
            column_x: None,
            anchor: None,
            top: 0,
            left: 0,
            width: 80,
            height: 24,
            overwrite: false,
            done: Vec::new(),
            undone: Vec::new(),
            saved: Some(0),
            pending: Vec::new(),
            joinable: false,
            last_query: None,
        }
    }

    // ---- state -------------------------------------------------------------

    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    #[must_use]
    pub fn text(&self) -> String {
        self.rope.to_string()
    }

    #[must_use]
    pub const fn rope(&self) -> &Rope {
        &self.rope
    }

    #[must_use]
    pub const fn format(&self) -> Format {
        self.format
    }

    #[must_use]
    pub const fn options(&self) -> Options {
        self.options
    }

    pub const fn set_options(&mut self, options: Options) {
        self.options = options;
    }

    #[must_use]
    pub const fn mixed_eol(&self) -> bool {
        self.mixed_eol
    }

    #[must_use]
    pub const fn lossy(&self) -> bool {
        self.lossy
    }

    /// The text differs from the file.
    #[must_use]
    pub fn modified(&self) -> bool {
        self.saved != Some(self.done.len()) || !self.exists && self.rope.len_chars() > 0
    }

    #[must_use]
    pub const fn overwrite(&self) -> bool {
        self.overwrite
    }

    pub const fn toggle_overwrite(&mut self) {
        self.overwrite = !self.overwrite;
    }

    /// Cursor line and column (in characters), from 0.
    #[must_use]
    pub const fn cursor(&self) -> (usize, usize) {
        (self.line, self.col)
    }

    /// The cursor's screen column in the whole line (not scrolled).
    #[must_use]
    pub fn cursor_x(&self) -> usize {
        self.column_x.unwrap_or_else(|| self.x_of(self.line, self.col))
    }

    #[must_use]
    pub fn line_count(&self) -> usize {
        self.rope.len_lines()
    }

    #[must_use]
    pub const fn top(&self) -> usize {
        self.top
    }

    #[must_use]
    pub const fn left(&self) -> usize {
        self.left
    }

    /// The character under the cursor.
    #[must_use]
    pub fn current_char(&self) -> Option<char> {
        (self.col < self.line_len(self.line)).then(|| self.rope.char(self.pos()))
    }

    #[must_use]
    pub const fn last_query(&self) -> Option<&Query> {
        self.last_query.as_ref()
    }

    /// The size of the text area; scrolls to keep the cursor visible.
    pub fn set_size(&mut self, width: usize, height: usize) {
        self.width = width.max(1);
        self.height = height.max(1);
        self.reveal();
    }

    /// The position of the cursor.
    #[must_use]
    pub fn pos(&self) -> usize {
        self.rope.line_to_char(self.line) + self.col
    }

    /// Characters on `line` without its line feed.
    #[must_use]
    pub fn line_len(&self, line: usize) -> usize {
        if line >= self.rope.len_lines() {
            return 0;
        }
        let slice = self.rope.line(line);
        let len = slice.len_chars();
        if len > 0 && slice.char(len - 1) == '\n' { len - 1 } else { len }
    }

    /// The characters of `line` without its line feed.
    #[must_use]
    pub fn line_chars(&self, line: usize) -> Vec<char> {
        if line >= self.rope.len_lines() {
            return Vec::new();
        }
        self.rope.line(line).chars().take(self.line_len(line)).collect()
    }

    /// Cells a character takes at screen column `x`.
    #[must_use]
    pub fn char_width(&self, c: char, x: usize) -> usize {
        match c {
            '\t' => self.options.tab_size.max(1) - x % self.options.tab_size.max(1),
            c if c.is_control() => 1,
            c => c.width().unwrap_or(1),
        }
    }

    /// The screen column of `col` on `line`.
    #[must_use]
    pub fn x_of(&self, line: usize, col: usize) -> usize {
        if line >= self.rope.len_lines() {
            return 0;
        }
        let mut x = 0;
        for c in self.rope.line(line).chars().take(col.min(self.line_len(line))) {
            x += self.char_width(c, x);
        }
        x
    }

    /// The column on `line` at screen column `x`: the character covering
    /// it, or the end of the line.
    #[must_use]
    pub fn col_at(&self, line: usize, target: usize) -> usize {
        let mut x = 0;
        for (col, c) in self.line_chars(line).into_iter().enumerate() {
            let w = self.char_width(c, x);
            if x + w > target {
                return col;
            }
            x += w;
        }
        self.line_len(line)
    }

    /// The column on `line` closest to screen column `x` for a click
    /// (after a wide character's first half rounds forward).
    #[must_use]
    pub fn col_near(&self, line: usize, target: usize) -> usize {
        let mut x = 0;
        for (col, c) in self.line_chars(line).into_iter().enumerate() {
            let w = self.char_width(c, x);
            if x + w > target {
                return if target - x > (w - 1) / 2 && w > 1 { col + 1 } else { col };
            }
            x += w;
        }
        self.line_len(line)
    }

    // ---- moving ------------------------------------------------------------

    fn set_pos(&mut self, pos: usize) {
        let pos = pos.min(self.rope.len_chars());
        self.line = self.rope.char_to_line(pos);
        self.col = pos - self.rope.line_to_char(self.line);
        self.goal = self.x_of(self.line, self.col);
        self.column_x = None;
    }

    /// Before a movement: starts, keeps or drops the block.
    fn mark(&mut self, select: bool) {
        self.joinable = false;
        if select {
            if !matches!(self.anchor, Some(Anchor::Stream(_))) {
                self.anchor = Some(Anchor::Stream(self.pos()));
            }
        } else {
            self.anchor = None;
        }
        self.column_x = None;
    }

    pub fn left_by(&mut self, select: bool) {
        self.mark(select);
        self.set_pos(self.pos().saturating_sub(1));
    }

    pub fn right_by(&mut self, select: bool) {
        self.mark(select);
        self.set_pos(self.pos() + 1);
    }

    pub fn up(&mut self, n: usize, select: bool) {
        self.mark(select);
        self.line = self.line.saturating_sub(n);
        self.col = self.col_at(self.line, self.goal);
    }

    pub fn down(&mut self, n: usize, select: bool) {
        self.mark(select);
        self.line = (self.line + n).min(self.rope.len_lines() - 1);
        self.col = self.col_at(self.line, self.goal);
    }

    pub fn page_up(&mut self, select: bool) {
        let n = self.height.saturating_sub(1).max(1);
        self.top = self.top.saturating_sub(n);
        self.up(n, select);
    }

    pub fn page_down(&mut self, select: bool) {
        let n = self.height.saturating_sub(1).max(1);
        self.top = (self.top + n).min(self.rope.len_lines().saturating_sub(1));
        self.down(n, select);
    }

    /// Home: to the first non-blank character, from there to column 0.
    pub fn home(&mut self, select: bool) {
        self.mark(select);
        let indent = self.line_chars(self.line).iter().take_while(|c| c.is_whitespace()).count();
        self.col = if self.col == indent { 0 } else { indent };
        self.goal = self.x_of(self.line, self.col);
    }

    pub fn end(&mut self, select: bool) {
        self.mark(select);
        self.col = self.line_len(self.line);
        self.goal = self.x_of(self.line, self.col);
    }

    pub fn file_start(&mut self, select: bool) {
        self.mark(select);
        self.set_pos(0);
    }

    pub fn file_end(&mut self, select: bool) {
        self.mark(select);
        self.set_pos(self.rope.len_chars());
    }

    pub fn word_left(&mut self, select: bool) {
        self.mark(select);
        self.set_pos(self.word_start(self.pos()));
    }

    pub fn word_right(&mut self, select: bool) {
        self.mark(select);
        self.set_pos(self.word_end(self.pos()));
    }

    /// Scrolls the text by `n` lines (negative: up), keeping the cursor on
    /// the screen.
    pub fn scroll(&mut self, n: isize) {
        let last = self.rope.len_lines().saturating_sub(1);
        self.top = self.top.saturating_add_signed(n).min(last);
        let bottom = self.top + self.height.saturating_sub(1);
        if self.line < self.top || self.line > bottom {
            self.line = self.line.clamp(self.top, bottom.min(last));
            self.col = self.col_at(self.line, self.goal);
            self.column_x = None;
        }
    }

    /// Scrolls without moving the cursor (the mouse wheel).
    pub fn scroll_view(&mut self, n: isize) {
        let last = self.rope.len_lines().saturating_sub(1);
        self.top = self.top.saturating_add_signed(n).min(last);
    }

    /// Goes to `line` (from 0) and `col`.
    pub fn goto(&mut self, line: usize, col: usize) {
        self.mark(false);
        self.line = line.min(self.rope.len_lines() - 1);
        self.col = col.min(self.line_len(self.line));
        self.goal = self.x_of(self.line, self.col);
        self.top = self.line.saturating_sub(self.height / 2);
    }

    /// A click on the text at screen cell `(x, y)` of the text area;
    /// `select` extends the block.
    pub fn click(&mut self, x: usize, y: usize, select: bool) {
        self.mark(select);
        self.line = (self.top + y).min(self.rope.len_lines() - 1);
        self.col = self.col_near(self.line, self.left + x);
        self.goal = self.x_of(self.line, self.col);
    }

    /// Keeps the cursor on the screen.
    fn reveal(&mut self) {
        if self.line < self.top {
            self.top = self.line;
        } else if self.line >= self.top + self.height {
            self.top = self.line + 1 - self.height;
        }
        let x = self.cursor_x();
        if x < self.left {
            self.left = x.saturating_sub(self.width / 4);
        } else if x >= self.left + self.width {
            self.left = x + 1 - self.width + self.width / 4;
        }
    }

    fn class(c: char) -> u8 {
        if c.is_alphanumeric() || c == '_' { 2 } else { u8::from(!c.is_whitespace()) }
    }

    /// Where the word before `pos` starts (skipping blanks first).
    fn word_start(&self, pos: usize) -> usize {
        let mut p = pos;
        while p > 0 && Self::class(self.rope.char(p - 1)) == 0 && self.rope.char(p - 1) != '\n' {
            p -= 1;
        }
        if p == pos && p > 0 && self.rope.char(p - 1) == '\n' {
            return p - 1;
        }
        if p > 0 {
            let class = Self::class(self.rope.char(p - 1));
            while p > 0 && Self::class(self.rope.char(p - 1)) == class && self.rope.char(p - 1) != '\n' {
                p -= 1;
            }
        }
        p
    }

    /// Where the word after `pos` ends (and the blanks after it).
    fn word_end(&self, pos: usize) -> usize {
        let len = self.rope.len_chars();
        let mut p = pos;
        if p < len && self.rope.char(p) == '\n' {
            return p + 1;
        }
        if p < len {
            let class = Self::class(self.rope.char(p));
            while p < len && Self::class(self.rope.char(p)) == class && self.rope.char(p) != '\n' {
                p += 1;
            }
        }
        while p < len && Self::class(self.rope.char(p)) == 0 && self.rope.char(p) != '\n' {
            p += 1;
        }
        p
    }

    // ---- blocks ------------------------------------------------------------

    /// Whether a block is marked.
    #[must_use]
    pub fn has_selection(&self) -> bool {
        match self.anchor {
            Some(Anchor::Stream(at)) => at != self.pos(),
            Some(Anchor::Column { line, x }) => line != self.line || x != self.cursor_x(),
            None => false,
        }
    }

    /// Whether the block is a column block.
    #[must_use]
    pub const fn column_block(&self) -> bool {
        matches!(self.anchor, Some(Anchor::Column { .. }))
    }

    /// The stream block as a range of positions.
    #[must_use]
    pub fn selection(&self) -> Option<Range<usize>> {
        match self.anchor {
            Some(Anchor::Stream(at)) if at != self.pos() => {
                let pos = self.pos();
                Some(at.min(pos)..at.max(pos))
            }
            _ => None,
        }
    }

    /// The column block: lines and screen columns.
    #[must_use]
    pub fn column_selection(&self) -> Option<(Range<usize>, Range<usize>)> {
        let Some(Anchor::Column { line, x }) = self.anchor else { return None };
        let cx = self.cursor_x();
        let lines = line.min(self.line)..line.max(self.line) + 1;
        let xs = x.min(cx)..x.max(cx);
        (!xs.is_empty()).then_some((lines, xs))
    }

    /// Alt+Shift+arrows: moves the corner of a column block by `dx`, `dy`.
    pub fn column_move(&mut self, dx: isize, dy: isize) {
        self.joinable = false;
        let x = self.cursor_x();
        if !self.column_block() {
            self.anchor = Some(Anchor::Column { line: self.line, x });
        }
        let last = self.rope.len_lines() - 1;
        self.line = self.line.saturating_add_signed(dy).min(last);
        let x = x.saturating_add_signed(dx);
        self.column_x = Some(x);
        self.col = self.col_at(self.line, x);
        self.goal = x;
    }

    pub fn select_all(&mut self) {
        self.anchor = Some(Anchor::Stream(0));
        self.set_pos(self.rope.len_chars());
    }

    pub fn clear_selection(&mut self) {
        self.anchor = None;
        self.column_x = None;
    }

    /// Selects `range` with the cursor at its end.
    pub fn select(&mut self, range: Range<usize>) {
        self.set_pos(range.end);
        self.anchor = Some(Anchor::Stream(range.start));
        self.top = self.top.min(self.line);
    }

    /// The columns `xs` cut out of `line`, as positions on that line.
    fn column_cols(&self, line: usize, xs: &Range<usize>) -> Range<usize> {
        let mut x = 0;
        let (mut start, mut end) = (None, None);
        let chars = self.line_chars(line);
        for (col, &c) in chars.iter().enumerate() {
            if start.is_none() && x >= xs.start {
                start = Some(col);
            }
            if x >= xs.end {
                end = Some(col);
                break;
            }
            x += self.char_width(c, x);
        }
        let start = start.unwrap_or(chars.len());
        start..end.unwrap_or(chars.len()).max(start)
    }

    /// The marked text; a column block has one line per row.
    #[must_use]
    pub fn selected_text(&self) -> Option<String> {
        if let Some(range) = self.selection() {
            return Some(self.rope.slice(range).to_string());
        }
        let (lines, xs) = self.column_selection()?;
        let rows: Vec<String> = lines
            .map(|line| {
                let cols = self.column_cols(line, &xs);
                self.line_chars(line)[cols].iter().collect()
            })
            .collect();
        Some(rows.join("\n"))
    }

    // ---- editing -----------------------------------------------------------

    /// Replaces `range` with `text` as part of the current edit.
    fn replace(&mut self, range: Range<usize>, text: &str) {
        let removed = self.rope.slice(range.clone()).to_string();
        if removed.is_empty() && text.is_empty() {
            return;
        }
        self.rope.remove(range.clone());
        self.rope.insert(range.start, text);
        self.pending.push(Change { at: range.start, removed, inserted: text.to_string() });
    }

    /// Runs one edit as an undo step.
    fn edit(&mut self, kind: Kind, f: impl FnOnce(&mut Self)) {
        let before = self.pos();
        let had_block = self.has_selection();
        f(self);
        let changes = std::mem::take(&mut self.pending);
        if changes.is_empty() {
            return;
        }
        self.anchor = None;
        self.column_x = None;
        let after = self.pos();
        if self.saved.is_some_and(|s| s > self.done.len()) {
            self.saved = None;
        }
        self.undone.clear();
        let join = self.joinable
            && kind != Kind::Other
            && !had_block
            && self.saved != Some(self.done.len())
            && self.done.last().is_some_and(|s| s.kind == kind && s.after == before);
        if join && let Some(last) = self.done.last_mut() {
            last.changes.extend(changes);
            last.after = after;
        } else {
            self.done.push(Step { changes, before, after, kind });
        }
        self.joinable = kind != Kind::Other;
    }

    /// Removes the block, if any, as part of the current edit.
    fn remove_selection(&mut self) {
        if let Some(range) = self.selection() {
            self.replace(range.clone(), "");
            self.set_pos(range.start);
        } else if let Some((lines, xs)) = self.column_selection() {
            for line in lines.clone().rev() {
                let cols = self.column_cols(line, &xs);
                let start = self.rope.line_to_char(line);
                self.replace(start + cols.start..start + cols.end, "");
            }
            let line = lines.start;
            let col = self.col_at(line, xs.start);
            self.set_pos(self.rope.line_to_char(line) + col);
        }
    }

    /// Types `c` (replacing the block; over the character in overwrite mode).
    pub fn type_char(&mut self, c: char) {
        if c == '\n' {
            self.newline();
            return;
        }
        let boundary = c.is_whitespace() && self.pos() > 0 && !self.rope.char(self.pos() - 1).is_whitespace();
        if boundary {
            self.joinable = false;
        }
        self.edit(Kind::Typing, |ed| {
            ed.remove_selection();
            let pos = ed.pos();
            let end = if ed.overwrite && ed.col < ed.line_len(ed.line) { pos + 1 } else { pos };
            ed.replace(pos..end, c.encode_utf8(&mut [0; 4]));
            ed.set_pos(pos + 1);
        });
    }

    /// Tab: a tab character or spaces to the next stop.
    pub fn tab(&mut self) {
        if self.options.expand_tabs {
            let x = self.x_of(self.line, self.col);
            let n = self.options.tab_size.max(1) - x % self.options.tab_size.max(1);
            self.insert_text(&" ".repeat(n));
        } else {
            self.type_char('\t');
        }
    }

    /// Enter: splits the line, with the indentation of this one.
    pub fn newline(&mut self) {
        self.joinable = false;
        self.edit(Kind::Other, |ed| {
            ed.remove_selection();
            let indent: String = if ed.options.auto_indent {
                ed.line_chars(ed.line).into_iter().take(ed.col).take_while(|c| *c == ' ' || *c == '\t').collect()
            } else {
                String::new()
            };
            let pos = ed.pos();
            let text = format!("\n{indent}");
            ed.replace(pos..pos, &text);
            ed.set_pos(pos + text.chars().count());
        });
    }

    /// Inserts `text` at the cursor (replacing the block).
    pub fn insert_text(&mut self, text: &str) {
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        self.joinable = false;
        self.edit(Kind::Other, |ed| {
            ed.remove_selection();
            let pos = ed.pos();
            ed.replace(pos..pos, &text);
            ed.set_pos(pos + text.chars().count());
        });
    }

    /// Inserts `text` as a column: each line at the cursor's screen column
    /// on successive lines, padding short lines with spaces.
    pub fn insert_column(&mut self, text: &str) {
        let rows: Vec<&str> = text.split('\n').map(|r| r.trim_end_matches('\r')).collect();
        self.joinable = false;
        self.edit(Kind::Other, |ed| {
            ed.remove_selection();
            let x = ed.cursor_x();
            let first = ed.line;
            for (i, row) in rows.iter().enumerate() {
                let line = first + i;
                if line >= ed.rope.len_lines() {
                    let end = ed.rope.len_chars();
                    ed.replace(end..end, "\n");
                }
                let width = ed.x_of(line, ed.line_len(line));
                let start = ed.rope.line_to_char(line);
                if width < x {
                    let end = start + ed.line_len(line);
                    ed.replace(end..end, &format!("{}{row}", " ".repeat(x - width)));
                } else {
                    let col = ed.col_at(line, x);
                    ed.replace(start + col..start + col, row);
                }
            }
            let col = ed.col_at(first, x);
            ed.set_pos(ed.rope.line_to_char(first) + col);
        });
    }

    /// Backspace: the block, the character before the cursor, or joins the
    /// line with the one above.
    pub fn backspace(&mut self) {
        let block = self.has_selection();
        self.edit(Kind::Deleting, |ed| {
            if block {
                ed.remove_selection();
                return;
            }
            let pos = ed.pos();
            if pos > 0 {
                ed.replace(pos - 1..pos, "");
                ed.set_pos(pos - 1);
            }
        });
    }

    /// Del: the block, the character under the cursor, or joins the next
    /// line.
    pub fn delete(&mut self) {
        let block = self.has_selection();
        self.edit(Kind::Deleting, |ed| {
            if block {
                ed.remove_selection();
                return;
            }
            let pos = ed.pos();
            if pos < ed.rope.len_chars() {
                ed.replace(pos..pos + 1, "");
                ed.set_pos(pos);
            }
        });
    }

    /// Ctrl+Backspace: the word before the cursor.
    pub fn delete_word_left(&mut self) {
        self.joinable = false;
        self.edit(Kind::Other, |ed| {
            let pos = ed.pos();
            let start = ed.word_start(pos);
            ed.replace(start..pos, "");
            ed.set_pos(start);
        });
    }

    /// Ctrl+Del: the word after the cursor.
    pub fn delete_word_right(&mut self) {
        self.joinable = false;
        self.edit(Kind::Other, |ed| {
            let pos = ed.pos();
            let end = ed.word_end(pos);
            ed.replace(pos..end, "");
            ed.set_pos(pos);
        });
    }

    /// Ctrl+Y: the whole line.
    pub fn delete_line(&mut self) {
        self.joinable = false;
        self.edit(Kind::Other, |ed| {
            let line = ed.line;
            let start = ed.rope.line_to_char(line);
            let end = if line + 1 < ed.rope.len_lines() {
                ed.rope.line_to_char(line + 1)
            } else {
                // The last line: take the line feed before it instead.
                let end = ed.rope.len_chars();
                let start = start.saturating_sub(1);
                ed.replace(start..end, "");
                ed.set_pos(ed.rope.line_to_char(ed.rope.char_to_line(start.min(ed.rope.len_chars()))));
                return;
            };
            ed.replace(start..end, "");
            ed.line = line.min(ed.rope.len_lines() - 1);
            ed.col = ed.col_at(ed.line, ed.goal);
        });
    }

    /// Ctrl+K: from the cursor to the end of the line.
    pub fn delete_to_line_end(&mut self) {
        self.joinable = false;
        self.edit(Kind::Other, |ed| {
            let pos = ed.pos();
            let end = ed.rope.line_to_char(ed.line) + ed.line_len(ed.line);
            ed.replace(pos..end, "");
            ed.set_pos(pos);
        });
    }

    /// Takes the block out (cut); returns it.
    pub fn cut(&mut self) -> Option<String> {
        let text = self.selected_text()?;
        self.joinable = false;
        self.edit(Kind::Other, Self::remove_selection);
        Some(text)
    }

    /// Lines the block covers, or the cursor's line.
    fn block_lines(&self) -> Range<usize> {
        if let Some(range) = self.selection() {
            let first = self.rope.char_to_line(range.start);
            let mut last = self.rope.char_to_line(range.end);
            // A block ending at the start of a line does not take that line.
            if last > first && self.rope.line_to_char(last) == range.end {
                last -= 1;
            }
            first..last + 1
        } else if let Some((lines, _)) = self.column_selection() {
            lines
        } else {
            self.line..self.line + 1
        }
    }

    /// Alt+I and Alt+U: indents (or unindents) the block's lines.
    pub fn indent(&mut self, outdent: bool) {
        let lines = self.block_lines();
        let unit = if self.options.expand_tabs { " ".repeat(self.options.tab_size.max(1)) } else { "\t".to_string() };
        let keep = self.anchor;
        let (line, goal) = (self.line, self.goal);
        self.joinable = false;
        self.edit(Kind::Other, |ed| {
            for line in lines.clone() {
                let start = ed.rope.line_to_char(line);
                if outdent {
                    let chars = ed.line_chars(line);
                    let n = if chars.first() == Some(&'\t') {
                        1
                    } else {
                        chars.iter().take(ed.options.tab_size.max(1)).take_while(|c| **c == ' ').count()
                    };
                    ed.replace(start..start + n, "");
                } else if ed.line_len(line) > 0 {
                    ed.replace(start..start, &unit);
                }
            }
            ed.line = line;
            ed.col = ed.col_at(line, goal);
        });
        // The block stays marked over the same lines.
        if let Some(Anchor::Stream(_)) = keep {
            self.anchor = Some(Anchor::Stream(self.rope.line_to_char(lines.start)));
            let end = if lines.end < self.rope.len_lines() {
                self.rope.line_to_char(lines.end)
            } else {
                self.rope.len_chars()
            };
            self.set_pos(end);
        }
    }

    /// Replaces the whole text (one undo step), keeping the cursor near.
    pub fn replace_all_text(&mut self, text: &str) {
        let (line, col) = (self.line, self.col);
        self.joinable = false;
        self.edit(Kind::Other, |ed| {
            let len = ed.rope.len_chars();
            ed.replace(0..len, text);
            let line = line.min(ed.rope.len_lines() - 1);
            ed.set_pos(ed.rope.line_to_char(line) + col.min(ed.line_len(line)));
        });
    }

    // ---- undo --------------------------------------------------------------

    pub fn undo(&mut self) -> bool {
        let Some(step) = self.done.pop() else { return false };
        for change in step.changes.iter().rev() {
            let end = change.at + change.inserted.chars().count();
            self.rope.remove(change.at..end);
            self.rope.insert(change.at, &change.removed);
        }
        self.set_pos(step.before);
        self.anchor = None;
        self.undone.push(step);
        self.joinable = false;
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(step) = self.undone.pop() else { return false };
        for change in &step.changes {
            let end = change.at + change.removed.chars().count();
            self.rope.remove(change.at..end);
            self.rope.insert(change.at, &change.inserted);
        }
        self.set_pos(step.after);
        self.anchor = None;
        self.done.push(step);
        self.joinable = false;
        true
    }

    // ---- search ------------------------------------------------------------

    /// Finds `query` from the cursor and marks the match; false when there
    /// is none. With `wrap` the search goes on from the other end of the
    /// text (not when replacing, which would come back to its own work).
    ///
    /// # Errors
    /// When the regular expression is invalid.
    pub fn find(&mut self, query: &Query, wrap: bool) -> Result<bool, String> {
        let regex = query.regex()?;
        self.last_query = Some(query.clone());
        Ok(self.find_with(&regex, query.backward, wrap))
    }

    /// Shift+F7 and Alt+F7: the next (or previous) match of the last query.
    ///
    /// # Errors
    /// When the regular expression is invalid.
    pub fn find_again(&mut self, backward: bool) -> Result<Option<bool>, String> {
        let Some(query) = self.last_query.clone() else { return Ok(None) };
        let regex = query.regex()?;
        Ok(Some(self.find_with(&regex, backward, true)))
    }

    fn find_with(&mut self, regex: &Regex, backward: bool, wrap: bool) -> bool {
        let text = self.rope.to_string();
        let found = if backward {
            let before = self.selection().map_or_else(|| self.pos(), |r| r.start);
            let limit = self.rope.char_to_byte(before);
            regex
                .find_iter(&text)
                .take_while(|m| m.end() <= limit)
                .filter(|m| m.start() < limit)
                .last()
                // On from the end.
                .or_else(|| regex.find_iter(&text).last().filter(|_| wrap))
        } else {
            let after = self.pos();
            let start = self.rope.char_to_byte(after);
            // An empty match right at the cursor would never move on.
            regex
                .find_iter(&text)
                .find(|m| m.start() >= start && (m.start() > start || !m.is_empty()))
                // On from the start.
                .or_else(|| regex.find_iter(&text).next().filter(|_| wrap))
        };
        let Some(m) = found else { return false };
        let range = self.rope.byte_to_char(m.start())..self.rope.byte_to_char(m.end());
        self.select(range);
        self.reveal_match();
        true
    }

    fn reveal_match(&mut self) {
        if self.line < self.top || self.line >= self.top + self.height {
            self.top = self.line.saturating_sub(self.height / 3);
        }
    }

    /// Replaces the marked match with `replacement` (with `$1`-style groups
    /// for a regular expression).
    ///
    /// # Errors
    /// When the regular expression is invalid.
    pub fn replace_match(&mut self, query: &Query, replacement: &str) -> Result<(), String> {
        let Some(range) = self.selection() else { return Ok(()) };
        let found = self.rope.slice(range.clone()).to_string();
        let new = query.expand(&found, replacement)?;
        self.joinable = false;
        self.edit(Kind::Other, |ed| {
            ed.replace(range.clone(), &new);
            ed.set_pos(range.start + new.chars().count());
        });
        Ok(())
    }

    /// Replaces every match from the cursor on (all at once, one undo
    /// step); returns how many.
    ///
    /// # Errors
    /// When the regular expression is invalid.
    pub fn replace_rest(&mut self, query: &Query, replacement: &str) -> Result<usize, String> {
        let regex = query.regex()?;
        let text = self.rope.to_string();
        let from = self.selection().map_or_else(|| self.pos(), |r| r.start);
        let start = self.rope.char_to_byte(from);
        let mut out = String::with_capacity(text.len());
        out.push_str(&text[..start]);
        let (mut count, mut last, mut at, mut cursor) = (0, start, start, start);
        while at <= text.len() {
            let Some(caps) = regex.captures_at(&text, at) else { break };
            let Some(m) = caps.get(0) else { break };
            out.push_str(&text[last..m.start()]);
            if query.regex {
                caps.expand(replacement, &mut out);
            } else {
                out.push_str(replacement);
            }
            count += 1;
            cursor = out.len();
            last = m.end();
            at = if m.is_empty() {
                text[m.end()..].chars().next().map_or(usize::MAX, |c| m.end() + c.len_utf8())
            } else {
                m.end()
            };
        }
        if count == 0 {
            return Ok(0);
        }
        out.push_str(&text[last..]);
        self.joinable = false;
        self.edit(Kind::Other, |ed| {
            let len = ed.rope.len_chars();
            ed.replace(0..len, &out);
            let pos = ed.rope.byte_to_char(cursor.min(ed.rope.len_bytes()));
            ed.set_pos(pos);
        });
        Ok(count)
    }

    // ---- saving ------------------------------------------------------------

    /// Characters the target encoding cannot express.
    #[must_use]
    pub fn unencodable(&self, encoding: Encoding) -> usize {
        if matches!(encoding, Encoding::Utf8 | Encoding::Utf16Le | Encoding::Utf16Be) {
            return 0;
        }
        self.rope.chars().filter(|&c| c != '\n' && encoding.encode(c).is_none()).count()
    }

    /// The file changed on disk since it was loaded or saved.
    #[must_use]
    pub fn changed_on_disk(&self) -> bool {
        self.exists && doc::modified(&self.path) != self.disk_time
    }

    /// Saves to the file.
    ///
    /// # Errors
    /// When the file cannot be written.
    pub fn save(&mut self) -> io::Result<()> {
        let path = self.path.clone();
        self.save_as(&path, self.format)
    }

    /// Saves to `path` in `format`; it becomes the edited file.
    ///
    /// # Errors
    /// When the file cannot be written.
    pub fn save_as(&mut self, path: &Path, format: Format) -> io::Result<()> {
        let (bytes, _) = doc::encode(&self.rope, format);
        doc::write(path, &bytes)?;
        self.path = path.to_path_buf();
        self.format = format;
        self.exists = true;
        self.mixed_eol = false;
        self.lossy = false;
        self.disk_time = doc::modified(path);
        self.saved = Some(self.done.len());
        self.joinable = false;
        Ok(())
    }

    /// Another encoding: an unchanged file is read again in it, otherwise
    /// it is used when saving.
    ///
    /// # Errors
    /// When the file cannot be read again.
    pub fn set_encoding(&mut self, encoding: Encoding) -> io::Result<()> {
        if self.modified() || !self.exists {
            self.format.encoding = encoding;
            self.format.bom = self.format.bom && doc::has_bom(encoding);
            return Ok(());
        }
        let bytes = std::fs::read(&self.path)?;
        let bom = self.format.bom && doc::has_bom(encoding);
        let loaded = doc::decode(&bytes, encoding, bom);
        let (line, col) = (self.line, self.col);
        self.rope = Rope::from_str(&loaded.text);
        self.format = Format { encoding, bom: loaded.bom, eol: loaded.eol };
        self.lossy = loaded.lossy;
        self.mixed_eol = loaded.mixed_eol;
        self.done.clear();
        self.undone.clear();
        self.saved = Some(0);
        self.anchor = None;
        self.line = line.min(self.rope.len_lines() - 1);
        self.col = col.min(self.line_len(self.line));
        self.goal = self.x_of(self.line, self.col);
        Ok(())
    }

    /// The line ending used when saving.
    pub fn set_eol(&mut self, eol: Eol) {
        if self.format.eol != eol {
            self.format.eol = eol;
            // Saving now changes the file even without a change in the text.
            self.saved = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn editor(text: &str) -> Editor {
        Editor::with_text(text, Path::new("/nonexistent/test.txt"), Options::default())
    }

    #[test]
    fn typing_and_undo_in_words() {
        let mut ed = editor("");
        for c in "ahoj světe".chars() {
            ed.type_char(c);
        }
        assert_eq!(ed.text(), "ahoj světe");
        assert!(ed.undo());
        assert_eq!(ed.text(), "ahoj");
        assert!(ed.undo());
        assert_eq!(ed.text(), "");
        assert!(!ed.undo());
        assert!(ed.redo());
        assert!(ed.redo());
        assert_eq!(ed.text(), "ahoj světe");
        assert_eq!(ed.cursor(), (0, 10));
    }

    #[test]
    fn modified_follows_undo() {
        let mut ed = editor("x");
        ed.exists = true;
        assert!(!ed.modified());
        ed.type_char('a');
        assert!(ed.modified());
        ed.undo();
        assert!(!ed.modified());
    }

    #[test]
    fn enter_keeps_indentation_and_backspace_joins() {
        let mut ed = editor("    if x {");
        ed.end(false);
        ed.newline();
        assert_eq!(ed.text(), "    if x {\n    ");
        assert_eq!(ed.cursor(), (1, 4));
        ed.home(false);
        assert_eq!(ed.cursor(), (1, 0));
        ed.backspace();
        assert_eq!(ed.text(), "    if x {    ");
    }

    #[test]
    fn vertical_moves_keep_the_column() {
        let mut ed = editor("abcdef\nab\nabcdef");
        ed.end(false);
        ed.down(1, false);
        assert_eq!(ed.cursor(), (1, 2));
        ed.down(1, false);
        assert_eq!(ed.cursor(), (2, 6));
    }

    #[test]
    fn tabs_and_wide_characters_take_cells() {
        let ed = editor("\tx界y");
        assert_eq!(ed.x_of(0, 1), 8);
        assert_eq!(ed.x_of(0, 3), 11);
        assert_eq!(ed.col_at(0, 9), 2);
        assert_eq!(ed.col_at(0, 10), 2, "inside the wide character");
    }

    #[test]
    fn stream_block_cut_and_paste() {
        let mut ed = editor("jedna dva tři");
        ed.word_right(false);
        ed.word_right(true);
        assert_eq!(ed.selected_text().as_deref(), Some("dva "));
        assert_eq!(ed.cut().as_deref(), Some("dva "));
        assert_eq!(ed.text(), "jedna tři");
        ed.end(false);
        ed.insert_text(" dva");
        assert_eq!(ed.text(), "jedna tři dva");
        ed.undo();
        ed.undo();
        assert_eq!(ed.text(), "jedna dva tři");
    }

    #[test]
    fn typing_replaces_the_block() {
        let mut ed = editor("abc");
        ed.select_all();
        ed.type_char('x');
        assert_eq!(ed.text(), "x");
    }

    #[test]
    fn column_block() {
        let mut ed = editor("abcd\nefgh\nij");
        ed.right_by(false);
        ed.column_move(2, 0);
        ed.column_move(0, 2);
        assert_eq!(ed.selected_text().as_deref(), Some("bc\nfg\nj"));
        let cut = ed.cut().unwrap_or_default();
        assert_eq!(ed.text(), "ad\neh\ni");
        ed.file_start(false);
        ed.insert_column(&cut);
        assert_eq!(ed.text(), "bcad\nfgeh\nji");
    }

    #[test]
    fn column_paste_pads_and_adds_lines() {
        let mut ed = editor("abc\n");
        ed.end(false);
        ed.down(1, false);
        ed.insert_column("x\ny");
        assert_eq!(ed.text(), "abc\nx\ny");
        let mut ed = editor("abcdef\nab");
        ed.goto(0, 4);
        ed.insert_column("1\n2");
        assert_eq!(ed.text(), "abcd1ef\nab  2");
    }

    #[test]
    fn deleting_lines_and_words() {
        let mut ed = editor("one\ntwo\nthree");
        ed.down(1, false);
        ed.delete_line();
        assert_eq!(ed.text(), "one\nthree");
        ed.file_end(false);
        ed.delete_line();
        assert_eq!(ed.text(), "one");
        let mut ed = editor("foo bar baz");
        ed.word_right(false);
        ed.delete_word_right();
        assert_eq!(ed.text(), "foo baz");
        ed.delete_word_left();
        assert_eq!(ed.text(), "baz");
        ed.end(false);
        ed.home(false);
        ed.delete_to_line_end();
        assert_eq!(ed.text(), "");
    }

    #[test]
    fn indenting_a_block() {
        let mut ed = editor("a\nb\nc");
        ed.down(2, true);
        ed.indent(false);
        assert_eq!(ed.text(), "\ta\n\tb\nc");
        assert!(ed.has_selection());
        ed.indent(true);
        assert_eq!(ed.text(), "a\nb\nc");
    }

    #[test]
    fn overwrite_mode() {
        let mut ed = editor("abc");
        ed.toggle_overwrite();
        ed.type_char('x');
        assert_eq!(ed.text(), "xbc");
    }

    #[test]
    fn search_forward_backward_and_replace() {
        let mut ed = editor("kočka pes Kočka");
        let query = Query { text: "kočka".into(), ..Query::default() };
        assert_eq!(ed.find(&query, true), Ok(true));
        assert_eq!(ed.selection(), Some(0..5));
        assert_eq!(ed.find_again(false), Ok(Some(true)));
        assert_eq!(ed.selection(), Some(10..15));
        // On from the start, and back from it to the end.
        assert_eq!(ed.find_again(false), Ok(Some(true)));
        assert_eq!(ed.selection(), Some(0..5));
        assert_eq!(ed.find_again(true), Ok(Some(true)));
        assert_eq!(ed.selection(), Some(10..15));
        assert_eq!(ed.find_again(true), Ok(Some(true)));
        assert_eq!(ed.selection(), Some(0..5));
        assert_eq!(ed.find(&Query { text: "slon".into(), ..Query::default() }, true), Ok(false));
        ed.replace_match(&query, "kocour").unwrap();
        assert_eq!(ed.text(), "kocour pes Kočka");
        ed.file_start(false);
        assert_eq!(ed.replace_rest(&query, "myš"), Ok(1));
        assert_eq!(ed.text(), "kocour pes myš");
        ed.undo();
        assert_eq!(ed.text(), "kocour pes Kočka");
    }

    #[test]
    fn regex_replace_with_groups() {
        let mut ed = editor("a=1\nb=2");
        let query = Query { text: r"^(\w)=(\d)$".into(), regex: true, ..Query::default() };
        assert_eq!(ed.replace_rest(&query, "$2:$1"), Ok(2));
        assert_eq!(ed.text(), "1:a\n2:b");
    }

    #[test]
    fn saving_keeps_the_format() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dos.txt");
        std::fs::write(&path, b"a\r\nb\r\n").unwrap();
        let mut ed = Editor::open(&path, Options::default()).unwrap();
        assert_eq!(ed.text(), "a\nb\n");
        assert!(!ed.modified());
        ed.file_end(false);
        ed.type_char('c');
        ed.save().unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"a\r\nb\r\nc");
        assert!(!ed.modified());
        assert!(!ed.changed_on_disk());
        ed.set_eol(Eol::Lf);
        assert!(ed.modified());
        ed.save().unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"a\nb\nc");
    }

    #[test]
    fn a_new_file_is_created() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nový.txt");
        let mut ed = Editor::open(&path, Options::default()).unwrap();
        assert!(!ed.modified());
        ed.type_char('x');
        ed.save().unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"x");
    }

    #[test]
    fn reading_again_in_another_encoding() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cp.txt");
        std::fs::write(&path, [0x9A, 0x9D]).unwrap();
        let mut ed = Editor::open(&path, Options::default()).unwrap();
        let cp852 = nearmc_viewer::encoding::ALL[5];
        ed.set_encoding(cp852).unwrap();
        assert_eq!(ed.format().encoding, cp852);
        assert_eq!(ed.text(), "ÜŁ");
    }
}
