//! Archives in the panels: Enter goes inside, F5 unpacks, F3 shows a file
//! unpacked to a scratch directory. An archive is read-only: what would
//! change it says so instead.

use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use nearmc_core::Entry;
use nearmc_vfs::archive;
use nearmc_vfs::ops::{self, Existing};

use super::{App, JobKind};

/// The archive a path is in, and the directory inside it.
pub(super) fn split(path: &Path) -> Option<(PathBuf, PathBuf)> {
    archive::split(path)
}

/// A file the panels can enter as a directory.
pub(super) fn is_archive(entry: &Entry) -> bool {
    !entry.is_dir_like() && !entry.is_parent() && archive::format_of(&entry.display).is_some()
}

/// Where files unpacked for viewing go; removed when nearmc ends.
pub(super) fn scratch_root() -> PathBuf {
    std::env::temp_dir().join(format!("nearmc-{}", std::process::id()))
}

/// What is watched for changes of a panel's directory: the archive file
/// itself when the directory is inside one.
pub(super) fn watched(path: &Path) -> PathBuf {
    split(path).map_or_else(|| path.to_path_buf(), |(archive, _)| archive)
}

impl App {
    /// The panel shows the inside of an archive.
    pub(super) fn in_archive(&self, side: usize) -> bool {
        self.panels[side].temporary.is_none() && split(&self.panels[side].path).is_some()
    }

    /// Where commands run for panel `side`: its directory, or the one with
    /// the archive it shows.
    pub(super) fn shell_dir(&self, side: usize) -> PathBuf {
        let path = &self.panels[side].path;
        match split(path) {
            Some((archive, _)) => archive.parent().map_or_else(|| path.clone(), Path::to_path_buf),
            None => path.clone(),
        }
    }

    /// True (after telling the user) when panel `side` is inside an archive,
    /// which cannot be changed.
    pub(super) fn refuse_in_archive(&mut self, side: usize) -> bool {
        if !self.in_archive(side) {
            return false;
        }
        self.message_with(
            "Archiv",
            vec!["Archiv je jen pro čtení.".to_string(), "Soubory z něj rozbalíte klávesou F5.".to_string()],
            false,
        );
        true
    }

    /// Enter on an archive in an archive: not yet.
    pub(super) fn nested_archive(&mut self) {
        self.message_with(
            "Archiv",
            vec!["Archiv uvnitř archivu zatím otevřít neumím.".to_string(), "Rozbalte ho klávesou F5.".to_string()],
            false,
        );
    }

    /// Unpacks `sources` from an archive into the directory `target`.
    pub(super) fn start_extract(&mut self, sources: Vec<PathBuf>, target: &Path, existing: Existing, side: usize) {
        if split(target).is_some() {
            self.message("Rozbalit", vec!["Do archivu zatím zapisovat neumím.".to_string()]);
            return;
        }
        let target = target.to_path_buf();
        self.start_job(JobKind::Extract, "Rozbalit", side, None, move |control, ui| {
            archive::extract(&sources, &target, existing, control, ui)
        });
    }

    /// F3 on a file in an archive: unpack it, then show it.
    pub(super) fn peek(&mut self, path: PathBuf) {
        // Numbered for the whole process: several apps may run (tests).
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = scratch_root().join(NEXT.fetch_add(1, Ordering::Relaxed).to_string());
        self.peek_dirs.push(dir.clone());
        let Some(name) = path.file_name().map(OsStr::to_os_string) else { return };
        let copy = dir.join(name);
        let source = path.clone();
        self.start_job(JobKind::Peek, "Rozbalit", self.active, None, move |control, ui| {
            archive::extract(&[source], &dir, Existing::Overwrite, control, ui)
        });
        self.peek = Some((self.next_job, copy, path));
    }

    /// A peek job is done: show the copy under the name it has inside.
    pub(super) fn finish_peek(&mut self, id: u64, report: &ops::Report) {
        let Some((job, copy, shown)) = self.peek.take() else { return };
        if job != id || report.cancelled {
            return;
        }
        if let Some((_, reason)) = report.errors.first() {
            self.message("Prohlížeč", vec![shown.display().to_string(), reason.clone()]);
            return;
        }
        self.open_viewer(&copy);
        if let Some(viewer) = self.viewer_mut() {
            viewer.set_path(shown);
        }
    }
}

