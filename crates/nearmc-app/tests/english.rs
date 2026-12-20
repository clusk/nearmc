//! The English UI: every screen reachable from the panels shows no Czech.
//! A test binary of its own, because the language is process-wide and the
//! unit tests check the Czech texts.
#![allow(clippy::unwrap_used, reason = "test")]

use std::path::Path;
use std::time::{Duration, Instant};

use nearmc_app::{App, Buffer, Key, KeyCode, Mods, Options, Rect};
use nearmc_core::i18n::{Language, set_language};

fn settle(app: &mut App) {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        app.poll();
        if !app.busy() || Instant::now() > deadline {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn screen(app: &mut App) -> String {
    let area = Rect::new(0, 0, 110, 40);
    let mut buf = Buffer::empty(area);
    app.render(area, &mut buf);
    (0..area.height).map(|y| (0..area.width).map(|x| buf[(x, y)].symbol()).collect::<String>() + "\n").collect()
}

fn press(app: &mut App, code: KeyCode, mods: Mods) {
    app.handle_key(Key::new(code, mods));
    settle(app);
}

/// The first line with Czech letters or words.
fn czech(text: &str) -> Option<String> {
    const LETTERS: &str = "áčďéěíňóřšťúůýžÁČĎÉĚÍŇÓŘŠŤÚŮÝŽ";
    const WORDS: &[&str] = &[" je ", " na ", " do ", "Soubor", "soubor", "Zrušit", "Nastav", "Konec", "Kopír", "Zpět"];
    text.lines()
        .find(|line| line.chars().any(|c| LETTERS.contains(c)) || WORDS.iter().any(|w| line.contains(w)))
        .map(str::to_string)
}

fn fixture(dir: &Path) {
    std::fs::create_dir(dir.join("alpha")).unwrap();
    std::fs::write(dir.join("notes.txt"), "hello\n".repeat(50)).unwrap();
    std::fs::write(dir.join("readme.md"), "# hi").unwrap();
}

fn check(app: &mut App, what: &str) {
    let text = screen(app);
    assert!(czech(&text).is_none(), "{what}: {:?}\n{text}", czech(&text));
}

#[test]
fn no_czech_on_english_screens() {
    set_language(Language::English);
    let dir = tempfile::tempdir().unwrap();
    fixture(dir.path());
    let options =
        Options { left: dir.path().to_path_buf(), right: dir.path().to_path_buf(), config_path: None, waker: None };
    let mut app = App::new(options);
    settle(&mut app);
    check(&mut app, "panels");
    // The cursor on notes.txt (.., alpha, notes.txt).
    press(&mut app, KeyCode::Down, Mods::NONE);
    press(&mut app, KeyCode::Down, Mods::NONE);
    let panels = screen(&mut app);
    let n = Mods::NONE;
    let screens: &[(&str, &[(KeyCode, Mods)])] = &[
        ("help", &[(KeyCode::F(1), n)]),
        ("options", &[(KeyCode::F(9), n)]),
        (
            "line style",
            &[(KeyCode::F(9), n), (KeyCode::Down, n), (KeyCode::Down, n), (KeyCode::Down, n), (KeyCode::Enter, n)],
        ),
        (
            "view modes",
            &[
                (KeyCode::F(9), n),
                (KeyCode::Down, n),
                (KeyCode::Down, n),
                (KeyCode::Down, n),
                (KeyCode::Down, n),
                (KeyCode::Down, n),
                (KeyCode::Enter, n),
            ],
        ),
        (
            "edit colors",
            &[
                (KeyCode::F(9), n),
                (KeyCode::Down, n),
                (KeyCode::Down, n),
                (KeyCode::Down, n),
                (KeyCode::Down, n),
                (KeyCode::Down, n),
                (KeyCode::Enter, n),
            ],
        ),
        (
            "edit a color",
            &[
                (KeyCode::F(9), n),
                (KeyCode::Down, n),
                (KeyCode::Down, n),
                (KeyCode::Down, n),
                (KeyCode::Down, n),
                (KeyCode::Down, n),
                (KeyCode::Enter, n),
                (KeyCode::Down, n),
                (KeyCode::Enter, n),
            ],
        ),
        ("copy", &[(KeyCode::F(5), n)]),
        ("move", &[(KeyCode::F(6), n)]),
        ("rename", &[(KeyCode::F(6), Mods::SHIFT)]),
        ("mkdir", &[(KeyCode::F(7), n)]),
        ("trash", &[(KeyCode::F(8), n)]),
        ("delete", &[(KeyCode::F(8), Mods::SHIFT)]),
        ("wipe", &[(KeyCode::Delete, Mods::ALT)]),
        ("link", &[(KeyCode::F(6), Mods::ALT)]),
        ("attributes", &[(KeyCode::Char('a'), Mods::CTRL)]),
        ("new file", &[(KeyCode::F(4), Mods::SHIFT)]),
        ("find", &[(KeyCode::F(7), Mods::ALT)]),
        ("user menu", &[(KeyCode::F(2), n)]),
        ("location", &[(KeyCode::F(1), Mods::ALT)]),
        ("dir history", &[(KeyCode::F(12), Mods::ALT)]),
        ("jobs", &[(KeyCode::F(12), n)]),
        ("pack", &[(KeyCode::F(1), Mods::SHIFT)]),
        ("select", &[(KeyCode::Char('+'), n)]),
        ("viewer", &[(KeyCode::F(3), n)]),
        ("viewer help", &[(KeyCode::F(3), n), (KeyCode::F(1), n)]),
    ];
    for (what, keys) in screens {
        for (code, mods) in *keys {
            press(&mut app, *code, *mods);
        }
        check(&mut app, what);
        assert_ne!(screen(&mut app), panels, "{what} did not open");
        for _ in 0..3 {
            press(&mut app, KeyCode::Esc, n);
        }
        check(&mut app, &format!("after {what}"));
    }
    // Side panels: on and off again with the same key.
    for (what, c) in [("info", 'l'), ("quick view", 'q'), ("tree", 't')] {
        press(&mut app, KeyCode::Char(c), Mods::CTRL);
        check(&mut app, what);
        press(&mut app, KeyCode::Char(c), Mods::CTRL);
    }
}
