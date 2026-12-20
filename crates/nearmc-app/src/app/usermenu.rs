//! F2: the user menu from `menu.toml` next to the configuration, with
//! macros for the panels' files and questions asked before running.

use std::path::{Path, PathBuf};

use nearmc_core::{Entry, MaskSet, Panel, t, tf};
use nearmc_ui::dialog::{InputDialog, Menu, MenuItem};
use serde::Deserialize;

use super::{App, InputPurpose, Layer, MenuPurpose, Request, quote};

/// What F4 in the menu creates when there is no file yet; also the menu
/// shown until then.
pub(super) const DEFAULT_MENU: &str = r#"# Uživatelské menu nearmc (F2). F4 v menu otevře tento soubor.
#
# Každá položka má klávesu (key), popis (label) a příkaz (command), nebo
# podmenu (items). Příkaz může být i seznam řádků, které se spustí po sobě.
# Položka s maskami (masks) se ukáže, jen když jim odpovídá soubor pod kurzorem.
#
# Makra (jména souborů se doplní v uvozovkách):
#   %f  soubor pod kurzorem     %n  jeho jméno bez přípony
#   %p  jeho celá cesta         %d  adresář panelu
#   %s  vybrané soubory (jinak ten pod kurzorem)
#   %F %N %P %D %S  totéž ve druhém panelu
#   %{Otázka:výchozí}  zeptá se a doplní odpověď tak, jak je
#   %%  znak procenta

[[item]]
key = "g"
label = "Git"

[[item.items]]
key = "s"
label = "Stav"
command = "git status"

[[item.items]]
key = "l"
label = "Posledních 20 změn"
command = "git log --oneline --graph -20"

[[item.items]]
key = "d"
label = "Rozdíly souboru"
command = "git diff -- %f"

[[item]]
key = "d"
label = "Velikost podadresářů"
command = "du -sh -- */ | sort -h"

[[item]]
key = "c"
label = "Porovnat se souborem ve druhém panelu"
command = "diff -u %p %D/%f | less"

[[item]]
key = "a"
label = "Zabalit vybrané do archivu"
command = "tar czvf %{Jméno archivu:archiv.tar.gz} %s"

[[item]]
key = "x"
label = "Rozbalit archiv"
masks = "*.tar,*.tar.gz,*.tgz,*.tar.xz,*.tar.bz2,*.tar.zst"
command = "tar xvf %f"

[[item]]
key = "x"
label = "Rozbalit archiv ZIP"
masks = "*.zip"
command = "unzip %f"

[[item]]
key = "h"
label = "Kontrolní součty vybraných"
command = "sha256sum %s"
"#;

/// [`DEFAULT_MENU`] in English.
pub(super) const DEFAULT_MENU_EN: &str = r#"# nearmc user menu (F2). F4 in the menu opens this file.
#
# Every item has a key (key), a label (label) and a command (command), or
# a submenu (items). A command can also be a list of lines run one by one.
# An item with masks (masks) shows only when the file under the cursor matches.
#
# Macros (file names are filled in quoted):
#   %f  file under the cursor   %n  its name without extension
#   %p  its full path           %d  the panel's folder
#   %s  selected files (else the one under the cursor)
#   %F %N %P %D %S  the same in the other panel
#   %{Question:default}  asks and fills in the answer as it is
#   %%  a percent sign

[[item]]
key = "g"
label = "Git"

[[item.items]]
key = "s"
label = "Status"
command = "git status"

[[item.items]]
key = "l"
label = "Last 20 changes"
command = "git log --oneline --graph -20"

[[item.items]]
key = "d"
label = "File diff"
command = "git diff -- %f"

[[item]]
key = "d"
label = "Subfolder sizes"
command = "du -sh -- */ | sort -h"

[[item]]
key = "c"
label = "Compare with the file in the other panel"
command = "diff -u %p %D/%f | less"

