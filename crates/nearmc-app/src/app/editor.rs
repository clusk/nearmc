//! The internal editor (F4) as a full-screen layer, with its dialogs:
//! search and replace, go to, encodings, saving and closing.

use std::path::Path;

use nearmc_core::{t, tf};
use nearmc_editor::{Editor, Eol, Format, Options, Query, render as editor_ui};
use nearmc_ui::dialog::{self, ConfirmDialog, InputDialog, Menu, MenuItem, TextView};
use nearmc_ui::{Buffer, Check, Form, Rect, Theme};
use nearmc_vfs::ops;
use nearmc_viewer::encoding::{self, Encoding};

use super::{App, ConfirmPurpose, FormPurpose, InputPurpose, Layer, MenuPurpose, Request};
use crate::help;
use crate::keys::{Key, KeyCode, Mods, Mouse, MouseKind};

/// Where saving goes on after a question was answered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SaveStage {
    /// Is the file changed on disk?
    Disk,
    /// Did loading replace broken bytes?
    Lossy,
    /// Can the encoding express every character?
    Encodable,
    Write,
}

/// What follows a successful save.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum AfterSave {
    Stay,
    Close,
    /// F6: on to the viewer.
    View,
}

impl App {
    fn editor_options(&self) -> Options {
        let e = self.config.editor;
        Options { tab_size: e.tab_size, expand_tabs: e.expand_tabs, auto_indent: e.auto_indent }
    }

    /// F4: opens `path` in the editor (a missing file is created on save).
    pub(super) fn open_editor(&mut self, path: &Path) {
        match Editor::open(path, self.editor_options()) {
            Ok(editor) => self.layers.push(Layer::Editor(Box::new(editor))),
            Err(err) => self.message(t!("Editor", "Editor"), vec![path.display().to_string(), ops::describe(&err)]),
        }
    }

    /// The editor under the dialogs (the topmost one).
    pub(super) fn editor_mut(&mut self) -> Option<&mut Editor> {
        self.layers.iter_mut().rev().find_map(|layer| match layer {
            Layer::Editor(editor) => Some(editor.as_mut()),
            _ => None,
        })
    }

    /// Keys when the editor is the top layer.
    pub(super) fn editor_key(&mut self, key: Key) -> Option<Request> {
        let m = key.mods;
        let (ctrl, alt, shift) = (m.ctrl && !m.alt, m.alt && !m.ctrl, m.shift);
        let plain = !m.ctrl && !m.alt;
        if let KeyCode::F(n) = key.code {
            return self.editor_function_key(n, m);
        }
        // Clipboard keys first: they need the app as well.
        match key.code {
            KeyCode::Char('c' | 'C') | KeyCode::Insert if ctrl && !shift => return self.editor_copy(false),
            KeyCode::Char('x' | 'X') if ctrl && !shift => return self.editor_copy(true),
            KeyCode::Delete if plain && shift => return self.editor_copy(true),
            KeyCode::Char('v' | 'V') if ctrl && !shift => return Some(Request::Paste),
            KeyCode::Insert if plain && shift => return Some(Request::Paste),
            _ => {}
        }
        let Some(Layer::Editor(ed)) = self.layers.last_mut() else { return None };
        let word = ctrl;
        match key.code {
            KeyCode::Esc => return self.close_editor(),
            // Column blocks: Alt+Shift+arrows.
            KeyCode::Left if alt && shift => ed.column_move(-1, 0),
            KeyCode::Right if alt && shift => ed.column_move(1, 0),
            KeyCode::Up if alt && shift => ed.column_move(0, -1),
            KeyCode::Down if alt && shift => ed.column_move(0, 1),
            KeyCode::Left if word => ed.word_left(shift),
            KeyCode::Right if word => ed.word_right(shift),
            KeyCode::Left if plain => ed.left_by(shift),
            KeyCode::Right if plain => ed.right_by(shift),
            KeyCode::Up if ctrl && !shift => ed.scroll(-1),
            KeyCode::Down if ctrl && !shift => ed.scroll(1),
            KeyCode::Up if plain => ed.up(1, shift),
            KeyCode::Down if plain => ed.down(1, shift),
            KeyCode::PageUp | KeyCode::Home if ctrl => ed.file_start(shift),
            KeyCode::PageDown | KeyCode::End if ctrl => ed.file_end(shift),
            KeyCode::PageUp => ed.page_up(shift),
            KeyCode::PageDown => ed.page_down(shift),
            KeyCode::Home => ed.home(shift),
            KeyCode::End => ed.end(shift),
            KeyCode::Insert if plain => ed.toggle_overwrite(),
            KeyCode::Enter if plain => ed.newline(),
            KeyCode::Tab if plain => ed.tab(),
            KeyCode::Backspace if alt => {
                ed.undo();
            }
            KeyCode::Backspace if ctrl => ed.delete_word_left(),
            KeyCode::Backspace => ed.backspace(),
            KeyCode::Delete if ctrl => ed.delete_word_right(),
            KeyCode::Delete if plain => ed.delete(),
            KeyCode::Char('z' | 'Z') if ctrl && shift => {
                ed.redo();
            }
            KeyCode::Char('z' | 'Z') if ctrl => {
                ed.undo();
            }
            KeyCode::Char('y' | 'Y') if ctrl => ed.delete_line(),
            KeyCode::Char('k' | 'K') if ctrl => ed.delete_to_line_end(),
            KeyCode::Char('a' | 'A') if ctrl => ed.select_all(),
            KeyCode::Char('u' | 'U') if ctrl => ed.clear_selection(),
            KeyCode::Char('i' | 'I') if alt => ed.indent(false),
            KeyCode::Char('u' | 'U') if alt => ed.indent(true),
            // Plain, Shift, and AltGr (Ctrl+Alt) produce characters.
            KeyCode::Char(c) if (plain || (m.ctrl && m.alt)) && !c.is_control() => ed.type_char(c),
            _ => {}
        }
        None
    }

