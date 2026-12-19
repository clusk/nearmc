//! The application: two panels, the command line, dialogs and background
//! work. Frontend independent: it takes [`Key`]/[`Mouse`] events, draws into
//! a [`Buffer`] and asks the frontend for what only it can do ([`Request`]).

use std::ffi::OsString;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant};

use nearmc_core::format::{self, plural};
use nearmc_core::{Entry, Panel, SortKey, ViewMode};
use nearmc_ui::dialog::{self, ConfirmDialog, InputDialog, Menu, MenuItem, ProgressView, TextView};
use nearmc_ui::panel::{self as panel_ui, Geometry};
use nearmc_ui::{Buffer, LineStyle, PaletteKind, Rect, TextField, Theme, draw};
use nearmc_vfs::{LocalFs, Vfs, mounts, ops};

use crate::config::{Config, PanelConfig};
use crate::help;
use crate::keys::{Key, KeyCode, Mouse, MouseKind};

/// Wakes the frontend's event loop when background work has news.
pub type Waker = Arc<dyn Fn() + Send + Sync>;

/// Something only the frontend can do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    Quit,
    /// Run a shell command in `cwd`, with the terminal handed over to it.
    Shell {
        command: String,
        cwd: PathBuf,
    },
    /// Show the terminal's own screen (output of earlier commands).
    UserScreen,
    View(PathBuf),
    Edit(PathBuf),
    /// Open with the system's default application.
    Open(PathBuf),
}

/// Result of handling an input event.
#[derive(Debug, Default)]
pub struct Outcome {
    pub redraw: bool,
    pub request: Option<Request>,
}

impl Outcome {
    const fn redraw() -> Self {
        Self { redraw: true, request: None }
    }
}

pub struct Options {
    pub left: PathBuf,
    pub right: PathBuf,
    /// Where settings are read from and saved to (`None`: not persisted).
    pub config_path: Option<PathBuf>,
    pub waker: Option<Waker>,
}

const KEY_LABELS: [&str; 10] =
    ["Pomoc", "", "Zobraz", "Uprav", "Kopír.", "Přesun", "NovSl", "Smazat", "Nastav", "Konec"];

enum InputPurpose {
    Mkdir,
    Rename(PathBuf),
    Copy { sources: Vec<PathBuf>, move_items: bool, side: usize },
    Select(bool),
}

enum ConfirmPurpose {
    Info,
    Delete { paths: Vec<PathBuf>, to_trash: bool, side: usize },
}

#[derive(Clone, Copy)]
enum OptionItem {
    Style,
    Palette,
    View,
    Sort,
    Hidden,
    Help,
    Quit,
}

enum MenuPurpose {
    Location(usize, Vec<PathBuf>),
    DirHistory(Vec<PathBuf>),
    CommandHistory(Vec<String>),
    Options(Vec<OptionItem>),
    Styles,
    Palettes,
    Views,
    Sorts,
}

enum Layer {
    Input(InputDialog, InputPurpose),
    Confirm(ConfirmDialog, ConfirmPurpose),
    Menu(Menu, MenuPurpose),
    Progress(ProgressView),
    Text(TextView),
}

enum Bg {
    Listing { side: usize, seq: u64, path: PathBuf, focus: Option<OsString>, result: std::io::Result<Vec<Entry>> },
    Progress(ops::Progress),
    Done { report: ops::Report, title: String, side: usize },
}

pub struct App {
    panels: [Panel; 2],
    active: usize,
    theme: Theme,
    cmdline: TextField,
    history: Vec<String>,
    history_pos: Option<usize>,
    layers: Vec<Layer>,
    /// Quick-search pattern while the quick search is open.
    quick: Option<String>,
    tx: Sender<Bg>,
    rx: Receiver<Bg>,
    /// Latest listing request per panel; older results are dropped.
    seq: [u64; 2],
    vfs: Arc<dyn Vfs>,
    job: Option<Arc<AtomicBool>>,
    waker: Option<Waker>,
    home: Option<PathBuf>,
    user_host: String,
    geometry: [Geometry; 2],
    key_bar: Vec<(u16, u16)>,
    key_bar_y: u16,
    last_click: Option<(Instant, usize, usize)>,
    config_path: Option<PathBuf>,
}

impl App {
    #[must_use]
    pub fn new(options: Options) -> Self {
        let config = options.config_path.as_deref().map_or_else(Config::default, Config::load);
        let (tx, rx) = mpsc::channel();
        let mut panels = [Panel::new(options.left.clone()), Panel::new(options.right.clone())];
        for (panel, cfg) in panels.iter_mut().zip([config.left, config.right]) {
            panel.view = cfg.view;
            panel.sort = cfg.sort;
            panel.show_hidden = cfg.show_hidden;
        }
        let mut app = Self {
            panels,
            active: 0,
            theme: Theme::new(config.style, config.palette),
            cmdline: TextField::default(),
            history: Vec::new(),
            history_pos: None,
            layers: Vec::new(),
            quick: None,
            tx,
            rx,
            seq: [0; 2],
            vfs: Arc::new(LocalFs),
            job: None,
            waker: options.waker,
            home: std::env::var_os("HOME").map(PathBuf::from),
            user_host: user_host(),
            geometry: [Geometry::default(), Geometry::default()],
            key_bar: Vec::new(),
            key_bar_y: 0,
            last_click: None,
            config_path: options.config_path,
        };
        app.load(0, options.left, None);
        app.load(1, options.right, None);
        app
    }

    /// Saves the settings (style, colors, panel modes).
    ///
    /// # Errors
    /// When the configuration file cannot be written.
    pub fn save_config(&self) -> std::io::Result<()> {
        let Some(path) = &self.config_path else { return Ok(()) };
        let panel_config = |p: &Panel| PanelConfig { view: p.view, sort: p.sort, show_hidden: p.show_hidden };
        let config = Config {
            style: self.theme.style,
            palette: self.theme.palette,
            left: panel_config(&self.panels[0]),
            right: panel_config(&self.panels[1]),
        };
        config.save(path)
    }

    #[must_use]
    pub fn panel(&self, side: usize) -> &Panel {
        &self.panels[side.min(1)]
    }

    #[must_use]
    pub const fn active_side(&self) -> usize {
        self.active
    }

    /// A background operation or listing is still running.
    #[must_use]
    pub fn busy(&self) -> bool {
        self.job.is_some() || self.panels.iter().any(|p| p.loading)
    }

    // ---- background work -------------------------------------------------

    fn wake(waker: Option<&Waker>) {
        if let Some(waker) = waker {
            waker();
        }
    }

