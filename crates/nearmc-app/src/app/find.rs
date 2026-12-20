//! Alt+F7: the search dialog, the results window (filled while the search
//! runs) and the temporary panel the results can go to.

use std::ffi::OsString;
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime};

use nearmc_core::format::{self, plural};
use nearmc_core::{t, tf};
use nearmc_find::{ContentQuery, Criteria, Encodings, Hit, Matcher, Search, parse_size, parse_time};
use nearmc_ui::dialog::{ListDialog, MenuItem};
use nearmc_ui::panel as panel_ui;
use nearmc_ui::{Check, Form};
use nearmc_vfs::local;
use nearmc_viewer::Query;
use nearmc_viewer::encoding::ALL;

use super::{App, FormPurpose, Layer, Request};
use crate::keys::{Key, KeyCode};

/// Encodings of the dialog's radio buttons after "automatic" and "all".
const ENCODINGS: [&str; 3] = ["UTF-8", "Windows-1250", "UTF-16 LE"];

const BUTTONS: [&str; 5] = ["Pře&jít", "&Zobrazit", "&Panel", "&Nové hledání", "&Stop"];
const BUTTONS_EN: [&str; 5] = ["&Go to", "&View", "&Panel", "&New search", "&Stop"];
const STOP: usize = 4;
const CLOSE: &str = "Za&vřít";
const CLOSE_EN: &str = "&Close";

/// The buttons of the results window in the current language.
fn buttons() -> [&'static str; 5] {
    t!(BUTTONS, BUTTONS_EN)
}

fn close() -> &'static str {
    t!(CLOSE, CLOSE_EN)
}

/// Width of the labels before the inputs of the search dialog.
const W: usize = 18;

/// How often the counters in the results window move.
const STATUS_EVERY: Duration = Duration::from_millis(150);

/// Choices of the search dialog, kept for the next time.
#[derive(Clone, Debug)]
#[allow(clippy::struct_excessive_bools, reason = "the check boxes of the dialog")]
pub(super) struct FindDefaults {
    masks: String,
    text: String,
    case_sensitive: bool,
    whole_words: bool,
    regex: bool,
    hex: bool,
    encoding: usize,
    recursive: bool,
    gitignore: bool,
    hidden: bool,
    follow: bool,
    dirs: bool,
    min_size: String,
    max_size: String,
    newer: String,
    older: String,
}

impl Default for FindDefaults {
    fn default() -> Self {
        Self {
            masks: "*".to_string(),
            text: String::new(),
            case_sensitive: false,
            whole_words: false,
            regex: false,
            hex: false,
            encoding: 0,
            recursive: true,
            gitignore: true,
            hidden: true,
            follow: false,
            dirs: false,
            min_size: String::new(),
            max_size: String::new(),
            newer: String::new(),
            older: String::new(),
        }
    }
}

/// The results window.
pub(super) struct FindView {
    list: ListDialog,
    search: Search,
    root: PathBuf,
    hits: Vec<Hit>,
    /// What the viewer searches for next (Shift+F7); none for a regex.
    query: Option<Query>,
    hex: bool,
    /// What was searched for, for titles.
    what: String,
    status_at: Instant,
}

impl FindView {
    pub(super) fn render(&mut self, buf: &mut nearmc_ui::Buffer, area: nearmc_ui::Rect, theme: &nearmc_ui::Theme) {
        self.list.render(buf, area, theme);
    }
}

/// Remembers `text` in `history` (most recent last, no duplicates).
fn remember(history: &mut Vec<String>, text: &str) {
    if text.trim().is_empty() {
        return;
    }
    history.retain(|t| t != text);
    history.push(text.to_string());
    if history.len() > 30 {
        history.remove(0);
    }
}

/// Seconds with a decimal comma (a point in English).
fn seconds(duration: Duration) -> String {
    let text = format!("{:.1} s", duration.as_secs_f64());
    t!(text.replace('.', ","), text)
}

