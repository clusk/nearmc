//! nearmc's long-lived shell.
//!
//! One interactive shell runs in a pseudo-terminal for the whole session, so
//! variables, aliases, history and `cd` survive between commands. Its start-up
//! files add a prompt hook that reports the last status and the directory; the
//! frontend learns from it when a command has finished and where the shell is.
//! The frontend shows the shell's [`Event::Output`] however it can: the
//! terminal frontend passes it straight to the real terminal.

mod hooks;
mod scan;

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
pub use hooks::ShellKind;
use nearmc_core::tf;
use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};
use scan::{Piece, Scanner};

/// Called from the reader thread when there is news (to wake a frontend).
pub type Waker = Arc<dyn Fn() + Send + Sync>;

#[derive(Debug, PartialEq, Eq)]
pub enum Event {
    /// Bytes for the screen, escape sequences and all.
    Output(Vec<u8>),
    /// The shell shows its prompt: whatever ran before has ended.
    Prompt { status: i32, cwd: PathBuf },
    /// The shell process is gone (`exit`, killed…).
    Exited,
}

pub struct Session {
    kind: ShellKind,
    master: Box<dyn MasterPty + Send>,
    writer: Box<dyn Write + Send>,
    child: Box<dyn Child + Send + Sync>,
    events: Receiver<Event>,
    /// Where the shell is, as of its last prompt (at first: where it started).
    cwd: PathBuf,
    /// At the prompt, waiting for a command.
    idle: bool,
    /// Keys went to the prompt since it appeared: there may be a half-typed
    /// line that a command from nearmc must not be glued to.
    typed: bool,
    exited: bool,
    _hooks: tempfile::TempDir,
}

impl Session {
    /// Starts `program` (bash, zsh, PowerShell or cmd) in `cwd` on a terminal of `size`
    /// (columns, rows).
    ///
    /// # Errors
    /// For shells nearmc cannot hook, and when the shell cannot be started.
    pub fn spawn(program: &Path, cwd: &Path, size: (u16, u16), waker: Option<Waker>) -> Result<Self> {
        let Some(kind) = ShellKind::of(program) else {
            bail!(tf!(
                "{} neumí nearmc sledovat (podporované: bash, zsh, PowerShell, cmd)",
                "nearmc cannot follow {} (supported: bash, zsh, PowerShell, cmd)",
                program.display()
            ));
        };
        let hooks = tempfile::Builder::new().prefix("nearmc-shell-").tempdir().context("temporary directory")?;
        let hooks::Launch { args, env } = kind.install(hooks.path()).context("start-up files")?;
        let pair = native_pty_system().openpty(pty_size(size)).context("pseudo-terminal")?;
        let mut command = CommandBuilder::new(program);
        command.args(&args);
        command.cwd(cwd);
        // The shell keeps the path as given rather than resolving links
        // (macOS: /var is /private/var), so the panel stays where it was.
        command.env("PWD", cwd);
        for (key, value) in env {
            command.env(key, value);
        }
        let child = pair.slave.spawn_command(command).with_context(|| format!("{}", program.display()))?;
        drop(pair.slave);
        let reader = pair.master.try_clone_reader().context("pseudo-terminal")?;
        let writer = pair.master.take_writer().context("pseudo-terminal")?;
        let (tx, events) = mpsc::channel();
        thread::Builder::new()
            .name("nearmc-shell".into())
            .spawn(move || read_loop(reader, &tx, waker.as_deref()))
            .context("reader thread")?;
        Ok(Self {
            kind,
            master: pair.master,
            writer,
            child,
            events,
            cwd: cwd.to_path_buf(),
            idle: false,
            typed: false,
            exited: false,
            _hooks: hooks,
        })
    }

    #[must_use]
    pub const fn kind(&self) -> ShellKind {
        self.kind
    }

    /// At the prompt (as far as the shell has told us).
    #[must_use]
    pub const fn is_idle(&self) -> bool {
        self.idle && !self.exited
    }

    #[must_use]
    pub const fn has_exited(&self) -> bool {
        self.exited
    }

    /// The shell's directory as of its last prompt.
    #[must_use]
    pub fn cwd(&self) -> &Path {
        &self.cwd
    }

