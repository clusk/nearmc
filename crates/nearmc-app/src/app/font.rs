//! F9 → Písmo, Velikost písma: the window's font. Only offered by a
//! frontend that draws its own text (it lists the families it can use).

use nearmc_core::{t, tf};
use nearmc_ui::dialog::{InputDialog, Menu, MenuItem};

use super::{App, InputPurpose, Layer, MenuPurpose};
use crate::config::FontSettings;

impl App {
    /// The `[font]` settings.
    #[must_use]
    pub fn font(&self) -> &FontSettings {
        &self.config.font
    }

    /// The monospace families a frontend can draw with; with any, F9 offers
    /// the font settings.
    pub fn set_font_families(&mut self, families: Vec<String>) {
        self.font_families = families;
    }

    /// Ctrl+= and Ctrl+- in the window: a point bigger or smaller, kept.
    pub fn zoom_font(&mut self, steps: f32) {
        let font = &mut self.config.font;
        let size = (font.size + steps).round().clamp(FontSettings::MIN_SIZE, FontSettings::MAX_SIZE);
        if (size - font.size).abs() > f32::EPSILON {
            font.size = size;
            self.persist();
        }
    }

    pub(super) fn font_offered(&self) -> bool {
        !self.font_families.is_empty()
    }

    pub(super) fn font_label(&self) -> String {
        let family = &self.config.font.family;
        if family.trim().is_empty() { t!("automaticky", "automatic").to_string() } else { family.clone() }
    }

    pub(super) fn font_size_label(&self) -> String {
        tf!("{} (Ctrl+= / Ctrl+-)", "{} (Ctrl+= / Ctrl+-)", format_size(self.config.font.size))
    }

    pub(super) fn font_menu(&mut self) {
        let mut items = vec![MenuItem::new(
            t!("Automaticky", "Automatic"),
            t!("Cascadia Mono, Consolas…", "Cascadia Mono, Consolas…"),
        )];
        let mut values = vec![String::new()];
        for family in &self.font_families {
            items.push(MenuItem::new(family, String::new()));
            values.push(family.clone());
        }
        let current = self.config.font.family.trim();
        let selected = values.iter().position(|v| v.eq_ignore_ascii_case(current)).unwrap_or(0);
        let menu = Menu::new(t!("Písmo", "Font"), items).with_selected(selected);
        self.layers.push(Layer::Menu(menu, MenuPurpose::Fonts(values)));
    }

    pub(super) fn on_font_menu(&mut self, family: Option<&String>) {
        if let Some(family) = family {
            self.config.font.family.clone_from(family);
            self.persist();
        }
    }

    pub(super) fn font_size_dialog(&mut self) {
        let dialog = InputDialog::new(
            t!("Velikost písma", "Font size"),
            &tf!(
                "Body ({}–{}), případně i výška řádku (14 1,25):",
                "Points ({}–{}), optionally the line height (14 1.25):",
                FontSettings::MIN_SIZE,
                FontSettings::MAX_SIZE
            ),
            &format!("{} {}", format_size(self.config.font.size), format_size(self.config.font.line_height)),
        );
        self.layers.push(Layer::Input(dialog, InputPurpose::FontSize));
    }

    pub(super) fn on_font_size_input(&mut self, text: &str) {
        let number = |s: &str| s.replace(',', ".").parse::<f32>().ok().filter(|v| v.is_finite());
        let mut parts = text.split_whitespace();
        let size = parts.next().and_then(number);
        let line = parts.next().map(number);
        match (size, line) {
            (Some(size), None | Some(Some(_)))
                if (FontSettings::MIN_SIZE..=FontSettings::MAX_SIZE).contains(&size)
                    && line.flatten().is_none_or(|l| (1.0..=3.0).contains(&l)) =>
            {
                self.config.font.size = size;
                if let Some(Some(line)) = line {
                    self.config.font.line_height = line;
                }
                self.persist();
            }
            _ => self.message(
                t!("Velikost písma", "Font size"),
                vec![tf!(
                    "„{}“ není velikost od {} do {} (a výška řádku od 1 do 3).",
                    "“{}” is not a size from {} to {} (and a line height from 1 to 3).",
                    text.trim(),
                    FontSettings::MIN_SIZE,
                    FontSettings::MAX_SIZE
                )],
            ),
        }
    }
}

/// `14`, `13.5`; a decimal comma in Czech.
fn format_size(value: f32) -> String {
    let text = format!("{}", (value * 100.0).round() / 100.0);
    if nearmc_core::i18n::is_english() { text } else { text.replace('.', ",") }
}