[[item]]
key = "a"
label = "Pack selected into an archive"
command = "tar czvf %{Archive name:archive.tar.gz} %s"

[[item]]
key = "x"
label = "Unpack archive"
masks = "*.tar,*.tar.gz,*.tgz,*.tar.xz,*.tar.bz2,*.tar.zst"
command = "tar xvf %f"

[[item]]
key = "x"
label = "Unpack ZIP archive"
masks = "*.zip"
command = "unzip %f"

[[item]]
key = "h"
label = "Checksums of selected"
command = "sha256sum %s"
"#;

/// The default menu in the current language.
fn default_menu() -> &'static str {
    t!(DEFAULT_MENU, DEFAULT_MENU_EN)
}

/// A command: one line or several run one after another.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(untagged)]
enum Command {
    One(String),
    Lines(Vec<String>),
}

/// One item of the user menu.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub(super) struct UserItem {
    #[serde(default)]
    key: String,
    label: String,
    #[serde(default)]
    command: Option<Command>,
    /// Shown only when the file under the cursor matches.
    #[serde(default)]
    masks: String,
    /// A submenu.
    #[serde(default)]
    items: Vec<UserItem>,
}

impl UserItem {
    fn hotkey(&self) -> Option<char> {
        self.key.chars().next().and_then(|c| c.to_lowercase().next())
    }

    fn command(&self) -> Option<String> {
        match self.command.as_ref()? {
            Command::One(line) => Some(line.clone()),
            Command::Lines(lines) => Some(lines.join("; ")),
        }
    }
}

#[derive(Deserialize)]
struct MenuFile {
    #[serde(default, rename = "item")]
    items: Vec<UserItem>,
}

fn parse(text: &str) -> Result<Vec<UserItem>, String> {
    toml::from_str::<MenuFile>(text).map(|file| file.items).map_err(|err| {
        let message = err.message().to_string();
        match err.span().map(|span| text[..span.start.min(text.len())].lines().count().max(1)) {
            Some(line) => tf!("řádek {}: {}", "line {}: {}", line, message),
            None => message,
        }
    })
}

/// The menu from `path`, or the default one when there is no file.
fn load(path: Option<&Path>) -> Result<Vec<UserItem>, String> {
    match path.map(std::fs::read_to_string) {
        Some(Ok(text)) => parse(&text),
        Some(Err(err)) if err.kind() != std::io::ErrorKind::NotFound => Err(err.to_string()),
        _ => Ok(parse(default_menu()).unwrap_or_default()),
    }
}

/// A panel and the entry the macros mean.
#[derive(Clone, Copy)]
pub(super) struct Macros<'a> {
    pub panel: &'a Panel,
    pub entry: Option<&'a Entry>,
}

impl<'a> Macros<'a> {
    pub(super) fn of(panel: &'a Panel) -> Self {
        Self { panel, entry: panel.current() }
    }

    fn expand(&self, letter: char) -> String {
        let name = self.entry.map_or("", |e| e.display.as_str());
        match letter {
            'f' => quote(name),
            'p' => {
                quote(&self.panel.path.join(self.entry.map_or("".as_ref(), |e| e.name.as_os_str())).to_string_lossy())
            }
            'd' => quote(&self.panel.path.to_string_lossy()),
            'n' => {
                let stem = Path::new(name).file_stem().map(|s| s.to_string_lossy().into_owned());
                quote(&stem.unwrap_or_else(|| name.to_string()))
            }
            _ => {
                let names: Vec<String> = self.panel.targets().iter().map(|e| quote(&e.display)).collect();
                names.join(" ")
            }
        }
    }
}

