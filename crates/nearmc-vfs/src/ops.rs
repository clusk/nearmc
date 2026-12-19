//! File operations: copy, move, delete, create directory, rename.
//!
//! Safety rules: nothing is ever overwritten (an existing target is
//! skipped and reported), and a move deletes its source only after the copy
//! of that item finished without a single error.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

/// Progress of a running operation.
#[derive(Clone, Debug, Default)]
pub struct Progress {
    pub current: PathBuf,
    pub done_items: u64,
    pub total_items: u64,
    pub done_bytes: u64,
    pub total_bytes: u64,
}

/// Outcome of an operation.
#[derive(Clone, Debug, Default)]
pub struct Report {
    /// Top-level items fully processed.
    pub done: usize,
    /// Paths that were skipped, with the reason.
    pub errors: Vec<(PathBuf, String)>,
    pub cancelled: bool,
}

struct Run<'a> {
    cancel: &'a AtomicBool,
    progress: Progress,
    on_progress: &'a mut dyn FnMut(&Progress),
    errors: Vec<(PathBuf, String)>,
}

impl Run<'_> {
    fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }

    fn error(&mut self, path: &Path, err: impl std::fmt::Display) {
        self.errors.push((path.to_path_buf(), err.to_string()));
    }

    fn step(&mut self, path: &Path, bytes: u64) {
        self.progress.current = path.to_path_buf();
        self.progress.done_items += 1;
        self.progress.done_bytes += bytes;
        (self.on_progress)(&self.progress);
    }
}

/// Counts files and bytes under `paths` (symlinks are not followed).
fn measure(paths: &[PathBuf], cancel: &AtomicBool) -> (u64, u64) {
    fn walk(path: &Path, cancel: &AtomicBool, items: &mut u64, bytes: &mut u64) {
        if cancel.load(Ordering::Relaxed) {
            return;
        }
        let Ok(meta) = fs::symlink_metadata(path) else { return };
        *items += 1;
        if meta.is_dir() {
            if let Ok(read) = fs::read_dir(path) {
                for entry in read.flatten() {
                    walk(&entry.path(), cancel, items, bytes);
                }
            }
        } else if meta.is_file() {
            *bytes += meta.len();
        }
    }
    let (mut items, mut bytes) = (0, 0);
    for path in paths {
        walk(path, cancel, &mut items, &mut bytes);
    }
    (items, bytes)
}

/// Where `source` goes: into `target` when it is an existing directory,
/// otherwise to `target` itself (allowed only for a single source).
fn destination(source: &Path, target: &Path, single: bool) -> Result<PathBuf, String> {
    if target.is_dir() {
        source.file_name().map(|name| target.join(name)).ok_or_else(|| "neplatný název zdroje".to_string())
    } else if single {
        Ok(target.to_path_buf())
    } else {
        Err(format!("cíl {} není adresář", target.display()))
    }
}

/// Copies (or moves, when `move_items`) `sources` to `target`.
pub fn copy(
    sources: &[PathBuf],
    target: &Path,
    move_items: bool,
    cancel: &AtomicBool,
    on_progress: &mut dyn FnMut(&Progress),
) -> Report {
    let (total_items, total_bytes) = measure(sources, cancel);
    let progress = Progress { total_items, total_bytes, ..Progress::default() };
    let mut run = Run { cancel, progress, on_progress, errors: Vec::new() };
    let mut done = 0;
    for source in sources {
        if run.cancelled() {
            break;
        }
        let dest = match destination(source, target, sources.len() == 1) {
            Ok(dest) => dest,
            Err(err) => {
                run.error(source, err);
                continue;
            }
        };
        if dest == *source {
            run.error(source, "zdroj a cíl jsou totéž");
            continue;
        }
        if dest.starts_with(source) && source.is_dir() {
            run.error(source, "nelze kopírovat adresář do sebe sama");
            continue;
        }
        if fs::symlink_metadata(&dest).is_ok() {
            run.error(&dest, "cíl už existuje");
            continue;
        }
        if move_items {
            match fs::rename(source, &dest) {
                Ok(()) => {
                    run.step(source, 0);
                    done += 1;
                    continue;
                }
                // Another file system: copy, then delete the source below.
                Err(err) if err.kind() == io::ErrorKind::CrossesDevices => {}
                Err(err) => {
                    run.error(source, err);
                    continue;
                }
            }
        }
        let errors_before = run.errors.len();
        copy_tree(source, &dest, &mut run);
        let clean = run.errors.len() == errors_before && !run.cancelled();
        if clean
            && move_items
            && let Err(err) = remove_tree(source)
        {
            run.error(source, format!("zkopírováno, ale zdroj nelze smazat: {err}"));
            continue;
        }
        if clean {
            done += 1;
        }
    }
    Report { done, cancelled: run.cancelled(), errors: run.errors }
}

