//! State of one file panel: listing, cursor, scroll, selection and the
//! quick-search lookup.

use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

use crate::entry::Entry;
use crate::glob::{self, MaskSet};
use crate::sort::{self, SortKey, SortMode};
use crate::view::{DEFAULT_VIEW, PluginCode};

/// Totals for the panel footer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Totals {
    pub files: usize,
    pub dirs: usize,
    pub bytes: u64,
}

#[derive(Clone, Debug)]
pub struct Panel {
    pub path: PathBuf,
    /// Everything the file system returned (no `..`).
    raw: Vec<Entry>,
    /// What is shown: filtered, sorted, `..` first.
    entries: Vec<Entry>,
    pub cursor: usize,
    /// First visible entry.
    pub top: usize,
    /// Selected names (kept by name, so a refresh keeps the selection).
    pub selection: HashSet<OsString>,
    pub sort: SortMode,
    pub show_hidden: bool,
    /// Index of the view mode (0 = Ctrl+1 … 9 = Ctrl+0).
    pub view: usize,
    /// Stripes of the view mode (several columns of entries side by side).
    pub stripes: usize,
    /// FAR panel filter (mask list); empty = everything.
    filter: String,
    filter_set: MaskSet,
    /// Visited directories, oldest first.
    pub history: Vec<PathBuf>,
    /// A listing is being read in the background.
    pub loading: bool,
    /// Rows per column of the list, set by the renderer (navigation needs it).
    pub page_rows: usize,
    /// Measured directory sizes (F3), kept while the panel stays here.
    dir_sizes: HashMap<OsString, u64>,
    /// A temporary panel (search results) and its title: entries are paths
    /// relative to `path`, from anywhere below it.
    pub temporary: Option<String>,
    /// Plugin columns: header, alignment and values for one directory.
    plugin_columns: HashMap<PluginCode, PluginColumn>,
}

/// What a plugin column shows in a panel.
#[derive(Clone, Debug, Default)]
pub struct PluginColumn {
    pub header: String,
    pub right_aligned: bool,
    /// The directory the values belong to.
    pub dir: PathBuf,
    /// Values by entry name.
    pub values: HashMap<OsString, String>,
}

impl Panel {
    /// Stores what a plugin column shows here.
    pub fn set_plugin_column(&mut self, code: PluginCode, column: PluginColumn) {
        self.plugin_columns.insert(code, column);
    }

    /// The plugin column `code`, if known.
    #[must_use]
    pub fn plugin_column(&self, code: PluginCode) -> Option<&PluginColumn> {
        self.plugin_columns.get(&code)
    }

    /// The value of plugin column `code` for `entry`, when it belongs to
    /// the directory shown now.
    #[must_use]
    pub fn plugin_value(&self, code: PluginCode, entry: &Entry) -> Option<&str> {
        let column = self.plugin_columns.get(&code)?;
        (column.dir == self.path).then(|| column.values.get(&entry.name).map(String::as_str))?
    }