    fn editor_function_key(&mut self, n: u8, m: Mods) -> Option<Request> {
        let (ctrl, alt, shift) = (m.ctrl && !m.alt, m.alt && !m.ctrl, m.shift);
        let plain = !m.ctrl && !m.alt;
        match n {
            1 if plain && !shift => {
                let lines = help::editor().iter().map(|l| (*l).to_string()).collect();
                self.layers.push(Layer::Text(TextView::new(t!("Nápověda editoru", "Editor help"), lines)));
            }
            2 if plain && !shift => self.editor_save(SaveStage::Disk, AfterSave::Stay),
            2 if plain && shift => self.save_as_form(),
            6 if plain && !shift => {
                if self.editor_mut().is_some_and(|ed| ed.modified()) {
                    self.editor_save(SaveStage::Disk, AfterSave::View);
                } else {
                    self.editor_to_viewer();
                }
            }
            7 if plain && !shift => self.editor_search_form(false),
            7 if ctrl && !shift => self.editor_search_form(true),
            7 if (plain && shift) || alt => {
                let backward = alt;
                let ed = self.editor_mut()?;
                match ed.find_again(backward) {
                    Ok(Some(true)) => {}
                    Ok(Some(false)) => self.not_found(),
                    Ok(None) => self.editor_search_form(false),
                    Err(err) => self.message(t!("Hledání", "Search"), vec![err]),
                }
            }
            8 if plain => self.editor_encoding_menu(),
            8 if alt => self.editor_goto_dialog(),
            10 if plain && !shift => return self.close_editor(),
            10 if plain && shift => self.editor_save(SaveStage::Disk, AfterSave::Close),
            _ => {}
        }
        None
    }

    /// Ctrl+C / Ctrl+X: the block to the clipboard.
    fn editor_copy(&mut self, cut: bool) -> Option<Request> {
        let Some(Layer::Editor(ed)) = self.layers.last_mut() else { return None };
        let column = ed.column_block();
        let text = if cut { ed.cut() } else { ed.selected_text() }?;
        self.clipboard = Some((text.clone(), column));
        Some(Request::Copy(text))
    }

    /// Pasted text goes into the editor; the column block copied last is
    /// pasted as a column.
    pub(super) fn editor_paste(&mut self, text: &str) {
        let column = self.clipboard.as_ref().is_some_and(|(copied, column)| *column && copied == text);
        if let Some(Layer::Editor(ed)) = self.layers.last_mut() {
            if column {
                ed.insert_column(text);
            } else {
                ed.insert_text(text);
            }
        }
    }

