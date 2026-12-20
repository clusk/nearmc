//! The local file system.

use std::collections::HashMap;
use std::fs::{self, Metadata};
use std::io;
use std::path::Path;
use std::sync::Arc;

use nearmc_core::{Entry, EntryKind};

use crate::{Capabilities, Vfs};

#[derive(Clone, Copy, Debug, Default)]
pub struct LocalFs;

impl Vfs for LocalFs {
    fn read_dir(&self, path: &Path) -> io::Result<Vec<Entry>> {
        let mut names = Names::default();
        let mut entries = Vec::new();
        let items = match fs::read_dir(path) {
            Ok(items) => items,
            // Not a directory on the disk: maybe one on a server or inside an
            // archive.
            Err(_) if crate::remote::is_remote(path) => return crate::remote::read_dir(path),
            Err(err) => {
                return match crate::archive::split(path) {
                    Some((archive, inner)) => crate::archive::read_dir(&archive, &inner),
                    None => Err(err),
                };
            }
        };
        for item in items {
            let Ok(item) = item else { continue };
            let name = item.file_name();
            let full = item.path();
            // An entry that vanished meanwhile, or that we may not stat, is
            // still shown (FAR shows it too), just without metadata.
            let entry = match fs::symlink_metadata(&full) {
                Ok(meta) => entry_from(name, &full, &meta, &mut names),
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

/// The entry for one path, named `name` (a temporary panel names its
/// entries by their path below its directory). `None` when it is gone.
#[must_use]
pub fn stat(full: &Path, name: std::ffi::OsString) -> Option<Entry> {
    let meta = fs::symlink_metadata(full).ok()?;
    Some(entry_from(name, full, &meta, &mut Names::default()))
}

/// Entries for many paths below `root`, named by their relative paths;
/// the ones that are gone are left out.
#[must_use]
pub fn stat_all<'a>(root: &Path, names: impl IntoIterator<Item = &'a std::ffi::OsStr>) -> Vec<Entry> {
    let mut lookup = Names::default();
    names
        .into_iter()
        .filter_map(|name| {
            let full = root.join(name);
            let meta = fs::symlink_metadata(&full).ok()?;
            Some(entry_from(name.to_os_string(), &full, &meta, &mut lookup))
        })
        .collect()
}

/// Owner and group names looked up once per listing (Unix only).
#[derive(Default)]
#[cfg_attr(not(unix), allow(dead_code, reason = "no owners outside Unix"))]
struct Names {
    users: HashMap<u32, Option<Arc<str>>>,
    groups: HashMap<u32, Option<Arc<str>>>,
}

impl Names {
    #[cfg(unix)]
    fn user(&mut self, uid: u32) -> Option<Arc<str>> {
        self.users
            .entry(uid)
            .or_insert_with(|| uzers::get_user_by_uid(uid).map(|u| Arc::from(u.name().to_string_lossy().as_ref())))
            .clone()
    }

    #[cfg(unix)]
    fn group(&mut self, gid: u32) -> Option<Arc<str>> {
        self.groups
            .entry(gid)
            .or_insert_with(|| uzers::get_group_by_gid(gid).map(|g| Arc::from(g.name().to_string_lossy().as_ref())))
            .clone()
    }
}

fn entry_from(name: std::ffi::OsString, full: &Path, meta: &Metadata, names: &mut Names) -> Entry {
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
    let mut entry = Entry::new(name, kind);
    entry.size = size;
    entry.modified = meta.modified().ok();
    entry.created = meta.created().ok();
    entry.accessed = meta.accessed().ok();
    entry.link_target = link_target;
    fill_unix(&mut entry, meta, names);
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
fn fill_unix(entry: &mut Entry, meta: &Metadata, names: &mut Names) {
    use std::os::unix::fs::MetadataExt;
    entry.mode = meta.mode();
    entry.uid = meta.uid();
    entry.gid = meta.gid();
    entry.owner = names.user(entry.uid);
    entry.group = names.group(entry.gid);
    entry.nlink = meta.nlink();
    // A symlink's own mode is always 0777; show the target's execute bits.
    if let EntryKind::Symlink { broken: false, .. } = entry.kind {
        entry.mode = (entry.mode & !0o7777) | 0o777;
    }
}

/// Elsewhere only "read-only" is known: shown like the usual Unix modes,
/// without write bits when read-only.
#[cfg(not(unix))]
fn fill_unix(entry: &mut Entry, meta: &Metadata, _: &mut Names) {
    let mode = if meta.is_dir() { 0o755 } else { 0o644 };
    entry.mode = if meta.permissions().readonly() { mode & !0o222 } else { mode };
}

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
            let current = uzers::get_current_username().unwrap();
            assert_eq!(find("file.txt").owner.as_deref(), Some(current.to_string_lossy().as_ref()));
        }
        #[cfg(unix)]
        {
            assert_eq!(find("link").kind, EntryKind::Symlink { to_dir: true, broken: false });
            assert_eq!(find("broken").kind, EntryKind::Symlink { to_dir: false, broken: true });
        }
    }

    #[test]
    fn entries_of_single_paths() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("sub")).unwrap();
        fs::write(dir.path().join("sub/a.txt"), b"abc").unwrap();
        let entry = stat(&dir.path().join("sub/a.txt"), "sub/a.txt".into()).unwrap();
        assert_eq!((entry.display.as_str(), entry.size, entry.kind), ("sub/a.txt", 3, EntryKind::File));
        assert!(stat(&dir.path().join("nope"), "nope".into()).is_none());
        let names = [std::ffi::OsStr::new("sub/a.txt"), std::ffi::OsStr::new("gone.txt"), std::ffi::OsStr::new("sub")];
        let all = stat_all(dir.path(), names);
        assert_eq!(all.iter().map(|e| e.display.as_str()).collect::<Vec<_>>(), ["sub/a.txt", "sub"]);
    }

    #[test]
    fn missing_directory_is_an_error() {
        assert!(LocalFs.read_dir(Path::new("/definitely/not/here")).is_err());
    }
}