/// Expands the macros of `template`: lower-case letters for `active`,
/// upper-case for `passive`, `%{…}` questions with `answers` in order.
pub(super) fn expand(template: &str, active: Macros<'_>, passive: Option<Macros<'_>>, answers: &[String]) -> String {
    let mut out = String::with_capacity(template.len() + 32);
    let mut answers = answers.iter();
    let mut chars = template.chars();
    while let Some(c) = chars.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some(letter @ ('f' | 'p' | 'd' | 'n' | 's')) => out.push_str(&active.expand(letter)),
            Some(letter @ ('F' | 'P' | 'D' | 'N' | 'S')) if passive.is_some() => {
                if let Some(passive) = passive {
                    out.push_str(&passive.expand(letter.to_ascii_lowercase()));
                }
            }
            Some('{') => {
                chars.by_ref().take_while(|&c| c != '}').for_each(drop);
                out.push_str(answers.next().map_or("", String::as_str));
            }
            // `%%`, and a lone `%` at the end.
            Some('%') | None => out.push('%'),
            Some(other) => {
                out.push('%');
                out.push(other);
            }
        }
    }
    out
}

/// The questions of `template`: `%{Otázka:výchozí}`.
pub(super) fn questions(template: &str) -> Vec<(String, String)> {
    let mut found = Vec::new();
    let mut chars = template.chars();
    while let Some(c) = chars.next() {
        if c != '%' {
            continue;
        }
        if chars.next() == Some('{') {
            let inner: String = chars.by_ref().take_while(|&c| c != '}').collect();
            let (question, default) = inner.split_once(':').unwrap_or((&inner, ""));
            found.push((question.trim().to_string(), default.to_string()));
        }
    }
    found
}

impl App {
    fn user_menu_path(&self) -> Option<PathBuf> {
        Some(self.config_path.as_ref()?.with_file_name("menu.toml"))
    }

    /// F2.
    pub(super) fn user_menu(&mut self) {
        match load(self.user_menu_path().as_deref()) {
            Ok(items) => {
                let layer = self.user_menu_layer(t!("Uživatelské menu", "User menu"), items, 0);
                self.layers.push(layer);
            }
            Err(message) => {
                let file = self.user_menu_path().map_or_default(|p| p.display().to_string());
                let title = t!("Uživatelské menu", "User menu");
                let layer = self.user_menu_layer(title, Vec::new(), 0);
                self.layers.push(layer);
                let lines = vec![
                    tf!("Chyba v {}", "Error in {}", file),
                    message,
                    t!("F4 soubor otevře.", "F4 opens the file.").into(),
                ];
                self.message(title, lines);
            }
        }
    }

    /// A menu of the items that fit the file under the cursor.
    fn user_menu_layer(&self, title: &str, items: Vec<UserItem>, selected: usize) -> Layer {
        let name = self.panels[self.active].current().map_or("", |e| e.display.as_str());
        let items: Vec<UserItem> = items
            .into_iter()
            .filter(|item| item.masks.trim().is_empty() || MaskSet::new(&item.masks).matches(name))
            .collect();
        let mut shown: Vec<MenuItem> = items
            .iter()
            .map(|item| {
                let key = item.hotkey().map_or_else(|| " ".to_string(), |c| c.to_string());
                let hint = if item.items.is_empty() { "" } else { "▸" };
                let entry = MenuItem::new(format!("{key}  {}", item.label), hint);
                match item.hotkey() {
                    Some(c) => entry.with_hotkey(c),
                    None => entry,
                }
            })
            .collect();
        if shown.is_empty() {
            shown.push(MenuItem::new(t!("(prázdné, F4 upraví)", "(empty, F4 edits)"), ""));
        }
        let mut menu = Menu::new(title, shown).with_selected(selected);
        menu.depth =
            u16::try_from(self.layers.iter().filter(|l| matches!(l, Layer::Menu(_, MenuPurpose::User { .. }))).count())
                .unwrap_or(0);
        Layer::Menu(menu, MenuPurpose::User { title: title.to_string(), items })
    }

