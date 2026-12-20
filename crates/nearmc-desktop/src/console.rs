//! The user screen of the window (FAR's Ctrl+O): one long-lived shell
//! (`nearmc-shell`) whose output always runs into the [`Terminal`], also
//! while the panels are shown. Commands from the panels wait in a queue
//! until the shell is at its prompt.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};

use nearmc_app::{Buffer, Key, Waker};
use nearmc_core::{t, tf};
use nearmc_shell::{Event, Session, ShellKind};

use crate::terminal::Terminal;

enum Step {
    Cd(PathBuf),
    Run(String),
}

/// What happened since the last [`Console::pump`].
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Pumped {
    /// New output or another change on the screen.
    pub changed: bool,
    /// A command from the panels has ended; the shell is in this folder.
    pub finished: Option<PathBuf>,
    /// The shell is gone.
    pub exited: bool,
}

pub struct Console {
    program: PathBuf,
    session: Option<Session>,
    terminal: Terminal,
    queue: VecDeque<Step>,
    /// A command from the panels runs; its prompt brings the panels back.
    running: bool,
    waker: Option<Waker>,
    /// Why the shell cannot be used, once it is known.
    broken: Option<String>,
}

impl Console {
    #[must_use]
    pub fn new(program: PathBuf, size: (u16, u16), waker: Option<Waker>) -> Self {
        Self {
            program,
            session: None,
            terminal: Terminal::new(size.0, size.1),
            queue: VecDeque::new(),
            running: false,
            waker,
            broken: None,
        }
    }

    /// Another shell from the settings: the running one ends, the new one
    /// starts when it is needed (at once if `cwd` is given).
    pub fn set_program(&mut self, program: PathBuf, cwd: Option<&Path>) {
        if program == self.program {
            return;
        }
        self.program = program;
        self.session = None;
        self.queue.clear();
        self.running = false;
        self.broken = None;
        // The old shell's screen stays as it was; the new one starts below.
        self.terminal.advance(b"\r\n");
        if let Some(cwd) = cwd {
            self.start(cwd);
        }
    }

