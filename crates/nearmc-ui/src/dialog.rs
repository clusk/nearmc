//! Dialogs, menus and the screen chrome (command line, key bar).

use ratatui_core::buffer::Buffer;
use ratatui_core::layout::Rect;
use ratatui_core::style::Style;

use crate::draw;
use crate::field::TextField;
use crate::theme::Theme;

/// Draws the box of a dialog centered in `screen` and returns the content
/// area inside its frame. FAR style: a padded background with the frame
/// inset, and a shadow.
pub(crate) fn dialog_box(
    buf: &mut Buffer,
    screen: Rect,
    width: u16,
    height: u16,
    title: &str,
    theme: &Theme,
    danger: bool,
) -> Rect {
    let c = &theme.colors;
    let (fg, bg, border) =
        if danger { (c.danger_fg, c.danger_bg, c.danger_border) } else { (c.dialog_fg, c.dialog_bg, c.dialog_border) };
    let outer = draw::centered(screen, width, height);
    draw::shadow(buf, outer);
    draw::fill(buf, outer, Theme::style(fg, bg));
    let frame = Rect::new(outer.x + 2, outer.y + 1, outer.width.saturating_sub(4), outer.height.saturating_sub(2));
    draw::frame(buf, frame, &theme.lines.dialog, Theme::style(border, bg));
    if !title.is_empty() {
        let text = format!(" {title} ");
        let w = u16::try_from(draw::width(&text)).unwrap_or(0).min(frame.width.saturating_sub(2));
        draw::text(
            buf,
            frame.x + (frame.width - w) / 2,
            frame.y,
            &text,
            w,
            Theme::bold(if danger { border } else { c.dialog_title }, bg),
        );
    }
    Rect::new(frame.x + 2, frame.y + 1, frame.width.saturating_sub(4), frame.height.saturating_sub(2))
}

/// A text prompt (F7 new directory, F5 target, Shift+F6 rename, masks).
#[derive(Clone, Debug)]
pub struct InputDialog {
    pub title: String,
    pub prompt: String,
    pub field: TextField,
}

impl InputDialog {
    #[must_use]
    pub fn new(title: &str, prompt: &str, text: &str) -> Self {
        Self { title: title.to_string(), prompt: prompt.to_string(), field: TextField::prefilled(text) }
    }

    /// Returns the cursor position.
    pub fn render(&self, buf: &mut Buffer, screen: Rect, theme: &Theme) -> (u16, u16) {
        let c = &theme.colors;
        let width = screen.width.saturating_sub(8).min(76);
        let inner = dialog_box(buf, screen, width, 8, &self.title, theme, false);
        let style = Theme::style(c.dialog_fg, c.dialog_bg);
        draw::text(buf, inner.x, inner.y, &self.prompt, inner.width, style);
        let input = Theme::style(c.input_fg, c.input_bg);
        let fresh = Theme::style(c.focus_fg, c.focus_bg);
        let cursor_x = self.field.render(buf, inner.x, inner.y + 1, inner.width, input, fresh);
        let hint = "Enter potvrdit · Esc zrušit";
        draw::text(
            buf,
            inner.x,
            inner.y + 3,
            &draw::center(hint, usize::from(inner.width)),
            inner.width,
            Theme::style(c.header, c.dialog_bg),
        );
        (cursor_x, inner.y + 1)
    }
}

/// A question with buttons (delete confirmation, errors).
#[derive(Clone, Debug)]
pub struct ConfirmDialog {
    pub title: String,
    pub lines: Vec<String>,
    pub buttons: Vec<String>,
    pub focus: usize,
    pub danger: bool,
}

impl ConfirmDialog {
    #[must_use]
    pub fn new(title: &str, lines: Vec<String>, buttons: &[&str], danger: bool) -> Self {
        Self {
            title: title.to_string(),
            lines,
            buttons: buttons.iter().map(|b| (*b).to_string()).collect(),
            focus: 0,
            danger,
        }
    }

