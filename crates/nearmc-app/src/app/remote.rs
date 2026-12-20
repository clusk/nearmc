//! SFTP servers in the panels, as `sftp://name/path`.
//!
//! Alt+F1/F2 lists the hosts of `~/.ssh/config` and offers a new
//! connection; `cd sftp://…` works too. Connecting runs in the background
//! and asks through dialogs: an unknown host key, a password, a key
//! passphrase. Then the panel browses the server; F5/F6 copy and move both
//! ways, F7, F8 and Shift+F6 work on the server, F3 downloads a file to
//! show it. What needs a local file (editing, running) says so instead.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Sender, channel};

use nearmc_core::{t, tf};
use nearmc_net::{NetError, Prompter, Settings};
use nearmc_ui::dialog::{ConfirmDialog, InputDialog, MenuItem};
use nearmc_vfs::ops::{self, DeleteMode, Existing, Mode};
use nearmc_vfs::remote as paths;

use nearmc_plugins::Operation;

use super::{App, Bg, ConfirmPurpose, InputPurpose, JobKind, Layer, Waker};

/// The connection name and the path on the server.
pub(super) fn split(path: &Path) -> Option<(String, String)> {
    paths::split(path)
}

pub(super) fn is_remote(path: &Path) -> bool {
    paths::is_remote(path)
}

/// The item of the location menu that opens the connect dialog.
pub(super) fn new_connection_item() -> PathBuf {
    PathBuf::from("sftp:")
}

/// `sftp:/h/x` (what component-wise path handling makes) as `sftp://h/x`.
pub(super) fn canonical(path: PathBuf) -> PathBuf {
    split(&path).map_or(path, |(name, inner)| paths::path_of(&name, &inner))
}

/// Asks the user from the connecting thread and waits for the answer. A
/// dialog closed without an answer drops its reply sender: no.
struct Asker {
    tx: Sender<Bg>,
    waker: Option<Waker>,
}

impl Prompter for Asker {
    fn trust_host_key(&self, server: &str, algorithm: &str, fingerprint: &str) -> bool {
        let (reply, answer) = channel();
        let lines = vec![
            tf!("Server {} zatím neznáme.", "The server {} is not known yet.", server),
            tf!("Jeho klíč {}:", "Its {} key:", algorithm),
            fingerprint.to_string(),
            t!(
                "Ověřte otisk jinou cestou (správce, web). Důvěřovat mu",
                "Verify the fingerprint another way (admin, web). Trust it"
            )
            .to_string(),
            t!("a zapsat ho do ~/.ssh/known_hosts?", "and add it to ~/.ssh/known_hosts?").to_string(),
        ];
        if self.tx.send(Bg::HostKey { lines, reply }).is_err() {
            return false;
        }
        App::wake(self.waker.as_ref());
        answer.recv().unwrap_or(false)
    }

    fn secret(&self, title: &str, prompt: &str) -> Option<String> {
        let (reply, answer) = channel();
        let event = Bg::Secret { title: title.to_string(), prompt: prompt.to_string(), reply };
        self.tx.send(event).ok()?;
        App::wake(self.waker.as_ref());
        answer.recv().ok().flatten()
    }
}

/// Location menu items for servers: hosts of `~/.ssh/config` and the
/// open connections.
pub(super) fn server_items() -> Vec<(MenuItem, PathBuf)> {
    let mut names = Settings::load().hosts();
    for open in nearmc_net::remote::open_names() {
        if !names.contains(&open) {
            names.push(open);
        }
    }
    let mut items: Vec<(MenuItem, PathBuf)> = names
        .into_iter()
        .map(|name| {
            let hint = if nearmc_net::remote::get(&name).is_some() {
                t!("SFTP, připojeno", "SFTP, connected")
            } else {
                "SFTP"
            };
            (MenuItem::new(format!("⇅   {name}"), hint), paths::path_of(&name, "/"))
        })
        .collect();
    items.push((MenuItem::new(t!("+   Nové připojení SFTP…", "+   New SFTP connection…"), ""), new_connection_item()));
    items
}

impl App {
    /// The panel shows a directory on a server.
    pub(super) fn on_server(&self, side: usize) -> bool {
        self.panels[side].temporary.is_none() && is_remote(&self.panels[side].path)
    }

    /// True (after telling the user) when panel `side` is on a server,
    /// where `what` cannot be done.
    pub(super) fn refuse_on_server(&mut self, side: usize, what: &str) -> bool {
        if !self.on_server(side) {
            return false;
        }
        self.message_with(
            "Server",
            vec![
                what.to_string(),
                t!(
                    "Na serveru jde procházet, kopírovat a přesouvat (F5, F6),",
                    "On a server you can browse, copy and move (F5, F6),"
                )
                .to_string(),
                t!(
                    "přejmenovat (Shift+F6), vytvořit adresář (F7) a mazat (F8).",
                    "rename (Shift+F6), make folders (F7) and delete (F8)."
                )
                .to_string(),
            ],
            false,
        );
        true
    }

