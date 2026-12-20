//! The internal viewer (F3) as a full-screen layer, with its search, go to
//! and encoding dialogs.

use std::path::Path;
use std::time::{Duration, Instant};

use nearmc_core::{t, tf};
use nearmc_ui::dialog::{self, InputDialog, Menu, MenuItem, TextView};
use nearmc_ui::{Buffer, Check, Form, Rect, Theme};
use nearmc_vfs::ops;
use nearmc_viewer::{Mode, Outcome, Query, Viewer, encoding, parse_position, render as viewer_ui};

use super::{App, FormPurpose, InputPurpose, Layer, MenuPurpose, Request};
use crate::help;
use crate::keys::{Key, KeyCode};

/// Time a search may take per poll before the screen is redrawn.
const SEARCH_SLICE: Duration = Duration::from_millis(15);

impl App {
    /// F3: opens `path` in the viewer.
    pub(super) fn open_viewer(&mut self, path: &Path) {
        match Viewer::open(path) {
            Ok(viewer) => self.layers.push(Layer::Viewer(Box::new(viewer))),
            Err(err) => self.message(t!("Prohlížeč", "Viewer"), vec![path.display().to_string(), ops::describe(&err)]),
        }
    }

    /// The viewer under the dialogs (the topmost one).
    pub(super) fn viewer_mut(&mut self) -> Option<&mut Viewer> {
        self.layers.iter_mut().rev().find_map(|layer| match layer {
            Layer::Viewer(viewer) => Some(viewer.as_mut()),
            _ => None,
        })
    }

    /// Keys when the viewer is the top layer.
    pub(super) fn viewer_key(&mut self, key: Key) -> Option<Request> {
        let m = key.mods;
        let (ctrl, alt, shift) = (m.ctrl && !m.alt, m.alt && !m.ctrl, m.shift);
        let plain = !m.ctrl && !m.alt;
        let Some(Layer::Viewer(viewer)) = self.layers.last_mut() else { return None };
        if viewer.searching() {
            if key.code == KeyCode::Esc {
                viewer.cancel_search();
            }
            return None;
        }
        match key.code {
            KeyCode::Esc | KeyCode::F(3 | 10) if !shift => {
                self.layers.pop();
            }
            KeyCode::F(1) if plain => {
                let lines = help::viewer().iter().map(|l| (*l).to_string()).collect();
                self.layers.push(Layer::Text(TextView::new(t!("Nápověda prohlížeče", "Viewer help"), lines)));
            }
            KeyCode::F(2) if plain => viewer.toggle_wrap(),
            KeyCode::F(4) if plain => viewer.toggle_mode(),
            KeyCode::F(5) if plain => self.goto_dialog(),
            KeyCode::F(8) if alt => self.goto_dialog(),
            KeyCode::F(6) if plain && !shift => {
                let path = viewer.path().to_path_buf();
                self.layers.pop();
                return Some(Request::Edit(path));
            }
            KeyCode::F(7) if plain && !shift => self.search_form(),
            KeyCode::F(7) if (plain && shift) || alt => {
                let backward = alt;
                match viewer.search_again(backward) {
                    Ok(true) => {}
                    Ok(false) => self.search_form(),
                    Err(err) => self.message(t!("Hledání", "Search"), vec![err]),
                }
            }
            KeyCode::F(8) if plain => self.encoding_menu(),
            KeyCode::Up if !alt => viewer.up(1),
            KeyCode::Down if !alt => viewer.down(1),
            KeyCode::PageUp => viewer.page_up(),
            KeyCode::PageDown | KeyCode::Char(' ') => viewer.page_down(),
            KeyCode::Home => viewer.home(),
            KeyCode::End => viewer.end(),
            KeyCode::Left if ctrl && shift => viewer.line_home(),
            KeyCode::Left => viewer.sideways(if ctrl { -20 } else { -1 }),
            KeyCode::Right => viewer.sideways(if ctrl { 20 } else { 1 }),
            _ => {}
        }
        None
    }

    /// The wheel scrolls the viewer.
    pub(super) fn viewer_scroll(&mut self, up: bool) {
        if let Some(Layer::Viewer(viewer)) = self.layers.last_mut() {
            if up {
                viewer.up(3);
            } else {
                viewer.down(3);
            }
        }
    }

    fn search_form(&mut self) {
        let query = self.viewer_mut().and_then(|v| v.last_query().cloned()).unwrap_or_default();
        let text = self.search_history.last().cloned().unwrap_or_default();
        let form = Form::new(t!("Hledat", "Search"))
            .text(t!("Hledat:", "Search for:"))
            .input("text", &text, self.search_history.clone())
            .separator()
            .check("case", t!("&Rozlišovat velikost písmen", "Cas&e sensitive"), Check::from_bool(query.case_sensitive))
            .check("words", t!("&Celá slova", "&Whole words"), Check::from_bool(query.whole_words))
            .check("hex", t!("He&x (bajty jako 48 65 6C)", "He&x (bytes like 48 65 6C)"), Check::from_bool(query.hex))
            .check("backward", t!("&Pozpátku", "&Backwards"), Check::from_bool(query.backward))
            .separator()
            .buttons(t!(&["&Hledat", "&Zrušit"], &["&Search", "&Cancel"]), 0);
        self.layers.push(Layer::Form(form, FormPurpose::ViewerSearch));
    }

