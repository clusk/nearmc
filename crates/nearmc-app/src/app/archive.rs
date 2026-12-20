//! Archives in the panels: Enter goes inside, F5 unpacks, F3 shows a file
//! unpacked to a scratch directory. An archive is read-only: what would
//! change it says so instead.

use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use nearmc_core::{Entry, t, tf};
use nearmc_vfs::archive;
use nearmc_vfs::ops::{self, Existing};

use nearmc_ui::Form;

use super::{App, EXISTING, FormPurpose, JobKind, Layer};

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
        if super::remote::is_remote(path) {
            // Commands run here, not on the server.
            return self.home.clone().unwrap_or_else(|| PathBuf::from("/"));
        }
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
            t!("Archiv", "Archive"),
            vec![
                t!("V archivu nejde nic měnit přímo.", "An archive cannot be changed directly.").to_string(),
                t!(
                    "F5 z něj soubory rozbalí, F5 z druhého panelu do něj přidá.",
                    "F5 from it unpacks files, F5 from the other panel adds to it."
                )
                .to_string(),
            ],
            false,
        );
        true
    }

    /// Enter on an archive in an archive: not yet.
    pub(super) fn nested_archive(&mut self) {
        self.message_with(
            t!("Archiv", "Archive"),
            vec![
                t!("Archiv uvnitř archivu zatím otevřít neumím.", "An archive inside an archive cannot be opened yet.")
                    .to_string(),
                t!("Rozbalte ho klávesou F5.", "Unpack it with F5.").to_string(),
            ],
            false,
        );
    }

    /// Unpacks `sources` from an archive into the directory `target`.
    pub(super) fn start_extract(&mut self, sources: Vec<PathBuf>, target: &Path, existing: Existing, side: usize) {
        if split(target).is_some() {
            self.message(
                t!("Rozbalit", "Unpack"),
                vec![
                    t!("Do archivu zatím zapisovat neumím.", "Writing into an archive is not supported yet.")
                        .to_string(),
                ],
            );
            return;
        }
        if !self.guard(nearmc_plugins::Operation::Extract, &sources, Some(target)) {
            return;
        }
        let target = target.to_path_buf();
        self.start_job(JobKind::Extract, t!("Rozbalit", "Unpack"), side, None, move |control, ui| {
            archive::extract(&sources, &target, existing, control, ui)
        });
    }

    /// Shift+F1: pack the selection into an archive next to it.
    pub(super) fn pack_form(&mut self) {
        let side = self.active;
        if self.refuse_in_archive(side)
            || self.refuse_on_server(
                side,
                t!("Balit soubory na serveru zatím neumím.", "Packing files on a server is not supported yet."),
            )
        {
            return;
        }
        let (sources, what) = self.targets();
        let base = match sources.as_slice() {
            [] => return,
            [one] => one.file_name(),
            _ => self.panels[side].path.file_name(),
        };
        let base = base.map_or_else(|| t!("archiv", "archive").to_string(), |b| b.to_string_lossy().into_owned());
        let name = format!("{base}{}", self.pack_suffix);
        let existing = t!(
            ["&Ptát se", "Př&epsat", "Přeskoči&t", "Přepsat &starší", "Přejme&novat"],
            ["&Ask", "&Overwrite", "S&kip", "Overwrite o&lder", "&Rename"]
        );
        let form = Form::new(t!("Zabalit", "Pack"))
            .text(tf!("Zabalit {} do archivu:", "Pack {} into archive:", what))
            .input("archive", &name, self.archive_history.clone())
            .text(t!(
                "Formát podle přípony: .zip .tar.gz .tar.xz .tar.zst .tar.bz2 .tar",
                "Format by extension: .zip .tar.gz .tar.xz .tar.zst .tar.bz2 .tar"
            ))
            .separator()
            .text(t!("Když v archivu už je soubor stejného jména:", "If the archive already has a file of that name:"))
            .radios(0, &existing, self.transfer_defaults.existing.min(existing.len() - 1))
            .separator()
            .buttons(t!(&["&Zabalit", "&Zrušit"], &["&Pack", "&Cancel"]), 0);
        self.layers.push(Layer::Form(form, FormPurpose::Pack { sources, side }));
    }

    pub(super) fn start_pack(&mut self, form: &Form, sources: Vec<PathBuf>, side: usize) {
        let text = form.text_of("archive");
        if text.trim().is_empty() {
            return;
        }
        self.archive_history.retain(|t| *t != text);
        self.archive_history.push(text.clone());
        let path = self.resolve(&text);
        let name = path.file_name().map_or_default(|n| n.to_string_lossy().into_owned());
        let Some(suffix) = archive::suffix_of(&name) else {
            let lines = vec![
                tf!(
                    "Z přípony „{}“ nepoznám formát archivu.",
                    "Unknown archive format for the extension of “{}”.",
                    name
                ),
                t!(
                    "Umím .zip, .tar.gz, .tar.xz, .tar.zst, .tar.bz2 a .tar.",
                    "Supported: .zip, .tar.gz, .tar.xz, .tar.zst, .tar.bz2 and .tar."
                )
                .to_string(),
            ];
            self.message(t!("Zabalit", "Pack"), lines);
            return;
        };
        if split(&path).is_some() {
            self.nested_archive();
            return;
        }
        self.pack_suffix = suffix;
        let existing = form.radio_of(0);
        self.transfer_defaults.existing = existing;
        let existing = EXISTING.get(existing).copied().unwrap_or_default();
        let focus = (path.parent() == Some(self.panels[side].path.as_path()))
            .then(|| path.file_name().map(OsStr::to_os_string))
            .flatten();
        if !self.guard(nearmc_plugins::Operation::Pack, &sources, Some(&path)) {
            return;
        }
        self.start_job(JobKind::Pack, t!("Zabalit", "Pack"), side, focus, move |control, ui| {
            archive::pack(&sources, &path, Path::new(""), existing, control, ui)
        });
    }

    /// F5 into a panel inside an archive: add to it there.
    pub(super) fn start_pack_into(
        &mut self,
        sources: Vec<PathBuf>,
        into: PathBuf,
        inner: PathBuf,
        existing: Existing,
        side: usize,
    ) {
        if !self.guard(nearmc_plugins::Operation::Pack, &sources, Some(&into)) {
            return;
        }
        self.start_job(JobKind::Pack, t!("Přidat do archivu", "Add to archive"), side, None, move |control, ui| {
            archive::pack(&sources, &into, &inner, existing, control, ui)
        });
    }

    /// F3 on a file in an archive or on a server: unpack or download it,
    /// then show it.
    pub(super) fn peek(&mut self, path: PathBuf) {
        // Numbered for the whole process: several apps may run (tests).
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = scratch_root().join(NEXT.fetch_add(1, Ordering::Relaxed).to_string());
        self.peek_dirs.push(dir.clone());
        let Some(name) = path.file_name().map(OsStr::to_os_string) else { return };
        let copy = dir.join(name);
        let source = path.clone();
        if super::remote::is_remote(&path) {
            self.start_job(JobKind::Fetch, t!("Stáhnout", "Download"), self.active, None, move |control, ui| {
                if let Err(err) = make_scratch(&dir) {
                    return ops::Report { errors: vec![(dir, ops::describe(&err))], ..ops::Report::default() };
                }
                nearmc_vfs::remote::transfer(&[source], &dir, true, ops::Mode::Copy, Existing::Overwrite, control, ui)
            });
        } else {
            self.start_job(JobKind::Peek, t!("Rozbalit", "Unpack"), self.active, None, move |control, ui| {
                if let Err(err) = make_scratch(&dir) {
                    return ops::Report { errors: vec![(dir, ops::describe(&err))], ..ops::Report::default() };
                }
                archive::extract(&[source], &dir, Existing::Overwrite, control, ui)
            });
        }
        self.peek = Some((self.next_job, copy, path));
    }

    /// A peek job is done: show the copy under the name it has inside.
    pub(super) fn finish_peek(&mut self, id: u64, report: &ops::Report) {
        let Some((job, copy, shown)) = self.peek.take() else { return };
        if job != id || report.cancelled {
            return;
        }
        if let Some((_, reason)) = report.errors.first() {
            self.message(t!("Prohlížeč", "Viewer"), vec![shown.display().to_string(), reason.clone()]);
            return;
        }
        self.open_viewer(&copy);
        if let Some(viewer) = self.viewer_mut() {
            viewer.set_path(shown);
        }
    }
}

