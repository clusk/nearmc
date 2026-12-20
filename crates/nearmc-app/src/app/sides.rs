//! Panels that show something else than files, about the file panel on
//! the other side: quick view (Ctrl+Q), info (Ctrl+L) and the directory
//! tree (Ctrl+T).

use std::cmp::Ordering;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use nearmc_core::format::{self, plural};
use nearmc_core::sort::natural_cmp;
use nearmc_core::{Entry, EntryKind, t, tf};
use nearmc_ui::panel::{self as panel_ui, Geometry};
use nearmc_ui::{Buffer, Rect, Theme, draw};
use nearmc_vfs::fsinfo::{self, DiskInfo, MemoryInfo};
use nearmc_vfs::ops::{self, Control, TreeSize};
use nearmc_viewer::{Viewer, render as viewer_ui};

use super::{App, Bg, archive};
use crate::keys::{Key, KeyCode};

/// How often the info panel reads disk and memory again.
const INFO_REFRESH: Duration = Duration::from_secs(2);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SideKind {
    QuickView,
    Info,
    Tree,
}

pub(super) enum Side {
    Files,
    QuickView(QuickView),
    Info(Info),
    Tree(Tree),
}

impl Side {
    pub(super) const fn is_files(&self) -> bool {
        matches!(self, Self::Files)
    }

    const fn kind(&self) -> Option<SideKind> {
        match self {
            Self::Files => None,
            Self::QuickView(_) => Some(SideKind::QuickView),
            Self::Info(_) => Some(SideKind::Info),
            Self::Tree(_) => Some(SideKind::Tree),
        }
    }
}

// ---- quick view ------------------------------------------------------------

pub(super) struct QuickView {
    /// The entry shown: path, size, time.
    key: Option<(PathBuf, u64, Option<SystemTime>)>,
    content: Content,
}

enum Content {
    Nothing,
    File(Box<Viewer>),
    Dir { path: PathBuf, size: Option<TreeSize>, control: Arc<Control> },
    Note(Vec<String>),
}

impl Drop for QuickView {
    fn drop(&mut self) {
        if let Content::Dir { control, .. } = &self.content {
            control.cancel();
        }
    }
}

// ---- info ------------------------------------------------------------------

pub(super) struct Info {
    path: PathBuf,
    disk: Option<DiskInfo>,
    memory: Option<MemoryInfo>,
    read_at: Option<Instant>,
}

// ---- tree ------------------------------------------------------------------

struct Node {
    path: PathBuf,
    name: String,
    /// Subdirectories, once read.
    children: Option<Vec<Self>>,
    expanded: bool,
}

impl Node {
    fn new(path: PathBuf) -> Self {
        let name = path.file_name().map_or_else(|| path.to_string_lossy(), |n| n.to_string_lossy()).into_owned();
        Self { path, name, children: None, expanded: false }
    }

    fn load(&mut self, show_hidden: bool) {
        if self.children.is_some() {
            return;
        }
        let mut children: Vec<Self> = std::fs::read_dir(&self.path).map_or_else(
            |_| Vec::new(),
            |read| {
                read.flatten()
                    .filter(|e| {
                        e.file_type().is_ok_and(|t| t.is_dir() || (t.is_symlink() && e.path().is_dir()))
                            && (show_hidden || !e.file_name().to_string_lossy().starts_with('.'))
                    })
                    .map(|e| Self::new(e.path()))
                    .collect()
            },
        );
        children.sort_by(Self::order);
        self.children = Some(children);
    }

    fn order(a: &Self, b: &Self) -> Ordering {
        natural_cmp(&a.name, &b.name)
    }

    fn find_mut(&mut self, path: &Path) -> Option<&mut Self> {
        if self.path == path {
            return Some(self);
        }
        if !path.starts_with(&self.path) {
            return None;
        }
        self.children.as_mut()?.iter_mut().find_map(|child| child.find_mut(path))
    }