fn copy_tree(source: &Path, dest: &Path, run: &mut Run<'_>) {
    if run.cancelled() {
        return;
    }
    let meta = match fs::symlink_metadata(source) {
        Ok(meta) => meta,
        Err(err) => return run.error(source, err),
    };
    let file_type = meta.file_type();
    if file_type.is_symlink() {
        let result = fs::read_link(source).and_then(|target| symlink(&target, dest));
        if let Err(err) = result {
            run.error(source, err);
        }
        run.step(source, 0);
    } else if file_type.is_dir() {
        if let Err(err) = fs::create_dir(dest) {
            return run.error(dest, err);
        }
        run.step(source, 0);
        match fs::read_dir(source) {
            Ok(read) => {
                for entry in read {
                    match entry {
                        Ok(entry) => copy_tree(&entry.path(), &dest.join(entry.file_name()), run),
                        Err(err) => run.error(source, err),
                    }
                    if run.cancelled() {
                        return;
                    }
                }
            }
            Err(err) => run.error(source, err),
        }
        // Permissions last, so a read-only directory can still be filled.
        if let Err(err) = fs::set_permissions(dest, meta.permissions()) {
            run.error(dest, err);
        }
    } else if file_type.is_file() {
        // fs::copy keeps permissions and uses copy_file_range (reflink
        // where the file system supports it).
        match fs::copy(source, dest) {
            Ok(bytes) => {
                if let Ok(modified) = meta.modified() {
                    let _ = fs::File::options().write(true).open(dest).and_then(|f| f.set_modified(modified));
                }
                run.step(source, bytes);
            }
            Err(err) => run.error(source, err),
        }
    } else {
        run.error(source, "speciální soubor (zařízení, FIFO, socket) se nekopíruje");
    }
}

#[cfg(unix)]
fn symlink(target: &Path, link: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(target, link)
}

#[cfg(not(unix))]
fn symlink(_: &Path, _: &Path) -> io::Result<()> {
    Err(io::Error::new(io::ErrorKind::Unsupported, "symbolické odkazy nejsou podporovány"))
}

/// Removes a file, a symlink (never its target) or a whole directory tree.
fn remove_tree(path: &Path) -> io::Result<()> {
    let meta = fs::symlink_metadata(path)?;
    if meta.is_dir() { fs::remove_dir_all(path) } else { fs::remove_file(path) }
}

/// Deletes `paths`: to the trash, or permanently.
pub fn delete(
    paths: &[PathBuf],
    to_trash: bool,
    cancel: &AtomicBool,
    on_progress: &mut dyn FnMut(&Progress),
) -> Report {
    let progress = Progress { total_items: paths.len() as u64, ..Progress::default() };
    let mut run = Run { cancel, progress, on_progress, errors: Vec::new() };
    let mut done = 0;
    for path in paths {
        if run.cancelled() {
            break;
        }
        let result = if to_trash {
            trash::delete(path).map_err(|e| e.to_string())
        } else {
            remove_tree(path).map_err(|e| e.to_string())
        };
        match result {
            Ok(()) => done += 1,
            Err(err) => run.error(path, err),
        }
        run.step(path, 0);
    }
    Report { done, cancelled: run.cancelled(), errors: run.errors }
}

/// Creates a directory, including missing parents (`a/b/c`).
///
/// # Errors
/// When it already exists or cannot be created.
pub fn mkdir(path: &Path) -> io::Result<()> {
    if fs::symlink_metadata(path).is_ok() {
        return Err(io::Error::new(io::ErrorKind::AlreadyExists, "už existuje"));
    }
    fs::create_dir_all(path)
}

