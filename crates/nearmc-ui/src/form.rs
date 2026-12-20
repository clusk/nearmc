//! FAR-style dialogs: rows of inputs, check boxes, radio buttons and
//! buttons. Tab/Shift+Tab (and ↑/↓) move between them, Space toggles, `&`
//! in a label marks its hot key, Enter presses the default button.
//!
//! Key handling lives in the app (it owns the key type); the form offers
//! the moves.

use nearmc_core::t;
use ratatui_core::buffer::Buffer;
use ratatui_core::layout::Rect;
use ratatui_core::style::Style;

use crate::dialog::{Menu, MenuItem, dialog_box};
use crate::draw;
use crate::field::TextField;
use crate::theme::Theme;

/// State of a check box; `Mixed` when several items differ (left as is).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Check {
    Off,
    On,
    Mixed,
}

impl Check {
    #[must_use]
    pub const fn from_bool(on: bool) -> Self {
        if on { Self::On } else { Self::Off }
    }

    #[must_use]
    pub const fn is_on(self) -> bool {
        matches!(self, Self::On)
    }

    /// Off → On → (Mixed, where allowed) → Off.
    const fn next(self, tristate: bool) -> Self {
        match self {
            Self::Off => Self::On,
            Self::On if tristate => Self::Mixed,
            Self::On | Self::Mixed => Self::Off,
        }
    }

    const fn mark(self) -> &'static str {
        match self {
            Self::Off => "[ ]",
            Self::On => "[x]",
            Self::Mixed => "[?]",
        }
    }
}

#[derive(Clone, Debug)]
enum Kind {
    Label,
    Input { field: TextField, history: Vec<String> },
    Check { state: Check, tristate: bool },
    Radio { group: u8, on: bool },
    Button,
}

#[derive(Clone, Debug)]
struct Widget {
    key: &'static str,
    label: String,
    kind: Kind,
    /// At least this wide (aligns columns).
    min_width: usize,
}

impl Widget {
    const fn focusable(&self) -> bool {
        !matches!(self.kind, Kind::Label)
    }

    fn natural(&self) -> usize {
        let text = draw::width(&draw::strip_hotkey(&self.label));
        let width = match self.kind {
            Kind::Label => text,
            // A sized input takes its width, others at least 30.
            Kind::Input { .. } if self.min_width > 0 => 0,
            Kind::Input { .. } => 30,
            Kind::Check { .. } | Kind::Radio { .. } if text == 0 => 3,
            Kind::Check { .. } | Kind::Radio { .. } | Kind::Button => text + 4,
        };
        width.max(self.min_width)
    }
}

#[derive(Clone, Debug)]
enum Row {
    Widgets { widgets: Vec<Widget>, center: bool },
    Separator,
}

/// Builds one row of widgets ([`Form::row`]).
#[derive(Default)]
pub struct RowBuilder {
    widgets: Vec<Widget>,
}

impl RowBuilder {
    #[must_use]
    pub fn label(self, text: &str) -> Self {
        self.label_w(text, 0)
    }

    /// A label padded to `width` cells (a column heading or row name).
    #[must_use]
    pub fn label_w(mut self, text: &str, width: usize) -> Self {
        self.widgets.push(Widget { key: "", label: text.to_string(), kind: Kind::Label, min_width: width });
        self
    }

    #[must_use]
    pub fn check(self, key: &'static str, label: &str, state: Check) -> Self {
        self.check_w(key, label, state, 0)
    }

    /// An input taking the rest of the row; Ctrl+↓ offers `history`.
    #[must_use]
    pub fn input(self, key: &'static str, text: &str, history: Vec<String>) -> Self {
        self.input_w(key, text, history, 0)
    }

    /// An input `width` cells wide (0: the rest of the row).
    #[must_use]
    pub fn input_w(mut self, key: &'static str, text: &str, history: Vec<String>, width: usize) -> Self {
        let kind = Kind::Input { field: TextField::prefilled(text), history };
        self.widgets.push(Widget { key, label: String::new(), kind, min_width: width });
        self
    }

    /// A check box padded to `width` cells. A `Mixed` start allows `Mixed`.
    #[must_use]
    pub fn check_w(mut self, key: &'static str, label: &str, state: Check, width: usize) -> Self {
        let kind = Kind::Check { state, tristate: state == Check::Mixed };
        self.widgets.push(Widget { key, label: label.to_string(), kind, min_width: width });
        self
    }
}