    /// An item of the user menu was picked.
    pub(super) fn on_user_item(&mut self, title: &str, items: Vec<UserItem>, index: usize) -> Option<Request> {
        let item = items.get(index)?.clone();
        if !item.items.is_empty() {
            // The parent stays under the submenu, for Esc.
            let parent = self.user_menu_layer(title, items, index);
            self.layers.push(parent);
            let child = self.user_menu_layer(&item.label, item.items, 0);
            self.layers.push(child);
            return None;
        }
        let template = item.command()?;
        self.layers.retain(|l| !matches!(l, Layer::Menu(_, MenuPurpose::User { .. })));
        self.ask_or_run(template, Vec::new())
    }

    /// Asks the next question of `template`, or runs it when all are answered.
    pub(super) fn ask_or_run(&mut self, template: String, answers: Vec<String>) -> Option<Request> {
        let questions = questions(&template);
        if let Some((question, default)) = questions.get(answers.len()) {
            let dialog = InputDialog::new(t!("Uživatelské menu", "User menu"), question, default);
            self.layers.push(Layer::Input(dialog, InputPurpose::UserMenu { template, answers }));
            return None;
        }
        let active = Macros::of(&self.panels[self.active]);
        let passive = Macros::of(&self.panels[1 - self.active]);
        let command = expand(&template, active, Some(passive), &answers);
        Some(Request::Shell { command, cwd: self.shell_dir(self.active) })
    }

