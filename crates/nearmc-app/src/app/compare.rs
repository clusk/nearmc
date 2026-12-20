//! Comparing the directories of both panels: what one has and the other
//! does not, or has newer, gets selected.

use std::collections::HashMap;
use std::ffi::OsString;
use std::path::PathBuf;

use nearmc_core::format::plural;
use nearmc_core::i18n::is_english;
use nearmc_core::{Entry, Panel, t};
use nearmc_ui::{Check, Form};
use nearmc_vfs::ops;

use super::{App, FormPurpose, JobKind, Layer};

/// How files of the same name are compared.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CompareMode {
    /// The newer one is selected; same time but another size: both.
    SizeAndTime,
    SizeOnly,
    /// Byte by byte (in the background) when the sizes are the same.
    Contents,
}

impl CompareMode {
    const ALL: [Self; 3] = [Self::SizeAndTime, Self::SizeOnly, Self::Contents];
}

/// Choices of the compare dialog, kept for the next time.
#[derive(Clone, Copy, Debug)]
pub(super) struct CompareDefaults {
    mode: usize,
    dirs: bool,
}

impl Default for CompareDefaults {
    fn default() -> Self {
        Self { mode: 0, dirs: true }
    }
}

/// The outcome before contents are compared: names to select per side
/// and the file pairs (left, right) still to compare.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Comparison {
    pub select: [Vec<OsString>; 2],
    pub pairs: Vec<(OsString, OsString)>,
}

/// Compares the listings of two panels.
pub(super) fn compare(left: &[Entry], right: &[Entry], mode: CompareMode, dirs: bool) -> Comparison {
    let mut result = Comparison::default();
    let index = |entries: &[Entry]| -> HashMap<OsString, usize> {
        entries.iter().enumerate().filter(|(_, e)| !e.is_parent()).map(|(i, e)| (e.name.clone(), i)).collect()
    };
    let sides = [left, right];
    let names = [index(left), index(right)];
    for side in 0..2 {
        let other = 1 - side;
        for entry in sides[side].iter().filter(|e| !e.is_parent()) {
            let twin = names[other].get(&entry.name).map(|&i| &sides[other][i]);
            if entry.is_dir_like() {
                if dirs && twin.is_none_or(|t| !t.is_dir_like()) {
                    result.select[side].push(entry.name.clone());
                }
                continue;
            }
            let Some(twin) = twin.filter(|t| !t.is_dir_like()) else {
                result.select[side].push(entry.name.clone());
                continue;
            };
            // Each pair once, from the left.
            if side == 1 {
                continue;
            }
            let different_size = entry.size != twin.size;
            match mode {
                CompareMode::SizeAndTime => {
                    if entry.modified > twin.modified {
                        result.select[0].push(entry.name.clone());
                    } else if entry.modified < twin.modified {
                        result.select[1].push(twin.name.clone());
                    } else if different_size {
                        result.select[0].push(entry.name.clone());
                        result.select[1].push(twin.name.clone());
                    }
                }
                CompareMode::SizeOnly | CompareMode::Contents if different_size => {
                    result.select[0].push(entry.name.clone());
                    result.select[1].push(twin.name.clone());
                }
                CompareMode::Contents => result.pairs.push((entry.name.clone(), twin.name.clone())),
                CompareMode::SizeOnly => {}
            }
        }
    }
    result
}

impl App {
    /// F9 → "Porovnat adresáře".
    pub(super) fn compare_form(&mut self) {
        if !self.sides.iter().all(super::Side::is_files) {
            self.message(
                t!("Porovnat adresáře", "Compare folders"),
                vec![t!("Oba panely musí ukazovat soubory.", "Both panels must show files.").to_string()],
            );
            return;
        }
        let other = 1 - self.active;
        let refusal =
            t!("Porovnávat adresáře na serveru zatím neumím.", "Comparing folders on a server is not supported yet.");
        if self.refuse_on_server(self.active, refusal) || self.refuse_on_server(other, refusal) {
            return;
        }
        let d = self.compare_defaults;
        let form = Form::new(t!("Porovnat adresáře", "Compare folders"))
            .text(t!(
                "Vybrat soubory, které druhý panel nemá, a z ostatních:",
                "Select files the other panel lacks, and of the others:"
            ))
            .radio_column(
                0,
                t!(
                    &[
                        "&novější (stejný čas a jiná velikost: oba)",
                        "&jen ty s jinou velikostí",
                        "jen ty s jiným &obsahem (čte soubory)",
                    ],
                    &[
                        "&newer (same time and other size: both)",
                        "only those of different si&ze",
                        "only those with different con&tent (reads files)",
                    ]
                ),
                d.mode,
            )
            .check(
                "dirs",
                t!("Vybrat i &adresáře, které druhý panel nemá", "Also select &folders the other panel lacks"),
                Check::from_bool(d.dirs),
            )
            .separator()
            .buttons(t!(&["&Porovnat", "&Zrušit"], &["Com&pare", "&Cancel"]), 0);
        self.layers.push(Layer::Form(form, FormPurpose::Compare));
    }