#[derive(Clone, Debug)]
pub struct Form {
    pub title: String,
    rows: Vec<Row>,
    /// (row, widget) of the focused widget.
    focus: (usize, usize),
    default_button: usize,
    pub danger: bool,
    /// The history list of an input, while open (Ctrl+↓).
    pub history: Option<Menu>,
}

const GAP: usize = 2;
const BUTTON_GAP: usize = 1;

impl Form {
    #[must_use]
    pub fn new(title: &str) -> Self {
        Self {
            title: title.to_string(),
            rows: Vec::new(),
            focus: (0, 0),
            default_button: 0,
            danger: false,
            history: None,
        }
    }

    #[must_use]
    pub const fn danger(mut self) -> Self {
        self.danger = true;
        self
    }

    fn push(mut self, widgets: Vec<Widget>, center: bool) -> Self {
        self.rows.push(Row::Widgets { widgets, center });
        if !self.focusable(self.focus) {
            self.focus = self.stops().first().copied().unwrap_or((0, 0));
        }
        self
    }

    /// A line of text.
    #[must_use]
    pub fn text(self, line: impl Into<String>) -> Self {
        let label = line.into().replace('&', "&&");
        self.push(vec![Widget { key: "", label, kind: Kind::Label, min_width: 0 }], false)
    }

    /// A text input filled with `text` (the first keystroke replaces it);
    /// Ctrl+↓ offers `history`.
    #[must_use]
    pub fn input(self, key: &'static str, text: &str, history: Vec<String>) -> Self {
        let kind = Kind::Input { field: TextField::prefilled(text), history };
        self.push(vec![Widget { key, label: String::new(), kind, min_width: 0 }], false)
    }

    /// A check box on its own row.
    #[must_use]
    pub fn check(self, key: &'static str, label: &str, state: Check) -> Self {
        self.row(|row| row.check(key, label, state))
    }

    /// Radio buttons of `group` in one row (wrapped when too long).
    #[must_use]
    pub fn radios(self, group: u8, labels: &[&str], selected: usize) -> Self {
        let widgets = labels
            .iter()
            .enumerate()
            .map(|(i, label)| Widget {
                key: "",
                label: (*label).to_string(),
                kind: Kind::Radio { group, on: i == selected },
                min_width: 0,
            })
            .collect();
        self.push(widgets, false)
    }

    /// Radio buttons of `group`, one per row.
    #[must_use]
    pub fn radio_column(mut self, group: u8, labels: &[&str], selected: usize) -> Self {
        for (i, label) in labels.iter().enumerate() {
            let kind = Kind::Radio { group, on: i == selected };
            self = self.push(vec![Widget { key: "", label: (*label).to_string(), kind, min_width: 0 }], false);
        }
        self
    }

    #[must_use]
    pub fn row(self, build: impl FnOnce(RowBuilder) -> RowBuilder) -> Self {
        let widgets = build(RowBuilder::default()).widgets;
        self.push(widgets, false)
    }

    #[must_use]
    pub fn separator(mut self) -> Self {
        self.rows.push(Row::Separator);
        self
    }

    /// The buttons, centered; Enter presses `default` unless another button
    /// has the focus.
    #[must_use]
    pub fn buttons(mut self, labels: &[&str], default: usize) -> Self {
        self.default_button = default;
        let widgets = labels
            .iter()
            .map(|label| Widget { key: "", label: (*label).to_string(), kind: Kind::Button, min_width: 0 })
            .collect();
        self.push(widgets, true)
    }

    // ---- values ----------------------------------------------------------

    fn widgets(&self) -> impl Iterator<Item = ((usize, usize), &Widget)> {
        self.rows.iter().enumerate().flat_map(|(r, row)| match row {
            Row::Widgets { widgets, .. } => widgets.iter().enumerate().map(move |(c, w)| ((r, c), w)).collect(),
            Row::Separator => Vec::new(),
        })
    }

    fn widget(&self, (row, col): (usize, usize)) -> Option<&Widget> {
        match self.rows.get(row)? {
            Row::Widgets { widgets, .. } => widgets.get(col),
            Row::Separator => None,
        }
    }

    fn widget_mut(&mut self, (row, col): (usize, usize)) -> Option<&mut Widget> {
        match self.rows.get_mut(row)? {
            Row::Widgets { widgets, .. } => widgets.get_mut(col),
            Row::Separator => None,
        }
    }