    /// F4 in the user menu: the file in the editor (made from the default
    /// menu first when there is none).
    pub(super) fn edit_user_menu(&mut self) -> Option<Request> {
        self.layers.retain(|l| !matches!(l, Layer::Menu(_, MenuPurpose::User { .. })));
        let Some(path) = self.user_menu_path() else {
            self.message(
                t!("Uživatelské menu", "User menu"),
                vec![t!("Není kam uložit nastavení.", "There is nowhere to save the settings.").to_string()],
            );
            return None;
        };
        if !path.exists() {
            let written = path
                .parent()
                .map_or(Ok(()), std::fs::create_dir_all)
                .and_then(|()| std::fs::write(&path, default_menu()));
            if let Err(err) = written {
                self.message(t!("Uživatelské menu", "User menu"), vec![path.display().to_string(), err.to_string()]);
                return None;
            }
        }
        self.open_editor(&path);
        None
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use nearmc_core::EntryKind;

    use super::super::Options;
    use super::super::tests::{press, screen, settle, type_text};
    use super::*;
    use crate::keys::{KeyCode, Mods};

    #[test]
    fn menu_submenus_questions_and_editing() {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("cfg/config.toml");
        std::fs::write(dir.path().join("a.txt"), "a").unwrap();
        std::fs::write(dir.path().join("b.zip"), "b").unwrap();
        let options = Options {
            left: dir.path().into(),
            right: dir.path().into(),
            config_path: Some(config.clone()),
            waker: None,
        };
        let mut app = App::new(options);
        settle(&mut app);
        super::super::tests::focus(&mut app, "a.txt");

        // Without a file: the default menu; F4 writes it and edits it.
        press(&mut app, KeyCode::F(2), Mods::NONE);
        let text = screen(&mut app);
        assert!(text.contains("Uživatelské menu") && text.contains("g  Git"), "{text}");
        assert!(!text.contains("Rozbalit archiv ZIP"), "masks hide what does not fit a.txt");
        let menu_file = dir.path().join("cfg/menu.toml");
        let request = press(&mut app, KeyCode::F(4), Mods::NONE).request;
        assert_eq!(request, None);
        assert!(matches!(app.layers.as_slice(), [Layer::Editor(ed)] if ed.path() == menu_file));
        assert_eq!(std::fs::read_to_string(&menu_file).unwrap(), DEFAULT_MENU);
        press(&mut app, KeyCode::Esc, Mods::NONE);
        assert!(app.layers.is_empty());

        std::fs::write(
            &menu_file,
            "[[item]]\nkey = \"k\"\nlabel = \"Kopie\"\ncommand = \"cp %f %{Kam:zaloha}\"\n\n\
             [[item]]\nkey = \"s\"\nlabel = \"Sub\"\n[[item.items]]\nkey = \"e\"\nlabel = \"Echo\"\ncommand = [\"echo %d\", \"ls\"]\n",
        )
        .unwrap();
        press(&mut app, KeyCode::F(2), Mods::NONE);
        press(&mut app, KeyCode::Char('s'), Mods::NONE);
        assert_eq!(app.layers.len(), 2, "the submenu is over its parent");
        press(&mut app, KeyCode::Esc, Mods::NONE);
        assert_eq!(app.layers.len(), 1);
        press(&mut app, KeyCode::Char('s'), Mods::NONE);
        let request = press(&mut app, KeyCode::Char('e'), Mods::NONE).request;
        let cwd = dir.path().to_path_buf();
        let shown = quote(&cwd.to_string_lossy());
        assert_eq!(request, Some(Request::Shell { command: format!("echo {shown}; ls"), cwd: cwd.clone() }));
        assert!(app.layers.is_empty());

        // A question first, with its default.
        press(&mut app, KeyCode::F(2), Mods::NONE);
        press(&mut app, KeyCode::Char('k'), Mods::NONE);
        assert!(screen(&mut app).contains("Kam"));
        press(&mut app, KeyCode::End, Mods::NONE);
        type_text(&mut app, "/jinam");
        let request = press(&mut app, KeyCode::Enter, Mods::NONE).request;
        assert_eq!(request, Some(Request::Shell { command: "cp a.txt zaloha/jinam".into(), cwd }));

        // A broken file says where.
        std::fs::write(&menu_file, "[[item]]\nlabel = 5\n").unwrap();
        press(&mut app, KeyCode::F(2), Mods::NONE);
        assert!(screen(&mut app).contains("řádek 2"));
    }

    #[test]
    fn the_default_menu_parses() {
        let items = parse(DEFAULT_MENU).unwrap();
        assert_eq!(items[0].label, "Git");
        assert_eq!(items[0].items.len(), 3);
        assert!(items.iter().any(|i| i.masks == "*.zip"));
        assert_eq!(parse("[[item]]\nlabel = 5").unwrap_err(), "řádek 2: invalid type: integer `5`, expected a string");
        let lines = parse("[[item]]\nlabel = \"x\"\ncommand = [\"a\", \"b\"]").unwrap();
        assert_eq!(lines[0].command().as_deref(), Some("a; b"));
    }

    #[test]
    fn macros_and_questions() {
        let mut left = Panel::new(PathBuf::from("/a"));
        let raw = vec![Entry::new("my file.txt", EntryKind::File), Entry::new("b.rs", EntryKind::File)];
        left.set_listing(PathBuf::from("/a"), raw, Some("my file.txt".into()));
        let mut right = Panel::new(PathBuf::from("/b c"));
        right.set_listing(
            PathBuf::from("/b c"),
            vec![Entry::new("x.tar.gz", EntryKind::File)],
            Some("x.tar.gz".into()),
        );
        let template = "cp %f %D/%{Nové jméno:kopie.txt} && echo %n %p %F %N 100%% %{Jiné}";
        assert_eq!(questions(template), [("Nové jméno".into(), "kopie.txt".into()), ("Jiné".into(), String::new())]);
        let answers = ["nové.txt".to_string()];
        let out = expand(template, Macros::of(&left), Some(Macros::of(&right)), &answers);
        let full = quote(&PathBuf::from("/a").join("my file.txt").to_string_lossy());
        assert_eq!(out, format!("cp 'my file.txt' '/b c'/nové.txt && echo 'my file' {full} x.tar.gz x.tar 100% "));
        left.toggle_current();
        left.set_cursor(1);
        left.toggle_current();
        assert_eq!(expand("rm %s", Macros::of(&left), None, &[]), "rm b.rs 'my file.txt'");
        assert_eq!(expand("%F", Macros::of(&left), None, &[]), "%F", "nothing to expand without the other panel");
    }
}
