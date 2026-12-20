//! The application: two panels, the command line, dialogs and background
//! work. Frontend independent: it takes [`Key`]/[`Mouse`] events, draws into
//! a [`Buffer`] and asks the frontend for what only it can do ([`Request`]).

use std::collections::VecDeque;
use std::ffi::OsString;
use std::fmt::Write as _;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use nearmc_core::format::{self, plural};
use nearmc_core::{Entry, LanguageSetting, MaskSet, Panel, SortKey, ViewSpec, t, tf};
use nearmc_ui::dialog::{self, ConfirmDialog, InputDialog, Menu, MenuItem, ProgressView, TextView};
use nearmc_ui::panel::{self as panel_ui, Geometry};
use nearmc_ui::{Buffer, Check, Form, IconSet, LineStyle, PaletteKind, Rect, TextField, Theme, draw};
use nearmc_vfs::ops::{self, Answer, Conflict, Control, DeleteMode, ErrorChoice, Failure, Resolution};
use nearmc_vfs::{DirWatcher, LocalFs, Vfs, mounts};

use nearmc_viewer::Viewer;

use crate::config::{Association, Config, PanelConfig};
use crate::help;
use crate::keymap::{Action as KeyAction, Keymap, Profile, Stroke};
use crate::keys::{Key, KeyCode, Mods, Mouse, MouseKind};
use crate::state::State;
use nearmc_plugins::Operation;

mod archive;
mod colors;
mod compare;
mod editor;
mod find;
mod font;
mod plugins;
mod remote;
mod shell;
mod sides;
mod usermenu;
mod viewer;

use sides::{Side, SideKind};

/// Wakes the frontend's event loop when background work has news.
pub type Waker = Arc<dyn Fn() + Send + Sync>;

/// A list on screen that scrolls as a whole: rows of `area` show entries
/// from `top` on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScrollRegion {
    pub area: Rect,
    pub key: u64,
    pub top: usize,
}

/// Something only the frontend can do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    Quit,
    /// Run a shell command in `cwd`, with the terminal handed over to it.
    Shell {
        command: String,
        cwd: PathBuf,
    },
    /// Show the shell's screen (output of earlier commands); the shell
    /// should be in `cwd`.
    UserScreen {
        cwd: PathBuf,
    },
    View(PathBuf),
    /// Alt+F4: the external editor (`$VISUAL`, `$EDITOR`).
    Edit(PathBuf),
    /// Put this text into the system clipboard.
    Copy(String),
    /// Paste: hand the clipboard's text to [`App::paste`].
    Paste,
    /// Open with the system's default application.
    Open(PathBuf),
    /// Install the running program for the user (the window on Windows,
    /// after [`App::offer_install`]).
    Install,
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
    /// The state (histories, panel directories) goes to `state.toml` beside.
    pub config_path: Option<PathBuf>,
    pub waker: Option<Waker>,
}

/// Auto-refresh after a change: wait for this much quiet…
const REFRESH_QUIET: Duration = Duration::from_millis(200);
/// …but never longer than this (live view during long operations).
const REFRESH_MAX_DELAY: Duration = Duration::from_millis(1000);

/// A progress window appears only for operations that take longer.
const PROGRESS_DELAY: Duration = Duration::from_millis(300);

/// Answers for "the target exists" in the copy dialog, in its order.
const EXISTING: [ops::Existing; 6] = [
    ops::Existing::Ask,
    ops::Existing::Overwrite,
    ops::Existing::Skip,
    ops::Existing::OverwriteOlder,
    ops::Existing::Rename,
    ops::Existing::Append,
];

enum InputPurpose {
    FontSize,
    Mkdir,
    Select(bool),
    Filter(usize),
    /// A palette color (index into `Palette::ROLES`).
    Color(usize),
    /// F9 → Shell → Other…
    Shell,
    /// Shift+F4: a new file for the editor.
    NewFile,
    /// Alt+F8/F5 in the viewer.
    ViewerGoto,
    /// Alt+F8 in the editor.
    EditorGoto,
    /// An answer for a question of a user menu command; the earlier ones.
    UserMenu {
        template: String,
        answers: Vec<String>,
    },
    /// "Nové připojení SFTP…" for this side.
    Connect(usize),
    /// A password or key passphrase for a connection being made.
    Secret(Sender<Option<String>>),
    /// The name for "rename" in a conflict.
    ConflictRename {
        id: u64,
        conflict: Conflict,
        reply: Sender<Answer>,
    },
}

enum ConfirmPurpose {
    Info,
    /// Install / Not now / Do not ask again.
    Install,
    Delete {
        paths: Vec<PathBuf>,
        mode: DeleteMode,
        side: usize,
    },
    /// Cancel a running job? It is paused meanwhile; `resume` when it was
    /// not paused before.
    CancelJob {
        id: u64,
        resume: bool,
    },
    /// Quit although jobs are running?
    Quit,
    /// Trust an unknown server key?
    HostKey(Sender<bool>),
    /// Save the changes before closing the editor?
    EditorClose,
    /// Saving goes on at this stage after a yes.
    EditorSave(editor::SaveStage, editor::AfterSave),
    /// Characters the encoding cannot express: UTF-8, anyway or cancel.
    EditorEncode(editor::AfterSave),
    /// Replace this match? Then the next one.
    EditorReplace {
        query: nearmc_editor::Query,
        with: String,
    },
}

enum FormPurpose {
    /// F7 in the viewer.
    ViewerSearch,
    /// F7 and Ctrl+F7 in the editor.
    EditorSearch,
    EditorReplace,
    /// Shift+F2 in the editor.
    EditorSaveAs,
    /// Alt+F7.
    Find,
    /// F9 → compare directories.
    Compare,
    /// F5, F6, Shift+F5, Shift+F6.
    Transfer {
        sources: Vec<PathBuf>,
        mode: ops::Mode,
        side: usize,
        title: &'static str,
    },
    Conflict {
        id: u64,
        conflict: Conflict,
        reply: Sender<Answer>,
    },
    Failure {
        reply: Sender<ErrorChoice>,
        alternative: bool,
    },
    /// Shift+F1.
    Pack {
        sources: Vec<PathBuf>,
        side: usize,
    },
    /// Alt+F6.
    Link {
        sources: Vec<PathBuf>,
        side: usize,
    },
    /// Ctrl+A: the bits and their check-box states when the form opened.
    Attributes {
        paths: Vec<PathBuf>,
        side: usize,
        initial: Vec<(u32, Check)>,
    },
}

/// Permission bits in the attributes dialog, with their form keys.
#[cfg(unix)]
const MODE_BITS: &[(u32, &str)] = &[
    (0o400, "ur"),
    (0o200, "uw"),
    (0o100, "ux"),
    (0o040, "gr"),
    (0o020, "gw"),
    (0o010, "gx"),
    (0o004, "or"),
    (0o002, "ow"),
    (0o001, "ox"),
    (0o4000, "suid"),
    (0o2000, "sgid"),
    (0o1000, "sticky"),
];
/// Elsewhere a file is only writable or read-only.
#[cfg(not(unix))]
const MODE_BITS: &[(u32, &str)] = &[(0o222, "write")];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum JobKind {
    Copy,
    Move,
    Delete(DeleteMode),
    Link,
    Chmod,
    Sizes,
    Compare,
    /// Unpacking from an archive (F5).
    Extract,
    /// Unpacking one file to show it (F3).
    Peek,
    /// Making an archive or adding to one.
    Pack,
    /// Downloading one file from a server to show it (F3).
    Fetch,
    /// F7 on a server.
    Mkdir,
    /// A plugin's command (F11).
    Plugin,
}

/// A running operation.
struct Job {
    id: u64,
    kind: JobKind,
    title: String,
    control: Arc<Control>,
    progress: ops::Progress,
    side: usize,
    /// Where the cursor goes when it is done (the new name after a rename).
    focus: Option<OsString>,
    started: Instant,
    /// When the progress window appears if it still runs (`None`: shown,
    /// or sent to the background).
    show_at: Option<Instant>,
    paused_since: Option<Instant>,
    paused_total: Duration,
    /// (time, bytes done) over the last seconds, for the speed.
    samples: VecDeque<(Instant, u64)>,
    /// The operation plugin hooks are told the end of.
    hook: Option<plugins::HookOp>,
}

impl Job {
    fn record(&mut self, progress: ops::Progress) {
        let now = Instant::now();
        self.samples.push_back((now, progress.done_bytes));
        while self.samples.len() > 2 && self.samples.front().is_some_and(|&(t, _)| now - t > Duration::from_secs(5)) {
            self.samples.pop_front();
        }
        self.progress = progress;
    }

    fn set_paused(&mut self, paused: bool) {
        if paused == self.control.is_paused() {
            return;
        }
        self.control.set_paused(paused);
        if paused {
            self.paused_since = Some(Instant::now());
        } else if let Some(since) = self.paused_since.take() {
            self.paused_total += since.elapsed();
            self.samples.clear();
        }
    }

    /// Time spent working (pauses left out).
    fn running(&self) -> Duration {
        let paused = self.paused_total + self.paused_since.map_or(Duration::ZERO, |t| t.elapsed());
        self.started.elapsed().saturating_sub(paused)
    }

    /// Bytes per second over the last seconds.
    #[allow(clippy::cast_precision_loss, reason = "a speed estimate")]
    fn speed(&self) -> Option<f64> {
        let (&(t0, b0), &(t1, b1)) = (self.samples.front()?, self.samples.back()?);
        let seconds = (t1 - t0).as_secs_f64();
        (seconds >= 0.5 && b1 >= b0).then(|| (b1 - b0) as f64 / seconds)
    }

    #[allow(clippy::cast_precision_loss, reason = "a progress fraction")]
    fn fraction(&self) -> f64 {
        let p = &self.progress;
        if p.total_bytes > 0 {
            p.done_bytes as f64 / p.total_bytes as f64
        } else if p.total_items > 0 {
            p.done_items as f64 / p.total_items as f64
        } else {
            0.0
        }
    }

    fn view(&self, focus: usize) -> ProgressView {
        let p = &self.progress;
        let verb = match self.kind {
            JobKind::Copy => t!("Kopíruji", "Copying"),
            JobKind::Move => t!("Přesouvám", "Moving"),
            JobKind::Delete(DeleteMode::Trash) => t!("Přesouvám do koše", "Moving to trash"),
            JobKind::Delete(DeleteMode::Permanent) => t!("Mažu", "Deleting"),
            JobKind::Delete(DeleteMode::Wipe) => t!("Přepisuji a mažu", "Wiping"),
            JobKind::Link => t!("Vytvářím odkaz", "Creating link"),
            JobKind::Chmod => t!("Měním práva", "Changing permissions"),
            JobKind::Sizes => t!("Počítám velikost", "Calculating size"),
            JobKind::Compare => t!("Porovnávám obsah", "Comparing contents"),
            JobKind::Extract | JobKind::Peek => t!("Rozbaluji", "Extracting"),
            JobKind::Pack => t!("Balím", "Packing"),
            JobKind::Fetch => t!("Stahuji", "Downloading"),
            JobKind::Mkdir => t!("Vytvářím adresář", "Making folder"),
            JobKind::Plugin => t!("Pracuji", "Working"),
        };
        let mut lines = vec![verb.to_string(), p.current.to_string_lossy().into_owned()];
        if let Some(target) = &p.target {
            lines.push(t!("do", "to").to_string());
            lines.push(target.to_string_lossy().into_owned());
        }
        let with_file = matches!(
            self.kind,
            JobKind::Copy
                | JobKind::Move
                | JobKind::Delete(DeleteMode::Wipe)
                | JobKind::Compare
                | JobKind::Extract
                | JobKind::Peek
                | JobKind::Pack
                | JobKind::Fetch
        );
        #[allow(clippy::cast_precision_loss, reason = "a progress fraction")]
        let file = with_file.then(|| if p.file_total > 0 { p.file_done as f64 / p.file_total as f64 } else { 0.0 });
        let summary = if self.kind == JobKind::Sizes {
            let files = usize::try_from(p.done_items).unwrap_or(usize::MAX);
            format!(
                "{files} {} · {}",
                plural(files, t!("soubor", "file"), t!("soubory", "files"), t!("souborů", "files")),
                format::size_short(p.done_bytes)
            )
        } else {
            let items = usize::try_from(p.total_items).unwrap_or(usize::MAX);
            let mut text = format!(
                "{} / {} {}",
                p.done_items,
                p.total_items,
                plural(items, t!("položka", "item"), t!("položky", "items"), t!("položek", "items"))
            );
            if p.total_bytes > 0 {
                let _ = write!(text, " · {} / {}", format::size_short(p.done_bytes), format::size_short(p.total_bytes));
            }
            text
        };
        let mut status = Vec::new();
        let paused = self.control.is_paused();
        if let Some(speed) = self.speed().filter(|_| p.total_bytes > 0 && !paused) {
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "rounded bytes")]
            let per_second = speed.round() as u64;
            status.push(format!("{}/s", format::size_short(per_second)));
            if speed > 0.0 {
                #[allow(clippy::cast_precision_loss, reason = "an estimate")]
                let left = p.total_bytes.saturating_sub(p.done_bytes) as f64 / speed;
                status.push(tf!("zbývá {}", "{} left", clock(Duration::from_secs_f64(left.min(1e7)))));
            }
        }
        status.push(tf!("uplynulo {}", "{} elapsed", clock(self.running())));
        ProgressView {
            title: self.title.clone(),
            lines,
            file,
            summary,
            total: self.fraction(),
            status: status.join(" · "),
            paused,
            focus,
        }
    }
}

/// `m:ss` or `h:mm:ss`.
fn clock(duration: Duration) -> String {
    let secs = duration.as_secs();
    let (h, m, s) = (secs / 3600, secs / 60 % 60, secs % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m}:{s:02}") }
}

/// How an operation's worker thread reaches the app.
struct Worker {
    id: u64,
    tx: Sender<Bg>,
    waker: Option<Waker>,
    last: Option<Instant>,
}

impl Worker {
    fn send(&self, event: Bg) {
        let _ = self.tx.send(event);
        App::wake(self.waker.as_ref());
    }
}

impl ops::Ui for Worker {
    fn progress(&mut self, progress: &ops::Progress) {
        if self.last.is_none_or(|t| t.elapsed() >= Duration::from_millis(50)) {
            self.last = Some(Instant::now());
            self.send(Bg::Progress { id: self.id, progress: progress.clone() });
        }
    }

    fn conflict(&mut self, conflict: &Conflict) -> Answer {
        let (reply, answer) = mpsc::channel();
        self.send(Bg::Conflict { id: self.id, conflict: conflict.clone(), reply });
        // No answer (the app is gone): stop.
        answer.recv().unwrap_or(Answer { resolution: Resolution::Cancel, for_all: false })
    }

    fn error(&mut self, failure: &Failure) -> ErrorChoice {
        let (reply, answer) = mpsc::channel();
        self.send(Bg::Failure { failure: failure.clone(), reply });
        answer.recv().unwrap_or(ErrorChoice::Cancel)
    }
}

/// Choices of the copy dialog, remembered for the next time.
#[derive(Clone, Copy)]
struct TransferDefaults {
    existing: usize,
    preserve: bool,
    follow: bool,
}

#[derive(Clone, Copy)]
enum OptionItem {
    Find,
    Compare,
    UserMenu,
    Style,
    Palette,
    View,
    Sort,
    Hidden,
    Filter,
    Icons,
    Language,
    Keys,
    Shell,
    Font,
    FontSize,
    Colors,
    Help,
    Quit,
}

enum MenuPurpose {
    /// Item paths, and which items are favorites (index into the list).
    Location {
        side: usize,
        paths: Vec<PathBuf>,
        favorite: Vec<Option<usize>>,
    },
    DirHistory(Vec<PathBuf>),
    CommandHistory(Vec<String>),
    /// F12: running jobs.
    Jobs(Vec<u64>),
    Options(Vec<OptionItem>),
    /// The setting each item stands for; `None` asks for one.
    Shells(Vec<Option<String>>),
    /// Font families; empty for the automatic choice.
    Fonts(Vec<String>),
    Styles,
    Palettes,
    Languages,
    Keymaps,
    /// F9 → colors of the palette.
    Colors,
    Icons,
    Views,
    Sorts,
    /// F8 in the viewer.
    Encodings,
    /// F8 in the editor.
    EditorEncodings,
    /// F11: plugin commands (then the plugin list).
    PluginCommands(Vec<Arc<dyn nearmc_plugins::Command>>),
    /// F11 → Plugins…
    PluginList,
    /// F2: the items shown (a submenu, or those fitting the file).
    User {
        title: String,
        items: Vec<usermenu::UserItem>,
    },
}

enum Layer {
    Input(InputDialog, InputPurpose),
    Confirm(ConfirmDialog, ConfirmPurpose),
    Menu(Menu, MenuPurpose),
    Form(Form, FormPurpose),
    /// The progress window of a job; `focus` is its focused button.
    Progress {
        id: u64,
        focus: usize,
    },
    Text(TextView),
    /// The internal viewer, over the whole screen.
    Viewer(Box<Viewer>),
    /// The internal editor, over the whole screen.
    Editor(Box<nearmc_editor::Editor>),
    /// Alt+F7: the results of a file search.
    Find(Box<find::FindView>),
}