    /// The wheel scrolls, a click moves the cursor.
    pub(super) fn editor_mouse(&mut self, mouse: Mouse) -> super::Outcome {
        let area = self.editor_area;
        let Some(Layer::Editor(ed)) = self.layers.last_mut() else { return super::Outcome::default() };
        match mouse.kind {
            MouseKind::ScrollUp => ed.scroll_view(-3),
            MouseKind::ScrollDown => ed.scroll_view(3),
            MouseKind::Left | MouseKind::Right => {
                if mouse.y >= area.y && mouse.y < area.y + area.height && mouse.x >= area.x {
                    ed.click(usize::from(mouse.x - area.x), usize::from(mouse.y - area.y), self.held.shift);
                } else {
                    return self.key_bar_click(mouse).unwrap_or_default();
                }
            }
        }
        super::Outcome::redraw()
    }

    /// Esc, F10: closes, asking first about unsaved changes.
    fn close_editor(&mut self) -> Option<Request> {
        let ed = self.editor_mut()?;
        if !ed.modified() {
            self.layers.pop();
            return None;
        }
        let name = ed.path().file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned());
        let dialog = ConfirmDialog::new(
            t!("Editor", "Editor"),
            vec![
                tf!("Soubor „{}“ je změněný.", "File “{}” has been modified.", name),
                t!("Uložit změny?", "Save the changes?").into(),
            ],
            t!(&["&Uložit", "&Neukládat", "&Pokračovat"], &["&Save", "&Don't save", "&Continue editing"]),
            false,
        );
        self.layers.push(Layer::Confirm(dialog, ConfirmPurpose::EditorClose));
        None
    }

    pub(super) fn on_editor_close(&mut self, index: usize) {
        match index {
            0 => self.editor_save(SaveStage::Disk, AfterSave::Close),
            1 => {
                self.pop_editor();
            }
            _ => {}
        }
    }

    fn pop_editor(&mut self) -> Option<Box<Editor>> {
        let index = self.layers.iter().rposition(|l| matches!(l, Layer::Editor(_)))?;
        let Layer::Editor(ed) = self.layers.remove(index) else { return None };
        self.refresh_after_edit(ed.path());
        Some(ed)
    }

    /// A saved file shows in the panels at once.
    fn refresh_after_edit(&mut self, path: &Path) {
        if let Some(dir) = path.parent() {
            let dir = dir.to_path_buf();
            for side in 0..2 {
                if self.panels[side].path == dir {
                    self.reload(side);
                }
            }
        }
    }

    /// F6: the same file in the viewer.
    fn editor_to_viewer(&mut self) {
        if let Some(ed) = self.pop_editor() {
            self.open_viewer(ed.path());
        }
    }

    /// Saves the topmost editor, asking where needed; `stage` is where
    /// the checks continue.
    pub(super) fn editor_save(&mut self, stage: SaveStage, after: AfterSave) {
        let Some(ed) = self.editor_mut() else { return };
        let ask = |lines: Vec<String>, buttons: &[&str]| ConfirmDialog::new(t!("Uložit", "Save"), lines, buttons, true);
        let path = ed.path().display().to_string();
        let encoding = ed.format().encoding;
        let next = match stage {
            SaveStage::Disk if ed.changed_on_disk() => {
                let dialog = ask(
                    vec![
                        path,
                        t!(
                            "Soubor se od otevření změnil na disku. Přepsat ho?",
                            "The file changed on disk since it was opened. Overwrite it?"
                        )
                        .into(),
                    ],
                    t!(&["&Přepsat", "&Zrušit"], &["&Overwrite", "&Cancel"]),
                );
                self.layers.push(Layer::Confirm(dialog, ConfirmPurpose::EditorSave(SaveStage::Lossy, after)));
                return;
            }
            SaveStage::Disk | SaveStage::Lossy if ed.lossy() => {
                let dialog = ask(
                    vec![
                        path,
                        tf!(
                            "Soubor obsahoval bajty, které v {} nedávají znaky.",
                            "The file had bytes that are not characters in {}.",
                            encoding.name()
                        ),
                        t!("Uložením se nahradí znakem �.", "Saving replaces them with �.").into(),
                    ],
                    t!(&["&Uložit", "&Zrušit"], &["&Save", "&Cancel"]),
                );
                self.layers.push(Layer::Confirm(dialog, ConfirmPurpose::EditorSave(SaveStage::Encodable, after)));
                return;
            }
            SaveStage::Disk | SaveStage::Lossy | SaveStage::Encodable => {
                let missing = ed.unencodable(encoding);
                if missing > 0 {
                    let dialog = ask(
                        vec![tf!(
                            "{} znaků nejde zapsat v {}; uloží se jako „?“.",
                            "{} characters cannot be written in {}; they are saved as “?”.",
                            missing,
                            encoding.name()
                        )],
                        t!(
                            &["Uložit v &UTF-8", "&Přesto uložit", "&Zrušit"],
                            &["Save as &UTF-8", "Save &anyway", "&Cancel"]
                        ),
                    );
                    self.layers.push(Layer::Confirm(dialog, ConfirmPurpose::EditorEncode(after)));
                    return;
                }
                SaveStage::Write
            }
            SaveStage::Write => SaveStage::Write,
        };
        debug_assert_eq!(next, SaveStage::Write);
        match ed.save() {
            Ok(()) => self.after_save(after),
            Err(err) => self.message(t!("Uložit", "Save"), vec![path, ops::describe(&err)]),
        }
    }

    fn after_save(&mut self, after: AfterSave) {
        match after {
            AfterSave::Stay => {
                let path = self.editor_mut().map(|ed| ed.path().to_path_buf());
                if let Some(path) = path {
                    self.refresh_after_edit(&path);
                }
            }
            AfterSave::Close => {
                self.pop_editor();
            }
            AfterSave::View => self.editor_to_viewer(),
        }
    }

    pub(super) fn on_editor_encode(&mut self, index: usize, after: AfterSave) {
        match index {
            0 => {
                if let Some(ed) = self.editor_mut() {
                    let _ = ed.set_encoding(Encoding::Utf8);
                }
                self.editor_save(SaveStage::Write, after);
            }
            1 => self.editor_save(SaveStage::Write, after),
            _ => {}
        }
    }

    /// Shift+F2: another name, encoding and line endings.
    fn save_as_form(&mut self) {
        let Some(ed) = self.editor_mut() else { return };
        let format = ed.format();
        let path = ed.path().display().to_string();
        let names: Vec<&str> = encoding::ALL.iter().map(|e| e.name()).collect();
        let selected = encoding::ALL.iter().position(|e| *e == format.encoding).unwrap_or(0);
        let eol = match format.eol {
            Eol::Lf => 0,
            Eol::CrLf => 1,
            Eol::Cr => 2,
        };
        let form = Form::new(t!("Uložit jako", "Save as"))
            .text(t!("Uložit do:", "Save to:"))
            .input("path", &path, Vec::new())
            .separator()
            .text(t!("Kódování:", "Encoding:"))
            .radios(0, &names, selected)
            .check("bom", t!("Značka &BOM (UTF-8, UTF-16)", "&BOM mark (UTF-8, UTF-16)"), Check::from_bool(format.bom))
            .separator()
            .text(t!("Konce řádků:", "Line endings:"))
            .radios(1, &["&LF (Unix)", "C&RLF (Windows)", "&CR (Mac)"], eol)
            .separator()
            .buttons(t!(&["&Uložit", "&Zrušit"], &["&Save", "&Cancel"]), 0);
        self.layers.push(Layer::Form(form, FormPurpose::EditorSaveAs));
    }

    pub(super) fn on_save_as_form(&mut self, form: &Form) {
        let text = form.text_of("path");
        if text.trim().is_empty() {
            return;
        }
        let path = self.resolve(text.trim());
        let encoding = encoding::ALL.get(form.radio_of(0)).copied().unwrap_or(Encoding::Utf8);
        let eol = match form.radio_of(1) {
            1 => Eol::CrLf,
            2 => Eol::Cr,
            _ => Eol::Lf,
        };
        let bom = form.check_of("bom") == Check::On && nearmc_editor::doc::has_bom(encoding);
        let Some(ed) = self.editor_mut() else { return };
        let missing = ed.unencodable(encoding);
        let result = ed.save_as(&path, Format { encoding, bom, eol });
        match result {
            Ok(()) => {
                self.refresh_after_edit(&path);
                if missing > 0 {
                    self.message(
                        t!("Uložit jako", "Save as"),
                        vec![tf!(
                            "{} znaků nešlo zapsat v {}; uložily se jako „?“.",
                            "{} characters could not be written in {}; they were saved as “?”.",
                            missing,
                            encoding.name()
                        )],
                    );
                }
            }
            Err(err) => {
                self.message(t!("Uložit jako", "Save as"), vec![path.display().to_string(), ops::describe(&err)]);
            }
        }
    }

    fn editor_search_form(&mut self, replace: bool) {
        let query = self.editor_mut().and_then(|ed| ed.last_query().cloned()).unwrap_or_default();
        let text = self.search_history.last().cloned().unwrap_or_default();
        let mut form = Form::new(if replace { t!("Nahradit", "Replace") } else { t!("Hledat", "Search") })
            .text(t!("Hledat:", "Search for:"))
            .input("text", &text, self.search_history.clone());
        if replace {
            let with = self.replace_history.last().cloned().unwrap_or_default();
            form = form.text(t!("Nahradit za:", "Replace with:")).input("with", &with, self.replace_history.clone());
        }
        let form = form
            .separator()
            .check("case", t!("&Rozlišovat velikost písmen", "Cas&e sensitive"), Check::from_bool(query.case_sensitive))
            .check("words", t!("&Celá slova", "&Whole words"), Check::from_bool(query.whole_words))
            .check("regex", t!("Regulární &výraz", "Re&gular expression"), Check::from_bool(query.regex))
            .check("backward", t!("&Pozpátku", "&Backwards"), Check::from_bool(query.backward))
            .separator()
            .buttons(
                if replace {
                    t!(&["&Nahradit", "&Zrušit"], &["&Replace", "&Cancel"])
                } else {
                    t!(&["&Hledat", "&Zrušit"], &["&Search", "&Cancel"])
                },
                0,
            );
        let purpose = if replace { FormPurpose::EditorReplace } else { FormPurpose::EditorSearch };
        self.layers.push(Layer::Form(form, purpose));
    }

    fn query_of(&mut self, form: &Form) -> Option<Query> {
        let text = form.text_of("text");
        if text.is_empty() {
            return None;
        }
        self.search_history.retain(|t| *t != text);
        self.search_history.push(text.clone());
        Some(Query {
            text,
            case_sensitive: form.check_of("case") == Check::On,
            whole_words: form.check_of("words") == Check::On,
            regex: form.check_of("regex") == Check::On,
            backward: form.check_of("backward") == Check::On,
        })
    }

    pub(super) fn on_editor_search(&mut self, form: &Form) {
        let Some(query) = self.query_of(form) else { return };
        let Some(ed) = self.editor_mut() else { return };
        match ed.find(&query, true) {
            Ok(true) => {}
            Ok(false) => self.not_found(),
            Err(err) => self.message(t!("Hledání", "Search"), vec![err]),
        }
    }

    pub(super) fn on_editor_replace(&mut self, form: &Form) {
        let Some(query) = self.query_of(form) else { return };
        let with = form.text_of("with");
        self.replace_history.retain(|t| *t != with);
        self.replace_history.push(with.clone());
        self.replace_next(query, with);
    }

    /// Finds the next match and asks what to do with it.
    fn replace_next(&mut self, query: Query, with: String) {
        let Some(ed) = self.editor_mut() else { return };
        match ed.find(&query, false) {
            Ok(true) => {
                let found = ed.selected_text().unwrap_or_default();
                let dialog = ConfirmDialog::new(
                    t!("Nahradit", "Replace"),
                    vec![
                        tf!("Nahradit „{}“", "Replace “{}”", short(&found)),
                        tf!("za „{}“?", "with “{}”?", short(&with)),
                    ],
                    t!(&["&Nahradit", "&Vše", "&Přeskočit", "&Zrušit"], &["&Replace", "&All", "&Skip", "&Cancel"]),
                    false,
                );
                self.layers.push(Layer::Confirm(dialog, ConfirmPurpose::EditorReplace { query, with }));
            }
            Ok(false) => self.not_found(),
            Err(err) => self.message(t!("Nahradit", "Replace"), vec![err]),
        }
    }

    pub(super) fn on_editor_replace_answer(&mut self, index: usize, query: Query, with: String) {
        let Some(ed) = self.editor_mut() else { return };
        let result = match index {
            0 => ed.replace_match(&query, &with).map(|()| true),
            1 => ed.replace_rest(&query, &with).map(|n| {
                self.message_with(
                    t!("Nahradit", "Replace"),
                    vec![tf!("Nahrazeno výskytů: {}", "Replaced: {}", n)],
                    false,
                );
                false
            }),
            2 => Ok(true),
            _ => Ok(false),
        };
        match result {
            Ok(true) => self.replace_next(query, with),
            Ok(false) => {}
            Err(err) => self.message(t!("Nahradit", "Replace"), vec![err]),
        }
    }

    fn not_found(&mut self) {
        let text = self.editor_mut().and_then(|ed| ed.last_query().map(|q| q.text.clone())).unwrap_or_default();
        self.message_with(t!("Hledání", "Search"), vec![tf!("„{}“ nenalezeno", "“{}” not found", text)], false);
    }

    fn editor_goto_dialog(&mut self) {
        let dialog = InputDialog::new(
            t!("Přejít", "Go to"),
            t!("Řádek, případně sloupec (120 nebo 120:5)", "Line, optionally column (120 or 120:5)"),
            "",
        );
        self.layers.push(Layer::Input(dialog, InputPurpose::EditorGoto));
    }

    pub(super) fn on_editor_goto(&mut self, text: &str) {
        let mut parts = text.trim().splitn(2, [':', ',']);
        let line = parts.next().and_then(|p| p.trim().parse::<usize>().ok());
        let col = parts.next().map(|p| p.trim().parse::<usize>().ok());
        match (line, col) {
            (Some(line), None | Some(Some(_))) => {
                let col = col.flatten().unwrap_or(1);
                if let Some(ed) = self.editor_mut() {
                    ed.goto(line.saturating_sub(1), col.saturating_sub(1));
                }
            }
            _ => self.message(t!("Přejít", "Go to"), vec![tf!("„{}“ není řádek", "“{}” is not a line", text.trim())]),
        }
    }

    fn editor_encoding_menu(&mut self) {
        let Some(ed) = self.editor_mut() else { return };
        let current = ed.format().encoding;
        let items = encoding::ALL.iter().map(|e| MenuItem::new(e.name(), e.description())).collect();
        let selected = encoding::ALL.iter().position(|e| *e == current).unwrap_or(0);
        let menu = Menu::new(t!("Kódování", "Encoding"), items).with_selected(selected);
        self.layers.push(Layer::Menu(menu, MenuPurpose::EditorEncodings));
    }

    pub(super) fn on_editor_encoding(&mut self, index: usize) {
        let Some(encoding) = encoding::ALL.get(index).copied() else { return };
        let Some(ed) = self.editor_mut() else { return };
        if let Err(err) = ed.set_encoding(encoding) {
            let path = ed.path().display().to_string();
            self.message(t!("Kódování", "Encoding"), vec![path, ops::describe(&err)]);
        }
    }

    /// Draws the editor at `index` over the whole screen; returns the text
    /// cursor.
    pub(super) fn render_editor(
        &mut self,
        index: usize,
        area: Rect,
        buf: &mut Buffer,
        theme: &Theme,
    ) -> Option<(u16, u16)> {
        let body = Rect::new(area.x, area.y, area.width, area.height.saturating_sub(1));
        self.editor_area = Rect::new(body.x, body.y + 1, body.width, body.height.saturating_sub(1));
        let Layer::Editor(ed) = &mut self.layers[index] else { return None };
        let cursor = editor_ui::render(buf, body, ed, theme);
        let m = self.held;
        let labels: [&str; 10] = match (m.shift, m.ctrl, m.alt, nearmc_core::i18n::is_english()) {
            (true, false, false, false) => ["", "Ulož.j", "", "", "", "", "Další", "Kódov.", "", "UlKon."],
            (true, false, false, true) => ["", "SaveAs", "", "", "", "", "Next", "Encode", "", "SaveQt"],
            (false, true, false, false) => ["", "", "", "", "", "", "Nahr.", "", "", ""],
            (false, true, false, true) => ["", "", "", "", "", "", "Replac", "", "", ""],
            (false, false, true, false) => ["", "", "", "", "", "", "Předch", "Řádek", "", ""],
            (false, false, true, true) => ["", "", "", "", "", "", "Prev", "Goto", "", ""],
            (_, _, _, false) => ["Pomoc", "Uložit", "", "", "", "Zobraz", "Hledat", "Kódov.", "", "Konec"],
            (_, _, _, true) => ["Help", "Save", "", "", "", "View", "Search", "Encode", "", "Quit"],
        };
        self.key_bar_y = area.y + area.height - 1;
        self.key_bar = dialog::key_bar(buf, Rect::new(area.x, self.key_bar_y, area.width, 1), &labels, theme);
        cursor
    }
}