    /// Reads `path` into panel `side` in the background.
    fn load(&mut self, side: usize, path: PathBuf, focus: Option<OsString>) {
        self.seq[side] += 1;
        let seq = self.seq[side];
        self.panels[side].loading = true;
        let tx = self.tx.clone();
        let vfs = Arc::clone(&self.vfs);
        let waker = self.waker.clone();
        thread::spawn(move || {
            let result = vfs.read_dir(&path);
            let _ = tx.send(Bg::Listing { side, seq, path, focus, result });
            Self::wake(waker.as_ref());
        });
    }

    fn reload(&mut self, side: usize) {
        let path = self.panels[side].path.clone();
        self.load(side, path, None);
    }

    fn reload_focus(&mut self, side: usize, focus: Option<OsString>) {
        let path = self.panels[side].path.clone();
        self.load(side, path, focus);
    }

    /// Processes results of background work. Returns whether anything changed.
    pub fn poll(&mut self) -> bool {
        let mut changed = false;
        while let Ok(event) = self.rx.try_recv() {
            changed = true;
            self.on_background(event);
        }
        changed
    }

    fn on_background(&mut self, event: Bg) {
        match event {
            Bg::Listing { side, seq, path, focus, result } => {
                if seq != self.seq[side] {
                    return;
                }
                let panel = &mut self.panels[side];
                match result {
                    Ok(entries) => {
                        panel.push_history(&path);
                        panel.set_listing(path, entries, focus);
                    }
                    Err(err) => {
                        panel.loading = false;
                        let first_load = panel.entries().is_empty();
                        self.message("Chyba", vec![format!("Nelze otevřít {}", path.display()), err.to_string()]);
                        if first_load && path != Path::new("/") {
                            let fallback = self.home.clone().unwrap_or_else(|| PathBuf::from("/"));
                            self.load(side, fallback, None);
                        }
                    }
                }
            }
            Bg::Progress(progress) => {
                if let Some(Layer::Progress(view)) =
                    self.layers.iter_mut().rev().find(|l| matches!(l, Layer::Progress(_)))
                {
                    #[allow(clippy::cast_precision_loss, reason = "a progress fraction")]
                    let fraction = if progress.total_bytes > 0 {
                        progress.done_bytes as f64 / progress.total_bytes as f64
                    } else if progress.total_items > 0 {
                        progress.done_items as f64 / progress.total_items as f64
                    } else {
                        0.0
                    };
                    view.fraction = fraction;
                    view.current = progress.current.to_string_lossy().into_owned();
                    view.detail = format!(
                        "{} / {} položek · {} / {}",
                        progress.done_items,
                        progress.total_items,
                        format::size_short(progress.done_bytes),
                        format::size_short(progress.total_bytes)
                    );
                }
            }
            Bg::Done { report, title, side } => {
                self.job = None;
                self.layers.retain(|l| !matches!(l, Layer::Progress(_)));
                if report.errors.is_empty() && !report.cancelled {
                    self.panels[side].selection.clear();
                }
                self.reload(0);
                self.reload(1);
                if report.cancelled || !report.errors.is_empty() {
                    let mut lines = Vec::new();
                    if report.cancelled {
                        lines.push("Operace byla přerušena.".to_string());
                    }
                    for (path, reason) in report.errors.iter().take(8) {
                        let name = path.file_name().map_or_else(|| path.to_string_lossy(), |n| n.to_string_lossy());
                        lines.push(format!("{name}: {reason}"));
                    }
                    if report.errors.len() > 8 {
                        lines.push(format!("… a {} dalších", report.errors.len() - 8));
                    }
                    let danger = !report.errors.is_empty();
                    self.message_with(&title, lines, danger);
                }
            }
        }
    }

    fn start_job<F>(&mut self, title: &str, side: usize, work: F)
    where
        F: FnOnce(&AtomicBool, &mut dyn FnMut(&ops::Progress)) -> ops::Report + Send + 'static,
    {
        let cancel = Arc::new(AtomicBool::new(false));
        self.job = Some(Arc::clone(&cancel));
        self.layers.push(Layer::Progress(ProgressView { title: title.to_string(), ..ProgressView::default() }));
        let tx = self.tx.clone();
        let waker = self.waker.clone();
        let title = title.to_string();
        thread::spawn(move || {
            let mut last: Option<Instant> = None;
            let mut on_progress = |progress: &ops::Progress| {
                if last.is_none_or(|t| t.elapsed() >= Duration::from_millis(50)) {
                    last = Some(Instant::now());
                    let _ = tx.send(Bg::Progress(progress.clone()));
                    Self::wake(waker.as_ref());
                }
            };
            let report = work(&cancel, &mut on_progress);
            let _ = tx.send(Bg::Done { report, title, side });
            Self::wake(waker.as_ref());
        });
    }

    // ---- input -----------------------------------------------------------

    /// Handles a key press.
    pub fn handle_key(&mut self, key: Key) -> Outcome {
        if !self.layers.is_empty() {
            return Outcome { redraw: true, request: self.layer_key(key) };
        }
        if self.quick.is_some() && self.quick_key(key) {
            return Outcome::redraw();
        }
        Outcome { redraw: true, request: self.panel_key(key) }
    }

    /// Pasted text goes to the open input or the command line.
    pub fn paste(&mut self, text: &str) {
        let text = text.lines().next().unwrap_or("");
        match self.layers.last_mut() {
            Some(Layer::Input(dialog, _)) => dialog.field.insert_str(text),
            Some(_) => {}
            None => self.cmdline.insert_str(text),
        }
    }

    /// Quick search keys. Returns false when the key closed the search and
    /// should be handled normally.
    fn quick_key(&mut self, key: Key) -> bool {
        let Some(pattern) = self.quick.clone() else { return false };
        let panel = &mut self.panels[self.active];
        match key.code {
            // Alt+letter keeps typing too, as in FAR.
            KeyCode::Char(c) if !key.mods.ctrl && !c.is_control() => {
                let candidate = format!("{pattern}{c}");
                // Like FAR: a character that matches nothing is not accepted.
                if let Some(index) = panel.find_prefix(&candidate, panel.cursor, true) {
                    panel.set_cursor(index);
                    self.quick = Some(candidate);
                }
                true
            }
            KeyCode::Backspace => {
                let mut shorter = pattern;
                shorter.pop();
                self.quick = if shorter.is_empty() { None } else { Some(shorter) };
                true
            }
            KeyCode::Down => {
                Self::quick_step(panel, &pattern, true);
                true
            }
            KeyCode::Up => {
                Self::quick_step(panel, &pattern, false);
                true
            }
            KeyCode::Enter | KeyCode::Char('j') if key.mods.ctrl => {
                Self::quick_step(panel, &pattern, !key.mods.shift);
                true
            }
            KeyCode::Esc => {
                self.quick = None;
                true
            }
            _ => {
                self.quick = None;
                false
            }
        }
    }

