//! One directory entry as the panels see it.

use std::ffi::{OsStr, OsString};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::SystemTime;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntryKind {
    /// The synthetic `..` entry.
    Parent,
    Dir,
    File,
    Symlink {
        /// The link resolves to a directory.
        to_dir: bool,
        /// The link target does not exist.
        broken: bool,
    },
    Fifo,
    Socket,
    Device,
    Other,
}

#[derive(Clone, Debug)]
pub struct Entry {
    /// Raw file name: on Linux it need not be valid UTF-8.
    pub name: OsString,
    /// Lossy, printable form of `name` for drawing.
    pub display: String,
    pub kind: EntryKind,
    pub size: u64,
    pub modified: Option<SystemTime>,
    pub created: Option<SystemTime>,
    pub accessed: Option<SystemTime>,
    /// Unix mode bits (permissions and type); 0 where unknown.
    pub mode: u32,
    pub uid: u32,
    pub gid: u32,
    /// Owner and group names (shared: many entries have the same).
    pub owner: Option<Arc<str>>,
    pub group: Option<Arc<str>>,
    pub nlink: u64,
    pub link_target: Option<PathBuf>,
    /// Size of everything in a directory, once measured (F3).
    pub dir_size: Option<u64>,
}

impl Entry {
    /// A plain entry with the given name and kind and no metadata.
    #[must_use]
    pub fn new(name: impl Into<OsString>, kind: EntryKind) -> Self {
        let name = name.into();
        let display = display_name(&name);
        Self {
            name,
            display,
            kind,
            size: 0,
            modified: None,
            created: None,
            accessed: None,
            mode: 0,
            uid: 0,
            gid: 0,
            owner: None,
            group: None,
            nlink: 1,
            link_target: None,
            dir_size: None,
        }
    }

    /// The synthetic `..` entry.
    #[must_use]
    pub fn parent() -> Self {
        Self::new("..", EntryKind::Parent)
    }

    #[must_use]
    pub const fn is_parent(&self) -> bool {
        matches!(self.kind, EntryKind::Parent)
    }

    /// Directories and links to directories: Enter goes inside.
    #[must_use]
    pub const fn is_dir_like(&self) -> bool {
        matches!(self.kind, EntryKind::Parent | EntryKind::Dir | EntryKind::Symlink { to_dir: true, .. })
    }

    /// Dot files (Unix convention).
    #[must_use]
    pub fn is_hidden(&self) -> bool {
        !self.is_parent() && self.display.starts_with('.')
    }

    /// A regular file (or link to one) with any execute bit set.
    #[must_use]
    pub const fn is_executable(&self) -> bool {
        matches!(self.kind, EntryKind::File | EntryKind::Symlink { to_dir: false, broken: false })
            && self.mode & 0o111 != 0
    }

    /// Lower-case extension of a file (`None` for directories, dot files
    /// without another dot and names without a dot).
    #[must_use]
    pub fn extension(&self) -> Option<String> {
        if self.is_dir_like() {
            return None;
        }
        let name = self.display.strip_prefix('.').unwrap_or(&self.display);
        name.rsplit_once('.').map(|(_, ext)| ext.to_lowercase()).filter(|ext| !ext.is_empty())
    }
}

/// Printable form of a file name: lossy UTF-8 with control characters
/// replaced, so a hostile name cannot inject terminal escapes.
#[must_use]
pub fn display_name(name: &OsStr) -> String {
    name.to_string_lossy().chars().map(|c| if c.is_control() { '?' } else { c }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extensions() {
        assert_eq!(Entry::new("a.tar.GZ", EntryKind::File).extension().as_deref(), Some("gz"));
        assert_eq!(Entry::new(".bashrc", EntryKind::File).extension(), None);
        assert_eq!(Entry::new(".config.toml", EntryKind::File).extension().as_deref(), Some("toml"));
        assert_eq!(Entry::new("Makefile", EntryKind::File).extension(), None);
        assert_eq!(Entry::new("src.d", EntryKind::Dir).extension(), None);
    }

    #[test]
    fn control_characters_are_not_displayed() {
        assert_eq!(display_name(OsStr::new("a\x1b[31mb\n")), "a?[31mb?");
    }

    #[test]
    fn hidden_and_executable() {
        assert!(Entry::new(".git", EntryKind::Dir).is_hidden());
        assert!(!Entry::parent().is_hidden());
        let mut script = Entry::new("run.sh", EntryKind::File);
        assert!(!script.is_executable());
        script.mode = 0o100_755;
        assert!(script.is_executable());
    }
}