    /// Expands the way to `target`; returns the deepest directory reached.
    fn reveal(&mut self, target: &Path, show_hidden: bool) -> PathBuf {
        if self.path == target {
            return self.path.clone();
        }
        let Some(next) =
            target.strip_prefix(&self.path).ok().and_then(|rest| rest.components().next()).map(|c| self.path.join(c))
        else {
            return self.path.clone();
        };
        self.load(show_hidden);
        self.expanded = true;
        let path = self.path.clone();
        let Some(children) = self.children.as_mut() else { return path };
        let index = if let Some(index) = children.iter().position(|c| c.path == next) {
            index
        } else {
            // Hidden, or created since: add it.
            if !next.is_dir() {
                return path;
            }
            children.push(Self::new(next.clone()));
            children.sort_by(Self::order);
            children.iter().position(|c| c.path == next).unwrap_or(0)
        };
        children[index].reveal(target, show_hidden)
    }
}

/// A line of the tree as drawn.
struct Row {
    path: PathBuf,
    /// Guide lines in front of the name.
    prefix: String,
    name: String,
}

pub(super) struct Tree {
    root: Node,
    cursor: PathBuf,
    top: usize,
    page: usize,
    /// The directory the tree last followed or sent the file panel to.
    synced: PathBuf,
    show_hidden: bool,
}

impl Tree {
    fn new(path: &Path, show_hidden: bool) -> Self {
        let root = path.ancestors().last().unwrap_or(path).to_path_buf();
        let mut tree = Self {
            root: Node::new(root.clone()),
            cursor: root,
            top: 0,
            page: 1,
            synced: path.to_path_buf(),
            show_hidden,
        };
        tree.root.name = tree.root.path.to_string_lossy().into_owned();
        tree.reveal(path);
        tree
    }

    fn reveal(&mut self, path: &Path) {
        self.cursor = self.root.reveal(path, self.show_hidden);
        self.synced = path.to_path_buf();
    }

    fn rows(&self) -> Vec<Row> {
        fn walk(node: &Node, guides: &mut Vec<bool>, out: &mut Vec<Row>) {
            let Some(children) = node.children.as_ref().filter(|_| node.expanded) else { return };
            for (i, child) in children.iter().enumerate() {
                let last = i + 1 == children.len();
                let mut prefix: String = guides.iter().map(|&done| if done { "  " } else { "│ " }).collect();
                prefix.push_str(if last { "└─" } else { "├─" });
                out.push(Row { path: child.path.clone(), prefix, name: child.name.clone() });
                guides.push(last);
                walk(child, guides, out);
                guides.pop();
            }
        }
        let mut out = vec![Row { path: self.root.path.clone(), prefix: String::new(), name: self.root.name.clone() }];
        walk(&self.root, &mut Vec::new(), &mut out);
        out
    }

    fn cursor_index(&self, rows: &[Row]) -> usize {
        rows.iter().position(|r| r.path == self.cursor).unwrap_or(0)
    }

    fn move_to(&mut self, index: isize) {
        let rows = self.rows();
        let last = rows.len().saturating_sub(1);
        let index = usize::try_from(index.max(0)).unwrap_or(0).min(last);
        if let Some(row) = rows.into_iter().nth(index) {
            self.cursor = row.path;
        }
    }

    fn move_by(&mut self, delta: isize) {
        let rows = self.rows();
        let index = isize::try_from(self.cursor_index(&rows)).unwrap_or(0);
        self.move_to(index.saturating_add(delta));
    }

    /// Right, `+`: opens the directory, or goes into an open one.
    fn expand(&mut self) {
        let show_hidden = self.show_hidden;
        let cursor = self.cursor.clone();
        let Some(node) = self.root.find_mut(&cursor) else { return };
        node.load(show_hidden);
        if node.expanded {
            if let Some(first) = node.children.as_ref().and_then(|c| c.first()) {
                self.cursor = first.path.clone();
            }
        } else {
            node.expanded = true;
        }
    }

