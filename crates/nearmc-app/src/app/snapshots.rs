//! Snapshot tests: the whole screen of the main views and dialogs, drawn
//! into a 100×30 buffer and compared with `snapshots/*.snap`.
//!
//! A change in the drawing shows up as a diff in the test output. When the
//! change is intended: `INSTA_UPDATE=always cargo test -p nearmc-app
//! snapshots` (or `cargo insta review`), then check the new files.
//!
//! Linux only: the sandbox lives at a path of a fixed length and the times
//! are masked, so that the layout is the same on every machine.

use std::fs;
use std::path::Path;
use std::time::{Duration, SystemTime};

use super::tests::{focus, press, screen, settle, type_text};
use super::{App, Options};
use crate::keys::{KeyCode, Mods};

/// 2026-03-14 12:00 UTC: the same day in every time zone near Europe.
const TIME: u64 = 1_773_489_600;

struct Sandbox {
    dir: tempfile::TempDir,
    app: App,
}

impl Sandbox {
    /// A made-up project folder (no real names), with fixed sizes and
    /// times, open in both panels.
    fn new() -> Self {
        let dir = tempfile::Builder::new().prefix("snap").tempdir_in("/tmp").unwrap();
        let root = dir.path();
        for folder in ["docs", "src", "src/widgets", "assets"] {
            fs::create_dir_all(root.join(folder)).unwrap();
        }
        let files: [(&str, &[u8]); 8] = [
            ("README.md", b"# Sample project\n\nA folder made up for the snapshot tests.\n"),
            ("Cargo.toml", b"[package]\nname = \"sample\"\nversion = \"0.1.0\"\n"),
            ("notes.txt", b"first line\nsecond line\nthird line\n"),
            ("build.sh", b"#!/bin/sh\ncargo build --release\n"),
            ("archive.tar.gz", &[0x1f, 0x8b, 0, 0, 0, 0, 0, 0, 0, 0]),
            ("photo-01.jpg", &[0xff; 2048]),
            ("photo-02.jpg", &[0xff; 4096]),
            ("src/main.rs", b"fn main() {\n    println!(\"hello\");\n}\n"),
        ];
        for (name, data) in files {
            fs::write(root.join(name), data).unwrap();
        }
        // Children first: writing into a folder changes its time.
        let time = SystemTime::UNIX_EPOCH + Duration::from_secs(TIME);
        for name in ["src/main.rs", "src/widgets", "src", "docs", "assets"]
            .into_iter()
            .chain(files.iter().map(|(name, _)| *name).filter(|n| !n.contains('/')))
        {
            fs::File::open(root.join(name)).unwrap().set_modified(time).unwrap();
        }
        let options = Options { left: root.to_path_buf(), right: root.join("src"), config_path: None, waker: None };
        let mut app = App::new(options);
        // Not the name of whoever runs the tests.
        app.user_host = "user@host".into();
        settle(&mut app);
        Self { dir, app }
    }

    /// The screen with the sandbox path and the clock times masked.
    fn screen(&mut self) -> String {
        settle(&mut self.app);
        mask(&screen(&mut self.app), self.dir.path())
    }

    fn press(&mut self, code: KeyCode, mods: Mods) {
        press(&mut self.app, code, mods);
    }
}

/// Replaces the sandbox path with a placeholder of the same length (the
/// layout stays) and every `hh:mm` time (they depend on the time zone).
fn mask(screen: &str, root: &Path) -> String {
    let root = root.to_string_lossy();
    let placeholder: String = "/tmp/sandbox".chars().chain(std::iter::repeat('_')).take(root.chars().count()).collect();
    let text = screen.replace(root.as_ref(), &placeholder);
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < chars.len() {
        let time = chars.len() - i >= 5
            && chars[i].is_ascii_digit()
            && chars[i + 1].is_ascii_digit()
            && chars[i + 2] == ':'
            && chars[i + 3].is_ascii_digit()
            && chars[i + 4].is_ascii_digit();
        if time {
            out.push_str("hh:mm");
            i += 5;
        } else {
            out.push(chars[i]);
            i += 1;
        }
    }
    out
}

macro_rules! snapshot {
    ($name:literal, $sandbox:expr) => {
        insta::assert_snapshot!($name, $sandbox.screen());
    };
}

#[test]
fn main_screen() {
    let mut s = Sandbox::new();
    focus(&mut s.app, "notes.txt");
    s.press(KeyCode::Insert, Mods::NONE);
    s.press(KeyCode::Insert, Mods::NONE);
    snapshot!("main_screen", s);
}

#[test]
fn help() {
    let mut s = Sandbox::new();
    s.press(KeyCode::F(1), Mods::NONE);
    snapshot!("help", s);
}

#[test]
fn copy_dialog() {
    let mut s = Sandbox::new();
    focus(&mut s.app, "README.md");
    s.press(KeyCode::F(5), Mods::NONE);
    snapshot!("copy_dialog", s);
}

#[test]
fn mkdir_dialog() {
    let mut s = Sandbox::new();
    s.press(KeyCode::F(7), Mods::NONE);
    type_text(&mut s.app, "new folder");
    snapshot!("mkdir_dialog", s);
}

#[test]
fn delete_dialog() {
    let mut s = Sandbox::new();
    focus(&mut s.app, "photo-01.jpg");
    s.press(KeyCode::F(8), Mods::SHIFT);
    snapshot!("delete_dialog", s);
}

#[test]
fn options_menu() {
    let mut s = Sandbox::new();
    s.press(KeyCode::F(9), Mods::NONE);
    snapshot!("options_menu", s);
}

#[test]
fn plugins_menu() {
    let mut s = Sandbox::new();
    focus(&mut s.app, "notes.txt");
    s.press(KeyCode::F(11), Mods::NONE);
    snapshot!("plugins_menu", s);
}

#[test]
fn find_dialog() {
    let mut s = Sandbox::new();
    s.press(KeyCode::F(7), Mods::ALT);
    snapshot!("find_dialog", s);
}

#[test]
fn viewer() {
    let mut s = Sandbox::new();
    focus(&mut s.app, "README.md");
    s.press(KeyCode::F(3), Mods::NONE);
    snapshot!("viewer", s);
}

#[test]
fn editor() {
    let mut s = Sandbox::new();
    focus(&mut s.app, "notes.txt");
    s.press(KeyCode::F(4), Mods::NONE);
    s.press(KeyCode::Down, Mods::NONE);
    s.press(KeyCode::End, Mods::NONE);
    type_text(&mut s.app, " – edited");
    snapshot!("editor", s);
}

// No tree (Ctrl+T): it shows the real folders above the sandbox.
#[test]
fn quick_view() {
    let mut s = Sandbox::new();
    focus(&mut s.app, "Cargo.toml");
    s.press(KeyCode::Char('q'), Mods::CTRL);
    snapshot!("quick_view", s);
}

#[test]
fn view_modes() {
    let mut s = Sandbox::new();
    s.press(KeyCode::Char('1'), Mods::CTRL);
    snapshot!("view_brief", s);
    s.press(KeyCode::Char('6'), Mods::CTRL);
    snapshot!("view_descriptions", s);
}