    #[must_use]
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            raw: Vec::new(),
            entries: Vec::new(),
            cursor: 0,
            top: 0,
            selection: HashSet::new(),
            sort: SortMode::default(),
            show_hidden: true,
            view: DEFAULT_VIEW,
            stripes: 1,
            filter: String::new(),
            filter_set: MaskSet::default(),
            history: Vec::new(),
            loading: false,
            page_rows: 20,
            dir_sizes: HashMap::new(),
            temporary: None,
            plugin_columns: HashMap::new(),
        }
    }

    #[must_use]
    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    #[must_use]
    pub fn current(&self) -> Option<&Entry> {
        self.entries.get(self.cursor)
    }

    /// Name of the entry under the cursor (not for `..`).
    #[must_use]
    pub fn current_name(&self) -> Option<&OsStr> {
        self.current().filter(|e| !e.is_parent()).map(|e| e.name.as_os_str())
    }

    /// Full path of the entry under the cursor (`..` resolves to the parent).
    #[must_use]
    pub fn current_path(&self) -> Option<PathBuf> {
        let entry = self.current()?;
        if !entry.is_parent() {
            Some(self.path.join(&entry.name))
        } else if self.temporary.is_some() {
            // `..` of a temporary panel leads back to its directory.
            Some(self.path.clone())
        } else {
            self.path.parent().map(Path::to_path_buf)
        }
    }

    /// Installs a fresh listing of `path`. The cursor goes to `focus` if
    /// given, otherwise stays on the same name when the directory did not
    /// change, otherwise to the top.
    pub fn set_listing(&mut self, path: PathBuf, raw: Vec<Entry>, focus: Option<OsString>) {
        // Leaving a temporary panel is a move even into its own directory.
        let same_dir = path == self.path && self.temporary.take().is_none();
        let focus = focus.or_else(|| if same_dir { self.current().map(|e| e.name.clone()) } else { None });
        if !same_dir {
            // Nothing of the old listing carries over to another directory.
            self.selection.clear();
            self.dir_sizes.clear();
            self.entries.clear();
            self.cursor = 0;
            self.top = 0;
        }
        self.path = path;
        self.raw = raw;
        self.loading = false;
        let names: HashSet<&OsString> = self.raw.iter().map(|e| &e.name).collect();
        self.selection.retain(|n| names.contains(n));
        self.rebuild(focus.as_deref());
    }

    /// Makes this a temporary panel of `entries` (named by their paths
    /// relative to `root`), titled `title`.
    pub fn set_temporary(&mut self, root: PathBuf, entries: Vec<Entry>, title: String) {
        self.selection.clear();
        self.dir_sizes.clear();
        self.entries.clear();
        self.cursor = 0;
        self.top = 0;
        self.path = root;
        self.raw = entries;
        self.loading = false;
        self.temporary = Some(title);
        self.rebuild(None);
    }

    /// Fresh metadata of a temporary panel's entries (gone ones left out).
    pub fn refresh_temporary(&mut self, entries: Vec<Entry>, focus: Option<&OsStr>) {
        self.raw = entries;
        self.loading = false;
        let names: HashSet<&OsString> = self.raw.iter().map(|e| &e.name).collect();
        self.selection.retain(|n| names.contains(n));
        self.rebuild(focus);
    }

    /// Names of everything listed (also what the filter hides).
    pub fn listed_names(&self) -> impl Iterator<Item = &OsString> {
        self.raw.iter().map(|e| &e.name)
    }

    /// Re-filters and re-sorts `raw`, keeping the cursor on `focus` (or the
    /// current name), or at the same index if that name is gone.
    fn rebuild(&mut self, focus: Option<&OsStr>) {
        let keep = focus.map(OsStr::to_os_string).or_else(|| self.current().map(|e| e.name.clone()));
        let old_cursor = self.cursor;
        let mut entries: Vec<Entry> = self
            .raw
            .iter()
            .filter(|e| self.show_hidden || !e.is_hidden())
            // Directories stay visible so one can still navigate.
            .filter(|e| e.is_dir_like() || self.filter_set.matches(&e.display))
            .cloned()
            .map(|mut e| {
                e.dir_size = self.dir_sizes.get(&e.name).copied();
                e
            })
            .collect();
        if self.path.parent().is_some() || self.temporary.is_some() {
            entries.push(Entry::parent());
        }
        sort::sort_entries(&mut entries, self.sort);
        self.entries = entries;
        // What is not shown cannot stay selected (operations would miss it).
        if !self.selection.is_empty() {
            let visible: HashSet<&OsString> = self.entries.iter().map(|e| &e.name).collect();
            self.selection.retain(|n| visible.contains(n));
        }
        self.cursor = keep
            .and_then(|name| self.entries.iter().position(|e| e.name == name))
            .unwrap_or_else(|| old_cursor.min(self.entries.len().saturating_sub(1)));
        self.clamp();
    }

    /// Remembers measured sizes of directories in this panel (by name).
    pub fn set_dir_sizes(&mut self, sizes: impl IntoIterator<Item = (OsString, u64)>) {
        self.dir_sizes.extend(sizes);
        self.rebuild(None);
    }

    /// Ctrl+F3…F7: the same key again reverses the order.
    pub fn set_sort(&mut self, key: SortKey) {
        if self.sort.key == key {
            self.sort.reverse = !self.sort.reverse;
        } else {
            self.sort = SortMode { key, reverse: false };
        }
        self.rebuild(None);
    }

    pub fn set_show_hidden(&mut self, show: bool) {
        if self.show_hidden != show {
            self.show_hidden = show;
            self.rebuild(None);
        }
    }

    pub fn set_view(&mut self, view: usize, stripes: usize) {
        self.view = view;
        self.stripes = stripes.max(1);
        self.clamp();
    }

    #[must_use]
    pub fn filter(&self) -> &str {
        &self.filter
    }

    /// Sets the panel filter (FAR mask list, `|` starts exclusions).
    pub fn set_filter(&mut self, masks: &str) {
        let masks = masks.trim();
        if masks != self.filter {
            masks.clone_into(&mut self.filter);
            self.filter_set = MaskSet::new(masks);
            self.rebuild(None);
        }
    }

    fn clamp(&mut self) {
        let len = self.entries.len();
        self.cursor = self.cursor.min(len.saturating_sub(1));
        self.top = self.top.min(self.cursor);
    }

    /// Items that fit on screen at once.
    #[must_use]
    pub fn capacity(&self) -> usize {
        (self.page_rows * self.stripes).max(1)
    }

    /// Scrolls so the cursor is visible.
    pub fn ensure_visible(&mut self) {
        let capacity = self.capacity();
        if self.cursor < self.top {
            self.top = self.cursor;
        } else if self.cursor >= self.top + capacity {
            self.top = self.cursor + 1 - capacity;
        }
        // Do not leave empty space at the end when there is more above.
        let len = self.entries.len();
        if len > capacity && self.top + capacity > len {
            self.top = len - capacity;
        }
        if len <= capacity {
            self.top = 0;
        }
    }

    pub fn set_cursor(&mut self, index: usize) {
        self.cursor = index.min(self.entries.len().saturating_sub(1));
        self.ensure_visible();
    }

    pub fn move_cursor(&mut self, delta: isize) {
        let target = self.cursor.saturating_add_signed(delta);
        self.set_cursor(target);
    }

    pub fn page_down(&mut self) {
        let step = self.capacity().saturating_sub(1).max(1);
        self.move_cursor(isize::try_from(step).unwrap_or(isize::MAX));
    }

    pub fn page_up(&mut self) {
        let step = self.capacity().saturating_sub(1).max(1);
        self.move_cursor(-isize::try_from(step).unwrap_or(isize::MAX));
    }

    /// Left/Right in the multi-column modes: one column over.
    pub fn column_step(&mut self, forward: bool) {
        let rows = isize::try_from(self.page_rows.max(1)).unwrap_or(1);
        self.move_cursor(if forward { rows } else { -rows });
    }

    /// Insert: toggles the entry under the cursor (never `..`).
    pub fn toggle_current(&mut self) {
        if let Some(name) = self.current_name().map(OsStr::to_os_string)
            && !self.selection.remove(&name)
        {
            self.selection.insert(name);
        }
    }

    /// Sets the selection state of the entry under the cursor.
    pub fn select_current(&mut self, selected: bool) {
        if let Some(name) = self.current_name().map(OsStr::to_os_string) {
            if selected {
                self.selection.insert(name);
            } else {
                self.selection.remove(&name);
            }
        }
    }

    /// Gray +/-: (de)selects entries matching `masks`. Directories are
    /// included only when `with_dirs` is set (FAR's default leaves them out).
    pub fn select_mask(&mut self, masks: &str, select: bool, with_dirs: bool) -> usize {
        let masks = glob::MaskSet::new(masks);
        let mut count = 0;
        for entry in &self.entries {
            if entry.is_parent() || (!with_dirs && entry.is_dir_like()) || !masks.matches(&entry.display) {
                continue;
            }
            let changed =
                if select { self.selection.insert(entry.name.clone()) } else { self.selection.remove(&entry.name) };
            count += usize::from(changed);
        }
        count
    }

    /// Gray *: inverts the selection of files (directories stay as they are).
    pub fn invert_selection(&mut self) {
        for entry in &self.entries {
            if entry.is_parent() || entry.is_dir_like() {
                continue;
            }
            if !self.selection.remove(&entry.name) {
                self.selection.insert(entry.name.clone());
            }
        }
    }

    #[must_use]
    pub fn is_selected(&self, entry: &Entry) -> bool {
        self.selection.contains(&entry.name)
    }

    /// What an operation acts on: the selection, or the entry under the
    /// cursor when nothing is selected (`..` never).
    #[must_use]
    pub fn targets(&self) -> Vec<&Entry> {
        if self.selection.is_empty() {
            self.current().filter(|e| !e.is_parent()).into_iter().collect()
        } else {
            self.entries.iter().filter(|e| self.selection.contains(&e.name)).collect()
        }
    }

    /// Totals of all visible entries.
    #[must_use]
    pub fn totals(&self) -> Totals {
        Self::sum(self.entries.iter().filter(|e| !e.is_parent()))
    }

    /// Totals of the selection.
    #[must_use]
    pub fn selection_totals(&self) -> Totals {
        Self::sum(self.entries.iter().filter(|e| self.selection.contains(&e.name)))
    }

    fn sum<'a>(entries: impl Iterator<Item = &'a Entry>) -> Totals {
        entries.fold(Totals::default(), |mut t, e| {
            if e.is_dir_like() {
                t.dirs += 1;
                t.bytes += e.dir_size.unwrap_or(0);
            } else {
                t.files += 1;
                t.bytes += e.size;
            }
            t
        })
    }

    /// Quick search: the next entry (from `start`, wrapping around) whose
    /// name starts with `pattern`. Searches backwards when `forward` is false.
    #[must_use]
    pub fn find_prefix(&self, pattern: &str, start: usize, forward: bool) -> Option<usize> {
        let len = self.entries.len();
        if len == 0 || pattern.is_empty() {
            return None;
        }
        let pattern = glob::Prefix::new(pattern);
        (0..len)
            .map(|i| if forward { (start + i) % len } else { (start + len - i % len) % len })
            .find(|&i| !self.entries[i].is_parent() && pattern.matches(&self.entries[i].display))
    }

    /// Remembers a visited directory (most recent last, no duplicates).
    pub fn push_history(&mut self, path: &Path) {
        self.history.retain(|p| p != path);
        self.history.push(path.to_path_buf());
        if self.history.len() > 100 {
            self.history.remove(0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entry::EntryKind;

    fn panel() -> Panel {
        let mut panel = Panel::new(PathBuf::from("/tmp/x"));
        let raw = vec![
            Entry::new("src", EntryKind::Dir),
            Entry::new(".git", EntryKind::Dir),
            Entry::new("Cargo.toml", EntryKind::File),
            Entry::new("README.md", EntryKind::File),
            Entry::new("build.rs", EntryKind::File),
        ];
        panel.set_listing(PathBuf::from("/tmp/x"), raw, None);
        panel
    }

    fn names(panel: &Panel) -> Vec<&str> {
        panel.entries().iter().map(|e| e.display.as_str()).collect()
    }

    #[test]
    fn temporary_panels() {
        let mut panel = panel();
        panel.selection.insert("build.rs".into());
        let found = vec![Entry::new("src/main.rs", EntryKind::File), Entry::new("docs/a.md", EntryKind::File)];
        panel.set_temporary(PathBuf::from("/tmp/x"), found, "Nalezeno".into());
        assert_eq!(names(&panel), ["..", "docs/a.md", "src/main.rs"]);
        assert!(panel.selection.is_empty());
        panel.set_cursor(2);
        assert_eq!(panel.current_path(), Some(PathBuf::from("/tmp/x/src/main.rs")));
        panel.set_cursor(0);
        assert_eq!(panel.current_path(), Some(PathBuf::from("/tmp/x")), "`..` leads back to the directory");
        panel.toggle_current();
        panel.set_cursor(1);
        panel.toggle_current();
        panel.refresh_temporary(vec![Entry::new("docs/a.md", EntryKind::File)], None);
        assert_eq!(names(&panel), ["..", "docs/a.md"]);
        assert_eq!(panel.listed_names().count(), 1);
        assert_eq!(panel.selection.len(), 1);
        // Back in the directory itself: a listing like any other.
        let raw = vec![Entry::new("src", EntryKind::Dir)];
        panel.set_listing(PathBuf::from("/tmp/x"), raw, None);
        assert_eq!(panel.temporary, None);
        assert!(panel.selection.is_empty());
        assert_eq!(names(&panel), ["..", "src"]);
    }

    #[test]
    fn listing_has_parent_first() {
        let panel = panel();
        assert_eq!(names(&panel), ["..", ".git", "src", "build.rs", "Cargo.toml", "README.md"]);
    }

    #[test]
    fn cursor_keeps_its_name_across_refresh_and_sort() {
        let mut panel = panel();
        panel.set_cursor(4);
        assert_eq!(panel.current().unwrap().display, "Cargo.toml");
        panel.set_sort(SortKey::Name); // reverse
        assert_eq!(panel.current().unwrap().display, "Cargo.toml");
        let raw = panel.raw.clone();
        panel.set_listing(PathBuf::from("/tmp/x"), raw, None);
        assert_eq!(panel.current().unwrap().display, "Cargo.toml");
    }

    #[test]
    fn focus_goes_to_named_entry() {
        let mut panel = panel();
        let raw = panel.raw.clone();
        panel.set_listing(PathBuf::from("/tmp/x"), raw, Some(OsString::from("src")));
        assert_eq!(panel.current().unwrap().display, "src");
    }

    #[test]
    fn hidden_files_can_be_hidden() {
        let mut panel = panel();
        panel.set_show_hidden(false);
        assert!(!names(&panel).contains(&".git"));
        panel.set_show_hidden(true);
        assert!(names(&panel).contains(&".git"));
    }

    #[test]
    fn quick_search_wraps_and_skips_parent() {
        let panel = panel();
        assert_eq!(panel.find_prefix("r", 0, true), Some(5));
        assert_eq!(panel.find_prefix("*.r", 0, true), Some(3));
        assert_eq!(panel.find_prefix("s", 5, true), Some(2));
        assert_eq!(panel.find_prefix("c", 5, false), Some(4));
        assert_eq!(panel.find_prefix("zzz", 0, true), None);
    }

    #[test]
    fn filter_hides_files_but_not_directories() {
        let mut panel = panel();
        panel.select_mask("*", true, false);
        panel.set_filter("*.rs,*.toml");
        assert_eq!(names(&panel), ["..", ".git", "src", "build.rs", "Cargo.toml"]);
        // README.md is filtered out, so it is no longer selected.
        assert_eq!(panel.selection.len(), 2);
        panel.set_filter("|*.rs");
        assert_eq!(names(&panel), ["..", ".git", "src", "Cargo.toml", "README.md"]);
        panel.set_filter("");
        assert_eq!(panel.entries().len(), 6);
    }

    #[test]
    fn selection() {
        let mut panel = panel();
        assert_eq!(panel.select_mask("*.rs,*.toml", true, false), 2);
        assert_eq!(panel.targets().len(), 2);
        panel.invert_selection();
        let selected: Vec<_> = panel.targets().iter().map(|e| e.display.clone()).collect();
        assert_eq!(selected, ["README.md"]);
        panel.set_cursor(0);
        panel.toggle_current(); // `..` cannot be selected
        assert_eq!(panel.selection.len(), 1);
    }

    #[test]
    fn scrolling_keeps_cursor_visible() {
        let mut panel = panel();
        panel.page_rows = 2;
        panel.set_cursor(5);
        assert_eq!(panel.top, 4);
        panel.set_cursor(0);
        assert_eq!(panel.top, 0);
        panel.set_view(1, 2); // capacity 4
        panel.set_cursor(5);
        assert_eq!(panel.top, 2);
    }
}