enum Bg {
    /// A plugin column's values for a directory.
    PluginColumn {
        side: usize,
        code: nearmc_core::PluginCode,
        dir: PathBuf,
        values: std::collections::HashMap<OsString, String>,
    },
    Listing {
        side: usize,
        seq: u64,
        path: PathBuf,
        focus: Option<OsString>,
        /// An automatic refresh (after a change on disk), not a user request.
        auto: bool,
        /// Fresh entries of a temporary panel, not a directory listing.
        temporary: bool,
        result: std::io::Result<Vec<Entry>>,
    },
    /// Something changed in or of this directory.
    Changed(PathBuf),
    Progress {
        id: u64,
        progress: ops::Progress,
    },
    /// A job asks what to do with an existing target.
    Conflict {
        id: u64,
        conflict: Conflict,
        reply: Sender<Answer>,
    },
    /// A job asks what to do after an error.
    Failure {
        failure: Failure,
        reply: Sender<ErrorChoice>,
    },
    Done {
        id: u64,
        report: ops::Report,
    },
    /// A connection was made (or not).
    Connected {
        side: usize,
        seq: u64,
        name: String,
        inner: String,
        focus: Option<OsString>,
        result: Result<String, nearmc_net::NetError>,
    },
    /// The connecting thread asks whether to trust a server key.
    HostKey {
        lines: Vec<String>,
        reply: Sender<bool>,
    },
    /// The connecting thread asks for a password.
    Secret {
        title: String,
        prompt: String,
        reply: Sender<Option<String>>,
    },
    /// The size of a directory in the quick view.
    QuickSize {
        side: usize,
        path: PathBuf,
        size: ops::TreeSize,
    },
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
    jobs: Vec<Job>,
    next_job: u64,
    transfer_defaults: TransferDefaults,
    /// Targets typed in the copy and link dialogs (oldest first).
    target_history: Vec<String>,
    link_kind: usize,
    waker: Option<Waker>,
    home: Option<PathBuf>,
    user_host: String,
    geometry: [Geometry; 2],
    key_bar: Vec<(u16, u16)>,
    key_bar_y: u16,
    /// Modifiers the frontend sees held: the key bar shows their keys.
    held: Mods,
    /// Families for F9 → Font (a frontend that draws its own text).
    font_families: Vec<String>,
    last_click: Option<(Instant, usize, usize)>,
    config_path: Option<PathBuf>,
    /// Settings as loaded (views, highlighting, favorites…).
    config: Config,
    views: Vec<ViewSpec>,
    /// File associations with their masks compiled.
    associations: Vec<(MaskSet, Association)>,
    watcher: DirWatcher,
    /// Pending auto-refresh per panel: first and last change seen.
    changed: [Option<(Instant, Instant)>; 2],
    /// What each side shows: files, or a quick view, info or tree about
    /// the files on the other side.
    sides: [Side; 2],
    /// Texts searched for in the viewer and by Alt+F7 (oldest first).
    search_history: Vec<String>,
    /// Replacements in the editor (oldest first).
    replace_history: Vec<String>,
    /// The editor's own clipboard: the last copied text, and whether it is
    /// a column block.
    clipboard: Option<(String, bool)>,
    /// Where the editor's text was drawn (for clicks).
    editor_area: Rect,
    /// The user said not to offer installing (Windows window).
    no_install_offer: bool,
    /// Plugins compiled in, and which are on.
    plugins: nearmc_plugins::Registry,
    /// The operation `guard` let through, for the next job.
    pending_hook: Option<plugins::HookOp>,
    /// Results of running plugin commands, by job.
    plugin_results: std::collections::HashMap<u64, plugins::PluginResult>,
    /// A request a finished plugin command made, for the next poll.
    plugin_request: Option<Request>,
    /// Plugin columns being computed.
    plugin_columns_pending: usize,
    /// Masks and places of Alt+F7 (oldest first).
    mask_history: Vec<String>,
    root_history: Vec<String>,
    find_defaults: find::FindDefaults,
    compare_defaults: compare::CompareDefaults,
    /// File pairs (left, right) whose contents a job compares.
    compare_pairs: Vec<(OsString, OsString)>,
    /// The running F3 unpack: its job, the copy and the path inside.
    peek: Option<(u64, PathBuf, PathBuf)>,
    /// Scratch directories with unpacked copies, removed at the end.
    peek_dirs: Vec<PathBuf>,
    /// The archive ending Shift+F1 offers (the last one used).
    pack_suffix: &'static str,
    /// Archive names typed in Shift+F1 (oldest first).
    archive_history: Vec<String>,
    keymap: Keymap,
    /// The first key of a two-key command (MC's `Ctrl+X`).
    chord: Option<Stroke>,
}

