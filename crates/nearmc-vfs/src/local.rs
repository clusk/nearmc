//! The local file system.

use std::fs::{self, Metadata};
use std::io;
use std::path::Path;

use nearmc_core::entry::display_name;
use nearmc_core::{Entry, EntryKind};

use crate::{Capabilities, Vfs};

#[derive(Clone, Copy, Debug, Default)]
pub struct LocalFs;

impl Vfs for LocalFs {
    fn read_dir(&self, path: &Path) -> io::Result<Vec<Entry>> {
        let mut entries = Vec::new();
        for item in fs::read_dir(path)? {
            let Ok(item) = item else { continue };
            let name = item.file_name();
            let full = item.path();
            // An entry that vanished meanwhile, or that we may not stat, is
            // still shown (FAR shows it too), just without metadata.
            let entry = match fs::symlink_metadata(&full) {
                Ok(meta) => entry_from(name, &full, &meta),
                Err(_) => Entry::new(name, EntryKind::Other),
            };
            entries.push(entry);
        }
        Ok(entries)
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities { permissions: cfg!(unix), symlinks: cfg!(unix), trash: true, execute: true }
    }
}

fn entry_from(name: std::ffi::OsString, full: &Path, meta: &Metadata) -> Entry {
    let file_type = meta.file_type();
    let mut size = meta.len();
    let mut link_target = None;
    let kind = if file_type.is_symlink() {
        link_target = fs::read_link(full).ok();
        match fs::metadata(full) {
            Ok(target) => {
                if target.is_file() {
                    size = target.len();
                }
                EntryKind::Symlink { to_dir: target.is_dir(), broken: false }
            }
            Err(_) => EntryKind::Symlink { to_dir: false, broken: true },
        }
    } else if file_type.is_dir() {
        EntryKind::Dir
    } else if file_type.is_file() {
        EntryKind::File
    } else {
        special_kind(file_type)
    };
    if kind == EntryKind::Dir {
        size = 0;
    }
    let display = display_name(&name);
    let mut entry = Entry {
        name,
        display,
        kind,
        size,
        modified: meta.modified().ok(),
        mode: 0,
        uid: 0,
        gid: 0,
        nlink: 1,
        link_target,
    };
    fill_unix(&mut entry, meta);
    entry
}

#[cfg(unix)]
fn special_kind(file_type: fs::FileType) -> EntryKind {
    use std::os::unix::fs::FileTypeExt;
    if file_type.is_fifo() {
        EntryKind::Fifo
    } else if file_type.is_socket() {
        EntryKind::Socket
    } else if file_type.is_block_device() || file_type.is_char_device() {
        EntryKind::Device
    } else {
        EntryKind::Other
    }
}

#[cfg(not(unix))]
fn special_kind(_: fs::FileType) -> EntryKind {
    EntryKind::Other
}

#[cfg(unix)]
fn fill_unix(entry: &mut Entry, meta: &Metadata) {
    use std::os::unix::fs::MetadataExt;
    entry.mode = meta.mode();
    entry.uid = meta.uid();
    entry.gid = meta.gid();
    entry.nlink = meta.nlink();
    // A symlink's own mode is always 0777; show the target's execute bits.
    if let EntryKind::Symlink { broken: false, .. } = entry.kind {
        entry.mode = (entry.mode & !0o7777) | 0o777;
    }
}

#[cfg(not(unix))]
fn fill_unix(_: &mut Entry, _: &Metadata) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_kinds_and_sizes() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("file.txt"), b"hello").unwrap();
        fs::create_dir(dir.path().join("sub")).unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("sub", dir.path().join("link")).unwrap();
            std::os::unix::fs::symlink("missing", dir.path().join("broken")).unwrap();
        }
        let mut entries = LocalFs.read_dir(dir.path()).unwrap();
        entries.sort_by(|a, b| a.name.cmp(&b.name));
        let find = |n: &str| entries.iter().find(|e| e.display == n).unwrap();
        assert_eq!(find("file.txt").kind, EntryKind::File);
        assert_eq!(find("file.txt").size, 5);
        assert_eq!(find("sub").kind, EntryKind::Dir);
        #[cfg(unix)]
        {
            assert_eq!(find("link").kind, EntryKind::Symlink { to_dir: true, broken: false });
            assert_eq!(find("broken").kind, EntryKind::Symlink { to_dir: false, broken: true });
        }
    }

    #[test]
    fn missing_directory_is_an_error() {
        assert!(LocalFs.read_dir(Path::new("/definitely/not/here")).is_err());
    }
}
