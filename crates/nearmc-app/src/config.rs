//! Persistent settings (`~/.config/nearmc/config.toml`).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use nearmc_core::view::DEFAULT_VIEW;
use nearmc_core::{LanguageSetting, SortMode, ViewSpec};
use nearmc_ui::{Highlight, IconSet, LineStyle, PaletteKind};
use serde::{Deserialize, Deserializer, Serialize};

use crate::keymap::Profile;

/// View modes: Ctrl+1 … Ctrl+9, Ctrl+0.
pub const VIEW_COUNT: usize = 10;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PanelConfig {
    /// View mode: 0 = Ctrl+1 … 9 = Ctrl+0.
    #[serde(deserialize_with = "view_index")]
    pub view: usize,
    pub sort: SortMode,
    pub show_hidden: bool,
    /// Panel filter (mask list, `|` starts exclusions).
    pub filter: String,
}

impl Default for PanelConfig {
    fn default() -> Self {
        Self { view: DEFAULT_VIEW, sort: SortMode::default(), show_hidden: true, filter: String::new() }
    }
}

/// A view index, or a name as the first prototype wrote it.
fn view_index<'de, D: Deserializer<'de>>(deserializer: D) -> Result<usize, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Raw {
        Index(usize),
        Name(String),
    }
    Ok(match Raw::deserialize(deserializer)? {
        Raw::Index(index) => index.min(VIEW_COUNT - 1),
        Raw::Name(name) => match name.as_str() {
            "brief" => 0,
            "medium" => 1,
            _ => DEFAULT_VIEW,
        },
    })
}

/// What to do with files matching `masks`. Each command runs in the shell
/// with macros: `%f` file name, `%p` full path, `%d` directory, `%n` name
/// without extension, `%s` the selected files (else the current one), `%%`
/// a percent sign; names come quoted.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Association {
    pub masks: String,
    /// Enter.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open: Option<String>,
    /// F3.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub view: Option<String>,
    /// F4.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edit: Option<String>,
}

/// `[font]`: the window's font (the terminal has its own).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FontSettings {
    /// A monospace family; empty for the first installed of Cascadia Mono,
    /// Consolas, Menlo, DejaVu Sans Mono…
    #[serde(skip_serializing_if = "String::is_empty")]
    pub family: String,
    /// Points (logical pixels), times the display's scale.
    pub size: f32,
    /// Line height as a multiple of the size.
    pub line_height: f32,
}

impl FontSettings {
    pub const DEFAULT_SIZE: f32 = 14.0;
    pub const MIN_SIZE: f32 = 6.0;
    pub const MAX_SIZE: f32 = 72.0;
}

impl Default for FontSettings {
    fn default() -> Self {
        Self { family: String::new(), size: Self::DEFAULT_SIZE, line_height: 1.25 }
    }
}

/// `[editor]`: the internal editor (F4).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct EditorSettings {
    /// Cells between tab stops.
    pub tab_size: usize,
    /// Tab inserts spaces.
    pub expand_tabs: bool,
    /// A new line starts with the indentation of the one above.
    pub auto_indent: bool,
}

impl Default for EditorSettings {
    fn default() -> Self {
        Self { tab_size: 8, expand_tabs: false, auto_indent: true }
    }
}

/// `[plugins]`: the plugins compiled in.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PluginSettings {
    /// Ids of the plugins that are turned off (`["git"]`).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub disabled: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// `auto` (from `LANG`), `cs` or `en`.
    pub language: LanguageSetting,
    /// Keys in the panels: `far` or `mc`, changed by `[keys]`.
    pub keymap: Profile,
    /// The shell for commands and the user screen (Ctrl+O): a program name
    /// (`zsh`, `pwsh`, `cmd`) or a path; empty for the system's (`$SHELL`,
    /// on Windows PowerShell).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub shell: String,
    /// The window slides lists by a few rows instead of jumping.
    pub smooth_scroll: bool,
    pub font: FontSettings,
    pub editor: EditorSettings,
    pub plugins: PluginSettings,
    pub style: LineStyle,
    pub palette: PaletteKind,
    /// Icons in front of names: `off`, `simple` (any font) or `nerd`
    /// (needs a Nerd Font in the terminal).
    pub icons: IconSet,
    /// Directory shortcuts: Alt+F1/F2, hot keys 1–9.
    pub favorites: Vec<PathBuf>,
    pub left: PanelConfig,
    pub right: PanelConfig,
    /// The ten view modes (Ctrl+1 … Ctrl+0); columns as in FAR.
    pub views: Vec<ViewSpec>,
    /// File colors by mask; the first matching rule wins.
    pub highlight: Vec<Highlight>,
    /// Commands for Enter, F3 and F4 by mask; the first rule that matches
    /// and has the command wins.
    pub associations: Vec<Association>,
    /// Changes to the keymap: `"Ctrl+T" = "tree"`, `"Ctrl+X d" = "compare"`,
    /// `"F8" = ""` (nothing). Action names in [`crate::keymap::Action`].
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub keys: BTreeMap<String, String>,
    /// Changed colors by palette: `[colors.dark]` `dir = "#ffcc00"`.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub colors: BTreeMap<String, BTreeMap<String, String>>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            language: LanguageSetting::default(),
            keymap: Profile::default(),
            shell: String::new(),
            smooth_scroll: true,
            font: FontSettings::default(),
            editor: EditorSettings::default(),
            plugins: PluginSettings::default(),
            style: LineStyle::default(),
            palette: PaletteKind::default(),
            icons: IconSet::Off,
            favorites: Vec::new(),
            left: PanelConfig::default(),
            right: PanelConfig::default(),
            views: ViewSpec::defaults(),
            highlight: Highlight::defaults(),
            associations: Vec::new(),
            keys: BTreeMap::new(),
            colors: BTreeMap::new(),
        }
    }
}