impl App {
    /// Alt+F7: the search dialog.
    pub(super) fn find_form(&mut self) {
        if self.refuse_on_server(
            self.active,
            t!("Hledat soubory na serveru zatím neumím.", "Finding files on a server is not supported yet."),
        ) {
            return;
        }
        let d = self.find_defaults.clone();
        let root = self.panels[self.active].path.to_string_lossy().into_owned();
        let check = Check::from_bool;
        let form = Form::new(t!("Hledat soubory", "Find file"))
            .row(|r| {
                r.label_w(t!("&Maska souborů:", "File &masks:"), W).input("masks", &d.masks, self.mask_history.clone())
            })
            .row(|r| {
                r.label_w(t!("Obsahující &text:", "Containing &text:"), W).input(
                    "text",
                    &d.text,
                    self.search_history.clone(),
                )
            })
            .row(|r| {
                r.check("case", t!("Rozlišovat &velikost", "Cas&e sensitive"), check(d.case_sensitive))
                    .check("words", t!("&Celá slova", "&Whole words"), check(d.whole_words))
                    .check("regex", t!("&Regulární výraz", "&Regular expression"), check(d.regex))
                    .check("hex", "He&x", check(d.hex))
            })
            .text(t!("Kódování textu:", "Text encoding:"))
            .radios(
                0,
                t!(
                    &["&Automaticky", "Vš&echna", "&UTF-8", "&Windows-1250", "UTF-1&6 LE"],
                    &["&Automatic", "A&ll", "&UTF-8", "Windows-125&0", "UTF-1&6 LE"]
                ),
                d.encoding,
            )
            .separator()
            .row(|r| r.label_w(t!("&Kde hledat:", "Search &in:"), W).input("root", &root, self.root_history.clone()))
            .row(|r| {
                r.check("recursive", t!("Včetně &podadresářů", "Include su&bfolders"), check(d.recursive))
                    .check("gitignore", t!("Podle .&gitignore", "By .&gitignore"), check(d.gitignore))
                    .check("hidden", t!("&Skryté soubory", "&Hidden files"), check(d.hidden))
            })
            .row(|r| {
                r.check("follow", t!("&Následovat odkazy", "Follow lin&ks"), check(d.follow)).check(
                    "dirs",
                    t!("Hledat i a&dresáře", "Find fol&ders too"),
                    check(d.dirs),
                )
            })
            .separator()
            .row(|r| {
                r.label_w(t!("Ve&likost od", "Si&ze from"), 13)
                    .input_w("min", &d.min_size, Vec::new(), 12)
                    .label(t!("do", "to"))
                    .input_w("max", &d.max_size, Vec::new(), 12)
                    .label("(10K, 5M, 1G)")
            })
            .row(|r| {
                r.label_w(t!("Změněno &od", "Date fr&om"), 13)
                    .input_w("newer", &d.newer, Vec::new(), 12)
                    .label(t!("do", "to"))
                    .input_w("older", &d.older, Vec::new(), 12)
                    .label("(1.12.2026, 7d)")
            })
            .separator()
            .buttons(t!(&["&Hledat", "&Zrušit"], &["&Find", "&Cancel"]), 0);
        self.layers.push(Layer::Form(form, FormPurpose::Find));
    }

    /// The search dialog was confirmed.
    pub(super) fn on_find_form(&mut self, form: &Form) {
        let on = |key: &str| form.check_of(key).is_on();
        let d = FindDefaults {
            masks: form.text_of("masks").trim().to_string(),
            text: form.text_of("text"),
            case_sensitive: on("case"),
            whole_words: on("words"),
            regex: on("regex"),
            hex: on("hex"),
            encoding: form.radio_of(0),
            recursive: on("recursive"),
            gitignore: on("gitignore"),
            hidden: on("hidden"),
            follow: on("follow"),
            dirs: on("dirs"),
            min_size: form.text_of("min"),
            max_size: form.text_of("max"),
            newer: form.text_of("newer"),
            older: form.text_of("older"),
        };
        let root_text = form.text_of("root");
        remember(&mut self.mask_history, &d.masks);
        remember(&mut self.search_history, &d.text);
        remember(&mut self.root_history, &root_text);
        self.find_defaults = d.clone();
        match self.find_criteria(&d, &root_text) {
            Ok((criteria, matcher)) => self.start_find(&d, criteria, matcher),
            Err(message) => {
                // Back to the dialog, with the reason on top.
                self.find_form();
                self.message(t!("Hledat soubory", "Find file"), vec![message]);
            }
        }
    }