    /// Connects in the background, then shows `inner` (the server's start
    /// directory for `/`) in panel `side`.
    pub(super) fn connect(&mut self, side: usize, name: String, inner: String, focus: Option<std::ffi::OsString>) {
        self.seq[side] += 1;
        let seq = self.seq[side];
        self.panels[side].loading = true;
        let tx = self.tx.clone();
        let waker = self.waker.clone();
        std::thread::spawn(move || {
            let asker = Arc::new(Asker { tx: tx.clone(), waker: waker.clone() });
            let result = nearmc_net::remote::connect(&name, asker).map(|remote| remote.home().to_string());
            let _ = tx.send(Bg::Connected { side, seq, name, inner, focus, result });
            Self::wake(waker.as_ref());
        });
    }

    pub(super) fn finish_connect(
        &mut self,
        side: usize,
        seq: u64,
        name: &str,
        inner: &str,
        focus: Option<std::ffi::OsString>,
        result: Result<String, NetError>,
    ) {
        if seq != self.seq[side] {
            return;
        }
        match result {
            Ok(home) => {
                let path = if inner == "/" { home } else { inner.to_string() };
                self.load(side, paths::path_of(name, &path), focus);
            }
            Err(err) => {
                self.panels[side].loading = false;
                // The user said no themselves: nothing to explain.
                if !matches!(err, NetError::Cancelled | NetError::HostKeyRejected { .. }) {
                    self.message(
                        t!("Připojení", "Connection"),
                        vec![tf!("Nelze se připojit k {}", "Cannot connect to {}", name), err.to_string()],
                    );
                }
                if self.panels[side].entries().is_empty() {
                    let fallback = self.home.clone().unwrap_or_else(|| PathBuf::from("/"));
                    self.load(side, fallback, None);
                }
            }
        }
    }

    pub(super) fn host_key_dialog(&mut self, lines: Vec<String>, reply: Sender<bool>) {
        let mut dialog = ConfirmDialog::new(
            t!("Neznámý server", "Unknown server"),
            lines,
            t!(&["Důvěřovat", "Odmítnout"], &["Trust", "Reject"]),
            true,
        );
        // Enter alone must not trust a stranger.
        dialog.focus = 1;
        self.layers.push(Layer::Confirm(dialog, ConfirmPurpose::HostKey(reply)));
    }

    pub(super) fn secret_dialog(&mut self, title: &str, prompt: &str, reply: Sender<Option<String>>) {
        self.layers.push(Layer::Input(InputDialog::secret(title, prompt), InputPurpose::Secret(reply)));
    }

    /// "Nové připojení SFTP…" in the location menu.
    pub(super) fn connect_dialog(&mut self, side: usize) {
        let dialog = InputDialog::new(
            t!("Připojit k serveru (SFTP)", "Connect to server (SFTP)"),
            t!(
                "[uživatel@]server[:port][/adresář], nebo název z ~/.ssh/config:",
                "[user@]server[:port][/folder], or a name from ~/.ssh/config:"
            ),
            "",
        );
        self.layers.push(Layer::Input(dialog, InputPurpose::Connect(side)));
    }

    pub(super) fn on_connect_input(&mut self, side: usize, text: &str) {
        let text = text.trim();
        let text = text.strip_prefix(paths::SCHEME).unwrap_or(text);
        if text.is_empty() {
            return;
        }
        let Some((name, inner)) = split(Path::new(&format!("{}{text}", paths::SCHEME))) else { return };
        self.active = side;
        self.load(side, paths::path_of(&name, &inner), None);
    }

    /// `..` at the root of a server: back to the last local directory.
    pub(super) fn leave_server(&mut self, side: usize) {
        let panel = &self.panels[side];
        let back = panel
            .history
            .iter()
            .rev()
            .find(|p| !is_remote(p) && p.is_dir())
            .cloned()
            .or_else(|| self.home.clone())
            .unwrap_or_else(|| PathBuf::from("/"));
        self.load(side, back, None);
    }