    pub(super) fn on_compare_form(&mut self, form: &Form) {
        let d = CompareDefaults { mode: form.radio_of(0), dirs: form.check_of("dirs").is_on() };
        self.compare_defaults = d;
        let mode = CompareMode::ALL.get(d.mode).copied().unwrap_or(CompareMode::SizeAndTime);
        let result = compare(self.panels[0].entries(), self.panels[1].entries(), mode, d.dirs);
        for (panel, names) in self.panels.iter_mut().zip(&result.select) {
            panel.selection.clear();
            panel.selection.extend(names.iter().cloned());
        }
        if result.pairs.is_empty() {
            self.compare_done(&[]);
            return;
        }
        let (left, right) = (self.panels[0].path.clone(), self.panels[1].path.clone());
        let pairs: Vec<(PathBuf, PathBuf)> = result.pairs.iter().map(|(a, b)| (left.join(a), right.join(b))).collect();
        self.compare_pairs = result.pairs;
        self.start_job(JobKind::Compare, t!("Porovnání", "Compare"), self.active, None, move |control, ui| {
            ops::compare(&pairs, control, ui)
        });
    }

    /// The content comparison ended.
    pub(super) fn finish_compare(&mut self, report: &ops::Report) {
        let pairs = std::mem::take(&mut self.compare_pairs);
        let left = self.panels[0].path.clone();
        let different: Vec<(OsString, OsString)> =
            pairs.into_iter().filter(|(a, _)| report.different.iter().any(|path| *path == left.join(a))).collect();
        for (a, b) in &different {
            self.panels[0].selection.insert(a.clone());
            self.panels[1].selection.insert(b.clone());
        }
        if report.cancelled {
            self.message_with(
                t!("Porovnat adresáře", "Compare folders"),
                vec![t!("Porovnání obsahu bylo přerušeno.", "The content comparison was aborted.").to_string()],
                false,
            );
            return;
        }
        let errors: Vec<String> =
            report.errors.iter().take(5).map(|(path, why)| format!("{}: {why}", path.display())).collect();
        self.compare_done(&errors);
    }

    fn compare_done(&mut self, errors: &[String]) {
        let count = |panel: &Panel| panel.selection.len();
        let (left, right) = (count(&self.panels[0]), count(&self.panels[1]));
        let mut lines = if left + right == 0 {
            vec![t!("Obsah adresářů je stejný.", "The folders have the same content.").to_string()]
        } else {
            let side = |n: usize, place: &str| {
                if is_english() {
                    format!("{place}: {n} {} selected", if n == 1 { "item" } else { "items" })
                } else {
                    let verb = plural(n, "vybrána", "vybrány", "vybráno");
                    format!("{place}: {verb} {n} {}", plural(n, "položka", "položky", "položek"))
                }
            };
            vec![side(left, t!("Vlevo", "Left")), side(right, t!("Vpravo", "Right"))]
        };
        if !errors.is_empty() {
            lines.push(t!("Nečitelné (vybrány):", "Unreadable (selected):").to_string());
            lines.extend(errors.iter().cloned());
        }
        self.message_with(t!("Porovnat adresáře", "Compare folders"), lines, false);
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::time::{Duration, SystemTime};

    use nearmc_core::EntryKind;

    use super::super::Options;
    use super::super::tests::{press, screen, settle};
    use super::*;
    use crate::keys::{KeyCode, Mods};

    fn selected(app: &App, side: usize) -> Vec<String> {
        let mut names: Vec<String> =
            app.panels[side].selection.iter().map(|n| n.to_string_lossy().into_owned()).collect();
        names.sort();
        names
    }

    #[test]
    fn compares_panels() {
        let dir = tempfile::tempdir().unwrap();
        let (left, right) = (dir.path().join("l"), dir.path().join("r"));
        for side in [&left, &right] {
            fs::create_dir_all(side.join("both")).unwrap();
            fs::write(side.join("same.txt"), "stejné").unwrap();
            fs::write(side.join("changed.txt"), if side == &left { "abc" } else { "abd" }).unwrap();
        }
        fs::write(left.join("only-left.txt"), "x").unwrap();
        fs::create_dir(right.join("only-right")).unwrap();
        // Same time for the pairs, so only sizes and contents tell.
        let time = fs::FileTimes::new().set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000));
        for side in [&left, &right] {
            for name in ["same.txt", "changed.txt"] {
                fs::File::options().write(true).open(side.join(name)).unwrap().set_times(time).unwrap();
            }
        }
        let options = Options { left, right, config_path: None, waker: None };
        let mut app = App::new(options);
        settle(&mut app);