    /// Sends keys (bytes) to the shell or to whatever runs in it.
    ///
    /// # Errors
    /// When the pseudo-terminal is gone.
    pub fn write(&mut self, bytes: &[u8]) -> std::io::Result<()> {
        if bytes.contains(&b'\r') || bytes.contains(&b'\n') {
            // A line went in: the shell is (probably) busy until its next prompt.
            self.idle = false;
            self.typed = false;
        } else if !bytes.is_empty() {
            self.typed = true;
        }
        self.writer.write_all(bytes)?;
        self.writer.flush()
    }

    /// Runs `command` as if typed at the prompt. A half-typed line is
    /// cleared first ([`ShellKind::clear_line`]).
    ///
    /// # Errors
    /// When the pseudo-terminal is gone.
    pub fn run(&mut self, command: &str) -> std::io::Result<()> {
        let clear = if self.typed && self.is_idle() { self.kind.clear_line() } else { "" };
        self.write(format!("{clear}{command}\r").as_bytes())
    }

    /// Changes the shell's directory. The leading space keeps the command
    /// out of the shell's history.
    ///
    /// # Errors
    /// When the pseudo-terminal is gone.
    pub fn cd(&mut self, dir: &Path) -> std::io::Result<()> {
        self.run(&self.kind.cd_command(&dir.to_string_lossy()))
    }

    /// The terminal changed size: the shell and its programs should know.
    pub fn resize(&self, size: (u16, u16)) {
        let _ = self.master.resize(pty_size(size));
    }

    /// The next event, if one is waiting.
    pub fn try_event(&mut self) -> Option<Event> {
        match self.events.try_recv() {
            Ok(event) => Some(self.note(event)),
            Err(_) => self.ended(),
        }
    }

    /// The next event, waiting at most `timeout`.
    pub fn next_event(&mut self, timeout: Duration) -> Option<Event> {
        match self.events.recv_timeout(timeout) {
            Ok(event) => Some(self.note(event)),
            Err(RecvTimeoutError::Timeout) => self.ended(),
            Err(RecvTimeoutError::Disconnected) => (!self.exited).then(|| self.note(Event::Exited)),
        }
    }

    /// Waits for the prompt, handing all output to `output` meanwhile.
    /// Returns whether the shell got there within `timeout`.
    pub fn wait_idle(&mut self, timeout: Duration, mut output: impl FnMut(&[u8])) -> bool {
        let deadline = Instant::now() + timeout;
        while !self.is_idle() && !self.exited {
            let Some(left) = deadline.checked_duration_since(Instant::now()) else { return false };
            match self.next_event(left) {
                Some(Event::Output(bytes)) => output(&bytes),
                Some(_) => {}
                None => return self.is_idle(),
            }
        }
        self.is_idle()
    }

    /// `Exited` once the process is gone even if its output stays open:
    /// `ConPTY` keeps the pipe until the pseudo console is closed.
    fn ended(&mut self) -> Option<Event> {
        let gone = !self.exited && matches!(self.child.try_wait(), Ok(Some(_)));
        gone.then(|| self.note(Event::Exited))
    }

    fn note(&mut self, event: Event) -> Event {
        match &event {
            Event::Prompt { cwd, .. } => {
                self.idle = true;
                self.typed = false;
                self.cwd.clone_from(cwd);
            }
            Event::Exited => {
                self.exited = true;
                self.idle = false;
            }
            Event::Output(_) => {}
        }
        event
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        // The terminal is closing: hang up, as a terminal window would.
        let _ = self.child.kill();
    }
}

fn pty_size((cols, rows): (u16, u16)) -> PtySize {
    PtySize { rows: rows.max(1), cols: cols.max(1), pixel_width: 0, pixel_height: 0 }
}

fn read_loop(mut reader: Box<dyn Read + Send>, tx: &mpsc::Sender<Event>, waker: Option<&(dyn Fn() + Send + Sync)>) {
    let mut scanner = Scanner::default();
    let mut buf = vec![0u8; 16 * 1024];
    loop {
        let n = match reader.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => n,
        };
        for piece in scanner.feed(&buf[..n]) {
            let event = match piece {
                Piece::Output(bytes) => Event::Output(bytes),
                Piece::Marker(payload) => match parse_marker(&payload) {
                    Some((status, cwd)) => Event::Prompt { status, cwd },
                    None => continue,
                },
            };
            if tx.send(event).is_err() {
                return;
            }
        }
        if let Some(wake) = waker {
            wake();
        }
    }
    let _ = tx.send(Event::Exited);
    if let Some(wake) = waker {
        wake();
    }
}

