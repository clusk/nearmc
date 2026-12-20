//! F9 → "Upravit barvy": the colors of the current palette, one by one.
//! Changes go to `[colors.<palette>]` in the configuration, are visible at
//! once and are saved at once.

use nearmc_core::{t, tf};
use nearmc_ui::dialog::{InputDialog, Menu, MenuItem};
use nearmc_ui::theme::{Palette, hex, parse_hex};

use super::{App, InputPurpose, Layer, MenuPurpose};

impl App {
    /// Applies the user's colors for the current palette; returns the ones
    /// it did not understand.
    pub(super) fn apply_colors(&mut self) -> Vec<String> {
        let changes = self.config.colors.get(self.theme.palette.key()).cloned().unwrap_or_default();
        self.theme.set_colors(&changes)
    }

    /// The list of colors; `selected` is the item to stand on.
    pub(super) fn colors_menu(&mut self, selected: usize) {
        let changed = self.config.colors.get(self.theme.palette.key());
        let count = changed.map_or(0, std::collections::BTreeMap::len);
        let mut items = vec![MenuItem::new(
            t!("Vrátit výchozí barvy", "Restore default colors"),
            tf!("změn: {}", "changes: {}", count),
        )];
        for role in Palette::ROLES {
            let color = self.theme.colors.get(role).unwrap_or_default();
            let mark = if changed.is_some_and(|c| c.contains_key(*role)) { "*" } else { " " };
            let label = Palette::role_label(role).unwrap_or(role);
            items.push(MenuItem::new(label, format!("{}{mark}", hex(color))).with_swatch(color));
        }
        let title = tf!("Barvy: {}", "Colors: {}", self.theme.palette.label());
        self.layers.push(Layer::Menu(Menu::new(&title, items).with_selected(selected), MenuPurpose::Colors));
    }

    pub(super) fn on_colors_menu(&mut self, index: usize) {
        if index == 0 {
            self.config.colors.remove(self.theme.palette.key());
            self.apply_colors();
            self.persist();
            self.colors_menu(0);
            return;
        }
        let Some(role) = Palette::ROLES.get(index - 1) else { return };
        let current = self.theme.colors.get(role).map_or_default(hex);
        let label = Palette::role_label(role).unwrap_or(role);
        let dialog = InputDialog::new(
            label,
            t!("Barva #rrggbb (prázdné = výchozí barva palety):", "Color #rrggbb (empty = the palette's default):"),
            &current,
        );
        self.layers.push(Layer::Input(dialog, InputPurpose::Color(index - 1)));
    }

    pub(super) fn on_color_input(&mut self, role_index: usize, text: &str) {
        let Some(role) = Palette::ROLES.get(role_index) else { return };
        let key = self.theme.palette.key().to_string();
        if text.trim().is_empty() {
            if let Some(changes) = self.config.colors.get_mut(&key) {
                changes.remove(*role);
                if changes.is_empty() {
                    self.config.colors.remove(&key);
                }
            }
        } else if let Some(color) = parse_hex(text) {
            self.config.colors.entry(key).or_default().insert((*role).to_string(), hex(color));
        } else {
            self.message(
                t!("Barva", "Color"),
                vec![tf!("„{}“ není barva ve tvaru #rrggbb.", "“{}” is not a color like #rrggbb.", text.trim())],
            );
            return;
        }
        self.apply_colors();
        self.persist();
        // Back to the list, on the same color: the change is seen behind it.
        self.colors_menu(role_index + 1);
    }
}