    /// Starts the shell in `cwd` unless it runs already. A folder the shell
    /// cannot enter does not cost the shell: it starts in the home folder.
    pub fn start(&mut self, cwd: &Path) {
        if self.session.as_ref().is_some_and(|s| !s.has_exited()) || self.broken.is_some() {
            return;
        }
        self.session = None;
        if ShellKind::of(&self.program).is_none() {
            self.broken = Some(tf!(
                "{} neumí nearmc v okně sledovat (podporované: bash, zsh, PowerShell, cmd).",
                "nearmc cannot follow {} in the window (supported: bash, zsh, PowerShell, cmd).",
                self.program.display()
            ));
            return;
        }
        let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from);
        let size = self.terminal.size();
        let mut error = None;
        for dir in [Some(cwd), home.as_deref()].into_iter().flatten() {
            match Session::spawn(&self.program, dir, size, self.waker.clone()) {
                Ok(session) => {
                    self.session = Some(session);
                    return;
                }
                Err(e) => error = Some(format!("{e:#}")),
            }
        }
        self.broken = error.or_else(|| Some(t!("Shell se nepodařilo spustit.", "The shell did not start.").into()));
    }

    /// Why the shell cannot run commands, if it cannot.
    #[must_use]
    pub fn broken(&self) -> Option<&str> {
        self.broken.as_deref()
    }

    /// Runs `command` in `cwd` as soon as the shell is at its prompt.
    pub fn run(&mut self, command: &str, cwd: &Path) {
        self.start(cwd);
        self.queue.push_back(Step::Cd(cwd.to_path_buf()));
        self.queue.push_back(Step::Run(command.to_owned()));
        self.terminal.scroll_to_bottom();
    }

    /// The user screen is shown: the shell should be in `cwd`.
    pub fn show(&mut self, cwd: &Path) {
        self.start(cwd);
        if !self.running {
            self.queue.push_back(Step::Cd(cwd.to_path_buf()));
        }
        self.terminal.scroll_to_bottom();
    }

    /// At the prompt with nothing waiting: Ctrl+O may go back to the panels.
    #[must_use]
    pub fn at_prompt(&self) -> bool {
        self.session.as_ref().is_none_or(Session::is_idle) && self.queue.is_empty() && !self.running
    }

    /// Where the shell is (as of its last prompt).
    #[must_use]
    pub fn cwd(&self) -> Option<&Path> {
        self.session.as_ref().filter(|s| s.is_idle()).map(Session::cwd)
    }

    /// The shell's kind, for quoting.
    #[must_use]
    pub fn kind(&self) -> Option<ShellKind> {
        ShellKind::of(&self.program)
    }

    /// Takes in the shell's output and moves the queue on.
    pub fn pump(&mut self) -> Pumped {
        let mut pumped = Pumped::default();
        let Some(session) = self.session.as_mut() else { return pumped };
        while let Some(event) = session.try_event() {
            match event {
                Event::Output(bytes) => {
                    self.terminal.advance(&bytes);
                    pumped.changed = true;
                }
                Event::Prompt { cwd, .. } => {
                    if self.running && self.queue.is_empty() {
                        self.running = false;
                        pumped.finished = Some(cwd);
                    }
                }
                Event::Exited => {
                    pumped.exited = true;
                    pumped.changed = true;
                }
            }
        }
        for reply in self.terminal.replies() {
            let _ = session.write(&reply);
        }
        if pumped.exited {
            self.session = None;
            self.queue.clear();
            self.running = false;
            return pumped;
        }
        while session.is_idle()
            && let Some(step) = self.queue.pop_front()
        {
            match step {
                Step::Cd(dir) => {
                    if !same_dir(session.cwd(), &dir) {
                        let _ = session.cd(&dir);
                    }
                }
                Step::Run(command) => {
                    let _ = session.run(&command);
                    self.running = true;
                }
            }
        }
        pumped
    }

    /// A key for the shell or the program in it.
    pub fn key(&mut self, key: Key) {
        let Some(session) = self.session.as_mut() else { return };
        if let Some(bytes) = self.terminal.encode(key) {
            self.terminal.scroll_to_bottom();
            let _ = session.write(&bytes);
        }
    }

    /// Bytes for the shell (pasted text, mouse events).
    pub fn send(&mut self, bytes: &[u8]) {
        if let Some(session) = self.session.as_mut() {
            let _ = session.write(bytes);
        }
    }

    #[must_use]
    pub const fn terminal(&self) -> &Terminal {
        &self.terminal
    }

    pub const fn terminal_mut(&mut self) -> &mut Terminal {
        &mut self.terminal
    }

    pub fn scroll(&mut self, lines: i32) {
        self.terminal.scroll(lines);
    }

    /// The window changed: a new grid for the terminal and the shell.
    pub fn resize(&mut self, cols: u16, rows: u16, cell_px: (u16, u16)) {
        self.terminal.set_cell_pixels(cell_px.0, cell_px.1);
        if self.terminal.size() != (cols, rows) {
            self.terminal.resize(cols, rows);
            if let Some(session) = &self.session {
                session.resize((cols, rows));
            }
        }
    }

    /// Draws the user screen; returns the cursor.
    pub fn render(&self, buf: &mut Buffer) -> Option<(u16, u16)> {
        self.terminal.render(buf)
    }

    #[must_use]
    pub fn screen_text(&self) -> String {
        self.terminal.screen_text()
    }
}

fn same_dir(a: &Path, b: &Path) -> bool {
    a == b || matches!((a.canonicalize(), b.canonicalize()), (Ok(x), Ok(y)) if x == y)
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;

    /// Pumps until `done` or 15 s.
    fn pump_until(console: &mut Console, mut done: impl FnMut(&Console, &Pumped) -> bool) -> Pumped {
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            let pumped = console.pump();
            if done(console, &pumped) {
                return pumped;
            }
            assert!(Instant::now() < deadline, "{}", console.screen_text());
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn runs_commands_in_the_panel_folder() {
        let program = nearmc_shell::default_program();
        if ShellKind::of(&program).is_none() {
            eprintln!("{} cannot be followed, skipped", program.display());
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let sub = dir.path().join("pod adresář 目录");
        std::fs::create_dir(&sub).unwrap();
        let mut console = Console::new(program, (80, 24), None);
        console.start(dir.path());
        console.run("echo nearmc-hotovo", &sub);
        let pumped = pump_until(&mut console, |_, p| p.finished.is_some());
        let finished = pumped.finished.unwrap();
        assert!(same_dir(&finished, &sub), "{finished:?}");
        // The output may follow the prompt (ConPTY): it lands all the same.
        pump_until(&mut console, |c, _| c.screen_text().contains("nearmc-hotovo"));
        assert!(console.at_prompt());

        console.key(Key::plain(nearmc_app::KeyCode::Char('x')));
        console.run("exit", &sub);
        pump_until(&mut console, |_, p| p.exited);
        assert!(console.at_prompt() && console.cwd().is_none());
    }

    #[test]
    fn unknown_shells_are_reported() {
        let mut console = Console::new(PathBuf::from("/usr/bin/fish"), (80, 24), None);
        console.start(Path::new("/"));
        assert!(console.broken().is_some_and(|b| b.contains("fish")));
        // Another shell from the settings starts over.
        console.set_program(nearmc_shell::default_program(), None);
        assert_eq!(console.broken(), None);
    }
}