impl Config {
    /// `$XDG_CONFIG_HOME/nearmc/config.toml`, else `~/.config/nearmc/config.toml`.
    #[must_use]
    pub fn default_path() -> Option<PathBuf> {
        let base = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))?;
        Some(base.join("nearmc").join("config.toml"))
    }

    /// Reads the file; anything missing or broken falls back to defaults.
    #[must_use]
    pub fn load(path: &Path) -> Self {
        let mut config: Self =
            std::fs::read_to_string(path).ok().and_then(|text| toml::from_str(&text).ok()).unwrap_or_default();
        config.normalize();
        config
    }

    /// Exactly [`VIEW_COUNT`] views (missing ones from the defaults).
    fn normalize(&mut self) {
        let defaults = ViewSpec::defaults();
        self.views.truncate(VIEW_COUNT);
        let have = self.views.len();
        self.views.extend(defaults.into_iter().skip(have));
        self.editor.tab_size = self.editor.tab_size.clamp(1, 16);
    }

    /// # Errors
    /// When the file cannot be written.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let text = toml::to_string_pretty(self).map_err(std::io::Error::other)?;
        std::fs::write(path, text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_fallbacks() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sub/config.toml");
        let mut config = Config { style: LineStyle::FarClassic, palette: PaletteKind::FarBlue, ..Config::default() };
        config.right.view = 4;
        config.right.filter = "*.rs|build.rs".into();
        config.favorites.push(PathBuf::from("/mnt/c/Users"));
        config.save(&path).unwrap();
        assert_eq!(Config::load(&path), config);
        std::fs::write(&path, "style = \"bogus\"").unwrap();
        assert_eq!(Config::load(&path), Config::default());
        std::fs::write(&path, "palette = \"light\"").unwrap();
        assert_eq!(Config::load(&path).palette, PaletteKind::Light);
    }

    #[test]
    fn associations() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(&path, "[[associations]]\nmasks = \"*.png\"\nopen = \"feh %f\"\n").unwrap();
        let config = Config::load(&path);
        assert_eq!(
            config.associations,
            [Association { masks: "*.png".into(), open: Some("feh %f".into()), view: None, edit: None }]
        );
        config.save(&path).unwrap();
        assert_eq!(Config::load(&path), config);
    }

    #[test]
    fn icon_settings_old_and_new() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        for (text, icons) in [
            ("icons = true", IconSet::Nerd),
            ("icons = false", IconSet::Off),
            ("icons = \"simple\"", IconSet::Simple),
            ("icons = \"nerd\"", IconSet::Nerd),
        ] {
            std::fs::write(&path, text).unwrap();
            assert_eq!(Config::load(&path).icons, icons, "{text}");
        }
        let config = Config { icons: IconSet::Simple, ..Config::default() };
        config.save(&path).unwrap();
        assert!(std::fs::read_to_string(&path).unwrap().contains("icons = \"simple\""));
    }

    #[test]
    fn reads_the_first_prototype_format_and_fills_missing_views() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(
            &path,
            "style = \"far_classic\"\n[left]\nview = \"medium\"\n[right]\nview = \"full\"\n\
             [[views]]\nname = \"Jen jména\"\ncolumns = \"N,N,N,N\"\n",
        )
        .unwrap();
        let config = Config::load(&path);
        assert_eq!(config.style, LineStyle::FarClassic);
        assert_eq!((config.left.view, config.right.view), (1, DEFAULT_VIEW));
        assert_eq!(config.views.len(), VIEW_COUNT);
        assert_eq!(config.views[0].stripes, 4);
        assert_eq!(config.views[2], ViewSpec::defaults()[2]);
    }
}