/// Renames within the same file system, never overwriting.
///
/// # Errors
/// When the target exists or the rename fails.
pub fn rename(from: &Path, to: &Path) -> io::Result<()> {
    if fs::symlink_metadata(to).is_ok() {
        return Err(io::Error::new(io::ErrorKind::AlreadyExists, "cíl už existuje"));
    }
    fs::rename(from, to)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn no_progress() -> impl FnMut(&Progress) {
        |_| {}
    }

    fn tree(root: &Path) {
        fs::create_dir_all(root.join("src/deep")).unwrap();
        fs::write(root.join("src/a.txt"), b"aaa").unwrap();
        fs::write(root.join("src/deep/b.txt"), b"bbbb").unwrap();
    }

    #[test]
    fn copies_a_tree_into_a_directory() {
        let dir = tempfile::tempdir().unwrap();
        tree(dir.path());
        fs::create_dir(dir.path().join("out")).unwrap();
        let cancel = AtomicBool::new(false);
        let report = copy(&[dir.path().join("src")], &dir.path().join("out"), false, &cancel, &mut no_progress());
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert_eq!(report.done, 1);
        assert_eq!(fs::read(dir.path().join("out/src/deep/b.txt")).unwrap(), b"bbbb");
        assert!(dir.path().join("src/a.txt").exists());
    }

    #[test]
    fn never_overwrites() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("a"), b"new").unwrap();
        fs::create_dir(dir.path().join("out")).unwrap();
        fs::write(dir.path().join("out/a"), b"old").unwrap();
        let cancel = AtomicBool::new(false);
        let report = copy(&[dir.path().join("a")], &dir.path().join("out"), false, &cancel, &mut no_progress());
        assert_eq!(report.done, 0);
        assert_eq!(report.errors.len(), 1);
        assert_eq!(fs::read(dir.path().join("out/a")).unwrap(), b"old");
    }

    #[test]
    fn refuses_to_copy_into_itself() {
        let dir = tempfile::tempdir().unwrap();
        tree(dir.path());
        let cancel = AtomicBool::new(false);
        let report = copy(&[dir.path().join("src")], &dir.path().join("src/deep"), false, &cancel, &mut no_progress());
        assert_eq!(report.done, 0);
        assert!(!dir.path().join("src/deep/src").exists());
    }

    #[test]
    fn moves_and_renames_single_items() {
        let dir = tempfile::tempdir().unwrap();
        tree(dir.path());
        let cancel = AtomicBool::new(false);
        let report = copy(&[dir.path().join("src")], &dir.path().join("moved"), true, &cancel, &mut no_progress());
        assert_eq!(report.done, 1, "{:?}", report.errors);
        assert!(!dir.path().join("src").exists());
        assert!(dir.path().join("moved/deep/b.txt").exists());
        rename(&dir.path().join("moved"), &dir.path().join("renamed")).unwrap();
        assert!(dir.path().join("renamed").is_dir());
        fs::write(dir.path().join("x"), b"").unwrap();
        assert!(rename(&dir.path().join("x"), &dir.path().join("renamed")).is_err());
    }

    #[test]
    fn mkdir_and_permanent_delete() {
        let dir = tempfile::tempdir().unwrap();
        mkdir(&dir.path().join("a/b/c")).unwrap();
        assert!(mkdir(&dir.path().join("a")).is_err());
        let cancel = AtomicBool::new(false);
        let report = delete(&[dir.path().join("a")], false, &cancel, &mut no_progress());
        assert_eq!(report.done, 1);
        assert!(!dir.path().join("a").exists());
    }

    #[cfg(unix)]
    #[test]
    fn deleting_a_symlink_keeps_its_target() {
        let dir = tempfile::tempdir().unwrap();
        tree(dir.path());
        std::os::unix::fs::symlink(dir.path().join("src"), dir.path().join("link")).unwrap();
        let cancel = AtomicBool::new(false);
        delete(&[dir.path().join("link")], false, &cancel, &mut no_progress());
        assert!(dir.path().join("src/a.txt").exists());
        assert!(fs::symlink_metadata(dir.path().join("link")).is_err());
    }
}