/// `<status>;<cwd>`; the directory may contain anything but BEL.
fn parse_marker(payload: &[u8]) -> Option<(i32, PathBuf)> {
    let split = payload.iter().position(|&b| b == b';')?;
    let status = std::str::from_utf8(&payload[..split]).ok()?.trim().parse().ok()?;
    let cwd = &payload[split + 1..];
    if cwd.is_empty() {
        return None;
    }
    Some((status, path_from_bytes(cwd)))
}

#[cfg(unix)]
fn path_from_bytes(bytes: &[u8]) -> PathBuf {
    use std::os::unix::ffi::OsStringExt;
    PathBuf::from(std::ffi::OsString::from_vec(bytes.to_vec()))
}

#[cfg(not(unix))]
fn path_from_bytes(bytes: &[u8]) -> PathBuf {
    PathBuf::from(String::from_utf8_lossy(bytes).into_owned())
}

/// The user's shell: `$SHELL` on Unix; on Windows PowerShell 7 if it is
/// installed, else Windows PowerShell, else `%ComSpec%` (cmd).
#[must_use]
pub fn default_program() -> PathBuf {
    if !cfg!(windows) {
        return PathBuf::from(std::env::var_os("SHELL").unwrap_or_else(|| "/bin/sh".into()));
    }
    windows_shells().into_iter().next().unwrap_or_else(|| PathBuf::from("cmd.exe"))
}

/// The shell a setting names: empty for [`default_program`], a path, or a
/// program name looked up on `PATH` (`pwsh`, `zsh`).
#[must_use]
pub fn resolve(setting: &str) -> PathBuf {
    let setting = setting.trim();
    if setting.is_empty() {
        return default_program();
    }
    let path = PathBuf::from(setting);
    if path.components().count() > 1 || path.is_absolute() {
        return path;
    }
    let names = if cfg!(windows) && path.extension().is_none() {
        vec![format!("{setting}.exe"), setting.to_owned()]
    } else {
        vec![setting.to_owned()]
    };
    names
        .iter()
        .find_map(|name| on_path(name))
        // Windows' own shells also where `PATH` lacks them.
        .or_else(|| {
            let wanted = setting.to_ascii_lowercase();
            windows_shells().into_iter().find(|p| {
                p.file_stem()
                    .is_some_and(|stem| stem.to_string_lossy().eq_ignore_ascii_case(wanted.trim_end_matches(".exe")))
            })
        })
        .unwrap_or(path)
}

/// Shells nearmc can follow that are installed here, for a menu: from
/// `/etc/shells` on Unix; PowerShell 7, Windows PowerShell and cmd on Windows.
#[must_use]
pub fn installed() -> Vec<PathBuf> {
    let found = if cfg!(windows) {
        windows_shells()
    } else {
        std::fs::read_to_string("/etc/shells")
            .unwrap_or_default()
            .lines()
            .map(str::trim)
            .filter(|l| l.starts_with('/'))
            .map(PathBuf::from)
            .collect()
    };
    let mut seen = Vec::new();
    found
        .into_iter()
        .filter(|p| ShellKind::of(p).is_some() && p.is_file())
        // /bin/bash and /usr/bin/bash are one program where /bin links to /usr/bin.
        .filter(|p| {
            let real = p.canonicalize().unwrap_or_else(|_| p.clone());
            let new = !seen.contains(&real);
            seen.push(real);
            new
        })
        .collect()
}

/// PowerShell 7, Windows PowerShell, cmd: those that exist, in that order.
fn windows_shells() -> Vec<PathBuf> {
    let installed = |var: &str, rest: &[&str]| {
        let mut path = PathBuf::from(std::env::var_os(var)?);
        path.extend(rest);
        path.is_file().then_some(path)
    };
    [
        on_path("pwsh.exe").or_else(|| installed("ProgramFiles", &["PowerShell", "7", "pwsh.exe"])),
        installed("SystemRoot", &["System32", "WindowsPowerShell", "v1.0", "powershell.exe"]),
        std::env::var_os("ComSpec").map(PathBuf::from).filter(|p| p.is_file()),
    ]
    .into_iter()
    .flatten()
    .collect()
}

