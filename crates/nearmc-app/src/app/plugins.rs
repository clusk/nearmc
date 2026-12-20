//! Plugins compiled in: the F11 menu of their commands (run as jobs), their
//! panel columns (filled in the background after each listing), their
//! hooks around operations, and turning them on and off.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;

use nearmc_core::{Column, PluginCode, PluginColumn, ViewSpec, t, tf};
use nearmc_plugins::{Command, Context, Effect, Event, Operation, Plugin, Task};
use nearmc_ui::dialog::{Menu, MenuItem, TextView};
use nearmc_vfs::ops::{self, Control};

use super::{App, Bg, JobKind, Layer, MenuPurpose, Request, remote};

/// The plugins this build has (cargo features of `nearmc-app`).
#[allow(unused_mut, clippy::vec_init_then_push, reason = "each plugin is a cargo feature")]
pub(super) fn registered() -> Vec<Plugin> {
    let mut plugins = Vec::new();
    #[cfg(feature = "plugin-checksum")]
    plugins.push(nearmc_plugin_checksum::plugin());
    #[cfg(feature = "plugin-git")]
    plugins.push(nearmc_plugin_git::plugin());
    plugins
}

/// An operation hooks were asked about, told again when it ends.
#[derive(Clone, Debug)]
pub(super) struct HookOp {
    operation: Operation,
    sources: Vec<PathBuf>,
    target: Option<PathBuf>,
}

/// What a plugin command left when its job ended.
pub(super) type PluginResult = Arc<Mutex<Option<Result<Effect, String>>>>;

/// A command's progress goes to its job's window.
struct JobTask<'a> {
    control: &'a Control,
    ui: &'a mut dyn ops::Ui,
}

impl Task for JobTask<'_> {
    fn progress(&mut self, current: &Path, done: u64, total: u64) {
        let progress = ops::Progress {
            current: current.to_path_buf(),
            done_bytes: done,
            total_bytes: total,
            ..ops::Progress::default()
        };
        self.ui.progress(&progress);
    }

    fn proceed(&mut self) -> bool {
        self.control.proceed()
    }
}

impl App {
    /// Adds a plugin (tests; a frontend with plugins of its own).
    pub fn add_plugin(&mut self, plugin: Plugin) {
        let mut all: Vec<Plugin> = self.plugins.all().map(|(p, _)| p.clone()).collect();
        all.push(plugin);
        self.plugins = nearmc_plugins::Registry::new(all);
        self.plugins.set_disabled(&self.config.plugins.disabled);
        self.views = self.plugin_views();
        self.fill_plugin_columns(0);
        self.fill_plugin_columns(1);
    }

    /// The configured views with plugin columns resolved: their own width
    /// where none is set, left out when no plugin that is on has them.
    pub(super) fn plugin_views(&self) -> Vec<ViewSpec> {
        let mut views = self.config.views.clone();
        for view in &mut views {
            view.columns.retain_mut(|spec| match spec.column {
                Column::Plugin(code) => match self.plugins.column(code) {
                    Some(column) => {
                        if spec.width == nearmc_core::view::PLUGIN_WIDTH {
                            spec.width = column.width();
                        }
                        true
                    }
                    None => false,
                },
                _ => true,
            });
        }
        views
    }

