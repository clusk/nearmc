//! winit keyboard events to the app's keys.

use nearmc_app::{Key, KeyCode, Mods};
use winit::event::KeyEvent;
use winit::keyboard::{Key as Logical, KeyCode as Physical, KeyLocation, ModifiersState, NamedKey, PhysicalKey};

/// The parts of a key event that matter, so that tests can build them.
#[derive(Clone, Debug)]
pub struct Parts<'a> {
    pub logical: Logical<&'a str>,
    pub physical: PhysicalKey,
    pub text: Option<&'a str>,
    pub location: KeyLocation,
    pub modifiers: ModifiersState,
}

/// A pressed key; `None` for keys the app has no use for (a lone Shift).
#[must_use]
pub fn translate(event: &KeyEvent, modifiers: ModifiersState) -> Option<Key> {
    translate_parts(&Parts {
        logical: event.logical_key.as_ref(),
        physical: event.physical_key,
        text: event.text.as_deref(),
        location: event.location,
        modifiers,
    })
}

#[must_use]
pub fn translate_parts(parts: &Parts<'_>) -> Option<Key> {
    let m = parts.modifiers;
    let mut mods = Mods { ctrl: m.control_key(), alt: m.alt_key(), shift: m.shift_key() };
    let keypad = parts.location == KeyLocation::Numpad;
    let code = match &parts.logical {
        Logical::Named(named) => match named {
            NamedKey::Enter => KeyCode::Enter,
            NamedKey::Escape => KeyCode::Esc,
            NamedKey::Tab if mods.shift => KeyCode::BackTab,
            NamedKey::Tab => KeyCode::Tab,
            NamedKey::Backspace => KeyCode::Backspace,
            NamedKey::Delete => KeyCode::Delete,
            NamedKey::Insert => KeyCode::Insert,
            NamedKey::Home => KeyCode::Home,
            NamedKey::End => KeyCode::End,
            NamedKey::PageUp => KeyCode::PageUp,
            NamedKey::PageDown => KeyCode::PageDown,
            NamedKey::ArrowUp => KeyCode::Up,
            NamedKey::ArrowDown => KeyCode::Down,
            NamedKey::ArrowLeft => KeyCode::Left,
            NamedKey::ArrowRight => KeyCode::Right,
            NamedKey::Space => character(' ', &mut mods),
            other => KeyCode::F(function_number(*other)?),
        },
        Logical::Character(text) => {
            let typed = text.chars().next()?;
            // With Ctrl or Alt: the key's own digit or letter, whatever the
            // layout puts there (Czech `ě` is Ctrl+2, Cyrillic `е` is Ctrl+T).
            let c = if mods.ctrl || mods.alt { shortcut_char(typed, parts.physical) } else { typed };
            character(c, &mut mods)
        }
        // Dead keys and the like: whatever text they produced.
        _ => character(parts.text.and_then(|t| t.chars().next())?, &mut mods),
    };
    Some(Key { code, mods, keypad })
}

/// A character key: Shift is in its case, Ctrl+letter has none.
fn character(c: char, mods: &mut Mods) -> KeyCode {
    let c = if mods.ctrl && !mods.alt { c.to_ascii_lowercase() } else { c };
    if !mods.ctrl && !mods.alt {
        mods.shift = false;
    }
    KeyCode::Char(c)
}

