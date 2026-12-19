//! Persistent settings (`~/.config/nearmc/config.toml`).

use std::path::{Path, PathBuf};

use nearmc_core::{SortMode, ViewMode};
use nearmc_ui::{LineStyle, PaletteKind};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PanelConfig {
    pub view: ViewMode,
    pub sort: SortMode,
    pub show_hidden: bool,
}

impl Default for PanelConfig {
    fn default() -> Self {
        Self { view: ViewMode::Full, sort: SortMode::default(), show_hidden: true }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub style: LineStyle,
    pub palette: PaletteKind,
    pub left: PanelConfig,
    pub right: PanelConfig,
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
        std::fs::read_to_string(path).ok().and_then(|text| toml::from_str(&text).ok()).unwrap_or_default()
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
        config.right.view = ViewMode::Medium;
        config.save(&path).unwrap();
        assert_eq!(Config::load(&path), config);
        std::fs::write(&path, "style = \"bogus\"").unwrap();
        assert_eq!(Config::load(&path), Config::default());
        std::fs::write(&path, "palette = \"light\"").unwrap();
        assert_eq!(Config::load(&path).palette, PaletteKind::Light);
    }
}