    fn find_criteria(&self, d: &FindDefaults, root_text: &str) -> Result<(Criteria, Option<Matcher>), String> {
        let root =
            if root_text.trim().is_empty() { self.panels[self.active].path.clone() } else { self.resolve(root_text) };
        if !root.is_dir() {
            return Err(tf!("Adresář {} neexistuje", "Folder {} does not exist", root.display()));
        }
        let min_size = parse_size(&d.min_size)?;
        let max_size = parse_size(&d.max_size)?;
        if let (Some(min), Some(max)) = (min_size, max_size)
            && min > max
        {
            return Err(t!("Velikost „od“ je větší než „do“", "Size “from” is larger than “to”").to_string());
        }
        let now = SystemTime::now();
        let newer_than = parse_time(&d.newer, false, now)?;
        let older_than = parse_time(&d.older, true, now)?;
        let content = (!d.text.is_empty()).then(|| {
            let encodings = match d.encoding {
                0 => Encodings::Auto,
                1 => Encodings::All,
                n => ENCODINGS
                    .get(n - 2)
                    .and_then(|name| ALL.iter().find(|e| e.name() == *name))
                    .map_or(Encodings::Auto, |&e| Encodings::One(e)),
            };
            let query = Query {
                text: d.text.clone(),
                hex: d.hex,
                case_sensitive: d.case_sensitive,
                whole_words: d.whole_words,
                backward: false,
            };
            ContentQuery { query, regex: d.regex, encodings }
        });
        let matcher = content.as_ref().map(Matcher::new).transpose()?;
        let criteria = Criteria {
            root,
            masks: d.masks.clone(),
            content,
            min_size,
            max_size,
            newer_than,
            older_than,
            recursive: d.recursive,
            gitignore: d.gitignore,
            hidden: d.hidden,
            follow_links: d.follow,
            dirs: d.dirs,
        };
        Ok((criteria, matcher))
    }

    fn start_find(&mut self, d: &FindDefaults, criteria: Criteria, matcher: Option<Matcher>) {
        let masks = if d.masks.is_empty() { "*" } else { d.masks.as_str() };
        let what =
            if d.text.is_empty() { masks.to_string() } else { tf!("„{}“ v {}", "“{}” in {}", d.text, masks) };
        let root = criteria.root.clone();
        let place = panel_ui::display_path(&root, self.home.as_deref());
        let list = ListDialog::new(&tf!("Hledání {} · {}", "Search {} · {}", what, place), &buttons());
        let query = criteria.content.as_ref().filter(|c| !c.regex).map(|c| c.query.clone());
        let search = Search::start(criteria, matcher);
        let mut view =
            FindView { list, search, root, hits: Vec::new(), query, hex: d.hex, what, status_at: Instant::now() };
        find_status(&mut view, self.home.as_deref());
        self.layers.push(Layer::Find(Box::new(view)));
    }

    /// Takes new hits into the results windows; true when they changed.
    pub(super) fn poll_find(&mut self) -> bool {
        let home = self.home.as_deref();
        let mut changed = false;
        for layer in &mut self.layers {
            let Layer::Find(view) = layer else { continue };
            let hits = view.search.take_hits();
            let ending = view.search.is_done() && view.list.buttons[STOP] != close();
            let due = !view.search.is_done() && view.status_at.elapsed() >= STATUS_EVERY;
            if hits.is_empty() && !ending && !due {
                continue;
            }
            for hit in hits {
                view.list.items.push(hit_item(&view.root, &hit, view.hex));
                view.hits.push(hit);
            }
            find_status(view, home);
            changed = true;
        }
        changed
    }

    /// When the counters of a running search should move next.
    pub(super) fn find_due(&self) -> Option<Instant> {
        self.layers.iter().find_map(|l| match l {
            Layer::Find(view) if !view.search.is_done() => Some(view.status_at + STATUS_EVERY),
            _ => None,
        })
    }