    pub(super) fn on_search_form(&mut self, form: &Form) {
        let text = form.text_of("text");
        if text.is_empty() {
            return;
        }
        self.search_history.retain(|t| *t != text);
        self.search_history.push(text.clone());
        let query = Query {
            text,
            hex: form.check_of("hex") == Check::On,
            case_sensitive: form.check_of("case") == Check::On,
            whole_words: form.check_of("words") == Check::On,
            backward: form.check_of("backward") == Check::On,
        };
        if let Some(viewer) = self.viewer_mut()
            && let Err(err) = viewer.start_search(query)
        {
            self.message(t!("Hledání", "Search"), vec![err]);
        }
    }

    fn goto_dialog(&mut self) {
        let dialog = InputDialog::new(
            t!("Přejít", "Go to"),
            t!("Pozice: 50%, 0x1F00, 1F00h nebo bajty", "Position: 50%, 0x1F00, 1F00h or bytes"),
            "",
        );
        self.layers.push(Layer::Input(dialog, InputPurpose::ViewerGoto));
    }

    pub(super) fn on_goto(&mut self, text: &str) {
        let Some(viewer) = self.viewer_mut() else { return };
        match parse_position(text, viewer.len()) {
            Some(pos) => viewer.goto(pos),
            None => self
                .message(t!("Přejít", "Go to"), vec![tf!("„{}“ není pozice", "“{}” is not a position", text.trim())]),
        }
    }

    fn encoding_menu(&mut self) {
        let Some(viewer) = self.viewer_mut() else { return };
        let (current, detected) = (viewer.encoding(), viewer.detected());
        let items = encoding::ALL
            .iter()
            .map(|e| {
                let mark = if *e == detected { t!("  (zjištěno)", "  (detected)") } else { "" };
                MenuItem::new(e.name(), format!("{}{mark}", e.description()))
            })
            .collect();
        let selected = encoding::ALL.iter().position(|e| *e == current).unwrap_or(0);
        let menu = Menu::new(t!("Kódování", "Encoding"), items).with_selected(selected);
        self.layers.push(Layer::Menu(menu, MenuPurpose::Encodings));
    }

    pub(super) fn on_encoding(&mut self, index: usize) {
        if let (Some(encoding), Some(viewer)) = (encoding::ALL.get(index).copied(), self.viewer_mut()) {
            viewer.set_encoding(encoding);
        }
    }

    /// Runs searches and follows growing files. Returns whether to redraw.
    pub(super) fn poll_viewers(&mut self) -> bool {
        let now = Instant::now();
        let mut changed = false;
        let mut not_found = None;
        for layer in &mut self.layers {
            let Layer::Viewer(viewer) = layer else { continue };
            changed |= viewer.tick(now);
            if viewer.searching() {
                changed = true;
                if viewer.search_step(SEARCH_SLICE) == Some(Outcome::NotFound) {
                    not_found = viewer.last_query().map(|q| q.text.clone());
                }
            }
        }
        changed |= self.tick_quick_views(now);
        if let Some(text) = not_found {
            self.message_with(t!("Hledání", "Search"), vec![tf!("„{}“ nenalezeno", "“{}” not found", text)], false);
        }
        changed
    }

    /// Whether a viewer needs polling soon (searching: at once).
    pub(super) fn viewer_due(&self) -> Option<Instant> {
        let viewers = self.layers.iter().filter_map(|l| match l {
            Layer::Viewer(v) => Some(v.as_ref()),
            _ => None,
        });
        let mut due = None;
        for viewer in viewers {
            let at = if viewer.searching() { Instant::now() } else { Instant::now() + Duration::from_millis(500) };
            due = Some(due.map_or(at, |d: Instant| d.min(at)));
        }
        due
    }

    /// Draws the topmost viewer over the whole screen; returns its index in
    /// the layers.
    pub(super) fn render_viewer(&mut self, area: Rect, buf: &mut Buffer, theme: &Theme) -> Option<usize> {
        let index = self.layers.iter().rposition(|l| matches!(l, Layer::Viewer(_)))?;
        let Layer::Viewer(viewer) = &mut self.layers[index] else { return None };
        let body = Rect::new(area.x, area.y, area.width, area.height.saturating_sub(1));
        viewer_ui::render(buf, body, viewer, theme);
        let labels = if nearmc_core::i18n::is_english() {
            [
                "Help",
                if viewer.wraps() { "Unwrap" } else { "Wrap" },
                "Quit",
                if viewer.mode() == Mode::Hex { "Text" } else { "Hex" },
                "Goto",
                "Edit",
                "Search",
                "Encode",
                "",
                "Quit",
            ]
        } else {
            [
                "Pomoc",
                if viewer.wraps() { "Nezal." } else { "Zalam." },
                "Konec",
                if viewer.mode() == Mode::Hex { "Text" } else { "Hex" },
                "Pozice",
                "Uprav",
                "Hledat",
                "Kódov.",
                "",
                "Konec",
            ]
        };
        self.key_bar_y = area.y + area.height - 1;
        self.key_bar = dialog::key_bar(buf, Rect::new(area.x, self.key_bar_y, area.width, 1), &labels, theme);
        Some(index)
    }
}
