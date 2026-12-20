//! The long-lived shell behind the panels (Unix).
//!
//! The panels live on the terminal's alternate screen; the shell owns the
//! main screen. Its output goes to the real terminal byte for byte, and keys
//! go to it byte for byte, so the terminal itself does all the emulation:
//! colors, full-screen programs, scrollback. While the panels are shown, the
//! shell's output waits in a buffer.

use std::io::{self, Write};
use std::os::fd::AsFd;
use std::path::{Path, PathBuf};
use std::time::Duration;

use nearmc_core::{t, tf};
use nearmc_shell::{Event, Session, ShellKind, Waker};
use ratatui::crossterm::terminal::{self, LeaveAlternateScreen};
use ratatui::crossterm::{cursor, execute};
use rustix::event::{PollFd, PollFlags, Timespec, poll};

/// Output kept while the panels are shown.
const PENDING_MAX: usize = 4 * 1024 * 1024;
/// Ctrl+O at the prompt returns to the panels.
const CTRL_O: u8 = 0x0f;

pub struct Shell {
    program: PathBuf,
    session: Option<Session>,
    pending: Vec<u8>,
    waker: Option<Waker>,
    /// The shell cannot be used this way (unknown shell, failed to start).
    broken: bool,
}

/// How a visit to the shell's screen ended.
pub struct Visit {
    /// Where the shell is now, for the active panel to follow.
    pub cwd: Option<PathBuf>,
}

impl Shell {
    /// Starts `program` in `cwd` right away, so that the first command does
    /// not wait for its start-up files.
    pub fn new(program: PathBuf, cwd: &Path, waker: Option<Waker>) -> Self {
        let mut shell = Self { program, session: None, pending: Vec::new(), waker, broken: false };
        shell.ensure(cwd);
        shell
    }

    /// Another shell from the settings: the running one ends, the new one
    /// starts when it is needed.
    pub fn set_program(&mut self, program: PathBuf) {
        if program != self.program {
            self.program = program;
            self.session = None;
            self.pending.clear();
            self.broken = false;
        }
    }

    /// The persistent shell can run commands (else: one `$SHELL -c` each).
    pub fn usable(&mut self, cwd: &Path) -> bool {
        self.ensure(cwd);
        self.session.is_some()
    }

    fn ensure(&mut self, cwd: &Path) {
        if self.broken || self.session.as_ref().is_some_and(|s| !s.has_exited()) {
            return;
        }
        self.session = None;
        if ShellKind::of(&self.program).is_none() {
            self.broken = true;
            return;
        }
        // A directory the shell cannot enter must not cost the whole shell:
        // it starts elsewhere and `prepare` takes it to the panel later.
        let home = std::env::var_os("HOME").map(PathBuf::from);
        let size = terminal::size().unwrap_or((80, 24));
        let started = [Some(cwd), home.as_deref(), Some(Path::new("/"))]
            .into_iter()
            .flatten()
            .find_map(|dir| Session::spawn(&self.program, dir, size, self.waker.clone()).ok());
        match started {
            Some(session) => self.session = Some(session),
            None => self.broken = true,
        }
    }

    /// Collects output while the panels are shown.
    pub fn poll(&mut self) {
        let Some(session) = self.session.as_mut() else { return };
        while let Some(event) = session.try_event() {
            if let Event::Output(bytes) = event {
                self.pending.extend_from_slice(&bytes);
            }
        }
        if self.pending.len() > PENDING_MAX {
            let cut = self.pending.len() - PENDING_MAX;
            self.pending.drain(..cut);
        }
        if session.has_exited() {
            self.session = None;
        }
    }

    /// Gets the shell to its prompt in `cwd` while the panels stay on the
    /// screen (what it prints meanwhile waits for the next visit). A command
    /// must never run anywhere else than where the panel is: the error says
    /// why it cannot.
    pub fn prepare(&mut self, cwd: &Path) -> Result<(), String> {
        self.ensure(cwd);
        let Some(session) = self.session.as_mut() else {
            return Err(t!("Shell se nepodařilo spustit.", "The shell did not start.").into());
        };
        let pending = &mut self.pending;
        let mut keep = |bytes: &[u8]| pending.extend_from_slice(bytes);
        // A shell still reading its start-up files gets a moment.
        if !session.wait_idle(Duration::from_secs(5), &mut keep) {
            return Err(t!(
                "Shell zatím nečeká na příkaz.\nCtrl+O ukáže proč.",
                "The shell is not ready for a command yet.\nCtrl+O shows why."
            )
            .into());
        }
        if !same_dir(session.cwd(), cwd) {
            session.cd(cwd).map_err(|e| e.to_string())?;
            session.wait_idle(Duration::from_secs(5), &mut keep);
            if !same_dir(session.cwd(), cwd) {
                return Err(tf!(
                    "Shell nemůže do adresáře\n{}\nCtrl+O ukáže proč.",
                    "The shell cannot enter\n{}\nCtrl+O shows why.",
                    cwd.display()
                ));
            }
        }
        Ok(())
    }

    /// Shows the shell's screen. With a `command` (after [`Self::prepare`]),
    /// runs it and comes back when it ends; without, the user works in the
    /// shell until Ctrl+O at the prompt.
    pub fn visit(&mut self, command: Option<&str>) -> io::Result<Visit> {
        let Some(session) = self.session.as_mut() else { return Ok(Visit { cwd: None }) };
        let mut out = io::stdout();
        execute!(out, LeaveAlternateScreen, cursor::Show)?;
        out.write_all(&self.pending)?;
        self.pending.clear();
        out.flush()?;
        let mut size = terminal::size().unwrap_or((80, 24));
        session.resize(size);
        if let Some(command) = command {
            session.run(command)?;
        }

        let stdin = io::stdin();
        let mut buf = [0u8; 4096];
        loop {
            let mut wrote = false;
            let mut done = false;
            while let Some(event) = session.try_event() {
                match event {
                    Event::Output(bytes) => {
                        out.write_all(&bytes)?;
                        wrote = true;
                    }
                    // A command from the panels has ended: back to them.
                    Event::Prompt { .. } => done |= command.is_some(),
                    Event::Exited => done = true,
                }
            }
            if wrote {
                out.flush()?;
            }
            if done {
                break;
            }
            if readable(&stdin, Duration::from_millis(10)) {
                let n = rustix::io::read(stdin.as_fd(), &mut buf)?;
                let keys = &buf[..n];
                if session.is_idle()
                    && let Some(at) = keys.iter().position(|&b| b == CTRL_O)
                {
                    session.write(&keys[..at])?;
                    break;
                }
                session.write(keys)?;
            }
            let now = terminal::size().unwrap_or(size);
            if now != size {
                size = now;
                session.resize(size);
            }
        }
        let cwd = session.is_idle().then(|| session.cwd().to_path_buf());
        if session.has_exited() {
            self.session = None;
        }
        Ok(Visit { cwd })
    }
}

fn readable(stdin: &io::Stdin, timeout: Duration) -> bool {
    let timeout =
        Timespec { tv_sec: i64::try_from(timeout.as_secs()).unwrap_or(0), tv_nsec: i64::from(timeout.subsec_nanos()) };
    let mut fds = [PollFd::new(stdin, PollFlags::IN)];
    poll(&mut fds, Some(&timeout)).is_ok_and(|n| n > 0)
}

fn same_dir(a: &Path, b: &Path) -> bool {
    a == b || matches!((a.canonicalize(), b.canonicalize()), (Ok(x), Ok(y)) if x == y)
}