    /// F5/F6 where a server is involved.
    #[allow(clippy::too_many_arguments, reason = "the parts of one transfer request")]
    pub(super) fn start_remote_transfer(
        &mut self,
        sources: Vec<PathBuf>,
        target: PathBuf,
        into: bool,
        mode: Mode,
        existing: Existing,
        side: usize,
        title: &str,
    ) {
        let in_archive = sources.iter().filter_map(|s| s.parent()).any(|p| super::archive::split(p).is_some());
        if in_archive || super::archive::split(&target).is_some() {
            let lines = vec![
                t!(
                    "Mezi archivem a serverem zatím kopírovat neumím.",
                    "Copying between an archive and a server is not supported yet."
                )
                .to_string(),
                t!("Rozbalte nebo stáhněte soubory nejdřív k sobě.", "Unpack or download the files locally first.")
                    .to_string(),
            ];
            self.message(title, lines);
            return;
        }
        let focus = (!into && target.parent() == Some(self.panels[side].path.as_path()))
            .then(|| target.file_name().map(std::ffi::OsStr::to_os_string))
            .flatten();
        let operation = if mode == Mode::Copy { Operation::Copy } else { Operation::Move };
        if !self.guard(operation, &sources, Some(&target)) {
            return;
        }
        let kind = if mode == Mode::Copy { JobKind::Copy } else { JobKind::Move };
        self.start_job(kind, title, side, focus, move |control, ui| {
            paths::transfer(&sources, &target, into, mode, existing, control, ui)
        });
    }

    /// F8 on a server: there is no trash, so it deletes for good.
    pub(super) fn remote_delete_dialog(&mut self, paths: Vec<PathBuf>, what: &str) {
        let lines = vec![
            tf!("Na serveru není koš: trvale smazat {}?", "A server has no trash: delete {} permanently?", what),
            t!("Nelze vrátit.", "This cannot be undone.").to_string(),
        ];
        let dialog = ConfirmDialog::new(
            t!("Trvale smazat", "Delete permanently"),
            lines,
            t!(&["Smazat", "Zrušit"], &["Delete", "Cancel"]),
            true,
        );
        let side = self.active;
        let purpose = ConfirmPurpose::Delete { paths, mode: DeleteMode::Permanent, side };
        self.layers.push(Layer::Confirm(dialog, purpose));
    }

    pub(super) fn start_remote_delete(&mut self, paths: Vec<PathBuf>, side: usize) {
        let title = t!("Mazání", "Delete");
        if !self.guard(Operation::Delete, &paths, None) {
            return;
        }
        self.start_job(JobKind::Delete(DeleteMode::Permanent), title, side, None, move |control, ui| {
            paths::delete(&paths, control, ui)
        });
    }