        // F9 → "Porovnat adresáře" → Enter: by size and time.
        press(&mut app, KeyCode::F(9), Mods::NONE);
        press(&mut app, KeyCode::Down, Mods::NONE);
        press(&mut app, KeyCode::Enter, Mods::NONE);
        assert!(matches!(app.layers.last(), Some(Layer::Form(_, FormPurpose::Compare))));
        press(&mut app, KeyCode::Enter, Mods::NONE);
        assert_eq!(selected(&app, 0), ["only-left.txt"]);
        assert_eq!(selected(&app, 1), ["only-right"]);
        assert!(screen(&mut app).contains("Vlevo: vybrána 1 položka"));
        press(&mut app, KeyCode::Esc, Mods::NONE);

        // By contents, in the background.
        app.compare_form();
        press(&mut app, KeyCode::Char('o'), Mods::ALT);
        press(&mut app, KeyCode::Char('a'), Mods::ALT);
        press(&mut app, KeyCode::Enter, Mods::NONE);
        settle(&mut app);
        assert_eq!(selected(&app, 0), ["changed.txt", "only-left.txt"]);
        assert_eq!(selected(&app, 1), ["changed.txt"], "directories were left out");
        assert!(screen(&mut app).contains("Vpravo: vybrána 1 položka"));
        press(&mut app, KeyCode::Esc, Mods::NONE);

        // Nothing different.
        let options = Options {
            left: dir.path().join("l/both"),
            right: dir.path().join("r/both"),
            config_path: None,
            waker: None,
        };
        let mut app = App::new(options);
        settle(&mut app);
        app.compare_form();
        assert!(press(&mut app, KeyCode::Enter, Mods::NONE).request.is_none());
        assert!(screen(&mut app).contains("Obsah adresářů je stejný"));
    }

    fn file(name: &str, size: u64, age: u64) -> Entry {
        let mut entry = Entry::new(name, EntryKind::File);
        entry.size = size;
        entry.modified = Some(SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000 - age));
        entry
    }

    fn names(list: &[OsString]) -> Vec<&str> {
        let mut names: Vec<&str> = list.iter().filter_map(|n| n.to_str()).collect();
        names.sort_unstable();
        names
    }

    #[test]
    fn modes() {
        let left = vec![
            Entry::parent(),
            file("same", 10, 5),
            file("newer-left", 10, 1),
            file("newer-right", 10, 9),
            file("other-size", 11, 5),
            file("only-left", 1, 1),
            Entry::new("dir-left", EntryKind::Dir),
            Entry::new("dir-both", EntryKind::Dir),
        ];
        let right = vec![
            Entry::parent(),
            file("same", 10, 5),
            file("newer-left", 10, 5),
            file("newer-right", 10, 5),
            file("other-size", 12, 5),
            file("only-right", 1, 1),
            Entry::new("dir-both", EntryKind::Dir),
        ];
        let r = compare(&left, &right, CompareMode::SizeAndTime, true);
        assert_eq!(names(&r.select[0]), ["dir-left", "newer-left", "only-left", "other-size"]);
        assert_eq!(names(&r.select[1]), ["newer-right", "only-right", "other-size"]);
        assert_eq!(r.pairs, Vec::new());
        let r = compare(&left, &right, CompareMode::SizeOnly, false);
        assert_eq!(names(&r.select[0]), ["only-left", "other-size"]);
        assert_eq!(names(&r.select[1]), ["only-right", "other-size"]);
        let r = compare(&left, &right, CompareMode::Contents, false);
        assert_eq!(names(&r.select[0]), ["only-left", "other-size"]);
        let mut pairs: Vec<&str> = r.pairs.iter().filter_map(|(a, _)| a.to_str()).collect();
        pairs.sort_unstable();
        assert_eq!(pairs, ["newer-left", "newer-right", "same"]);
    }
}
