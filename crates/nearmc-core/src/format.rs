//! Formatting of sizes, permissions, dates and plurals.

use std::time::SystemTime;

use chrono::{DateTime, Local};

use crate::entry::{Entry, EntryKind};

/// Compact size for a narrow column: `512`, `12.3K`, `1.2M`, `3.4G`.
#[must_use]
pub fn size_short(bytes: u64) -> String {
    const UNITS: [char; 5] = ['K', 'M', 'G', 'T', 'P'];
    if bytes < 1024 {
        return bytes.to_string();
    }
    #[allow(clippy::cast_precision_loss, reason = "display only")]
    let mut value = bytes as f64 / 1024.0;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if value < 10.0 { format!("{value:.1}{}", UNITS[unit]) } else { format!("{value:.0}{}", UNITS[unit]) }
}

/// Full size with thin-space thousands grouping: `1 234 567`.
#[must_use]
pub fn size_grouped(bytes: u64) -> String {
    let digits = bytes.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(' ');
        }
        out.push(c);
    }
    out
}

/// `ls -l` style mode string, e.g. `drwxr-xr-x`.
#[must_use]
pub fn mode_string(entry: &Entry) -> String {
    let kind = match entry.kind {
        EntryKind::Parent | EntryKind::Dir => 'd',
        EntryKind::Symlink { .. } => 'l',
        EntryKind::Fifo => 'p',
        EntryKind::Socket => 's',
        EntryKind::Device => 'c',
        EntryKind::File | EntryKind::Other => '-',
    };
    let mut out = String::with_capacity(10);
    out.push(kind);
    let mode = entry.mode;
    let bit = |mask: u32, c: char| if mode & mask != 0 { c } else { '-' };
    let exec = |mask: u32, special: u32, lower: char, upper: char| match (mode & mask != 0, mode & special != 0) {
        (true, true) => lower,
        (false, true) => upper,
        (true, false) => 'x',
        (false, false) => '-',
    };
    out.push(bit(0o400, 'r'));
    out.push(bit(0o200, 'w'));
    out.push(exec(0o100, 0o4000, 's', 'S'));
    out.push(bit(0o040, 'r'));
    out.push(bit(0o020, 'w'));
    out.push(exec(0o010, 0o2000, 's', 'S'));
    out.push(bit(0o004, 'r'));
    out.push(bit(0o002, 'w'));
    out.push(exec(0o001, 0o1000, 't', 'T'));
    out
}

/// Local date and time columns: (`19.12.26`, `14:05`).
#[must_use]
pub fn date_time(time: Option<SystemTime>) -> (String, String) {
    match time {
        Some(time) => {
            let local: DateTime<Local> = time.into();
            (local.format("%d.%m.%y").to_string(), local.format("%H:%M").to_string())
        }
        None => (String::new(), String::new()),
    }
}

/// Czech plural: `plural(n, "soubor", "soubory", "souborů")`.
#[must_use]
pub fn plural<'a>(n: usize, one: &'a str, few: &'a str, many: &'a str) -> &'a str {
    match n {
        1 => one,
        2..=4 => few,
        _ => many,
    }
}

/// Plural in the UI language: Czech forms for 1, 2–4 and the rest,
/// English forms for 1 and the rest:
/// `plural_t(n, ["soubor", "soubory", "souborů"], ["file", "files"])`.
#[must_use]
pub fn plural_t<'a>(n: usize, czech: [&'a str; 3], english: [&'a str; 2]) -> &'a str {
    if crate::i18n::is_english() {
        if n == 1 { english[0] } else { english[1] }
    } else {
        plural(n, czech[0], czech[1], czech[2])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes() {
        assert_eq!(size_short(0), "0");
        assert_eq!(size_short(1023), "1023");
        assert_eq!(size_short(1536), "1.5K");
        assert_eq!(size_short(50 * 1024 * 1024), "50M");
        assert_eq!(size_grouped(1_234_567), "1 234 567");
        assert_eq!(size_grouped(999), "999");
    }

    #[test]
    fn modes() {
        let mut entry = Entry::new("x", EntryKind::File);
        entry.mode = 0o104_755;
        assert_eq!(mode_string(&entry), "-rwsr-xr-x");
        entry.kind = EntryKind::Dir;
        entry.mode = 0o41_777;
        assert_eq!(mode_string(&entry), "drwxrwxrwt");
    }

    #[test]
    fn plurals() {
        assert_eq!(plural(1, "soubor", "soubory", "souborů"), "soubor");
        assert_eq!(plural(3, "soubor", "soubory", "souborů"), "soubory");
        assert_eq!(plural(0, "soubor", "soubory", "souborů"), "souborů");
        assert_eq!(plural(12, "soubor", "soubory", "souborů"), "souborů");
        assert_eq!(plural_t(3, ["soubor", "soubory", "souborů"], ["file", "files"]), "soubory");
    }
}