    /// F7 on a server (in the background: the network may be slow).
    pub(super) fn start_remote_mkdir(&mut self, path: PathBuf, side: usize) {
        let focus = path
            .strip_prefix(&self.panels[side].path)
            .ok()
            .and_then(|rest| rest.components().next())
            .map(|c| c.as_os_str().to_os_string());
        if !self.guard(Operation::Mkdir, std::slice::from_ref(&path), None) {
            return;
        }
        self.start_job(JobKind::Mkdir, t!("Nový adresář", "Make folder"), side, focus, move |_, _| {
            let mut report = ops::Report::default();
            match paths::mkdir_all(&path) {
                Ok(()) => report.done = 1,
                Err(err) => report.errors.push((path, ops::describe(&err))),
            }
            report
        });
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::super::tests::{app_in, focus, press, screen, settle, type_text};
    use super::*;
    use crate::keys::{KeyCode, Mods};

    fn names(app: &App, side: usize) -> Vec<String> {
        app.panel(side).entries().iter().filter(|e| !e.is_parent()).map(|e| e.display.clone()).collect()
    }

    fn wait_for(app: &mut App, text: &str) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !screen(app).contains(text) {
            assert!(Instant::now() < deadline, "no {text:?} on the screen:\n{}", screen(app));
            app.poll();
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// A panel on a real (local, throwaway) sshd: browse, upload, view,
    /// make a directory, rename, delete, and leave.
    #[test]
    fn a_panel_on_a_server() {
        let Some(server) = nearmc_net::testing::server() else { return };
        let name = server.connect();
        std::fs::write(server.data.join("vzdálený.txt"), "pozdrav ze serveru").unwrap();
        let local = tempfile::tempdir().unwrap();
        std::fs::write(local.path().join("místní.txt"), "z domova").unwrap();
        let mut app = app_in(local.path());
        let remote_dir = paths::path_of(&name, &server.data.to_string_lossy());
        app.load(1, remote_dir.clone(), None);
        settle(&mut app);
        assert_eq!(names(&app, 1), ["vzdálený.txt"]);
        // (The title may be shortened: temporary directories have long paths.)
        assert!(is_remote(&app.panel(1).path) && screen(&mut app).contains("vzdálený.txt"));

        // F5 from the local panel uploads.
        focus(&mut app, "místní.txt");
        press(&mut app, KeyCode::F(5), Mods::NONE);
        assert!(!screen(&mut app).contains("Zachovat"), "no local-only options for a server");
        press(&mut app, KeyCode::Enter, Mods::NONE);
        settle(&mut app);
        assert_eq!(std::fs::read_to_string(server.data.join("místní.txt")).unwrap(), "z domova");

        // On the server: F3 downloads and shows, F4 says no.
        press(&mut app, KeyCode::Tab, Mods::NONE);
        focus(&mut app, "vzdálený.txt");
        press(&mut app, KeyCode::F(3), Mods::NONE);
        wait_for(&mut app, "pozdrav ze serveru");
        press(&mut app, KeyCode::Esc, Mods::NONE);
        press(&mut app, KeyCode::F(4), Mods::NONE);
        assert!(screen(&mut app).contains("na serveru zatím neumím"));
        press(&mut app, KeyCode::Esc, Mods::NONE);

        // F7, Shift+F6, F8 work on the server.
        press(&mut app, KeyCode::F(7), Mods::NONE);
        type_text(&mut app, "nový/vnitřní");
        press(&mut app, KeyCode::Enter, Mods::NONE);
        settle(&mut app);
        assert!(server.data.join("nový/vnitřní").is_dir());
        assert_eq!(app.panel(1).current().unwrap().display, "nový");
        press(&mut app, KeyCode::F(6), Mods::SHIFT);
        type_text(&mut app, "přejmenovaný");
        press(&mut app, KeyCode::Enter, Mods::NONE);
        settle(&mut app);
        assert!(server.data.join("přejmenovaný/vnitřní").is_dir());
        assert_eq!(app.panel(1).current().unwrap().display, "přejmenovaný");
        press(&mut app, KeyCode::F(8), Mods::NONE);
        assert!(screen(&mut app).contains("Na serveru není koš"));
        press(&mut app, KeyCode::Enter, Mods::NONE);
        settle(&mut app);
        assert!(!server.data.join("přejmenovaný").exists());

        // F6 down to the local panel moves.
        focus(&mut app, "vzdálený.txt");
        press(&mut app, KeyCode::F(6), Mods::NONE);
        press(&mut app, KeyCode::Enter, Mods::NONE);
        settle(&mut app);
        assert_eq!(std::fs::read_to_string(local.path().join("vzdálený.txt")).unwrap(), "pozdrav ze serveru");
        assert!(!server.data.join("vzdálený.txt").exists());

        // `..` at the server's root goes back to the local directory.
        app.load(1, paths::path_of(&name, "/"), None);
        settle(&mut app);
        assert_eq!(app.panel(1).path, PathBuf::from(format!("sftp://{name}")));
        focus(&mut app, "..");
        press(&mut app, KeyCode::Enter, Mods::NONE);
        settle(&mut app);
        assert_eq!(app.panel(1).path, local.path());
        nearmc_net::remote::disconnect(&name);
    }

    #[test]
    fn host_key_and_password_questions() {
        let local = tempfile::tempdir().unwrap();
        let mut app = app_in(local.path());
        // Enter alone rejects an unknown key.
        let (reply, answer) = channel();
        app.host_key_dialog(vec!["Server neznáme.".to_string()], reply);
        assert!(screen(&mut app).contains("Důvěřovat"));
        press(&mut app, KeyCode::Enter, Mods::NONE);
        assert!(!answer.recv().unwrap());
        let (reply, answer) = channel();
        app.host_key_dialog(vec!["Server neznáme.".to_string()], reply);
        press(&mut app, KeyCode::Left, Mods::NONE);
        press(&mut app, KeyCode::Enter, Mods::NONE);
        assert!(answer.recv().unwrap());
        // The password shows as dots; Esc means no answer.
        let (reply, answer) = channel();
        app.secret_dialog("Přihlášení", "Heslo:", reply);
        type_text(&mut app, "tajné");
        let shown = screen(&mut app);
        assert!(shown.contains("•••••") && !shown.contains("tajné"));
        press(&mut app, KeyCode::Enter, Mods::NONE);
        assert_eq!(answer.recv().unwrap().as_deref(), Some("tajné"));
        let (reply, answer) = channel();
        app.secret_dialog("Přihlášení", "Heslo:", reply);
        press(&mut app, KeyCode::Esc, Mods::NONE);
        assert!(answer.recv().is_err());
    }

    #[test]
    fn server_paths() {
        assert_eq!(canonical(PathBuf::from("sftp:/h/x")), PathBuf::from("sftp://h/x"));
        assert_eq!(canonical(PathBuf::from("/x")), PathBuf::from("/x"));
        assert!(split(&new_connection_item()).is_none());
    }
}