    fn quick_step(panel: &mut Panel, pattern: &str, forward: bool) {
        let len = panel.entries().len().max(1);
        let start = if forward { (panel.cursor + 1) % len } else { (panel.cursor + len - 1) % len };
        if let Some(index) = panel.find_prefix(pattern, start, forward) {
            panel.set_cursor(index);
        }
    }

    #[allow(clippy::too_many_lines, reason = "the key map reads best as one table")]
    fn panel_key(&mut self, key: Key) -> Option<Request> {
        let m = key.mods;
        let (ctrl, alt, shift) = (m.ctrl && !m.alt, m.alt && !m.ctrl, m.shift);
        let plain = !m.ctrl && !m.alt;
        let a = self.active;
        let cmd_empty = self.cmdline.is_empty();
        match key.code {
            KeyCode::F(10) if plain && !shift => return Some(Request::Quit),
            KeyCode::F(1) if plain && !shift => self.show_help(),
            KeyCode::F(9) if plain && !shift => self.options_menu(),
            KeyCode::Tab | KeyCode::BackTab if !m.ctrl && !m.alt => self.active = 1 - a,
            KeyCode::Char('u') if ctrl => {
                self.panels.swap(0, 1);
                self.seq.swap(0, 1);
                self.active = 1 - a;
            }
            KeyCode::Char('r') if ctrl => self.reload(a),
            KeyCode::Char('h') if ctrl => {
                let show = !self.panels[a].show_hidden;
                for panel in &mut self.panels {
                    panel.set_show_hidden(show);
                }
            }
            KeyCode::F(n @ 3..=7) if ctrl && !shift => {
                let key = [SortKey::Name, SortKey::Extension, SortKey::Modified, SortKey::Size, SortKey::Unsorted]
                    [usize::from(n - 3)];
                self.panels[a].set_sort(key);
            }
            KeyCode::Char(c @ '1'..='3') if ctrl => {
                let view = [ViewMode::Brief, ViewMode::Medium, ViewMode::Full][usize::from(c as u8 - b'1')];
                self.panels[a].set_view(view);
            }
            KeyCode::Char('\\') if ctrl => self.load(a, PathBuf::from("/"), None),
            KeyCode::PageUp if ctrl => self.go_parent(),
            KeyCode::PageDown if ctrl => {
                if self.panels[a].current().is_some_and(|e| e.is_dir_like() && !e.is_parent()) {
                    return self.enter();
                }
            }
            KeyCode::F(1) if alt => self.location_menu(0),
            KeyCode::F(2) if alt => self.location_menu(1),
            KeyCode::F(12) if alt => self.dir_history_menu(),
            KeyCode::F(8) if alt => self.command_history_menu(),
            KeyCode::Char('o') if ctrl => return Some(Request::UserScreen),
            KeyCode::Insert if plain => {
                self.panels[a].toggle_current();
                self.panels[a].move_cursor(1);
            }
            KeyCode::Up | KeyCode::Down if plain && shift => {
                self.panels[a].toggle_current();
                self.panels[a].move_cursor(if key.code == KeyCode::Up { -1 } else { 1 });
            }
            KeyCode::F(3) if plain && !shift => return self.view_current(),
            KeyCode::F(4) if plain && !shift => return self.edit_current(),
            KeyCode::F(5) if plain && !shift => self.copy_dialog(false),
            KeyCode::F(6) if plain && !shift => self.copy_dialog(true),
            KeyCode::F(6) if plain && shift => self.rename_dialog(),
            KeyCode::F(7) if plain && !shift => self.mkdir_dialog(),
            KeyCode::F(8) if plain => self.delete_dialog(!shift),
            KeyCode::Delete if plain && cmd_empty => self.delete_dialog(!shift),
            KeyCode::Enter | KeyCode::Char('j') if ctrl => self.insert_current_name(),
            KeyCode::Char('f') if ctrl => {
                if let Some(path) = self.panels[a].current_path() {
                    self.cmdline.insert_str(&(quote(&path.to_string_lossy()) + " "));
                }
            }
            KeyCode::Char('[') if ctrl => self.insert_panel_path(0),
            KeyCode::Char(']') if ctrl => self.insert_panel_path(1),
            KeyCode::Char('e') if ctrl => self.history_step(true),
            KeyCode::Char('x') if ctrl => self.history_step(false),
            KeyCode::Char('y') if ctrl => self.cmdline.clear(),
            KeyCode::Char(c) if alt && !c.is_control() => {
                let panel = &mut self.panels[a];
                let pattern = c.to_string();
                if let Some(index) = panel.find_prefix(&pattern, panel.cursor, true) {
                    panel.set_cursor(index);
                }
                self.quick = Some(pattern);
            }
            KeyCode::Enter if plain => {
                return if cmd_empty { self.enter() } else { self.execute() };
            }
            KeyCode::Esc => self.cmdline.clear(),
            KeyCode::Up if plain => self.panels[a].move_cursor(-1),
            KeyCode::Down if plain => self.panels[a].move_cursor(1),
            KeyCode::PageUp if plain => self.panels[a].page_up(),
            KeyCode::PageDown if plain => self.panels[a].page_down(),
            KeyCode::Left | KeyCode::Right if plain => {
                let right = key.code == KeyCode::Right;
                if !cmd_empty {
                    if right { self.cmdline.right() } else { self.cmdline.left() }
                } else if self.panels[a].view == ViewMode::Full {
                    // Lynx-like motion.
                    if right {
                        if self.panels[a].current().is_some_and(|e| e.is_dir_like() && !e.is_parent()) {
                            return self.enter();
                        }
                    } else {
                        self.go_parent();
                    }
                } else {
                    self.panels[a].column_step(right);
                }
            }
            KeyCode::Home if plain => {
                if cmd_empty {
                    self.panels[a].set_cursor(0);
                } else {
                    self.cmdline.home();
                }
            }
            KeyCode::End if plain => {
                if cmd_empty {
                    let last = self.panels[a].entries().len().saturating_sub(1);
                    self.panels[a].set_cursor(last);
                } else {
                    self.cmdline.end();
                }
            }
            KeyCode::Backspace if plain => self.cmdline.backspace(),
            KeyCode::Delete if plain => self.cmdline.delete(),
            KeyCode::Char(c @ ('+' | '-' | '*')) if plain && (cmd_empty || key.keypad) => match c {
                '+' => self.select_dialog(true),
                '-' => self.select_dialog(false),
                _ => self.panels[a].invert_selection(),
            },
            KeyCode::Char(c) if plain && !c.is_control() => {
                self.history_pos = None;
                self.cmdline.insert(c);
            }
            _ => {}
        }
        None
    }