/// `text` shortened for a question.
fn short(text: &str) -> String {
    let line = text.lines().next().unwrap_or("");
    let mut out: String = line.chars().take(40).collect();
    if line.chars().count() > 40 || text.contains('\n') {
        out.push('…');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::{app_in, focus, press, type_text};

    fn editor_text(app: &mut App) -> String {
        app.editor_mut().map_or_default(|ed| ed.text())
    }

    #[test]
    fn edit_save_and_close() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("dopis.txt"), "Ahoj\r\n").unwrap();
        let mut app = app_in(dir.path());
        focus(&mut app, "dopis.txt");
        press(&mut app, KeyCode::F(4), Mods::NONE);
        assert_eq!(editor_text(&mut app), "Ahoj\n");
        press(&mut app, KeyCode::End, Mods::NONE);
        type_text(&mut app, " světe");
        // Esc asks; Continue editing keeps the editor.
        press(&mut app, KeyCode::Esc, Mods::NONE);
        assert!(matches!(app.layers.last(), Some(Layer::Confirm(_, ConfirmPurpose::EditorClose))));
        press(&mut app, KeyCode::Esc, Mods::NONE);
        assert!(matches!(app.layers.last(), Some(Layer::Editor(_))));
        press(&mut app, KeyCode::F(2), Mods::NONE);
        assert_eq!(std::fs::read(dir.path().join("dopis.txt")).unwrap(), "Ahoj světe\r\n".as_bytes());
        press(&mut app, KeyCode::F(10), Mods::NONE);
        assert!(app.layers.is_empty());
    }

    #[test]
    fn closing_without_saving() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.txt"), "x").unwrap();
        let mut app = app_in(dir.path());
        focus(&mut app, "a.txt");
        press(&mut app, KeyCode::F(4), Mods::NONE);
        type_text(&mut app, "y");
        press(&mut app, KeyCode::F(10), Mods::NONE);
        // The second button: don't save.
        press(&mut app, KeyCode::Right, Mods::NONE);
        press(&mut app, KeyCode::Enter, Mods::NONE);
        assert!(app.layers.is_empty());
        assert_eq!(std::fs::read(dir.path().join("a.txt")).unwrap(), b"x");
    }

    #[test]
    fn a_change_on_disk_is_asked_about() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("b.txt");
        std::fs::write(&path, "x").unwrap();
        let mut app = app_in(dir.path());
        app.open_editor(&path);
        type_text(&mut app, "y");
        std::fs::write(&path, "changed elsewhere, later").unwrap();
        let later = std::time::SystemTime::now() + std::time::Duration::from_secs(5);
        std::fs::File::options().write(true).open(&path).unwrap().set_modified(later).unwrap();
        press(&mut app, KeyCode::F(2), Mods::NONE);
        assert!(matches!(app.layers.last(), Some(Layer::Confirm(_, ConfirmPurpose::EditorSave(..)))));
        press(&mut app, KeyCode::Esc, Mods::NONE);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "changed elsewhere, later");
        press(&mut app, KeyCode::F(2), Mods::NONE);
        press(&mut app, KeyCode::Enter, Mods::NONE);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "yx");
    }

    #[test]
    fn copy_and_paste_a_column() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("c.txt");
        std::fs::write(&path, "ab\ncd\n").unwrap();
        let mut app = app_in(dir.path());
        app.open_editor(&path);
        let alt_shift = Mods { alt: true, shift: true, ctrl: false };
        press(&mut app, KeyCode::Right, alt_shift);
        press(&mut app, KeyCode::Down, alt_shift);
        let request = app.handle_key(Key::new(KeyCode::Char('c'), Mods::CTRL)).request;
        assert_eq!(request, Some(Request::Copy("a\nc".into())));
        press(&mut app, KeyCode::End, Mods::CTRL);
        let request = app.handle_key(Key::new(KeyCode::Char('v'), Mods::CTRL)).request;
        assert_eq!(request, Some(Request::Paste));
        app.paste("a\nc");
        assert_eq!(editor_text(&mut app), "ab\ncd\na\nc");
        // Other text is pasted as it is.
        app.paste("x\ny");
        assert_eq!(editor_text(&mut app), "ab\ncd\nx\nya\nc");
    }

    #[test]
    fn search_and_replace_all() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("d.txt");
        std::fs::write(&path, "pes kočka pes").unwrap();
        let mut app = app_in(dir.path());
        app.open_editor(&path);
        press(&mut app, KeyCode::F(7), Mods::CTRL);
        type_text(&mut app, "pes");
        press(&mut app, KeyCode::Tab, Mods::NONE);
        type_text(&mut app, "kůň");
        press(&mut app, KeyCode::Enter, Mods::NONE);
        assert!(matches!(app.layers.last(), Some(Layer::Confirm(_, ConfirmPurpose::EditorReplace { .. }))));
        // The second button: all.
        press(&mut app, KeyCode::Right, Mods::NONE);
        press(&mut app, KeyCode::Enter, Mods::NONE);
        assert_eq!(editor_text(&mut app), "kůň kočka kůň");
        assert!(matches!(app.layers.last(), Some(Layer::Confirm(_, ConfirmPurpose::Info))), "how many");
    }

    #[test]
    fn f6_switches_between_viewer_and_editor() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("e.txt"), "text").unwrap();
        let mut app = app_in(dir.path());
        focus(&mut app, "e.txt");
        press(&mut app, KeyCode::F(3), Mods::NONE);
        press(&mut app, KeyCode::F(6), Mods::NONE);
        assert!(matches!(app.layers.last(), Some(Layer::Editor(_))));
        press(&mut app, KeyCode::F(6), Mods::NONE);
        assert!(matches!(app.layers.last(), Some(Layer::Viewer(_))));
    }

    #[test]
    fn goto_line_and_column() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("f.txt");
        std::fs::write(&path, "a\nbcd\ne").unwrap();
        let mut app = app_in(dir.path());
        app.open_editor(&path);
        press(&mut app, KeyCode::F(8), Mods::ALT);
        type_text(&mut app, "2:3");
        press(&mut app, KeyCode::Enter, Mods::NONE);
        assert_eq!(app.editor_mut().map(|ed| ed.cursor()), Some((1, 2)));
    }

    #[test]
    fn the_screen_shows_the_text_and_cursor() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("g.txt");
        std::fs::write(&path, "první\ndruhý").unwrap();
        let mut app = app_in(dir.path());
        app.open_editor(&path);
        press(&mut app, KeyCode::Down, Mods::NONE);
        let area = Rect::new(0, 0, 60, 12);
        let mut buf = Buffer::empty(area);
        let cursor = app.render(area, &mut buf);
        let row = |y: u16| (0..area.width).map(|x| buf[(x, y)].symbol().to_string()).collect::<String>();
        assert!(row(0).contains("g.txt"), "{}", row(0));
        assert!(row(1).starts_with("první"));
        assert!(row(2).starts_with("druhý"));
        assert_eq!(cursor, Some((0, 2)));
    }
}
