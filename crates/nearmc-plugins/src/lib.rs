//! The interface of nearmc's plugins.
//!
//! A plugin is a Rust crate compiled into nearmc: it is turned on by a cargo
//! feature of `nearmc-app` and registered at startup, so it runs at full
//! speed, with no API boundary and no `unsafe`. It gives the application
//! any of
//!
//! - [`Command`]s, offered in the `F11` menu and run on a worker thread with
//!   a progress window;
//! - [`Column`]s for the panels' view modes (`columns = "N,S,GIT"`), filled
//!   on a worker thread whenever a directory is read;
//! - [`Hook`]s told about directory changes and file operations, which may
//!   stop an operation before it starts.
//!
//! Plugins in other languages (WASM) may come later with the same traits.

use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub use nearmc_core::{Entry, PluginCode};

/// The panels as they were when a command was chosen.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Context {
    /// The active panel's directory.
    pub dir: PathBuf,
    /// The item under the cursor (not `..`).
    pub current: Option<PathBuf>,
    /// The selected items, in panel order.
    pub selected: Vec<PathBuf>,
    /// The other panel's directory.
    pub other_dir: PathBuf,
}

impl Context {
    /// What a command works on: the selection, else the item under the
    /// cursor.
    #[must_use]
    pub fn targets(&self) -> Vec<PathBuf> {
        if self.selected.is_empty() { self.current.iter().cloned().collect() } else { self.selected.clone() }
    }
}

/// What the application does when a command has finished.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Effect {
    Nothing,
    /// A message; long ones are shown in a scrollable window.
    Message {
        title: String,
        lines: Vec<String>,
    },
    /// Read both panels again (the command changed files).
    Refresh,
    /// Open in the viewer or the editor.
    View(PathBuf),
    Edit(PathBuf),
    /// Go to a directory, or to the directory of a file with the cursor on it.
    GoTo(PathBuf),
    /// Run a command line in the shell, in the active panel's directory.
    Shell(String),
}

/// A running command's link to its progress window.
pub trait Task {
    /// What is being worked on and how far the whole is (in any unit, often
    /// bytes).
    fn progress(&mut self, current: &Path, done: u64, total: u64);
    /// Waits while the user has paused the command; false once it is
    /// cancelled (the command should stop then).
    fn proceed(&mut self) -> bool;
}

/// A command in the `F11` menu.
pub trait Command: Send + Sync {
    /// The menu item, in the interface language ([`nearmc_core::t`]).
    fn label(&self) -> String;
    /// A short note beside it.
    fn hint(&self) -> String {
        String::new()
    }
    /// Whether it makes sense for these panels (else it is not offered).
    fn available(&self, ctx: &Context) -> bool {
        let _ = ctx;
        true
    }
    /// Does the work, on a worker thread.
    ///
    /// # Errors
    /// A message for the user.
    fn run(&self, ctx: &Context, task: &mut dyn Task) -> Result<Effect, String>;
}

/// A panel column.
pub trait Column: Send + Sync {
    /// The code in view modes: 1–8 letters and digits, starting with a
    /// letter, not one of the built-in codes (`N`, `S`, `D`…).
    fn code(&self) -> &'static str;
    /// The header in the interface language.
    fn header(&self) -> String;
    /// Cells, unless the view mode sets a width.
    fn width(&self) -> u16;
    /// Numbers are aligned right.
    fn right_aligned(&self) -> bool {
        false
    }
    /// The values for the entries of `dir`, by entry name; entries left out
    /// show nothing. Runs on a worker thread after each reading of `dir`.
    fn values(&self, dir: &Path, entries: &[Entry]) -> HashMap<OsString, String>;
}

/// A file operation hooks hear about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operation {
    Copy,
    Move,
    Delete,
    Link,
    Mkdir,
    Pack,
    Extract,
}

/// What hooks are told.
#[derive(Clone, Copy, Debug)]
pub enum Event<'a> {
    /// A panel (0 left, 1 right) shows another directory.
    DirChanged { side: usize, dir: &'a Path },
    /// An operation is about to start.
    Before { operation: Operation, sources: &'a [PathBuf], target: Option<&'a Path> },
    /// An operation ended; `ok` without errors or cancelling.
    After { operation: Operation, sources: &'a [PathBuf], target: Option<&'a Path>, ok: bool },
}

/// Listens to the application.
pub trait Hook: Send + Sync {
    /// Called on the interface thread, so it must be quick.
    ///
    /// # Errors
    /// For [`Event::Before`], a reason stops the operation and is shown;
    /// for other events it is shown too.
    fn on(&self, event: &Event<'_>) -> Result<(), String>;
}

/// `arg` as one word for the shell commands run ([`Effect::Shell`]): as it
/// is when it is safe, else in quotes (single on Unix, double on Windows,
/// where PowerShell and cmd read the line).
#[must_use]
pub fn shell_quote(arg: &str) -> String {
    let safe = !arg.is_empty() && arg.chars().all(|c| c.is_alphanumeric() || "._-/+,:@%".contains(c));
    if safe {
        arg.to_string()
    } else if cfg!(windows) {
        format!("\"{}\"", arg.replace('"', ""))
    } else {
        format!("'{}'", arg.replace('\'', "'\\''"))
    }
}

/// A plugin: what it is and what it gives.
#[derive(Clone)]
pub struct Plugin {
    /// A stable name for the configuration (`git`).
    pub id: &'static str,
    pub name: String,
    pub description: String,
    pub commands: Vec<Arc<dyn Command>>,
    pub columns: Vec<Arc<dyn Column>>,
    pub hooks: Vec<Arc<dyn Hook>>,
}

impl Plugin {
    #[must_use]
    pub fn new(id: &'static str, name: impl Into<String>, description: impl Into<String>) -> Self {
        Self {
            id,
            name: name.into(),
            description: description.into(),
            commands: Vec::new(),
            columns: Vec::new(),
            hooks: Vec::new(),
        }
    }