    /// Keys in the results window.
    pub(super) fn find_key(&mut self, key: Key) -> Option<Request> {
        let Some(Layer::Find(view)) = self.layers.last_mut() else { return None };
        let list = &mut view.list;
        let action = match key.code {
            KeyCode::Esc => {
                self.layers.pop();
                return None;
            }
            KeyCode::Up => {
                list.move_by(-1);
                None
            }
            KeyCode::Down => {
                list.move_by(1);
                None
            }
            KeyCode::PageUp => {
                list.page_up();
                None
            }
            KeyCode::PageDown => {
                list.page_down();
                None
            }
            KeyCode::Home => {
                list.home();
                None
            }
            KeyCode::End => {
                list.end();
                None
            }
            KeyCode::Tab => {
                list.cycle(true);
                None
            }
            KeyCode::BackTab => {
                list.cycle(false);
                None
            }
            KeyCode::Left | KeyCode::Right => {
                list.sideways(key.code == KeyCode::Right);
                None
            }
            KeyCode::Enter => Some(list.focus.unwrap_or(0)),
            KeyCode::F(3) => Some(1),
            KeyCode::F(4) => return self.find_edit(),
            KeyCode::Char(c) if !key.mods.ctrl => list.hotkey(c),
            _ => None,
        };
        match action {
            Some(0) => self.find_go(),
            Some(1) => self.find_view(),
            Some(2) => self.find_panel(),
            Some(3) => {
                self.layers.pop();
                self.find_form();
            }
            Some(STOP) => {
                if let Some(Layer::Find(view)) = self.layers.last_mut() {
                    if view.search.is_done() {
                        self.layers.pop();
                    } else {
                        view.search.cancel();
                    }
                }
            }
            _ => {}
        }
        None
    }

    fn selected_hit(&self) -> Option<&Hit> {
        match self.layers.last() {
            Some(Layer::Find(view)) => view.hits.get(view.list.selected),
            _ => None,
        }
    }

    /// "Go to": the panel moves to the hit, the cursor onto it.
    fn find_go(&mut self) {
        let Some(hit) = self.selected_hit() else { return };
        let (Some(dir), Some(name)) = (hit.path.parent(), hit.path.file_name()) else { return };
        let (dir, name) = (dir.to_path_buf(), name.to_os_string());
        self.layers.pop();
        self.load(self.active, dir, Some(name));
    }

    /// F3: the viewer, at the match.
    fn find_view(&mut self) {
        let Some(hit) = self.selected_hit().cloned() else { return };
        if hit.dir {
            self.find_go();
            return;
        }
        let query = match self.layers.last() {
            Some(Layer::Find(view)) => view.query.clone(),
            _ => None,
        };
        self.open_viewer(&hit.path);
        if let (Some(found), Some(viewer)) = (&hit.found, self.viewer_mut()) {
            if viewer.encoding() != found.encoding {
                viewer.set_encoding(found.encoding);
            }
            viewer.show_match(found.offset, found.offset + found.len);
            if let Some(query) = query {
                viewer.set_last_query(query);
            }
        }
    }

    /// F4: the editor.
    fn find_edit(&mut self) -> Option<Request> {
        let path = self.selected_hit().filter(|h| !h.dir)?.path.clone();
        self.open_editor(&path);
        None
    }

    /// "Panel": the results become a temporary panel.
    fn find_panel(&mut self) {
        let Some(Layer::Find(view)) = self.layers.pop() else { return };
        view.search.cancel();
        let root = view.root.clone();
        let mut names: Vec<OsString> = view
            .hits
            .iter()
            .filter_map(|h| h.path.strip_prefix(&root).ok())
            .map(|p| p.as_os_str().to_os_string())
            .collect();
        names.sort();
        names.dedup();
        let entries = local::stat_all(&root, names.iter().map(OsString::as_os_str));
        let side = self.active;
        // A listing on its way is not wanted any more.
        self.seq[side] += 1;
        self.changed[side] = None;
        self.watcher.watch(side, &root);
        self.panels[side].set_temporary(root, entries, tf!("Nalezeno · {}", "Found · {}", view.what));
    }
}