/// Makes a folder for unpacked copies. Another app of this process that
/// ends removes the shared root when it looks empty, so a lost race is
/// tried again.
fn make_scratch(dir: &Path) -> std::io::Result<()> {
    let mut result = fs::create_dir_all(dir);
    for _ in 0..5 {
        if result.is_ok() {
            break;
        }
        result = fs::create_dir_all(dir);
    }
    result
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
    use super::super::tests::{app_in, focus, press, screen, settle, type_text};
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

    /// F5 and F6 on an archive file copy and move the file, not its content.
    #[test]
    fn an_archive_file_is_copied_whole() {
        let dir = tempfile::tempdir().unwrap();
        zip(&dir.path().join("balík.zip"));
        fs::create_dir(dir.path().join("ven")).unwrap();
        let original = fs::read(dir.path().join("balík.zip")).unwrap();
        let mut app = app_in(dir.path());
        for (key, name) in [(KeyCode::F(5), "kopie"), (KeyCode::F(6), "přesun")] {
            fs::create_dir(dir.path().join("ven").join(name)).unwrap();
            focus(&mut app, "balík.zip");
            press(&mut app, key, Mods::NONE);
            type_text(&mut app, &format!("ven/{name}/"));
            press(&mut app, KeyCode::Enter, Mods::NONE);
            settle(&mut app);
            assert_eq!(fs::read(dir.path().join("ven").join(name).join("balík.zip")).unwrap(), original);
        }
        assert!(!dir.path().join("balík.zip").exists());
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
        assert!(screen(&mut app).contains("nejde nic měnit"));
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

#[cfg(test)]
mod pack_tests {
    use super::super::tests::{app_in, focus, press, screen, settle, type_text};
    use super::*;
    use crate::keys::{KeyCode, Mods};

    fn names(app: &App, side: usize) -> Vec<String> {
        app.panel(side).entries().iter().filter(|e| !e.is_parent()).map(|e| e.display.clone()).collect()
    }

    #[test]
    fn pack_then_add_by_copying_in() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("fotky")).unwrap();
        fs::write(dir.path().join("fotky/snih.txt"), "bílo").unwrap();
        fs::write(dir.path().join("seznam.txt"), "chleba").unwrap();
        let mut app = app_in(dir.path());

        // Shift+F1 offers `<name>.zip`; another ending picks the format.
        focus(&mut app, "fotky");
        press(&mut app, KeyCode::F(1), Mods::SHIFT);
        assert!(screen(&mut app).contains("fotky.zip"));
        press(&mut app, KeyCode::End, Mods::NONE);
        for _ in 0..3 {
            press(&mut app, KeyCode::Backspace, Mods::NONE);
        }
        type_text(&mut app, "tar.xz");
        press(&mut app, KeyCode::Enter, Mods::NONE);
        settle(&mut app);
        let archive = dir.path().join("fotky.tar.xz");
        assert!(archive.is_file(), "{}", screen(&mut app));
        assert_eq!(app.panel(0).current().unwrap().display, "fotky.tar.xz");
        assert_eq!(app.pack_suffix, ".tar.xz");

        // The other panel goes into the archive; F5 adds to it there.
        app.handle_key(crate::keys::Key::new(KeyCode::Tab, Mods::NONE));
        focus(&mut app, "fotky.tar.xz");
        press(&mut app, KeyCode::Enter, Mods::NONE);
        settle(&mut app);
        focus(&mut app, "fotky");
        press(&mut app, KeyCode::Enter, Mods::NONE);
        settle(&mut app);
        app.handle_key(crate::keys::Key::new(KeyCode::Tab, Mods::NONE));
        focus(&mut app, "seznam.txt");
        press(&mut app, KeyCode::F(6), Mods::NONE);
        press(&mut app, KeyCode::Enter, Mods::NONE);
        assert!(screen(&mut app).contains("jen kopírovat"));
        press(&mut app, KeyCode::Esc, Mods::NONE);
        press(&mut app, KeyCode::F(5), Mods::NONE);
        assert!(screen(&mut app).contains("Přidat do archivu"));
        press(&mut app, KeyCode::Enter, Mods::NONE);
        settle(&mut app);
        let mut inside = names(&app, 1);
        inside.sort();
        assert_eq!(inside, ["seznam.txt", "snih.txt"], "{}", screen(&mut app));
        assert!(dir.path().join("seznam.txt").exists());
    }
}