    /// An error or information with a single OK button.
    #[must_use]
    pub fn message(title: &str, lines: Vec<String>, danger: bool) -> Self {
        Self::new(title, lines, &["OK"], danger)
    }

    pub fn next(&mut self) {
        self.focus = (self.focus + 1) % self.buttons.len().max(1);
    }

    pub fn prev(&mut self) {
        let n = self.buttons.len().max(1);
        self.focus = (self.focus + n - 1) % n;
    }

    /// Index of the button whose label starts with `c` (hot key).
    #[must_use]
    pub fn hotkey(&self, c: char) -> Option<usize> {
        let lower: String = c.to_lowercase().collect();
        self.buttons.iter().position(|b| b.to_lowercase().starts_with(&lower))
    }

    pub fn render(&self, buf: &mut Buffer, screen: Rect, theme: &Theme) {
        let c = &theme.colors;
        let (fg, bg) = if self.danger { (c.danger_fg, c.danger_bg) } else { (c.dialog_fg, c.dialog_bg) };
        let buttons: Vec<String> = self.buttons.iter().map(|b| format!("[ {b} ]")).collect();
        let buttons_w = buttons.iter().map(|b| draw::width(b) + 2).sum::<usize>();
        let text_w = self.lines.iter().map(|l| draw::width(l)).max().unwrap_or(0);
        let max_w = usize::from(screen.width.saturating_sub(4));
        let width = (text_w.max(buttons_w).max(draw::width(&self.title) + 4) + 10).min(max_w);
        let lines = self.lines.len().min(usize::from(screen.height.saturating_sub(8)));
        let height = u16::try_from(lines).unwrap_or(0) + 6;
        let inner =
            dialog_box(buf, screen, u16::try_from(width).unwrap_or(40), height, &self.title, theme, self.danger);
        let style = Theme::style(fg, bg);
        for (i, line) in self.lines.iter().take(lines).enumerate() {
            let y = inner.y + u16::try_from(i).unwrap_or(0);
            draw::text(buf, inner.x, y, &draw::center(line, usize::from(inner.width)), inner.width, style);
        }
        let y = inner.y + inner.height.saturating_sub(1);
        let total = u16::try_from(buttons_w).unwrap_or(0);
        let mut x = inner.x + inner.width.saturating_sub(total) / 2;
        for (i, label) in buttons.iter().enumerate() {
            let focused = i == self.focus;
            let style = if focused { Theme::bold(c.focus_fg, c.focus_bg) } else { Theme::style(fg, bg) };
            let w = u16::try_from(draw::width(label)).unwrap_or(0);
            draw::text(buf, x, y, label, w, style);
            x += w + 2;
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MenuItem {
    pub label: String,
    /// Right-aligned extra text (a path, a key, a check mark).
    pub hint: String,
    /// Pressing this key picks the item at once.
    pub hotkey: Option<char>,
}

impl MenuItem {
    #[must_use]
    pub fn new(label: impl Into<String>, hint: impl Into<String>) -> Self {
        Self { label: label.into(), hint: hint.into(), hotkey: None }
    }

    #[must_use]
    pub const fn with_hotkey(mut self, key: char) -> Self {
        self.hotkey = Some(key);
        self
    }
}

/// Typing filters the items (fuzzy, best matches first).
#[derive(Clone, Debug)]
struct Filter {
    query: String,
    all: Vec<MenuItem>,
    /// Original index of each shown item.
    shown: Vec<usize>,
}

/// A vertical list to pick from (locations, history, options).
#[derive(Clone, Debug)]
pub struct Menu {
    pub title: String,
    pub items: Vec<MenuItem>,
    pub selected: usize,
    top: usize,
    page: usize,
    /// A letter was typed already: the next one continues from the cursor.
    jumped: bool,
    filter: Option<Filter>,
}

impl Menu {
    #[must_use]
    pub fn new(title: &str, items: Vec<MenuItem>) -> Self {
        Self { title: title.to_string(), items, selected: 0, top: 0, page: 10, jumped: false, filter: None }
    }

    /// Typing searches (fuzzy) instead of jumping by first letter.
    #[must_use]
    pub fn filterable(mut self) -> Self {
        let shown = (0..self.items.len()).collect();
        self.filter = Some(Filter { query: String::new(), all: self.items.clone(), shown });
        self
    }

    #[must_use]
    pub const fn is_filterable(&self) -> bool {
        self.filter.is_some()
    }

    /// The text typed so far (filterable menus).
    #[must_use]
    pub fn query(&self) -> Option<&str> {
        self.filter.as_ref().map(|f| f.query.as_str())
    }

    /// The original index of shown item `index` (filtering reorders them).
    #[must_use]
    pub fn original(&self, index: usize) -> Option<usize> {
        match &self.filter {
            Some(filter) => filter.shown.get(index).copied(),
            None => (index < self.items.len()).then_some(index),
        }
    }

    pub fn type_char(&mut self, c: char) {
        if let Some(filter) = &mut self.filter {
            filter.query.push(c);
            self.refilter();
        }
    }

    pub fn backspace(&mut self) {
        if let Some(filter) = &mut self.filter
            && filter.query.pop().is_some()
        {
            self.refilter();
        }
    }

    fn refilter(&mut self) {
        use nucleo_matcher::pattern::{CaseMatching, Normalization, Pattern};
        use nucleo_matcher::{Config, Matcher, Utf32Str};
        let Some(filter) = &mut self.filter else { return };
        if filter.query.trim().is_empty() {
            filter.shown = (0..filter.all.len()).collect();
        } else {
            let pattern = Pattern::parse(&filter.query, CaseMatching::Ignore, Normalization::Smart);
            let mut matcher = Matcher::new(Config::DEFAULT);
            let mut chars = Vec::new();
            let mut scored: Vec<(u32, usize)> = filter
                .all
                .iter()
                .enumerate()
                .filter_map(|(i, item)| {
                    pattern.score(Utf32Str::new(&item.label, &mut chars), &mut matcher).map(|score| (score, i))
                })
                .collect();
            // Best first; equal scores keep the original order.
            scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
            filter.shown = scored.into_iter().map(|(_, i)| i).collect();
        }
        self.items = filter.shown.iter().filter_map(|&i| filter.all.get(i).cloned()).collect();
        self.selected = 0;
        self.top = 0;
    }

    #[must_use]
    pub fn with_selected(mut self, index: usize) -> Self {
        self.selected = index.min(self.items.len().saturating_sub(1));
        self
    }

    pub fn move_by(&mut self, delta: isize) {
        if self.items.is_empty() {
            return;
        }
        self.selected = self.selected.saturating_add_signed(delta).min(self.items.len() - 1);
    }

    pub fn page_down(&mut self) {
        self.move_by(isize::try_from(self.page.max(1)).unwrap_or(1));
    }

    pub fn page_up(&mut self) {
        self.move_by(-isize::try_from(self.page.max(1)).unwrap_or(1));
    }

    pub fn home(&mut self) {
        self.selected = 0;
    }

    pub fn end(&mut self) {
        self.selected = self.items.len().saturating_sub(1);
    }

    /// The item whose hot key is `c`.
    #[must_use]
    pub fn hotkey(&self, c: char) -> Option<usize> {
        let c = c.to_lowercase().next().unwrap_or(c);
        self.items.iter().position(|item| item.hotkey == Some(c))
    }

    /// Jumps to the next item starting with `c`.
    ///
    /// The first letter after opening searches from the top (the item
    /// already under the cursor counts), further ones go to the next match.
    pub fn jump(&mut self, c: char) {
        let lower: String = c.to_lowercase().collect();
        let n = self.items.len().max(1);
        let start = if self.jumped { self.selected + 1 } else { 0 };
        self.jumped = true;
        if let Some(i) =
            (0..n).map(|d| (start + d) % n).find(|&i| self.items[i].label.to_lowercase().starts_with(&lower))
        {
            self.selected = i;
        }
    }

    pub fn render(&mut self, buf: &mut Buffer, screen: Rect, theme: &Theme) {
        let c = &theme.colors;
        // A filtered menu keeps the width of all its items: it does not jump.
        let every = self.filter.as_ref().map_or(&self.items, |f| &f.all);
        let label_w = every.iter().map(|i| draw::width(&i.label)).max().unwrap_or(0);
        let hint_w = every.iter().map(|i| draw::width(&i.hint)).max().unwrap_or(0);
        let title = match self.query() {
            Some("") => format!("{} · piš pro hledání", self.title),
            Some(query) => format!("{} · {query}▏", self.title),
            None => self.title.clone(),
        };
        let content_w = (label_w + if hint_w > 0 { hint_w + 3 } else { 0 }).max(draw::width(&title) + 4);
        let width = u16::try_from(content_w + 10).unwrap_or(u16::MAX).min(screen.width.saturating_sub(4));
        let max_rows = usize::from(screen.height.saturating_sub(6)).max(1);
        let rows = self.items.len().clamp(1, max_rows);
        self.page = rows;
        if self.selected < self.top {
            self.top = self.selected;
        } else if self.selected >= self.top + rows {
            self.top = self.selected + 1 - rows;
        }
        let height = u16::try_from(rows).unwrap_or(1) + 4;
        let mut inner = dialog_box(buf, screen, width, height, &title, theme, false);
        // Menus use the full width inside the frame for the highlight bar.
        inner.x -= 1;
        inner.width += 2;
        for row in 0..rows {
            let index = self.top + row;
            let Some(item) = self.items.get(index) else { break };
            let y = inner.y + u16::try_from(row).unwrap_or(0);
            let style = if index == self.selected {
                Theme::bold(c.focus_fg, c.focus_bg)
            } else {
                Theme::style(c.dialog_fg, c.dialog_bg)
            };
            let w = usize::from(inner.width);
            let hint = &item.hint;
            let hint_room = draw::width(hint);
            let label_room = w.saturating_sub(hint_room + 3);
            let line =
                format!(" {} {} ", draw::pad(&item.label, label_room, '…'), draw::fit_left(hint, hint_room, '…'));
            draw::text(buf, inner.x, y, &draw::pad(&line, w, '…'), inner.width, style);
        }
    }
}

/// Progress of a running file operation.
#[derive(Clone, Debug, Default)]
pub struct ProgressView {
    pub title: String,
    /// What is done to what ("Kopíruji", the source, "do", the target).
    pub lines: Vec<String>,
    /// The current file, when it is worth its own bar.
    pub file: Option<f64>,
    /// Counts between the bars ("12 / 340 položek · 1,2 G / 4,5 G").
    pub summary: String,
    pub total: f64,
    /// Speed, time left, time spent.
    pub status: String,
    pub paused: bool,
    /// Focused button: pause, background, cancel.
    pub focus: usize,
}

impl ProgressView {
    /// Labels of the buttons, with hot keys.
    #[must_use]
    pub const fn buttons(&self) -> [&'static str; 3] {
        [if self.paused { "&Pokračovat" } else { "&Pauza" }, "&Na pozadí", "&Zrušit"]
    }

    pub fn render(&self, buf: &mut Buffer, screen: Rect, theme: &Theme) {
        let c = &theme.colors;
        let width = screen.width.saturating_sub(8).min(78);
        let rows = self.lines.len() + usize::from(self.file.is_some()) + 5;
        let height = u16::try_from(rows + 4).unwrap_or(u16::MAX);
        let inner = dialog_box(buf, screen, width, height, &self.title, theme, false);
        let style = Theme::style(c.dialog_fg, c.dialog_bg);
        let dim = Theme::style(c.header, c.dialog_bg);
        let w = usize::from(inner.width);
        let mut y = inner.y;
        for line in &self.lines {
            draw::text(buf, inner.x, y, &draw::fit_left(line, w, '…'), inner.width, style);
            y += 1;
        }
        let bar = |buf: &mut Buffer, y: u16, fraction: f64| {
            let fraction = fraction.clamp(0.0, 1.0);
            let cells = w.saturating_sub(7);
            #[allow(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                clippy::cast_precision_loss,
                reason = "clamped to the bar width"
            )]
            let filled = ((fraction * cells as f64).round() as usize).min(cells);
            let text = "█".repeat(filled) + &"░".repeat(cells - filled);
            draw::text(buf, inner.x, y, &text, inner.width, Theme::style(c.dialog_title, c.dialog_bg));
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "a percentage")]
            let percent = format!("{:>5} %", (fraction * 100.0).floor() as u32);
            let x = inner.x + u16::try_from(cells).unwrap_or(0);
            draw::text(buf, x, y, &percent, 7, style);
        };
        if let Some(file) = self.file {
            bar(buf, y, file);
            y += 1;
        }
        draw::text(buf, inner.x, y, &draw::center(&self.summary, w), inner.width, style);
        bar(buf, y + 1, self.total);
        let status = if self.paused { format!("pozastaveno · {}", self.status) } else { self.status.clone() };
        draw::text(buf, inner.x, y + 2, &draw::center(&status, w), inner.width, dim);
        let labels = self.buttons();
        let widths: Vec<u16> =
            labels.iter().map(|l| u16::try_from(draw::width(&draw::strip_hotkey(l)) + 4).unwrap_or(0)).collect();
        let total: u16 = widths.iter().sum::<u16>() + 2;
        let mut x = inner.x + inner.width.saturating_sub(total) / 2;
        let y = y + 4;
        for (i, (label, bw)) in labels.iter().zip(&widths).enumerate() {
            let focused = i == self.focus;
            let style = if focused { Theme::bold(c.focus_fg, c.focus_bg) } else { style };
            let hot = if focused { style } else { Theme::bold(c.dialog_title, c.dialog_bg) };
            let used = draw::text(buf, x, y, "[ ", *bw, style);
            let used = used + draw::label(buf, x + used, y, label, bw.saturating_sub(used), style, hot);
            draw::text(buf, x + used, y, " ]", bw.saturating_sub(used), style);
            x += bw + 1;
        }
    }
}