    /// Text of the input `key`.
    #[must_use]
    pub fn text_of(&self, key: &str) -> String {
        self.widgets()
            .find_map(|(_, w)| match &w.kind {
                Kind::Input { field, .. } if w.key == key => Some(field.text()),
                _ => None,
            })
            .unwrap_or_default()
    }

    /// State of the check box `key`.
    #[must_use]
    pub fn check_of(&self, key: &str) -> Check {
        self.widgets()
            .find_map(|(_, w)| match w.kind {
                Kind::Check { state, .. } if w.key == key => Some(state),
                _ => None,
            })
            .unwrap_or(Check::Off)
    }

    /// Index of the selected radio button in `group`.
    #[must_use]
    pub fn radio_of(&self, group: u8) -> usize {
        self.widgets()
            .filter(|(_, w)| matches!(w.kind, Kind::Radio { group: g, .. } if g == group))
            .position(|(_, w)| matches!(w.kind, Kind::Radio { on: true, .. }))
            .unwrap_or(0)
    }

    // ---- focus and keys ----------------------------------------------------

    fn focusable(&self, at: (usize, usize)) -> bool {
        self.widget(at).is_some_and(Widget::focusable)
    }

    fn stops(&self) -> Vec<(usize, usize)> {
        self.widgets().filter(|(_, w)| w.focusable()).map(|(at, _)| at).collect()
    }

    fn step(&mut self, forward: bool) {
        let stops = self.stops();
        if stops.is_empty() {
            return;
        }
        let i = stops.iter().position(|&s| s == self.focus).unwrap_or(0);
        let n = stops.len();
        self.focus = stops[if forward { (i + 1) % n } else { (i + n - 1) % n }];
    }

    /// Tab, ↓.
    pub fn next(&mut self) {
        self.step(true);
    }

    /// Shift+Tab, ↑.
    pub fn prev(&mut self) {
        self.step(false);
    }

    /// The focused input, if an input has the focus.
    pub fn field_mut(&mut self) -> Option<&mut TextField> {
        match &mut self.widget_mut(self.focus)?.kind {
            Kind::Input { field, .. } => Some(field),
            _ => None,
        }
    }

    #[must_use]
    pub fn input_focused(&self) -> bool {
        self.widget(self.focus).is_some_and(|w| matches!(w.kind, Kind::Input { .. }))
    }

    /// ←/→: the cursor in an input, otherwise the neighbour in the row.
    pub fn left(&mut self) {
        self.sideways(false);
    }

    pub fn right(&mut self) {
        self.sideways(true);
    }

    fn sideways(&mut self, forward: bool) {
        if let Some(field) = self.field_mut() {
            if forward {
                field.right();
            } else {
                field.left();
            }
            return;
        }
        let (row, col) = self.focus;
        let Some(Row::Widgets { widgets, .. }) = self.rows.get(row) else { return };
        let mut cols: Box<dyn Iterator<Item = usize>> =
            if forward { Box::new(col + 1..widgets.len()) } else { Box::new((0..col).rev()) };
        match cols.find(|&c| widgets[c].focusable()) {
            Some(c) => self.focus = (row, c),
            None => self.step(forward),
        }
    }

    /// Index of the button at `at` among all buttons.
    fn button_index(&self, at: (usize, usize)) -> Option<usize> {
        self.widget(at).filter(|w| matches!(w.kind, Kind::Button))?;
        Some(self.widgets().filter(|(_, w)| matches!(w.kind, Kind::Button)).take_while(|(p, _)| *p != at).count())
    }

    /// Space: toggles a check box, selects a radio button, presses a button.
    pub fn space(&mut self) -> Option<usize> {
        let at = self.focus;
        self.activate(at)
    }

    fn activate(&mut self, at: (usize, usize)) -> Option<usize> {
        if let Some(index) = self.button_index(at) {
            return Some(index);
        }
        let group = match &mut self.widget_mut(at)?.kind {
            Kind::Check { state, tristate } => {
                *state = state.next(*tristate);
                return None;
            }
            Kind::Radio { group, .. } => *group,
            _ => return None,
        };
        for row in &mut self.rows {
            if let Row::Widgets { widgets, .. } = row {
                for w in widgets {
                    if let Kind::Radio { group: g, on } = &mut w.kind
                        && *g == group
                    {
                        *on = false;
                    }
                }
            }
        }
        if let Some(Widget { kind: Kind::Radio { on, .. }, .. }) = self.widget_mut(at) {
            *on = true;
        }
        None
    }

