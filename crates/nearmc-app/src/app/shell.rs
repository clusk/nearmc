//! F9 → Shell: which shell runs commands and the user screen.

use std::path::{Path, PathBuf};

use nearmc_core::{t, tf};
use nearmc_shell::ShellKind;
use nearmc_ui::dialog::{InputDialog, Menu, MenuItem};

use super::{App, InputPurpose, Layer, MenuPurpose};

impl App {
    /// The shell to run: the `shell` setting, else the system's.
    #[must_use]
    pub fn shell(&self) -> PathBuf {
        nearmc_shell::resolve(&self.config.shell)
    }

    /// The `shell` setting as written, to notice when it changes.
    #[must_use]
    pub fn shell_setting(&self) -> &str {
        &self.config.shell
    }

    /// `smooth_scroll` from the settings (a frontend that can slide lists).
    #[must_use]
    pub fn smooth_scroll(&self) -> bool {
        self.config.smooth_scroll
    }

    /// For the F9 menu: "auto (pwsh)" or the chosen shell's name.
    pub(super) fn shell_label(&self) -> String {
        let name =
            |p: &Path| p.file_stem().map_or_else(|| p.display().to_string(), |n| n.to_string_lossy().into_owned());
        if self.config.shell.trim().is_empty() {
            tf!("automaticky ({})", "automatic ({})", name(&nearmc_shell::default_program()))
        } else {
            name(Path::new(self.config.shell.trim()))
        }
    }

    pub(super) fn shell_menu(&mut self) {
        let installed = nearmc_shell::installed();
        let default = nearmc_shell::default_program();
        let mut items = vec![MenuItem::new(t!("Automaticky", "Automatic"), default.display().to_string())];
        let mut values = vec![Some(String::new())];
        for path in installed {
            let name = path.file_stem().map_or_default(|n| n.to_string_lossy().into_owned());
            items.push(MenuItem::new(name, path.display().to_string()));
            values.push(Some(path.display().to_string()));
        }
        items.push(MenuItem::new(t!("Jiný…", "Other…"), String::new()));
        values.push(None);
        let current = self.config.shell.trim();
        let selected = values
            .iter()
            .position(|v| {
                v.as_deref().is_some_and(|v| {
                    v == current || (!current.is_empty() && nearmc_shell::resolve(current) == Path::new(v))
                })
            })
            .unwrap_or(values.len() - 1);
        let menu = Menu::new(t!("Shell", "Shell"), items).with_selected(selected);
        self.layers.push(Layer::Menu(menu, MenuPurpose::Shells(values)));
    }

    pub(super) fn on_shell_menu(&mut self, value: Option<&Option<String>>) {
        match value {
            Some(Some(value)) => {
                self.config.shell.clone_from(value);
                self.persist();
            }
            Some(None) => {
                let dialog = InputDialog::new(
                    t!("Shell", "Shell"),
                    t!(
                        "Program nebo cesta (bash, zsh, pwsh, powershell, cmd):",
                        "Program or path (bash, zsh, pwsh, powershell, cmd):"
                    ),
                    &self.config.shell,
                );
                self.layers.push(Layer::Input(dialog, InputPurpose::Shell));
            }
            None => {}
        }
    }

    pub(super) fn on_shell_input(&mut self, text: &str) {
        let text = text.trim();
        let program = nearmc_shell::resolve(text);
        if !text.is_empty() && (ShellKind::of(&program).is_none() || !program.is_file()) {
            self.message(
                t!("Shell", "Shell"),
                vec![
                    tf!("„{}“ nearmc nenašel nebo neumí sledovat.", "nearmc cannot find or follow “{}”.", text),
                    t!("Umí bash, zsh, PowerShell a cmd.", "It can follow bash, zsh, PowerShell and cmd.").to_string(),
                ],
            );
            return;
        }
        text.clone_into(&mut self.config.shell);
        self.persist();
    }
}