/// Scrollable text (help).
#[derive(Clone, Debug)]
pub struct TextView {
    pub title: String,
    pub lines: Vec<String>,
    pub scroll: usize,
    page: usize,
}

impl TextView {
    #[must_use]
    pub fn new(title: &str, lines: Vec<String>) -> Self {
        Self { title: title.to_string(), lines, scroll: 0, page: 10 }
    }

    pub fn scroll_by(&mut self, delta: isize) {
        let max = self.lines.len().saturating_sub(self.page);
        self.scroll = self.scroll.saturating_add_signed(delta).min(max);
    }

    #[must_use]
    pub const fn page(&self) -> usize {
        self.page
    }

    pub fn render(&mut self, buf: &mut Buffer, screen: Rect, theme: &Theme) {
        let c = &theme.colors;
        let width = screen.width.saturating_sub(6).min(84);
        let height = screen.height.saturating_sub(2).min(u16::try_from(self.lines.len()).unwrap_or(u16::MAX) + 4);
        let inner = dialog_box(buf, screen, width, height, &self.title, theme, false);
        self.page = usize::from(inner.height).max(1);
        self.scroll = self.scroll.min(self.lines.len().saturating_sub(self.page));
        for (row, line) in self.lines.iter().skip(self.scroll).take(self.page).enumerate() {
            let y = inner.y + u16::try_from(row).unwrap_or(0);
            // Lines starting with `#` are headings.
            let (text, style) = match line.strip_prefix("# ") {
                Some(heading) => (heading, Theme::bold(c.dialog_title, c.dialog_bg)),
                None => (line.as_str(), Theme::style(c.dialog_fg, c.dialog_bg)),
            };
            draw::text(buf, inner.x, y, text, inner.width, style);
        }
    }
}