    #[must_use]
    pub fn command(mut self, command: impl Command + 'static) -> Self {
        self.commands.push(Arc::new(command));
        self
    }

    #[must_use]
    pub fn column(mut self, column: impl Column + 'static) -> Self {
        self.columns.push(Arc::new(column));
        self
    }

    #[must_use]
    pub fn hook(mut self, hook: impl Hook + 'static) -> Self {
        self.hooks.push(Arc::new(hook));
        self
    }
}

/// The plugins in use: the registered ones without the turned-off ones.
#[derive(Clone, Default)]
pub struct Registry {
    plugins: Vec<Plugin>,
    disabled: Vec<String>,
}

impl Registry {
    #[must_use]
    pub fn new(plugins: Vec<Plugin>) -> Self {
        Self { plugins, disabled: Vec::new() }
    }

    /// Plugins (by id) that stay registered but do nothing.
    pub fn set_disabled(&mut self, ids: &[String]) {
        self.disabled = ids.to_vec();
    }

    /// Every registered plugin and whether it is on.
    pub fn all(&self) -> impl Iterator<Item = (&Plugin, bool)> {
        self.plugins.iter().map(|p| (p, !self.disabled.iter().any(|d| d == p.id)))
    }

    fn enabled(&self) -> impl Iterator<Item = &Plugin> {
        self.all().filter(|(_, on)| *on).map(|(p, _)| p)
    }

    /// The commands of the plugins that are on, with their plugin.
    pub fn commands(&self) -> impl Iterator<Item = (&Plugin, &Arc<dyn Command>)> {
        self.enabled().flat_map(|p| p.commands.iter().map(move |c| (p, c)))
    }

    /// The column with `code`, of a plugin that is on.
    #[must_use]
    pub fn column(&self, code: PluginCode) -> Option<&Arc<dyn Column>> {
        self.enabled().flat_map(|p| p.columns.iter()).find(|c| PluginCode::new(c.code()) == Some(code))
    }

    /// Tells every hook; the reasons of those that object.
    #[must_use]
    pub fn fire(&self, event: &Event<'_>) -> Vec<String> {
        self.enabled().flat_map(|p| p.hooks.iter()).filter_map(|h| h.on(event).err()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Hello;

    impl Command for Hello {
        fn label(&self) -> String {
            "Hello".into()
        }

        fn run(&self, ctx: &Context, _task: &mut dyn Task) -> Result<Effect, String> {
            Ok(Effect::Message { title: "Hello".into(), lines: vec![ctx.dir.display().to_string()] })
        }
    }

    struct Length;

    impl Column for Length {
        fn code(&self) -> &'static str {
            "len"
        }

        fn header(&self) -> String {
            "Len".into()
        }

        fn width(&self) -> u16 {
            3
        }

        fn values(&self, _dir: &Path, entries: &[Entry]) -> HashMap<OsString, String> {
            entries.iter().map(|e| (e.name.clone(), e.display.chars().count().to_string())).collect()
        }
    }

    struct NoDeleting;

    impl Hook for NoDeleting {
        fn on(&self, event: &Event<'_>) -> Result<(), String> {
            match event {
                Event::Before { operation: Operation::Delete, .. } => Err("no".into()),
                _ => Ok(()),
            }
        }
    }

    fn registry() -> Registry {
        Registry::new(vec![Plugin::new("test", "Test", "").command(Hello).column(Length).hook(NoDeleting)])
    }

    #[test]
    fn finds_what_plugins_give() {
        let registry = registry();
        assert_eq!(registry.commands().count(), 1);
        let code = PluginCode::new("LEN").unwrap();
        assert_eq!(registry.column(code).map(|c| c.header()), Some("Len".into()));
        let sources = [PathBuf::from("/x")];
        let before = |operation| Event::Before { operation, sources: &sources, target: None };
        assert_eq!(registry.fire(&before(Operation::Delete)), ["no"]);
        assert_eq!(registry.fire(&before(Operation::Copy)).len(), 0);
    }

    #[test]
    fn a_disabled_plugin_does_nothing() {
        let mut registry = registry();
        registry.set_disabled(&["test".into()]);
        assert_eq!(registry.commands().count(), 0);
        assert!(registry.column(PluginCode::new("len").unwrap()).is_none());
        assert_eq!(registry.all().map(|(p, on)| (p.id, on)).collect::<Vec<_>>(), [("test", false)]);
    }

    #[test]
    fn quoting_for_the_shell() {
        assert_eq!(shell_quote("src/main.rs"), "src/main.rs");
        if cfg!(windows) {
            assert_eq!(shell_quote("a b"), "\"a b\"");
        } else {
            assert_eq!(shell_quote("it's here"), "'it'\\''s here'");
        }
    }

    #[test]
    fn targets_are_the_selection_or_the_current_item() {
        let mut ctx = Context { current: Some("/a".into()), ..Context::default() };
        assert_eq!(ctx.targets(), [PathBuf::from("/a")]);
        ctx.selected = vec!["/b".into(), "/c".into()];
        assert_eq!(ctx.targets().len(), 2);
    }
}