    fn layer_key(&mut self, key: Key) -> Option<Request> {
        let ctrl = key.mods.ctrl;
        match self.layers.last_mut()? {
            Layer::Input(dialog, _) => match key.code {
                KeyCode::Esc => {
                    self.layers.pop();
                }
                KeyCode::Enter => {
                    if let Some(Layer::Input(dialog, purpose)) = self.layers.pop() {
                        return self.on_input(&dialog.field.text(), purpose);
                    }
                }
                KeyCode::Backspace => dialog.field.backspace(),
                KeyCode::Delete => dialog.field.delete(),
                KeyCode::Left => dialog.field.left(),
                KeyCode::Right => dialog.field.right(),
                KeyCode::Home => dialog.field.home(),
                KeyCode::End => dialog.field.end(),
                KeyCode::Char('y') if ctrl => dialog.field.clear(),
                KeyCode::Char(c) if !ctrl && !key.mods.alt && !c.is_control() => dialog.field.insert(c),
                _ => {}
            },
            Layer::Confirm(dialog, _) => {
                let chosen = match key.code {
                    KeyCode::Esc => {
                        self.layers.pop();
                        return None;
                    }
                    KeyCode::Left | KeyCode::BackTab => {
                        dialog.prev();
                        None
                    }
                    KeyCode::Right | KeyCode::Tab => {
                        dialog.next();
                        None
                    }
                    KeyCode::Enter => Some(dialog.focus),
                    KeyCode::Char(c) if !ctrl => dialog.hotkey(c),
                    _ => None,
                };
                if let Some(index) = chosen
                    && let Some(Layer::Confirm(_, purpose)) = self.layers.pop()
                {
                    self.on_confirm(index, purpose);
                }
            }
            Layer::Menu(menu, _) => match key.code {
                KeyCode::Esc => {
                    self.layers.pop();
                }
                KeyCode::Up => menu.move_by(-1),
                KeyCode::Down => menu.move_by(1),
                KeyCode::PageUp => menu.page_up(),
                KeyCode::PageDown => menu.page_down(),
                KeyCode::Home => menu.home(),
                KeyCode::End => menu.end(),
                KeyCode::Enter => {
                    if let Some(Layer::Menu(menu, purpose)) = self.layers.pop() {
                        return self.on_menu(menu.selected, purpose);
                    }
                }
                KeyCode::Char(c) if !ctrl && !c.is_control() => menu.jump(c),
                _ => {}
            },
            Layer::Progress(_) => {
                if key.code == KeyCode::Esc
                    && let Some(cancel) = &self.job
                {
                    cancel.store(true, Ordering::Relaxed);
                }
            }
            Layer::Text(view) => match key.code {
                KeyCode::Up => view.scroll_by(-1),
                KeyCode::Down => view.scroll_by(1),
                KeyCode::PageUp => view.scroll_by(-isize::try_from(view.page()).unwrap_or(1)),
                KeyCode::PageDown => view.scroll_by(isize::try_from(view.page()).unwrap_or(1)),
                KeyCode::Home => view.scroll = 0,
                KeyCode::End => view.scroll_by(isize::MAX / 2),
                KeyCode::Esc | KeyCode::Enter | KeyCode::F(1 | 10) => {
                    self.layers.pop();
                }
                _ => {}
            },
        }
        None
    }

    /// Handles a mouse event.
    pub fn handle_mouse(&mut self, mouse: Mouse) -> Outcome {
        if !self.layers.is_empty() {
            return Outcome::default();
        }
        self.quick = None;
        match mouse.kind {
            MouseKind::Left | MouseKind::Right => {
                if mouse.y == self.key_bar_y
                    && let Some(i) = self.key_bar.iter().position(|&(x, w)| mouse.x >= x && mouse.x < x + w)
                {
                    let n = u8::try_from(i + 1).unwrap_or(1);
                    return self.handle_key(Key::plain(KeyCode::F(n)));
                }
                for side in 0..2 {
                    if !self.geometry[side].area.contains((mouse.x, mouse.y).into()) {
                        continue;
                    }
                    self.active = side;
                    if let Some(index) = self.geometry[side].hit(&self.panels[side], mouse.x, mouse.y) {
                        let double = self.last_click.is_some_and(|(at, s, i)| {
                            s == side && i == index && at.elapsed() < Duration::from_millis(400)
                        });
                        self.panels[side].set_cursor(index);
                        if mouse.kind == MouseKind::Right {
                            self.panels[side].toggle_current();
                            self.last_click = None;
                        } else if double {
                            self.last_click = None;
                            return Outcome { redraw: true, request: self.enter() };
                        } else {
                            self.last_click = Some((Instant::now(), side, index));
                        }
                    }
                    return Outcome::redraw();
                }
                Outcome::default()
            }
            MouseKind::ScrollUp | MouseKind::ScrollDown => {
                let delta = if mouse.kind == MouseKind::ScrollUp { -3 } else { 3 };
                for side in 0..2 {
                    if self.geometry[side].area.contains((mouse.x, mouse.y).into()) {
                        self.panels[side].move_cursor(delta);
                        return Outcome::redraw();
                    }
                }
                Outcome::default()
            }
        }
    }

    // ---- navigation ------------------------------------------------------

    fn enter(&mut self) -> Option<Request> {
        let a = self.active;
        let panel = &self.panels[a];
        let entry = panel.current()?.clone();
        if entry.is_parent() {
            self.go_parent();
            return None;
        }
        let path = panel.path.join(&entry.name);
        if entry.is_dir_like() {
            self.load(a, path, None);
            None
        } else if entry.is_executable() {
            Some(Request::Shell { command: format!("./{}", quote(&entry.display)), cwd: panel.path.clone() })
        } else {
            Some(Request::Open(path))
        }
    }

    fn go_parent(&mut self) {
        let a = self.active;
        let panel = &self.panels[a];
        if let Some(parent) = panel.path.parent() {
            let focus = panel.path.file_name().map(std::ffi::OsStr::to_os_string);
            self.load(a, parent.to_path_buf(), focus);
        }
    }

