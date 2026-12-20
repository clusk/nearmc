//! nearmc in the terminal: translates crossterm events for the app, draws
//! its buffer with ratatui and hands the terminal to shells, pagers and
//! editors when asked.

#[cfg(unix)]
mod shell;

use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use nearmc_app::{App, Config, Key, KeyCode, Mods, Mouse, MouseKind, Options, Request, State};
use nearmc_core::{t, tf};
use ratatui::DefaultTerminal;
use ratatui::crossterm::event::{
    self, DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture, Event,
    KeyCode as CtKey, KeyEvent, KeyEventKind, KeyEventState, KeyModifiers, KeyboardEnhancementFlags, MouseButton,
    MouseEventKind, PopKeyboardEnhancementFlags, PushKeyboardEnhancementFlags,
};
use ratatui::crossterm::terminal::supports_keyboard_enhancement;
use ratatui::crossterm::{cursor, execute};
use ratatui::layout::Position;

fn main() -> Result<()> {
    let config_path = Config::default_path();
    let language = config_path.as_deref().map_or_default(|p| Config::load(p).language);
    nearmc_core::i18n::set_language(language.resolve());
    let mut dirs = Vec::new();
    for arg in std::env::args_os().skip(1) {
        match arg.to_str() {
            Some("--keys") => return key_test(),
            Some("-h" | "--help") => {
                println!(
                    "{}",
                    t!(
                        "nearmc [levý adresář] [pravý adresář]\n  --keys   ukáže, jaké klávesy terminál posílá",
                        "nearmc [left directory] [right directory]\n  --keys   shows which keys the terminal sends"
                    )
                );
                return Ok(());
            }
            Some("-V" | "--version") => {
                println!("nearmc {}", env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            _ => dirs.push(PathBuf::from(arg)),
        }
    }
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/"));
    let absolute = |p: PathBuf| if p.is_absolute() { p } else { cwd.join(p) };
    let mut dirs = dirs.into_iter().map(absolute);
    // The left panel starts where the shell is; the right one where it was
    // last time, unless given.
    let state = config_path.as_deref().map_or_default(|p| State::load(&State::path_beside(p)));
    let left = dirs.next().unwrap_or_else(|| cwd.clone());
    let right = dirs.next().or_else(|| State::restorable(state.right.as_ref())).unwrap_or_else(|| left.clone());

    let mut terminal = ratatui::init();
    let enhanced = setup_terminal();
    let result = run(&mut terminal, left, right, config_path, enhanced);
    teardown_terminal(enhanced);
    ratatui::restore();
    result
}

/// Mouse, paste and — where the terminal supports it — the kitty keyboard
/// protocol (Ctrl+Enter, Ctrl+digits and friends arrive intact).
fn setup_terminal() -> bool {
    let mut out = io::stdout();
    let _ = execute!(out, EnableMouseCapture, EnableBracketedPaste);
    let enhanced = supports_keyboard_enhancement().unwrap_or(false);
    if enhanced {
        let flags =
            KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES | KeyboardEnhancementFlags::REPORT_ALTERNATE_KEYS;
        let _ = execute!(out, PushKeyboardEnhancementFlags(flags));
    }
    enhanced
}

fn teardown_terminal(enhanced: bool) {
    let mut out = io::stdout();
    if enhanced {
        let _ = execute!(out, PopKeyboardEnhancementFlags);
    }
    let _ = execute!(out, DisableMouseCapture, DisableBracketedPaste, cursor::Show);
}

/// The longest the loop waits for input before polling the app again.
const LOOP_WAIT: Duration = Duration::from_millis(30);

fn run(
    terminal: &mut DefaultTerminal,
    left: PathBuf,
    right: PathBuf,
    config_path: Option<PathBuf>,
    enhanced: bool,
) -> Result<()> {
    // Background threads flag news; the loop polls often enough to notice.
    let woken = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&woken);
    let waker: Arc<dyn Fn() + Send + Sync> = Arc::new(move || flag.store(true, Ordering::Relaxed));
    let shell_waker = Arc::clone(&waker);
    let mut app = App::new(Options { left, right, config_path, waker: Some(waker) });
    // The shell starts at once, so the first command need not wait for it.
    #[cfg(unix)]
    let mut shell = shell::Shell::new(app.shell(), &app.panel(0).path.clone(), Some(shell_waker));
    #[cfg(not(unix))]
    drop(shell_waker);
    #[cfg(not(unix))]
    let mut shell = ();
    let mut shell_setting = app.shell_setting().to_owned();
    let mut dirty = true;
    loop {
        // F9 → Shell: the next command runs in the new one.
        if app.shell_setting() != shell_setting {
            app.shell_setting().clone_into(&mut shell_setting);
            #[cfg(unix)]
            shell.set_program(app.shell());
        }
        #[cfg(unix)]
        shell.poll();
        if woken.swap(false, Ordering::Relaxed) | app.poll() {
            app.poll();
            dirty = true;
        }
        if let Some(request) = app.take_request() {
            if !fulfil(request, terminal, enhanced, &mut app, &mut shell)? {
                break;
            }
            dirty = true;
        }
        if dirty {
            draw(terminal, &mut app)?;
            dirty = false;
        }
        // Sooner when the app has work due (a search runs in slices).
        let wait =
            app.next_refresh().map_or(LOOP_WAIT, |at| at.saturating_duration_since(Instant::now()).min(LOOP_WAIT));
        if !event::poll(wait)? {
            continue;
        }
        let request = match event::read()? {
            Event::Key(key) if key.kind != KeyEventKind::Release => {
                let Some(key) = translate_key(key, enhanced) else { continue };
                let outcome = app.handle_key(key);
                dirty |= outcome.redraw;
                outcome.request
            }
            Event::Mouse(mouse) => {
                let kind = match mouse.kind {
                    MouseEventKind::Down(MouseButton::Left) => MouseKind::Left,
                    MouseEventKind::Down(MouseButton::Right) => MouseKind::Right,
                    MouseEventKind::ScrollUp => MouseKind::ScrollUp,
                    MouseEventKind::ScrollDown => MouseKind::ScrollDown,
                    _ => continue,
                };
                let outcome = app.handle_mouse(Mouse { kind, x: mouse.column, y: mouse.row });
                dirty |= outcome.redraw;
                outcome.request
            }
            Event::Paste(text) => {
                app.paste(&text);
                dirty = true;
                None
            }
            Event::Resize(..) => {
                dirty = true;
                None
            }
            _ => None,
        };
        let Some(request) = request else { continue };
        if !fulfil(request, terminal, enhanced, &mut app, &mut shell)? {
            break;
        }
        dirty = true;
    }
    let _ = app.save_config();
    Ok(())
}

/// The long-lived shell: only on Unix so far.
#[cfg(unix)]
type Shell = shell::Shell;
#[cfg(not(unix))]
type Shell = ();

/// Does what the app asked for; `false` means quit.
fn fulfil(
    request: Request,
    terminal: &mut DefaultTerminal,
    enhanced: bool,
    app: &mut App,
    shell: &mut Shell,
) -> Result<bool> {
    #[cfg(not(unix))]
    let () = *shell;
    match request {
        Request::Quit => return Ok(false),
        Request::Shell { command, cwd } => {
            #[cfg(unix)]
            if shell.usable(&cwd) {
                if let Err(error) = shell.prepare(&cwd) {
                    app.notify(
                        t!("Příkaz se nespustil", "The command did not run"),
                        error.lines().map(String::from).collect(),
                    );
                    return Ok(true);
                }
                let visit = handed_over(terminal, enhanced, || shell.visit(Some(&command)))?;
                app.after_shell(visit.cwd.as_deref());
                return Ok(true);
            }
            suspended(terminal, enhanced, || {
                println!("{command}");
                run_once(&command, &cwd);
            })?;
            app.after_external();
        }
        Request::UserScreen { cwd } => {
            #[cfg(unix)]
            if shell.usable(&cwd) {
                // Where it cannot follow the panel, it shows why.
                let _ = shell.prepare(&cwd);
                let visit = handed_over(terminal, enhanced, || shell.visit(None))?;
                app.after_shell(visit.cwd.as_deref());
                return Ok(true);
            }
            let _ = cwd;
            suspended(terminal, enhanced, || {
                // Wait for any key on the terminal's own screen.
                let _ = ratatui::crossterm::terminal::enable_raw_mode();
                while let Ok(ev) = event::read() {
                    if matches!(ev, Event::Key(k) if k.kind == KeyEventKind::Press) {
                        break;
                    }
                }
                let _ = ratatui::crossterm::terminal::disable_raw_mode();
            })?;
        }
        Request::View(path) => {
            let pager = std::env::var("PAGER").unwrap_or_else(|_| "less".into());
            suspended(terminal, enhanced, || program(&pager, &path))?;
        }
        Request::Edit(path) => {
            let editor = std::env::var("VISUAL")
                .or_else(|_| std::env::var("EDITOR"))
                .unwrap_or_else(|_| if which("mcedit") { "mcedit".into() } else { "nano".into() });
            suspended(terminal, enhanced, || program(&editor, &path))?;
            app.after_external();
        }
        Request::Open(path) => open(&path),
        // Only the window offers to install itself.
        Request::Install => {}
        Request::Copy(text) => copy_to_terminal(&text),
        Request::Paste => {
            if let Some(text) = app.clipboard().map(str::to_owned) {
                app.paste(&text);
            }
        }
    }
    Ok(true)
}

/// Asks the terminal to put `text` into the system clipboard (OSC 52;
/// Windows Terminal, kitty, `WezTerm`, `iTerm2`, foot… do; others ignore it).
/// The editor keeps its own copy for pasting either way.
fn copy_to_terminal(text: &str) {
    use std::io::Write as _;
    // Terminals cap the sequence; a huge block stays in the editor only.
    if text.len() > 512 * 1024 {
        return;
    }
    let mut out = io::stdout();
    let _ = write!(out, "\x1b]52;c;{}\x07", base64(text.as_bytes()));
    let _ = out.flush();
}

fn base64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = chunk.iter().enumerate().fold(0u32, |n, (i, &b)| n | u32::from(b) << (16 - 8 * i));
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(char::from(TABLE[(n >> (18 - 6 * i) & 63) as usize]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

fn draw(terminal: &mut DefaultTerminal, app: &mut App) -> Result<()> {
    terminal.draw(|frame| {
        let area = frame.area();
        let cursor = app.render(area, frame.buffer_mut());
        if let Some((x, y)) = cursor {
            frame.set_cursor_position(Position::new(x, y));
        }
    })?;
    Ok(())
}

/// Gives the screen and keys to the shell (raw mode stays: the shell's own
/// pseudo-terminal does the line editing) and takes them back.
#[cfg(unix)]
fn handed_over(
    terminal: &mut DefaultTerminal,
    enhanced: bool,
    visit: impl FnOnce() -> io::Result<shell::Visit>,
) -> Result<shell::Visit> {
    teardown_terminal(enhanced);
    let visit = visit();
    execute!(io::stdout(), ratatui::crossterm::terminal::EnterAlternateScreen).context("back to the panels")?;
    setup_terminal();
    terminal.clear().context("redraw after the shell")?;
    Ok(visit.unwrap_or(shell::Visit { cwd: None }))
}

/// Hands the terminal to `work` (shell, pager, editor) and takes it back.
fn suspended(terminal: &mut DefaultTerminal, enhanced: bool, work: impl FnOnce()) -> Result<()> {
    teardown_terminal(enhanced);
    ratatui::restore();
    work();
    let _ = io::stdout().flush();
    *terminal = ratatui::init();
    setup_terminal();
    terminal.clear().context("redraw after an external program")?;
    Ok(())
}

/// Without the long-lived shell: one `$SHELL -c` per command.
fn run_once(command: &str, cwd: &Path) {
    let sh = std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".into());
    match Command::new(&sh).arg("-c").arg(command).current_dir(cwd).status() {
        Ok(status) if !status.success() => {
            if let Some(code) = status.code() {
                eprintln!("{}", tf!("[návratový kód {code}]", "[exit code {code}]"));
            }
        }
        Ok(_) => {}
        Err(err) => eprintln!("{sh}: {err}"),
    }
}

/// Runs `$PAGER`/`$EDITOR`-style commands, which may carry arguments.
fn program(command: &str, path: &Path) {
    let mut parts = command.split_whitespace();
    let Some(program) = parts.next() else { return };
    let dir = path.parent().unwrap_or_else(|| Path::new("/"));
    if let Err(err) = Command::new(program).args(parts).arg(path).current_dir(dir).status() {
        eprintln!("{program}: {err}");
        std::thread::sleep(Duration::from_secs(2));
    }
}

fn which(program: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|paths| std::env::split_paths(&paths).any(|dir| dir.join(program).is_file()))
}

/// Opens a file with the desktop's default application (Windows' when in WSL).
fn open(path: &Path) {
    let opener = ["wslview", "xdg-open", "open"].into_iter().find(|p| which(p));
    if let Some(opener) = opener {
        let _ = Command::new(opener)
            .arg(path)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
    }
}

/// Czech layout: the number row sends `+ěščřžýáíé`; Ctrl+that means Ctrl+digit.
fn czech_digit(c: char) -> Option<char> {
    let row = ['+', 'ě', 'š', 'č', 'ř', 'ž', 'ý', 'á', 'í', 'é'];
    row.iter().position(|&r| r == c).map(|i| if i == 9 { '0' } else { char::from(b'1' + u8::try_from(i).unwrap_or(0)) })
}

fn translate_key(key: KeyEvent, enhanced: bool) -> Option<Key> {
    let m = key.modifiers;
    let mut mods = Mods {
        ctrl: m.contains(KeyModifiers::CONTROL),
        alt: m.contains(KeyModifiers::ALT),
        shift: m.contains(KeyModifiers::SHIFT),
    };
    let code = match key.code {
        CtKey::Char(c) => {
            let mut c = c;
            if mods.ctrl && !mods.alt {
                if let Some(digit) = czech_digit(c) {
                    c = digit;
                }
                // Legacy terminals send Ctrl+\ and Ctrl+] as Ctrl+4 / Ctrl+5 and
                // Ctrl+2 as Ctrl+Space (NUL). Ctrl+1 and Ctrl+3 do not arrive at all.
                if !enhanced {
                    c = match c {
                        '4' => '\\',
                        '5' => ']',
                        ' ' => '2',
                        other => other,
                    };
                }
                c = c.to_ascii_lowercase();
            }
            // Shift is already in the character itself.
            if !mods.ctrl && !mods.alt {
                mods.shift = false;
            }
            KeyCode::Char(c)
        }
        CtKey::F(n) => KeyCode::F(n),
        CtKey::Enter => KeyCode::Enter,
        CtKey::Esc => KeyCode::Esc,
        CtKey::Tab => KeyCode::Tab,
        CtKey::BackTab => KeyCode::BackTab,
        CtKey::Backspace => KeyCode::Backspace,
        CtKey::Delete => KeyCode::Delete,
        CtKey::Insert => KeyCode::Insert,
        CtKey::Home => KeyCode::Home,
        CtKey::End => KeyCode::End,
        CtKey::PageUp => KeyCode::PageUp,
        CtKey::PageDown => KeyCode::PageDown,
        CtKey::Up => KeyCode::Up,
        CtKey::Down => KeyCode::Down,
        CtKey::Left => KeyCode::Left,
        CtKey::Right => KeyCode::Right,
        _ => return None,
    };
    Some(Key { code, mods, keypad: key.state.contains(KeyEventState::KEYPAD) })
}

/// `nearmc --keys`: prints what the terminal sends, to diagnose shortcuts.
fn key_test() -> Result<()> {
    ratatui::crossterm::terminal::enable_raw_mode()?;
    let enhanced = setup_terminal();
    let mut out = io::stdout();
    write!(
        out,
        "Kitty keyboard protocol: {}\r\n{}\r\n",
        if enhanced { t!("ano", "yes") } else { t!("ne", "no") },
        t!("Stiskni klávesy, Esc dvakrát za sebou ukončí.", "Press keys, Esc twice in a row quits.")
    )?;
    out.flush()?;
    let mut last_esc = false;
    loop {
        match event::read()? {
            Event::Key(key) if key.kind != KeyEventKind::Release => {
                let translated = translate_key(key, enhanced);
                write!(out, "{:?} {:?} {:?}  →  {translated:?}\r\n", key.code, key.modifiers, key.state)?;
                out.flush()?;
                let esc = key.code == CtKey::Esc;
                if esc && last_esc {
                    break;
                }
                last_esc = esc;
            }
            Event::Mouse(_) => {}
            other => {
                write!(out, "{other:?}\r\n")?;
                out.flush()?;
            }
        }
    }
    teardown_terminal(enhanced);
    ratatui::crossterm::terminal::disable_raw_mode()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::base64;

    #[test]
    fn base64_as_in_rfc_4648() {
        for (input, output) in [("", ""), ("f", "Zg=="), ("fo", "Zm8="), ("foo", "Zm9v"), ("foobar", "Zm9vYmFy")] {
            assert_eq!(base64(input.as_bytes()), output);
        }
    }
}