/// The command line: prompt and input. Returns the cursor position.
pub fn command_line(buf: &mut Buffer, area: Rect, prompt: &str, field: &TextField, theme: &Theme) -> (u16, u16) {
    let c = &theme.colors;
    draw::fill(buf, area, Theme::style(c.cmd_fg, c.cmd_bg));
    let prompt = draw::fit_left(prompt, usize::from(area.width / 2), '…');
    let used = draw::text(buf, area.x, area.y, &prompt, area.width, Theme::style(c.prompt, c.cmd_bg));
    let style = Theme::style(c.cmd_fg, c.cmd_bg);
    let x = field.render(buf, area.x + used, area.y, area.width.saturating_sub(used), style, style);
    (x, area.y)
}

/// The F1…F10 key bar. Returns the x range of every key for mouse clicks.
pub fn key_bar(buf: &mut Buffer, area: Rect, labels: &[&str; 10], theme: &Theme) -> Vec<(u16, u16)> {
    let c = &theme.colors;
    draw::fill(buf, area, Theme::style(c.key_label_fg, c.key_num_bg));
    let slot = area.width / 10;
    let extra = area.width % 10;
    let mut x = area.x;
    let mut ranges = Vec::with_capacity(10);
    for (i, label) in labels.iter().enumerate() {
        let index = u16::try_from(i).unwrap_or(0);
        let width = slot + u16::from(index < extra);
        let number = format!("{}", i + 1);
        let used = draw::text(buf, x, area.y, &number, width, Theme::style(c.key_num_fg, c.key_num_bg));
        let label_w = width.saturating_sub(used + u16::from(i < 9));
        draw::text(
            buf,
            x + used,
            area.y,
            &draw::pad(label, usize::from(label_w), '…'),
            label_w,
            Theme::style(c.key_label_fg, c.key_label_bg),
        );
        ranges.push((x, width));
        x += width;
    }
    ranges
}