    /// Expands `~` and makes `text` absolute against the active panel.
    fn resolve(&self, text: &str) -> PathBuf {
        let text = text.trim();
        let text = text
            .strip_prefix('"')
            .and_then(|t| t.strip_suffix('"'))
            .or_else(|| text.strip_prefix('\'').and_then(|t| t.strip_suffix('\'')))
            .unwrap_or(text);
        let home = self.home.clone().unwrap_or_else(|| PathBuf::from("/"));
        let path = if text == "~" {
            home
        } else if let Some(rest) = text.strip_prefix("~/") {
            home.join(rest)
        } else {
            self.panels[self.active].path.join(text)
        };
        normalize(&path)
    }

    fn execute(&mut self) -> Option<Request> {
        let command = self.cmdline.text().trim().to_string();
        self.cmdline.clear();
        self.history_pos = None;
        if command.is_empty() {
            return None;
        }
        self.history.retain(|c| *c != command);
        self.history.push(command.clone());
        if command == "cd" || command.starts_with("cd ") {
            let arg = command[2..].trim();
            let target = match arg {
                "" => self.home.clone().unwrap_or_else(|| PathBuf::from("/")),
                "-" => {
                    let history = &self.panels[self.active].history;
                    history.iter().rev().nth(1).cloned().unwrap_or_else(|| self.panels[self.active].path.clone())
                }
                _ => self.resolve(arg),
            };
            if target.is_dir() {
                self.load(self.active, target, None);
            } else {
                self.message("cd", vec![format!("Adresář {} neexistuje", target.display())]);
            }
            return None;
        }
        Some(Request::Shell { command, cwd: self.panels[self.active].path.clone() })
    }

    /// Reloads both panels after an external command may have changed them.
    pub fn after_external(&mut self) {
        self.reload(0);
        self.reload(1);
    }

    fn history_step(&mut self, back: bool) {
        if self.history.is_empty() {
            return;
        }
        let last = self.history.len() - 1;
        let pos = match (self.history_pos, back) {
            (None, true) => Some(last),
            (Some(p), true) => Some(p.saturating_sub(1)),
            (Some(p), false) if p < last => Some(p + 1),
            (_, false) => None,
        };
        self.history_pos = pos;
        match pos {
            Some(p) => self.cmdline.set(&self.history[p]),
            None => self.cmdline.clear(),
        }
    }

    fn insert_current_name(&mut self) {
        let panel = &self.panels[self.active];
        if let Some(entry) = panel.current() {
            let name = if entry.is_parent() { "..".to_string() } else { quote(&entry.display) };
            self.cmdline.insert_str(&(name + " "));
        }
    }

    fn insert_panel_path(&mut self, side: usize) {
        let path = self.panels[side].path.to_string_lossy().into_owned();
        self.cmdline.insert_str(&(quote(&path) + " "));
    }

    fn view_current(&mut self) -> Option<Request> {
        let panel = &self.panels[self.active];
        let entry = panel.current()?;
        if entry.is_dir_like() {
            return None;
        }
        Some(Request::View(panel.path.join(&entry.name)))
    }

    fn edit_current(&mut self) -> Option<Request> {
        let panel = &self.panels[self.active];
        let entry = panel.current()?;
        if entry.is_dir_like() {
            return None;
        }
        Some(Request::Edit(panel.path.join(&entry.name)))
    }

    // ---- dialogs -----------------------------------------------------------

    fn message(&mut self, title: &str, lines: Vec<String>) {
        self.message_with(title, lines, true);
    }

    fn message_with(&mut self, title: &str, lines: Vec<String>, danger: bool) {
        self.layers.push(Layer::Confirm(ConfirmDialog::message(title, lines, danger), ConfirmPurpose::Info));
    }

    fn show_help(&mut self) {
        let lines = help::LINES.iter().map(|l| (*l).to_string()).collect();
        self.layers.push(Layer::Text(TextView::new("Nápověda nearmc", lines)));
    }

    /// Paths of what an operation acts on, and a short description of them.
    fn targets(&self) -> (Vec<PathBuf>, String) {
        let panel = &self.panels[self.active];
        let targets = panel.targets();
        let paths: Vec<PathBuf> = targets.iter().map(|e| panel.path.join(&e.name)).collect();
        let what = match targets.as_slice() {
            [one] => format!("„{}“", one.display),
            many => format!("{} {}", many.len(), plural(many.len(), "položku", "položky", "položek")),
        };
        (paths, what)
    }

    fn copy_dialog(&mut self, move_items: bool) {
        let (sources, what) = self.targets();
        if sources.is_empty() {
            return;
        }
        let other = &self.panels[1 - self.active].path;
        let mut target = other.to_string_lossy().into_owned();
        if !target.ends_with('/') {
            target.push('/');
        }
        let (title, verb) = if move_items { ("Přesunout", "Přesunout") } else { ("Kopírovat", "Kopírovat") };
        let dialog = InputDialog::new(title, &format!("{verb} {what} do:"), &target);
        let side = self.active;
        self.layers.push(Layer::Input(dialog, InputPurpose::Copy { sources, move_items, side }));
    }

    fn rename_dialog(&mut self) {
        let panel = &self.panels[self.active];
        let Some(entry) = panel.current().filter(|e| !e.is_parent()) else { return };
        let from = panel.path.join(&entry.name);
        let dialog = InputDialog::new("Přejmenovat", &format!("Nový název pro „{}“:", entry.display), &entry.display);
        self.layers.push(Layer::Input(dialog, InputPurpose::Rename(from)));
    }

    fn mkdir_dialog(&mut self) {
        let dialog = InputDialog::new("Nový adresář", "Název adresáře (může být i a/b/c):", "");
        self.layers.push(Layer::Input(dialog, InputPurpose::Mkdir));
    }

    fn select_dialog(&mut self, select: bool) {
        let (title, prompt) = if select {
            ("Vybrat", "Vybrat soubory podle masky (např. *.rs,*.toml):")
        } else {
            ("Odznačit", "Odznačit soubory podle masky:")
        };
        let dialog = InputDialog::new(title, prompt, "*");
        self.layers.push(Layer::Input(dialog, InputPurpose::Select(select)));
    }

    fn delete_dialog(&mut self, to_trash: bool) {
        let (paths, what) = self.targets();
        if paths.is_empty() {
            return;
        }
        let (title, line, button) = if to_trash {
            ("Do koše", format!("Přesunout {what} do koše?"), "Do koše")
        } else {
            ("Trvale smazat", format!("Trvale smazat {what}? Nelze vrátit."), "Smazat")
        };
        let dialog = ConfirmDialog::new(title, vec![line], &[button, "Zrušit"], !to_trash);
        let side = self.active;
        self.layers.push(Layer::Confirm(dialog, ConfirmPurpose::Delete { paths, to_trash, side }));
    }

