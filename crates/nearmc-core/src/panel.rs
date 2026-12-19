//! State of one file panel: listing, cursor, scroll, selection and the
//! quick-search lookup.

use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::entry::Entry;
use crate::glob;
use crate::sort::{self, SortKey, SortMode};

/// FAR view modes: Ctrl+1 (brief, 3 columns of names), Ctrl+2 (medium,
/// 2 columns) and Ctrl+3 (full: name, size, date, time).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ViewMode {
    Brief,
    Medium,
    #[default]
    Full,
}

impl ViewMode {
    #[must_use]
    pub const fn columns(self) -> usize {
        match self {
            Self::Brief => 3,
            Self::Medium => 2,
            Self::Full => 1,
        }
    }

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Brief => "Stručný (3 sloupce)",
            Self::Medium => "Střední (2 sloupce)",
            Self::Full => "Plný (název, velikost, datum)",
        }
    }

    pub const ALL: [Self; 3] = [Self::Brief, Self::Medium, Self::Full];
}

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
    pub view: ViewMode,
    /// Visited directories, oldest first.
    pub history: Vec<PathBuf>,
    /// A listing is being read in the background.
    pub loading: bool,
    /// Rows per column of the list, set by the renderer (navigation needs it).
    pub page_rows: usize,
}

impl Panel {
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
            view: ViewMode::default(),
            history: Vec::new(),
            loading: false,
            page_rows: 20,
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
        if entry.is_parent() { self.path.parent().map(Path::to_path_buf) } else { Some(self.path.join(&entry.name)) }
    }

    /// Installs a fresh listing of `path`. The cursor goes to `focus` if
    /// given, otherwise stays on the same name when the directory did not
    /// change, otherwise to the top.
    pub fn set_listing(&mut self, path: PathBuf, raw: Vec<Entry>, focus: Option<OsString>) {
        let same_dir = path == self.path;
        let focus = focus.or_else(|| if same_dir { self.current().map(|e| e.name.clone()) } else { None });
        if !same_dir {
            // Nothing of the old listing carries over to another directory.
            self.selection.clear();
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

    /// Re-filters and re-sorts `raw`, keeping the cursor on `focus` (or the
    /// current name), or at the same index if that name is gone.
    fn rebuild(&mut self, focus: Option<&OsStr>) {
        let keep = focus.map(OsStr::to_os_string).or_else(|| self.current().map(|e| e.name.clone()));
        let old_cursor = self.cursor;
        let mut entries: Vec<Entry> = self.raw.iter().filter(|e| self.show_hidden || !e.is_hidden()).cloned().collect();
        if self.path.parent().is_some() {
            entries.push(Entry::parent());
        }
        sort::sort_entries(&mut entries, self.sort);
        self.entries = entries;
        self.cursor = keep
            .and_then(|name| self.entries.iter().position(|e| e.name == name))
            .unwrap_or_else(|| old_cursor.min(self.entries.len().saturating_sub(1)));
        self.clamp();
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
            if !show {
                self.selection.retain(|n| !n.to_string_lossy().starts_with('.'));
            }
            self.rebuild(None);
        }
    }

    pub fn set_view(&mut self, view: ViewMode) {
        self.view = view;
        self.clamp();
    }

    fn clamp(&mut self) {
        let len = self.entries.len();
        self.cursor = self.cursor.min(len.saturating_sub(1));
        self.top = self.top.min(self.cursor);
    }

    /// Items that fit on screen at once.
    #[must_use]
    pub fn capacity(&self) -> usize {
        (self.page_rows * self.view.columns()).max(1)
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
        let mut count = 0;
        for entry in &self.entries {
            if entry.is_parent() || (!with_dirs && entry.is_dir_like()) || !glob::mask_match(masks, &entry.display) {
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
        (0..len)
            .map(|i| if forward { (start + i) % len } else { (start + len - i % len) % len })
            .find(|&i| !self.entries[i].is_parent() && glob::prefix_match(pattern, &self.entries[i].display))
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
        panel.set_view(ViewMode::Medium); // capacity 4
        panel.set_cursor(5);
        assert_eq!(panel.top, 2);
    }
}