    /// Enter: the focused button, or the default one.
    #[must_use]
    pub fn enter(&self) -> usize {
        self.button_index(self.focus).unwrap_or(self.default_button)
    }

    /// A hot key: focuses its widget and acts on it. Returns a pressed
    /// button. False-y (`None` with nothing found) when no widget has it.
    /// A label's hot key focuses the widget after it (an input).
    pub fn hotkey(&mut self, c: char) -> Option<Option<usize>> {
        let c = c.to_lowercase().next()?;
        let (at, label) = self
            .widgets()
            .find(|(_, w)| (w.focusable() || matches!(w.kind, Kind::Label)) && draw::hotkey(&w.label) == Some(c))
            .map(|(at, w)| (at, matches!(w.kind, Kind::Label)))?;
        if label {
            self.focus = self.stops().into_iter().find(|&stop| stop > at)?;
            return Some(None);
        }
        self.focus = at;
        Some(self.activate(at))
    }

    /// Ctrl+↓ in an input: opens its history. False when it has none.
    pub fn open_history(&mut self) -> bool {
        let Some(Widget { kind: Kind::Input { history, .. }, .. }) = self.widget(self.focus) else { return false };
        if history.is_empty() {
            return false;
        }
        let items = history.iter().map(|h| MenuItem::new(h.clone(), "")).collect();
        self.history = Some(Menu::new(t!("Historie", "History"), items).filterable());
        true
    }

    /// Puts history item `index` into the focused input and closes the list.
    pub fn pick_history(&mut self, index: usize) {
        self.history = None;
        let focus = self.focus;
        if let Some(Widget { kind: Kind::Input { field, history }, .. }) = self.widget_mut(focus)
            && let Some(text) = history.get(index)
        {
            field.set(&text.clone());
        }
    }

    // ---- drawing -----------------------------------------------------------