    fn on_input(&mut self, text: &str, purpose: InputPurpose) -> Option<Request> {
        if text.trim().is_empty() {
            return None;
        }
        let a = self.active;
        match purpose {
            InputPurpose::Mkdir => {
                let path = self.resolve(text);
                match ops::mkdir(&path) {
                    Ok(()) => {
                        // Put the cursor on the first new component in this panel.
                        let focus = path
                            .strip_prefix(&self.panels[a].path)
                            .ok()
                            .and_then(|rest| rest.components().next())
                            .map(|c| c.as_os_str().to_os_string());
                        self.reload_focus(a, focus);
                    }
                    Err(err) => self.message("Nový adresář", vec![path.display().to_string(), err.to_string()]),
                }
            }
            InputPurpose::Rename(from) => {
                let to = from.parent().map_or_else(|| self.resolve(text), |dir| normalize(&dir.join(text.trim())));
                match ops::rename(&from, &to) {
                    Ok(()) => {
                        let focus = to.file_name().map(std::ffi::OsStr::to_os_string);
                        self.reload_focus(a, focus);
                        let other = 1 - a;
                        self.reload(other);
                    }
                    Err(err) => self.message("Přejmenovat", vec![to.display().to_string(), err.to_string()]),
                }
            }
            InputPurpose::Copy { sources, move_items, side } => {
                let target = self.resolve(text);
                let title = if move_items { "Přesun" } else { "Kopírování" };
                self.start_job(title, side, move |cancel, progress| {
                    ops::copy(&sources, &target, move_items, cancel, progress)
                });
            }
            InputPurpose::Select(select) => {
                self.panels[a].select_mask(text.trim(), select, false);
            }
        }
        None
    }

    fn on_confirm(&mut self, index: usize, purpose: ConfirmPurpose) {
        match purpose {
            ConfirmPurpose::Info => {}
            ConfirmPurpose::Delete { paths, to_trash, side } => {
                if index == 0 {
                    let title = if to_trash { "Přesun do koše" } else { "Mazání" };
                    self.start_job(title, side, move |cancel, progress| {
                        ops::delete(&paths, to_trash, cancel, progress)
                    });
                }
            }
        }
    }

    // ---- menus -------------------------------------------------------------

    fn location_menu(&mut self, side: usize) {
        let mut items = Vec::new();
        let mut paths = Vec::new();
        if let Some(home) = &self.home {
            items.push(MenuItem::new("~   Domovský adresář", home.to_string_lossy()));
            paths.push(home.clone());
        }
        items.push(MenuItem::new("/   Kořen", "/"));
        paths.push(PathBuf::from("/"));
        for mount in mounts::list() {
            let path_text = mount.path.to_string_lossy().into_owned();
            // WSL mounts Windows drives as /mnt/c, /mnt/d, …
            let label = match path_text.strip_prefix("/mnt/") {
                Some(letter) if letter.len() == 1 => format!("{}:  Windows disk", letter.to_uppercase()),
                _ => path_text.clone(),
            };
            items.push(MenuItem::new(label, format!("{path_text}  {}", mount.fs_type)));
            paths.push(mount.path);
        }
        let other = self.panels[1 - side].path.clone();
        items.push(MenuItem::new("⇄   Druhý panel", other.to_string_lossy()));
        paths.push(other);
        let current = &self.panels[side].path;
        let selected = paths
            .iter()
            .enumerate()
            .filter(|(_, p)| current.starts_with(p))
            .max_by_key(|(_, p)| p.components().count())
            .map_or(0, |(i, _)| i);
        let title = if side == 0 { "Levý panel" } else { "Pravý panel" };
        let menu = Menu::new(title, items).with_selected(selected);
        self.layers.push(Layer::Menu(menu, MenuPurpose::Location(side, paths)));
    }

    fn dir_history_menu(&mut self) {
        let panel = &self.panels[self.active];
        let paths: Vec<PathBuf> = panel.history.iter().rev().cloned().collect();
        if paths.is_empty() {
            return;
        }
        let items = paths.iter().map(|p| MenuItem::new(panel_ui::display_path(p, self.home.as_deref()), "")).collect();
        let menu = Menu::new("Historie adresářů", items).with_selected(usize::from(paths.len() > 1));
        self.layers.push(Layer::Menu(menu, MenuPurpose::DirHistory(paths)));
    }

    fn command_history_menu(&mut self) {
        let commands: Vec<String> = self.history.iter().rev().cloned().collect();
        if commands.is_empty() {
            return self.message_with("Historie příkazů", vec!["Zatím žádné příkazy.".to_string()], false);
        }
        let items = commands.iter().map(|c| MenuItem::new(c.clone(), "")).collect();
        self.layers.push(Layer::Menu(Menu::new("Historie příkazů", items), MenuPurpose::CommandHistory(commands)));
    }

    fn options_menu(&mut self) {
        let panel = &self.panels[self.active];
        let brief = |label: &str| label.split(" (").next().unwrap_or(label).to_string();
        let sort = format!("{}{}", panel.sort.key.label(), if panel.sort.reverse { " ↓" } else { "" });
        let entries = [
            (OptionItem::Style, "Styl čar", brief(self.theme.style.label())),
            (OptionItem::Palette, "Barvy", self.theme.palette.label().to_string()),
            (OptionItem::View, "Režim zobrazení", brief(panel.view.label())),
            (OptionItem::Sort, "Řazení", sort),
            (OptionItem::Hidden, "Skryté soubory", if panel.show_hidden { "zobrazeny" } else { "skryty" }.to_string()),
            (OptionItem::Help, "Nápověda", "F1".to_string()),
            (OptionItem::Quit, "Konec", "F10".to_string()),
        ];
        let items = entries.iter().map(|(_, label, hint)| MenuItem::new(*label, hint.clone())).collect();
        let actions = entries.iter().map(|(item, ..)| *item).collect();
        self.layers.push(Layer::Menu(Menu::new("Nastavení", items), MenuPurpose::Options(actions)));
    }