    /// Left, `-`: closes the directory, or goes to its parent.
    fn collapse(&mut self) {
        let cursor = self.cursor.clone();
        if let Some(node) = self.root.find_mut(&cursor)
            && node.expanded
        {
            node.expanded = false;
            return;
        }
        if cursor != self.root.path
            && let Some(parent) = cursor.parent()
        {
            self.cursor = parent.to_path_buf();
        }
    }

    /// Reads the tree again, keeping the open directories.
    fn reload(&mut self, show_hidden: bool) {
        fn open(node: &Node, out: &mut Vec<PathBuf>) {
            if node.expanded {
                out.push(node.path.clone());
                for child in node.children.iter().flatten() {
                    open(child, out);
                }
            }
        }
        let mut expanded = Vec::new();
        open(&self.root, &mut expanded);
        let cursor = self.cursor.clone();
        let name = self.root.name.clone();
        self.root = Node::new(self.root.path.clone());
        self.root.name = name;
        self.show_hidden = show_hidden;
        for path in expanded {
            self.root.reveal(&path, show_hidden);
            if let Some(node) = self.root.find_mut(&path) {
                node.load(show_hidden);
                node.expanded = true;
            }
        }
        self.cursor = self.root.reveal(&cursor, show_hidden);
    }
}

// ---- the app's side ----------------------------------------------------------

/// `12.3 KB` for the info panel.
fn human(bytes: u64) -> String {
    let short = format::size_short(bytes);
    match short.char_indices().last() {
        Some((i, unit)) if unit.is_ascii_alphabetic() => format!("{} {unit}B", &short[..i]),
        _ => format!("{short} B"),
    }
}

fn percent(part: u64, whole: u64) -> u64 {
    if whole == 0 { 0 } else { u64::try_from(u128::from(part) * 100 / u128::from(whole)).unwrap_or(0) }
}