    /// Asks the plugin columns of `side`'s view for the values of its
    /// directory, in the background.
    pub(super) fn fill_plugin_columns(&mut self, side: usize) {
        let panel = &self.panels[side];
        if panel.temporary.is_some() || remote::is_remote(&panel.path) {
            return;
        }
        let Some(view) = self.views.get(panel.view) else { return };
        let codes: Vec<PluginCode> = view
            .columns
            .iter()
            .filter_map(|c| match c.column {
                Column::Plugin(code) => Some(code),
                _ => None,
            })
            .collect();
        for code in codes {
            let Some(column) = self.plugins.column(code).cloned() else { continue };
            let panel = &mut self.panels[side];
            // The header shows at once; the values follow.
            if panel.plugin_column(code).is_none() {
                let header = PluginColumn {
                    header: column.header(),
                    right_aligned: column.right_aligned(),
                    ..PluginColumn::default()
                };
                panel.set_plugin_column(code, header);
            }
            let dir = panel.path.clone();
            let entries: Vec<_> = panel.entries().iter().filter(|e| !e.is_parent()).cloned().collect();
            let (tx, waker) = (self.tx.clone(), self.waker.clone());
            self.plugin_columns_pending += 1;
            thread::spawn(move || {
                // A plugin that panics shows nothing rather than leave the column waiting.
                let values = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| column.values(&dir, &entries)))
                    .unwrap_or_default();
                let _ = tx.send(Bg::PluginColumn { side, code, dir, values });
                if let Some(waker) = waker {
                    waker();
                }
            });
        }
    }

    pub(super) fn on_plugin_column(
        &mut self,
        side: usize,
        code: PluginCode,
        dir: PathBuf,
        values: HashMap<std::ffi::OsString, String>,
    ) {
        self.plugin_columns_pending = self.plugin_columns_pending.saturating_sub(1);
        let Some(column) = self.plugins.column(code) else { return };
        let column = PluginColumn { header: column.header(), right_aligned: column.right_aligned(), dir, values };
        self.panels[side].set_plugin_column(code, column);
    }

    /// Before an operation: hooks may stop it (their reasons are shown).
    /// Otherwise the next job remembers it for telling them the end.
    pub(super) fn guard(&mut self, operation: Operation, sources: &[PathBuf], target: Option<&Path>) -> bool {
        let objections = self.plugins.fire(&Event::Before { operation, sources, target });
        if !objections.is_empty() {
            self.pending_hook = None;
            self.message(t!("Plugin", "Plugin"), objections);
            return false;
        }
        let target = target.map(Path::to_path_buf);
        self.pending_hook = Some(HookOp { operation, sources: sources.to_vec(), target });
        true
    }

    /// After an operation that was guarded.
    pub(super) fn hooks_after(&mut self, hook: Option<HookOp>, ok: bool) {
        let Some(h) = hook else { return };
        let event = Event::After { operation: h.operation, sources: &h.sources, target: h.target.as_deref(), ok };
        let complaints = self.plugins.fire(&event);
        if !complaints.is_empty() {
            self.message(t!("Plugin", "Plugin"), complaints);
        }
    }

    /// A panel shows another directory.
    pub(super) fn hooks_dir_changed(&mut self, side: usize) {
        let dir = self.panels[side].path.clone();
        let complaints = self.plugins.fire(&Event::DirChanged { side, dir: &dir });
        if !complaints.is_empty() {
            self.message_with(t!("Plugin", "Plugin"), complaints, false);
        }
    }

    fn plugin_context(&self) -> Context {
        let panel = &self.panels[self.active];
        let current = panel.current().filter(|e| !e.is_parent()).map(|e| panel.path.join(&e.name));
        let selected =
            panel.entries().iter().filter(|e| panel.is_selected(e)).map(|e| panel.path.join(&e.name)).collect();
        Context { dir: panel.path.clone(), current, selected, other_dir: self.panels[1 - self.active].path.clone() }
    }

    /// F11: the commands of the plugins that make sense here, and the list
    /// of plugins.
    pub(super) fn plugins_menu(&mut self) {
        let ctx = self.plugin_context();
        let commands: Vec<Arc<dyn Command>> =
            self.plugins.commands().filter(|(_, c)| c.available(&ctx)).map(|(_, c)| Arc::clone(c)).collect();
        let mut items: Vec<MenuItem> = commands.iter().map(|c| MenuItem::new(c.label(), c.hint())).collect();
        items.push(MenuItem::new(t!("Pluginy…", "Plugins…"), t!("zapnout a vypnout", "turn on and off")));
        let menu = Menu::new(t!("Pluginy", "Plugins"), items);
        self.layers.push(Layer::Menu(menu, MenuPurpose::PluginCommands(commands)));
    }

    pub(super) fn on_plugins_menu(&mut self, index: usize, commands: &[Arc<dyn Command>]) -> Option<Request> {
        match commands.get(index) {
            Some(command) => self.run_plugin_command(Arc::clone(command)),
            None => self.plugin_list(0),
        }
        None
    }

    fn run_plugin_command(&mut self, command: Arc<dyn Command>) {
        let ctx = self.plugin_context();
        let result: PluginResult = Arc::new(Mutex::new(None));
        let slot = Arc::clone(&result);
        let title = command.label();
        self.start_job(JobKind::Plugin, &title, self.active, None, move |control, ui| {
            let mut task = JobTask { control, ui };
            let run = std::panic::AssertUnwindSafe(|| command.run(&ctx, &mut task));
            let outcome = std::panic::catch_unwind(run)
                .unwrap_or_else(|_| Err(t!("Plugin selhal.", "The plugin failed.").to_string()));
            if let Ok(mut slot) = slot.lock() {
                *slot = Some(outcome);
            }
            ops::Report { cancelled: control.is_cancelled(), ..ops::Report::default() }
        });
        self.plugin_results.insert(self.next_job, result);
    }

    /// A plugin command's job ended: does what it asked for.
    pub(super) fn finish_plugin(&mut self, id: u64, title: &str) -> Option<Request> {
        let outcome = self.plugin_results.remove(&id)?.lock().ok()?.take()?;
        match outcome {
            Err(err) => self.message(title, vec![err]),
            Ok(Effect::Nothing) => {}
            Ok(Effect::Message { title, lines }) if lines.len() > 8 => {
                self.layers.push(Layer::Text(TextView::new(&title, lines)));
            }
            Ok(Effect::Message { title, lines }) => self.message_with(&title, lines, false),
            Ok(Effect::Refresh) => {
                self.reload(0);
                self.reload(1);
            }
            Ok(Effect::View(path)) => self.open_viewer(&path),
            Ok(Effect::Edit(path)) => self.open_editor(&path),
            Ok(Effect::GoTo(path)) => {
                let side = self.active;
                if path.is_dir() {
                    self.load(side, path, None);
                } else if let Some(dir) = path.parent() {
                    self.load(side, dir.to_path_buf(), path.file_name().map(std::ffi::OsStr::to_os_string));
                }
            }
            Ok(Effect::Shell(command)) => {
                return Some(Request::Shell { command, cwd: self.shell_dir(self.active) });
            }
        }
        None
    }

    /// The registered plugins; Enter turns one on or off.
    fn plugin_list(&mut self, selected: usize) {
        let items: Vec<MenuItem> = self
            .plugins
            .all()
            .map(|(p, on)| MenuItem::new(format!("[{}] {}", if on { "x" } else { " " }, p.name), p.description.clone()))
            .collect();
        if items.is_empty() {
            self.message(
                t!("Pluginy", "Plugins"),
                vec![t!("Tato verze nemá žádné pluginy.", "This build has no plugins.").to_string()],
            );
            return;
        }
        let menu = Menu::new(t!("Pluginy", "Plugins"), items).with_selected(selected);
        self.layers.push(Layer::Menu(menu, MenuPurpose::PluginList));
    }

    pub(super) fn on_plugin_list(&mut self, index: usize) {
        let Some(id) = self.plugins.all().nth(index).map(|(p, _)| p.id.to_string()) else { return };
        let disabled = &mut self.config.plugins.disabled;
        if let Some(at) = disabled.iter().position(|d| *d == id) {
            disabled.remove(at);
        } else {
            disabled.push(id);
        }
        self.plugins.set_disabled(&self.config.plugins.disabled);
        self.views = self.plugin_views();
        self.fill_plugin_columns(0);
        self.fill_plugin_columns(1);
        self.persist();
        self.plugin_list(index);
    }

    /// Text for the F1 help: the plugins and their columns.
    pub(super) fn plugin_help(&self) -> Vec<String> {
        let mut lines = Vec::new();
        for (plugin, on) in self.plugins.all() {
            let state = if on { "" } else { t!(" (vypnutý)", " (off)") };
            lines.push(format!("{}{state} — {}", plugin.name, plugin.description));
            for column in &plugin.columns {
                lines.push(tf!(
                    "    sloupec {} (columns = \"N,S,{}\")",
                    "    column {} (columns = \"N,S,{}\")",
                    column.code(),
                    column.code()
                ));
            }
        }
        lines
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::{app_in, focus, press, settle};
    use crate::keys::{KeyCode, Mods};
    use nearmc_plugins::Hook;
    use std::collections::HashMap;
    use std::ffi::OsString;

    struct Upper;

    impl Command for Upper {
        fn label(&self) -> String {
            "Upper".into()
        }

        fn available(&self, ctx: &Context) -> bool {
            ctx.current.is_some()
        }

        fn run(&self, ctx: &Context, task: &mut dyn Task) -> Result<Effect, String> {
            let path = ctx.current.clone().ok_or("nothing")?;
            task.progress(&path, 1, 1);
            let text = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
            std::fs::write(&path, text.to_uppercase()).map_err(|e| e.to_string())?;
            Ok(Effect::Message { title: "Upper".into(), lines: vec!["done".into()] })
        }
    }

    struct Hello;

    impl Command for Hello {
        fn label(&self) -> String {
            "Hello".into()
        }

        fn run(&self, _: &Context, _: &mut dyn Task) -> Result<Effect, String> {
            Ok(Effect::Shell("echo hello".into()))
        }
    }

    struct Len;

    impl nearmc_plugins::Column for Len {
        fn code(&self) -> &'static str {
            "LEN"
        }

        fn header(&self) -> String {
            "Len".into()
        }

        fn width(&self) -> u16 {
            4
        }

        fn values(&self, _: &Path, entries: &[nearmc_core::Entry]) -> HashMap<OsString, String> {
            entries.iter().map(|e| (e.name.clone(), format!("<{}>", e.display.len()))).collect()
        }
    }

    struct NoCopy;

    impl Hook for NoCopy {
        fn on(&self, event: &Event<'_>) -> Result<(), String> {
            match event {
                Event::Before { operation: Operation::Copy, .. } => Err("copying is off".into()),
                _ => Ok(()),
            }
        }
    }

    fn test_plugin() -> Plugin {
        Plugin::new("test", "Test", "for tests").command(Upper).command(Hello).column(Len).hook(NoCopy)
    }

    #[test]
    fn f11_runs_a_command() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.txt"), "ahoj").unwrap();
        let mut app = app_in(dir.path());
        app.add_plugin(test_plugin());
        focus(&mut app, "a.txt");
        press(&mut app, KeyCode::F(11), Mods::NONE);
        let Some(Layer::Menu(menu, MenuPurpose::PluginCommands(commands))) = app.layers.last() else {
            panic!("no plugin menu")
        };
        let upper = commands.iter().position(|c| c.label() == "Upper").unwrap();
        let _ = menu;
        for _ in 0..upper {
            press(&mut app, KeyCode::Down, Mods::NONE);
        }
        press(&mut app, KeyCode::Enter, Mods::NONE);
        settle(&mut app);
        assert_eq!(std::fs::read_to_string(dir.path().join("a.txt")).unwrap(), "AHOJ");
        assert!(matches!(app.layers.last(), Some(Layer::Confirm(..))), "the message");
    }

    #[test]
    fn a_shell_command_goes_to_the_frontend() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = app_in(dir.path());
        app.add_plugin(test_plugin());
        app.run_plugin_command(Arc::new(Hello));
        settle(&mut app);
        assert!(matches!(app.take_request(), Some(Request::Shell { command, .. }) if command == "echo hello"));
        assert!(app.take_request().is_none());
    }

    #[test]
    fn a_plugin_column_in_a_view() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("abc.txt"), "").unwrap();
        let mut app = app_in(dir.path());
        app.config.views[2] = ViewSpec::parse("S pluginem", "N,LEN,S", "");
        app.add_plugin(test_plugin());
        assert_eq!(app.views[2].columns[1].width, 4, "the plugin's width");
        press(&mut app, KeyCode::Char('3'), Mods::CTRL);
        settle(&mut app);
        let text = crate::app::tests::screen(&mut app);
        assert!(text.contains("Len") && text.contains("<7>"), "{text}");
        // Turned off, the column goes away.
        app.config.plugins.disabled = vec!["test".into()];
        app.plugins.set_disabled(&app.config.plugins.disabled);
        app.views = app.plugin_views();
        assert_eq!(app.views[2].columns.len(), 2);
    }

    #[test]
    fn a_hook_stops_copying() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.txt"), "x").unwrap();
        std::fs::create_dir(dir.path().join("sub")).unwrap();
        let mut app = app_in(dir.path());
        app.add_plugin(test_plugin());
        let sources = [dir.path().join("a.txt")];
        assert!(!app.guard(Operation::Copy, &sources, Some(&dir.path().join("sub"))));
        assert!(matches!(app.layers.last(), Some(Layer::Confirm(..))));
        assert!(app.guard(Operation::Move, &sources, None));
        assert!(app.pending_hook.is_some());
    }
}