fn shortcut_char(typed: char, physical: PhysicalKey) -> char {
    let PhysicalKey::Code(code) = physical else { return typed };
    let digit = match code {
        Physical::Digit0 => Some('0'),
        Physical::Digit1 => Some('1'),
        Physical::Digit2 => Some('2'),
        Physical::Digit3 => Some('3'),
        Physical::Digit4 => Some('4'),
        Physical::Digit5 => Some('5'),
        Physical::Digit6 => Some('6'),
        Physical::Digit7 => Some('7'),
        Physical::Digit8 => Some('8'),
        Physical::Digit9 => Some('9'),
        _ => None,
    };
    if let Some(digit) = digit {
        return digit;
    }
    if typed.is_ascii() {
        return typed;
    }
    // A letter key on a non-Latin layout: its Latin letter.
    let letters = [
        (Physical::KeyA, 'a'),
        (Physical::KeyB, 'b'),
        (Physical::KeyC, 'c'),
        (Physical::KeyD, 'd'),
        (Physical::KeyE, 'e'),
        (Physical::KeyF, 'f'),
        (Physical::KeyG, 'g'),
        (Physical::KeyH, 'h'),
        (Physical::KeyI, 'i'),
        (Physical::KeyJ, 'j'),
        (Physical::KeyK, 'k'),
        (Physical::KeyL, 'l'),
        (Physical::KeyM, 'm'),
        (Physical::KeyN, 'n'),
        (Physical::KeyO, 'o'),
        (Physical::KeyP, 'p'),
        (Physical::KeyQ, 'q'),
        (Physical::KeyR, 'r'),
        (Physical::KeyS, 's'),
        (Physical::KeyT, 't'),
        (Physical::KeyU, 'u'),
        (Physical::KeyV, 'v'),
        (Physical::KeyW, 'w'),
        (Physical::KeyX, 'x'),
        (Physical::KeyY, 'y'),
        (Physical::KeyZ, 'z'),
    ];
    letters.iter().find(|(k, _)| *k == code).map_or(typed, |(_, c)| *c)
}

fn function_number(key: NamedKey) -> Option<u8> {
    let keys = [
        NamedKey::F1,
        NamedKey::F2,
        NamedKey::F3,
        NamedKey::F4,
        NamedKey::F5,
        NamedKey::F6,
        NamedKey::F7,
        NamedKey::F8,
        NamedKey::F9,
        NamedKey::F10,
        NamedKey::F11,
        NamedKey::F12,
    ];
    keys.iter().position(|k| *k == key).and_then(|i| u8::try_from(i + 1).ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(logical: Logical<&str>, physical: Physical, modifiers: ModifiersState) -> Option<Key> {
        translate_parts(&Parts {
            logical,
            physical: PhysicalKey::Code(physical),
            text: None,
            location: KeyLocation::Standard,
            modifiers,
        })
    }

    #[test]
    fn keys_and_layouts() {
        let none = ModifiersState::empty();
        let ctrl = ModifiersState::CONTROL;
        assert_eq!(key(Logical::Named(NamedKey::F5), Physical::F5, none), Some(Key::plain(KeyCode::F(5))));
        let shift_f8 = key(Logical::Named(NamedKey::F8), Physical::F8, ModifiersState::SHIFT).unwrap();
        assert_eq!((shift_f8.code, shift_f8.mods), (KeyCode::F(8), Mods::SHIFT));
        let back = key(Logical::Named(NamedKey::Tab), Physical::Tab, ModifiersState::SHIFT).unwrap();
        assert_eq!(back.code, KeyCode::BackTab);
        // Typing: Shift lives in the character.
        let upper = key(Logical::Character("Č"), Physical::Digit4, ModifiersState::SHIFT).unwrap();
        assert_eq!((upper.code, upper.mods), (KeyCode::Char('Č'), Mods::NONE));
        // Czech number row: Ctrl+ě is Ctrl+2.
        let ctrl_2 = key(Logical::Character("ě"), Physical::Digit2, ctrl).unwrap();
        assert_eq!((ctrl_2.code, ctrl_2.mods), (KeyCode::Char('2'), Mods::CTRL));
        // Cyrillic: the key with T on it.
        let ctrl_t = key(Logical::Character("е"), Physical::KeyT, ctrl).unwrap();
        assert_eq!(ctrl_t.code, KeyCode::Char('t'));
        // QWERTZ keeps its own letters.
        let ctrl_z = key(Logical::Character("z"), Physical::KeyY, ctrl).unwrap();
        assert_eq!(ctrl_z.code, KeyCode::Char('z'));
        let alt_shift_h =
            key(Logical::Character("H"), Physical::KeyH, ModifiersState::ALT | ModifiersState::SHIFT).unwrap();
        assert_eq!((alt_shift_h.code, alt_shift_h.mods.shift), (KeyCode::Char('H'), true));
        assert_eq!(key(Logical::Named(NamedKey::Shift), Physical::ShiftLeft, ModifiersState::SHIFT), None);
        let plus = translate_parts(&Parts {
            logical: Logical::Character("+"),
            physical: PhysicalKey::Code(Physical::NumpadAdd),
            text: Some("+"),
            location: KeyLocation::Numpad,
            modifiers: none,
        })
        .unwrap();
        assert!(plus.keypad && plus.code == KeyCode::Char('+'));
    }
}