    fn on_menu(&mut self, index: usize, purpose: MenuPurpose) -> Option<Request> {
        let a = self.active;
        match purpose {
            MenuPurpose::Location(side, paths) => {
                if let Some(path) = paths.get(index) {
                    self.active = side;
                    self.load(side, path.clone(), None);
                }
            }
            MenuPurpose::DirHistory(paths) => {
                if let Some(path) = paths.get(index) {
                    self.load(a, path.clone(), None);
                }
            }
            MenuPurpose::CommandHistory(commands) => {
                if let Some(command) = commands.get(index) {
                    self.cmdline.set(command);
                }
            }
            MenuPurpose::Options(actions) => match actions.get(index) {
                Some(OptionItem::Style) => {
                    let items = LineStyle::ALL.iter().map(|s| MenuItem::new(s.label(), "")).collect();
                    let current = LineStyle::ALL.iter().position(|s| *s == self.theme.style).unwrap_or(0);
                    self.layers
                        .push(Layer::Menu(Menu::new("Styl čar", items).with_selected(current), MenuPurpose::Styles));
                }
                Some(OptionItem::Palette) => {
                    let items = PaletteKind::ALL.iter().map(|p| MenuItem::new(p.label(), "")).collect();
                    let current = PaletteKind::ALL.iter().position(|p| *p == self.theme.palette).unwrap_or(0);
                    self.layers
                        .push(Layer::Menu(Menu::new("Barvy", items).with_selected(current), MenuPurpose::Palettes));
                }
                Some(OptionItem::View) => {
                    let items = ViewMode::ALL
                        .iter()
                        .enumerate()
                        .map(|(i, v)| MenuItem::new(v.label(), format!("Ctrl+{}", i + 1)))
                        .collect();
                    let current = ViewMode::ALL.iter().position(|v| *v == self.panels[a].view).unwrap_or(0);
                    self.layers.push(Layer::Menu(
                        Menu::new("Režim zobrazení", items).with_selected(current),
                        MenuPurpose::Views,
                    ));
                }
                Some(OptionItem::Sort) => {
                    let items = SortKey::ALL
                        .iter()
                        .enumerate()
                        .map(|(i, k)| MenuItem::new(k.label(), format!("Ctrl+F{}", i + 3)))
                        .collect();
                    let current = SortKey::ALL.iter().position(|k| *k == self.panels[a].sort.key).unwrap_or(0);
                    self.layers
                        .push(Layer::Menu(Menu::new("Řazení", items).with_selected(current), MenuPurpose::Sorts));
                }
                Some(OptionItem::Hidden) => {
                    let show = !self.panels[a].show_hidden;
                    for panel in &mut self.panels {
                        panel.set_show_hidden(show);
                    }
                }
                Some(OptionItem::Help) => self.show_help(),
                Some(OptionItem::Quit) => return Some(Request::Quit),
                None => {}
            },
            MenuPurpose::Styles => {
                if let Some(style) = LineStyle::ALL.get(index) {
                    self.theme = Theme::new(*style, self.theme.palette);
                }
            }
            MenuPurpose::Palettes => {
                if let Some(palette) = PaletteKind::ALL.get(index) {
                    self.theme = Theme::new(self.theme.style, *palette);
                }
            }
            MenuPurpose::Views => {
                if let Some(view) = ViewMode::ALL.get(index) {
                    self.panels[a].set_view(*view);
                }
            }
            MenuPurpose::Sorts => {
                if let Some(key) = SortKey::ALL.get(index) {
                    self.panels[a].set_sort(*key);
                }
            }
        }
        None
    }

    // ---- drawing -------------------------------------------------------------

    /// `user@host:path$ `, with the path shortened to leave room for typing.
    fn prompt(&self, width: u16) -> String {
        let path = panel_ui::display_path(&self.panels[self.active].path, self.home.as_deref());
        let room = usize::from(width / 2).saturating_sub(draw::width(&self.user_host) + 3).max(8);
        format!("{}:{}$ ", self.user_host, draw::fit_left(&path, room, '…'))
    }

    /// Draws everything. Returns where the text cursor should be.
    pub fn render(&mut self, area: Rect, buf: &mut Buffer) -> Option<(u16, u16)> {
        let theme = self.theme;
        let c = &theme.colors;
        draw::fill(buf, area, Theme::style(c.cmd_fg, c.screen_bg));
        if area.width < 40 || area.height < 10 {
            draw::text(buf, area.x, area.y, "Okno je příliš malé", area.width, Theme::style(c.cmd_fg, c.screen_bg));
            return None;
        }
        let panels_h = area.height - 2;
        let left_w = area.width / 2;
        let rects = [
            Rect::new(area.x, area.y, left_w, panels_h),
            Rect::new(area.x + left_w, area.y, area.width - left_w, panels_h),
        ];
        let home = self.home.clone();
        for side in 0..2 {
            let active = side == self.active;
            self.geometry[side] =
                panel_ui::render(buf, rects[side], &mut self.panels[side], active, &theme, home.as_deref());
        }
        let prompt = self.prompt(area.width);
        let cmd_area = Rect::new(area.x, area.y + panels_h, area.width, 1);
        let mut cursor = Some(dialog::command_line(buf, cmd_area, &prompt, &self.cmdline, &theme));
        self.key_bar_y = area.y + area.height - 1;
        self.key_bar = dialog::key_bar(buf, Rect::new(area.x, self.key_bar_y, area.width, 1), &KEY_LABELS, &theme);
        if let Some(pattern) = &self.quick {
            cursor = Some(panel_ui::quick_search(buf, rects[self.active], pattern, &theme));
        }
        for layer in &mut self.layers {
            cursor = match layer {
                Layer::Input(dialog, _) => Some(dialog.render(buf, area, &theme)),
                Layer::Confirm(dialog, _) => {
                    dialog.render(buf, area, &theme);
                    None
                }
                Layer::Menu(menu, _) => {
                    menu.render(buf, area, &theme);
                    None
                }
                Layer::Progress(view) => {
                    view.render(buf, area, &theme);
                    None
                }
                Layer::Text(view) => {
                    view.render(buf, area, &theme);
                    None
                }
            };
        }
        cursor
    }
}

/// Lexically resolves `.` and `..` (without touching the file system, so
/// symlinked parents behave like the shell's `cd`).
fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    if out.as_os_str().is_empty() { PathBuf::from("/") } else { out }
}

/// Quotes a name for the shell when needed.
fn quote(text: &str) -> String {
    let safe = |c: char| c.is_alphanumeric() || "._-/+=:,@%".contains(c);
    if !text.is_empty() && text.chars().all(safe) {
        text.to_string()
    } else {
        format!("'{}'", text.replace('\'', "'\\''"))
    }
}

fn user_host() -> String {
    let user = std::env::var("USER").ok().filter(|u| !u.is_empty()).or_else(current_user).unwrap_or_default();
    let host = std::fs::read_to_string("/etc/hostname").map_or_else(|_| String::new(), |h| h.trim().to_string());
    match (user.is_empty(), host.is_empty()) {
        (false, false) => format!("{user}@{host}"),
        (false, true) => user,
        (true, _) => host,
    }
}