enum InfoLine {
    Heading(&'static str),
    Pair(&'static str, String),
    Text(String),
}

impl App {
    /// Ctrl+Q, Ctrl+L, Ctrl+T: switches the passive panel (or the active
    /// one, when it is not a file panel) to `kind`, or back to files.
    pub(super) fn toggle_side(&mut self, kind: SideKind) {
        let side = if self.sides[self.active].is_files() { 1 - self.active } else { self.active };
        if !self.sides[1 - side].is_files() {
            return;
        }
        if self.sides[side].kind() == Some(kind) {
            self.sides[side] = Side::Files;
            return;
        }
        let source = &self.panels[1 - side];
        self.sides[side] = match kind {
            SideKind::QuickView => Side::QuickView(QuickView { key: None, content: Content::Nothing }),
            SideKind::Info => Side::Info(Info { path: PathBuf::new(), disk: None, memory: None, read_at: None }),
            SideKind::Tree => Side::Tree(Tree::new(&source.path, source.show_hidden)),
        };
        self.sync_sides();
    }

    /// Where F5/F6 aim by default: the other panel's directory, or the
    /// directory selected in a tree there.
    pub(super) fn other_path(&self, side: usize) -> PathBuf {
        match &self.sides[1 - side] {
            Side::Tree(tree) => tree.cursor.clone(),
            _ => self.panels[1 - side].path.clone(),
        }
    }

    /// Brings the special panels up to date with the file panels.
    pub(super) fn sync_sides(&mut self) {
        for side in 0..2 {
            match &self.sides[side] {
                Side::QuickView(_) => self.sync_quick_view(side),
                Side::Info(_) => self.sync_info(side),
                Side::Tree(_) => self.sync_tree(side),
                Side::Files => {}
            }
        }
    }

    fn sync_quick_view(&mut self, side: usize) {
        let panel = &self.panels[1 - side];
        let entry: Option<Entry> = panel.current().filter(|e| !e.is_parent()).cloned();
        let key = entry.as_ref().map(|e| (panel.path.join(&e.name), e.size, e.modified));
        let panel_path = panel.path.clone();
        let Side::QuickView(view) = &mut self.sides[side] else { return };
        if view.key == key {
            return;
        }
        if let (Some((old, ..)), Some((new, ..)), Content::File(viewer)) = (&view.key, &key, &mut view.content)
            && old == new
        {
            // The same file changed: keep the place (or follow its end).
            viewer.reload();
            view.key = key;
            return;
        }
        if let Content::Dir { control, .. } = &view.content {
            control.cancel();
        }
        let in_archive = archive::split(&panel_path).is_some();
        let on_server = super::remote::is_remote(&panel_path);
        view.content = match (&entry, &key) {
            (Some(entry), Some(_)) if in_archive && !entry.is_dir_like() => Content::Note(vec![
                t!("Soubor v archivu", "A file in an archive").to_string(),
                t!("F3 jej rozbalí a zobrazí", "F3 unpacks and shows it").to_string(),
            ]),
            (Some(entry), Some(_)) if on_server && !entry.is_dir_like() => Content::Note(vec![
                t!("Soubor na serveru", "A file on a server").to_string(),
                t!("F3 jej stáhne a zobrazí", "F3 downloads and shows it").to_string(),
            ]),
            (Some(_), Some(_)) if on_server => {
                Content::Note(vec![t!("Adresář na serveru", "A folder on a server").to_string()])
            }
            (Some(entry), Some((path, ..))) => match entry.kind {
                EntryKind::Dir | EntryKind::Symlink { to_dir: true, .. } => {
                    let control = Arc::new(Control::default());
                    let (tx, waker, dir, worker) = (self.tx.clone(), self.waker.clone(), path.clone(), control.clone());
                    thread::spawn(move || {
                        let total = ops::measure(&dir, &worker);
                        if !worker.is_cancelled() {
                            let _ = tx.send(Bg::QuickSize { side, path: dir, size: total });
                            Self::wake(waker.as_ref());
                        }
                    });
                    Content::Dir { path: path.clone(), size: None, control }
                }
                EntryKind::File | EntryKind::Symlink { to_dir: false, broken: false } => match Viewer::open(path) {
                    Ok(viewer) => Content::File(Box::new(viewer)),
                    Err(err) => {
                        Content::Note(vec![t!("Nelze otevřít:", "Cannot open:").to_string(), ops::describe(&err)])
                    }
                },
                EntryKind::Symlink { broken: true, .. } => Content::Note(vec![
                    t!("Nefunkční odkaz na", "Broken link to").to_string(),
                    entry.link_target.as_ref().map_or_else(String::new, |t| t.to_string_lossy().into_owned()),
                ]),
                EntryKind::Fifo => Content::Note(vec![t!("Pojmenovaná roura", "Named pipe").to_string()]),
                EntryKind::Socket => Content::Note(vec!["Socket".to_string()]),
                EntryKind::Device => Content::Note(vec![t!("Zařízení", "Device").to_string()]),
                EntryKind::Parent | EntryKind::Other => Content::Nothing,
            },
            _ => Content::Nothing,
        };
        view.key = key;
    }

    /// The size of a directory in the quick view is known.
    pub(super) fn on_quick_size(&mut self, side: usize, done: &Path, total: TreeSize) {
        if let Side::QuickView(QuickView { content: Content::Dir { path, size, .. }, .. }) = &mut self.sides[side]
            && path == done
        {
            *size = Some(total);
        }
    }

    /// Follows growing files in the quick view.
    pub(super) fn tick_quick_views(&mut self, now: Instant) -> bool {
        let mut changed = false;
        for side in &mut self.sides {
            if let Side::QuickView(QuickView { content: Content::File(viewer), .. }) = side {
                changed |= viewer.tick(now);
            }
        }
        changed
    }

    fn sync_info(&mut self, side: usize) {
        let path = self.panels[1 - side].path.clone();
        let Side::Info(info) = &mut self.sides[side] else { return };
        if info.path == path && info.read_at.is_some_and(|at| at.elapsed() < INFO_REFRESH) {
            return;
        }
        info.disk = fsinfo::disk_info(&path);
        info.memory = fsinfo::memory_info();
        info.read_at = Some(Instant::now());
        info.path = path;
    }

    fn sync_tree(&mut self, side: usize) {
        let active = self.active == side;
        let panel = &self.panels[1 - side];
        let (path, show_hidden) = (panel.path.clone(), panel.show_hidden);
        let Side::Tree(tree) = &mut self.sides[side] else { return };
        if tree.show_hidden != show_hidden {
            tree.reload(show_hidden);
        }
        // A passive tree follows the file panel; an active one leads it.
        if !active && tree.synced != path {
            tree.reveal(&path);
        }
    }

    /// Keys while a special panel is active. Returns false for keys it
    /// leaves to the common handling.
    pub(super) fn side_key(&mut self, key: Key) -> bool {
        let a = self.active;
        let m = key.mods;
        let plain = !m.ctrl && !m.alt;
        match &mut self.sides[a] {
            Side::Tree(tree) => {
                let page = isize::try_from(tree.page.saturating_sub(1).max(1)).unwrap_or(1);
                match key.code {
                    KeyCode::Up if plain => tree.move_by(-1),
                    KeyCode::Down if plain => tree.move_by(1),
                    KeyCode::PageUp if plain => tree.move_by(-page),
                    KeyCode::PageDown if plain => tree.move_by(page),
                    KeyCode::Home if plain => tree.move_to(0),
                    KeyCode::End if plain => tree.move_to(isize::MAX),
                    KeyCode::Right | KeyCode::Char('+') if plain => tree.expand(),
                    KeyCode::Left | KeyCode::Char('-') if plain => tree.collapse(),
                    KeyCode::Char('r') if m.ctrl => {
                        let show_hidden = tree.show_hidden;
                        tree.reload(show_hidden);
                    }
                    KeyCode::Enter if plain => {
                        self.active = 1 - a;
                        return true;
                    }
                    _ => return false,
                }
                self.tree_leads(a);
                true
            }
            Side::QuickView(QuickView { content: Content::File(viewer), .. }) => {
                match key.code {
                    KeyCode::Up if plain => viewer.up(1),
                    KeyCode::Down if plain => viewer.down(1),
                    KeyCode::PageUp if plain => viewer.page_up(),
                    KeyCode::PageDown if plain => viewer.page_down(),
                    KeyCode::Home if plain => viewer.home(),
                    KeyCode::End if plain => viewer.end(),
                    KeyCode::Left if plain => viewer.sideways(-1),
                    KeyCode::Right if plain => viewer.sideways(1),
                    KeyCode::F(2) if plain => viewer.toggle_wrap(),
                    KeyCode::F(4) if plain => viewer.toggle_mode(),
                    _ => return false,
                }
                true
            }
            _ => false,
        }
    }

    /// The active tree moved: the file panel goes to the selected directory.
    fn tree_leads(&mut self, side: usize) {
        let Side::Tree(tree) = &mut self.sides[side] else { return };
        let path = tree.cursor.clone();
        if tree.synced == path {
            return;
        }
        tree.synced.clone_from(&path);
        // A directory that cannot be read stays only selected.
        if std::fs::read_dir(&path).is_ok() {
            self.load(1 - side, path, None);
        }
    }

    /// The wheel over a special panel.
    pub(super) fn side_scroll(&mut self, side: usize, up: bool) -> bool {
        match &mut self.sides[side] {
            Side::Tree(tree) => {
                tree.move_by(if up { -3 } else { 3 });
                if self.active == side {
                    self.tree_leads(side);
                }
                true
            }
            Side::QuickView(QuickView { content: Content::File(viewer), .. }) => {
                if up {
                    viewer.up(3);
                } else {
                    viewer.down(3);
                }
                true
            }
            Side::Files => false,
            _ => true,
        }
    }

    /// A click in a tree selects the directory under it.
    pub(super) fn side_click(&mut self, side: usize, y: u16) {
        let area = self.geometry[side].area;
        if let Side::Tree(tree) = &mut self.sides[side] {
            let row = usize::from(y.saturating_sub(area.y + 1));
            if row < tree.page {
                tree.move_to(isize::try_from(tree.top + row).unwrap_or(0));
                self.tree_leads(side);
            }
        }
    }

    /// Draws the special panel of `side`; false for a file panel.
    pub(super) fn render_side(&mut self, side: usize, buf: &mut Buffer, area: Rect, theme: &Theme) -> bool {
        let active = side == self.active;
        let home = self.home.clone();
        let source = &self.panels[1 - side];
        match &mut self.sides[side] {
            Side::Files => return false,
            Side::QuickView(view) => {
                let name = view.key.as_ref().and_then(|(p, ..)| p.file_name()).map(|n| n.to_string_lossy());
                let title =
                    name.map_or_else(|| t!("Náhled", "Quick view").to_string(), |n| tf!("Náhled: {}", "View: {}", n));
                let inner = panel_ui::frame(buf, area, &title, "", active, theme);
                match &mut view.content {
                    Content::File(viewer) => {
                        viewer_ui::render_body(buf, inner, viewer, theme);
                        // After drawing: the percentage needs the screen's end.
                        let status = format!(
                            "{}  {} B  {} %",
                            viewer.encoding().name(),
                            format::size_grouped(viewer.len()),
                            viewer.percent()
                        );
                        panel_ui::frame_status(buf, area, &status, theme);
                    }
                    Content::Dir { path, size, .. } => {
                        let mut lines = vec![
                            InfoLine::Heading(t!("Složka", "Folder")),
                            InfoLine::Text(panel_ui::display_path(path, home.as_deref())),
                        ];
                        match size {
                            Some(total) => {
                                let dirs = total.dirs.saturating_sub(1);
                                lines.push(InfoLine::Pair(t!("Složek", "Folders"), format::size_grouped(dirs)));
                                lines.push(InfoLine::Pair(t!("Souborů", "Files"), format::size_grouped(total.files)));
                                lines.push(InfoLine::Pair(t!("Velikost", "Size"), human(total.bytes)));
                                lines.push(InfoLine::Pair("", format!("{} B", format::size_grouped(total.bytes))));
                            }
                            None => lines.push(InfoLine::Text(t!("Počítám…", "Counting…").to_string())),
                        }
                        info_lines(buf, inner, &lines, theme);
                    }
                    Content::Note(note) => {
                        let lines: Vec<InfoLine> = note.iter().cloned().map(InfoLine::Text).collect();
                        info_lines(buf, inner, &lines, theme);
                    }
                    Content::Nothing => {}
                }
            }
            Side::Info(info) => {
                let lines = self::info(info, source, &self.user_host, home.as_deref());
                let inner = panel_ui::frame(buf, area, t!("Informace", "Information"), "", active, theme);
                info_lines(buf, inner, &lines, theme);
            }
            Side::Tree(tree) => {
                let status = panel_ui::display_path(&tree.cursor, home.as_deref());
                let inner = panel_ui::frame(buf, area, t!("Strom", "Tree"), &status, active, theme);
                draw_tree(buf, inner, tree, active, theme);
            }
        }
        self.geometry[side] = Geometry { area, ..Geometry::default() };
        true
    }
}

fn info(info: &Info, panel: &nearmc_core::Panel, user_host: &str, home: Option<&Path>) -> Vec<InfoLine> {
    let mut lines = vec![
        InfoLine::Heading(t!("Počítač", "Computer")),
        InfoLine::Pair(t!("Uživatel", "User"), user_host.to_string()),
    ];
    let (total, free) = (t!("Celkem", "Total"), t!("Volno", "Free"));
    if let Some(disk) = &info.disk {
        lines.push(InfoLine::Heading("Disk"));
        if let Some(mount) = &disk.mount {
            lines.push(InfoLine::Pair(t!("Připojeno", "Mounted"), mount.to_string_lossy().into_owned()));
        }
        if let Some(source) = &disk.source {
            lines.push(InfoLine::Pair(t!("Zařízení", "Device"), source.clone()));
        }
        if let Some(fs_type) = &disk.fs_type {
            lines.push(InfoLine::Pair(t!("Systém souborů", "File system"), fs_type.clone()));
        }
        lines.push(InfoLine::Pair(total, human(disk.total)));
        lines.push(InfoLine::Pair(
            free,
            format!("{} ({} %)", human(disk.available), percent(disk.available, disk.total)),
        ));
    }
    if let Some(memory) = &info.memory {
        lines.push(InfoLine::Heading(t!("Paměť", "Memory")));
        lines.push(InfoLine::Pair(total, human(memory.total)));
        lines.push(InfoLine::Pair(
            free,
            format!("{} ({} %)", human(memory.available), percent(memory.available, memory.total)),
        ));
        if memory.swap_total > 0 {
            lines.push(InfoLine::Pair(
                t!("Swap volno", "Swap free"),
                tf!("{} z {}", "{} of {}", human(memory.swap_free), human(memory.swap_total)),
            ));
        }
    }
    lines.push(InfoLine::Heading(t!("Složka", "Folder")));
    lines.push(InfoLine::Text(panel_ui::display_path(&panel.path, home)));
    let totals = panel.totals();
    lines.push(InfoLine::Pair(t!("Složek", "Folders"), totals.dirs.to_string()));
    lines.push(InfoLine::Pair(t!("Souborů", "Files"), totals.files.to_string()));
    lines.push(InfoLine::Pair(t!("Velikost souborů", "Size of files"), human(totals.bytes)));
    let selected = panel.selection_totals();
    let count = selected.files + selected.dirs;
    if count > 0 {
        let noun = t!(plural(count, "položka", "položky", "položek"), if count == 1 { "item" } else { "items" });
        lines.push(InfoLine::Pair(t!("Vybráno", "Selected"), format!("{count} {noun}, {}", human(selected.bytes))));
    }
    lines
}

fn info_lines(buf: &mut Buffer, area: Rect, lines: &[InfoLine], theme: &Theme) {
    let c = &theme.colors;
    let width = usize::from(area.width);
    for (y, line) in (area.y..area.bottom()).zip(lines) {
        match line {
            // Right under the frame's top a divider would double it.
            InfoLine::Heading(title) if y == area.y => {
                let text = draw::center(title, width);
                draw::text(buf, area.x, y, &text, area.width, Theme::style(c.header, c.panel_bg));
            }
            InfoLine::Heading(title) => {
                // A divider across the panel with the title in the middle.
                let style = Theme::style(c.border, c.panel_bg);
                let rule = theme.lines.divider.to_string().repeat(width);
                draw::text(buf, area.x, y, &rule, area.width, style);
                draw::put(buf, area.x.saturating_sub(1), y, theme.lines.divider_left, style);
                draw::put(buf, area.right(), y, theme.lines.divider_right, style);
                let title_w = u16::try_from(draw::width(title) + 2).unwrap_or(0).min(area.width);
                let x = area.x + (area.width - title_w) / 2;
                draw::text(buf, x, y, &format!(" {title} "), title_w, Theme::style(c.header, c.panel_bg));
            }
            InfoLine::Pair(label, value) => {
                let label_style = Theme::style(c.panel_fg, c.panel_bg);
                draw::text(buf, area.x + 1, y, label, area.width.saturating_sub(1), label_style);
                let value = draw::fit_left(value, width.saturating_sub(draw::width(label) + 3), '…');
                let value_w = u16::try_from(draw::width(&value)).unwrap_or(0);
                let x = area.right().saturating_sub(value_w + 1);
                draw::text(buf, x, y, &value, value_w, Theme::style(c.info, c.panel_bg));
            }
            InfoLine::Text(text) => {
                let text = draw::fit_left(text, width.saturating_sub(2), '…');
                draw::text(
                    buf,
                    area.x + 1,
                    y,
                    &text,
                    area.width.saturating_sub(1),
                    Theme::style(c.panel_fg, c.panel_bg),
                );
            }
        }
    }
}

fn draw_tree(buf: &mut Buffer, area: Rect, tree: &mut Tree, active: bool, theme: &Theme) {
    let c = &theme.colors;
    let rows = tree.rows();
    tree.page = usize::from(area.height).max(1);
    let cursor = tree.cursor_index(&rows);
    if cursor < tree.top {
        tree.top = cursor;
    } else if cursor >= tree.top + tree.page {
        tree.top = cursor + 1 - tree.page;
    }
    tree.top = tree.top.min(rows.len().saturating_sub(tree.page));
    let guide = Theme::style(c.border, c.panel_bg);
    for (y, (index, row)) in (area.y..area.bottom()).zip(rows.iter().enumerate().skip(tree.top)) {
        let prefix_w = u16::try_from(draw::width(&row.prefix)).unwrap_or(0).min(area.width);
        draw::text(buf, area.x, y, &row.prefix, prefix_w, guide);
        let room = area.width.saturating_sub(prefix_w);
        let style = if index == cursor && active {
            Theme::style(c.cursor_fg, c.cursor_bg)
        } else if index == cursor {
            Theme::bold(c.selected, c.panel_bg)
        } else {
            Theme::style(c.dir, c.panel_bg)
        };
        // The cursor bar covers the rest of the line.
        let name = if index == cursor && active {
            draw::pad(&row.name, usize::from(room), theme.lines.truncation)
        } else {
            draw::fit(&row.name, usize::from(room), theme.lines.truncation)
        };
        draw::text(buf, area.x + prefix_w, y, &name, room, style);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tree_opens_the_way_to_a_directory() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path();
        for sub in ["a/x", "a/y", "b", ".skryta"] {
            std::fs::create_dir_all(base.join(sub)).unwrap();
        }
        let mut tree = Tree::new(&base.join("a/y"), false);
        assert_eq!(tree.cursor, base.join("a/y"));
        let rows = tree.rows();
        let names: Vec<&str> = rows.iter().map(|r| r.name.as_str()).collect();
        let at = names.iter().position(|n| *n == "a").unwrap();
        assert_eq!(&names[at..at + 4], ["a", "x", "y", "b"]);
        assert!(!names.contains(&".skryta"));
        assert!(rows[at + 2].prefix.ends_with("└─"));
        tree.move_by(-1);
        assert_eq!(tree.cursor, base.join("a/x"));
        tree.collapse();
        assert_eq!(tree.cursor, base.join("a"));
        tree.collapse();
        assert!(!tree.rows().iter().any(|r| r.name == "x"));
        tree.expand();
        tree.expand();
        assert_eq!(tree.cursor, base.join("a/x"));
        tree.reload(true);
        assert!(tree.rows().iter().any(|r| r.name == ".skryta"));
        assert_eq!(tree.cursor, base.join("a/x"));
    }

    #[test]
    fn sizes_read_well() {
        assert_eq!(human(512), "512 B");
        assert_eq!(human(1536), "1.5 KB");
        assert_eq!(percent(1, 4), 25);
        assert_eq!(percent(1, 0), 0);
    }
}