/// Style helper for callers that draw plain text on the screen background.
#[must_use]
pub fn screen_style(theme: &Theme) -> Style {
    Theme::style(theme.colors.cmd_fg, theme.colors.screen_bg)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typing_letters_in_a_menu() {
        let items = ["Styl", "Barvy", "Skryté", "Sloupce"].map(|l| MenuItem::new(l, "")).to_vec();
        let mut menu = Menu::new("m", items);
        menu.jump('s');
        assert_eq!(menu.selected, 0, "the first S is the one under the cursor");
        menu.jump('s');
        assert_eq!(menu.selected, 2);
        menu.jump('S');
        assert_eq!(menu.selected, 3);
        menu.jump('s');
        assert_eq!(menu.selected, 0, "wraps around");
        menu.jump('x');
        assert_eq!(menu.selected, 0, "no match keeps the cursor");
    }

    #[test]
    fn fuzzy_filtering() {
        let commands = ["git status", "cargo build --release", "ls -la", "cargo test --workspace", "make"];
        let mut menu = Menu::new("h", commands.iter().map(|c| MenuItem::new(*c, "")).collect()).filterable();
        for c in "crgts".chars() {
            menu.type_char(c);
        }
        assert_eq!(menu.items.iter().map(|i| i.label.as_str()).collect::<Vec<_>>(), ["cargo test --workspace"]);
        assert_eq!(menu.original(0), Some(3));
        menu.backspace();
        menu.backspace();
        menu.backspace();
        // "crg": both cargo commands, in their original order.
        assert_eq!(menu.original(0), Some(1));
        assert_eq!(menu.original(1), Some(3));
        assert_eq!(menu.items.len(), 2);
        for c in "zzz".chars() {
            menu.type_char(c);
        }
        assert_eq!(menu.items, Vec::<MenuItem>::new());
        assert_eq!(menu.original(0), None);
        assert_eq!(Menu::new("x", vec![MenuItem::new("a", "")]).original(0), Some(0));
    }
}