#[cfg(unix)]
fn current_user() -> Option<String> {
    uzers::get_current_username().map(|u| u.to_string_lossy().into_owned())
}

#[cfg(not(unix))]
fn current_user() -> Option<String> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::Mods;

    #[test]
    fn normalizing_and_quoting() {
        assert_eq!(normalize(Path::new("/a/b/../c/./d")), PathBuf::from("/a/c/d"));
        assert_eq!(normalize(Path::new("/..")), PathBuf::from("/"));
        assert_eq!(quote("plain.txt"), "plain.txt");
        assert_eq!(quote("with space"), "'with space'");
        assert_eq!(quote("it's"), "'it'\\''s'");
    }

    fn app_in(dir: &Path) -> App {
        let mut app =
            App::new(Options { left: dir.to_path_buf(), right: dir.to_path_buf(), config_path: None, waker: None });
        settle(&mut app);
        app
    }

    /// Waits for background listings and jobs.
    fn settle(app: &mut App) {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            app.poll();
            if !app.busy() || Instant::now() > deadline {
                break;
            }
            thread::sleep(Duration::from_millis(5));
        }
    }

    fn screen(app: &mut App) -> String {
        let area = Rect::new(0, 0, 100, 30);
        let mut buf = Buffer::empty(area);
        app.render(area, &mut buf);
        let mut text = String::new();
        for y in 0..area.height {
            for x in 0..area.width {
                text.push_str(buf[(x, y)].symbol());
            }
            text.push('\n');
        }
        text
    }

    fn press(app: &mut App, code: KeyCode, mods: Mods) -> Outcome {
        app.handle_key(Key::new(code, mods))
    }

    fn type_text(app: &mut App, text: &str) {
        for c in text.chars() {
            press(app, KeyCode::Char(c), Mods::NONE);
        }
    }

    fn fixture() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("alpha")).unwrap();
        std::fs::create_dir(dir.path().join("beta")).unwrap();
        std::fs::write(dir.path().join("notes.txt"), b"hello").unwrap();
        std::fs::write(dir.path().join("readme.md"), b"# hi").unwrap();
        dir
    }

    #[test]
    fn shows_both_panels_and_navigates() {
        let dir = fixture();
        let mut app = app_in(dir.path());
        let text = screen(&mut app);
        assert!(text.contains("alpha") && text.contains("notes.txt"), "{text}");
        assert!(text.contains("Konec"));
        // Quick search Alt+b goes to "beta", Enter goes inside.
        press(&mut app, KeyCode::Char('b'), Mods::ALT);
        assert_eq!(app.panel(0).current().unwrap().display, "beta");
        press(&mut app, KeyCode::Enter, Mods::NONE);
        settle(&mut app);
        assert_eq!(app.panel(0).path, dir.path().join("beta"));
        // Left (lynx-like) goes back up, with the cursor on "beta".
        press(&mut app, KeyCode::Left, Mods::NONE);
        settle(&mut app);
        assert_eq!(app.panel(0).path, dir.path());
        assert_eq!(app.panel(0).current().unwrap().display, "beta");
    }

    #[test]
    fn quick_search_rejects_unmatched_characters() {
        let dir = fixture();
        let mut app = app_in(dir.path());
        press(&mut app, KeyCode::Char('r'), Mods::ALT);
        press(&mut app, KeyCode::Char('z'), Mods::NONE);
        assert_eq!(app.quick.as_deref(), Some("r"));
        assert_eq!(app.panel(0).current().unwrap().display, "readme.md");
        press(&mut app, KeyCode::Esc, Mods::NONE);
        assert!(app.quick.is_none());
    }

    #[test]
    fn mkdir_rename_copy_and_delete() {
        let dir = fixture();
        let mut app = app_in(dir.path());
        press(&mut app, KeyCode::F(7), Mods::NONE);
        type_text(&mut app, "new/inner");
        press(&mut app, KeyCode::Enter, Mods::NONE);
        settle(&mut app);
        assert!(dir.path().join("new/inner").is_dir());
        assert_eq!(app.panel(0).current().unwrap().display, "new");

        press(&mut app, KeyCode::F(6), Mods::SHIFT);
        type_text(&mut app, "renamed");
        press(&mut app, KeyCode::Enter, Mods::NONE);
        settle(&mut app);
        assert!(dir.path().join("renamed/inner").is_dir());

        // Copy notes.txt into alpha (the other panel is in the same dir, so type the target).
        press(&mut app, KeyCode::Char('n'), Mods::ALT);
        press(&mut app, KeyCode::Esc, Mods::NONE);
        press(&mut app, KeyCode::F(5), Mods::NONE);
        type_text(&mut app, "alpha");
        press(&mut app, KeyCode::Enter, Mods::NONE);
        settle(&mut app);
        assert_eq!(std::fs::read(dir.path().join("alpha/notes.txt")).unwrap(), b"hello");

        // Permanent delete with confirmation.
        press(&mut app, KeyCode::F(8), Mods::SHIFT);
        press(&mut app, KeyCode::Enter, Mods::NONE);
        settle(&mut app);
        assert!(!dir.path().join("notes.txt").exists());
    }

    #[test]
    fn selection_by_mask_and_command_line() {
        let dir = fixture();
        let mut app = app_in(dir.path());
        press(&mut app, KeyCode::Char('+'), Mods::NONE);
        type_text(&mut app, "*.txt,*.md");
        press(&mut app, KeyCode::Enter, Mods::NONE);
        assert_eq!(app.panel(0).selection.len(), 2);
        assert!(screen(&mut app).contains("Vybráno 2"));
        // With text on the command line, + is just a character.
        type_text(&mut app, "echo +");
        assert_eq!(app.cmdline.text(), "echo +");
        let out = press(&mut app, KeyCode::Enter, Mods::NONE);
        assert_eq!(out.request, Some(Request::Shell { command: "echo +".into(), cwd: dir.path().to_path_buf() }));
        type_text(&mut app, "cd alpha");
        press(&mut app, KeyCode::Enter, Mods::NONE);
        settle(&mut app);
        assert_eq!(app.panel(0).path, dir.path().join("alpha"));
    }

    #[test]
    fn every_style_and_palette_renders() {
        let dir = fixture();
        let mut app = app_in(dir.path());
        for style in LineStyle::ALL {
            for palette in PaletteKind::ALL {
                app.theme = Theme::new(style, palette);
                for view in ViewMode::ALL {
                    app.panels[0].set_view(view);
                    let text = screen(&mut app);
                    assert!(text.contains("readme.md"), "{style:?} {palette:?} {view:?}\n{text}");
                }
            }
        }
    }
}