/// A results line: the path below the root, the found line (or the size
/// and date) after it.
fn hit_item(root: &std::path::Path, hit: &Hit, hex: bool) -> MenuItem {
    let relative = hit.path.strip_prefix(root).unwrap_or(&hit.path).to_string_lossy();
    let label = if hit.dir { format!("{relative}{}", std::path::MAIN_SEPARATOR) } else { relative.into_owned() };
    let detail = match &hit.found {
        Some(found) if hex => format!("0x{:X}", found.offset),
        Some(found) => format!("{:>3}: {}", found.line, found.snippet),
        None => {
            let (date, time) = format::date_time(hit.modified);
            if hit.dir { format!("{date} {time}") } else { format!("{}  {date} {time}", format::size_short(hit.size)) }
        }
    };
    MenuItem::new(label, detail)
}

/// The status lines and the stop/close button of a results window.
fn find_status(view: &mut FindView, home: Option<&std::path::Path>) {
    let search = &view.search;
    let done = search.is_done();
    let first = if !done {
        let current = search.current();
        let place = if current.as_os_str().is_empty() { view.root.clone() } else { current };
        tf!("Hledám v {}", "Searching in {}", panel_ui::display_path(&place, home))
    } else if search.is_cancelled() {
        tf!("Zastaveno po {}.", "Stopped after {}.", seconds(search.elapsed()))
    } else {
        tf!("Hotovo za {}.", "Done in {}.", seconds(search.elapsed()))
    };
    let files = usize::try_from(search.files()).unwrap_or(usize::MAX);
    let noun = t!(plural(files, "soubor", "soubory", "souborů"), if files == 1 { "file" } else { "files" });
    let mut second = tf!("Prohledáno {} {}", "Searched {} {}", files, noun);
    if search.bytes() > 0 {
        second.push_str(&tf!(" · přečteno {}", " · read {}", format::size_short(search.bytes())));
    }
    second.push_str(&tf!(" · nalezeno {}", " · found {}", view.hits.len()));
    if search.errors() > 0 {
        second.push_str(&tf!(" · nečitelné: {}", " · unreadable: {}", search.errors()));
    }
    view.list.status = vec![first, second];
    view.list.empty =
        if done { t!("Nic nenalezeno", "Nothing found") } else { t!("Hledám…", "Searching…") }.to_string();
    view.list.buttons[STOP] = if done { close() } else { buttons()[STOP] }.to_string();
    view.status_at = Instant::now();
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::thread;

    use super::super::tests::{app_in, press, screen, settle, type_text};
    use super::*;
    use crate::keys::Mods;

    /// Waits for the search of the top results window.
    fn finish(app: &mut App) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            app.poll();
            match app.layers.last() {
                Some(Layer::Find(view)) if view.search.is_done() && view.list.buttons[STOP] == CLOSE => return,
                Some(Layer::Find(_)) => thread::sleep(Duration::from_millis(5)),
                _ => panic!("no results window"),
            }
        }
        panic!("the search did not end");
    }

    /// `/` between path components on every system.
    fn slashes(path: &str) -> String {
        path.replace('\\', "/")
    }

    fn panel_names(app: &App) -> Vec<String> {
        app.panels[app.active].entries().iter().map(|e| slashes(&e.display)).collect()
    }

    fn found(app: &App) -> Vec<String> {
        let Some(Layer::Find(view)) = app.layers.last() else { return Vec::new() };
        let mut names: Vec<String> = view.list.items.iter().map(|i| slashes(&i.label)).collect();
        names.sort();
        names
    }

    #[test]
    fn search_view_and_temporary_panel() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir_all(root.join(".git")).unwrap();
        fs::create_dir_all(root.join("src")).unwrap();
        fs::create_dir_all(root.join("target")).unwrap();
        fs::write(root.join(".gitignore"), "target/\n").unwrap();
        fs::write(root.join("src/main.rs"), "fn main() {}\n// TODO: víc\n").unwrap();
        fs::write(root.join("src/lib.rs"), "pub fn x() {}\n").unwrap();
        fs::write(root.join("notes.txt"), "todo list\n").unwrap();
        fs::write(root.join("target/out.txt"), "TODO\n").unwrap();
        let mut app = app_in(root);

        press(&mut app, KeyCode::F(7), Mods::ALT);
        press(&mut app, KeyCode::Tab, Mods::NONE);
        type_text(&mut app, "TODO");
        press(&mut app, KeyCode::Enter, Mods::NONE);
        finish(&mut app);
        assert_eq!(found(&app), ["notes.txt", "src/main.rs"], ".gitignore hides target/");
        let text = screen(&mut app);
        assert!(text.contains("2: // TODO: víc") && text.contains("nalezeno 2"), "{text}");

        // F3: the viewer at the match; Esc back to the results.
        let index = |app: &App| match app.layers.last() {
            Some(Layer::Find(view)) => view.hits.iter().position(|h| h.path.ends_with("src/main.rs")).unwrap(),
            _ => panic!("no results"),
        };
        let at = index(&app);
        if let Some(Layer::Find(view)) = app.layers.last_mut() {
            view.list.selected = at;
        }
        press(&mut app, KeyCode::F(3), Mods::NONE);
        let Some(Layer::Viewer(viewer)) = app.layers.last() else { panic!("no viewer") };
        assert_eq!(viewer.found(), Some((16, 20)));
        assert_eq!(viewer.last_query().map(|q| q.text.as_str()), Some("TODO"));
        press(&mut app, KeyCode::Esc, Mods::NONE);
        assert!(matches!(app.layers.last(), Some(Layer::Find(_))));

        // A search for names, case sensitive and with the size.
        press(&mut app, KeyCode::Char('n'), Mods::NONE);
        let Some(Layer::Form(form, FormPurpose::Find)) = app.layers.last_mut() else { panic!("no dialog") };
        assert_eq!(form.text_of("text"), "TODO", "the dialog remembers");
        form.field_mut().unwrap().clear();
        type_text(&mut app, "*.rs");
        press(&mut app, KeyCode::Tab, Mods::NONE);
        press(&mut app, KeyCode::Char('y'), Mods::CTRL);
        press(&mut app, KeyCode::Enter, Mods::NONE);
        finish(&mut app);
        assert_eq!(found(&app), ["src/lib.rs", "src/main.rs"]);

        // Into a temporary panel; `..` goes back to the directory.
        press(&mut app, KeyCode::Char('p'), Mods::NONE);
        assert!(app.layers.is_empty());
        let panel = &app.panels[app.active];
        assert!(panel.temporary.as_deref().is_some_and(|t| t.starts_with("Nalezeno")));
        assert_eq!(panel_names(&app), ["..", "src/lib.rs", "src/main.rs"]);
        assert!(screen(&mut app).contains("Nalezeno · *.rs"));
        fs::remove_file(root.join("src/lib.rs")).unwrap();
        press(&mut app, KeyCode::Char('r'), Mods::CTRL);
        settle(&mut app);
        let deadline = Instant::now() + Duration::from_secs(5);
        while panel_names(&app).len() != 2 && Instant::now() < deadline {
            app.poll();
            thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(panel_names(&app), ["..", "src/main.rs"], "a refresh drops what is gone");
        press(&mut app, KeyCode::Home, Mods::NONE);
        press(&mut app, KeyCode::Enter, Mods::NONE);
        settle(&mut app);
        let panel = &app.panels[app.active];
        assert_eq!((panel.temporary.as_deref(), panel.path.as_path()), (None, root));
        assert!(panel.entries().iter().any(|e| e.display == "src"));
    }

    #[test]
    fn bad_input_reopens_the_dialog() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = app_in(dir.path());
        press(&mut app, KeyCode::F(7), Mods::ALT);
        // Down to "Velikost od" (Alt+L).
        press(&mut app, KeyCode::Char('l'), Mods::ALT);
        type_text(&mut app, "hodně");
        press(&mut app, KeyCode::Enter, Mods::NONE);
        assert!(matches!(app.layers.first(), Some(Layer::Form(_, FormPurpose::Find))));
        assert!(screen(&mut app).contains("není velikost"));
        press(&mut app, KeyCode::Esc, Mods::NONE);
        let Some(Layer::Form(form, _)) = app.layers.last() else { panic!("no dialog") };
        assert_eq!(form.text_of("min"), "hodně", "what was typed stays");
    }
}