fn on_path(name: &str) -> Option<PathBuf> {
    std::env::var_os("PATH")
        .and_then(|paths| std::env::split_paths(&paths).map(|dir| dir.join(name)).find(|p| p.is_file()))
}

/// Single quotes for POSIX shells (and zsh).
#[must_use]
pub fn quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markers() {
        assert_eq!(parse_marker(b"0;/tmp"), Some((0, PathBuf::from("/tmp"))));
        assert_eq!(parse_marker(b"127;/a;b"), Some((127, PathBuf::from("/a;b"))));
        assert_eq!(parse_marker(b"x;/tmp"), None);
        assert_eq!(parse_marker(b"0;"), None);
        assert_eq!(quote("it's"), r"'it'\''s'");
    }

    /// Collects output until `done` says so (or 10 s pass).
    #[cfg(unix)]
    fn until(session: &mut Session, mut done: impl FnMut(&Event) -> bool) -> String {
        let mut text = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            if let Some(event) = session.next_event(Duration::from_millis(50)) {
                if let Event::Output(bytes) = &event {
                    text.extend_from_slice(bytes);
                }
                if done(&event) {
                    break;
                }
            }
        }
        String::from_utf8_lossy(&text).into_owned()
    }

    #[cfg(unix)]
    fn shell_test(program: &str) {
        let path = Path::new("/bin").join(program);
        if !path.exists() && !Path::new("/usr/bin").join(program).exists() {
            eprintln!("{program} není nainstalovaný, test přeskočen");
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        // A home of our own: the user's start-up files stay out of the test.
        let rc = if program == "bash" { ".bashrc" } else { ".zshrc" };
        std::fs::write(home.path().join(rc), "export NEARMC_TEST_RC=yes\nPS1='$ '\nPROMPT='$ '\n").unwrap();
        let program_path = if path.exists() { path } else { Path::new("/usr/bin").join(program) };
        let mut session = spawn_with_home(&program_path, dir.path(), home.path());
        assert!(session.wait_idle(Duration::from_secs(10), |_| {}), "{program}: no first prompt");
        assert_eq!(session.cwd(), dir.path());

        session.run("echo \"rc=$NEARMC_TEST_RC\"; false").unwrap();
        let mut status = None;
        let out = until(&mut session, |e| {
            if let Event::Prompt { status: s, .. } = e {
                status = Some(*s);
                true
            } else {
                false
            }
        });
        assert!(out.contains("rc=yes"), "{program}: {out:?}");
        assert_eq!(status, Some(1), "{program}: the status of `false`");

        // A half-typed line does not spoil a command from nearmc.
        session.write(b"echo zbyte").unwrap();
        session.run("echo \"cele\"").unwrap();
        let out = until(&mut session, |e| matches!(e, Event::Prompt { .. }));
        // Glued, the shell would run `echo zbyteecho "cele"`.
        assert!(out.contains("cele\r\n") && !out.contains("zbyteecho"), "{program}: {out:?}");

        let sub = dir.path().join("pod adresář 目录");
        std::fs::create_dir(&sub).unwrap();
        session.cd(&sub).unwrap();
        assert!(session.wait_idle(Duration::from_secs(10), |_| {}));
        assert_eq!(session.cwd(), sub, "{program}");

        session.run("exit").unwrap();
        until(&mut session, |e| *e == Event::Exited);
        assert!(session.has_exited(), "{program}");
    }

    #[cfg(unix)]
    fn spawn_with_home(program: &Path, cwd: &Path, home: &Path) -> Session {
        let kind = ShellKind::of(program).unwrap();
        let hooks = tempfile::tempdir().unwrap();
        let hooks::Launch { args, env } = kind.install(hooks.path()).unwrap();
        let pair = native_pty_system().openpty(pty_size((80, 24))).unwrap();
        let mut command = CommandBuilder::new(program);
        command.args(&args);
        command.cwd(cwd);
        command.env("PWD", cwd);
        command.env("HOME", home);
        command.env_remove("ZDOTDIR");
        for (key, value) in env {
            let value = if key == "NEARMC_ZDOTDIR" { home.to_string_lossy().into_owned() } else { value };
            command.env(key, value);
        }
        let child = pair.slave.spawn_command(command).unwrap();
        drop(pair.slave);
        let reader = pair.master.try_clone_reader().unwrap();
        let writer = pair.master.take_writer().unwrap();
        let (tx, events) = mpsc::channel();
        thread::spawn(move || read_loop(reader, &tx, None));
        Session {
            kind,
            master: pair.master,
            writer,
            child,
            events,
            cwd: cwd.to_path_buf(),
            idle: false,
            typed: false,
            exited: false,
            _hooks: hooks,
        }
    }

    #[test]
    #[cfg(unix)]
    fn bash_session() {
        shell_test("bash");
    }

    #[test]
    #[cfg(unix)]
    fn zsh_session() {
        shell_test("zsh");
    }

    /// PowerShell and cmd through `ConPTY`, which asks where the cursor is
    /// (`ESC [6n`) before it shows anything: a terminal answers that.
    #[cfg(windows)]
    fn windows_test(program: &Path) {
        let dir = tempfile::tempdir().unwrap();
        let mut session = Session::spawn(program, dir.path(), (80, 24), None).unwrap();
        let answer = |session: &mut Session, bytes: &[u8]| {
            if bytes.windows(4).any(|w| w == b"\x1b[6n") {
                session.write(b"\x1b[1;1R").unwrap();
            }
        };
        let wait = |session: &mut Session| {
            let deadline = Instant::now() + Duration::from_secs(30);
            let mut text = Vec::new();
            while Instant::now() < deadline {
                match session.next_event(Duration::from_millis(50)) {
                    Some(Event::Output(bytes)) => {
                        answer(session, &bytes);
                        text.extend_from_slice(&bytes);
                    }
                    // ConPTY sends the marker at once, the text it renders
                    // a moment later: collect that too.
                    Some(Event::Prompt { .. } | Event::Exited) => {
                        while let Some(event) = session.next_event(Duration::from_millis(300)) {
                            if let Event::Output(bytes) = event {
                                answer(session, &bytes);
                                text.extend_from_slice(&bytes);
                            }
                        }
                        return String::from_utf8_lossy(&text).into_owned();
                    }
                    None => {}
                }
            }
            panic!("{}: no prompt: {:?}", program.display(), String::from_utf8_lossy(&text));
        };
        wait(&mut session);
        let same = |a: &Path, b: &Path| a.canonicalize().unwrap() == b.canonicalize().unwrap();
        assert!(same(session.cwd(), dir.path()), "{:?}", session.cwd());
        session.run("echo nearmc-ok").unwrap();
        let out = wait(&mut session);
        assert!(out.contains("nearmc-ok"), "{out:?}");
        let sub = dir.path().join("pod adresář 目录");
        std::fs::create_dir(&sub).unwrap();
        session.cd(&sub).unwrap();
        wait(&mut session);
        assert!(same(session.cwd(), &sub), "{:?}", session.cwd());
        session.run("exit").unwrap();
        let deadline = Instant::now() + Duration::from_secs(20);
        while !session.has_exited() && Instant::now() < deadline {
            let _ = session.next_event(Duration::from_millis(50));
        }
        assert!(session.has_exited(), "{}", program.display());
    }

    #[test]
    #[cfg(windows)]
    fn powershell_session() {
        let root = std::env::var_os("SystemRoot").unwrap();
        windows_test(&Path::new(&root).join(r"System32\WindowsPowerShell\v1.0\powershell.exe"));
    }

    #[test]
    #[cfg(windows)]
    fn cmd_session() {
        windows_test(Path::new(&std::env::var_os("ComSpec").unwrap()));
    }

    #[test]
    fn shells_by_setting() {
        assert_eq!(resolve(""), default_program());
        assert_eq!(resolve("/opt/x/zsh"), PathBuf::from("/opt/x/zsh"));
        assert_eq!(resolve("no-such-shell-here"), PathBuf::from("no-such-shell-here"));
        for shell in installed() {
            assert!(shell.is_absolute() && ShellKind::of(&shell).is_some(), "{shell:?}");
        }
        #[cfg(unix)]
        if Path::new("/bin/bash").is_file() {
            assert!(resolve("bash").is_absolute());
        }
        #[cfg(windows)]
        assert!(ShellKind::of(&resolve("cmd")) == Some(ShellKind::Cmd) && resolve("cmd").is_absolute());
    }

    #[test]
    fn unknown_shells_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        assert!(Session::spawn(Path::new("/bin/sh"), dir.path(), (80, 24), None).is_err());
    }
}