impl App {
    #[must_use]
    pub fn new(options: Options) -> Self {
        let config = options.config_path.as_deref().map_or_else(Config::default, Config::load);
        let state = options.config_path.as_deref().map_or_default(|p| State::load(&State::path_beside(p)));
        let (tx, rx) = mpsc::channel();
        let views = config.views.clone();
        let associations = config.associations.iter().map(|a| (MaskSet::new(&a.masks), a.clone())).collect();
        let mut panels = [Panel::new(options.left.clone()), Panel::new(options.right.clone())];
        for (panel, cfg) in panels.iter_mut().zip([&config.left, &config.right]) {
            let view = cfg.view.min(views.len().saturating_sub(1));
            panel.set_view(view, views.get(view).map_or(1, |v| v.stripes));
            panel.sort = cfg.sort;
            panel.show_hidden = cfg.show_hidden;
            panel.set_filter(&cfg.filter);
        }
        panels[0].history.clone_from(&state.left_dirs);
        panels[1].history.clone_from(&state.right_dirs);
        let (keymap, key_errors) = Keymap::new(config.keymap, &config.keys);
        let mut theme = Theme::new(config.style, config.palette).with_highlights(&config.highlight);
        theme.icons = config.icons;
        let watcher = {
            let tx = tx.clone();
            let waker = options.waker.clone();
            DirWatcher::new(
                2,
                Arc::new(move |path: &Path| {
                    let _ = tx.send(Bg::Changed(path.to_path_buf()));
                    Self::wake(waker.as_ref());
                }),
            )
        };
        let mut app = Self {
            panels,
            active: state.active.min(1),
            theme,
            cmdline: TextField::default(),
            history: state.commands,
            history_pos: None,
            layers: Vec::new(),
            quick: None,
            tx,
            rx,
            seq: [0; 2],
            vfs: Arc::new(LocalFs),
            jobs: Vec::new(),
            next_job: 0,
            transfer_defaults: TransferDefaults { existing: 0, preserve: true, follow: false },
            target_history: state.targets,
            link_kind: 0,
            waker: options.waker,
            // Windows has `%USERPROFILE%`; `HOME` only where a Unix shell set it.
            home: std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from),
            user_host: user_host(),
            geometry: [Geometry::default(), Geometry::default()],
            key_bar: Vec::new(),
            key_bar_y: 0,
            held: Mods::NONE,
            font_families: Vec::new(),
            last_click: None,
            config_path: options.config_path,
            config,
            views,
            associations,
            watcher,
            changed: [None, None],
            sides: [Side::Files, Side::Files],
            search_history: state.searches,
            replace_history: state.replaces,
            clipboard: None,
            editor_area: Rect::default(),
            plugins: nearmc_plugins::Registry::default(),
            pending_hook: None,
            plugin_results: std::collections::HashMap::new(),
            plugin_request: None,
            plugin_columns_pending: 0,
            mask_history: state.masks,
            root_history: state.roots,
            find_defaults: find::FindDefaults::default(),
            compare_defaults: compare::CompareDefaults::default(),
            compare_pairs: Vec::new(),
            peek: None,
            peek_dirs: Vec::new(),
            pack_suffix: ".zip",
            archive_history: state.archives,
            no_install_offer: state.no_install_offer,
            keymap,
            chord: None,
        };
        app.plugins = nearmc_plugins::Registry::new(plugins::registered());
        app.plugins.set_disabled(&app.config.plugins.disabled);
        app.views = app.plugin_views();
        app.load(0, options.left, None);
        app.load(1, options.right, None);
        let mut errors = key_errors;
        errors.extend(app.apply_colors().into_iter().map(|e| tf!("barva {}", "color {}", e)));
        if !errors.is_empty() {
            app.message(t!("Chyby v config.toml", "Mistakes in config.toml"), errors);
        }
        app
    }

    /// Saves the settings (style, colors, panel modes) and the state
    /// (panel directories, histories).
    ///
    /// # Errors
    /// When the configuration file cannot be written.
    pub fn save_config(&self) -> std::io::Result<()> {
        let Some(path) = &self.config_path else { return Ok(()) };
        self.state().save(&State::path_beside(path))?;
        let panel_config = |p: &Panel| PanelConfig {
            view: p.view,
            sort: p.sort,
            show_hidden: p.show_hidden,
            filter: p.filter().to_string(),
        };
        let config = Config {
            style: self.theme.style,
            palette: self.theme.palette,
            icons: self.theme.icons,
            left: panel_config(&self.panels[0]),
            right: panel_config(&self.panels[1]),
            ..self.config.clone()
        };
        config.save(path)
    }

    /// What is remembered until the next run.
    fn state(&self) -> State {
        // A search result panel is not a place to come back to.
        let dir = |p: &Panel| p.temporary.is_none().then(|| p.path.clone());
        State {
            left: dir(&self.panels[0]),
            right: dir(&self.panels[1]),
            active: self.active,
            commands: self.history.clone(),
            left_dirs: self.panels[0].history.clone(),
            right_dirs: self.panels[1].history.clone(),
            targets: self.target_history.clone(),
            searches: self.search_history.clone(),
            replaces: self.replace_history.clone(),
            masks: self.mask_history.clone(),
            roots: self.root_history.clone(),
            archives: self.archive_history.clone(),
            no_install_offer: self.no_install_offer,
        }
    }

    /// Whether the user said not to offer installing again.
    #[must_use]
    pub fn install_offer_declined(&self) -> bool {
        self.no_install_offer
    }

    /// Asks whether to install the running program (`update_from`: the
    /// installed version it would replace). Install gives
    /// [`Request::Install`].
    pub fn offer_install(&mut self, update_from: Option<&str>, version: &str) {
        let lines = match update_from {
            None => vec![
                t!("Nainstalovat nearmc pro tohoto uživatele?", "Install nearmc for this user?").to_string(),
                t!(
                    "Do nabídky Start, do Nastavení → Aplikace a do Path (nearmc v terminálu).",
                    "Into the Start menu, Settings → Apps and Path (nearmc in a terminal)."
                )
                .to_string(),
            ],
            Some(from) => vec![tf!(
                "Aktualizovat nainstalovaný nearmc {} na {}?",
                "Update the installed nearmc {} to {}?",
                from,
                version
            )],
        };
        let buttons = t!(&["Instalovat", "Teď ne", "Už se neptat"], &["Install", "Not now", "Do not ask again"]);
        let dialog = ConfirmDialog::new(t!("Instalace", "Installation"), lines, buttons, false);
        self.layers.push(Layer::Confirm(dialog, ConfirmPurpose::Install));
    }

    /// Shows news from the frontend that is not an error (the result of
    /// [`Request::Install`]).
    pub fn inform(&mut self, title: &str, lines: Vec<String>) {
        self.message_with(title, lines, false);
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
        !self.jobs.is_empty() || self.panels.iter().any(|p| p.loading) || self.plugin_columns_pending > 0
    }

    // ---- background work -------------------------------------------------

    fn wake(waker: Option<&Waker>) {
        if let Some(waker) = waker {
            waker();
        }
    }

    /// Reads `path` into panel `side` in the background.
    fn load(&mut self, side: usize, path: PathBuf, focus: Option<OsString>) {
        self.load_with(side, path, focus, false);
    }

    fn load_with(&mut self, side: usize, path: PathBuf, focus: Option<OsString>, auto: bool) {
        if let Some((name, inner)) = remote::split(&path)
            && nearmc_net::remote::get(&name).is_none()
        {
            if !auto {
                self.connect(side, name, inner, focus);
            }
            return;
        }
        self.seq[side] += 1;
        let seq = self.seq[side];
        self.panels[side].loading = true;
        let tx = self.tx.clone();
        let vfs = Arc::clone(&self.vfs);
        let waker = self.waker.clone();
        thread::spawn(move || {
            let result = vfs.read_dir(&path);
            let _ = tx.send(Bg::Listing { side, seq, path, focus, auto, temporary: false, result });
            Self::wake(waker.as_ref());
        });
    }

    fn reload(&mut self, side: usize) {
        self.refresh(side, None, false);
    }

    fn reload_focus(&mut self, side: usize, focus: Option<OsString>) {
        self.refresh(side, focus, false);
    }

    /// Reads the panel's directory again; a temporary panel looks at its
    /// entries again instead.
    fn refresh(&mut self, side: usize, focus: Option<OsString>, auto: bool) {
        let panel = &self.panels[side];
        let path = panel.path.clone();
        if panel.temporary.is_none() {
            self.load_with(side, path, focus, auto);
            return;
        }
        self.seq[side] += 1;
        let seq = self.seq[side];
        let names: Vec<OsString> = panel.listed_names().cloned().collect();
        let tx = self.tx.clone();
        let waker = self.waker.clone();
        thread::spawn(move || {
            let entries = nearmc_vfs::local::stat_all(&path, names.iter().map(OsString::as_os_str));
            let _ = tx.send(Bg::Listing { side, seq, path, focus, auto, temporary: true, result: Ok(entries) });
            Self::wake(waker.as_ref());
        });
    }

    /// Processes results of background work and due refreshes. Returns
    /// whether anything visible changed.
    /// A request that work in the background made (a plugin command that
    /// runs a shell command); the frontend fulfils it after `poll`.
    pub fn take_request(&mut self) -> Option<Request> {
        self.plugin_request.take()
    }

    pub fn poll(&mut self) -> bool {
        let mut changed = false;
        while let Ok(event) = self.rx.try_recv() {
            if let Bg::Changed(path) = event {
                self.on_changed(&path);
            } else {
                changed = true;
                self.on_background(event);
            }
        }
        let now = Instant::now();
        for side in 0..2 {
            if let Some((first, last)) = self.changed[side]
                && !self.panels[side].loading
                && (now - last >= REFRESH_QUIET || now - first >= REFRESH_MAX_DELAY)
            {
                self.changed[side] = None;
                self.refresh(side, None, true);
            }
        }
        changed |= self.poll_viewers();
        changed |= self.poll_find();
        changed | self.show_due_jobs()
    }

    /// When the next pending refresh is due (for frontends that sleep).
    #[must_use]
    pub fn next_refresh(&self) -> Option<Instant> {
        let refresh =
            self.changed.iter().flatten().map(|&(first, last)| (last + REFRESH_QUIET).min(first + REFRESH_MAX_DELAY));
        refresh.chain(self.jobs.iter().filter_map(|j| j.show_at)).chain(self.viewer_due()).chain(self.find_due()).min()
    }

    /// A change on disk: refresh the panels showing that directory soon.
    fn on_changed(&mut self, path: &Path) {
        let now = Instant::now();
        for side in 0..2 {
            let dir = archive::watched(&self.panels[side].path);
            if path == dir || path.parent() == Some(dir.as_path()) {
                let first = self.changed[side].map_or(now, |(first, _)| first);
                self.changed[side] = Some((first, now));
            }
        }
    }

    fn on_background(&mut self, event: Bg) {
        match event {
            Bg::PluginColumn { side, code, dir, values } => self.on_plugin_column(side, code, dir, values),
            Bg::Listing { side, seq, path, focus, auto, temporary, result } => {
                if seq != self.seq[side] {
                    return;
                }
                let panel = &mut self.panels[side];
                if temporary {
                    if panel.temporary.is_some() && panel.path == path {
                        panel.refresh_temporary(result.unwrap_or_default(), focus.as_deref());
                    }
                    return;
                }
                match result {
                    Ok(entries) => {
                        let moved = panel.path != path;
                        if moved {
                            // Changes seen in the old directory do not matter any more.
                            self.changed[side] = None;
                        }
                        panel.push_history(&path);
                        panel.set_listing(path, entries, focus);
                        self.fill_plugin_columns(side);
                        if moved {
                            self.hooks_dir_changed(side);
                        }
                        if remote::is_remote(&self.panels[side].path) {
                            self.watcher.unwatch(side);
                        } else {
                            self.watcher.watch(side, &archive::watched(&self.panels[side].path));
                        }
                    }
                    Err(_) if auto => {
                        // The directory went away under us: go to what is left of it, quietly.
                        panel.loading = false;
                        if !path.is_dir()
                            && let Some(existing) = path.ancestors().skip(1).find(|p| p.is_dir())
                        {
                            let focus = path
                                .strip_prefix(existing)
                                .ok()
                                .and_then(|rest| rest.components().next())
                                .map(|c| c.as_os_str().to_os_string());
                            self.load(side, existing.to_path_buf(), focus);
                        }
                    }
                    Err(err) => {
                        panel.loading = false;
                        let first_load = panel.entries().is_empty();
                        self.message(
                            t!("Chyba", "Error"),
                            vec![tf!("Nelze otevřít {}", "Cannot open {}", path.display()), err.to_string()],
                        );
                        if first_load && path != Path::new("/") {
                            let fallback = self.home.clone().unwrap_or_else(|| PathBuf::from("/"));
                            self.load(side, fallback, None);
                        }
                    }
                }
            }
            Bg::Progress { id, progress } => {
                if let Some(job) = self.jobs.iter_mut().find(|j| j.id == id) {
                    job.record(progress);
                }
            }
            Bg::Changed(path) => self.on_changed(&path),
            Bg::Conflict { id, conflict, reply } => self.conflict_form(id, conflict, reply),
            Bg::Failure { failure, reply } => self.failure_form(&failure, reply),
            Bg::Done { id, report } => self.finish_job(id, &report),
            Bg::QuickSize { side, path, size } => self.on_quick_size(side, &path, size),
            Bg::Connected { side, seq, name, inner, focus, result } => {
                self.finish_connect(side, seq, &name, &inner, focus, result);
            }
            Bg::HostKey { lines, reply } => self.host_key_dialog(lines, reply),
            Bg::Secret { title, prompt, reply } => self.secret_dialog(&title, &prompt, reply),
        }
    }

    /// A job ended: refresh, and say what went wrong.
    fn finish_job(&mut self, id: u64, report: &ops::Report) {
        let Some(index) = self.jobs.iter().position(|j| j.id == id) else { return };
        let job = self.jobs.remove(index);
        self.layers.retain(|l| match l {
            Layer::Progress { id: shown, .. } | Layer::Confirm(_, ConfirmPurpose::CancelJob { id: shown, .. }) => {
                *shown != id
            }
            _ => true,
        });
        self.hooks_after(job.hook.clone(), report.errors.is_empty() && !report.cancelled);
        if job.kind == JobKind::Plugin {
            self.plugin_request = self.finish_plugin(id, &job.title);
            return;
        }
        if job.kind == JobKind::Compare {
            self.finish_compare(report);
            return;
        }
        if matches!(job.kind, JobKind::Peek | JobKind::Fetch) {
            self.finish_peek(id, report);
            return;
        }
        if job.kind == JobKind::Sizes {
            for panel in &mut self.panels {
                // Names below the panel's directory (deeper in a temporary panel).
                let temporary = panel.temporary.is_some();
                let sizes: Vec<(OsString, u64)> = report
                    .sizes
                    .iter()
                    .filter_map(|(path, size)| {
                        let name = path.strip_prefix(&panel.path).ok()?;
                        (temporary || name.components().count() == 1)
                            .then(|| (name.as_os_str().to_os_string(), size.bytes))
                    })
                    .collect();
                if !sizes.is_empty() {
                    panel.set_dir_sizes(sizes);
                }
            }
            return;
        }
        if report.errors.is_empty() && !report.cancelled {
            self.panels[job.side].selection.clear();
        }
        let other = 1 - job.side;
        self.reload_focus(job.side, job.focus);
        self.reload(other);
        // A cancel was the user's own choice: only errors are worth a word.
        if !report.errors.is_empty() {
            let mut lines = Vec::new();
            if report.cancelled {
                lines.push(t!("Operace byla přerušena.", "The operation was cancelled.").to_string());
            }
            for (path, reason) in report.errors.iter().take(8) {
                let name = path.file_name().map_or_else(|| path.to_string_lossy(), |n| n.to_string_lossy());
                lines.push(format!("{name}: {reason}"));
            }
            if report.errors.len() > 8 {
                lines.push(tf!("… a {} dalších", "… and {} more", report.errors.len() - 8));
            }
            self.message_with(&job.title, lines, true);
        }
    }

    /// Runs `work` on a worker thread. Its progress window appears after a
    /// moment, unless the job is done by then.
    fn start_job<F>(&mut self, kind: JobKind, title: &str, side: usize, focus: Option<OsString>, work: F)
    where
        F: FnOnce(&Control, &mut dyn ops::Ui) -> ops::Report + Send + 'static,
    {
        self.next_job += 1;
        let id = self.next_job;
        let control = Arc::new(Control::default());
        let now = Instant::now();
        self.jobs.push(Job {
            id,
            kind,
            title: title.to_string(),
            control: Arc::clone(&control),
            progress: ops::Progress::default(),
            side,
            focus,
            started: now,
            show_at: Some(now + PROGRESS_DELAY),
            paused_since: None,
            paused_total: Duration::ZERO,
            samples: VecDeque::new(),
            hook: self.pending_hook.take(),
        });
        let tx = self.tx.clone();
        let waker = self.waker.clone();
        thread::spawn(move || {
            let mut worker = Worker { id, tx, waker, last: None };
            let report = work(&control, &mut worker);
            worker.send(Bg::Done { id, report });
        });
    }

    /// Shows the progress windows that are due (nothing else open).
    fn show_due_jobs(&mut self) -> bool {
        if !self.layers.is_empty() {
            return false;
        }
        let now = Instant::now();
        let Some(job) = self.jobs.iter_mut().find(|j| j.show_at.is_some_and(|t| t <= now)) else { return false };
        job.show_at = None;
        let id = job.id;
        self.layers.push(Layer::Progress { id, focus: 0 });
        true
    }

    /// F12: the progress window of a running job (a list when there are more).
    fn jobs_menu(&mut self) {
        match self.jobs.as_slice() {
            [] => self.message_with(
                t!("Operace", "Operations"),
                vec![t!("Na pozadí nic neběží.", "Nothing is running in the background.").to_string()],
                false,
            ),
            [job] => {
                let id = job.id;
                self.layers.push(Layer::Progress { id, focus: 0 });
            }
            jobs => {
                let items = jobs
                    .iter()
                    .map(|j| {
                        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "a percentage")]
                        let percent = (j.fraction() * 100.0).floor() as u32;
                        MenuItem::new(j.title.clone(), format!("{percent} %"))
                    })
                    .collect();
                let ids = jobs.iter().map(|j| j.id).collect();
                self.layers.push(Layer::Menu(Menu::new(t!("Operace", "Operations"), items), MenuPurpose::Jobs(ids)));
            }
        }
    }

    fn show_job(&mut self, id: Option<u64>) {
        if let Some(id) = id
            && self.jobs.iter().any(|j| j.id == id)
        {
            self.layers.push(Layer::Progress { id, focus: 0 });
        }
    }

    /// Asks before cancelling a job; it waits meanwhile.
    fn confirm_cancel(&mut self, id: u64) {
        let Some(job) = self.jobs.iter_mut().find(|j| j.id == id) else { return };
        let resume = !job.control.is_paused();
        job.set_paused(true);
        let title = job.title.clone();
        let dialog = ConfirmDialog::new(
            &title,
            vec![t!("Přerušit operaci?", "Stop the operation?").to_string()],
            &[t!("Přerušit", "Stop"), t!("Pokračovat", "Continue")],
            true,
        );
        self.layers.push(Layer::Confirm(dialog, ConfirmPurpose::CancelJob { id, resume }));
    }

    /// Cancels every job and waits (briefly) until they have cleaned up.
    fn cancel_jobs(&mut self) {
        for job in &self.jobs {
            job.control.cancel();
            job.control.set_paused(false);
        }
        // Dropping open questions answers them with "cancel".
        self.layers.clear();
        let deadline = Instant::now() + Duration::from_secs(5);
        while !self.jobs.is_empty() {
            let Some(left) = deadline.checked_duration_since(Instant::now()) else { break };
            match self.rx.recv_timeout(left) {
                Ok(Bg::Done { id, .. }) => self.jobs.retain(|j| j.id != id),
                Ok(_) => {}
                Err(_) => break,
            }
        }
    }

    /// Keys in a progress window.
    fn progress_key(&mut self, key: Key, id: u64, focus: usize) {
        let pressed = match key.code {
            KeyCode::Esc => Some(2),
            KeyCode::Enter => Some(focus),
            KeyCode::Char(' ') => Some(0),
            KeyCode::Left | KeyCode::BackTab => {
                self.set_progress_focus((focus + 2) % 3);
                None
            }
            KeyCode::Right | KeyCode::Tab => {
                self.set_progress_focus((focus + 1) % 3);
                None
            }
            KeyCode::Char(c) => match c.to_lowercase().next() {
                Some('p') => Some(0),
                Some('n') => Some(1),
                Some('z') => Some(2),
                _ => None,
            },
            _ => None,
        };
        match pressed {
            Some(0) => {
                if let Some(job) = self.jobs.iter_mut().find(|j| j.id == id) {
                    let paused = job.control.is_paused();
                    job.set_paused(!paused);
                }
            }
            Some(1) => {
                self.layers.pop();
            }
            Some(_) => self.confirm_cancel(id),
            None => {}
        }
    }

    fn set_progress_focus(&mut self, new: usize) {
        if let Some(Layer::Progress { focus, .. }) = self.layers.last_mut() {
            *focus = new;
        }
    }

    // ---- input -----------------------------------------------------------

    /// The text copied last inside the application (for a frontend without
    /// a system clipboard).
    #[must_use]
    pub fn clipboard(&self) -> Option<&str> {
        self.clipboard.as_ref().map(|(text, _)| text.as_str())
    }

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

    /// Pasted text goes to the editor, the open input or the command line.
    pub fn paste(&mut self, text: &str) {
        if matches!(self.layers.last(), Some(Layer::Editor(_))) {
            self.editor_paste(text);
            return;
        }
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

    fn panel_key(&mut self, key: Key) -> Option<Request> {
        let stroke = Stroke::of(key);
        if let Some(first) = self.chord.take() {
            // The second key of a two-key command; an unknown one does nothing.
            return self.keymap.chord(first, stroke).and_then(|action| self.panel_action(action, key));
        }
        // Keys that also edit the command line edit it while it has text.
        let m = key.mods;
        let edits = matches!(key.code, KeyCode::Delete | KeyCode::Backspace)
            || matches!(key.code, KeyCode::Char(_)) && !m.ctrl && !m.alt;
        if !(edits && !self.cmdline.is_empty() && !key.keypad) {
            if self.keymap.is_prefix(stroke) {
                self.chord = Some(stroke);
                return None;
            }
            if let Some(action) = self.keymap.get(stroke) {
                return self.panel_action(action, key);
            }
        }
        if !self.sides[self.active].is_files() {
            self.side_key(key);
            return None;
        }
        self.basic_key(key)
    }

    /// An action from the keymap.
    fn panel_action(&mut self, action: KeyAction, key: Key) -> Option<Request> {
        let a = self.active;
        let side = match action {
            KeyAction::QuickView => Some(SideKind::QuickView),
            KeyAction::Info => Some(SideKind::Info),
            KeyAction::Tree => Some(SideKind::Tree),
            _ => None,
        };
        if let Some(kind) = side {
            self.toggle_side(kind);
            return None;
        }
        // A panel without files lends its keys to itself first, and takes
        // only actions that do not act on files.
        if !self.sides[a].is_files() && (self.side_key(key) || !action.without_files()) {
            return None;
        }
        match action {
            KeyAction::Quit => return self.quit(),
            KeyAction::Help => self.show_help(),
            KeyAction::Options => self.options_menu(),
            KeyAction::Jobs => self.jobs_menu(),
            KeyAction::Plugins => self.plugins_menu(),
            KeyAction::SwitchPanel => self.active = 1 - a,
            KeyAction::SwapPanels => self.swap_panels(),
            KeyAction::Reload => self.reload(a),
            KeyAction::ToggleHidden => self.toggle_hidden(),
            KeyAction::SortName => self.panels[a].set_sort(SortKey::Name),
            KeyAction::SortExtension => self.panels[a].set_sort(SortKey::Extension),
            KeyAction::SortTime => self.panels[a].set_sort(SortKey::Modified),
            KeyAction::SortSize => self.panels[a].set_sort(SortKey::Size),
            KeyAction::Unsorted => self.panels[a].set_sort(SortKey::Unsorted),
            KeyAction::Mode(n) => self.set_view(a, usize::from(n.max(1) - 1)),
            KeyAction::Filter => self.filter_dialog(a),
            KeyAction::Root => self.load(a, PathBuf::from("/"), None),
            KeyAction::Parent => self.go_parent(),
            KeyAction::EnterDir => {
                if self.panels[a]
                    .current()
                    .is_some_and(|e| (e.is_dir_like() && !e.is_parent()) || archive::is_archive(e))
                {
                    return self.enter();
                }
            }
            KeyAction::LocationLeft => self.location_menu(0),
            KeyAction::LocationRight => self.location_menu(1),
            KeyAction::Hotlist => self.location_menu(a),
            KeyAction::DirHistory => self.dir_history_menu(),
            KeyAction::CommandHistory => self.command_history_menu(),
            KeyAction::UserScreen => return Some(Request::UserScreen { cwd: self.shell_dir(a) }),
            KeyAction::SelectToggle => {
                self.panels[a].toggle_current();
                self.panels[a].move_cursor(1);
            }
            KeyAction::SelectGroup => self.select_dialog(true),
            KeyAction::UnselectGroup => self.select_dialog(false),
            KeyAction::InvertSelection => self.panels[a].invert_selection(),
            KeyAction::QuickSearch => self.quick = Some(String::new()),
            KeyAction::View => return self.view_current(),
            KeyAction::ViewExternal => return self.view_external(),
            KeyAction::Edit | KeyAction::EditExternal => return self.edit_current(action == KeyAction::EditExternal),
            KeyAction::NewFile => self.new_file_dialog(),
            KeyAction::Copy | KeyAction::CopyAs => self.transfer_form(ops::Mode::Copy, action == KeyAction::CopyAs),
            KeyAction::Move | KeyAction::Rename => self.transfer_form(ops::Mode::Move, action == KeyAction::Rename),
            KeyAction::Link => self.link_form(),
            KeyAction::Mkdir => self.mkdir_dialog(),
            KeyAction::Trash => self.delete_dialog(DeleteMode::Trash),
            KeyAction::Delete => self.delete_dialog(DeleteMode::Permanent),
            KeyAction::Wipe => self.delete_dialog(DeleteMode::Wipe),
            KeyAction::Attributes => self.attributes_form(),
            KeyAction::Find => self.find_form(),
            KeyAction::Compare => self.compare_form(),
            KeyAction::UserMenu => self.user_menu(),
            KeyAction::Pack => self.pack_form(),
            KeyAction::OtherToCurrent => {
                if let Some(entry) = self.panels[a].current().filter(|e| e.is_dir_like() && !e.is_parent()) {
                    let path = self.panels[a].path.join(&entry.name);
                    self.load(1 - a, path, None);
                }
            }
            KeyAction::SyncOther => {
                let path = self.panels[a].path.clone();
                self.load(1 - a, path, None);
            }
            KeyAction::InsertName => self.insert_current_name(),
            KeyAction::InsertPath => {
                if let Some(path) = self.panels[a].current_path() {
                    self.cmdline.insert_str(&(quote(&path.to_string_lossy()) + " "));
                }
            }
            KeyAction::InsertDir => self.insert_panel_path(a),
            KeyAction::InsertLeftDir => self.insert_panel_path(0),
            KeyAction::InsertRightDir => self.insert_panel_path(1),
            KeyAction::HistoryPrev => self.history_step(true),
            KeyAction::HistoryNext => self.history_step(false),
            KeyAction::ClearCommand => self.cmdline.clear(),
            KeyAction::QuickView | KeyAction::Info | KeyAction::Tree => {}
        }
        None
    }

    /// Hidden files in both panels, after the active one.
    fn toggle_hidden(&mut self) {
        let show = !self.panels[self.active].show_hidden;
        for panel in &mut self.panels {
            panel.set_show_hidden(show);
        }
    }

    fn swap_panels(&mut self) {
        let a = self.active;
        self.panels.swap(0, 1);
        self.sides.swap(0, 1);
        self.seq.swap(0, 1);
        self.changed.swap(0, 1);
        self.watcher.watch(0, &archive::watched(&self.panels[0].path));
        self.watcher.watch(1, &archive::watched(&self.panels[1].path));
        self.active = 1 - a;
    }

    /// Keys outside the keymap: motion, Enter, typing into the command line,
    /// Alt+letter quick search (FAR).
    fn basic_key(&mut self, key: Key) -> Option<Request> {
        let m = key.mods;
        let plain = !m.ctrl && !m.alt;
        let a = self.active;
        let cmd_empty = self.cmdline.is_empty();
        match key.code {
            KeyCode::Up | KeyCode::Down if plain && m.shift => {
                self.panels[a].toggle_current();
                self.panels[a].move_cursor(if key.code == KeyCode::Up { -1 } else { 1 });
            }
            KeyCode::Char(c) if m.alt && !m.ctrl && !c.is_control() && self.keymap.alt_searches() => {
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
                } else if self.panels[a].stripes == 1 {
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
                    if let Some(Layer::Input(_, InputPurpose::ConflictRename { id, conflict, reply })) =
                        self.layers.pop()
                    {
                        // Back to the question.
                        self.conflict_form(id, conflict, reply);
                    }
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
                        if let Some(Layer::Confirm(dialog, purpose)) = self.layers.pop() {
                            // Esc means the last button (cancel, continue).
                            return self.on_confirm(dialog.buttons.len().saturating_sub(1), purpose);
                        }
                        None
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
                    return self.on_confirm(index, purpose);
                }
            }
            Layer::Menu(..) => return self.menu_key(key),
            Layer::Form(..) => return self.form_key(key),
            Layer::Viewer(_) => return self.viewer_key(key),
            Layer::Editor(_) => return self.editor_key(key),
            Layer::Find(_) => return self.find_key(key),
            Layer::Progress { id, focus } => {
                let (id, focus) = (*id, *focus);
                self.progress_key(key, id, focus);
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

    /// Keys in a form (the top layer).
    fn form_key(&mut self, key: Key) -> Option<Request> {
        let (ctrl, alt) = (key.mods.ctrl, key.mods.alt);
        let Some(Layer::Form(form, _)) = self.layers.last_mut() else { return None };
        if let Some(menu) = &mut form.history {
            match key.code {
                KeyCode::Esc => form.history = None,
                KeyCode::Enter => match menu.original(menu.selected) {
                    Some(index) => form.pick_history(index),
                    None => form.history = None,
                },
                KeyCode::Up => menu.move_by(-1),
                KeyCode::Down => menu.move_by(1),
                KeyCode::PageUp => menu.page_up(),
                KeyCode::PageDown => menu.page_down(),
                KeyCode::Home => menu.home(),
                KeyCode::End => menu.end(),
                KeyCode::Backspace => menu.backspace(),
                KeyCode::Char(c) if !ctrl => menu.type_char(c),
                _ => {}
            }
            return None;
        }
        let input = form.input_focused();
        let pressed = match key.code {
            KeyCode::Esc => {
                if let Some(Layer::Form(form, purpose)) = self.layers.pop() {
                    return self.on_form(&form, purpose, None);
                }
                None
            }
            KeyCode::Down if input && (ctrl || alt) => {
                form.open_history();
                None
            }
            KeyCode::Tab | KeyCode::Down => {
                form.next();
                None
            }
            KeyCode::BackTab | KeyCode::Up => {
                form.prev();
                None
            }
            KeyCode::Enter => Some(form.enter()),
            KeyCode::Left => {
                form.left();
                None
            }
            KeyCode::Right => {
                form.right();
                None
            }
            KeyCode::Char(c) if alt || (!input && !ctrl && c != ' ') => form.hotkey(c).flatten(),
            KeyCode::Char(' ') if !input => form.space(),
            _ => {
                if let Some(field) = form.field_mut() {
                    match key.code {
                        KeyCode::Backspace => field.backspace(),
                        KeyCode::Delete => field.delete(),
                        KeyCode::Home => field.home(),
                        KeyCode::End => field.end(),
                        KeyCode::Char('y') if ctrl => field.clear(),
                        KeyCode::Char(c) if !ctrl && !c.is_control() => field.insert(c),
                        _ => {}
                    }
                }
                None
            }
        };
        if let Some(button) = pressed
            && let Some(Layer::Form(form, purpose)) = self.layers.pop()
        {
            return self.on_form(&form, purpose, Some(button));
        }
        None
    }

    /// Keys in a menu (the top layer).
    fn menu_key(&mut self, key: Key) -> Option<Request> {
        let ctrl = key.mods.ctrl;
        let Some(Layer::Menu(menu, purpose)) = self.layers.last_mut() else { return None };
        // In the location menu: which panel, and the favorite under the cursor.
        let location = match purpose {
            MenuPurpose::Location { side, favorite, .. } => {
                Some((*side, favorite.get(menu.selected).copied().flatten()))
            }
            _ => None,
        };
        match key.code {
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
                let index = menu.original(menu.selected)?;
                if let Some(Layer::Menu(_, purpose)) = self.layers.pop() {
                    return self.on_menu(index, purpose);
                }
            }
            KeyCode::F(4) if matches!(purpose, MenuPurpose::User { .. }) => return self.edit_user_menu(),
            KeyCode::Backspace if menu.is_filterable() => menu.backspace(),
            KeyCode::Char(c) if !ctrl && menu.is_filterable() => menu.type_char(c),
            KeyCode::Insert if location.is_some() => {
                if let Some((side, _)) = location {
                    self.layers.pop();
                    self.add_favorite(side);
                }
            }
            KeyCode::Delete if location.is_some_and(|(_, favorite)| favorite.is_some()) => {
                if let Some((side, Some(favorite))) = location {
                    self.layers.pop();
                    self.remove_favorite(side, favorite);
                }
            }
            KeyCode::Char(c) if !ctrl && !c.is_control() => {
                if let Some(index) = menu.hotkey(c) {
                    if let Some(Layer::Menu(_, purpose)) = self.layers.pop() {
                        return self.on_menu(index, purpose);
                    }
                } else {
                    menu.jump(c);
                }
            }
            _ => {}
        }
        None
    }

    /// Handles a mouse event.
    pub fn handle_mouse(&mut self, mouse: Mouse) -> Outcome {
        if matches!(self.layers.last(), Some(Layer::Editor(_))) {
            return self.editor_mouse(mouse);
        }
        if matches!(self.layers.last(), Some(Layer::Viewer(_))) {
            return match mouse.kind {
                MouseKind::ScrollUp | MouseKind::ScrollDown => {
                    self.viewer_scroll(mouse.kind == MouseKind::ScrollUp);
                    Outcome::redraw()
                }
                MouseKind::Left | MouseKind::Right => self.key_bar_click(mouse).unwrap_or_default(),
            };
        }
        if !self.layers.is_empty() {
            return Outcome::default();
        }
        self.quick = None;
        match mouse.kind {
            MouseKind::Left | MouseKind::Right => {
                if let Some(outcome) = self.key_bar_click(mouse) {
                    return outcome;
                }
                for side in 0..2 {
                    if !self.geometry[side].area.contains((mouse.x, mouse.y).into()) {
                        continue;
                    }
                    self.active = side;
                    if !self.sides[side].is_files() {
                        self.side_click(side, mouse.y);
                        return Outcome::redraw();
                    }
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
                        if !self.side_scroll(side, delta < 0) {
                            self.panels[side].move_cursor(delta);
                        }
                        return Outcome::redraw();
                    }
                }
                Outcome::default()
            }
        }
    }

    /// A click on the key bar presses its key.
    fn key_bar_click(&mut self, mouse: Mouse) -> Option<Outcome> {
        if mouse.y != self.key_bar_y {
            return None;
        }
        let i = self.key_bar.iter().position(|&(x, w)| mouse.x >= x && mouse.x < x + w)?;
        let n = u8::try_from(i + 1).unwrap_or(1);
        Some(self.handle_key(Key::new(KeyCode::F(n), self.held)))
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
        let in_archive = self.in_archive(a);
        let on_server = self.on_server(a);
        if entry.is_dir_like() {
            self.load(a, path, None);
            None
        } else if on_server {
            // Programs, associations and archives need a local file.
            self.peek(path);
            None
        } else if archive::is_archive(&entry) {
            if in_archive {
                self.nested_archive();
            } else {
                self.load(a, path, None);
            }
            None
        } else if in_archive {
            // Programs and associations need a real file: show it instead.
            self.peek(path);
            None
        } else if let Some(request) = self.associated(&entry, Action::Open) {
            Some(request)
        } else if entry.is_executable() {
            Some(Request::Shell { command: format!("./{}", quote(&entry.display)), cwd: self.panels[a].path.clone() })
        } else {
            Some(Request::Open(path))
        }
    }

    fn go_parent(&mut self) {
        let a = self.active;
        let panel = &self.panels[a];
        if panel.temporary.is_some() {
            // Out of the search results, back to their directory.
            self.load(a, panel.path.clone(), None);
        } else if remote::split(&panel.path).is_some_and(|(_, inner)| inner == "/") {
            self.leave_server(a);
        } else if let Some(parent) = panel.path.parent() {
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
        if remote::is_remote(Path::new(text)) {
            return remote::canonical(PathBuf::from(text));
        }
        let home = self.home.clone().unwrap_or_else(|| PathBuf::from("/"));
        let path = if text == "~" {
            home
        } else if let Some(rest) = text.strip_prefix("~/") {
            home.join(rest)
        } else {
            self.panels[self.active].path.join(text)
        };
        remote::canonical(normalize(&path))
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
            if target.is_dir() || archive::split(&target).is_some() || remote::is_remote(&target) {
                self.load(self.active, target, None);
            } else {
                self.message("cd", vec![tf!("Adresář {} neexistuje", "Folder {} does not exist", target.display())]);
            }
            return None;
        }
        Some(Request::Shell { command, cwd: self.shell_dir(self.active) })
    }

    /// Reloads both panels after an external command may have changed them.
    pub fn after_external(&mut self) {
        self.reload(0);
        self.reload(1);
    }

    /// Shows an error from the frontend in a message box.
    pub fn notify(&mut self, title: &str, lines: Vec<String>) {
        self.message(title, lines);
    }

    /// Back from the shell, which is now in `cwd` (if it said so): the
    /// active panel follows it there, the other one is refreshed.
    pub fn after_shell(&mut self, cwd: Option<&Path>) {
        let a = self.active;
        match cwd {
            Some(dir) if dir != self.shell_dir(a) && dir.is_dir() => {
                let dir = dir.to_path_buf();
                self.load(a, dir, None);
                self.reload(1 - a);
            }
            _ => self.after_external(),
        }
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
        if entry.is_parent() {
            return None;
        }
        if entry.is_dir_like() {
            // Sizes inside an archive or on a server would need the whole
            // tree walked: not yet.
            if !self.in_archive(self.active) && !self.on_server(self.active) {
                self.measure_dirs();
            }
            return None;
        }
        let path = panel.path.join(&entry.name);
        if self.in_archive(self.active) || self.on_server(self.active) {
            self.peek(path);
            return None;
        }
        if let Some(request) = self.associated(entry, Action::View) {
            return Some(request);
        }
        self.open_viewer(&path);
        None
    }

    /// Alt+F3: the external viewer (`$PAGER`).
    fn view_external(&mut self) -> Option<Request> {
        let panel = &self.panels[self.active];
        let entry = panel.current().filter(|e| !e.is_dir_like())?;
        let path = panel.path.join(&entry.name);
        if self.in_archive(self.active) || self.on_server(self.active) {
            self.peek(path);
            return None;
        }
        Some(Request::View(path))
    }

    /// F4 (the internal editor) and Alt+F4 (`external`).
    fn edit_current(&mut self, external: bool) -> Option<Request> {
        if self.refuse_in_archive(self.active)
            || self.refuse_on_server(
                self.active,
                t!(
                    "Upravovat soubory přímo na serveru zatím neumím.",
                    "Editing files directly on a server is not supported yet."
                ),
            )
        {
            return None;
        }
        let panel = &self.panels[self.active];
        let entry = panel.current()?;
        if entry.is_dir_like() {
            return None;
        }
        let path = panel.path.join(&entry.name);
        if external {
            return Some(Request::Edit(path));
        }
        if let Some(request) = self.associated(entry, Action::Edit) {
            return Some(request);
        }
        self.open_editor(&path);
        None
    }

    /// The command an association gives `entry` for `action`, macros expanded.
    fn associated(&self, entry: &Entry, action: Action) -> Option<Request> {
        let template = self.associations.iter().filter(|(masks, _)| masks.matches(&entry.display)).find_map(
            |(_, a)| match action {
                Action::Open => a.open.as_ref(),
                Action::View => a.view.as_ref(),
                Action::Edit => a.edit.as_ref(),
            },
        )?;
        let panel = &self.panels[self.active];
        Some(Request::Shell { command: expand(template, panel, entry), cwd: self.shell_dir(self.active) })
    }

    // ---- dialogs -----------------------------------------------------------

    fn message(&mut self, title: &str, lines: Vec<String>) {
        self.message_with(title, lines, true);
    }

    fn message_with(&mut self, title: &str, lines: Vec<String>, danger: bool) {
        self.layers.push(Layer::Confirm(ConfirmDialog::message(title, lines, danger), ConfirmPurpose::Info));
    }

    fn show_help(&mut self) {
        let mut lines: Vec<String> = help::lines().iter().map(|l| (*l).to_string()).collect();
        // The keys in effect, profile and [keys] included.
        lines.push(String::new());
        lines.push(tf!(
            "# Klávesy v panelech (profil {})",
            "# Keys in the panels ({} profile)",
            self.keymap.profile.label()
        ));
        lines.extend(self.keymap.help_lines());
        let plugins = self.plugin_help();
        if !plugins.is_empty() {
            lines.push(String::new());
            lines.push(t!("# Pluginy (F11)", "# Plugins (F11)").to_string());
            lines.extend(plugins);
        }
        self.layers.push(Layer::Text(TextView::new(t!("Nápověda nearmc", "nearmc help"), lines)));
    }

    /// Paths of what an operation acts on, and a short description of them.
    fn targets(&self) -> (Vec<PathBuf>, String) {
        let panel = &self.panels[self.active];
        let targets = panel.targets();
        let paths: Vec<PathBuf> = targets.iter().map(|e| panel.path.join(&e.name)).collect();
        let what = match targets.as_slice() {
            [one] => tf!("„{}“", "“{}”", one.display),
            many => format!(
                "{} {}",
                many.len(),
                plural(many.len(), t!("položku", "item"), t!("položky", "items"), t!("položek", "items"))
            ),
        };
        (paths, what)
    }

    /// F5/F6, and with `current` (Shift) only the item under the cursor,
    /// offered under its own name (a copy or rename next to it).
    fn transfer_form(&mut self, mode: ops::Mode, current: bool) {
        let side = self.active;
        // From an archive only a copy elsewhere: nothing in it can change.
        if (mode == ops::Mode::Move || current) && self.refuse_in_archive(side) {
            return;
        }
        let panel = &self.panels[side];
        let (sources, what, target) = if current {
            let Some(entry) = panel.current().filter(|e| !e.is_parent()) else { return };
            (vec![panel.path.join(&entry.name)], tf!("„{}“", "“{}”", entry.display), entry.display.clone())
        } else {
            let (sources, what) = self.targets();
            let mut target = self.other_path(side).to_string_lossy().into_owned();
            if !target.ends_with('/') {
                target.push('/');
            }
            (sources, what, target)
        };
        if sources.is_empty() {
            return;
        }
        let extract = self.in_archive(side);
        let add = !current && self.in_archive(1 - side);
        let server = self.on_server(side) || (!current && self.on_server(1 - side));
        let (title, verb, button) = match (mode, current) {
            (ops::Mode::Copy, _) if extract => {
                t!(("Rozbalit", "Rozbalit", "&Rozbalit"), ("Extract", "Extract", "&Extract"))
            }
            (ops::Mode::Copy, _) if add => {
                t!(("Přidat do archivu", "Přidat", "&Přidat"), ("Add to archive", "Add", "A&dd"))
            }
            (ops::Mode::Copy, _) => t!(("Kopírovat", "Kopírovat", "&Kopírovat"), ("Copy", "Copy", "&Copy")),
            (ops::Mode::Move, false) => t!(("Přesunout", "Přesunout", "Přes&unout"), ("Move", "Move", "&Move")),
            (ops::Mode::Move, true) => t!(
                ("Přejmenovat", "Přejmenovat nebo přesunout", "Přej&menovat"),
                ("Rename", "Rename or move", "&Rename")
            ),
        };
        let defaults = self.transfer_defaults;
        let existing = t!(
            ["&Ptát se", "Př&epsat", "Přeskoči&t", "Přepsat &starší", "Přejme&novat", "Př&ipojit"],
            ["&Ask", "Over&write", "&Skip", "Overwrite &older", "Re&name", "A&ppend"]
        );
        // Unpacking cannot append to what is there.
        let existing = if extract || add { &existing[..5] } else { &existing[..] };
        let mut form = Form::new(title)
            .text(tf!("{verb} {what} do:", "{verb} {what} to:"))
            .input("target", &target, self.target_history.clone())
            .separator()
            .text(t!("Když cíl existuje:", "If the target exists:"))
            .radios(0, existing, defaults.existing.min(existing.len() - 1));
        if mode == ops::Mode::Copy && !extract && !add && !server {
            form = form
                .separator()
                .check(
                    "preserve",
                    t!(
                        "Zachovat &atributy (práva, vlastník, časy, xattr)",
                        "Keep a&ttributes (mode, owner, times, xattr)"
                    ),
                    Check::from_bool(defaults.preserve),
                )
                .check(
                    "follow",
                    t!("Kopírovat &obsah symbolických odkazů", "Follow s&ymbolic links"),
                    Check::from_bool(defaults.follow),
                );
        }
        let form = form.separator().buttons(&[button, t!("&Zrušit", "Cance&l")], 0);
        let title = match (mode, current) {
            (ops::Mode::Copy, _) if extract => t!("Rozbalení", "Extract"),
            (ops::Mode::Copy, _) if add => t!("Přidání do archivu", "Add to archive"),
            (ops::Mode::Copy, _) => t!("Kopírování", "Copy"),
            (ops::Mode::Move, false) => t!("Přesun", "Move"),
            (ops::Mode::Move, true) => t!("Přejmenování", "Rename"),
        };
        self.layers.push(Layer::Form(form, FormPurpose::Transfer { sources, mode, side, title }));
    }

    /// Alt+F6: links to the selected items.
    fn link_form(&mut self) {
        if self.refuse_in_archive(self.active)
            || self.refuse_on_server(
                self.active,
                t!("Odkazy na serveru zatím vytvářet neumím.", "Creating links on a server is not supported yet."),
            )
        {
            return;
        }
        let side = self.active;
        let (sources, what) = self.targets();
        let [first, ..] = sources.as_slice() else { return };
        let mut target = self.other_path(side).to_string_lossy().into_owned();
        if !target.ends_with('/') {
            target.push('/');
        }
        if let ([_], Some(name)) = (sources.as_slice(), first.file_name()) {
            target.push_str(&name.to_string_lossy());
        }
        let form = Form::new(t!("Vytvořit odkaz", "Make link"))
            .text(tf!("Odkaz na {what}:", "Link to {what}:"))
            .input("target", &target, self.target_history.clone())
            .separator()
            .radios(
                1,
                t!(&["&Symbolický", "Symbolický &relativní", "&Pevný"], &["&Symbolic", "Symbolic &relative", "&Hard"]),
                self.link_kind,
            )
            .separator()
            .buttons(&[t!("&Vytvořit", "&Link"), t!("&Zrušit", "&Cancel")], 0);
        self.layers.push(Layer::Form(form, FormPurpose::Link { sources, side }));
    }

    /// Ctrl+A: permission bits of the selected items.
    fn attributes_form(&mut self) {
        if self.refuse_in_archive(self.active)
            || self.refuse_on_server(
                self.active,
                t!("Práva na serveru zatím měnit neumím.", "Changing permissions on a server is not supported yet."),
            )
        {
            return;
        }
        let side = self.active;
        let panel = &self.panels[side];
        let entries: Vec<&Entry> = panel.targets();
        let [first, ..] = entries.as_slice() else { return };
        let paths: Vec<PathBuf> = entries.iter().map(|e| panel.path.join(&e.name)).collect();
        let dirs = entries.iter().any(|e| e.is_dir_like());
        let state = |bit: u32| {
            let on = entries.iter().filter(|e| e.mode & bit != 0).count();
            if on == 0 {
                Check::Off
            } else if on == entries.len() {
                Check::On
            } else {
                Check::Mixed
            }
        };
        let initial: Vec<(u32, Check)> = MODE_BITS.iter().map(|&(bit, _)| (bit, state(bit))).collect();
        let what = match entries.as_slice() {
            [one] => tf!("„{}“", "“{}”", one.display),
            many => format!(
                "{} {}",
                many.len(),
                plural(many.len(), t!("položka", "item"), t!("položky", "items"), t!("položek", "items"))
            ),
        };
        let mut form = Form::new(t!("Atributy", "Attributes")).text(what);
        let check = |key: &str| initial[MODE_BITS.iter().position(|&(_, k)| k == key).unwrap_or(0)].1;
        if !cfg!(unix) {
            let form = form
                .separator()
                .check(
                    "write",
                    t!("Povolit &zápis (jinak jen pro čtení)", "Allow &writing (otherwise read-only)"),
                    check("write"),
                )
                .separator()
                .buttons(&[t!("&Nastavit", "&Apply"), t!("&Zrušit", "&Cancel")], 0);
            self.layers.push(Layer::Form(form, FormPurpose::Attributes { paths, side, initial }));
            return;
        }
        if let [one] = entries.as_slice() {
            let owner = one.owner.as_deref().map_or_else(|| one.uid.to_string(), str::to_string);
            let group = one.group.as_deref().map_or_else(|| one.gid.to_string(), str::to_string);
            form = form.text(tf!(
                "Vlastník {owner} · skupina {group} · {:04o}",
                "Owner {owner} · group {group} · {:04o}",
                one.mode & 0o7777
            ));
        } else {
            form = form.text(tf!(
                "První: {:04o} (rozdílné hodnoty jsou [?])",
                "First: {:04o} (differing values are [?])",
                first.mode & 0o7777
            ));
        }
        let row = |form: Form, name: &str, keys: [&'static str; 3]| {
            form.row(|r| {
                r.label_w(name, 10)
                    .check_w(keys[0], "", check(keys[0]), 7)
                    .check_w(keys[1], "", check(keys[1]), 7)
                    .check_w(keys[2], "", check(keys[2]), 8)
            })
        };
        form = form.separator().row(|r| {
            r.label_w("", 10)
                .label_w(t!("Čtení", "Read"), 7)
                .label_w(t!("Zápis", "Write"), 7)
                .label_w(t!("Spuštění", "Execute"), 8)
        });
        form = row(form, t!("Vlastník", "Owner"), ["ur", "uw", "ux"]);
        form = row(form, t!("Skupina", "Group"), ["gr", "gw", "gx"]);
        form = row(form, t!("Ostatní", "Others"), ["or", "ow", "ox"]);
        form = form.row(|r| {
            r.check("suid", "Set &UID", check("suid")).check("sgid", "Set &GID", check("sgid")).check(
                "sticky",
                "&Sticky",
                check("sticky"),
            )
        });
        if dirs {
            form = form.separator().check(
                "recursive",
                t!("Včetně &obsahu adresářů", "Including folder c&ontents"),
                Check::Off,
            );
        }
        let form = form.separator().buttons(&[t!("&Nastavit", "&Apply"), t!("&Zrušit", "&Cancel")], 0);
        self.layers.push(Layer::Form(form, FormPurpose::Attributes { paths, side, initial }));
    }

    /// Shift+F4: a new file, straight to the editor.
    fn new_file_dialog(&mut self) {
        if self.refuse_in_archive(self.active)
            || self.refuse_on_server(
                self.active,
                t!(
                    "Nový soubor na serveru zatím vytvořit neumím.",
                    "Creating a new file on a server is not supported yet."
                ),
            )
        {
            return;
        }
        let dialog = InputDialog::new(
            t!("Nový soubor", "New file"),
            t!("Název souboru k úpravě:", "Name of the file to edit:"),
            "",
        );
        self.layers.push(Layer::Input(dialog, InputPurpose::NewFile));
    }

    /// F3 on directories: their sizes (the selected ones, or the current).
    fn measure_dirs(&mut self) {
        let side = self.active;
        let panel = &self.panels[side];
        let selected: Vec<PathBuf> = panel
            .entries()
            .iter()
            .filter(|e| e.is_dir_like() && !e.is_parent() && panel.is_selected(e))
            .map(|e| panel.path.join(&e.name))
            .collect();
        let paths = if selected.is_empty() { panel.current_path().into_iter().collect() } else { selected };
        self.start_job(JobKind::Sizes, t!("Velikost", "Size"), side, None, move |control, ui| {
            ops::sizes(&paths, control, ui)
        });
    }

    /// The question for an existing target.
    fn conflict_form(&mut self, id: u64, conflict: Conflict, reply: Sender<Answer>) {
        let when = |time: Option<SystemTime>| {
            let (date, time) = format::date_time(time);
            format!("{date} {time}")
        };
        let line = |size: u64, time: Option<SystemTime>| format!("{:>16}  {}", format::size_grouped(size), when(time));
        let mut buttons = t!(vec!["&Přepsat", "Př&eskočit", "Přejme&novat"], vec!["&Overwrite", "&Skip", "&Rename"]);
        if conflict.can_append {
            buttons.push(t!("Př&ipojit", "&Append"));
        }
        buttons.extend([t!("Přepsat &starší", "Overwrite ol&der"), t!("&Zrušit", "&Cancel")]);
        let form = Form::new(t!("Cíl už existuje", "Target exists"))
            .text(draw::fit_left(&conflict.target.to_string_lossy(), 64, '…'))
            .separator()
            .row(|r| r.label_w(t!("Nový", "New"), 10).label(&line(conflict.source_size, conflict.source_modified)))
            .row(|r| {
                r.label_w(t!("Stávající", "Existing"), 10).label(&line(conflict.target_size, conflict.target_modified))
            })
            .separator()
            .check("all", t!("&Všem dalším", "Apply to a&ll"), Check::Off)
            .buttons(&buttons, 0);
        self.layers.push(Layer::Form(form, FormPurpose::Conflict { id, conflict, reply }));
    }

    /// The question after an error.
    fn failure_form(&mut self, failure: &Failure, reply: Sender<ErrorChoice>) {
        let mut buttons = t!(vec!["&Opakovat", "&Přeskočit", "Přeskočit &vše"], vec!["&Retry", "&Skip", "Skip &all"]);
        if let Some(alternative) = &failure.alternative {
            buttons.push(alternative);
        }
        buttons.push(t!("&Zrušit", "&Cancel"));
        let form = Form::new(t!("Chyba", "Error"))
            .danger()
            .text(failure.action.clone())
            .text(draw::fit_left(&failure.path.to_string_lossy(), 64, '…'))
            .text(failure.message.clone())
            .buttons(&buttons, 0);
        let alternative = failure.alternative.is_some();
        self.layers.push(Layer::Form(form, FormPurpose::Failure { reply, alternative }));
    }

    /// Remembers a typed target (most recent last, no duplicates).
    fn remember_target(&mut self, text: &str) {
        self.target_history.retain(|t| t != text);
        self.target_history.push(text.to_string());
        if self.target_history.len() > 30 {
            self.target_history.remove(0);
        }
    }

    /// A form was closed: `button` pressed, or `None` (Esc).
    fn on_form(&mut self, form: &Form, purpose: FormPurpose, button: Option<usize>) -> Option<Request> {
        match purpose {
            FormPurpose::ViewerSearch if button == Some(0) => self.on_search_form(form),
            FormPurpose::EditorSearch if button == Some(0) => self.on_editor_search(form),
            FormPurpose::EditorReplace if button == Some(0) => self.on_editor_replace(form),
            FormPurpose::EditorSaveAs if button == Some(0) => self.on_save_as_form(form),
            FormPurpose::Find if button == Some(0) => self.on_find_form(form),
            FormPurpose::Compare if button == Some(0) => self.on_compare_form(form),
            FormPurpose::Transfer { sources, mode, side, title } if button == Some(0) => {
                self.start_transfer(form, sources, mode, side, title);
            }
            FormPurpose::Conflict { id, conflict, reply } => self.answer_conflict(form, id, conflict, reply, button),
            FormPurpose::Failure { reply, alternative } => {
                let choice = match (button, alternative) {
                    (Some(0), _) => ErrorChoice::Retry,
                    (Some(1), _) => ErrorChoice::Skip,
                    (Some(2), _) => ErrorChoice::SkipAll,
                    (Some(3), true) => ErrorChoice::Alternative,
                    _ => ErrorChoice::Cancel,
                };
                let _ = reply.send(choice);
            }
            FormPurpose::Link { sources, side } if button == Some(0) => self.start_link(form, sources, side),
            FormPurpose::Pack { sources, side } if button == Some(0) => self.start_pack(form, sources, side),
            FormPurpose::Attributes { paths, side, initial } if button == Some(0) => {
                self.start_chmod(form, paths, side, &initial);
            }
            FormPurpose::Transfer { .. }
            | FormPurpose::Link { .. }
            | FormPurpose::Pack { .. }
            | FormPurpose::Attributes { .. }
            | FormPurpose::ViewerSearch
            | FormPurpose::EditorSearch
            | FormPurpose::EditorReplace
            | FormPurpose::EditorSaveAs
            | FormPurpose::Find
            | FormPurpose::Compare => {}
        }
        None
    }

    fn start_transfer(&mut self, form: &Form, sources: Vec<PathBuf>, mode: ops::Mode, side: usize, title: &str) {
        let text = form.text_of("target");
        if text.trim().is_empty() {
            return;
        }
        self.remember_target(&text);
        let into = text.ends_with('/') || text.ends_with(std::path::MAIN_SEPARATOR);
        let target = self.resolve(&text);
        let existing = form.radio_of(0);
        self.transfer_defaults.existing = existing;
        if remote::is_remote(&target) || sources.iter().any(|s| remote::is_remote(s)) {
            let existing = EXISTING.get(existing).copied().unwrap_or_default();
            self.start_remote_transfer(sources, target, into, mode, existing, side, title);
            return;
        }
        // In an archive is what its directory is in: an archive file itself
        // is copied whole.
        let from_archive = sources.first().and_then(|s| s.parent()).is_some_and(|p| archive::split(p).is_some());
        if let Some((into_archive, inner)) = archive::split(&target) {
            let refusal = if mode == ops::Mode::Move {
                Some(t!(
                    "Do archivu jde jen kopírovat (F5), ne přesouvat.",
                    "Into an archive you can only copy (F5), not move."
                ))
            } else if from_archive {
                Some(t!(
                    "Z archivu do archivu zatím kopírovat neumím.",
                    "Copying from one archive to another is not supported yet."
                ))
            } else {
                None
            };
            if let Some(refusal) = refusal {
                self.message(title, vec![refusal.to_string()]);
                return;
            }
            let existing = EXISTING.get(existing).copied().unwrap_or_default();
            self.start_pack_into(sources, into_archive, inner, existing, side);
            return;
        }
        if from_archive {
            let existing = EXISTING.get(existing).copied().unwrap_or_default();
            self.start_extract(sources, &target, existing, side);
            return;
        }
        if mode == ops::Mode::Copy {
            self.transfer_defaults.preserve = form.check_of("preserve").is_on();
            self.transfer_defaults.follow = form.check_of("follow").is_on();
        }
        let options = ops::TransferOptions {
            mode,
            existing: EXISTING.get(existing).copied().unwrap_or_default(),
            preserve: self.transfer_defaults.preserve,
            follow_links: self.transfer_defaults.follow,
        };
        let operation = if mode == ops::Mode::Copy { Operation::Copy } else { Operation::Move };
        if !self.guard(operation, &sources, Some(&target)) {
            return;
        }
        let focus = self.new_name(side, &target, into);
        let kind = if mode == ops::Mode::Copy { JobKind::Copy } else { JobKind::Move };
        self.start_job(kind, title, side, focus, move |control, ui| {
            ops::transfer(&sources, &target, into, options, control, ui)
        });
    }

    /// The name for the cursor when `target` is a new name next to the
    /// sources (not a directory to put them in).
    fn new_name(&self, side: usize, target: &Path, into: bool) -> Option<OsString> {
        let renamed = !into && !target.is_dir() && target.parent() == Some(self.panels[side].path.as_path());
        renamed.then(|| target.file_name().map(std::ffi::OsStr::to_os_string)).flatten()
    }

    fn answer_conflict(
        &mut self,
        form: &Form,
        id: u64,
        conflict: Conflict,
        reply: Sender<Answer>,
        button: Option<usize>,
    ) {
        let for_all = form.check_of("all").is_on();
        // `None` is "rename"; the buttons are those of `conflict_form`.
        let mut actions = vec![Some(Resolution::Overwrite), Some(Resolution::Skip), None];
        if conflict.can_append {
            actions.push(Some(Resolution::Append));
        }
        actions.extend([Some(Resolution::OverwriteOlder), Some(Resolution::Cancel)]);
        let resolution = match button.map(|b| actions.get(b).cloned().flatten()) {
            // Rename: for all picks free names, once asks for the name.
            Some(None) if for_all => Resolution::Rename(ops::unique_name(&conflict.target)),
            Some(None) => {
                let suggestion = ops::unique_name(&conflict.target);
                let name = suggestion.file_name().map_or_default(|n| n.to_string_lossy().into_owned());
                let dialog = InputDialog::new(
                    t!("Přejmenovat", "Rename"),
                    t!("Nový název kopie:", "New name of the copy:"),
                    &name,
                );
                self.layers.push(Layer::Input(dialog, InputPurpose::ConflictRename { id, conflict, reply }));
                return;
            }
            Some(Some(resolution)) => resolution,
            None => Resolution::Cancel,
        };
        let _ = reply.send(Answer { resolution, for_all });
    }

    fn start_link(&mut self, form: &Form, sources: Vec<PathBuf>, side: usize) {
        let text = form.text_of("target");
        if text.trim().is_empty() {
            return;
        }
        self.remember_target(&text);
        self.link_kind = form.radio_of(1);
        let kind = [ops::LinkKind::Symbolic, ops::LinkKind::Relative, ops::LinkKind::Hard]
            .get(self.link_kind)
            .copied()
            .unwrap_or(ops::LinkKind::Symbolic);
        let into = text.ends_with('/');
        let target = self.resolve(&text);
        if !self.guard(Operation::Link, &sources, Some(&target)) {
            return;
        }
        let focus = self.new_name(side, &target, into);
        self.start_job(JobKind::Link, t!("Odkazy", "Links"), side, focus, move |control, ui| {
            ops::link(&sources, &target, into, kind, control, ui)
        });
    }

    fn start_chmod(&mut self, form: &Form, paths: Vec<PathBuf>, side: usize, initial: &[(u32, Check)]) {
        // Only what the user changed: a recursive change must not spread
        // bits that merely happened to be set on the top.
        let (mut set, mut clear) = (0, 0);
        for (&(bit, before), &(_, key)) in initial.iter().zip(MODE_BITS) {
            match form.check_of(key) {
                now if now == before => {}
                Check::On => set |= bit,
                Check::Off => clear |= bit,
                Check::Mixed => {}
            }
        }
        let recursive = form.check_of("recursive").is_on();
        if set == 0 && clear == 0 {
            return;
        }
        self.start_job(JobKind::Chmod, t!("Atributy", "Attributes"), side, None, move |control, ui| {
            ops::chmod(&paths, set, clear, recursive, control, ui)
        });
    }

    fn mkdir_dialog(&mut self) {
        if self.refuse_in_archive(self.active) {
            return;
        }
        let dialog = InputDialog::new(
            t!("Nový adresář", "Make folder"),
            t!("Název adresáře (může být i a/b/c):", "Folder name (a/b/c works too):"),
            "",
        );
        self.layers.push(Layer::Input(dialog, InputPurpose::Mkdir));
    }

    fn select_dialog(&mut self, select: bool) {
        let (title, prompt) = if select {
            t!(
                ("Vybrat", "Vybrat soubory podle masky (např. *.rs,*.toml):"),
                ("Select", "Select files by mask (e.g. *.rs,*.toml):")
            )
        } else {
            t!(("Odznačit", "Odznačit soubory podle masky:"), ("Deselect", "Deselect files by mask:"))
        };
        let dialog = InputDialog::new(title, prompt, "*");
        self.layers.push(Layer::Input(dialog, InputPurpose::Select(select)));
    }

    fn filter_dialog(&mut self, side: usize) {
        let dialog = InputDialog::new(
            t!("Filtr panelu", "Panel filter"),
            t!(
                "Zobrazit jen soubory podle masek (za | vyloučit, prázdné = vše):",
                "Show only files matching masks (after | exclude, empty = all):"
            ),
            self.panels[side].filter(),
        );
        self.layers.push(Layer::Input(dialog, InputPurpose::Filter(side)));
    }

    fn set_view(&mut self, side: usize, index: usize) {
        if let Some(view) = self.views.get(index) {
            self.panels[side].set_view(index, view.stripes);
            self.fill_plugin_columns(side);
        }
    }

    /// Ins in the location menu: the panel's directory becomes a favorite.
    fn add_favorite(&mut self, side: usize) {
        let path = self.panels[side].path.clone();
        let index = self.config.favorites.iter().position(|p| *p == path).unwrap_or_else(|| {
            self.config.favorites.push(path);
            self.config.favorites.len() - 1
        });
        self.persist();
        self.location_menu_at(side, Some(index));
    }

    /// Del in the location menu: removes the favorite under the cursor.
    fn remove_favorite(&mut self, side: usize, index: usize) {
        if index < self.config.favorites.len() {
            self.config.favorites.remove(index);
            self.persist();
        }
        let left = self.config.favorites.len();
        self.location_menu_at(side, (left > 0).then(|| index.min(left - 1)));
    }

    /// Saves the settings now (after a change the user expects to stay).
    fn persist(&mut self) {
        if let Err(err) = self.save_config() {
            self.message(
                t!("Nastavení", "Options"),
                vec![t!("Nastavení nelze uložit", "Cannot save the settings").to_string(), err.to_string()],
            );
        }
    }

    fn delete_dialog(&mut self, mode: DeleteMode) {
        if self.refuse_in_archive(self.active) {
            return;
        }
        let (paths, what) = self.targets();
        if paths.is_empty() {
            return;
        }
        if self.on_server(self.active) {
            self.remote_delete_dialog(paths, &what);
            return;
        }
        let (title, lines, button) = match mode {
            DeleteMode::Trash => (
                t!("Do koše", "Move to trash"),
                vec![tf!("Přesunout {what} do koše?", "Move {what} to the trash?")],
                t!("Do koše", "Trash"),
            ),
            DeleteMode::Permanent => (
                t!("Trvale smazat", "Delete permanently"),
                vec![tf!("Trvale smazat {what}? Nelze vrátit.", "Delete {what} permanently? Cannot be undone.")],
                t!("Smazat", "Delete"),
            ),
            DeleteMode::Wipe => (
                t!("Přepsat a smazat", "Wipe"),
                vec![
                    tf!("Přepsat {what} nulami a smazat?", "Overwrite {what} with zeros and delete?"),
                    t!("Obsah ani názvy nepůjde obnovit.", "Neither contents nor names can be recovered.").to_string(),
                    t!(
                        "Na SSD a discích s copy-on-write (btrfs, ZFS, APFS)",
                        "On SSDs and copy-on-write disks (btrfs, ZFS, APFS)"
                    )
                    .to_string(),
                    t!("nemusí přepsání zasáhnout všechny kopie dat.", "wiping may not reach every copy of the data.")
                        .to_string(),
                ],
                t!("Přepsat a smazat", "Wipe"),
            ),
        };
        let dialog = ConfirmDialog::new(title, lines, &[button, t!("Zrušit", "Cancel")], mode != DeleteMode::Trash);
        let side = self.active;
        self.layers.push(Layer::Confirm(dialog, ConfirmPurpose::Delete { paths, mode, side }));
    }

    /// F10: asks first when operations are still running.
    fn quit(&mut self) -> Option<Request> {
        if self.jobs.is_empty() {
            return Some(Request::Quit);
        }
        let n = self.jobs.len();
        let lines = vec![
            tf!(
                "Ještě běží {n} {}.",
                "{n} {} still running.",
                plural(n, t!("operace", "operation"), t!("operace", "operations"), t!("operací", "operations"))
            ),
            t!("Přerušit a skončit?", "Stop them and quit?").to_string(),
        ];
        let dialog =
            ConfirmDialog::new(t!("Konec", "Quit"), lines, &[t!("Skončit", "Quit"), t!("Zrušit", "Cancel")], true);
        self.layers.push(Layer::Confirm(dialog, ConfirmPurpose::Quit));
        None
    }

    fn on_input(&mut self, text: &str, purpose: InputPurpose) -> Option<Request> {
        let purpose = match purpose {
            InputPurpose::Color(role) => {
                self.on_color_input(role, text);
                return None;
            }
            InputPurpose::Shell => {
                self.on_shell_input(text);
                return None;
            }
            InputPurpose::FontSize => {
                self.on_font_size_input(text);
                return None;
            }
            InputPurpose::Filter(side) => {
                // An empty filter switches it off.
                self.panels[side].set_filter(text);
                self.persist();
                return None;
            }
            InputPurpose::ViewerGoto => {
                self.on_goto(text);
                return None;
            }
            InputPurpose::UserMenu { template, mut answers } => {
                answers.push(text.to_string());
                return self.ask_or_run(template, answers);
            }
            InputPurpose::Secret(reply) => {
                let _ = reply.send(Some(text.to_string()));
                return None;
            }
            InputPurpose::Connect(side) => {
                self.on_connect_input(side, text);
                return None;
            }
            InputPurpose::ConflictRename { id, conflict, reply } => {
                let name = text.trim();
                if name.is_empty() || name.contains('/') {
                    self.conflict_form(id, conflict, reply);
                } else {
                    let target = conflict.target.with_file_name(name);
                    let _ = reply.send(Answer { resolution: Resolution::Rename(target), for_all: false });
                }
                return None;
            }
            other => other,
        };
        if text.trim().is_empty() {
            return None;
        }
        let a = self.active;
        match purpose {
            InputPurpose::Mkdir if self.on_server(a) => {
                let path = self.resolve(text);
                self.start_remote_mkdir(path, a);
            }
            InputPurpose::Mkdir => {
                let path = self.resolve(text);
                if !self.guard(Operation::Mkdir, std::slice::from_ref(&path), None) {
                    return None;
                }
                let result = ops::mkdir(&path);
                let hook = self.pending_hook.take();
                self.hooks_after(hook, result.is_ok());
                match result {
                    Ok(()) => {
                        // Put the cursor on the first new component in this panel.
                        let focus = path
                            .strip_prefix(&self.panels[a].path)
                            .ok()
                            .and_then(|rest| rest.components().next())
                            .map(|c| c.as_os_str().to_os_string());
                        self.reload_focus(a, focus);
                    }
                    Err(err) => {
                        self.message(
                            t!("Nový adresář", "Make folder"),
                            vec![path.display().to_string(), ops::describe(&err)],
                        );
                    }
                }
            }
            InputPurpose::NewFile => {
                let path = self.resolve(text);
                self.open_editor(&path);
            }
            InputPurpose::EditorGoto => self.on_editor_goto(text),
            InputPurpose::Select(select) => {
                self.panels[a].select_mask(text.trim(), select, false);
            }
            InputPurpose::Filter(_)
            | InputPurpose::Color(_)
            | InputPurpose::Shell
            | InputPurpose::FontSize
            | InputPurpose::Secret(_)
            | InputPurpose::Connect(_)
            | InputPurpose::ConflictRename { .. }
            | InputPurpose::ViewerGoto
            | InputPurpose::UserMenu { .. } => {}
        }
        None
    }

    fn on_confirm(&mut self, index: usize, purpose: ConfirmPurpose) -> Option<Request> {
        match purpose {
            ConfirmPurpose::Info => {}
            ConfirmPurpose::Install => match index {
                0 => return Some(Request::Install),
                2 => self.no_install_offer = true,
                _ => {}
            },
            ConfirmPurpose::Delete { paths, side, .. } if paths.iter().any(|p| remote::is_remote(p)) => {
                if index == 0 {
                    self.start_remote_delete(paths, side);
                }
            }
            ConfirmPurpose::Delete { paths, mode, side } => {
                if index == 0 && self.guard(Operation::Delete, &paths, None) {
                    let title = match mode {
                        DeleteMode::Trash => t!("Přesun do koše", "Move to trash"),
                        DeleteMode::Permanent => t!("Mazání", "Delete"),
                        DeleteMode::Wipe => t!("Přepsání a smazání", "Wipe"),
                    };
                    self.start_job(JobKind::Delete(mode), title, side, None, move |control, ui| {
                        ops::delete(&paths, mode, control, ui)
                    });
                }
            }
            ConfirmPurpose::CancelJob { id, resume } => {
                if let Some(job) = self.jobs.iter_mut().find(|j| j.id == id) {
                    if index == 0 {
                        job.control.cancel();
                        job.set_paused(false);
                    } else if resume {
                        job.set_paused(false);
                    }
                }
            }
            ConfirmPurpose::Quit => {
                if index == 0 {
                    self.cancel_jobs();
                    return Some(Request::Quit);
                }
            }
            ConfirmPurpose::HostKey(reply) => {
                let _ = reply.send(index == 0);
            }
            ConfirmPurpose::EditorClose => self.on_editor_close(index),
            ConfirmPurpose::EditorSave(stage, after) => {
                if index == 0 {
                    self.editor_save(stage, after);
                }
            }
            ConfirmPurpose::EditorEncode(after) => self.on_editor_encode(index, after),
            ConfirmPurpose::EditorReplace { query, with } => self.on_editor_replace_answer(index, query, with),
        }
        None
    }

    // ---- menus -------------------------------------------------------------

    fn location_menu(&mut self, side: usize) {
        self.location_menu_at(side, None);
    }

    /// The location menu; `favorite` puts the cursor on that favorite.
    fn location_menu_at(&mut self, side: usize, favorite: Option<usize>) {
        let mut items = Vec::new();
        let mut paths = Vec::new();
        if let Some(home) = &self.home {
            items.push(MenuItem::new(t!("~   Domovský adresář", "~   Home folder"), home.to_string_lossy()));
            paths.push(home.clone());
        }
        // Windows has drives instead of one root.
        if !cfg!(windows) {
            items.push(MenuItem::new(t!("/   Kořen", "/   Root"), "/"));
            paths.push(PathBuf::from("/"));
        }
        for drive in mounts::drives() {
            let letter = drive.to_string_lossy().chars().next().unwrap_or('?');
            items.push(MenuItem::new(format!("{letter}:  {}", t!("Disk", "Drive")), drive.to_string_lossy()));
            paths.push(drive);
        }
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
        let first_favorite = items.len();
        let mut favorites = vec![None; first_favorite];
        for (i, path) in self.config.favorites.iter().enumerate() {
            // Hot keys 1–9 pick the first nine at once.
            let hotkey = u32::try_from(i + 1).ok().filter(|n| *n <= 9).and_then(|n| char::from_digit(n, 10));
            let label = format!("{}   {}", hotkey.unwrap_or(' '), panel_ui::display_path(path, self.home.as_deref()));
            let item = MenuItem::new(label, "★");
            items.push(match hotkey {
                Some(key) => item.with_hotkey(key),
                None => item,
            });
            paths.push(path.clone());
            favorites.push(Some(i));
        }
        let other = self.panels[1 - side].path.clone();
        items.push(MenuItem::new(t!("⇄   Druhý panel", "⇄   Other panel"), other.to_string_lossy()));
        paths.push(other);
        favorites.push(None);
        for (item, path) in remote::server_items() {
            items.push(item);
            paths.push(path);
            favorites.push(None);
        }
        let current = &self.panels[side].path;
        let selected = favorite.map_or_else(
            || {
                paths
                    .iter()
                    .enumerate()
                    .filter(|(_, p)| current.starts_with(p))
                    .max_by_key(|(_, p)| p.components().count())
                    .map_or(0, |(i, _)| i)
            },
            |f| first_favorite + f,
        );
        let title = if side == 0 {
            t!("Levý panel · Ins přidat oblíbený", "Left panel · Ins add favorite")
        } else {
            t!("Pravý panel · Ins přidat oblíbený", "Right panel · Ins add favorite")
        };
        let menu = Menu::new(title, items).with_selected(selected);
        self.layers.push(Layer::Menu(menu, MenuPurpose::Location { side, paths, favorite: favorites }));
    }

    fn dir_history_menu(&mut self) {
        let panel = &self.panels[self.active];
        let paths: Vec<PathBuf> = panel.history.iter().rev().cloned().collect();
        if paths.is_empty() {
            return;
        }
        let items = paths.iter().map(|p| MenuItem::new(panel_ui::display_path(p, self.home.as_deref()), "")).collect();
        let menu =
            Menu::new(t!("Historie adresářů", "Folder history"), items).with_selected(usize::from(paths.len() > 1));
        self.layers.push(Layer::Menu(menu, MenuPurpose::DirHistory(paths)));
    }

    fn command_history_menu(&mut self) {
        let commands: Vec<String> = self.history.iter().rev().cloned().collect();
        if commands.is_empty() {
            return self.message_with(
                t!("Historie příkazů", "Command history"),
                vec![t!("Zatím žádné příkazy.", "No commands yet.").to_string()],
                false,
            );
        }
        let items = commands.iter().map(|c| MenuItem::new(c.clone(), "")).collect();
        let menu = Menu::new(t!("Historie příkazů", "Command history"), items).filterable();
        self.layers.push(Layer::Menu(menu, MenuPurpose::CommandHistory(commands)));
    }

    /// An item of the F9 menu.
    fn on_option(&mut self, item: Option<OptionItem>) -> Option<Request> {
        let a = self.active;
        match item {
            Some(OptionItem::Style) => {
                let items = LineStyle::ALL.iter().map(|s| MenuItem::new(s.label(), "")).collect();
                let current = LineStyle::ALL.iter().position(|s| *s == self.theme.style).unwrap_or(0);
                self.layers.push(Layer::Menu(
                    Menu::new(t!("Styl čar", "Line style"), items).with_selected(current),
                    MenuPurpose::Styles,
                ));
            }
            Some(OptionItem::Palette) => {
                let items = PaletteKind::ALL.iter().map(|p| MenuItem::new(p.label(), "")).collect();
                let current = PaletteKind::ALL.iter().position(|p| *p == self.theme.palette).unwrap_or(0);
                self.layers.push(Layer::Menu(
                    Menu::new(t!("Barvy", "Colors"), items).with_selected(current),
                    MenuPurpose::Palettes,
                ));
            }
            Some(OptionItem::View) => {
                let items = self
                    .views
                    .iter()
                    .enumerate()
                    .map(|(i, v)| {
                        let key = char::from_digit(u32::try_from((i + 1) % 10).unwrap_or(0), 10).unwrap_or('0');
                        MenuItem::new(format!("{key}  {}", v.display_name()), format!("{}  Ctrl+{key}", v.codes()))
                            .with_hotkey(key)
                    })
                    .collect();
                let current = self.panels[a].view;
                self.layers.push(Layer::Menu(
                    Menu::new(t!("Režim zobrazení", "View mode"), items).with_selected(current),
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
                self.layers.push(Layer::Menu(
                    Menu::new(t!("Řazení", "Sort by"), items).with_selected(current),
                    MenuPurpose::Sorts,
                ));
            }
            Some(OptionItem::Hidden) => {
                let show = !self.panels[a].show_hidden;
                for panel in &mut self.panels {
                    panel.set_show_hidden(show);
                }
                self.persist();
            }
            Some(OptionItem::Filter) => self.filter_dialog(a),
            Some(OptionItem::Icons) => {
                let items = IconSet::ALL.iter().map(|i| MenuItem::new(i.label(), i.hint())).collect();
                let current = IconSet::ALL.iter().position(|i| *i == self.theme.icons).unwrap_or(0);
                self.layers.push(Layer::Menu(
                    Menu::new(t!("Ikony", "Icons"), items).with_selected(current),
                    MenuPurpose::Icons,
                ));
            }
            Some(OptionItem::Language) => {
                let items = LanguageSetting::ALL.iter().map(|l| MenuItem::new(l.label(), "")).collect();
                let current = LanguageSetting::ALL.iter().position(|l| *l == self.config.language).unwrap_or(0);
                let menu = Menu::new("Jazyk · Language", items).with_selected(current);
                self.layers.push(Layer::Menu(menu, MenuPurpose::Languages));
            }
            Some(OptionItem::Colors) => self.colors_menu(1),
            Some(OptionItem::Keys) => {
                let items = Profile::ALL.iter().map(|p| MenuItem::new(p.label(), p.hint())).collect();
                let current = Profile::ALL.iter().position(|p| *p == self.keymap.profile).unwrap_or(0);
                let menu = Menu::new(t!("Klávesy", "Keys"), items).with_selected(current);
                self.layers.push(Layer::Menu(menu, MenuPurpose::Keymaps));
            }
            Some(OptionItem::Shell) => self.shell_menu(),
            Some(OptionItem::Font) => self.font_menu(),
            Some(OptionItem::FontSize) => self.font_size_dialog(),
            Some(OptionItem::Find) => self.find_form(),
            Some(OptionItem::Compare) => self.compare_form(),
            Some(OptionItem::UserMenu) => self.user_menu(),
            Some(OptionItem::Help) => self.show_help(),
            Some(OptionItem::Quit) => return Some(Request::Quit),
            None => {}
        }
        None
    }

    fn options_menu(&mut self) {
        let panel = &self.panels[self.active];
        let brief = |label: &str| label.split(" (").next().unwrap_or(label).to_string();
        let sort = format!("{}{}", panel.sort.key.label(), if panel.sort.reverse { " ↓" } else { "" });
        let hidden = if panel.show_hidden { t!("zobrazeny", "shown") } else { t!("skryty", "hidden") };
        let filter =
            if panel.filter().is_empty() { t!("vypnut", "off").to_string() } else { panel.filter().to_string() };
        let entries = [
            (OptionItem::Find, t!("Hledat soubory", "Find files"), self.keymap.hint(KeyAction::Find)),
            (OptionItem::Compare, t!("Porovnat adresáře", "Compare folders"), self.keymap.hint(KeyAction::Compare)),
            (OptionItem::UserMenu, t!("Uživatelské menu", "User menu"), self.keymap.hint(KeyAction::UserMenu)),
            (OptionItem::Style, t!("Styl čar", "Line style"), brief(self.theme.style.label())),
            (OptionItem::Palette, t!("Barvy", "Colors"), self.theme.palette.label().to_string()),
            (OptionItem::Colors, t!("Upravit barvy…", "Edit colors…"), String::new()),
            (
                OptionItem::View,
                t!("Režim zobrazení", "View mode"),
                self.views.get(panel.view).map_or_else(String::new, |v| v.display_name().to_string()),
            ),
            (OptionItem::Sort, t!("Řazení", "Sort by"), sort),
            (OptionItem::Hidden, t!("Skryté soubory", "Hidden files"), hidden.to_string()),
            (OptionItem::Filter, t!("Filtr panelu", "Panel filter"), filter),
            (OptionItem::Icons, t!("Ikony", "Icons"), self.theme.icons.label().to_string()),
            (OptionItem::Language, "Jazyk · Language", self.config.language.label().to_string()),
            (OptionItem::Keys, t!("Klávesy", "Keys"), self.keymap.profile.label().to_string()),
            (OptionItem::Shell, t!("Shell", "Shell"), self.shell_label()),
            (OptionItem::Font, t!("Písmo", "Font"), self.font_label()),
            (OptionItem::FontSize, t!("Velikost písma", "Font size"), self.font_size_label()),
            (OptionItem::Help, t!("Nápověda", "Help"), self.keymap.hint(KeyAction::Help)),
            (OptionItem::Quit, t!("Konec", "Quit"), self.keymap.hint(KeyAction::Quit)),
        ];
        let font = self.font_offered();
        let entries: Vec<_> = entries
            .into_iter()
            .filter(|(item, ..)| font || !matches!(item, OptionItem::Font | OptionItem::FontSize))
            .collect();
        let items = entries.iter().map(|(_, label, hint)| MenuItem::new(*label, hint.clone())).collect();
        let actions = entries.iter().map(|(item, ..)| *item).collect();
        let menu = Menu::new(t!("Nastavení", "Options"), items);
        self.layers.push(Layer::Menu(menu, MenuPurpose::Options(actions)));
    }

    /// A choice in one of the F9 settings menus.
    fn on_setting_menu(&mut self, index: usize, purpose: &MenuPurpose) {
        let a = self.active;
        match purpose {
            MenuPurpose::Styles => {
                if let Some(style) = LineStyle::ALL.get(index) {
                    self.theme.set_style(*style);
                }
            }
            MenuPurpose::Palettes => {
                if let Some(palette) = PaletteKind::ALL.get(index) {
                    self.theme.set_palette(*palette);
                    self.apply_colors();
                }
            }
            MenuPurpose::Icons => {
                if let Some(icons) = IconSet::ALL.get(index) {
                    self.theme.icons = *icons;
                }
            }
            MenuPurpose::Views => self.set_view(a, index),
            MenuPurpose::Keymaps => {
                if let Some(profile) = Profile::ALL.get(index) {
                    self.config.keymap = *profile;
                    // Mistakes in [keys] were reported at start.
                    self.keymap = Keymap::new(*profile, &self.config.keys).0;
                }
            }
            MenuPurpose::Languages => {
                if let Some(setting) = LanguageSetting::ALL.get(index) {
                    self.config.language = *setting;
                    nearmc_core::i18n::set_language(setting.resolve());
                }
            }
            MenuPurpose::Sorts => {
                if let Some(key) = SortKey::ALL.get(index) {
                    self.panels[a].set_sort(*key);
                }
            }
            _ => {}
        }
    }

    fn on_menu(&mut self, index: usize, purpose: MenuPurpose) -> Option<Request> {
        // Settings chosen in F9 are saved at once.
        if matches!(
            purpose,
            MenuPurpose::Styles
                | MenuPurpose::Palettes
                | MenuPurpose::Icons
                | MenuPurpose::Views
                | MenuPurpose::Sorts
                | MenuPurpose::Languages
                | MenuPurpose::Keymaps
        ) {
            self.on_setting_menu(index, &purpose);
            self.persist();
            return None;
        }
        let a = self.active;
        match purpose {
            MenuPurpose::Location { side, paths, .. } if paths.get(index) == Some(&remote::new_connection_item()) => {
                self.connect_dialog(side);
            }
            MenuPurpose::Location { side, paths, .. } => {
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
            MenuPurpose::Jobs(ids) => self.show_job(ids.get(index).copied()),
            MenuPurpose::CommandHistory(commands) => {
                if let Some(command) = commands.get(index) {
                    self.cmdline.set(command);
                }
            }
            MenuPurpose::Options(actions) => return self.on_option(actions.get(index).copied()),
            MenuPurpose::Colors => self.on_colors_menu(index),
            MenuPurpose::Shells(values) => self.on_shell_menu(values.get(index)),
            MenuPurpose::Fonts(values) => self.on_font_menu(values.get(index)),
            MenuPurpose::Styles
            | MenuPurpose::Palettes
            | MenuPurpose::Icons
            | MenuPurpose::Views
            | MenuPurpose::Sorts
            | MenuPurpose::Languages
            | MenuPurpose::Keymaps => {}
            MenuPurpose::Encodings => self.on_encoding(index),
            MenuPurpose::EditorEncodings => self.on_editor_encoding(index),
            MenuPurpose::PluginCommands(commands) => return self.on_plugins_menu(index, &commands),
            MenuPurpose::PluginList => self.on_plugin_list(index),
            MenuPurpose::User { title, items } => return self.on_user_item(&title, items, index),
        }
        None
    }

    // ---- drawing -------------------------------------------------------------

    /// `user@host:path$ `, with the path shortened to leave room for typing.
    fn prompt(&self, width: u16) -> String {
        // A panel without files works with the file panel beside it.
        let side = if self.sides[self.active].is_files() { self.active } else { 1 - self.active };
        // Commands for a panel on a server run here, in the home directory.
        let dir = if self.on_server(side) { self.shell_dir(side) } else { self.panels[side].path.clone() };
        let path = panel_ui::display_path(&dir, self.home.as_deref());
        let room = usize::from(width / 2).saturating_sub(draw::width(&self.user_host) + 3).max(8);
        format!("{}:{}$ ", self.user_host, draw::fit_left(&path, room, '…'))
    }

    /// Draws everything. Returns where the text cursor should be.
    pub fn render(&mut self, area: Rect, buf: &mut Buffer) -> Option<(u16, u16)> {
        let theme = self.theme.clone();
        let c = &theme.colors;
        draw::fill(buf, area, Theme::style(c.cmd_fg, c.screen_bg));
        if area.width < 40 || area.height < 10 {
            draw::text(
                buf,
                area.x,
                area.y,
                t!("Okno je příliš malé", "Window is too small"),
                area.width,
                Theme::style(c.cmd_fg, c.screen_bg),
            );
            return None;
        }
        let full = self.layers.iter().rposition(|l| matches!(l, Layer::Viewer(_) | Layer::Editor(_)));
        if let Some(index) = full {
            let cursor = if matches!(self.layers[index], Layer::Editor(_)) {
                self.render_editor(index, area, buf, &theme)
            } else {
                self.render_viewer(area, buf, &theme);
                None
            };
            return self.render_layers(index + 1, area, buf, &theme, cursor);
        }
        self.sync_sides();
        let panels_h = area.height - 2;
        let left_w = area.width / 2;
        let rects = [
            Rect::new(area.x, area.y, left_w, panels_h),
            Rect::new(area.x + left_w, area.y, area.width - left_w, panels_h),
        ];
        let home = self.home.clone();
        for side in 0..2 {
            if self.render_side(side, buf, rects[side], &theme) {
                continue;
            }
            let active = side == self.active;
            let view = self.panels[side].view.min(self.views.len().saturating_sub(1));
            self.geometry[side] = panel_ui::render(
                buf,
                rects[side],
                &mut self.panels[side],
                &self.views[view],
                active,
                &theme,
                home.as_deref(),
            );
        }
        let prompt = self.prompt(area.width);
        let cmd_area = Rect::new(area.x, area.y + panels_h, area.width, 1);
        let mut cursor = Some(dialog::command_line(buf, cmd_area, &prompt, &self.cmdline, &theme));
        self.key_bar_y = area.y + area.height - 1;
        let labels = self.keymap.bar_labels(self.held);
        let labels: [&str; 10] = std::array::from_fn(|i| labels[i].as_str());
        self.key_bar = dialog::key_bar(buf, Rect::new(area.x, self.key_bar_y, area.width, 1), &labels, &theme);
        if let Some(pattern) = &self.quick {
            cursor = Some(panel_ui::quick_search(buf, rects[self.active], pattern, &theme));
        }
        self.background_jobs(buf, cmd_area, &theme);
        self.render_layers(0, area, buf, &theme, cursor)
    }

    /// The modifiers held now (a frontend that sees them alone, like FAR's
    /// key bar showing the Alt keys while Alt is down); true if they changed.
    pub fn set_held(&mut self, mods: Mods) -> bool {
        let changed = self.held != mods;
        self.held = mods;
        changed
    }

    /// The file lists drawn by the last [`Self::render`] that scroll as a
    /// whole, for a frontend that slides them smoothly. Only one-column
    /// lists without anything drawn over them; `key` changes when the list
    /// itself does (another folder, view, sort, a refresh with other files).
    #[must_use]
    pub fn scroll_regions(&self) -> Vec<ScrollRegion> {
        use std::hash::{Hash, Hasher};
        if !self.layers.is_empty() {
            return Vec::new();
        }
        (0..2)
            .filter(|&side| matches!(self.sides[side], Side::Files) && self.geometry[side].stripes.len() == 1)
            .filter(|&side| !self.panels[side].loading && self.geometry[side].list.height > 0)
            .map(|side| {
                let panel = &self.panels[side];
                let mut hasher = std::hash::DefaultHasher::new();
                (side, &panel.path, panel.view, panel.show_hidden, panel.entries().len()).hash(&mut hasher);
                (format!("{:?}", panel.sort), panel.filter(), &panel.temporary).hash(&mut hasher);
                ScrollRegion { area: self.geometry[side].list, key: hasher.finish(), top: panel.top }
            })
            .collect()
    }

    /// Draws the layers from `first` up; returns the text cursor.
    fn render_layers(
        &mut self,
        first: usize,
        area: Rect,
        buf: &mut Buffer,
        theme: &Theme,
        mut cursor: Option<(u16, u16)>,
    ) -> Option<(u16, u16)> {
        let theme = theme.clone();
        for layer in self.layers.iter_mut().skip(first) {
            cursor = match layer {
                Layer::Input(dialog, _) => Some(dialog.render(buf, area, &theme)),
                Layer::Form(form, _) => form.render(buf, area, &theme),
                Layer::Confirm(dialog, _) => {
                    dialog.render(buf, area, &theme);
                    None
                }
                Layer::Menu(menu, _) => {
                    menu.render(buf, area, &theme);
                    None
                }
                Layer::Progress { id, focus } => {
                    if let Some(job) = self.jobs.iter().find(|j| j.id == *id) {
                        job.view(*focus).render(buf, area, &theme);
                    }
                    None
                }
                Layer::Text(view) => {
                    view.render(buf, area, &theme);
                    None
                }
                Layer::Find(view) => {
                    view.render(buf, area, &theme);
                    None
                }
                // Drawn first, by `render`.
                Layer::Viewer(_) | Layer::Editor(_) => None,
            };
        }
        cursor
    }
}

impl App {
    /// Jobs without a window are listed at the right end of the command line.
    fn background_jobs(&self, buf: &mut Buffer, area: Rect, theme: &Theme) {
        let shown = |id: u64| self.layers.iter().any(|l| matches!(l, Layer::Progress { id: s, .. } if *s == id));
        let hidden: Vec<String> = self
            .jobs
            .iter()
            .filter(|j| j.show_at.is_none() && !shown(j.id))
            .map(|j| {
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "a percentage")]
                let percent = (j.fraction() * 100.0).floor() as u32;
                let paused = if j.control.is_paused() { " ⏸" } else { "" };
                format!("{} {percent} %{paused}", j.title)
            })
            .collect();
        if hidden.is_empty() {
            return;
        }
        let text = format!(" {} · F12 ", hidden.join(" · "));
        let width = u16::try_from(draw::width(&text)).unwrap_or(u16::MAX).min(area.width / 2);
        let c = &theme.colors;
        draw::text(buf, area.right() - width, area.y, &text, width, Theme::bold(c.focus_fg, c.focus_bg));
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
/// What a file association is asked for.
#[derive(Clone, Copy, Debug)]
enum Action {
    Open,
    View,
    Edit,
}

/// Fills in an association's macros (see [`Association`]).
fn expand(template: &str, panel: &Panel, entry: &Entry) -> String {
    usermenu::expand(template, usermenu::Macros { panel, entry: Some(entry) }, None, &[])
}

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
    use crate::config::FontSettings;
    use crate::keys::Mods;

    #[test]
    fn the_install_offer() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = app_in(dir.path());
        app.offer_install(None, "1.0.0");
        assert!(app.handle_key(Key::new(KeyCode::Enter, Mods::NONE)).request.is_some_and(|r| r == Request::Install));
        app.offer_install(Some("0.9.0"), "1.0.0");
        assert!(screen(&mut app).contains("0.9.0"));
        press(&mut app, KeyCode::Right, Mods::NONE);
        press(&mut app, KeyCode::Right, Mods::NONE);
        press(&mut app, KeyCode::Enter, Mods::NONE);
        assert!(app.install_offer_declined());
        assert!(app.state().no_install_offer, "remembered");
    }

    #[test]
    fn normalizing_and_quoting() {
        assert_eq!(normalize(Path::new("/a/b/../c/./d")), PathBuf::from("/a/c/d"));
        assert_eq!(normalize(Path::new("/..")), PathBuf::from("/"));
        assert_eq!(quote("plain.txt"), "plain.txt");
        assert_eq!(quote("with space"), "'with space'");
        assert_eq!(quote("it's"), "'it'\\''s'");
    }

    pub(super) fn app_in(dir: &Path) -> App {
        let mut app =
            App::new(Options { left: dir.to_path_buf(), right: dir.to_path_buf(), config_path: None, waker: None });
        settle(&mut app);
        app
    }

    /// Waits for background listings and jobs.
    pub(super) fn settle(app: &mut App) {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            app.poll();
            if !app.busy() || Instant::now() > deadline {
                break;
            }
            thread::sleep(Duration::from_millis(5));
        }
    }

    pub(super) fn screen(app: &mut App) -> String {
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

    pub(super) fn press(app: &mut App, code: KeyCode, mods: Mods) -> Outcome {
        app.handle_key(Key::new(code, mods))
    }

    pub(super) fn type_text(app: &mut App, text: &str) {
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

    /// Moves the cursor of the active panel to `name`.
    pub(super) fn focus(app: &mut App, name: &str) {
        press(app, KeyCode::Home, Mods::NONE);
        for _ in 0..20 {
            if app.panels[app.active].current().is_some_and(|e| e.display == name) {
                return;
            }
            press(app, KeyCode::Down, Mods::NONE);
        }
        panic!("{name} not in the panel");
    }

    #[test]
    fn file_associations() {
        let dir = fixture();
        std::fs::write(dir.path().join("my notes.md"), b"x").unwrap();
        let config = tempfile::tempdir().unwrap();
        let config_path = config.path().join("config.toml");
        std::fs::write(
            &config_path,
            r#"
[[associations]]
masks = "*.md"
open = "glow %f && echo 100%% %n"
view = "bat %p"

[[associations]]
masks = "*.txt,*.md"
edit = "vim %s -- %d"
"#,
        )
        .unwrap();
        let mut app = App::new(Options {
            left: dir.path().to_path_buf(),
            right: dir.path().to_path_buf(),
            config_path: Some(config_path),
            waker: None,
        });
        settle(&mut app);
        let shell = |command: String| Some(Request::Shell { command, cwd: dir.path().to_path_buf() });
        let d = quote(&dir.path().to_string_lossy());

        focus(&mut app, "my notes.md");
        assert_eq!(
            press(&mut app, KeyCode::Enter, Mods::NONE).request,
            shell("glow 'my notes.md' && echo 100% 'my notes'".into())
        );
        let full = quote(&dir.path().join("my notes.md").to_string_lossy());
        assert_eq!(press(&mut app, KeyCode::F(3), Mods::NONE).request, shell(format!("bat {full}")));
        // F4 comes from the second rule; %s is the current file without a selection…
        assert_eq!(press(&mut app, KeyCode::F(4), Mods::NONE).request, shell(format!("vim 'my notes.md' -- {d}")));
        // …and the selected files with one.
        focus(&mut app, "notes.txt");
        press(&mut app, KeyCode::Insert, Mods::NONE);
        focus(&mut app, "readme.md");
        press(&mut app, KeyCode::Insert, Mods::NONE);
        assert_eq!(
            press(&mut app, KeyCode::F(4), Mods::NONE).request,
            shell(format!("vim notes.txt readme.md -- {d}"))
        );
        // No rule for viewing .txt: the built-in viewer; Alt+F3 the external one.
        focus(&mut app, "notes.txt");
        assert_eq!(press(&mut app, KeyCode::F(3), Mods::NONE).request, None);
        assert!(screen(&mut app).contains("hello"));
        press(&mut app, KeyCode::Esc, Mods::NONE);
        assert_eq!(
            press(&mut app, KeyCode::F(3), Mods::ALT).request,
            Some(Request::View(dir.path().join("notes.txt")))
        );
    }

    /// Runs the viewer's search to its end.
    fn finish_search(app: &mut App) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while app.layers.iter().any(|l| matches!(l, Layer::Viewer(v) if v.searching())) && Instant::now() < deadline {
            app.poll();
        }
    }

    #[test]
    fn the_viewer_searches_jumps_and_hands_over_to_the_editor() {
        let dir = tempfile::tempdir().unwrap();
        let text: String = (1..=300).map(|i| format!("řádek číslo {i}\n")).collect::<Vec<_>>().concat();
        std::fs::write(dir.path().join("dlouhý.txt"), text).unwrap();
        let mut app = app_in(dir.path());
        focus(&mut app, "dlouhý.txt");
        press(&mut app, KeyCode::F(3), Mods::NONE);
        let shown = screen(&mut app);
        assert!(shown.contains("řádek číslo 1\n") || shown.contains("řádek číslo 1 "), "{shown}");
        assert!(shown.contains("Nezal."));
        // F7: search; the found line comes onto the screen.
        press(&mut app, KeyCode::F(7), Mods::NONE);
        type_text(&mut app, "ČÍSLO 250");
        press(&mut app, KeyCode::Enter, Mods::NONE);
        finish_search(&mut app);
        assert!(screen(&mut app).contains("řádek číslo 250"));
        // Nothing found: a message.
        press(&mut app, KeyCode::F(7), Mods::NONE);
        press(&mut app, KeyCode::Char('y'), Mods::CTRL);
        type_text(&mut app, "nic takového");
        press(&mut app, KeyCode::Enter, Mods::NONE);
        finish_search(&mut app);
        assert!(screen(&mut app).contains("nenalezeno"));
        press(&mut app, KeyCode::Enter, Mods::NONE);
        // Go to the start, then to 50 %.
        press(&mut app, KeyCode::Home, Mods::NONE);
        assert!(screen(&mut app).contains("řádek číslo 1\n") || screen(&mut app).contains("řádek číslo 1 "));
        press(&mut app, KeyCode::F(5), Mods::NONE);
        type_text(&mut app, "50%");
        press(&mut app, KeyCode::Enter, Mods::NONE);
        assert!(!screen(&mut app).contains("řádek číslo 2 "));
        // Hex mode and an encoding from the menu.
        press(&mut app, KeyCode::F(4), Mods::NONE);
        assert!(screen(&mut app).contains("Text"));
        press(&mut app, KeyCode::F(8), Mods::NONE);
        assert!(screen(&mut app).contains("Windows-1250"));
        press(&mut app, KeyCode::Esc, Mods::NONE);
        // F6: the editor takes over.
        press(&mut app, KeyCode::F(6), Mods::NONE);
        let path = dir.path().join("dlouhý.txt");
        assert!(matches!(app.layers.as_slice(), [Layer::Editor(ed)] if ed.path() == path));
    }

    #[test]
    fn quick_view_info_and_tree_panels() {
        let dir = fixture();
        std::fs::write(dir.path().join("alpha").join("inside.txt"), b"12345").unwrap();
        let mut app = app_in(dir.path());
        // Ctrl+Q: the right panel shows the file under the cursor on the left.
        focus(&mut app, "notes.txt");
        press(&mut app, KeyCode::Char('q'), Mods::CTRL);
        let shown = screen(&mut app);
        assert!(shown.contains("Náhled: notes.txt") && shown.contains("hello"), "{shown}");
        // A directory: its size, counted in the background.
        focus(&mut app, "alpha");
        let deadline = Instant::now() + Duration::from_secs(5);
        while !screen(&mut app).contains("Souborů") && Instant::now() < deadline {
            app.poll();
            thread::sleep(Duration::from_millis(5));
        }
        assert!(screen(&mut app).contains("Souborů"));
        press(&mut app, KeyCode::Char('q'), Mods::CTRL);
        assert!(app.sides[1].is_files());
        // Ctrl+L: disk and folder info.
        press(&mut app, KeyCode::Char('l'), Mods::CTRL);
        let shown = screen(&mut app);
        assert!(shown.contains("Informace") && shown.contains("Celkem") && shown.contains("Složek"), "{shown}");
        // Ctrl+T replaces it with the tree; moving in it moves the file panel.
        press(&mut app, KeyCode::Char('t'), Mods::CTRL);
        assert!(screen(&mut app).contains("Strom"));
        press(&mut app, KeyCode::Tab, Mods::NONE);
        assert_eq!(app.active, 1);
        press(&mut app, KeyCode::Right, Mods::NONE);
        press(&mut app, KeyCode::Right, Mods::NONE);
        assert!(wait_until(&mut app, |app| app.panels[0].path == dir.path().join("alpha")));
        // F5 from the file panel aims at the directory selected in the tree.
        assert_eq!(app.other_path(0), dir.path().join("alpha"));
        press(&mut app, KeyCode::Enter, Mods::NONE);
        assert_eq!(app.active, 0);
        press(&mut app, KeyCode::Char('t'), Mods::CTRL);
        assert!(app.sides[1].is_files());
    }

    #[test]
    fn fuzzy_command_history() {
        let dir = fixture();
        let mut app = app_in(dir.path());
        for command in ["cargo build --release", "git status", "cargo test --workspace"] {
            type_text(&mut app, command);
            assert!(matches!(press(&mut app, KeyCode::Enter, Mods::NONE).request, Some(Request::Shell { .. })));
        }
        press(&mut app, KeyCode::F(8), Mods::ALT);
        type_text(&mut app, "crgbld");
        let text = screen(&mut app);
        assert!(text.contains("crgbld") && !text.contains("git status"), "{text}");
        press(&mut app, KeyCode::Enter, Mods::NONE);
        assert_eq!(app.cmdline.text(), "cargo build --release");
    }

    #[test]
    fn the_panel_follows_the_shell() {
        let dir = fixture();
        let mut app = app_in(dir.path());
        assert_eq!(
            press(&mut app, KeyCode::Char('o'), Mods::CTRL).request,
            Some(Request::UserScreen { cwd: dir.path().to_path_buf() })
        );
        app.after_shell(Some(&dir.path().join("beta")));
        settle(&mut app);
        assert_eq!(app.panels[app.active].path, dir.path().join("beta"));
        // A shell that went nowhere (or somewhere gone) leaves the panel be.
        app.after_shell(Some(&dir.path().join("gone")));
        app.after_shell(None);
        settle(&mut app);
        assert_eq!(app.panels[app.active].path, dir.path().join("beta"));
    }

    #[test]
    fn the_key_bar_shows_the_held_modifiers() {
        let dir = fixture();
        let mut app = app_in(dir.path());
        let last = |app: &mut App| screen(app).lines().last().unwrap_or_default().to_string();
        assert!(last(&mut app).contains("Kopír."), "{}", last(&mut app));
        assert!(app.set_held(Mods::ALT) && !app.set_held(Mods::ALT));
        let bar = last(&mut app);
        assert!(bar.contains("Hledat") && !bar.contains("Kopír."), "{bar}");
        // A click on the bar with Alt held is Alt+F7: the find dialog.
        let x = app.key_bar[6].0;
        let y = app.key_bar_y;
        app.handle_mouse(Mouse { kind: MouseKind::Left, x, y });
        assert!(screen(&mut app).contains("Hledat soubory"));
        app.set_held(Mods::NONE);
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

    /// Waits until the screen shows `text` (a question from a job).
    fn wait_for(app: &mut App, text: &str) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !screen(app).contains(text) {
            assert!(Instant::now() < deadline, "no {text:?} on the screen:\n{}", screen(app));
            app.poll();
            thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn conflicts_ask_and_can_rename() {
        let dir = fixture();
        std::fs::write(dir.path().join("alpha/notes.txt"), b"old").unwrap();
        let mut app = app_in(dir.path());
        focus(&mut app, "notes.txt");
        // The target is offered as the other panel; typing replaces it.
        press(&mut app, KeyCode::F(5), Mods::NONE);
        type_text(&mut app, "alpha/");
        press(&mut app, KeyCode::Enter, Mods::NONE);
        wait_for(&mut app, "Cíl už existuje");
        press(&mut app, KeyCode::Char('n'), Mods::NONE);
        assert!(screen(&mut app).contains("notes (2).txt"));
        press(&mut app, KeyCode::Enter, Mods::NONE);
        settle(&mut app);
        assert_eq!(std::fs::read(dir.path().join("alpha/notes (2).txt")).unwrap(), b"hello");
        assert_eq!(std::fs::read(dir.path().join("alpha/notes.txt")).unwrap(), b"old");
        // The default button overwrites.
        press(&mut app, KeyCode::F(5), Mods::NONE);
        type_text(&mut app, "alpha/");
        press(&mut app, KeyCode::Enter, Mods::NONE);
        wait_for(&mut app, "Cíl už existuje");
        press(&mut app, KeyCode::Enter, Mods::NONE);
        settle(&mut app);
        assert_eq!(std::fs::read(dir.path().join("alpha/notes.txt")).unwrap(), b"hello");
        assert!(app.layers.is_empty());
    }

    #[test]
    fn copy_under_a_new_name_and_wipe() {
        let dir = fixture();
        let mut app = app_in(dir.path());
        focus(&mut app, "notes.txt");
        press(&mut app, KeyCode::F(5), Mods::SHIFT);
        type_text(&mut app, "copy.txt");
        press(&mut app, KeyCode::Enter, Mods::NONE);
        settle(&mut app);
        assert_eq!(std::fs::read(dir.path().join("copy.txt")).unwrap(), b"hello");
        assert_eq!(app.panel(0).current().unwrap().display, "copy.txt");
        press(&mut app, KeyCode::Delete, Mods::ALT);
        assert!(screen(&mut app).contains("Přepsat a smazat"));
        press(&mut app, KeyCode::Enter, Mods::NONE);
        settle(&mut app);
        assert!(!dir.path().join("copy.txt").exists());
        assert_eq!(press(&mut app, KeyCode::F(10), Mods::NONE).request, Some(Request::Quit));
    }

    #[cfg(unix)]
    #[test]
    fn attributes_links_and_sizes() {
        use std::os::unix::fs::PermissionsExt;
        let dir = fixture();
        std::fs::write(dir.path().join("alpha/ten.bin"), [0u8; 10]).unwrap();
        std::fs::set_permissions(dir.path().join("notes.txt"), std::fs::Permissions::from_mode(0o644)).unwrap();
        let mut app = app_in(dir.path());
        focus(&mut app, "notes.txt");
        // Ctrl+A: the ninth check box is "others may execute".
        press(&mut app, KeyCode::Char('a'), Mods::CTRL);
        assert!(screen(&mut app).contains("Atributy"));
        for _ in 0..8 {
            press(&mut app, KeyCode::Tab, Mods::NONE);
        }
        press(&mut app, KeyCode::Char(' '), Mods::NONE);
        press(&mut app, KeyCode::Enter, Mods::NONE);
        settle(&mut app);
        let mode = std::fs::metadata(dir.path().join("notes.txt")).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o645);

        press(&mut app, KeyCode::F(6), Mods::ALT);
        type_text(&mut app, "link.txt");
        press(&mut app, KeyCode::Enter, Mods::NONE);
        settle(&mut app);
        assert_eq!(std::fs::read_link(dir.path().join("link.txt")).unwrap(), dir.path().join("notes.txt"));

        focus(&mut app, "alpha");
        press(&mut app, KeyCode::F(3), Mods::NONE);
        settle(&mut app);
        assert_eq!(app.panel(0).current().unwrap().dir_size, Some(10));
    }

    #[cfg(unix)]
    #[test]
    fn errors_ask_what_next() {
        use std::os::unix::fs::PermissionsExt;
        let dir = fixture();
        let secret = dir.path().join("secret.txt");
        std::fs::write(&secret, b"x").unwrap();
        std::fs::set_permissions(&secret, std::fs::Permissions::from_mode(0o000)).unwrap();
        if std::fs::read(&secret).is_ok() {
            return; // root reads anything
        }
        let mut app = app_in(dir.path());
        focus(&mut app, "secret.txt");
        press(&mut app, KeyCode::F(5), Mods::NONE);
        type_text(&mut app, "alpha/");
        press(&mut app, KeyCode::Enter, Mods::NONE);
        wait_for(&mut app, "Přeskočit vše");
        press(&mut app, KeyCode::Char('p'), Mods::NONE);
        settle(&mut app);
        let text = screen(&mut app);
        assert!(text.contains("secret.txt: "), "{text}");
        assert!(!dir.path().join("alpha/secret.txt").exists());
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
    fn every_style_palette_and_view_renders() {
        let dir = fixture();
        let mut app = app_in(dir.path());
        for style in LineStyle::ALL {
            for palette in PaletteKind::ALL {
                app.theme = Theme::new(style, palette);
                for icons in IconSet::ALL {
                    app.theme.icons = icons;
                    for view in 0..app.views.len() {
                        app.set_view(0, view);
                        let text = screen(&mut app);
                        assert!(text.contains("readme.md"), "{style:?} {palette:?} {icons:?} {view}\n{text}");
                    }
                }
            }
        }
    }

    /// Polls until `done` holds (background threads, debounced refreshes).
    fn wait_until(app: &mut App, mut done: impl FnMut(&App) -> bool) -> bool {
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            app.poll();
            if done(app) {
                return true;
            }
            thread::sleep(Duration::from_millis(10));
        }
        false
    }

    fn shows(app: &App, side: usize, name: &str) -> bool {
        app.panel(side).entries().iter().any(|e| e.display == name)
    }

    #[test]
    fn refreshes_when_the_directory_changes() {
        let dir = fixture();
        let mut app = app_in(dir.path());
        // Keep the cursor on a name; the refresh must not move it.
        press(&mut app, KeyCode::Char('r'), Mods::ALT);
        press(&mut app, KeyCode::Esc, Mods::NONE);
        std::fs::write(dir.path().join("added.txt"), b"x").unwrap();
        assert!(wait_until(&mut app, |app| shows(app, 0, "added.txt") && shows(app, 1, "added.txt")));
        assert_eq!(app.panel(0).current().unwrap().display, "readme.md");
        std::fs::remove_file(dir.path().join("notes.txt")).unwrap();
        assert!(wait_until(&mut app, |app| !shows(app, 0, "notes.txt")));
    }

    #[test]
    fn a_deleted_directory_falls_back_to_its_parent() {
        let dir = fixture();
        let mut app = app_in(dir.path());
        press(&mut app, KeyCode::Char('a'), Mods::ALT);
        press(&mut app, KeyCode::Enter, Mods::NONE);
        settle(&mut app);
        assert_eq!(app.panel(0).path, dir.path().join("alpha"));
        std::fs::remove_dir(dir.path().join("alpha")).unwrap();
        assert!(wait_until(&mut app, |app| app.panel(0).path == dir.path()));
        assert!(app.layers.is_empty(), "no error dialog for a vanished directory");
    }

    #[test]
    fn filter_from_the_options_menu() {
        let dir = fixture();
        let mut app = app_in(dir.path());
        press(&mut app, KeyCode::F(9), Mods::NONE);
        type_text(&mut app, "f"); // jumps to "Filtr panelu"
        press(&mut app, KeyCode::Enter, Mods::NONE);
        type_text(&mut app, "*.md");
        press(&mut app, KeyCode::Enter, Mods::NONE);
        assert!(shows(&app, 0, "readme.md") && !shows(&app, 0, "notes.txt") && shows(&app, 0, "alpha"));
        assert!(screen(&mut app).contains("[*.md]"));
        // An empty filter switches it off.
        app.filter_dialog(0);
        press(&mut app, KeyCode::Backspace, Mods::NONE);
        press(&mut app, KeyCode::Enter, Mods::NONE);
        assert!(shows(&app, 0, "notes.txt"));
    }

    /// Histories and directories come back in the next run; a palette
    /// picked in F9 is saved at once.
    #[test]
    fn state_and_settings_outlive_the_app() {
        let dir = fixture();
        let config = tempfile::tempdir().unwrap();
        let config_path = config.path().join("config.toml");
        let options = || Options {
            left: dir.path().to_path_buf(),
            right: dir.path().to_path_buf(),
            config_path: Some(config_path.clone()),
            waker: None,
        };
        let mut app = App::new(options());
        settle(&mut app);
        type_text(&mut app, "echo ahoj");
        assert!(matches!(press(&mut app, KeyCode::Enter, Mods::NONE).request, Some(Request::Shell { .. })));
        app.load(1, dir.path().join("alpha"), None);
        settle(&mut app);
        app.active = 1;
        app.mask_history.push("*.rs".to_string());
        // F9 → Barvy → Dracula: in the file before nearmc ends.
        app.on_setting_menu(4, &MenuPurpose::Palettes);
        app.persist();
        assert_eq!(Config::load(&config_path).palette, PaletteKind::Dracula);
        app.save_config().unwrap();
        drop(app);

        let state = State::load(&State::path_beside(&config_path));
        assert_eq!(state.right, Some(dir.path().join("alpha")));
        let app = App::new(options());
        assert_eq!(app.history, ["echo ahoj"]);
        assert_eq!(app.mask_history, ["*.rs"]);
        assert_eq!(app.active, 1);
        assert!(app.panel(1).history.contains(&dir.path().join("alpha")));
        assert_eq!(app.theme.palette, PaletteKind::Dracula);
    }

    /// The MC profile: F8 deletes, Ctrl+X d compares, Ctrl+S searches,
    /// Alt+letter does not; `[keys]` changes it, mistakes are reported.
    #[test]
    fn mc_keys_and_changes() {
        let dir = fixture();
        let config = tempfile::tempdir().unwrap();
        let config_path = config.path().join("config.toml");
        std::fs::write(
            &config_path,
            "keymap = \"mc\"\n[keys]\n\"Ctrl+K\" = \"tree\"\n\"F7\" = \"\"\n\"Ctrl+Nic\" = \"quit\"\n",
        )
        .unwrap();
        let mut app = App::new(Options {
            left: dir.path().to_path_buf(),
            right: dir.path().to_path_buf(),
            config_path: Some(config_path.clone()),
            waker: None,
        });
        settle(&mut app);
        assert!(screen(&mut app).contains("Ctrl+Nic"), "a mistake in [keys] is shown");
        press(&mut app, KeyCode::Esc, Mods::NONE);
        focus(&mut app, "notes.txt");
        press(&mut app, KeyCode::F(8), Mods::NONE);
        assert!(screen(&mut app).contains("Trvale smazat"));
        press(&mut app, KeyCode::Esc, Mods::NONE);
        press(&mut app, KeyCode::Char('x'), Mods::CTRL);
        press(&mut app, KeyCode::Char('d'), Mods::NONE);
        assert!(screen(&mut app).contains("Porovnat adresáře"));
        press(&mut app, KeyCode::Esc, Mods::NONE);
        // An unknown second key does nothing, the next key works again.
        press(&mut app, KeyCode::Char('x'), Mods::CTRL);
        press(&mut app, KeyCode::Char('z'), Mods::NONE);
        assert!(app.cmdline.is_empty() && app.layers.is_empty());
        press(&mut app, KeyCode::Char('r'), Mods::ALT);
        assert!(app.quick.is_none(), "Alt+letter is not a search in MC");
        press(&mut app, KeyCode::Char('s'), Mods::CTRL);
        type_text(&mut app, "rea");
        assert_eq!(app.panel(0).current().unwrap().display, "readme.md");
        press(&mut app, KeyCode::Esc, Mods::NONE);
        press(&mut app, KeyCode::F(7), Mods::NONE);
        assert!(app.layers.is_empty(), "F7 unbound by [keys]");
        press(&mut app, KeyCode::Char('k'), Mods::CTRL);
        assert!(app.sides.iter().any(|s| matches!(s, Side::Tree(_))), "Ctrl+K shows the tree");
        press(&mut app, KeyCode::Char('k'), Mods::CTRL);
        // Back to FAR from F9: saved, and Alt+letter searches again.
        app.on_setting_menu(0, &MenuPurpose::Keymaps);
        app.persist();
        assert_eq!(Config::load(&config_path).keymap, Profile::Far);
        assert_eq!(Config::load(&config_path).keys.len(), 3, "[keys] are kept");
        press(&mut app, KeyCode::Char('r'), Mods::ALT);
        assert_eq!(app.quick.as_deref(), Some("r"));
    }

    /// F9 → Shell: the installed shells, automatic first, and one typed in;
    /// a program nearmc cannot follow is refused.
    #[test]
    fn choosing_the_shell() {
        let dir = fixture();
        let config = tempfile::tempdir().unwrap();
        let config_path = config.path().join("config.toml");
        let mut app = App::new(Options {
            left: dir.path().to_path_buf(),
            right: dir.path().to_path_buf(),
            config_path: Some(config_path.clone()),
            waker: None,
        });
        settle(&mut app);
        assert_eq!(app.shell(), nearmc_shell::default_program());
        app.shell_menu();
        assert!(screen(&mut app).contains("Automaticky") && screen(&mut app).contains("Jiný…"));
        let Some(Layer::Menu(_, MenuPurpose::Shells(values))) = app.layers.pop() else { panic!("no shell menu") };
        assert_eq!(values.first(), Some(&Some(String::new())));
        if let Some(Some(first)) = values.get(1) {
            app.on_shell_menu(values.get(1));
            assert_eq!(&Config::load(&config_path).shell, first);
            assert_eq!(app.shell(), PathBuf::from(first));
        }
        // Other…: a program it cannot follow is refused, the setting stays.
        app.on_shell_menu(values.last());
        assert!(matches!(app.layers.last(), Some(Layer::Input(_, InputPurpose::Shell))));
        app.layers.pop();
        let before = app.config.shell.clone();
        app.on_shell_input("no-such-shell-here");
        assert!(screen(&mut app).contains("neumí sledovat"));
        assert_eq!(app.config.shell, before);
        app.layers.clear();
        // Empty: automatic again.
        app.on_shell_input("");
        assert_eq!(Config::load(&config_path).shell, "");
        assert!(app.shell_label().starts_with("automaticky"));
    }

    /// F9 → Písmo, Velikost písma, Ctrl+=: only where the frontend lists
    /// families; everything lands in `[font]`.
    #[test]
    fn choosing_the_font() {
        let dir = fixture();
        let config = tempfile::tempdir().unwrap();
        let config_path = config.path().join("config.toml");
        let mut app = App::new(Options {
            left: dir.path().to_path_buf(),
            right: dir.path().to_path_buf(),
            config_path: Some(config_path.clone()),
            waker: None,
        });
        settle(&mut app);
        let options = |app: &mut App| {
            app.layers.clear();
            app.panel_action(KeyAction::Options, Key::plain(KeyCode::F(9)));
            screen(app)
        };
        assert!(!options(&mut app).contains("Písmo"), "a terminal draws its own font");
        app.set_font_families(vec!["DejaVu Sans Mono".into(), "Fira Code".into()]);
        let text = options(&mut app);
        assert!(text.contains("Písmo") && text.contains("automaticky") && text.contains("14 (Ctrl+="), "{text}");
        app.layers.clear();
        app.font_menu();
        let Some(Layer::Menu(_, MenuPurpose::Fonts(values))) = app.layers.pop() else { panic!("no font menu") };
        assert_eq!(values, ["", "DejaVu Sans Mono", "Fira Code"]);
        app.on_font_menu(values.get(2));
        assert_eq!(Config::load(&config_path).font.family, "Fira Code");
        // The size, with a decimal comma and a line height; nonsense is refused.
        app.on_font_size_input("13,5 1,4");
        let font = Config::load(&config_path).font;
        assert!((font.size - 13.5).abs() < 1e-6 && (font.line_height - 1.4).abs() < 1e-6, "{font:?}");
        app.on_font_size_input("200");
        assert!(screen(&mut app).contains("není velikost"));
        assert!((app.font().size - 13.5).abs() < 1e-6);
        app.layers.clear();
        // Ctrl+= in the window: whole points, within the limits.
        app.zoom_font(1.0);
        assert!((Config::load(&config_path).font.size - 15.0).abs() < 1e-6);
        app.zoom_font(-100.0);
        assert!((app.font().size - FontSettings::MIN_SIZE).abs() < 1e-6);
        // Automatic again leaves no family in the file.
        app.on_font_menu(values.first());
        assert!(!std::fs::read_to_string(&config_path).unwrap().contains("family"));
    }

    /// F9 → Upravit barvy: a color changes at once, is saved for its
    /// palette only and can be restored.
    #[test]
    fn editing_palette_colors() {
        let dir = fixture();
        let config = tempfile::tempdir().unwrap();
        let config_path = config.path().join("config.toml");
        let mut app = App::new(Options {
            left: dir.path().to_path_buf(),
            right: dir.path().to_path_buf(),
            config_path: Some(config_path.clone()),
            waker: None,
        });
        settle(&mut app);
        let dir_role = nearmc_ui::theme::Palette::ROLES.iter().position(|r| *r == "dir").unwrap();
        let red = nearmc_ui::theme::parse_hex("#ff0000").unwrap();
        app.on_option(Some(OptionItem::Colors));
        assert!(screen(&mut app).contains("Barvy: Tmavé"));
        assert!(screen(&mut app).contains("adresáře"));
        // Enter on "adresáře", a new value.
        app.layers.pop();
        app.on_colors_menu(dir_role + 1);
        press(&mut app, KeyCode::Char('y'), Mods::CTRL);
        type_text(&mut app, "#FF0000");
        press(&mut app, KeyCode::Enter, Mods::NONE);
        assert_eq!(app.theme.colors.dir, red);
        assert!(screen(&mut app).contains("#ff0000*"), "back in the list, marked as changed");
        let saved = Config::load(&config_path);
        assert_eq!(saved.colors["dark"]["dir"], "#ff0000");
        // Other palettes keep their colors; back to dark brings the change.
        app.on_setting_menu(2, &MenuPurpose::Palettes);
        assert_ne!(app.theme.colors.dir, red);
        app.on_setting_menu(0, &MenuPurpose::Palettes);
        assert_eq!(app.theme.colors.dir, red);
        // Nonsense is refused, the color stays.
        app.layers.clear();
        app.on_colors_menu(dir_role + 1);
        press(&mut app, KeyCode::Char('y'), Mods::CTRL);
        type_text(&mut app, "červená");
        press(&mut app, KeyCode::Enter, Mods::NONE);
        assert!(screen(&mut app).contains("není barva"));
        assert_eq!(app.theme.colors.dir, red);
        // "Vrátit výchozí barvy".
        app.layers.clear();
        app.on_colors_menu(0);
        assert_eq!(app.theme.colors.dir, nearmc_ui::theme::Palette::of(PaletteKind::Dark).dir);
        assert!(Config::load(&config_path).colors.is_empty());
        // Restarted with a color in the file: applied; a mistake is reported.
        std::fs::write(&config_path, "[colors.dark]\ndir = \"#ff0000\"\nnic = \"#000000\"\n").unwrap();
        let mut app = App::new(Options {
            left: dir.path().to_path_buf(),
            right: dir.path().to_path_buf(),
            config_path: Some(config_path),
            waker: None,
        });
        settle(&mut app);
        assert_eq!(app.theme.colors.dir, red);
        assert!(screen(&mut app).contains("nic = \"#000000\""));
    }

    #[test]
    fn favorites_in_the_location_menu() {
        let dir = fixture();
        let config = tempfile::tempdir().unwrap();
        let config_path = config.path().join("config.toml");
        let mut app = App::new(Options {
            left: dir.path().join("alpha"),
            right: dir.path().to_path_buf(),
            config_path: Some(config_path.clone()),
            waker: None,
        });
        settle(&mut app);
        // Ins in Alt+F1 adds the left panel's directory.
        press(&mut app, KeyCode::F(1), Mods::ALT);
        press(&mut app, KeyCode::Insert, Mods::NONE);
        assert!(screen(&mut app).contains("★"));
        press(&mut app, KeyCode::Esc, Mods::NONE);
        assert_eq!(Config::load(&config_path).favorites, [dir.path().join("alpha")]);
        // Elsewhere, the hot key 1 jumps there.
        app.load(0, dir.path().join("beta"), None);
        settle(&mut app);
        press(&mut app, KeyCode::F(1), Mods::ALT);
        press(&mut app, KeyCode::Char('1'), Mods::NONE);
        settle(&mut app);
        assert_eq!(app.panel(0).path, dir.path().join("alpha"));
        // Del removes it again.
        press(&mut app, KeyCode::F(1), Mods::ALT);
        press(&mut app, KeyCode::Char('1'), Mods::NONE);
        press(&mut app, KeyCode::F(1), Mods::ALT);
        if let Some(Layer::Menu(menu, _)) = app.layers.last_mut() {
            menu.selected = menu.items.iter().position(|i| i.hint == "★").unwrap();
        }
        press(&mut app, KeyCode::Delete, Mods::NONE);
        press(&mut app, KeyCode::Esc, Mods::NONE);
        assert_eq!(Config::load(&config_path).favorites, Vec::<PathBuf>::new());
    }

    #[test]
    fn view_modes_by_ctrl_digits() {
        let dir = fixture();
        let mut app = app_in(dir.path());
        press(&mut app, KeyCode::Char('5'), Mods::CTRL);
        assert_eq!(app.panel(0).view, 4);
        let text = screen(&mut app);
        // A half of 100 columns has no room for owner and group: they drop out.
        assert!(text.contains("Práva") && text.contains("-rw-r--r--") && !text.contains("Vlastník"), "{text}");
        press(&mut app, KeyCode::Char('8'), Mods::CTRL);
        let text = screen(&mut app);
        assert!(text.contains("Vlastník"), "{text}");
        #[cfg(unix)]
        {
            let user = uzers::get_current_username().unwrap().to_string_lossy().into_owned();
            assert!(text.contains(&user), "{text}");
        }
        press(&mut app, KeyCode::Char('1'), Mods::CTRL);
        screen(&mut app);
        assert_eq!(app.panel(0).stripes, 3);
        press(&mut app, KeyCode::Char('0'), Mods::CTRL);
        assert_eq!(app.panel(0).view, 9);
        assert!(screen(&mut app).contains("Změněno"));
    }
}

#[cfg(test)]
mod perf {
    use super::*;

    /// `NEARMC_BIG=/path cargo test --release -p nearmc-app perf -- --ignored --nocapture`
    #[test]
    #[ignore = "needs a big directory"]
    fn big_directory() {
        let Some(dir) = std::env::var_os("NEARMC_BIG") else { return };
        let dir = PathBuf::from(dir);
        let t = Instant::now();
        let entries = LocalFs.read_dir(&dir).unwrap();
        let read = t.elapsed();
        let mut panel = Panel::new(dir.clone());
        let t = Instant::now();
        panel.set_listing(dir.clone(), entries.clone(), None);
        let listing = t.elapsed();
        let t = Instant::now();
        panel.set_sort(SortKey::Extension);
        let by_ext = t.elapsed();
        let t = Instant::now();
        panel.set_sort(SortKey::Size);
        let by_size = t.elapsed();
        let t = Instant::now();
        panel.set_filter("*.rs");
        let filter = t.elapsed();
        panel.set_filter("");
        let t = Instant::now();
        panel.set_listing(dir.clone(), entries, None);
        let refresh = t.elapsed();
        let mut app = App::new(Options { left: dir.clone(), right: dir, config_path: None, waker: None });
        while app.busy() {
            app.poll();
            thread::sleep(Duration::from_millis(5));
        }
        let area = Rect::new(0, 0, 200, 60);
        let mut buf = Buffer::empty(area);
        app.render(area, &mut buf);
        let t = Instant::now();
        for _ in 0..20 {
            app.render(area, &mut buf);
        }
        let frame = t.elapsed() / 20;
        println!(
            "{} entries: read {read:?}, listing {listing:?}, sort by ext {by_ext:?}, by size {by_size:?}, \
             filter {filter:?}, refresh {refresh:?}, frame {frame:?}",
            app.panel(0).entries().len()
        );
    }
}