    /// Draws the form. Returns where the text cursor goes (a focused input).
    pub fn render(&mut self, buf: &mut Buffer, screen: Rect, theme: &Theme) -> Option<(u16, u16)> {
        let c = &theme.colors;
        let (fg, bg) = if self.danger { (c.danger_fg, c.danger_bg) } else { (c.dialog_fg, c.dialog_bg) };
        let normal = Theme::style(fg, bg);
        let hot = if self.danger { Theme::bold(c.danger_fg, c.danger_bg) } else { Theme::bold(c.dialog_title, bg) };
        let focused = Theme::bold(c.focus_fg, c.focus_bg);
        let label_hot = hot;
        let max_inner = usize::from(screen.width.saturating_sub(12)).max(10);
        let natural = self
            .rows
            .iter()
            .map(|row| match row {
                Row::Widgets { widgets, center } => {
                    let gap = if *center { BUTTON_GAP } else { GAP };
                    widgets.iter().map(Widget::natural).sum::<usize>() + gap * widgets.len().saturating_sub(1)
                }
                Row::Separator => 0,
            })
            .max()
            .unwrap_or(0);
        // A path to type wants room, like FAR's copy dialog.
        let has_input = self.widgets().any(|(_, w)| matches!(w.kind, Kind::Input { .. }));
        let least = if has_input { 66 } else { 36 };
        let inner_w = natural.max(draw::width(&self.title) + 4).max(least).min(max_inner);
        let lines = self.layout(inner_w);
        let height = u16::try_from(lines.len() + 4).unwrap_or(u16::MAX).min(screen.height);
        let width = u16::try_from(inner_w + 8).unwrap_or(u16::MAX);
        let inner = dialog_box(buf, screen, width, height, &self.title, theme, self.danger);
        let mut cursor = None;
        for (y, line) in lines.iter().enumerate() {
            let Ok(dy) = u16::try_from(y) else { break };
            let y = inner.y + dy;
            if y >= inner.bottom() {
                break;
            }
            let Some(line) = line else {
                let border = Theme::style(if self.danger { c.danger_border } else { c.dialog_border }, bg);
                let (left, right) = theme.lines.dialog_split;
                let x0 = inner.x.saturating_sub(2);
                draw::put(buf, x0, y, left, border);
                draw::text(buf, x0 + 1, y, &"─".repeat(usize::from(inner.width) + 2), inner.width + 2, border);
                draw::put(buf, inner.x + inner.width + 1, y, right, border);
                continue;
            };
            for &(x, at, w) in line {
                let Some(widget) = self.widget(at) else { continue };
                let x = inner.x + u16::try_from(x).unwrap_or(0);
                let w = u16::try_from(w).unwrap_or(0);
                let is_focused = at == self.focus && self.history.is_none();
                let style = if is_focused { focused } else { normal };
                let hot = if is_focused { focused } else { hot };
                match &widget.kind {
                    Kind::Label => {
                        draw::label(buf, x, y, &widget.label, w, normal, label_hot);
                    }
                    Kind::Input { field, .. } => {
                        let input = Theme::style(c.input_fg, c.input_bg);
                        let fresh = if is_focused { Theme::style(c.focus_fg, c.focus_bg) } else { input };
                        let cx = field.render(buf, x, y, w, input, fresh);
                        if is_focused {
                            cursor = Some((cx, y));
                        }
                    }
                    Kind::Check { state, .. } => {
                        let used = draw::text(buf, x, y, state.mark(), w, style);
                        if !widget.label.is_empty() {
                            draw::text(buf, x + used, y, " ", w.saturating_sub(used), style);
                            draw::label(buf, x + used + 1, y, &widget.label, w.saturating_sub(used + 1), style, hot);
                        }
                    }
                    Kind::Radio { on, .. } => {
                        let mark = if *on { "(•)" } else { "( )" };
                        let used = draw::text(buf, x, y, mark, w, style);
                        draw::text(buf, x + used, y, " ", w.saturating_sub(used), style);
                        draw::label(buf, x + used + 1, y, &widget.label, w.saturating_sub(used + 1), style, hot);
                    }
                    Kind::Button => {
                        let default = self.button_index(at) == Some(self.default_button);
                        let (open, close) = if default { ("{ ", " }") } else { ("[ ", " ]") };
                        let used = draw::text(buf, x, y, open, w, style);
                        let used =
                            used + draw::label(buf, x + used, y, &widget.label, w.saturating_sub(used), style, hot);
                        draw::text(buf, x + used, y, close, w.saturating_sub(used), style);
                    }
                }
            }
        }
        if let Some(menu) = &mut self.history {
            menu.render(buf, screen, theme);
            return None;
        }
        cursor
    }

    /// Visual lines: `None` is a separator, otherwise (x, widget, width) of
    /// every widget on the line. Rows wrap when wider than `width`.
    #[allow(clippy::type_complexity, reason = "a private layout result")]
    fn layout(&self, width: usize) -> Vec<Option<Vec<(usize, (usize, usize), usize)>>> {
        let mut lines = Vec::new();
        for (r, row) in self.rows.iter().enumerate() {
            let (widgets, center) = match row {
                Row::Widgets { widgets, center } => (widgets, *center),
                Row::Separator => {
                    lines.push(None);
                    continue;
                }
            };
            let gap = if center { BUTTON_GAP } else { GAP };
            let alone = widgets.len() == 1;
            let mut line: Vec<(usize, (usize, usize), usize)> = Vec::new();
            let mut x = 0;
            for (col, widget) in widgets.iter().enumerate() {
                let last = col + 1 == widgets.len();
                let w = if alone && matches!(widget.kind, Kind::Input { .. } | Kind::Label) {
                    width
                } else if last && matches!(widget.kind, Kind::Input { .. }) && widget.min_width == 0 {
                    // The rest of the line.
                    width.saturating_sub(x).max(10)
                } else {
                    widget.natural().min(width)
                };
                if !line.is_empty() && x + w > width {
                    lines.push(Some(Self::centered(std::mem::take(&mut line), width, center)));
                    x = 0;
                }
                line.push((x, (r, col), w));
                x += w + gap;
            }
            lines.push(Some(Self::centered(line, width, center)));
        }
        lines
    }

    fn centered(
        mut line: Vec<(usize, (usize, usize), usize)>,
        width: usize,
        center: bool,
    ) -> Vec<(usize, (usize, usize), usize)> {
        if center && let Some(&(x, _, w)) = line.last() {
            let shift = width.saturating_sub(x + w) / 2;
            for item in &mut line {
                item.0 += shift;
            }
        }
        line
    }
}

