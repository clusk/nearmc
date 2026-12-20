//! What nearmc remembers between runs besides the settings: where the
//! panels were and the histories. Kept in `state.toml` next to
//! `config.toml`, so the settings file stays hand-edited and calm.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// How many commands are kept; other histories keep fewer.
const COMMANDS: usize = 500;
const OTHERS: usize = 50;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    /// The panels' directories when nearmc ended.
    pub left: Option<PathBuf>,
    pub right: Option<PathBuf>,
    /// The active panel (0 left, 1 right).
    pub active: usize,
    /// The command line history, oldest first.
    pub commands: Vec<String>,
    /// Directories each panel visited, oldest first.
    pub left_dirs: Vec<PathBuf>,
    pub right_dirs: Vec<PathBuf>,
    /// Typed into dialogs: copy targets, searched texts, file masks, search
    /// roots, archive names.
    pub targets: Vec<String>,
    pub searches: Vec<String>,
    /// Replacements typed in the editor.
    pub replaces: Vec<String>,
    pub masks: Vec<String>,
    pub roots: Vec<String>,
    pub archives: Vec<String>,
    /// "Do not ask again" to installing the downloaded window program
    /// (Windows).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub no_install_offer: bool,
}

impl State {
    /// `state.toml` beside the configuration file.
    #[must_use]
    pub fn path_beside(config: &Path) -> PathBuf {
        config.with_file_name("state.toml")
    }

    /// Reads the file; missing or broken gives an empty state.
    #[must_use]
    pub fn load(path: &Path) -> Self {
        std::fs::read_to_string(path).ok().and_then(|text| toml::from_str(&text).ok()).unwrap_or_default()
    }

    /// Writes the file (through a temporary one, so a crash never leaves
    /// half of it), histories cut to their limits.
    ///
    /// # Errors
    /// When the file cannot be written.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let mut state = self.clone();
        tail(&mut state.commands, COMMANDS);
        for list in [
            &mut state.targets,
            &mut state.searches,
            &mut state.replaces,
            &mut state.masks,
            &mut state.roots,
            &mut state.archives,
        ] {
            tail(list, OTHERS);
        }
        tail(&mut state.left_dirs, OTHERS);
        tail(&mut state.right_dirs, OTHERS);
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let text = toml::to_string_pretty(&state).map_err(std::io::Error::other)?;
        let tmp = path.with_extension("toml.tmp");
        std::fs::write(&tmp, text)?;
        std::fs::rename(&tmp, path)
    }

    /// The directory to show in a panel at start: the remembered one, when it
    /// is still a local directory.
    #[must_use]
    pub fn restorable(path: Option<&PathBuf>) -> Option<PathBuf> {
        path.filter(|p| p.is_dir()).cloned()
    }
}

/// Keeps the newest `max` items.
fn tail<T>(list: &mut Vec<T>, max: usize) {
    if list.len() > max {
        list.drain(..list.len() - max);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_limits_and_fallbacks() {
        let dir = tempfile::tempdir().unwrap();
        let path = State::path_beside(&dir.path().join("sub/config.toml"));
        assert_eq!(path, dir.path().join("sub/state.toml"));
        assert_eq!(State::load(&path), State::default());
        let state = State {
            left: Some(dir.path().to_path_buf()),
            commands: (0..600).map(|i| format!("echo {i}")).collect(),
            masks: vec!["*.rs".into()],
            ..State::default()
        };
        state.save(&path).unwrap();
        let loaded = State::load(&path);
        assert_eq!(loaded.commands.len(), 500);
        assert_eq!(loaded.commands.last().map(String::as_str), Some("echo 599"));
        assert_eq!((loaded.left, loaded.masks), (state.left, state.masks));
        std::fs::write(&path, "nesmysl = [").unwrap();
        assert_eq!(State::load(&path), State::default());
        assert_eq!(State::restorable(Some(&dir.path().join("není"))), None);
        assert_eq!(State::restorable(Some(&dir.path().to_path_buf())), Some(dir.path().to_path_buf()));
    }
}