impl Drop for App {
    /// Removes the files unpacked for viewing.
    fn drop(&mut self) {
        for dir in &self.peek_dirs {
            let _ = fs::remove_dir_all(dir);
        }
        // Only when nothing else is left in it.
        let _ = fs::remove_dir(scratch_root());
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::super::Layer;
    use super::super::tests::{app_in, focus, press, screen, settle};
    use super::*;
    use crate::keys::{Key, KeyCode, Mods};

    fn zip(path: &Path) {
        let options = zip::write::SimpleFileOptions::default();
        let mut zip = zip::ZipWriter::new(fs::File::create(path).unwrap());
        zip.start_file("dokumenty/dopis.txt", options).unwrap();
        zip.write_all("Milý sousede,\n".as_bytes()).unwrap();
        zip.start_file("seznam.txt", options).unwrap();
        zip.write_all(b"chleba\n").unwrap();
        zip.finish().unwrap();
    }

    #[test]
    fn enter_view_unpack_and_leave() {
        let dir = tempfile::tempdir().unwrap();
        zip(&dir.path().join("balík.zip"));
        fs::create_dir(dir.path().join("ven")).unwrap();
        let mut app = app_in(dir.path());
        focus(&mut app, "balík.zip");
        press(&mut app, KeyCode::Enter, Mods::NONE);
        settle(&mut app);
        assert_eq!(app.panel(0).path, dir.path().join("balík.zip"));
        assert!(app.in_archive(0));
        assert_eq!(app.shell_dir(0), dir.path());
        focus(&mut app, "dokumenty");
        press(&mut app, KeyCode::Enter, Mods::NONE);
        settle(&mut app);
        focus(&mut app, "dopis.txt");

        // F3 unpacks a copy and shows it under its name in the archive.
        press(&mut app, KeyCode::F(3), Mods::NONE);
        settle(&mut app);
        let Some(Layer::Viewer(viewer)) = app.layers.last() else { panic!("no viewer:\n{}", screen(&mut app)) };
        assert_eq!(viewer.path(), dir.path().join("balík.zip").join("dokumenty").join("dopis.txt"));
        assert!(screen(&mut app).contains("Milý sousede"));
        press(&mut app, KeyCode::Esc, Mods::NONE);

        // Nothing in the archive changes.
        press(&mut app, KeyCode::F(8), Mods::NONE);
        assert!(screen(&mut app).contains("jen pro čtení"));
        press(&mut app, KeyCode::Esc, Mods::NONE);

        // F5 unpacks to the other panel.
        app.handle_key(Key::new(KeyCode::Tab, Mods::NONE));
        focus(&mut app, "ven");
        press(&mut app, KeyCode::Enter, Mods::NONE);
        settle(&mut app);
        app.handle_key(Key::new(KeyCode::Tab, Mods::NONE));
        press(&mut app, KeyCode::F(5), Mods::NONE);
        press(&mut app, KeyCode::Enter, Mods::NONE);
        settle(&mut app);
        assert_eq!(fs::read_to_string(dir.path().join("ven/dopis.txt")).unwrap(), "Milý sousede,\n");
        assert!(app.panel(1).entries().iter().any(|e| e.display == "dopis.txt"));

        // `..` twice: out of the archive, onto it.
        press(&mut app, KeyCode::PageUp, Mods::CTRL);
        settle(&mut app);
        press(&mut app, KeyCode::PageUp, Mods::CTRL);
        settle(&mut app);
        assert_eq!(app.panel(0).path, dir.path());
        assert_eq!(app.panel(0).current().unwrap().display, "balík.zip");
        // The unpacked copy goes away with the app.
        let copies = app.peek_dirs.clone();
        assert!(copies.iter().all(|d| d.exists()));
        drop(app);
        assert!(copies.iter().all(|d| !d.exists()));
    }
}