/// Style helper for callers drawing next to a form.
#[must_use]
pub fn normal_style(theme: &Theme, danger: bool) -> Style {
    let c = &theme.colors;
    if danger { Theme::style(c.danger_fg, c.danger_bg) } else { Theme::style(c.dialog_fg, c.dialog_bg) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Form {
        Form::new("Kopírovat")
            .text("Kopírovat do:")
            .input("target", "/tmp/", vec!["/a".into(), "/b".into()])
            .separator()
            .radios(0, &["&Ptát se", "Př&epsat", "Přes&kočit"], 0)
            .check("keep", "&Zachovat atributy", Check::On)
            .buttons(&["&Kopírovat", "Zr&ušit"], 0)
    }

    #[test]
    fn focus_moves_and_values_change() {
        let mut form = sample();
        assert!(form.input_focused(), "the first focusable widget is the input");
        form.field_mut().unwrap().insert('x');
        assert_eq!(form.text_of("target"), "x", "the prefilled text is replaced");
        form.next();
        form.right();
        assert_eq!(form.space(), None);
        assert_eq!(form.radio_of(0), 1);
        assert_eq!(form.hotkey('K'), Some(None));
        assert_eq!(form.radio_of(0), 2);
        form.hotkey('z');
        assert_eq!(form.check_of("keep"), Check::Off);
        assert_eq!(form.enter(), 0, "the default button");
        assert_eq!(form.hotkey('u'), Some(Some(1)));
        assert_eq!(form.enter(), 1, "the focused button");
        assert_eq!(form.hotkey('q'), None);
        for _ in 0..6 {
            form.prev();
        }
        assert!(form.input_focused());
        assert!(form.open_history());
        form.pick_history(1);
        assert_eq!(form.text_of("target"), "/b");
    }

    #[test]
    fn inputs_in_rows_and_label_hot_keys() {
        let mut form = Form::new("Hledat")
            .row(|r| r.label("&Maska:").input("mask", "*", Vec::new()))
            .row(|r| {
                r.label("Velikost &od").input_w("min", "", Vec::new(), 8).label("do").input_w("max", "", Vec::new(), 8)
            })
            .buttons(&["&Hledat", "&Zrušit"], 0);
        assert_eq!(form.hotkey('o'), Some(None));
        form.field_mut().unwrap().insert('5');
        assert_eq!(form.text_of("min"), "5");
        form.hotkey('m');
        form.field_mut().unwrap().insert('x');
        assert_eq!(form.text_of("mask"), "x");
        let lines = form.layout(60);
        let mask_row = lines[0].as_ref().unwrap();
        assert_eq!(mask_row[1].0 + mask_row[1].2, 60, "the mask input takes the rest of the row");
        let size_row = lines[1].as_ref().unwrap();
        assert_eq!(size_row[1].2, 8);
        assert_eq!(size_row[3].2, 8);
    }

    #[test]
    fn tristate_check_boxes() {
        let mut form = Form::new("Atributy").row(|r| r.check("a", "", Check::Mixed).check("b", "", Check::On));
        form.space();
        assert_eq!(form.check_of("a"), Check::Off);
        form.space();
        form.space();
        assert_eq!(form.check_of("a"), Check::Mixed, "a mixed start can return to mixed");
        form.right();
        form.space();
        form.space();
        assert_eq!(form.check_of("b"), Check::On, "a plain check box has two states");
    }

    #[test]
    fn renders_with_wrapped_buttons() {
        let mut form = Form::new("Soubor už existuje")
            .text("x")
            .buttons(&["&Přepsat", "Př&eskočit", "Přejme&novat", "Př&ipojit", "Přepsat &starší", "&Zrušit"], 0);
        let area = Rect::new(0, 0, 50, 20);
        let mut buf = Buffer::empty(area);
        let theme = Theme::new(crate::LineStyle::Modern, crate::PaletteKind::Dark);
        form.render(&mut buf, area, &theme);
        let text: String = (0..area.height)
            .map(|y| (0..area.width).map(|x| buf[(x, y)].symbol().to_string()).collect::<String>() + "\n")
            .collect();
        assert!(text.contains("{ Přepsat }"), "{text}");
        assert!(text.contains("[ Zrušit ]"), "{text}");
        let button_lines = text.lines().filter(|l| l.contains("[ ") || l.contains("{ ")).count();
        assert!(button_lines >= 2, "the buttons wrap: {text}");
    }
}
